//! Task-level recursion: Propose–Probe–Compose (inspired by Harness²).
//!
//! For hard or ambiguous engineering tasks, the main agent can propose 2–3
//! candidate approaches, run isolated read-only probes for each approach, and
//! receive a structured contrastive comparison so it can compose the strongest
//! solution without needing an external ground-truth oracle.

use serde_json::{Value, json};

/// Maximum number of candidate approaches probed in a single call.
pub const MAX_PROBES: usize = 3;
/// Maximum tool rounds per probe subagent.
pub const PROBE_MAX_ROUNDS: usize = 6;

/// Read-only inspection + code-graph tools available to probe subagents.
///
/// Keeping probes read-only guarantees they cannot clobber each other's edits
/// or mutate the user's workspace before the main agent composes the winner.
pub const PROBE_ALLOWED_TOOLS: &[&str] = &[
    "read_file",
    "list_dir",
    "find_files",
    "search_code",
    "find_symbol",
    "get_callers",
    "get_callees",
    "explain_symbol",
    "query_graph",
    "find_path",
];

/// Parsed arguments for a `probe_approaches` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeRequest {
    pub task: String,
    pub approaches: Vec<String>,
    pub verification_hint: Option<String>,
}

/// Result of running one candidate probe.
#[derive(Debug, Clone)]
pub struct ProbeReport {
    pub index: usize,
    pub approach: String,
    pub findings: String,
    pub tool_calls: usize,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

/// Tool schema for `probe_approaches`.
pub fn probe_approaches_tool_definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "probe_approaches",
            "description": "Propose–Probe–Compose (Harness²): investigate 2 to 3 distinct candidate approaches to a hard engineering task in isolated read-only subagent probes, then compare their findings side-by-side to compose the best implementation.",
            "parameters": {
                "type": "object",
                "properties": {
                    "task": {
                        "type": "string",
                        "description": "The engineering problem or design goal to evaluate."
                    },
                    "approaches": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 2,
                        "maxItems": 3,
                        "description": "2 or 3 distinct candidate approaches to probe and contrast."
                    },
                    "verification_hint": {
                        "type": "string",
                        "description": "Optional invariant, test suite, or risk criteria each probe should check."
                    }
                },
                "required": ["task", "approaches"]
            }
        }
    })
}

/// Validate and parse `probe_approaches` arguments.
pub fn parse_probe_request(arguments: &Value) -> Result<ProbeRequest, String> {
    let task = arguments
        .get("task")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "probe_approaches requires a non-empty `task` string.".to_string())?
        .to_string();

    let approaches: Vec<String> = arguments
        .get("approaches")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "probe_approaches requires an `approaches` array of 2–3 strings.".to_string()
        })?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(MAX_PROBES)
        .map(str::to_string)
        .collect();

    if approaches.len() < 2 {
        return Err("probe_approaches requires at least 2 non-empty candidate approaches.".into());
    }

    let verification_hint = arguments
        .get("verification_hint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(ProbeRequest {
        task,
        approaches,
        verification_hint,
    })
}

/// Format all probe reports into a contrastive comparison for the main agent.
///
/// Returns `(content_for_model, ui_summary)`.
pub fn format_contrastive_report(task: &str, reports: &[ProbeReport]) -> (String, String) {
    let mut model_out = format!(
        "## Contrastive Probe Report\nTask: {task}\nProbes completed: {}\n\n",
        reports.len()
    );

    for report in reports {
        model_out.push_str(&format!(
            "### Probe {}: {}\n- Tools: {} | Elapsed: {:.1}s\n",
            report.index + 1,
            report.approach,
            report.tool_calls,
            (report.elapsed_ms as f64) / 1000.0
        ));
        if let Some(err) = &report.error {
            model_out.push_str(&format!("- Status: failed ({err})\n\n"));
        } else {
            let body = report.findings.trim();
            if body.is_empty() {
                model_out.push_str("- Findings: (no report returned)\n\n");
            } else {
                model_out.push_str(&format!("{body}\n\n"));
            }
        }
    }

    model_out.push_str(
        "Contrast these probes on correctness, blast radius, and simplicity, then compose and implement the winning approach.",
    );

    let ui_summary = format!("Probed {} candidate approaches", reports.len());
    (model_out, ui_summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_probe_request_and_caps_at_max() {
        let req = parse_probe_request(&json!({
            "task": "Refactor auth middleware",
            "approaches": ["A", "B", "C", "D"],
            "verification_hint": "cargo test"
        }))
        .expect("valid request");

        assert_eq!(req.task, "Refactor auth middleware");
        assert_eq!(req.approaches, vec!["A", "B", "C"]);
        assert_eq!(req.verification_hint.as_deref(), Some("cargo test"));
    }

    #[test]
    fn rejects_fewer_than_two_approaches() {
        let err = parse_probe_request(&json!({
            "task": "Fix bug",
            "approaches": ["Only one"]
        }))
        .unwrap_err();
        assert!(err.contains("at least 2"));
    }

    #[test]
    fn formats_contrastive_report_with_all_probes() {
        let reports = vec![
            ProbeReport {
                index: 0,
                approach: "Minimal patch".into(),
                findings: "Touches 1 file, low risk.".into(),
                tool_calls: 2,
                elapsed_ms: 1500,
                error: None,
            },
            ProbeReport {
                index: 1,
                approach: "Full rewrite".into(),
                findings: "Touches 8 files, cleaner types.".into(),
                tool_calls: 4,
                elapsed_ms: 3200,
                error: None,
            },
        ];

        let (model_text, ui) = format_contrastive_report("Fix parser", &reports);
        assert!(model_text.contains("Probe 1: Minimal patch"));
        assert!(model_text.contains("Probe 2: Full rewrite"));
        assert!(model_text.contains("Contrast these probes"));
        assert_eq!(ui, "Probed 2 candidate approaches");
    }
}
