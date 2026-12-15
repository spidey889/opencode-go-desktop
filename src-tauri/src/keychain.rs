//! OS keychain storage for the OpenCode API key.
//!
//! The key is written to the platform credential store (Windows Credential
//! Manager, macOS Keychain, Secret Service on Linux) and is only ever read by
//! the Rust backend. It is never returned to the webview, logged, or written to
//! disk by this application.
//!
//! Unit tests only cover pure validation logic; they never touch the OS
//! keychain.

use keyring::{Entry, Error as KeyringError};

/// Service name under which the key is stored in the OS credential store.
pub const KEYCHAIN_SERVICE: &str = "com.spidey889.opencodegodesktop";
/// Account name under which the key is stored.
pub const KEYCHAIN_ACCOUNT: &str = "opencode-go-api-key";
/// All OpenCode API keys start with this prefix.
pub const KEY_PREFIX: &str = "oc_sk_";

const MIN_KEY_LEN: usize = KEY_PREFIX.len() + 8;
const MAX_KEY_LEN: usize = 256;

/// Validates and normalises (trims) an API key before it is saved.
///
/// The returned error is safe to show to the user and never includes the key.
pub fn validate_api_key(raw: &str) -> Result<String, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }
    if !key.starts_with(KEY_PREFIX) {
        return Err(
            "That doesn't look like an OpenCode API key. Keys start with \"oc_sk_\".".to_string(),
        );
    }
    if key.len() < MIN_KEY_LEN {
        return Err(
            "That API key looks too short. Copy the full key from the OpenCode Console.".to_string(),
        );
    }
    if key.len() > MAX_KEY_LEN {
        return Err(
            "That API key is too long. Copy the full key from the OpenCode Console.".to_string(),
        );
    }
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(
            "That API key contains invalid characters (spaces, line breaks or non-ASCII characters)."
                .to_string(),
        );
    }
    Ok(key.to_string())
}

fn keychain_message(action: &str, err: &KeyringError) -> String {
    format!(
        "Could not {action} the API key in the system keychain: {err}. Make sure a credential store is available and unlocked (on Linux, install a Secret Service provider such as GNOME Keyring or KWallet)."
    )
}

fn entry() -> Result<Entry, String> {
    Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|err| keychain_message("access", &err))
}

/// Returns the saved API key, or `Ok(None)` when no key is stored.
///
/// Keychain failures are reported as `Err(String)` so callers can decide how to
/// degrade (for example, the public model list still works without a key).
pub fn keychain_get_key() -> Result<Option<String>, String> {
    let entry = entry()?;
    match entry.get_password() {
        Ok(secret) => {
            let trimmed = secret.trim().to_string();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed))
            }
        }
        Err(KeyringError::NoEntry) => Ok(None),
        Err(err) => Err(keychain_message("read", &err)),
    }
}

/// Returns whether an API key is currently stored in the OS keychain.
pub fn keychain_has_key() -> Result<bool, String> {
    keychain_get_key().map(|key| key.is_some())
}

/// Validates, trims and stores an API key in the OS keychain, replacing any
/// existing key.
pub fn keychain_save_key(raw: &str) -> Result<(), String> {
    let key = validate_api_key(raw)?;
    let entry = entry()?;
    entry
        .set_password(&key)
        .map_err(|err| keychain_message("save", &err))
}

/// Removes the stored API key. Removing a key that does not exist succeeds.
pub fn keychain_clear_key() -> Result<(), String> {
    let entry = entry()?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(KeyringError::NoEntry) => Ok(()),
        Err(err) => Err(keychain_message("remove", &err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_KEY: &str = "oc_sk_0123456789abcdef0123456789abcdef";

    #[test]
    fn accepts_and_trims_valid_key() {
        assert_eq!(validate_api_key(VALID_KEY).unwrap(), VALID_KEY);
        let padded = format!("  \n\t{VALID_KEY}\r\n ");
        assert_eq!(validate_api_key(&padded).unwrap(), VALID_KEY);
    }

    #[test]
    fn rejects_empty_or_whitespace_only_key() {
        let empty = validate_api_key("").unwrap_err();
        assert!(empty.contains("empty"));
        let spaces = validate_api_key("   \n\t ").unwrap_err();
        assert!(spaces.contains("empty"));
    }

    #[test]
    fn rejects_wrong_prefix_with_clear_message() {
        let err = validate_api_key("sk-0123456789abcdef0123456789").unwrap_err();
        assert!(err.contains("oc_sk_"));
        let err = validate_api_key("OC_SK_0123456789abcdef0123456789").unwrap_err();
        assert!(err.contains("oc_sk_"));
        // Never echo the submitted value back.
        assert!(!err.contains("OC_SK_0123456789"));
    }

    #[test]
    fn rejects_too_short_key() {
        let err = validate_api_key("oc_sk_").unwrap_err();
        assert!(err.contains("too short"));
        let err = validate_api_key("oc_sk_abc").unwrap_err();
        assert!(err.contains("too short"));
        assert!(validate_api_key("oc_sk_12345678").is_ok());
    }

    #[test]
    fn rejects_too_long_key() {
        let key = format!("oc_sk_{}", "a".repeat(MAX_KEY_LEN));
        let err = validate_api_key(&key).unwrap_err();
        assert!(err.contains("too long"));
    }

    #[test]
    fn rejects_embedded_whitespace_control_and_non_ascii() {
        for bad in [
            "oc_sk_01234567 89abcdef",
            "oc_sk_01234567\n89abcdef",
            "oc_sk_01234567\t89abcdef",
            "oc_sk_01234567\u{0007}89abcdef",
            "oc_sk_01234567é89abcdef",
        ] {
            let err = validate_api_key(bad).unwrap_err();
            assert!(err.contains("invalid characters"), "unexpected error: {err}");
        }
    }

    #[test]
    fn validation_errors_never_include_the_submitted_key() {
        let secret = "oc_sk_supersecretvalue_but_too_short";
        let _ = validate_api_key(secret).unwrap();
        let secret_short = "oc_sk_tiny";
        let err = validate_api_key(secret_short).unwrap_err();
        assert!(!err.contains(secret_short));
    }
}
