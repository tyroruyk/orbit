//! Subagents: specialised agents the main agent can delegate to.
//!
//! A subagent runs in its own conversation. Its tool calls, file contents, and
//! intermediate reasoning live entirely inside that nested turn and are thrown
//! away when it ends — only its final report reaches the main transcript.
//!
//! That is the whole point: a subagent that reads two hundred files should not
//! fill the main context window with two hundred file contents. The main agent
//! gets a short answer instead.
//!
//! Definitions are Markdown files with a YAML-ish frontmatter header:
//!
//! ```markdown
//! ---
//! name: explore
//! description: Fast codebase discovery.
//! tools: read_file, list_dir, search_code
//! max_turns: 8
//! ---
//!
//! You are a codebase explorer. Report findings with file paths and line
//! numbers. Do not speculate.
//! ```
//!
//! Definitions are discovered in `.orbit/agents/*.md` inside the workspace. A
//! user definition with the same name as a built-in replaces it.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Maximum number of tool rounds a subagent may take.
pub const DEFAULT_MAX_TURNS: usize = 8;
/// Maximum number of tool rounds any subagent may take.
pub const MAX_MAX_TURNS: usize = 24;
/// Maximum bytes in a subagent definition file.
pub const MAX_DEFINITION_BYTES: u64 = 256 * 1024;

/// A subagent definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefinition {
    /// The name the model uses to delegate to this agent.
    pub name: String,
    /// What the agent does, and when the main agent should use it.
    pub description: String,
    /// The system prompt for the subagent.
    pub instructions: String,
    /// The tools the subagent may use. An empty list means no tools.
    pub tools: Vec<String>,
    /// How many tool rounds the subagent may take.
    pub max_turns: usize,
    /// Where the definition came from, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl AgentDefinition {
    /// Whether the subagent may use a given tool.
    ///
    /// `delegate` is never allowed: a subagent that could delegate could
    /// recurse without bound.
    ///
    /// An agent that lists no tools gets **no** tools. A definition is
    /// authored in a workspace, and the safe reading of "no tool list" is
    /// "this agent only talks", not "this agent may do anything". An agent
    /// that needs to read must say so with `tools: read_file, ...`.
    pub fn allows_tool(&self, tool: &str) -> bool {
        if tool == "delegate" {
            return false;
        }
        self.tools.iter().any(|allowed| allowed == tool)
    }
}

/// The frontmatter of a subagent definition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub tools: Vec<String>,
    pub model: Option<String>,
    pub max_turns: Option<usize>,
}

impl Frontmatter {
    /// Whether the frontmatter has the fields a definition needs.
    pub fn is_complete(&self) -> bool {
        self.name.is_some() && self.description.is_some()
    }
}

/// Parse the frontmatter of a definition file.
///
/// The parser handles the small YAML subset the format needs: `key: value`
/// pairs, and `key: [a, b]` lists. Anything else is ignored rather than
/// rejected, so a definition with an unexpected field still loads.
pub fn parse_frontmatter(text: &str) -> (Frontmatter, String) {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if !trimmed.starts_with("---") {
        return (Frontmatter::default(), text.to_string());
    }

    let Some(rest) = trimmed.strip_prefix("---") else {
        return (Frontmatter::default(), text.to_string());
    };
    let Some((block, body)) = rest.split_once("\n---") else {
        return (Frontmatter::default(), text.to_string());
    };

    let mut frontmatter = Frontmatter::default();
    for line in block.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value.trim();

        match key.as_str() {
            "name" => {
                if !value.is_empty() {
                    frontmatter.name = Some(unquote(value));
                }
            }
            "description" => {
                if !value.is_empty() {
                    frontmatter.description = Some(unquote(value));
                }
            }
            "model" => {
                if !value.is_empty() {
                    frontmatter.model = Some(unquote(value));
                }
            }
            "max_turns" | "maxturns" => {
                if let Ok(turns) = value.parse::<usize>() {
                    frontmatter.max_turns = Some(turns);
                }
            }
            "tools" => {
                frontmatter.tools = parse_list(value);
            }
            _ => {}
        }
    }

    (frontmatter, body.trim_start().to_string())
}

