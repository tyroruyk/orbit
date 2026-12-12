/**
 * Thinking policy: how much reasoning the agent asks a model for.
 *
 * The decision normally belongs to the harness, which reads the request and
 * picks a level in Rust. This module is the frontend's mirror of that policy:
 * it holds the type, the labels, and the normalisation. It holds no decision
 * logic — the classifier lives in `src-tauri/src/agent/thinking.rs` so that
 * the same rule applies to subagent turns and to turns the frontend never
 * sees.
 */

/** How much reasoning to ask for. Mirrors the Rust `ReasoningEffort`. */
export type ThinkingLevel = "off" | "low" | "medium" | "high";

/**
 * What the harness is allowed to decide.
 *
 * `auto` lets the harness choose from the request. A fixed level overrides
 * the harness entirely — the user's explicit choice is never second-guessed.
 */
export type ThinkingPolicy =
  | { kind: "auto" }
  | { kind: "fixed"; level: ThinkingLevel };

export const THINKING_LEVELS: ThinkingLevel[] = ["off", "low", "medium", "high"];

/** The policy used when nothing has been chosen. */
export function defaultThinkingPolicy(): ThinkingPolicy {
  return { kind: "auto" };
}

function isThinkingLevel(value: unknown): value is ThinkingLevel {
  return (
    typeof value === "string" &&
    (THINKING_LEVELS as string[]).includes(value)
  );
}

/**
 * Coerce whatever came over the wire into a valid policy.
 *
 * A hand-edited setting or an older saved value must not be able to put the
 * app into a state where no level can be chosen.
 */
export function normalizeThinkingPolicy(value: unknown): ThinkingPolicy {
  if (!value || typeof value !== "object") return defaultThinkingPolicy();
  const candidate = value as Partial<ThinkingPolicy> & {
    level?: unknown;
  };
  if (candidate.kind === "fixed" && isThinkingLevel(candidate.level)) {
    return { kind: "fixed", level: candidate.level };
  }
  if (candidate.kind === "auto") return { kind: "auto" };
  return defaultThinkingPolicy();
}

/** The short label shown in the composer's thinking control. */
export function thinkingPolicyLabel(policy: ThinkingPolicy): string {
  return policy.kind === "auto" ? "Auto" : titleCase(policy.level);
}

/**
 * The one-line explanation shown as the control's tooltip.
 *
 * It has to say what "Auto" actually does, because a self-deciding policy is
 * not obvious from the word "Auto".
 */
export function thinkingPolicyDescription(policy: ThinkingPolicy): string {
  if (policy.kind === "fixed") {
    switch (policy.level) {
      case "off":
        return "Never reason — fastest and cheapest.";
      case "low":
        return "Reason a little — enough to disambiguate.";
      case "medium":
        return "Reason normally — the default for real work.";
      case "high":
        return "Reason deeply — for hard problems and design decisions.";
    }
  }
  return "The harness decides whether to reason, and how much, from your request.";
}

function titleCase(value: string): string {
  return value.charAt(0).toUpperCase() + value.slice(1);
}
