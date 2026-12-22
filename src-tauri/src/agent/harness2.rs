//! Harness² recursive agent harnessing primitives (arXiv:2610.14224v1).
//!
//! Provides the pre-rollout validator gate for the 8-component editable
//! harness tree and the `Experience Reflector` parser for edit attributions
//! (`helped | hurt | no observed effect | confounded`) and transferable lessons.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Always-on component paths subject to template-brace validation.
pub const ALWAYS_ON_FILES: &[&str] = &[
    "systemprompt.md",
    "guardrails.md",
    "LongTermMEMORY.md",
    "tool_descriptions/tool_guidance.md",
];

/// An in-memory snapshot of an editable Harness² component tree (`path -> content`).
pub type HarnessTree = BTreeMap<String, String>;

/// A single validation error that discards a candidate harness proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationError {
    pub rule: &'static str,
    pub path: String,
    pub message: String,
}

/// Validate a candidate Harness² component tree before any rollout.
///
/// Enforces the three hard rules from Appendix H (Prompt 1):
/// 1. Every `skills/<name>/SKILL.md` must have `<name>` named verbatim in
///    `systemprompt.md` or `guardrails.md`.
/// 2. No template braces (`{{` or `{%`) in always-on text files.
/// 3. Every `scripts/<file>.py` referenced in a skill or always-on file must
///    exist in the proposal.
pub fn validate_harness_tree(tree: &HarnessTree) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();

    let system_prompt = tree
        .get("systemprompt.md")
        .map(String::as_str)
        .unwrap_or("");
    let guardrails = tree.get("guardrails.md").map(String::as_str).unwrap_or("");

    // Rule 1: Every skill needs a verbatim trigger line in systemprompt.md or guardrails.md.
    for path in tree.keys() {
        if let Some(rest) = path.strip_prefix("skills/") {
            if let Some(skill_name) = rest.strip_suffix("/SKILL.md") {
                if !skill_name.is_empty()
                    && !system_prompt.contains(skill_name)
                    && !guardrails.contains(skill_name)
                {
                    errors.push(ValidationError {
                        rule: "skill_trigger",
                        path: path.clone(),
                        message: format!(
                            "Skill `{skill_name}` is not referenced verbatim in systemprompt.md or guardrails.md."
                        ),
                    });
                }
            }
        }
    }

    // Rule 2: No Jinja template braces in always-on text.
    for &always_on in ALWAYS_ON_FILES {
        if let Some(content) = tree.get(always_on) {
            if content.contains("{{") || content.contains("{%") {
                errors.push(ValidationError {
                    rule: "template_braces",
                    path: always_on.to_string(),
                    message: format!(
                        "`{always_on}` contains disallowed template braces (`{{{{` or `{{%`)."
                    ),
                });
            }
        }
    }

    // Rule 3: Every `scripts/<file>.py` referenced in always-on files or SKILL.md must exist.
    for (path, content) in tree {
        let check_scripts = ALWAYS_ON_FILES.contains(&path.as_str())
            || (path.starts_with("skills/") && path.ends_with("/SKILL.md"));
        if !check_scripts {
            continue;
        }
        for script_ref in extract_script_refs(content) {
            let exists_top = tree.contains_key(&script_ref);
            let exists_in_skill = path
                .strip_suffix("/SKILL.md")
                .map(|dir| tree.contains_key(&format!("{dir}/{script_ref}")))
                .unwrap_or(false);
            if !exists_top && !exists_in_skill {
                errors.push(ValidationError {
                    rule: "missing_script",
                    path: path.clone(),
                    message: format!(
                        "Referenced script `{script_ref}` does not exist in proposal."
                    ),
                });
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Extract simple `scripts/<name>.py` references from markdown text.
fn extract_script_refs(text: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("scripts/") {
        let candidate = &rest[pos..];
        let end = candidate
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.')))
            .unwrap_or(candidate.len());
        let token = &candidate[..end];
        if token.ends_with(".py") && token.len() > "scripts/.py".len() {
            let s = token.to_string();
            if !refs.contains(&s) {
                refs.push(s);
            }
        }
        rest = &candidate[end.max(1)..];
    }
    refs
}

/// Verdict assigned by the Harness² Experience Reflector to a single edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditVerdict {
    Helped,
    Hurt,
    NoObservedEffect,
    Confounded,
}

impl EditVerdict {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "helped" => Self::Helped,
            "hurt" => Self::Hurt,
            "no observed effect" | "no_observed_effect" => Self::NoObservedEffect,
            _ => Self::Confounded,
        }
    }
}