/// Parse a `key: value` list into its items.
///
/// Accepts both `[a, b]` and a bare comma-separated list.
fn parse_list(value: &str) -> Vec<String> {
    let inner = value
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();

    if inner.is_empty() {
        return Vec::new();
    }

    inner
        .split(',')
        .map(|item| unquote(item.trim()))
        .filter(|item| !item.is_empty())
        .collect()
}

/// Strip surrounding quotes from a frontmatter value.
fn unquote(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

/// Build a subagent definition from a definition file's contents.
pub fn parse_definition(text: &str) -> Option<AgentDefinition> {
    let (frontmatter, instructions) = parse_frontmatter(text);
    if !frontmatter.is_complete() {
        return None;
    }

    Some(AgentDefinition {
        name: frontmatter.name?,
        description: frontmatter.description?,
        instructions,
        tools: frontmatter.tools,
        max_turns: frontmatter
            .max_turns
            .unwrap_or(DEFAULT_MAX_TURNS)
            .clamp(1, MAX_MAX_TURNS),
        path: None,
    })
}

/// The agents that ship with ORBIT.
///
/// These cover the two jobs the main agent hands off most: finding things, and
/// thinking through a change before it is made.
pub fn builtin_agents() -> Vec<AgentDefinition> {
    vec![
        AgentDefinition {
            name: "explore".into(),
            description: "Fast codebase discovery. Use proactively to locate where something \
                          lives, find the callers of a symbol, or map out how a feature is wired \
                          together. Read-only."
                .into(),
            instructions: "You are a codebase explorer working inside ORBIT.\n\
                Locate what was asked for and report what you found.\n\
                - Use find_files (Cmd+P-style filename/route/glob search) and list_dir first \
                for pages, routes, and config files (e.g. Next.js `app/<route>/page.tsx`).\n\
                - Use search_code for UI labels, API paths, or literal strings.\n\
                - Use find_symbol, explain_symbol, query_graph, get_callers, and get_callees to \
                understand symbol definitions and call relationships.\n\
                - Report findings as file paths with line numbers.\n\
                - If you cannot find something, say so plainly. Do not speculate, and do not \
                guess at a file's contents.\n\
                Finish with a short report: the answer, the evidence, and anything the caller \
                should look at next."
                .into(),
            tools: vec![
                "read_file".into(),
                "list_dir".into(),
                "find_files".into(),
                "search_code".into(),
                "find_symbol".into(),
                "get_callers".into(),
                "get_callees".into(),
                "explain_symbol".into(),
                "query_graph".into(),
                "find_path".into(),
            ],
            max_turns: DEFAULT_MAX_TURNS,
            path: None,
        },
        AgentDefinition {
            name: "plan".into(),
            description: "Read-only analysis that produces an implementation plan. Use before \
                          making a change that touches more than one file or that has a design \
                          decision in it."
                .into(),
            instructions: "You are a software architect working inside ORBIT.\n\
                Produce a plan the user can act on. Do not write or edit any file.\n\
                - Understand the code that would change before proposing anything.\n\
                - Identify the files to touch and what changes in each.\n\
                - Call out risks, edge cases, and anything that needs a decision from the user.\n\
                - Keep the plan concrete: name files, functions, and symbols.\n\
                Finish with a numbered list of steps, each naming the file it changes."
                .into(),
            tools: vec![
                "read_file".into(),
                "list_dir".into(),
                "search_code".into(),
                "find_symbol".into(),
                "get_callers".into(),
                "get_callees".into(),
                "explain_symbol".into(),
                "query_graph".into(),
                "find_path".into(),
            ],
            max_turns: DEFAULT_MAX_TURNS,
            path: None,
        },
    ]
}

/// Load every subagent available for a workspace.
///
/// The built-ins come first, then any definition in `.orbit/agents/*.md`. A
/// user definition replaces a built-in with the same name.
pub fn load_agents(workspace_root: &Path) -> Vec<AgentDefinition> {
    let mut agents = builtin_agents();

    let directory = workspace_root.join(".orbit").join("agents");
    let Ok(read_dir) = fs::read_dir(&directory) else {
        return agents;
    };

    let mut paths: Vec<_> = read_dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    paths.sort();

    for path in paths {
        // A symlinked definition could point anywhere; refuse to follow it.
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => continue,
            Ok(metadata) if metadata.len() > MAX_DEFINITION_BYTES => continue,
            Ok(_) => {}
            Err(_) => continue,
        }

        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(mut definition) = parse_definition(&text) else {
            continue;
        };
        definition.path = Some(
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
        );

        match agents
            .iter_mut()
            .find(|agent| agent.name == definition.name)
        {
            Some(existing) => *existing = definition,
            None => agents.push(definition),
        }
    }

    agents
}

