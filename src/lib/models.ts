import type { ModelInfo } from "./types";

export const GO_ENDPOINT = "https://opencode.ai/inference/go/openai/v1/chat/completions";
export const GO_MODELS_ENDPOINT = "https://opencode.ai/inference/go/v1/models";
export const GO_USAGE_ENDPOINT = "https://opencode.ai/inference/go/v1/usage";
export const DEFAULT_MODEL = "deepseek-v4.1-flash";

export const FALLBACK_GO_MODELS: ModelInfo[] = [
  { id: "deepseek-v4.1-flash", name: "DeepSeek V4.1 Flash" },
  { id: "glm-5.3-flash", name: "GLM-5.3 Flash" },
  { id: "kimi-k3", name: "Kimi K3" },
  { id: "gpt-5.6-luna", name: "GPT-5.6 Luna" },
  { id: "claude-haiku-5-5", name: "Claude Haiku 5.5" },
  { id: "minimax-m3", name: "MiniMax M3" }
];

export function formatModelLabel(model: ModelInfo): string {
  return model.name?.trim() || model.id;
}

export function mergeModelOptions(fetched: ModelInfo[], selectedModel: string): { models: ModelInfo[]; usingFallback: boolean } {
  const cleaned = fetched
    .filter((model) => model && typeof model.id === "string" && model.id.trim())
    .map((model) => ({ id: model.id.trim(), name: model.name?.trim() || undefined }));
  const seen = new Set<string>();
  const deduped = cleaned.filter((model) => {
    if (seen.has(model.id)) return false;
    seen.add(model.id);
    return true;
  });
  const base = deduped.length ? deduped : FALLBACK_GO_MODELS;
  const selected = selectedModel.trim();
  const models = selected && !base.some((model) => model.id === selected)
    ? [{ id: selected, name: selected }, ...base]
    : base;
  return { models, usingFallback: deduped.length === 0 };
}
