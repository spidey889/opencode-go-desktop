import { describe, expect, it } from "vitest";
import { isSafeExternalUrl, normalizeStreamEvent, toApiError } from "./api";
import { formatError, formatRelativeTime, formatResetTime, normalizeUsage } from "./format";
import { DEFAULT_MODEL, FALLBACK_GO_MODELS, formatModelLabel, mergeModelOptions } from "./models";
import { createSessionId, isValidSessionId } from "./session";
import { STORAGE_KEY, createConversation, loadState, sanitizeState, saveState, titleFromText } from "./storage";

function memoryStorage(initial?: string) {
  let value = initial ?? null;
  let lastKey: string | null = null;
  return {
    getItem: (key: string) => { lastKey = key; return value; },
    setItem: (key: string, next: string) => { lastKey = key; value = next; },
    dump: () => value,
    lastKey: () => lastKey
  };
}

describe("session IDs", () => {
  it("creates ses_ IDs with 32 lowercase hex characters", () => {
    const id = createSessionId();
    expect(id).toMatch(/^ses_[0-9a-f]{32}$/);
    expect(createSessionId()).not.toBe(id);
  });

  it("validates session IDs strictly", () => {
    expect(isValidSessionId(createSessionId())).toBe(true);
    expect(isValidSessionId("ses_abc")).toBe(false);
    expect(isValidSessionId("chat_12345678")).toBe(false);
    expect(isValidSessionId("ses_bad space here")).toBe(false);
    expect(isValidSessionId(null)).toBe(false);
  });
});

describe("models", () => {
  it("falls back to built-in models when the API list is empty", () => {
    const result = mergeModelOptions([], "custom-model");
    expect(result.usingFallback).toBe(true);
    expect(result.models[0]).toEqual({ id: "custom-model", name: "custom-model" });
    expect(result.models.some((model) => model.id === DEFAULT_MODEL)).toBe(true);
    expect(DEFAULT_MODEL).toBe("kimi-k3");
  });

  it("dedupes fetched models and keeps the selected model", () => {
    const result = mergeModelOptions(
      [
        { id: "kimi-k3", name: "Kimi K3" },
        { id: "kimi-k3", name: "Duplicate" },
        { id: " ", name: "Invalid" },
        { id: "glm-5.3-flash" }
      ],
      "kimi-k3"
    );
    expect(result.usingFallback).toBe(false);
    expect(result.models).toEqual([
      { id: "kimi-k3", name: "Kimi K3" },
      { id: "glm-5.3-flash", name: undefined }
    ]);
    expect(formatModelLabel(result.models[1])).toBe("glm-5.3-flash");
    expect(formatModelLabel(FALLBACK_GO_MODELS[0])).toBe("DeepSeek V4.1 Flash");
  });
});

describe("storage and migration", () => {
  it("derives short conversation titles", () => {
    expect(titleFromText("  hello   world \n")).toBe("hello world");
    expect(titleFromText("")).toBe("New chat");
    const long = titleFromText("x".repeat(200));
    expect(long.length).toBeLessThanOrEqual(56);
    expect(long.endsWith("…")).toBe(true);
  });

  it("sanitizes corrupt or legacy stored state", () => {
    const state = sanitizeState({
      version: 0,
      activeId: "missing",
      selectedModel: "kimi-k3",
      conversations: [
        {
          id: "c1",
          title: "",
          sessionId: "not-a-session",
          model: "",
          createdAt: 100,
          updatedAt: 200,
          messages: [
            { id: "m1", role: "user", content: "hi", createdAt: 100 },
            { id: "m2", role: "system", content: "ignored" },
            { id: "m3", role: "assistant", content: "hello", reasoning: "why", error: "boom" }
          ]
        }
      ]
    });
    expect(state.version).toBe(1);
    expect(state.activeId).toBe("c1");
    expect(state.selectedModel).toBe("kimi-k3");
    const conversation = state.conversations[0];
    expect(conversation.title).toBe("New chat");
    expect(conversation.sessionId).toMatch(/^ses_[0-9a-f]{32}$/);
    expect(conversation.model).toBe(DEFAULT_MODEL);
    expect(conversation.messages).toHaveLength(2);
    expect(conversation.messages[1]).toMatchObject({ role: "assistant", content: "hello", reasoning: "why", error: "boom" });
  });

  it("recovers from malformed JSON and storage errors", () => {
    expect(loadState(memoryStorage("{not json"))).toMatchObject({ version: 1, selectedModel: DEFAULT_MODEL });
    const broken = { getItem: () => { throw new Error("blocked"); } };
    expect(loadState(broken).conversations).toHaveLength(1);
    expect(() => saveState(sanitizeState(null), { setItem: () => { throw new Error("quota"); } })).not.toThrow();
  });

  it("round-trips through the versioned storage key", () => {
    const storage = memoryStorage();
    const conversation = createConversation("kimi-k3", 1000);
    conversation.title = "Saved chat";
    conversation.messages.push({ id: "m1", role: "user", content: "hello", createdAt: 1000 });
    const state = { version: 1 as const, conversations: [conversation], activeId: conversation.id, selectedModel: "kimi-k3" };
    saveState(state, storage);
    expect(storage.lastKey()).toBe(STORAGE_KEY);
    expect(storage.dump()).toContain("Saved chat");
    const loaded = loadState(storage);
    expect(loaded.conversations[0].title).toBe("Saved chat");
    expect(loaded.conversations[0].sessionId).toBe(conversation.sessionId);
    expect(loaded.conversations[0].messages[0].content).toBe("hello");
  });

  it("never persists API key fields from storage objects", () => {
    const state = sanitizeState({
      version: 1,
      apiKey: "oc_sk_should_not_survive",
      conversations: [{ id: "c1", sessionId: createSessionId(), model: "kimi-k3", messages: [] }]
    }) as unknown as Record<string, unknown>;
    expect(state.apiKey).toBeUndefined();
    expect(state.selectedModel).toBe("kimi-k3");
  });
});