/// One component-level attribution row produced by the Experience Reflector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditAttribution {
    pub component: String,
    pub candidates: String,
    pub change: String,
    pub observed: String,
    pub verdict: EditVerdict,
}

/// At most one transferable lesson written to the harness improvement library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceEntry {
    pub cue: String,
    pub lesson: String,
    pub evidence: String,
    pub confidence: String,
}

/// Parsed output of Harness² Prompt 6 (`Experience Reflector`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectorOutput {
    pub edits: Vec<EditAttribution>,
    pub experience: Option<ExperienceEntry>,
}

/// Parse `<edits>...</edits>` and `<experience>...</experience>` (or `NO_ENTRY`).
pub fn parse_reflector_output(text: &str) -> ReflectorOutput {
    let mut edits = Vec::new();
    if let Some(edits_block) = extract_tag(text, "edits") {
        let mut component = String::new();
        let mut candidates = String::new();
        let mut change = String::new();
        let mut observed = String::new();

        for line in edits_block.lines() {
            let trimmed = line.trim();
            if let Some(v) = trimmed.strip_prefix("component:") {
                component = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("candidates:") {
                candidates = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("change:") {
                change = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("observed:") {
                observed = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("verdict:") {
                if !component.is_empty() {
                    edits.push(EditAttribution {
                        component: std::mem::take(&mut component),
                        candidates: std::mem::take(&mut candidates),
                        change: std::mem::take(&mut change),
                        observed: std::mem::take(&mut observed),
                        verdict: EditVerdict::parse(v),
                    });
                }
            }
        }
    }

    let experience = extract_tag(text, "experience").and_then(|block| {
        if block.trim() == "NO_ENTRY" {
            return None;
        }
        let mut cue = String::new();
        let mut lesson = String::new();
        let mut evidence = String::new();
        let mut confidence = String::new();

        for line in block.lines() {
            let trimmed = line.trim();
            if let Some(v) = trimmed.strip_prefix("cue:") {
                cue = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("lesson:") {
                lesson = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("evidence:") {
                evidence = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("confidence:") {
                confidence = v.trim().to_string();
            }
        }

        if cue.is_empty() || lesson.is_empty() {
            None
        } else {
            Some(ExperienceEntry {
                cue,
                lesson,
                evidence,
                confidence,
            })
        }
    });

    ReflectorOutput { edits, experience }
}

fn extract_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(&text[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_good_tree() {
        let mut tree = HarnessTree::new();
        tree.insert(
            "guardrails.md".into(),
            "When verifying outputs, load the `verify` skill.".into(),
        );
        tree.insert(
            "skills/verify/SKILL.md".into(),
            "Run scripts/check.py before finishing.".into(),
        );
        tree.insert("scripts/check.py".into(), "print('ok')".into());

        assert!(validate_harness_tree(&tree).is_ok());
    }

    #[test]
    fn catches_all_three_validation_rules() {
        let mut tree = HarnessTree::new();
        tree.insert("systemprompt.md".into(), "Hello {{user}}".into());
        tree.insert(
            "skills/reconcile/SKILL.md".into(),
            "Use scripts/missing.py".into(),
        );

        let errs = validate_harness_tree(&tree).unwrap_err();
        let rules: Vec<&str> = errs.iter().map(|e| e.rule).collect();
        assert!(rules.contains(&"skill_trigger"));
        assert!(rules.contains(&"template_braces"));
        assert!(rules.contains(&"missing_script"));
    }

    #[test]
    fn parses_reflector_output() {
        let raw = "\
<edits>
component: guardrails.md
candidates: INV-1
change: Require reopening outputs
observed: Both re-runs verified files
verdict: helped
</edits>
<experience>
cue: Deliverables written without post-write checks
lesson: Add a guardrail requiring scripts/verify.py before exit
evidence: INV-1 contrast
confidence: high
</experience>
";
        let out = parse_reflector_output(raw);
        assert_eq!(out.edits.len(), 1);
        assert_eq!(out.edits[0].verdict, EditVerdict::Helped);
        let exp = out.experience.unwrap();
        assert!(exp.lesson.contains("verify.py"));
    }
}
