//! Structured API errors and conversion from HTTP / transport failures.
//!
//! Every fallible command returns either `ApiError` or a plain string (for
//! keychain operations). Neither ever contains the API key: error messages are
//! constructed here, and any server-provided detail is sanitized and has
//! key-like tokens redacted before it reaches the webview.

use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Machine-readable error categories exposed to the frontend.
pub const KIND_UNAUTHORIZED: &str = "unauthorized";
pub const KIND_FORBIDDEN: &str = "forbidden";
pub const KIND_RATE_LIMITED: &str = "rate_limited";
pub const KIND_SERVER: &str = "server";
pub const KIND_HTTP: &str = "http";
pub const KIND_NETWORK: &str = "network";
pub const KIND_TIMEOUT: &str = "timeout";
pub const KIND_NO_KEY: &str = "no_key";
pub const KIND_KEYCHAIN: &str = "keychain";
pub const KIND_VALIDATION: &str = "validation";
pub const KIND_INVALID_RESPONSE: &str = "invalid_response";
pub const KIND_STREAM: &str = "stream_error";

/// Serializable error shape returned to the frontend by API commands.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApiError {
    /// Category such as `unauthorized`, `rate_limited`, `network` or `validation`.
    pub kind: String,
    /// HTTP status code when the failure came from an HTTP response.
    pub status: Option<u16>,
    /// Human-friendly message safe to show in the UI. Never contains the API key.
    pub message: String,
}

impl ApiError {
    pub fn new(kind: &str, status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            status,
            message: message.into(),
        }
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(KIND_VALIDATION, None, message)
    }

    pub fn invalid_response(message: impl Into<String>) -> Self {
        Self::new(KIND_INVALID_RESPONSE, None, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(KIND_TIMEOUT, None, message)
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(KIND_NETWORK, None, message)
    }
}

/// Error information extracted from an OpenCode / OpenAI style error payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErrorPayload {
    pub error_type: Option<String>,
    pub message: Option<String>,
}

fn string_field(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Extracts `error.type` / `error.message` (or close variants) from a JSON value.
///
/// Recognised shapes:
/// - `{"type":"error","error":{"type":"EntitlementError","message":"..."}}`
/// - `{"error":{"type":"...","message":"..."}}`
/// - `{"error":"..."}`
/// - `{"type":"error","message":"..."}` (Anthropic style)
///
/// Returns `None` for non-error JSON such as chat completion chunks.
pub fn parse_error_value(value: &Value) -> Option<ErrorPayload> {
    let obj = value.as_object()?;
    let mut error_type: Option<String> = None;
    let mut message: Option<String> = None;
    let mut saw_error_field = false;

    match obj.get("error") {
        Some(Value::Object(err)) => {
            saw_error_field = true;
            error_type = string_field(err.get("type")).or_else(|| string_field(err.get("code")));
            message = string_field(err.get("message")).or_else(|| string_field(err.get("detail")));
            if error_type.is_none() && message.is_none() {
                if let Some(Value::Object(inner)) = err.get("error") {
                    error_type =
                        string_field(inner.get("type")).or_else(|| string_field(inner.get("code")));
                    message = string_field(inner.get("message"));
                }
            }
        }
        Some(Value::String(text)) => {
            saw_error_field = true;
            message = string_field(Some(&Value::String(text.clone())));
        }
        _ => {}
    }

    let top_type = string_field(obj.get("type"));
    let top_type_is_error = top_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("error"))
        .unwrap_or(false);
    let top_message =
        string_field(obj.get("message")).or_else(|| string_field(obj.get("detail")));
    let top_code = string_field(obj.get("code"));

    if !saw_error_field && error_type.is_none() && message.is_none() {
        // Plain top-level error objects: `{"type":"error","message":"..."}`,
        // `{"message":"..."}` or `{"code":"...","message":"..."}`. Anything
        // carrying a non-error `type` (e.g. `{"type":"list","data":[]}`) is
        // ordinary data, not an error payload.
        let looks_like_error = match top_type.as_deref() {
            Some(_) if top_type_is_error => true,
            Some(_) => false,
            None => top_message.is_some() || top_code.is_some(),
        };
        if !looks_like_error {
            return None;
        }
    }

    if message.is_none() {
        message = top_message;
    }
    if error_type.is_none() {
        error_type = if top_type_is_error {
            top_code
        } else if saw_error_field {
            None
        } else {
            top_type.or(top_code)
        };
    }

    if error_type.is_none() && message.is_none() {
        None
    } else {
        Some(ErrorPayload {
            error_type,
            message,
        })
    }
}

