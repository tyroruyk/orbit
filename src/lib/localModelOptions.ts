import type { LocalModelOptions } from "./types";

const STORAGE_KEY = "orbit_local_model_options_v1";

export const DEFAULT_LOCAL_MODEL_OPTIONS: LocalModelOptions = {
  temperature: 0.2,
  contextLength: 0,
  maxOutputTokens: 0,
  keepAlive: "15m",
};

const KEEP_ALIVE_VALUES = new Set<LocalModelOptions["keepAlive"]>([
  "0",
  "5m",
  "15m",
  "1h",
  "24h",
]);

export function normalizeLocalModelOptions(
  value: unknown
): LocalModelOptions {
  if (!value || typeof value !== "object") {
    return { ...DEFAULT_LOCAL_MODEL_OPTIONS };
  }
  const raw = value as Partial<LocalModelOptions>;
  const temperature =
    typeof raw.temperature === "number" && Number.isFinite(raw.temperature)
      ? Math.min(2, Math.max(0, raw.temperature))
      : DEFAULT_LOCAL_MODEL_OPTIONS.temperature;
  const contextLength =
    typeof raw.contextLength === "number" &&
    Number.isInteger(raw.contextLength) &&
    raw.contextLength >= 0 &&
    raw.contextLength <= 131_072
      ? raw.contextLength
      : DEFAULT_LOCAL_MODEL_OPTIONS.contextLength;
  const maxOutputTokens =
    typeof raw.maxOutputTokens === "number" &&
    Number.isInteger(raw.maxOutputTokens) &&
    raw.maxOutputTokens >= 0 &&
    raw.maxOutputTokens <= 131_072
      ? raw.maxOutputTokens
      : DEFAULT_LOCAL_MODEL_OPTIONS.maxOutputTokens;
  const keepAlive = KEEP_ALIVE_VALUES.has(
    raw.keepAlive as LocalModelOptions["keepAlive"]
  )
    ? (raw.keepAlive as LocalModelOptions["keepAlive"])
    : DEFAULT_LOCAL_MODEL_OPTIONS.keepAlive;
  return { temperature, contextLength, maxOutputTokens, keepAlive };
}

export function loadLocalModelOptions(): Record<string, LocalModelOptions> {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return {};
    }
    return Object.fromEntries(
      Object.entries(parsed).map(([key, value]) => [
        key,
        normalizeLocalModelOptions(value),
      ])
    );
  } catch {
    return {};
  }
}

export function saveLocalModelOptions(
  optionsByModel: Record<string, LocalModelOptions>
): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(optionsByModel));
  } catch {
    // Ignore storage quota errors.
  }
}
