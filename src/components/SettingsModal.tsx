import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { ExternalLink } from "./ExternalLink";
import { formatError } from "../lib/format";
import { CloseIcon, KeyIcon } from "./Icons";

interface SettingsModalProps {
  keySaved: boolean | null;
  onClose: () => void;
  onSave: (apiKey: string) => Promise<void>;
  onClear: () => Promise<void>;
}

const CONSOLE_URL = "https://opencode.ai/console";
const GO_URL = "https://opencode.ai/console/go";
const DOCS_URL = "https://opencode.ai/docs/console/harnesses/";

export function SettingsModal({ keySaved, onClose, onSave, onClear }: SettingsModalProps) {
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    if (!apiKey.trim() || saving) return;
    setSaving(true);
    setError(null);
    try {
      await onSave(apiKey.trim());
      setApiKey("");
      onClose();
    } catch (caught) {
      const message = formatError(caught);
      setError(message === "Something went wrong." ? "Could not save the API key." : message);
    } finally {
      setSaving(false);
    }
  }

  async function handleClear() {
    if (clearing) return;
    setClearing(true);
    setError(null);
    try {
      await onClear();
    } catch (caught) {
      const message = formatError(caught);
      setError(message === "Something went wrong." ? "Could not remove the API key." : message);
    } finally {
      setClearing(false);
    }
  }

  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div className="modal" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <div className="modal-head">
          <div>
            <h2 id="settings-title">OpenCode Go settings</h2>
            <p>Connect a workspace API key with an active Go, Go Plus or Go Teams subscription.</p>
          </div>
          <button type="button" className="icon-button" aria-label="Close settings" onClick={onClose}>
            <CloseIcon size={18} />
          </button>
        </div>

        <div className={`key-status-card${keySaved ? " is-saved" : ""}`}>
          <span className={`status-dot${keySaved ? " is-on" : ""}`} />
          <div>
            <strong>{keySaved ? "API key saved" : "No API key saved"}</strong>
            <span>{keySaved ? "The key is stored in your operating system keychain and stays in the Rust backend." : "Add a key to fetch models and stream chats."}</span>
          </div>
        </div>

        <form onSubmit={handleSubmit} className="settings-form">
          <label htmlFor="api-key">{keySaved ? "Replace API key" : "API key"}</label>
          <div className="key-input-row">
            <div className="key-input-wrap">
              <KeyIcon size={17} />
              <input
                ref={inputRef}
                id="api-key"
                type={showKey ? "text" : "password"}
                value={apiKey}
                onChange={(event) => setApiKey(event.target.value)}
                placeholder="oc_sk_..."
                autoComplete="off"
                spellCheck={false}
              />
            </div>
            <button type="button" className="secondary-button" onClick={() => setShowKey((current) => !current)}>
              {showKey ? "Hide" : "Show"}
            </button>
          </div>
          {error && <div className="form-error" role="alert">{error}</div>}
          <div className="settings-actions">
            <button type="submit" className="primary-button" disabled={!apiKey.trim() || saving}>
              {saving ? "Saving…" : keySaved ? "Replace key" : "Save key"}
            </button>
            {keySaved && (
              <button type="button" className="danger-button" onClick={handleClear} disabled={clearing}>
                {clearing ? "Removing…" : "Remove key"}
              </button>
            )}
          </div>
        </form>

        <div className="settings-info">
          <h3>How requests work</h3>
          <ul>
            <li>Uses the documented Go endpoint <code>opencode.ai/inference/go</code> only.</li>
            <li>Sends its own app user agent and a stable <code>x-opencode-session</code> ID for each conversation.</li>
            <li>Free-tier chat models are intentionally not used.</li>
          </ul>
          <div className="settings-links">
            <ExternalLink href={GO_URL}>OpenCode Go plans</ExternalLink>
            <ExternalLink href={CONSOLE_URL}>Console</ExternalLink>
            <ExternalLink href={DOCS_URL}>API docs</ExternalLink>
          </div>
        </div>
      </div>
    </div>
  );
}