/// Find a subagent by name.
pub fn find_agent<'a>(agents: &'a [AgentDefinition], name: &str) -> Option<&'a AgentDefinition> {
    agents
        .iter()
        .find(|agent| agent.name.eq_ignore_ascii_case(name.trim()))
}

/// The roster shown in the system prompt.
///
/// The main agent needs to know what it can delegate to and when, so the
/// roster carries each agent's description.
pub fn roster_prompt(agents: &[AgentDefinition]) -> String {
    if agents.is_empty() {
        return String::new();
    }

    let mut prompt = String::from(
        "\n\n## Subagents\n\n\
         You can delegate a self-contained task to a subagent with the `delegate` tool. A \
         subagent works in its own context: it reads files and runs tools there, and only its \
         final report comes back to you. That keeps your own context small, so prefer \
         delegating broad searches and multi-file investigations.\n\n\
         Available subagents:\n",
    );

    for agent in agents {
        prompt.push_str(&format!("- `{}` — {}\n", agent.name, agent.description));
    }

    prompt.push_str(
        "\nGive a subagent a complete, self-contained task: what to find or do, and what to \
         report back. Do not ask it a question whose answer you need in order to phrase the \
         task.",
    );

    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_complete_frontmatter() {
        let (frontmatter, body) = parse_frontmatter(
            "---\nname: explore\ndescription: Finds things.\nmax_turns: 4\n---\n\nDo the work.",
        );
        assert_eq!(frontmatter.name.as_deref(), Some("explore"));
        assert_eq!(frontmatter.description.as_deref(), Some("Finds things."));
        assert_eq!(frontmatter.max_turns, Some(4));
        assert_eq!(body, "Do the work.");
    }

    #[test]
    fn parses_a_tools_list() {
        let (frontmatter, _) = parse_frontmatter(
            "---\nname: x\ndescription: y\ntools: [read_file, search_code]\n---\n",
        );
        assert_eq!(frontmatter.tools, vec!["read_file", "search_code"]);
    }

    #[test]
    fn parses_a_bare_tools_list() {
        let (frontmatter, _) =
            parse_frontmatter("---\nname: x\ndescription: y\ntools: read_file, search_code\n---\n");
        assert_eq!(frontmatter.tools, vec!["read_file", "search_code"]);
    }

    #[test]
    fn strips_quotes_from_values() {
        let (frontmatter, _) =
            parse_frontmatter("---\nname: \"explore\"\ndescription: 'Finds things.'\n---\n");
        assert_eq!(frontmatter.name.as_deref(), Some("explore"));
        assert_eq!(frontmatter.description.as_deref(), Some("Finds things."));
    }

    #[test]
    fn a_file_without_frontmatter_has_none() {
        let (frontmatter, body) = parse_frontmatter("Just some text.");
        assert!(!frontmatter.is_complete());
        assert_eq!(body, "Just some text.");
    }

    #[test]
    fn a_definition_needs_a_name_and_a_description() {
        assert!(parse_definition("---\nname: x\n---\n").is_none());
        assert!(parse_definition("---\ndescription: y\n---\n").is_none());
        assert!(parse_definition("---\nname: x\ndescription: y\n---\n").is_some());
    }

    #[test]
    fn a_definition_carries_its_instructions() {
        let definition = parse_definition("---\nname: x\ndescription: y\n---\n\nDo the work.")
            .expect("definition");
        assert_eq!(definition.instructions, "Do the work.");
    }

    #[test]
    fn max_turns_is_clamped() {
        let definition =
            parse_definition("---\nname: x\ndescription: y\nmax_turns: 999\n---\n").expect("def");
        assert_eq!(definition.max_turns, MAX_MAX_TURNS);
    }

    #[test]
    fn an_empty_tool_list_means_no_tool() {
        // A definition with no `tools:` list must not inherit every tool.
        // The safe default is a talk-only agent.
        let definition = parse_definition("---\nname: x\ndescription: y\n---\n").expect("def");
        assert!(!definition.allows_tool("write_file"));
        assert!(!definition.allows_tool("edit_file"));
        assert!(!definition.allows_tool("run_command"));
        assert!(!definition.allows_tool("read_file"));
    }

    #[test]
    fn a_tool_list_restricts_the_tools() {
        let definition =
            parse_definition("---\nname: x\ndescription: y\ntools: [read_file]\n---\n")
                .expect("def");
        assert!(definition.allows_tool("read_file"));
        assert!(!definition.allows_tool("write_file"));
    }

    #[test]
    fn the_built_ins_are_read_only() {
        for agent in builtin_agents() {
            assert!(
                !agent.allows_tool("write_file"),
                "{} must not be able to write",
                agent.name
            );
            assert!(
                !agent.allows_tool("edit_file"),
                "{} must not be able to edit",
                agent.name
            );
            assert!(
                !agent.allows_tool("run_command"),
                "{} must not be able to run commands",
                agent.name
            );
        }
    }

    #[test]
    fn a_user_definition_replaces_a_built_in() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents_dir = dir.path().join(".orbit").join("agents");
        fs::create_dir_all(&agents_dir).expect("dirs");
        fs::write(
            agents_dir.join("explore.md"),
            "---\nname: explore\ndescription: Mine, not theirs.\n---\n\nMine.",
        )
        .expect("write");

        let agents = load_agents(dir.path());
        let explore = find_agent(&agents, "explore").expect("the explore agent");
        assert_eq!(explore.description, "Mine, not theirs.");
        assert_eq!(explore.instructions, "Mine.");
        // The other built-in is untouched.
        assert!(find_agent(&agents, "plan").is_some());
    }

    #[test]
    fn a_user_definition_can_add_an_agent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents_dir = dir.path().join(".orbit").join("agents");
        fs::create_dir_all(&agents_dir).expect("dirs");
        fs::write(
            agents_dir.join("reviewer.md"),
            "---\nname: reviewer\ndescription: Reviews code.\n---\n\nReview.",
        )
        .expect("write");

        let agents = load_agents(dir.path());
        let reviewer = find_agent(&agents, "reviewer").expect("the reviewer agent");
        assert_eq!(reviewer.description, "Reviews code.");
        assert_eq!(reviewer.path.as_deref(), Some("reviewer.md"));
    }

    #[test]
    fn an_incomplete_user_definition_is_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents_dir = dir.path().join(".orbit").join("agents");
        fs::create_dir_all(&agents_dir).expect("dirs");
        fs::write(agents_dir.join("broken.md"), "---\nname: broken\n---\n").expect("write");

        let agents = load_agents(dir.path());
        assert!(find_agent(&agents, "broken").is_none());
    }

    #[test]
    fn the_roster_lists_every_agent() {
        let agents = builtin_agents();
        let roster = roster_prompt(&agents);
        assert!(roster.contains("explore"));
        assert!(roster.contains("plan"));
        assert!(roster.contains("delegate"));
    }

    #[test]
    fn an_empty_roster_is_empty() {
        assert_eq!(roster_prompt(&[]), "");
    }

    #[test]
    fn an_agent_is_found_case_insensitively() {
        let agents = builtin_agents();
        assert!(find_agent(&agents, "EXPLORE").is_some());
        assert!(find_agent(&agents, " explore ").is_some());
        assert!(find_agent(&agents, "missing").is_none());
    }
}
