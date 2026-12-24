//! Harness-side thinking policy: the harness decides whether to think, and how hard.
//!
//! Thinking used to be a fixed on/off flag. That is wrong in both directions:
//! a trivial "what does this function do" burns reasoning tokens it does not
//! need, and a genuinely hard question gets the same shallow treatment as a
//! one-liner.
//!
//! The decision is made here, in Rust, from the request itself. It is
//! deterministic — no extra model round trip — so it costs nothing and works
//! the same on a slow local model as on a frontier API.
//!
//! Two knobs:
//!
//! - [`ThinkingPolicy::Fixed`] forces a level, overriding the classifier
//!   entirely. This is the user's explicit choice and is never second-guessed.
//! - [`ThinkingPolicy::Auto`] lets the classifier decide. The classifier scores
//!   the request and picks a level from the signals below.
//!
//! The decision is made once per turn, before the first request, and holds for
//! every round of that turn: a turn that starts as a lookup does not suddenly
//! become a deep-reasoning turn halfway through.

use serde::{Deserialize, Serialize};

use crate::providers::ReasoningEffort;

/// How much reasoning effort to ask a model for.
///
/// This is the agent-facing name for [`ReasoningEffort`]; the two are the
/// same thing, and the alias keeps the agent's vocabulary ("thinking") separate
/// from the wire vocabulary ("reasoning effort").
pub type ThinkingLevel = ReasoningEffort;

/// What the harness is allowed to decide about thinking.
///
/// The wire shape is `{ "kind": "auto" }` or `{ "kind": "fixed", "level":
/// "high" }`, which the frontend stores and sends. It is adjacently tagged so
/// the discriminant and the payload sit side by side under one `kind` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ThinkingPolicy {
    /// The harness decides, from the request.
    Auto,
    /// The user pinned a level; the classifier is not consulted.
    Fixed {
        /// The level the user pinned.
        level: ThinkingLevel,
    },
}

impl Default for ThinkingPolicy {
    fn default() -> Self {
        ThinkingPolicy::Auto
    }
}

impl ThinkingPolicy {
    /// Decide the level for one turn.
    ///
    /// `supports_thinking` is the model's own capability flag: a model that
    /// cannot reason is never asked to, whatever the policy says.
    pub fn decide(&self, request: &ThinkingRequest) -> ThinkingLevel {
        if !request.supports_thinking {
            return ThinkingLevel::Off;
        }
        match self {
            ThinkingPolicy::Fixed { level } => *level,
            ThinkingPolicy::Auto => classify(request),
        }
    }
}

/// What the classifier looks at.
#[derive(Debug, Clone, Default)]
pub struct ThinkingRequest<'a> {
    /// The text of the most recent user message.
    pub prompt: &'a str,
    /// Whether the model is being offered tools this turn.
    ///
    /// A request the agent can act on is a request the agent has to reason
    /// about before acting: which tool, which file, in what order.
    pub has_tools: bool,
    /// Whether the model can reason at all.
    pub supports_thinking: bool,
}

/// The score the classifier assigns to a request.
///
/// The thresholds below are the whole policy. They are deliberately simple:
/// a score is a count of independent signals, so a request that trips many
/// weak signals is treated like one that trips a strong signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThinkingScore {
    /// The final score, clamped to zero.
    pub score: i32,
    /// Whether the user explicitly asked for reasoning.
    pub explicit: bool,
}

/// Classify a request and pick a thinking level.
///
/// The signals, in the order they push the score up:
///
/// | Signal | Score |
/// |---|---|
/// | The user asked to think / reason / analyse | +5 (and forces `High`) |
/// | The request mentions debugging, architecture, or a design trade-off | +3 |
/// | The request spans several steps or several files | +2 |
/// | The request is a code task the agent will have to act on | +2 |
/// | The request is long enough to be a real specification | +1 |
/// | The request is a short factual or conversational question | −2 |
///
/// A score of 4 or more is [`ThinkingLevel::High`], 2 or more is
/// [`ThinkingLevel::Medium`], anything above zero is [`ThinkingLevel::Low`],
/// and zero or below is [`ThinkingLevel::Off`].
pub fn classify(request: &ThinkingRequest<'_>) -> ThinkingLevel {
    let ThinkingScore { score, explicit } = score_request(request);
    if explicit {
        return ThinkingLevel::High;
    }
    match score {
        s if s >= 4 => ThinkingLevel::High,
        s if s >= 2 => ThinkingLevel::Medium,
        s if s > 0 => ThinkingLevel::Low,
        _ => ThinkingLevel::Off,
    }
}

