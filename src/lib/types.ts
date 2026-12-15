export type Role = "user" | "assistant";

export interface ProviderMessage {
  role: Role;
  content: string;
}

export interface ModelInfo {
  id: string;
  name?: string;
}

export interface ChatMessage {
  id: string;
  role: Role;
  content: string;
  reasoning?: string;
  createdAt: number;
  model?: string;
  error?: string;
}

export interface Conversation {
  id: string;
  title: string;
  sessionId: string;
  model: string;
  messages: ChatMessage[];
  createdAt: number;
  updatedAt: number;
}

export interface StoredState {
  version: 1;
  conversations: Conversation[];
  activeId: string | null;
  selectedModel: string;
}

export interface StreamingState {
  conversationId: string;
  requestId: string;
  messageId: string;
}

export interface ApiErrorShape {
  kind: string;
  status: number | null;
  message: string;
}

export interface UsageMeter {
  status?: string;
  percent?: number;
  resetsAt?: string;
  resets_at?: string;
}

export interface UsageResponse {
  usage?: {
    rolling?: UsageMeter;
    weekly?: UsageMeter;
    monthly?: UsageMeter;
  };
}

export interface NormalizedUsageMeter {
  status: "ok" | "rate-limited" | "unknown";
  percent: number;
  resetsAt: string | null;
}

export interface NormalizedUsage {
  rolling: NormalizedUsageMeter | null;
  weekly: NormalizedUsageMeter | null;
  monthly: NormalizedUsageMeter | null;
}

export type NormalizedStreamEvent =
  | { kind: "delta"; content: string }
  | { kind: "reasoning"; content: string }
  | { kind: "done" }
  | { kind: "error"; message: string };
