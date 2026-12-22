//! AlphaEvolve core primitives (arXiv:2506.13131v1).
//!
//! Provides `EVOLVE-BLOCK` marker extraction, `SEARCH/REPLACE` diff application,
//! JSON scalar metric parsing for evaluation cascades, and island-based parent +
//! inspiration sampling.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A single mutable block marked by `EVOLVE-BLOCK-START` / `EVOLVE-BLOCK-END`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvolveBlock {
    /// 0-based line index of the `EVOLVE-BLOCK-START` marker line.
    pub start_line: usize,
    /// 0-based line index of the `EVOLVE-BLOCK-END` marker line.
    pub end_line: usize,
    /// Source lines strictly between the markers.
    pub body: String,
}

/// Extract all `EVOLVE-BLOCK-START` ... `EVOLVE-BLOCK-END` regions from a file.
///
/// Works with any comment prefix (`#`, `//`, `--`, etc.).
pub fn extract_evolve_blocks(source: &str) -> Vec<EvolveBlock> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut current_start: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        if line.contains("EVOLVE-BLOCK-START") {
            current_start = Some(idx);
        } else if line.contains("EVOLVE-BLOCK-END") {
            if let Some(start) = current_start.take() {
                let body = if start + 1 < idx {
                    lines[start + 1..idx].join("\n")
                } else {
                    String::new()
                };
                blocks.push(EvolveBlock {
                    start_line: start,
                    end_line: idx,
                    body,
                });
            }
        }
    }

    blocks
}

/// A parsed AlphaEvolve `SEARCH/REPLACE` diff block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchReplaceBlock {
    pub search: String,
    pub replace: String,
}

/// Parse one or more `<<<<<<< SEARCH` / `=======` / `>>>>>>> REPLACE` blocks.
pub fn parse_search_replace_blocks(diff_text: &str) -> Vec<SearchReplaceBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = diff_text.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        if lines[i].trim() == "<<<<<<< SEARCH" {
            i += 1;
            let mut search_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != "=======" {
                search_lines.push(lines[i]);
                i += 1;
            }
            if i >= lines.len() {
                break;
            }
            i += 1; // skip "======="
            let mut replace_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != ">>>>>>> REPLACE" {
                replace_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                blocks.push(SearchReplaceBlock {
                    search: search_lines.join("\n"),
                    replace: replace_lines.join("\n"),
                });
                i += 1; // skip ">>>>>>> REPLACE"
            }
        } else {
            i += 1;
        }
    }

    blocks
}

/// Apply `SEARCH/REPLACE` diff blocks sequentially to `source`.
///
/// Returns an error if no blocks are found or if any `SEARCH` segment does not
/// match the current source text.
pub fn apply_search_replace_blocks(source: &str, diff_text: &str) -> Result<String, String> {
    let blocks = parse_search_replace_blocks(diff_text);
    if blocks.is_empty() {
        return Err("No SEARCH/REPLACE blocks found in model output.".to_string());
    }

    let mut updated = source.to_string();
    for (idx, block) in blocks.iter().enumerate() {
        if !updated.contains(&block.search) {
            return Err(format!(
                "SEARCH block #{} did not match current source.",
                idx + 1
            ));
        }
        updated = updated.replacen(&block.search, &block.replace, 1);
    }

    Ok(updated)
}

/// Parse scalar numeric metrics from the last JSON object line printed by an evaluator.
///
/// Booleans are omitted; only finite numeric values (`f64`) are kept.
pub fn parse_eval_metrics(stdout: &str) -> Result<BTreeMap<String, f64>, String> {
    for line in stdout.lines().rev() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            continue;
        }
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
            let mut scores = BTreeMap::new();
            for (k, v) in map {
                if let Some(n) = v.as_f64() {
                    if n.is_finite() {
                        scores.insert(k, n);
                    }
                }
            }
            if !scores.is_empty() {
                return Ok(scores);
            }
        }
    }
    Err("No JSON object with numeric metrics found in evaluator stdout.".to_string())
}

/// Lightweight candidate summary used by the island population sampler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateSummary {
    pub id: String,
    pub island_id: usize,
    pub primary_score: Option<f64>,
    pub generation: usize,
}