/// Score a request without deciding a level.
///
/// Exposed separately so the thresholds in [`classify`] can be tested against
/// their own scores, and so a caller can explain the decision.
pub fn score_request(request: &ThinkingRequest<'_>) -> ThinkingScore {
    let prompt = request.prompt.trim();
    let lowered = prompt.to_lowercase();
    let words = prompt.split_whitespace().count();

    // Fast path for trivial confirmations / acks ("go", "ok", "yes", "continue").
    if words <= 2 {
        let stripped = lowered.trim_matches(|c: char| !c.is_alphanumeric() && c != ' ');
        if matches!(
            stripped.trim(),
            "go" | "ok"
                | "okay"
                | "yes"
                | "yep"
                | "yup"
                | "sure"
                | "continue"
                | "proceed"
                | "thanks"
                | "thank you"
                | "next"
                | "do"
                | "done"
        ) {
            return ThinkingScore {
                score: 0,
                explicit: false,
            };
        }
    }

    let mut score = 0;
    let mut explicit = false;

    // An explicit request to reason. Checked first because it is the user
    // stating their intent directly, which outranks every heuristic.
    if EXPLICIT_REASONING
        .iter()
        .any(|needle| lowered.contains(needle))
    {
        explicit = true;
        score += 5;
    }

    // Hard-subject keywords: the questions that genuinely need reasoning.
    if HARD_SUBJECT.iter().any(|needle| lowered.contains(needle)) {
        score += 3;
    }

    // Multi-step work. A request that names several steps, several files, or
    // several components is a request with a plan in it.
    let step_markers = lowered.matches(" and then ").count()
        + lowered.matches("after that").count()
        + lowered.matches(", then").count()
        + lowered.matches("first,").count();
    if step_markers > 0 {
        score += 2;
    }

    // An agent that can act on the request has to decide *what* to act on.
    // This only counts when there is something to act with.
    if request.has_tools
        && (CODE_INTENT.iter().any(|needle| lowered.contains(needle))
            || lowered.contains("@")
            || lowered.contains("```"))
    {
        score += 1;
    }

    // Length as a weak signal. A long prompt is usually a specification.
    if words >= 60 {
        score += 1;
    }

    // A short question is usually a lookup. This is what stops every "what
    // does X do" from paying for reasoning.
    let is_question = lowered.contains('?');
    if is_question && words <= 12 && !HARD_SUBJECT.iter().any(|n| lowered.contains(n)) {
        score -= 2;
    }

    // A greeting or a one-word instruction is not worth reasoning about.
    if words <= 3 {
        score -= 1;
    }

    ThinkingScore {
        score: score.max(0),
        explicit,
    }
}

/// Phrases where the user states they want the model to reason.
const EXPLICIT_REASONING: &[&str] = &[
    "think about",
    "think through",
    "think carefully",
    "reason about",
    "reason through",
    "reflect on",
    "deeply",
    "step by step",
    "step-by-step",
    "why does",
    "why is",
    "why are",
    "analyze",
    "analyse",
    "investigate",
    "figure out why",
    "explain why",
    "trade-off",
    "tradeoff",
];

/// Subjects that reliably need more than a shallow answer.
const HARD_SUBJECT: &[&str] = &[
    "architecture",
    "architect",
    "design decision",
    "refactor",
    "regression",
    "root cause",
    "race condition",
    "deadlock",
    "memory leak",
    "concurrency",
    "async",
    "concurren",
    "optimiz",
    "performan",
    "algorithm",
    "complexity",
    "edge case",
    "debug",
    "why does",
    "why is",
    "why are",
    "breaking change",
    "migration",
    "security",
    "vulnerab",
    "reproduc",
    "crash",
    "stack trace",
    "exception",
];

