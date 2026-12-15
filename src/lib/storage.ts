import { createId, createSessionId, isValidSessionId } from "./session";
import type { ChatMessage, Conversation, StoredState } from "./types";
import { DEFAULT_MODEL } from "./models";

export const STORAGE_KEY = "opencode-go-desktop:v1";
const MAX_TITLE_LENGTH = 56;

export function titleFromText(text: string): string {
  const normalized = text.replace(/\s+/g, " ").trim();
  if (!normalized) return "New chat";
  if (normalized.length <= MAX_TITLE_LENGTH) return normalized;
  return `${normalized.slice(0, MAX_TITLE_LENGTH - 1).trimEnd()}…`;
}

export function createConversation(model = DEFAULT_MODEL, now = Date.now()): Conversation {
  return {
    id: createId(),
    title: "New chat",
    sessionId: createSessionId(),
    model: model.trim() || DEFAULT_MODEL,
    messages: [],
    createdAt: now,
    updatedAt: now
  };
}

export function createEmptyState(model = DEFAULT_MODEL): StoredState {
  const conversation = createConversation(model);
  return {
    version: 1,
    conversations: [conversation],
    activeId: conversation.id,
    selectedModel: conversation.model
  };
}

function sanitizeMessage(value: unknown): ChatMessage | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if ((raw.role !== "user" && raw.role !== "assistant") || typeof raw.content !== "string") return null;
  const message: ChatMessage = {
    id: typeof raw.id === "string" && raw.id ? raw.id : createId(),
    role: raw.role,
    content: raw.content,
    createdAt: Number.isFinite(raw.createdAt) ? Number(raw.createdAt) : Date.now()
  };
  if (typeof raw.reasoning === "string" && raw.reasoning) message.reasoning = raw.reasoning;
  if (typeof raw.model === "string" && raw.model) message.model = raw.model;
  if (typeof raw.error === "string" && raw.error) message.error = raw.error;
  return message;
}

function sanitizeConversation(value: unknown): Conversation | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if (!Array.isArray(raw.messages)) return null;
  const messages = raw.messages.map(sanitizeMessage).filter((item): item is ChatMessage => item !== null);
  const now = Date.now();
  const createdAt = Number.isFinite(raw.createdAt) ? Number(raw.createdAt) : now;
  const updatedAt = Number.isFinite(raw.updatedAt) ? Number(raw.updatedAt) : createdAt;
  return {
    id: typeof raw.id === "string" && raw.id ? raw.id : createId(),
    title: typeof raw.title === "string" && raw.title.trim() ? raw.title.trim().slice(0, 80) : "New chat",
    sessionId: isValidSessionId(raw.sessionId) ? raw.sessionId : createSessionId(),
    model: typeof raw.model === "string" && raw.model.trim() ? raw.model.trim() : DEFAULT_MODEL,
    messages,
    createdAt,
    updatedAt
  };
}

export function sanitizeState(value: unknown): StoredState {
  if (!value || typeof value !== "object") return createEmptyState();
  const raw = value as Record<string, unknown>;
  const rawConversations = Array.isArray(raw.conversations) ? raw.conversations : [];
  const conversations = rawConversations
    .map(sanitizeConversation)
    .filter((item): item is Conversation => item !== null)
    .slice(0, 100);
  if (!conversations.length) return createEmptyState(typeof raw.selectedModel === "string" ? raw.selectedModel : DEFAULT_MODEL);
  const selectedModel = typeof raw.selectedModel === "string" && raw.selectedModel.trim()
    ? raw.selectedModel.trim()
    : conversations[0].model || DEFAULT_MODEL;
  const activeId = typeof raw.activeId === "string" && conversations.some((conversation) => conversation.id === raw.activeId)
    ? raw.activeId
    : conversations[0].id;
  return { version: 1, conversations, activeId, selectedModel };
}

function defaultStorage(): Storage | undefined {
  try {
    return globalThis.localStorage;
  } catch {
    // Accessing localStorage can throw when storage is blocked or unavailable.
    return undefined;
  }
}

export function loadState(storage: Pick<Storage, "getItem"> | undefined = defaultStorage()): StoredState {
  try {
    if (!storage) return createEmptyState();
    const serialized = storage.getItem(STORAGE_KEY);
    if (!serialized) return createEmptyState();
    return sanitizeState(JSON.parse(serialized));
  } catch {
    return createEmptyState();
  }
}

export function saveState(state: StoredState, storage: Pick<Storage, "setItem"> | undefined = defaultStorage()): void {
  try {
    storage?.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Storage can be full or unavailable; keep the in-memory conversation usable.
  }
}

export function sortByRecent(conversations: Conversation[]): Conversation[] {
  return [...conversations].sort((left, right) => right.updatedAt - left.updatedAt);
}
