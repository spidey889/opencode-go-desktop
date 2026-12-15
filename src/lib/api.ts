import { Channel, invoke } from "@tauri-apps/api/core";
import { formatError, normalizeUsage } from "./format";
import type {
  ApiErrorShape,
  ModelInfo,
  NormalizedStreamEvent,
  NormalizedUsage,
  ProviderMessage,
  UsageResponse
} from "./types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function requireTauri(): void {
  if (!isTauriRuntime()) {
    throw { kind: "runtime", status: null, message: "Run OpenCode Go Desktop inside the Tauri app (npm run tauri dev)." } satisfies ApiErrorShape;
  }
}

export function toApiError(error: unknown): ApiErrorShape {
  if (error && typeof error === "object") {
    const raw = error as Record<string, unknown>;
    const message = formatError(error);
    const status = typeof raw.status === "number" ? raw.status : null;
    const kind = typeof raw.kind === "string" ? raw.kind : "error";
    return { kind, status, message };
  }
  return { kind: "error", status: null, message: formatError(error) };
}

export function isCancellation(error: unknown): boolean {
  const normalized = toApiError(error);
  return normalized.kind === "cancelled" || /cancel/i.test(normalized.message);
}

export async function hasApiKey(): Promise<boolean> {
  requireTauri();
  return Boolean(await invoke<boolean>("has_api_key"));
}

export async function saveApiKey(apiKey: string): Promise<void> {
  requireTauri();
  await invoke("save_api_key", { apiKey });
}

export async function clearApiKey(): Promise<void> {
  requireTauri();
  await invoke("clear_api_key");
}

export function isSafeExternalUrl(url: string): boolean {
  try {
    const parsed = new URL(url);
    return (parsed.protocol === "https:" || parsed.protocol === "http:") && !parsed.username && !parsed.password;
  } catch {
    return false;
  }
}

export async function openExternal(url: string): Promise<void> {
  if (!isSafeExternalUrl(url)) {
    throw new Error("Only http and https links can be opened.");
  }
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  try {
    await invoke("open_external_url", { url });
  } catch (error) {
    throw toApiError(error);
  }
}

function normalizeModelList(payload: unknown): ModelInfo[] {
  const list = Array.isArray(payload)
    ? payload
    : payload && typeof payload === "object" && Array.isArray((payload as { data?: unknown }).data)
      ? (payload as { data: unknown[] }).data
      : [];
  const models: ModelInfo[] = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const raw = item as Record<string, unknown>;
    if (typeof raw.id !== "string" || !raw.id.trim()) continue;
    models.push({ id: raw.id.trim(), name: typeof raw.name === "string" && raw.name.trim() ? raw.name.trim() : undefined });
  }
  return models;
}

export async function fetchModels(): Promise<ModelInfo[]> {
  requireTauri();
  try {
    const response = await invoke<unknown>("fetch_models");
    return normalizeModelList(response);
  } catch (error) {
    throw toApiError(error);
  }
}

export async function fetchUsage(): Promise<NormalizedUsage | null> {
  requireTauri();
  try {
    const response = await invoke<UsageResponse>("fetch_usage");
    return normalizeUsage(response);
  } catch (error) {
    throw toApiError(error);
  }
}

export function normalizeStreamEvent(raw: unknown): NormalizedStreamEvent | null {
  if (!raw || typeof raw !== "object") return null;
  const event = raw as Record<string, unknown>;
  const kind = String(event.type ?? event.event ?? event.kind ?? "").toLowerCase();
  const nested = event.delta && typeof event.delta === "object" ? (event.delta as Record<string, unknown>) : null;
  const content = typeof event.content === "string"
    ? event.content
    : typeof event.text === "string"
      ? event.text
      : typeof nested?.content === "string"
        ? nested.content
        : typeof event.data === "string"
          ? event.data
          : "";
  if (kind.includes("reason")) return { kind: "reasoning", content };
  if (kind.includes("delta") || kind === "content") return { kind: "delta", content };
  if (kind.includes("done") || kind.includes("finish")) return { kind: "done" };
  if (kind.includes("error")) {
    return { kind: "error", message: formatError(event.error ?? event.message ?? raw) };
  }
  return null;
}

export interface StreamChatRequest {
  requestId: string;
  sessionId: string;
  model: string;
  messages: ProviderMessage[];
}

export interface StreamChatHandlers {
  onDelta?: (content: string) => void;
  onReasoning?: (content: string) => void;
  onDone?: () => void;
  onError?: (message: string) => void;
}

export async function streamChat(request: StreamChatRequest, handlers: StreamChatHandlers): Promise<void> {
  requireTauri();
  const channel = new Channel<unknown>();
  let streamError: string | null = null;
  let sawDone = false;
  channel.onmessage = (message) => {
    const event = normalizeStreamEvent(message);
    if (!event) return;
    if (event.kind === "delta") handlers.onDelta?.(event.content);
    else if (event.kind === "reasoning") handlers.onReasoning?.(event.content);
    else if (event.kind === "done") {
      sawDone = true;
      handlers.onDone?.();
    } else if (event.kind === "error") {
      streamError = event.message;
      handlers.onError?.(event.message);
    }
  };
  try {
    // `ChatRequest` uses camelCase fields; snake_case aliases are accepted too.
    const requestPayload = {
      requestId: request.requestId,
      sessionId: request.sessionId,
      model: request.model,
      messages: request.messages
    };
    await invoke("stream_chat", { request: requestPayload, onEvent: channel });
    if (streamError) throw { kind: "provider", status: null, message: streamError } satisfies ApiErrorShape;
    if (!sawDone) handlers.onDone?.();
  } catch (error) {
    throw toApiError(error);
  }
}

export async function cancelChat(requestId: string): Promise<void> {
  requireTauri();
  try {
    await invoke("cancel_chat", { requestId });
  } catch (error) {
    throw toApiError(error);
  }
}