/// Signals that a request is an action the agent will take, not a question.
const CODE_INTENT: &[&str] = &[
    "implement",
    "refactor",
    "fix",
    "debug",
    "add",
    "remove",
    "rename",
    "update",
    "write",
    "create",
    "migrate",
    "port",
    "optimiz",
    "test",
    "build",
    "compile",
    "install",
    "upgrade",
    "integrate",
    "wire up",
];

/// Phrases indicating system-wide, multi-module, or full-stack architectural scope.
const BROAD_SCOPE_SIGNALS: &[&str] = &[
    "across the codebase",
    "across the entire",
    "across multiple",
    "across all",
    "entire codebase",
    "whole codebase",
    "whole project",
    "entire project",
    "entire repo",
    "whole repo",
    "end-to-end",
    "end to end",
    "full-stack",
    "full stack",
    "from scratch",
    "re-architect",
    "rearchitect",
    "overhaul",
    "system-wide",
    "monorepo",
    "multi-tenant",
    "distributed",
    "migration",
    "migrate the",
    "port the",
];

/// Deep systems, concurrency, compiler, or benchmark tasks where autonomous CLI shines.
const DEEP_SYSTEMS_SIGNALS: &[&str] = &[
    "race condition",
    "deadlock",
    "memory leak",
    "performance bottleneck",
    "benchmark",
    "state machine",
    "consensus",
    "fuzz",
    "bisect",
    "security audit",
    "concurrency bug",
];

/// Decide whether a user request is a genuinely **complex and big engineering task**
/// suited for `FreeHand` execution on a frontier model (as opposed to routine page,
/// component, or single-feature edits that benefit from `Hybrid` IDE + Code Graph tools).
///
/// Short follow-up confirmations (`"continue"`, `"go ahead"`, `"lets go"`) inherit
/// complexity from the most recent substantive user prompt in `prior_user_prompts`
/// so multi-turn complex work stays on a consistent profile.
pub fn is_complex_big_task(prompt: &str, prior_user_prompts: &[&str]) -> bool {
    let trimmed = prompt.trim();
    let word_count = trimmed.split_whitespace().count();

    if word_count <= 5 && is_continuation_ack(trimmed) {
        if let Some(prev) = prior_user_prompts
            .iter()
            .rev()
            .map(|p| p.trim())
            .find(|p| p.split_whitespace().count() > 5 && !is_continuation_ack(p))
        {
            return score_complex_big_prompt(prev);
        }
        return false;
    }

    score_complex_big_prompt(trimmed)
}

fn is_continuation_ack(text: &str) -> bool {
    let lower: String = text
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
        .collect();
    matches!(
        lower
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        "continue"
            | "proceed"
            | "go"
            | "go ahead"
            | "lets go"
            | "let us go"
            | "do it"
            | "yes"
            | "yes please"
            | "yes do it"
            | "ok"
            | "okay"
            | "resume"
            | "keep going"
            | "finish it"
    )
}