/// Parses an error body into an [`ErrorPayload`], returning `None` when the body
/// is not JSON or does not describe an error.
pub fn parse_error_payload(body: &str) -> Option<ErrorPayload> {
    let value: Value = serde_json::from_str(body.trim()).ok()?;
    parse_error_value(&value)
}

/// Replaces anything shaped like an OpenCode key token (`oc_sk_...`) so server
/// details can never echo a credential back into logs or the UI.
pub fn redact_key_like_tokens(input: &str) -> String {
    const PREFIX: &str = "oc_sk_";
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(index) = rest.find(PREFIX) {
        out.push_str(&rest[..index]);
        out.push_str("[redacted]");
        let after = &rest[index + PREFIX.len()..];
        let end = after
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | ']' | '}' | '<' | '>')
            })
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Normalises a server-provided message: collapses whitespace/control characters,
/// redacts key-like tokens and bounds the length.
pub fn sanitize_server_message(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = redact_key_like_tokens(&collapsed);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out: String = trimmed.chars().take(280).collect();
    if trimmed.chars().count() > 280 {
        out.push('…');
    }
    out
}

/// Formats a `Retry-After` value (delta-seconds or HTTP-date) into a sentence
/// fragment such as `Retry after 45 seconds.`.
pub fn format_retry_after(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if value.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(seconds) = value.parse::<u64>() {
            if seconds == 0 {
                return Some("Retry after a moment.".to_string());
            }
            let unit = if seconds == 1 { "second" } else { "seconds" };
            return Some(format!("Retry after {seconds} {unit}."));
        }
    }
    if let Ok(when) = httpdate::parse_http_date(value) {
        return Some(format!("Retry after {}.", httpdate::fmt_http_date(when)));
    }
    let cleaned = sanitize_server_message(value);
    if cleaned.is_empty() || cleaned.chars().count() > 64 {
        None
    } else {
        Some(format!("Retry after {cleaned}."))
    }
}

/// Reads and formats the `Retry-After` header if present.
pub fn retry_after_from_headers(headers: &HeaderMap) -> Option<String> {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(format_retry_after)
}

/// Maps a non-2xx HTTP response from OpenCode Go to a friendly [`ApiError`].
///
/// * `401` – invalid or revoked API key
/// * `403` – no active Go subscription / entitlement (or other access denial)
/// * `429` – Go usage limit reached (includes `Retry-After` when present)
/// * `5xx` – upstream/server problem
/// * other `4xx` – request problem with sanitized server detail when available
pub fn map_http_error(status: u16, retry_after: Option<&str>, body: &str) -> ApiError {
    let payload = parse_error_payload(body).unwrap_or_default();
    let error_type = payload
        .error_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let detail = payload
        .message
        .as_deref()
        .map(sanitize_server_message)
        .filter(|s| !s.is_empty());

    match status {
        401 => ApiError::new(
            KIND_UNAUTHORIZED,
            Some(status),
            "Invalid API key. Check your key in Settings, or create a new one in the OpenCode Console.",
        ),
        403 => {
            let mentions_entitlement = error_type.contains("entitle")
                || detail
                    .as_deref()
                    .map(|d| {
                        let lower = d.to_ascii_lowercase();
                        lower.contains("subscription")
                            || lower.contains("entitlement")
                            || lower.contains("opencode go")
                    })
                    .unwrap_or(false);
            let message = if mentions_entitlement || detail.is_none() {
                "OpenCode Go subscription required. Subscribe to Go in the OpenCode Console, then try again.".to_string()
            } else {
                format!(
                    "Access denied (HTTP 403): {}",
                    detail.unwrap_or_default()
                )
            };
            ApiError::new(KIND_FORBIDDEN, Some(status), message)
        }
        429 => {
            let mut message = String::from("OpenCode Go usage limit reached.");
            if let Some(retry) = retry_after.and_then(format_retry_after) {
                message.push(' ');
                message.push_str(&retry);
            }
            message.push_str(" Check your Go usage in the sidebar or wait for the limit to reset.");
            ApiError::new(KIND_RATE_LIMITED, Some(status), message)
        }
        500..=599 => ApiError::new(
            KIND_SERVER,
            Some(status),
            format!(
                "OpenCode Go is temporarily unavailable (HTTP {status}). Please try again in a moment."
            ),
        ),
        400..=499 => {
            let message = match detail {
                Some(d) => format!("Request failed (HTTP {status}): {d}"),
                None => format!(
                    "Request failed (HTTP {status}). Check your model selection and try again."
                ),
            };
            ApiError::new(KIND_HTTP, Some(status), message)
        }
        _ => ApiError::new(
            KIND_HTTP,
            Some(status),
            format!("Unexpected response from OpenCode Go (HTTP {status}). Please try again."),
        ),
    }
}

