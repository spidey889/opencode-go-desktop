import { useEffect, useRef, useState } from "react";
import type { ChatMessage, Conversation, StreamingState } from "../lib/types";
import { ExternalLink } from "./ExternalLink";
import { CheckIcon, CopyIcon, KeyIcon, LogoMark } from "./Icons";
import { Markdown } from "./Markdown";

interface ChatPaneProps {
  conversation: Conversation | null;
  keySaved: boolean | null;
  streaming: StreamingState | null;
  stopping: boolean;
  onRetry: (conversationId: string, messageId: string) => void;
  onOpenSettings: () => void;
  onExamplePrompt: (prompt: string) => void;
}

const EXAMPLE_PROMPTS = [
  "Explain how OpenCode Go session routing and prompt caching work together.",
  "Write a small TypeScript debounce helper with cancellation and tests.",
  "Compare JWT access tokens with opaque session tokens for a desktop app."
];

function MessageItem({
  message,
  isStreaming,
  onRetry,
  conversationId
}: {
  message: ChatMessage;
  isStreaming: boolean;
  onRetry?: (conversationId: string, messageId: string) => void;
  conversationId: string;
}) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => () => {
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
  }, []);

  async function handleCopy() {
    if (!message.content || !navigator.clipboard) return;
    try {
      await navigator.clipboard.writeText(message.content);
      setCopied(true);
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard access can be blocked; leave the button state unchanged.
    }
  }

  if (message.role === "user") {
    return (
      <div className="message-row user">
        <div className="message-bubble user-bubble">
          <div className="user-text">{message.content}</div>
        </div>
      </div>
    );
  }

  const showTypingDots = isStreaming && !message.content && !message.reasoning;
  return (
    <div className="message-row assistant">
      <div className="assistant-avatar"><LogoMark size={26} /></div>
      <div className="assistant-content">
        <div className="message-meta">
          <span>OpenCode Go</span>
          {message.model && <span className="model-chip">{message.model}</span>}
        </div>
        {message.reasoning && (
          <details className="reasoning-block">
            <summary>Reasoning</summary>
            <div className="reasoning-text">{message.reasoning}</div>
          </details>
        )}
        {message.content && <Markdown content={message.content} />}
        {showTypingDots && (
          <div className="typing-dots" aria-label="Generating response">
            <span /><span /><span />
          </div>
        )}
        {isStreaming && message.content && <span className="streaming-cursor" aria-hidden="true" />}
        {message.error && (
          <div className="message-error" role="alert">
            <div>
              <strong>Request failed</strong>
              <p>{message.error}</p>
            </div>
            {onRetry && (
              <button type="button" className="secondary-button" onClick={() => onRetry(conversationId, message.id)}>
                Retry
              </button>
            )}
          </div>
        )}
        {message.content && !isStreaming && (
          <div className="message-actions">
            <button type="button" className="ghost-button" onClick={handleCopy} aria-label="Copy response">
              {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
              {copied ? "Copied" : "Copy"}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function SetupCard({ onOpenSettings }: { onOpenSettings: () => void }) {
  return (
    <div className="empty-state">
      <div className="empty-icon"><KeyIcon size={28} /></div>
      <h1>Connect OpenCode Go</h1>
      <p className="empty-subtitle">This desktop client talks only to the documented Go endpoint, with your key stored in the OS keychain.</p>
      <div className="setup-steps">
        <div className="setup-step">
          <span>1</span>
          <div>
            <strong>Subscribe to OpenCode Go</strong>
            <p>Use Go, Go Plus or Go Teams on the workspace that owns your API key.</p>
          </div>
        </div>
        <div className="setup-step">
          <span>2</span>
          <div>
            <strong>Create a workspace API key</strong>
            <p>Copy an <code>oc_sk_...</code> key from OpenCode Console.</p>
          </div>
        </div>
        <div className="setup-step">
          <span>3</span>
          <div>
            <strong>Save it here</strong>
            <p>The key goes straight into your OS keychain and stays inside the Rust backend.</p>
          </div>
        </div>
      </div>
      <button type="button" className="primary-button large" onClick={onOpenSettings}>Add API key</button>
      <p className="empty-footnote">Need a subscription? Visit <ExternalLink href="https://opencode.ai/console/go">opencode.ai/console/go</ExternalLink>.</p>
    </div>
  );
}

function Welcome({ onExamplePrompt }: { onExamplePrompt: (prompt: string) => void }) {
  return (
    <div className="empty-state welcome">
      <div className="welcome-mark"><LogoMark size={52} /></div>
      <h1>How can I help?</h1>
      <p className="empty-subtitle">Streaming chat over OpenCode Go, with one stable session per conversation.</p>
      <div className="prompt-grid">
        {EXAMPLE_PROMPTS.map((prompt) => (
          <button key={prompt} type="button" className="prompt-card" onClick={() => onExamplePrompt(prompt)}>
            {prompt}
          </button>
        ))}
      </div>
    </div>
  );
}

export function ChatPane({
  conversation,
  keySaved,
  streaming,
  stopping,
  onRetry,
  onOpenSettings,
  onExamplePrompt
}: ChatPaneProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const bottomRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const activeConversationId = conversation?.id ?? null;
  const messages = conversation?.messages ?? [];

  useEffect(() => {
    stickRef.current = true;
    const element = scrollRef.current;
    if (element) element.scrollTop = element.scrollHeight;
  }, [activeConversationId]);

  useEffect(() => {
    if (stickRef.current) bottomRef.current?.scrollIntoView({ block: "end" });
  }, [messages, streaming?.messageId, activeConversationId]);

  function handleScroll() {
    const element = scrollRef.current;
    if (!element) return;
    stickRef.current = element.scrollHeight - element.scrollTop - element.clientHeight < 140;
  }

  if (!conversation) return <div className="chat-scroll" />;

  const activeStreaming = streaming?.conversationId === conversation.id;
  return (
    <div className="chat-scroll" ref={scrollRef} onScroll={handleScroll}>
      {messages.length === 0 ? (
        keySaved ? <Welcome onExamplePrompt={onExamplePrompt} /> : <SetupCard onOpenSettings={onOpenSettings} />
      ) : (
        <div className="message-list">
          {messages.map((message, index) => (
            <MessageItem
              key={message.id}
              message={message}
              conversationId={conversation.id}
              isStreaming={Boolean(activeStreaming && streaming?.messageId === message.id && !stopping)}
              onRetry={index === messages.length - 1 ? onRetry : undefined}
            />
          ))}
        </div>
      )}
      <div ref={bottomRef} />
    </div>
  );
}