fn score_complex_big_prompt(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    let words = prompt.split_whitespace().count();
    if words < 8 {
        return false;
    }

    let has_action_intent = CODE_INTENT.iter().any(|kw| lower.contains(kw))
        || BROAD_SCOPE_SIGNALS.iter().any(|kw| lower.contains(kw))
        || DEEP_SYSTEMS_SIGNALS.iter().any(|kw| lower.contains(kw));
    if !has_action_intent {
        return false;
    }

    let mut points = 0i32;

    if BROAD_SCOPE_SIGNALS.iter().any(|kw| lower.contains(kw)) {
        points += 3;
    }

    let deep_hits = DEEP_SYSTEMS_SIGNALS
        .iter()
        .filter(|kw| lower.contains(**kw))
        .count();
    if deep_hits >= 2 {
        points += 3;
    } else if deep_hits == 1 {
        points += 2;
    }

    let bullet_lines = prompt
        .lines()
        .map(str::trim_start)
        .filter(|line| {
            line.starts_with("- ")
                || line.starts_with("* ")
                || (line.len() >= 3
                    && line.as_bytes()[0].is_ascii_digit()
                    && (line.as_bytes()[1] == b'.' || line.as_bytes()[1] == b')'))
        })
        .count();
    if bullet_lines >= 4 {
        points += 2;
    } else if bullet_lines >= 2 {
        points += 1;
    }

    let stage_markers = lower.matches(" and then ").count()
        + lower.matches("after that").count()
        + lower.matches("finally").count()
        + lower.matches("first,").count()
        + lower.matches("second,").count()
        + lower.matches("third,").count();
    if stage_markers >= 2 {
        points += 2;
    } else if stage_markers == 1 {
        points += 1;
    }

    if words >= 120 {
        points += 3;
    } else if words >= 70 {
        points += 2;
    } else if words >= 40 {
        points += 1;
    }

    points >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(prompt: &str) -> ThinkingRequest<'_> {
        ThinkingRequest {
            prompt,
            has_tools: true,
            supports_thinking: true,
        }
    }

    fn auto_level(prompt: &str) -> ThinkingLevel {
        classify(&request(prompt))
    }

    #[test]
    fn a_model_that_cannot_reason_is_never_asked_to() {
        let policy = ThinkingPolicy::Auto;
        let mut req = request("why is this function slow");
        req.supports_thinking = false;
        assert_eq!(policy.decide(&req), ThinkingLevel::Off);
    }

    #[test]
    fn a_fixed_policy_overrides_the_classifier() {
        let policy = ThinkingPolicy::Fixed {
            level: ThinkingLevel::Off,
        };
        assert_eq!(
            policy.decide(&request("please think deeply about the architecture")),
            ThinkingLevel::Off
        );

        let policy = ThinkingPolicy::Fixed {
            level: ThinkingLevel::High,
        };
        assert_eq!(
            policy.decide(&request("what is 2 + 2")),
            ThinkingLevel::High
        );
    }

    #[test]
    fn an_explicit_request_for_reasoning_forces_the_hardest_level() {
        assert_eq!(
            auto_level("think through the architecture of the scheduler"),
            ThinkingLevel::High
        );
        assert_eq!(
            auto_level("step by step, explain why this fails"),
            ThinkingLevel::High
        );
    }

    #[test]
    fn a_hard_subject_is_worth_medium_reasoning() {
        assert_eq!(
            auto_level("there is a race condition in the worker pool"),
            ThinkingLevel::Medium
        );
    }

    #[test]
    fn a_short_factual_question_does_not_pay_for_reasoning() {
        assert_eq!(auto_level("what does parseConfig do?"), ThinkingLevel::Off);
        assert_eq!(
            auto_level("where is the config loader?"),
            ThinkingLevel::Off
        );
    }

    #[test]
    fn a_code_task_the_agent_can_act_on_is_worth_reasoning() {
        assert_eq!(
            auto_level("fix the failing test in src/lib/parser.rs"),
            ThinkingLevel::Medium
        );
        assert_eq!(
            auto_level("implement retry logic for the upload client"),
            ThinkingLevel::Medium
        );
    }

    #[test]
    fn a_multi_step_request_earns_more_effort() {
        let single = score_request(&request("implement the parser")).score;
        let multi = score_request(&request(
            "implement the parser and then update the docs and then add a test",
        ))
        .score;
        assert!(
            multi > single,
            "multi-step ({multi}) should outscore single ({single})"
        );
    }

    #[test]
    fn the_score_is_never_negative() {
        let score = score_request(&request("hi")).score;
        assert!(score >= 0, "score was {score}");
    }

    #[test]
    fn thinking_off_is_reported_as_disabled() {
        assert!(!ThinkingLevel::Off.is_enabled());
        assert!(ThinkingLevel::Low.is_enabled());
        assert!(ThinkingLevel::High.is_enabled());
    }

    #[test]
    fn every_level_maps_to_an_effort_string() {
        assert_eq!(ThinkingLevel::Off.as_str(), "none");
        assert_eq!(ThinkingLevel::Low.as_str(), "low");
        assert_eq!(ThinkingLevel::Medium.as_str(), "medium");
        assert_eq!(ThinkingLevel::High.as_str(), "high");
    }

    #[test]
    fn the_ollama_spelling_is_its_own() {
        // Ollama rejects the OpenAI-compatible spelling "none" outright with a
        // 400, so "off" has to travel as the boolean `false` and the levels as
        // Ollama's own strings.
        assert_eq!(
            ThinkingLevel::Off.ollama_think(),
            serde_json::Value::Bool(false)
        );
        assert_eq!(
            ThinkingLevel::Low.ollama_think(),
            serde_json::Value::String("low".to_string())
        );
        assert_eq!(
            ThinkingLevel::Medium.ollama_think(),
            serde_json::Value::String("medium".to_string())
        );
        assert_eq!(
            ThinkingLevel::High.ollama_think(),
            serde_json::Value::String("high".to_string())
        );

        // Every value Ollama would accept, and nothing it would reject.
        for level in [
            ThinkingLevel::Off,
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
        ] {
            let value = level.ollama_think();
            let acceptable = match &value {
                serde_json::Value::Bool(_) => true,
                serde_json::Value::String(text) => {
                    matches!(text.as_str(), "high" | "medium" | "low" | "max")
                }
                _ => false,
            };
            assert!(
                acceptable,
                "Ollama would reject think = {value} for {level:?}"
            );
        }
    }

    #[test]
    fn tools_alone_do_not_earn_reasoning() {
        // The tool surface is available on nearly every turn; what matters is
        // whether the request asks for an action.
        let mut req = request("hello");
        req.has_tools = true;
        assert_eq!(classify(&req), ThinkingLevel::Off);
    }

    #[test]
    fn the_policy_reads_the_shape_the_frontend_sends() {
        // The frontend stores and sends `{ kind, level }`. If the Rust shape
        // drifts from it, the policy silently falls back to the default and
        // the user's choice is lost — so this is pinned by a test rather than
        // by inspection.
        let auto: ThinkingPolicy = serde_json::from_str(r#"{"kind":"auto"}"#).expect("auto policy");
        assert_eq!(auto, ThinkingPolicy::Auto);

        let fixed: ThinkingPolicy =
            serde_json::from_str(r#"{"kind":"fixed","level":"high"}"#).expect("fixed policy");
        assert_eq!(
            fixed,
            ThinkingPolicy::Fixed {
                level: ThinkingLevel::High
            }
        );
    }

    #[test]
    fn the_policy_writes_the_shape_the_frontend_reads() {
        let auto = serde_json::to_value(ThinkingPolicy::Auto).expect("auto policy");
        assert_eq!(auto["kind"], "auto");

        let fixed = serde_json::to_value(ThinkingPolicy::Fixed {
            level: ThinkingLevel::Medium,
        })
        .expect("fixed policy");
        assert_eq!(fixed["kind"], "fixed");
        assert_eq!(fixed["level"], "medium");
    }

    #[test]
    fn complex_big_task_distinguishes_routine_edits_from_large_tasks() {
        // Routine page / component / button edits stay false (Hybrid)
        assert!(!is_complex_big_task(
            "change the pricing page header text in this nextjs system",
            &[]
        ));
        assert!(!is_complex_big_task(
            "on the external providers section, put a refresh button for model and overall refresh",
            &[]
        ));
        assert!(!is_complex_big_task(
            "fix the null check bug in VersionPanel.tsx",
            &[]
        ));

        // System-wide migrations, deep concurrency investigations, and multi-stage specs return true (FreeHand on frontier)
        assert!(is_complex_big_task(
            "migrate the entire codebase from Pages Router to App Router across all routes and run the full test suite",
            &[]
        ));
        assert!(is_complex_big_task(
            "investigate the intermittent race condition and memory leak in the streaming worker, write a reproduction test, and fix it",
            &[]
        ));
        assert!(is_complex_big_task(
            "Implement the new billing subsystem:\n- Add SQLite schema migration\n- Build webhook ingestion handler\n- Wire Tauri IPC commands\n- Add React settings panel and unit tests",
            &[]
        ));

        // Continuation prompts inherit complexity from the prior substantive user prompt
        assert!(is_complex_big_task(
            "continue",
            &["re-architect the entire plugin subsystem from scratch across backend and frontend"]
        ));
        assert!(!is_complex_big_task(
            "continue",
            &["add a tooltip to the commit button"]
        ));
    }
}