/// Sample a `(parent, inspirations)` pair from a candidate pool for a given island.
///
/// Prefers the highest-scoring candidate on `island_id` as the parent (falling
/// back to the global best if the island is empty) and picks up to
/// `max_inspirations` distinct other scored candidates ordered by score.
pub fn sample_parent_and_inspirations<'a>(
    candidates: &'a [CandidateSummary],
    island_id: usize,
    max_inspirations: usize,
) -> Option<(&'a CandidateSummary, Vec<&'a CandidateSummary>)> {
    let mut scored: Vec<&CandidateSummary> = candidates
        .iter()
        .filter(|c| c.primary_score.is_some())
        .collect();
    if scored.is_empty() {
        return None;
    }

    scored.sort_by(|a, b| {
        b.primary_score
            .unwrap_or(f64::NEG_INFINITY)
            .partial_cmp(&a.primary_score.unwrap_or(f64::NEG_INFINITY))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let parent = scored
        .iter()
        .copied()
        .find(|c| c.island_id == island_id)
        .unwrap_or(scored[0]);

    let inspirations = scored
        .into_iter()
        .filter(|c| c.id != parent.id)
        .take(max_inspirations)
        .collect();

    Some((parent, inspirations))
}

/// Automatically detect a machine-gradeable verification command for a workspace
/// so evolution never requires the user to write a custom `eval.py`.
pub fn detect_project_eval_command(workspace: &Path) -> Option<&'static str> {
    if workspace.join("Cargo.toml").is_file() {
        return Some("cargo test");
    }
    if workspace.join("package.json").is_file() {
        return Some("npm test");
    }
    if workspace.join("pyproject.toml").is_file()
        || workspace.join("pytest.ini").is_file()
        || workspace.join("setup.py").is_file()
    {
        return Some("pytest");
    }
    if workspace.join("go.mod").is_file() {
        return Some("go test ./...");
    }
    None
}

/// Decide whether the core agent loop should trigger an automatic
/// multi-candidate evolution pass.
pub fn should_trigger_auto_evolve(user_prompt: &str, had_failure: bool) -> bool {
    if had_failure {
        return true;
    }
    let lower = user_prompt.to_ascii_lowercase();
    [
        "optimize",
        "faster",
        "speed up",
        "benchmark",
        "reduce latency",
        "improve score",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_python_and_rust_evolve_blocks() {
        let src = "\
header
# EVOLVE-BLOCK-START
fn a() -> i32 { 1 }
fn b() -> i32 { 2 }
# EVOLVE-BLOCK-END
middle
// EVOLVE-BLOCK-START
let x = 42;
// EVOLVE-BLOCK-END
footer
";
        let blocks = extract_evolve_blocks(src);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].body, "fn a() -> i32 { 1 }\nfn b() -> i32 { 2 }");
        assert_eq!(blocks[1].body, "let x = 42;");
    }

    #[test]
    fn applies_search_replace_diff() {
        let src = "fn opt() { adam(); }\nfn lr() -> f64 { 0.1 }\n";
        let diff = "\
Some reasoning.
<<<<<<< SEARCH
fn opt() { adam(); }
=======
fn opt() { adamw(); }
>>>>>>> REPLACE
<<<<<<< SEARCH
fn lr() -> f64 { 0.1 }
=======
fn lr() -> f64 { 0.05 }
>>>>>>> REPLACE
";
        let out = apply_search_replace_blocks(src, diff).unwrap();
        assert_eq!(out, "fn opt() { adamw(); }\nfn lr() -> f64 { 0.05 }\n");
    }

    #[test]
    fn rejects_unmatched_search_block() {
        let err = apply_search_replace_blocks(
            "fn a() {}",
            "<<<<<<< SEARCH\nfn missing() {}\n=======\nfn b() {}\n>>>>>>> REPLACE",
        )
        .unwrap_err();
        assert!(err.contains("did not match"));
    }

    #[test]
    fn parses_last_json_metrics_line() {
        let stdout = "running eval...\n{\"score\": 0.91, \"latency_ms\": -12.5, \"ok\": true}\n";
        let metrics = parse_eval_metrics(stdout).unwrap();
        assert_eq!(metrics.get("score"), Some(&0.91));
        assert_eq!(metrics.get("latency_ms"), Some(&-12.5));
        assert!(!metrics.contains_key("ok"));
    }

    #[test]
    fn samples_island_best_and_inspirations() {
        let pool = vec![
            CandidateSummary {
                id: "c1".into(),
                island_id: 0,
                primary_score: Some(0.8),
                generation: 1,
            },
            CandidateSummary {
                id: "c2".into(),
                island_id: 1,
                primary_score: Some(0.95),
                generation: 2,
            },
            CandidateSummary {
                id: "c3".into(),
                island_id: 0,
                primary_score: Some(0.7),
                generation: 0,
            },
        ];
        let (parent, insp) = sample_parent_and_inspirations(&pool, 0, 2).unwrap();
        assert_eq!(parent.id, "c1");
        assert_eq!(insp.len(), 2);
        assert_eq!(insp[0].id, "c2");
        assert_eq!(insp[1].id, "c3");
    }

    #[test]
    fn detects_project_eval_command_and_trigger() {
        assert!(should_trigger_auto_evolve("optimize this parser", false));
        assert!(should_trigger_auto_evolve("fix typo", true));
        assert!(!should_trigger_auto_evolve("explain this file", false));
        assert_eq!(
            detect_project_eval_command(Path::new("/nonexistent-orbit-dir")),
            None
        );
    }
}
