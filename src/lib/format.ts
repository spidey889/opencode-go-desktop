import type { NormalizedUsage, NormalizedUsageMeter, UsageMeter, UsageResponse } from "./types";

export function formatRelativeTime(timestamp: number, now = Date.now()): string {
  const diffSeconds = Math.max(0, Math.floor((now - timestamp) / 1000));
  if (diffSeconds < 60) return "just now";
  const minutes = Math.floor(diffSeconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}d ago`;
  return new Date(timestamp).toLocaleDateString();
}

export function formatResetTime(iso: string | null, now = Date.now()): string | null {
  if (!iso) return null;
  const timestamp = Date.parse(iso);
  if (!Number.isFinite(timestamp)) return null;
  const diffMs = timestamp - now;
  if (diffMs <= 0) return "resetting now";
  const totalMinutes = Math.ceil(diffMs / 60000);
  if (totalMinutes < 60) return `resets in ${totalMinutes}m`;
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (hours < 24) return minutes ? `resets in ${hours}h ${minutes}m` : `resets in ${hours}h`;
  const days = Math.floor(hours / 24);
  const remainingHours = hours % 24;
  return remainingHours ? `resets in ${days}d ${remainingHours}h` : `resets in ${days}d`;
}

function normalizeMeter(meter: UsageMeter | undefined): NormalizedUsageMeter | null {
  if (!meter || typeof meter !== "object") return null;
  const rawPercent = Number(meter.percent);
  const percent = Number.isFinite(rawPercent) ? Math.max(0, Math.min(100, Math.round(rawPercent))) : 0;
  const status = meter.status === "rate-limited" ? "rate-limited" : meter.status === "ok" ? "ok" : "unknown";
  const resetsAt = typeof meter.resetsAt === "string" ? meter.resetsAt : typeof meter.resets_at === "string" ? meter.resets_at : null;
  return { status, percent, resetsAt };
}

export function normalizeUsage(response: UsageResponse | null | undefined): NormalizedUsage | null {
  const usage = response?.usage;
  if (!usage || typeof usage !== "object") return null;
  const rolling = normalizeMeter(usage.rolling);
  const weekly = normalizeMeter(usage.weekly);
  const monthly = normalizeMeter(usage.monthly);
  if (!rolling && !weekly && !monthly) return null;
  return { rolling, weekly, monthly };
}

export function formatError(error: unknown): string {
  if (!error) return "Something went wrong.";
  if (typeof error === "string") {
    const trimmed = error.trim();
    if (trimmed.startsWith("{") && trimmed.endsWith("}")) {
      try {
        const parsed = JSON.parse(trimmed) as { message?: unknown; error?: { message?: unknown } };
        if (typeof parsed.message === "string") return parsed.message;
        if (typeof parsed.error?.message === "string") return parsed.error.message;
      } catch {
        // Fall through to the plain string.
      }
    }
    return trimmed || "Something went wrong.";
  }
  if (typeof error === "object" && "message" in error && typeof (error as { message?: unknown }).message === "string") {
    return (error as { message: string }).message;
  }
  return "Something went wrong.";
}