fn embedded_status(value: &Value) -> Option<u16> {
    let candidates = [
        value.get("status"),
        value.get("error").and_then(|e| e.get("status")),
        value.get("error").and_then(|e| e.get("code")),
    ];
    candidates.into_iter().flatten().find_map(|candidate| {
        let code = match candidate {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.trim().parse::<u64>().ok(),
            _ => None,
        }?;
        if (400..=599).contains(&code) {
            Some(code as u16)
        } else {
            None
        }
    })
}

/// Converts an error payload embedded in an SSE stream (HTTP 200) or in a 2xx
/// JSON body into an [`ApiError`]. Returns `None` for ordinary chat chunks.
pub fn map_stream_error_payload(value: &Value) -> Option<ApiError> {
    let payload = parse_error_value(value)?;
    let error_type = payload
        .error_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let detail = payload
        .message
        .as_deref()
        .map(sanitize_server_message)
        .filter(|s| !s.is_empty());

    if let Some(status) = embedded_status(value) {
        return Some(map_http_error(status, None, &value.to_string()));
    }

    let detail_lower = detail.as_deref().unwrap_or("").to_ascii_lowercase();

    let is_entitlement = error_type.contains("entitle")
        || detail_lower.contains("subscription")
        || detail_lower.contains("entitlement")
        || detail_lower.contains("opencode go");
    if is_entitlement {
        return Some(ApiError::new(
            KIND_FORBIDDEN,
            None,
            "OpenCode Go subscription required. Subscribe to Go in the OpenCode Console, then try again.",
        ));
    }

    let is_auth = error_type.contains("auth")
        || error_type.contains("invalid_api_key")
        || error_type.contains("api_key_invalid")
        || detail_lower.contains("invalid api key")
        || detail_lower.contains("unauthorized");
    if is_auth {
        return Some(ApiError::new(
            KIND_UNAUTHORIZED,
            None,
            "Invalid API key. Check your key in Settings, or create a new one in the OpenCode Console.",
        ));
    }

    let is_rate_limit = error_type.contains("rate")
        || error_type.contains("quota")
        || error_type.contains("usage_limit")
        || error_type.contains("usage limit")
        || detail_lower.contains("rate limit")
        || detail_lower.contains("rate_limit")
        || detail_lower.contains("usage limit")
        || detail_lower.contains("quota")
        || detail_lower.contains("too many requests")
        || detail_lower.contains("limit reached")
        || detail_lower.contains("limit exceeded");
    if is_rate_limit {
        return Some(ApiError::new(
            KIND_RATE_LIMITED,
            None,
            "OpenCode Go usage limit reached. Wait for your limit to reset, or check your Go usage in the sidebar.",
        ));
    }

    let is_server = error_type.contains("overload")
        || error_type.contains("server")
        || error_type.contains("unavailable")
        || error_type.contains("internal")
        || error_type.contains("timeout")
        || detail_lower.contains("overloaded")
        || detail_lower.contains("temporarily unavailable")
        || detail_lower.contains("internal server error")
        || detail_lower.contains("timed out");
    if is_server {
        return Some(ApiError::new(
            KIND_SERVER,
            None,
            "OpenCode Go is temporarily unavailable. Please try again in a moment.",
        ));
    }

    let message = match detail {
        Some(d) => format!("OpenCode Go reported an error while generating the response: {d}"),
        None => "OpenCode Go reported an error while generating the response.".to_string(),
    };
    Some(ApiError::new(KIND_STREAM, None, message))
}

