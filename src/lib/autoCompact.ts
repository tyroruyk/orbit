/**
 * Pure helpers for the auto-compact setting.
 *
 * The threshold is clamped here so the editor and the backend agree: the
 * backend clamps too, but a number input that silently snaps back is better
 * than one that accepts a value the harness will refuse.
 */

/** The lowest threshold a workspace may set, as a percentage. */
export const MIN_THRESHOLD_PERCENT = 50;

/** The highest threshold a workspace may set, as a percentage. */
export const MAX_THRESHOLD_PERCENT = 95;

/** The threshold used when a workspace has no stored policy. */
export const DEFAULT_THRESHOLD_PERCENT = 75;

/**
 * The auto-compact settings for a workspace.
 *
 * Mirrors the Rust `AutoCompactPolicy`, which serializes in camelCase.
 */
export type AutoCompactPolicy = {
  /** Whether the harness compacts the conversation on its own. */
  enabled: boolean;
  /** The context usage, as a percentage, at which compaction starts. */
  thresholdPercent: number;
};

/** The policy used when a workspace has no stored policy. */
export function defaultAutoCompactPolicy(): AutoCompactPolicy {
  return { enabled: false, thresholdPercent: DEFAULT_THRESHOLD_PERCENT };
}

/**
 * Clamp a threshold into the allowed range.
 *
 * A value that is not a finite number falls back to the default, so a
 * half-typed value in the number input does not become `NaN`.
 */
export function clampAutoCompactThreshold(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_THRESHOLD_PERCENT;
  return Math.min(MAX_THRESHOLD_PERCENT, Math.max(MIN_THRESHOLD_PERCENT, Math.round(value)));
}

/**
 * Normalize a policy that came from the backend or from a form.
 *
 * `enabled` is only true for a literal `true`: a missing or malformed value
 * must not silently switch the setting on.
 */
export function normalizeAutoCompactPolicy(
  policy: Partial<AutoCompactPolicy> | null | undefined
): AutoCompactPolicy {
  return {
    enabled: policy?.enabled === true,
    thresholdPercent: clampAutoCompactThreshold(
      policy?.thresholdPercent ?? DEFAULT_THRESHOLD_PERCENT
    ),
  };
}

/**
 * A short label for the setting.
 */
export function autoCompactLabel(policy: AutoCompactPolicy): string {
  if (!policy.enabled) return "Off";
  return `On · ${policy.thresholdPercent}%`;
}

/**
 * A one-line description of what the setting does.
 */
export function autoCompactDescription(policy: AutoCompactPolicy): string {
  if (!policy.enabled) {
    return "The agent manages its own context. Turn this on to let ORBIT compact the conversation before it runs out of room.";
  }
  return `The harness compacts the conversation once it reaches ${policy.thresholdPercent}% of the context window, before the request is sent.`;
}
