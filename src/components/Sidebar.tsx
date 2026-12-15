import { formatRelativeTime, formatResetTime } from "../lib/format";
import type { Conversation, NormalizedUsage, NormalizedUsageMeter } from "../lib/types";
import { LogoMark, PlusIcon, RefreshIcon, SettingsIcon, TrashIcon } from "./Icons";

interface SidebarProps {
  conversations: Conversation[];
  activeId: string | null;
  onSelect: (id: string) => void;
  onNew: () => void;
  onDelete: (id: string) => void;
  keySaved: boolean | null;
  onOpenSettings: () => void;
  usage: NormalizedUsage | null;
  usageLoading: boolean;
  usageError: string | null;
  onRefreshUsage: () => void;
  streamingConversationId: string | null;
}

function UsageRow({ label, meter }: { label: string; meter: NormalizedUsageMeter }) {
  const limited = meter.status === "rate-limited";
  const reset = formatResetTime(meter.resetsAt);
  return (
    <div className={`usage-row${limited ? " is-limited" : ""}`}>
      <div className="usage-row-head">
        <span>{label}</span>
        <span>{meter.percent}%</span>
      </div>
      <div className="usage-track" role="progressbar" aria-label={`${label} usage`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={meter.percent}>
        <div className="usage-fill" style={{ width: `${meter.percent}%` }} />
      </div>
      {reset && <div className="usage-reset">{limited ? "Limit reached · " : ""}{reset}</div>}
    </div>
  );
}

export function Sidebar({
  conversations,
  activeId,
  onSelect,
  onNew,
  onDelete,
  keySaved,
  onOpenSettings,
  usage,
  usageLoading,
  usageError,
  onRefreshUsage,
  streamingConversationId
}: SidebarProps) {
  const sorted = [...conversations].sort((a, b) => b.updatedAt - a.updatedAt);
  const meters = usage ? [
    ["5-hour", usage.rolling],
    ["Weekly", usage.weekly],
    ["Monthly", usage.monthly]
  ].filter((entry): entry is [string, NormalizedUsageMeter] => entry[1] !== null) : [];

  return (
    <aside className="sidebar">
      <div className="brand">
        <LogoMark size={36} />
        <div>
          <div className="brand-title">OpenCode Go</div>
          <div className="brand-subtitle">Desktop chat</div>
        </div>
      </div>

      <button className="new-chat-button" type="button" onClick={onNew}>
        <PlusIcon size={17} />
        New chat
      </button>

      <div className="sidebar-section-label">Conversations</div>
      <nav className="conversation-list" aria-label="Conversations">
        {sorted.map((conversation) => {
          const active = conversation.id === activeId;
          const isStreaming = streamingConversationId === conversation.id;
          const lastMessage = conversation.messages[conversation.messages.length - 1];
          const preview = lastMessage?.content.replace(/\s+/g, " ").trim().slice(0, 64) || "No messages yet";
          return (
            <div key={conversation.id} className={`conversation-row${active ? " is-active" : ""}`}>
              <button
                type="button"
                className="conversation-select"
                aria-current={active ? "page" : undefined}
                onClick={() => onSelect(conversation.id)}
              >
                <span className="conversation-title">
                  {isStreaming && <span className="live-dot" aria-label="Streaming" />}
                  {conversation.title}
                </span>
                <span className="conversation-preview">{preview}</span>
                <span className="conversation-meta">{formatRelativeTime(conversation.updatedAt)}</span>
              </button>
              <button
                type="button"
                className="icon-button conversation-delete"
                aria-label={`Delete ${conversation.title}`}
                title="Delete conversation"
                disabled={isStreaming}
                onClick={() => onDelete(conversation.id)}
              >
                <TrashIcon size={15} />
              </button>
            </div>
          );
        })}
      </nav>

      <div className="sidebar-spacer" />

      <section className="usage-card" aria-label="Go usage">
        <div className="usage-card-head">
          <span>Go usage</span>
          <button
            type="button"
            className="icon-button small"
            aria-label="Refresh usage"
            title="Refresh usage"
            onClick={onRefreshUsage}
            disabled={!keySaved || usageLoading}
          >
            <RefreshIcon size={14} className={usageLoading ? "spin" : undefined} />
          </button>
        </div>
        {!keySaved ? (
          <p className="usage-empty">Add an API key to see your 5-hour, weekly and monthly limits.</p>
        ) : usageError ? (
          <p className="usage-empty usage-error">{usageError}</p>
        ) : meters.length ? (
          meters.map(([label, meter]) => <UsageRow key={label} label={label} meter={meter} />)
        ) : (
          <p className="usage-empty">{usageLoading ? "Checking usage…" : "Usage unavailable right now."}</p>
        )}
      </section>

      <button type="button" className="settings-button" onClick={onOpenSettings}>
        <span className={`status-dot${keySaved ? " is-on" : ""}`} />
        <span className="settings-button-text">
          <strong>{keySaved ? "API key saved" : keySaved === null ? "Checking key…" : "Add API key"}</strong>
          <small>{keySaved ? "Stored in OS keychain" : "Required for Go models"}</small>
        </span>
        <SettingsIcon size={17} />
      </button>
    </aside>
  );
}