describe("formatting", () => {
  it("formats relative and reset times", () => {
    const now = Date.parse("2026-01-01T12:00:00Z");
    expect(formatRelativeTime(now - 10_000, now)).toBe("just now");
    expect(formatRelativeTime(now - 5 * 60_000, now)).toBe("5m ago");
    expect(formatRelativeTime(now - 3 * 3600_000, now)).toBe("3h ago");
    expect(formatResetTime("2026-01-01T12:45:00Z", now)).toBe("resets in 45m");
    expect(formatResetTime("2026-01-01T14:30:00Z", now)).toBe("resets in 2h 30m");
    expect(formatResetTime("2026-01-03T12:00:00Z", now)).toBe("resets in 2d");
    expect(formatResetTime("not-a-date", now)).toBeNull();
  });

  it("normalizes usage payloads defensively", () => {
    expect(normalizeUsage(null)).toBeNull();
    expect(normalizeUsage({ usage: {} })).toBeNull();
    const usage = normalizeUsage({
      usage: {
        rolling: { status: "rate-limited", percent: 140.4, resetsAt: "2026-01-01T13:00:00Z" },
        weekly: { status: "ok", percent: 12.6, resets_at: "2026-01-05T00:00:00Z" },
        monthly: { status: "weird" } as never
      }
    });
    expect(usage).toEqual({
      rolling: { status: "rate-limited", percent: 100, resetsAt: "2026-01-01T13:00:00Z" },
      weekly: { status: "ok", percent: 13, resetsAt: "2026-01-05T00:00:00Z" },
      monthly: { status: "unknown", percent: 0, resetsAt: null }
    });
  });

  it("formats provider and structured errors", () => {
    expect(formatError({ kind: "auth", message: "Invalid API key" })).toBe("Invalid API key");
    expect(formatError('{"error":{"message":"Nested failure"}}')).toBe("Nested failure");
    expect(formatError("plain failure")).toBe("plain failure");
    expect(formatError(undefined)).toBe("Something went wrong.");
    expect(toApiError({ kind: "rate_limit", status: 429, message: "Usage limit reached" })).toEqual({
      kind: "rate_limit",
      status: 429,
      message: "Usage limit reached"
    });
    expect(toApiError("network down")).toEqual({ kind: "error", status: null, message: "network down" });
  });

  it("normalizes stream events across serialization shapes", () => {
    expect(normalizeStreamEvent({ type: "delta", content: "hi" })).toEqual({ kind: "delta", content: "hi" });
    expect(normalizeStreamEvent({ kind: "reasoning", content: "thinking" })).toEqual({ kind: "reasoning", content: "thinking" });
    expect(normalizeStreamEvent({ event: "delta", delta: { content: "nested" } })).toEqual({ kind: "delta", content: "nested" });
    expect(normalizeStreamEvent({ type: "done" })).toEqual({ kind: "done" });
    expect(normalizeStreamEvent({ type: "error", message: "bad" })).toEqual({ kind: "error", message: "bad" });
    expect(normalizeStreamEvent({ type: "unknown" })).toBeNull();
    expect(normalizeStreamEvent(null)).toBeNull();
  });
});

describe("external links", () => {
  it("accepts only http(s) URLs without embedded credentials", () => {
    expect(isSafeExternalUrl("https://opencode.ai/console/go")).toBe(true);
    expect(isSafeExternalUrl("https://console.opencode.ai/go")).toBe(true);
    expect(isSafeExternalUrl("http://localhost:1420/docs")).toBe(true);
    for (const bad of [
      "javascript:alert(1)",
      "file:///C:/Windows/System32/calc.exe",
      "mailto:support@opencode.ai",
      "https://user:pass@opencode.ai/console",
      "not a url",
      ""
    ]) {
      expect(isSafeExternalUrl(bad)).toBe(false);
    }
  });
});