/// Maps a transport-level `reqwest` error to a friendly network/timeout error.
pub fn map_reqwest_error(err: &reqwest::Error) -> ApiError {
    if err.is_timeout() {
        ApiError::timeout(
            "The request to OpenCode Go timed out. Check your connection and try again.",
        )
    } else if err.is_connect() {
        ApiError::network(
            "Could not connect to OpenCode Go. Check your internet connection and try again.",
        )
    } else {
        ApiError::network(
            "A network error interrupted the request to OpenCode Go. Check your connection and try again.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_opencode_error_payload() {
        let body = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;
        let payload = parse_error_payload(body).expect("payload");
        assert_eq!(payload.error_type.as_deref(), Some("EntitlementError"));
        assert_eq!(
            payload.message.as_deref(),
            Some("OpenCode Go subscription required.")
        );
    }

    #[test]
    fn parses_alternate_error_shapes() {
        let string_error = parse_error_payload(r#"{"error":"Bad request"}"#).unwrap();
        assert_eq!(string_error.error_type, None);
        assert_eq!(string_error.message.as_deref(), Some("Bad request"));

        let anthropic = parse_error_payload(
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        )
        .unwrap();
        assert_eq!(anthropic.error_type.as_deref(), Some("overloaded_error"));
        assert_eq!(anthropic.message.as_deref(), Some("Overloaded"));

        let code_shape =
            parse_error_payload(r#"{"error":{"code":"rate_limit_exceeded","message":"Slow down"}}"#)
                .unwrap();
        assert_eq!(code_shape.error_type.as_deref(), Some("rate_limit_exceeded"));
        assert_eq!(code_shape.message.as_deref(), Some("Slow down"));
    }

    #[test]
    fn non_error_json_is_not_an_error_payload() {
        assert!(parse_error_payload("").is_none());
        assert!(parse_error_payload("not json").is_none());
        assert!(parse_error_payload(r#"{"choices":[{"delta":{"content":"hi"}}]}"#).is_none());
        assert!(parse_error_payload(r#"{"type":"list","data":[]}"#).is_none());
        assert!(parse_error_payload(r#"{"error":null}"#).is_none());
        assert!(parse_error_payload(r#"{"type":"error"}"#).is_none());
    }

    #[test]
    fn maps_401_to_invalid_key_message() {
        let err = map_http_error(401, None, r#"{"error":{"message":"bad key"}}"#);
        assert_eq!(err.kind, KIND_UNAUTHORIZED);
        assert_eq!(err.status, Some(401));
        assert!(err.message.contains("Invalid API key"));
        assert!(!err.message.contains("bad key"));
    }

    #[test]
    fn maps_403_entitlement_error_to_subscription_message() {
        let body = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;
        let err = map_http_error(403, None, body);
        assert_eq!(err.kind, KIND_FORBIDDEN);
        assert_eq!(err.status, Some(403));
        assert!(err.message.contains("OpenCode Go subscription required"));
    }

    #[test]
    fn maps_plain_403_to_subscription_guidance_without_detail() {
        let err = map_http_error(403, None, "");
        assert_eq!(err.kind, KIND_FORBIDDEN);
        assert!(err.message.contains("subscription required"));
    }

    #[test]
    fn maps_403_with_unrelated_detail_to_access_denied() {
        let err = map_http_error(
            403,
            None,
            r#"{"error":{"type":"PermissionError","message":"Service account keys need Models > Read."}}"#,
        );
        assert_eq!(err.kind, KIND_FORBIDDEN);
        assert!(err.message.contains("Access denied"));
        assert!(err.message.contains("Service account keys need Models > Read."));
    }

    #[test]
    fn maps_429_with_retry_after_seconds() {
        let err = map_http_error(429, Some("45"), r#"{"error":{"type":"RateLimitError","message":"limit"}}"#);
        assert_eq!(err.kind, KIND_RATE_LIMITED);
        assert_eq!(err.status, Some(429));
        assert!(err.message.contains("usage limit reached"));
        assert!(err.message.contains("Retry after 45 seconds."));
    }

    #[test]
    fn maps_429_without_retry_after() {
        let err = map_http_error(429, None, "");
        assert_eq!(err.kind, KIND_RATE_LIMITED);
        assert!(err.message.contains("usage limit reached"));
        assert!(!err.message.contains("Retry after"));
    }

    #[test]
    fn formats_retry_after_variants() {
        assert_eq!(format_retry_after("0").as_deref(), Some("Retry after a moment."));
        assert_eq!(format_retry_after("1").as_deref(), Some("Retry after 1 second."));
        assert_eq!(format_retry_after(" 120 ").as_deref(), Some("Retry after 120 seconds."));
        assert_eq!(format_retry_after(""), None);
        assert_eq!(format_retry_after("   "), None);

        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let header = httpdate::fmt_http_date(when);
        let formatted = format_retry_after(&header).unwrap();
        assert!(formatted.starts_with("Retry after "));
        assert!(formatted.ends_with("GMT."));
    }

    #[test]
    fn maps_5xx_to_temporary_unavailable() {
        for status in [500, 502, 503, 504] {
            let err = map_http_error(status, None, "gateway error");
            assert_eq!(err.kind, KIND_SERVER);
            assert_eq!(err.status, Some(status));
            assert!(err.message.contains("temporarily unavailable"));
            assert!(err.message.contains(&status.to_string()));
        }
    }

    #[test]
    fn maps_other_4xx_with_sanitized_detail() {
        let err = map_http_error(
            400,
            None,
            r#"{"error":{"type":"invalid_request_error","message":"Unknown model:\n  \"foo\"\t(oc_sk_supersecretvalue)"}}"#,
        );
        assert_eq!(err.kind, KIND_HTTP);
        assert_eq!(err.status, Some(400));
        assert!(err.message.contains("HTTP 400"));
        assert!(err.message.contains("Unknown model: \"foo\""));
        assert!(err.message.contains("[redacted]"));
        assert!(!err.message.contains("oc_sk_supersecretvalue"));
    }

    #[test]
    fn redacts_key_like_tokens() {
        assert_eq!(
            redact_key_like_tokens("key oc_sk_abc123 rejected, bye"),
            "key [redacted] rejected, bye"
        );
        assert_eq!(
            redact_key_like_tokens("{\"message\":\"bad oc_sk_xyz\"}"),
            "{\"message\":\"bad [redacted]\"}"
        );
        assert_eq!(redact_key_like_tokens("no keys here"), "no keys here");
    }

    #[test]
    fn stream_error_maps_entitlement_payload() {
        let value: Value = serde_json::from_str(
            r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#,
        )
        .unwrap();
        let err = map_stream_error_payload(&value).unwrap();
        assert_eq!(err.kind, KIND_FORBIDDEN);
        assert_eq!(err.status, None);
        assert!(err.message.contains("subscription required"));
    }

    #[test]
    fn stream_error_maps_rate_limit_type() {
        let value: Value = serde_json::from_str(
            r#"{"error":{"type":"rate_limit_exceeded","message":"try later"}}"#,
        )
        .unwrap();
        let err = map_stream_error_payload(&value).unwrap();
        assert_eq!(err.kind, KIND_RATE_LIMITED);
        assert!(err.message.contains("usage limit reached"));
    }

    #[test]
    fn stream_error_prefers_embedded_http_status() {
        let value: Value =
            serde_json::from_str(r#"{"error":{"code":429,"message":"Too many requests"}}"#).unwrap();
        let err = map_stream_error_payload(&value).unwrap();
        assert_eq!(err.kind, KIND_RATE_LIMITED);
        assert_eq!(err.status, Some(429));
    }

    #[test]
    fn stream_error_does_not_misclassify_generate_as_rate() {
        let value: Value = serde_json::from_str(
            r#"{"error":{"type":"server_error","message":"Failed to generate completion"}}"#,
        )
        .unwrap();
        let err = map_stream_error_payload(&value).unwrap();
        assert_eq!(err.kind, KIND_SERVER);
    }

    #[test]
    fn stream_error_generic_uses_sanitized_detail() {
        let value: Value =
            serde_json::from_str(r#"{"error":{"type":"invalid_request_error","message":"context too long for model"}}"#)
                .unwrap();
        let err = map_stream_error_payload(&value).unwrap();
        assert_eq!(err.kind, KIND_STREAM);
        assert!(err.message.contains("context too long for model"));
    }

    #[test]
    fn stream_error_ignores_regular_chunks() {
        let content: Value =
            serde_json::from_str(r#"{"id":"x","choices":[{"delta":{"content":"Hello"}}]}"#).unwrap();
        assert!(map_stream_error_payload(&content).is_none());

        let usage: Value =
            serde_json::from_str(r#"{"choices":[],"usage":{"prompt_tokens":1}}"#).unwrap();
        assert!(map_stream_error_payload(&usage).is_none());

        let role: Value =
            serde_json::from_str(r#"{"choices":[{"delta":{"role":"assistant"}}]}"#).unwrap();
        assert!(map_stream_error_payload(&role).is_none());
    }

    #[test]
    fn api_error_serializes_with_kind_status_message() {
        let err = ApiError::new(KIND_NETWORK, None, "offline");
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["kind"], "network");
        assert!(json["status"].is_null());
        assert_eq!(json["message"], "offline");
    }
}
