/**
 * Pure helpers for showing which model produced an answer.
 *
 * Kept separate from the console components so they can be unit tested
 * without a React runtime.
 */

/**
 * Format a stored model key for display.
 *
 * The stored key may be a bare model name (`qwen3:8b`) or a provider-qualified
 * one (`ollama::qwen3:8b`, `openai::gpt-5`). The badge shows the model, not
 * the plumbing — the provider is in the tooltip.
 *
 * Returns an empty string when there is no model to show, so the badge can be
 * skipped entirely rather than rendering an empty pill.
 */
export function formatModelLabel(model: string | null | undefined): string {
  const trimmed = (model ?? "").trim();
  if (!trimmed) {
    return "";
  }

  // A provider-qualified key is `provider::model`. Only the model is shown.
  const separator = trimmed.indexOf("::");
  const name = separator >= 0 ? trimmed.slice(separator + 2).trim() : trimmed;

  return name;
}

/**
 * The full model key, for the badge's tooltip.
 *
 * Falls back to the display label when the key is not provider-qualified.
 */
export function formatModelTitle(model: string | null | undefined): string {
  const trimmed = (model ?? "").trim();
  if (!trimmed) {
    return "";
  }

  const separator = trimmed.indexOf("::");
  if (separator < 0) {
    return trimmed;
  }

  const provider = trimmed.slice(0, separator).trim();
  const name = trimmed.slice(separator + 2).trim();
  return provider && name ? `${name} · ${provider}` : name || provider;
}

/**
 * Format a selected model key for the empty-console readiness badge.
 *
 * Local Ollama models are tagged with `· Local`; external providers show just
 * the model name. Returns an empty string when no model is selected.
 */
export function formatReadinessModelLabel(
  model: string | null | undefined
): string {
  const trimmed = (model ?? "").trim();
  const label = formatModelLabel(trimmed);
  if (!label) {
    return "";
  }

  const separator = trimmed.indexOf("::");
  const provider = separator >= 0 ? trimmed.slice(0, separator).trim() : "";
  return provider === "ollama" || provider === "colibri"
    ? `${label} · Local`
    : label;
}
