import { useEffect, useRef } from "react";
import type { KeyboardEvent } from "react";
import { KeyIcon, SendIcon, StopIcon } from "./Icons";

interface ComposerProps {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  onStop: () => void;
  streaming: boolean;
  stopping: boolean;
  needsKey: boolean;
  onOpenSettings: () => void;
}

export function Composer({ value, onChange, onSend, onStop, streaming, stopping, needsKey, onOpenSettings }: ComposerProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const element = textareaRef.current;
    if (!element) return;
    element.style.height = "auto";
    element.style.height = `${Math.min(element.scrollHeight, 220)}px`;
  }, [value]);

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (!streaming && value.trim()) onSend();
    }
  }

  return (
    <div className="composer-wrap">
      {needsKey && (
        <div className="composer-hint">
          <KeyIcon size={14} />
          <span>Add your OpenCode Go API key to start chatting.</span>
          <button type="button" className="link-button" onClick={onOpenSettings}>Add key</button>
        </div>
      )}
      <div className={`composer${streaming ? " is-streaming" : ""}`}>
        <textarea
          ref={textareaRef}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={handleKeyDown}
          rows={1}
          placeholder={needsKey ? "Add an API key to begin…" : "Message OpenCode Go…"}
          aria-label="Message"
          spellCheck
        />
        {streaming ? (
          <button
            type="button"
            className="send-button stop"
            aria-label="Stop generating"
            title="Stop generating"
            onClick={onStop}
            disabled={stopping}
          >
            <StopIcon size={17} />
          </button>
        ) : (
          <button
            type="button"
            className="send-button"
            aria-label="Send message"
            title="Send message (Enter)"
            onClick={onSend}
            disabled={!value.trim()}
          >
            <SendIcon size={18} />
          </button>
        )}
      </div>
      <div className="composer-foot">
        <span>Enter to send · Shift+Enter for a new line</span>
        <span>OpenCode Go endpoint</span>
      </div>
    </div>
  );
}
