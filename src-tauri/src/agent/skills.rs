//! Agent Skills: Claude Code / `agentskills.io` compatible reusable workflows.
//!
//! Skills are self-contained directories with a required `SKILL.md` file
//! (YAML-ish frontmatter + Markdown instructions) and optional supporting
//! folders (`references/`, `scripts/`, `templates/`, `assets/`).
//!
//! Discovery follows progressive disclosure:
//! - Only `name`, `description`, and `path` are injected into the system prompt.
//! - The model loads the full `SKILL.md` (and any `references/`) on demand via
//!   `read_skill`, or ORBIT injects it directly when the user invokes `/<name>`.
//!
//! Discovery roots (lowest to highest priority; later entries with the same
//! `name` override earlier ones):
//! 1. `~/.claude/skills/<name>/SKILL.md`  (Claude Code global compatibility)
//! 2. `~/.orbit/skills/<name>/SKILL.md`   (ORBIT global skills)
//! 3. `<ws>/.claude/skills/<name>/SKILL.md` (Claude Code workspace compatibility)
//! 4. `<ws>/.orbit/skills/<name>/SKILL.md`  (ORBIT workspace skills)

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use super::tools::canonical_tool_name;

/// Maximum bytes read from a single `SKILL.md` or reference file.
pub const MAX_SKILL_FILE_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkillScope {
    Global,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkillSource {
    Orbit,
    Claude,
}

/// Metadata for a discovered skill, returned to the UI and used at runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    /// Stable identifier used for enable/disable toggles (e.g. `global:orbit:release-notes`).
    pub key: String,
    pub name: String,
    pub description: String,
    pub scope: SkillScope,
    pub source: SkillSource,
    /// Absolute path to `SKILL.md`.
    pub path: String,
    /// Absolute path to the skill directory containing `SKILL.md`.
    pub dir_path: String,
    pub enabled: bool,
    pub allowed_tools: Vec<String>,
    pub disable_model_invocation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<String>,
    /// True when the skill lives under an ORBIT-managed directory and can be removed from Settings.
    pub removable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillFrontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub allowed_tools: Vec<String>,
    pub disable_model_invocation: bool,
    pub license: Option<String>,
    pub compatibility: Option<String>,
}

/// Parse the YAML-ish frontmatter and Markdown body of a `SKILL.md` file.
pub fn parse_skill_frontmatter(text: &str) -> (SkillFrontmatter, String) {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let Some(after_open) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    else {
        return (SkillFrontmatter::default(), text.to_string());
    };

    let mut header_end: Option<(usize, usize)> = None;
    let mut cursor = 0usize;
    for line in after_open.split_inclusive('\n') {
        let stripped = line.trim_end_matches(&['\r', '\n'][..]);
        if stripped == "---" {
            header_end = Some((cursor, cursor + line.len()));
            break;
        }
        cursor += line.len();
    }
    if header_end.is_none() && after_open[cursor..].trim_end_matches('\r') == "---" {
        header_end = Some((cursor, after_open.len()));
    }

    let Some((end_of_header, start_of_body)) = header_end else {
        return (SkillFrontmatter::default(), text.to_string());
    };

    let header = &after_open[..end_of_header];
    let body = after_open[start_of_body..].trim().to_string();

    let mut fm = SkillFrontmatter::default();
    let lines: Vec<&str> = header.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let raw_line = lines[i];
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            i += 1;
            continue;
        }
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            i += 1;
            continue;
        }
        let Some((raw_key, raw_value)) = line.split_once(':') else {
            i += 1;
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let trimmed_val = raw_value.trim();

        let (value, list_items) = if matches!(trimmed_val, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
            let folded = trimmed_val.starts_with('>');
            let mut block_lines = Vec::new();
            let mut min_indent: Option<usize> = None;
            i += 1;
            while i < lines.len() {
                let next_raw = lines[i];
                if next_raw.trim().is_empty() {
                    block_lines.push("");
                    i += 1;
                    continue;
                }
                let indent = next_raw.len() - next_raw.trim_start_matches([' ', '\t']).len();
                if indent == 0 {
                    break;
                }
                min_indent = Some(min_indent.map_or(indent, |m| m.min(indent)));
                block_lines.push(next_raw);
                i += 1;
            }
            let strip = min_indent.unwrap_or(0);
            let normalized: Vec<&str> = block_lines
                .into_iter()
                .map(|l| {
                    if l.len() >= strip {
                        &l[strip..]
                    } else {
                        l.trim()
                    }
                })
                .collect();
            let joined = if folded {
                normalized
                    .join(" ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                normalized.join("\n").trim().to_string()
            };
            (joined, Vec::new())
        } else if trimmed_val.is_empty() {
            let mut items = Vec::new();
            i += 1;
            while i < lines.len() {
                let next_raw = lines[i];
                let next_trim = next_raw.trim();
                if next_trim.is_empty() || next_trim.starts_with('#') {
                    i += 1;
                    continue;
                }
                let indent = next_raw.len() - next_raw.trim_start_matches([' ', '\t']).len();
                if indent == 0 {
                    break;
                }
                if let Some(item) = next_trim.strip_prefix("- ") {
                    let clean = unquote(item.trim());
                    if !clean.is_empty() {
                        items.push(clean);
                    }
                }
                i += 1;
            }
            (String::new(), items)
        } else {
            i += 1;
            (unquote(trimmed_val), Vec::new())
        };

        match key.as_str() {
            "name" if !value.is_empty() => fm.name = Some(value),
            "description" if !value.is_empty() => fm.description = Some(value),
            "allowed-tools" | "allowed_tools" | "tools" => {
                if !list_items.is_empty() {
                    fm.allowed_tools = list_items
                        .into_iter()
                        .map(|s| canonical_tool_name(&s).to_string())
                        .collect();
                } else {
                    fm.allowed_tools = parse_tool_list(&value);
                }
            }
            "disable-model-invocation" | "disable_model_invocation" => {
                fm.disable_model_invocation =
                    matches!(value.to_ascii_lowercase().as_str(), "true" | "yes" | "1");
            }
            "license" if !value.is_empty() => fm.license = Some(value),
            "compatibility" if !value.is_empty() => fm.compatibility = Some(value),
            _ => {}
        }
    }

    (fm, body)
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_tool_list(raw: &str) -> Vec<String> {
    let inner = raw
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    inner
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(unquote)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| canonical_tool_name(&s).to_string())
        .collect()
}

/// Validate a skill name (`a-z`, `0-9`, `-`, `_`, 1–64 chars).
pub fn validate_skill_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().to_ascii_lowercase();
    if name.is_empty() || name.len() > 64 {
        return Err("Skill name must be 1–64 characters.".into());
    }
    if name.starts_with('-') || name.ends_with('-') || name.starts_with('_') || name.ends_with('_')
    {
        return Err("Skill name cannot start or end with a hyphen or underscore.".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(
            "Skill name may only contain lowercase letters, numbers, hyphens, and underscores."
                .into(),
        );
    }
    Ok(name)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn global_orbit_skills_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".orbit").join("skills"))
}

pub fn global_claude_skills_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".claude").join("skills"))
}

pub fn workspace_orbit_skills_dir(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".orbit").join("skills")
}

pub fn workspace_claude_skills_dir(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".claude").join("skills")
}

fn skill_key(scope: SkillScope, source: SkillSource, name: &str) -> String {
    let sc = match scope {
        SkillScope::Global => "global",
        SkillScope::Workspace => "workspace",
    };
    let so = match source {
        SkillSource::Orbit => "orbit",
        SkillSource::Claude => "claude",
    };
    format!("{sc}:{so}:{name}")
}

fn scan_skills_root(
    root: &Path,
    scope: SkillScope,
    source: SkillSource,
    disabled_keys: &HashSet<String>,
) -> Vec<SkillInfo> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(meta) = fs::metadata(&skill_md) else {
            continue;
        };
        if meta.len() > MAX_SKILL_FILE_BYTES {
            continue;
        }
        let Ok(content) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let (fm, _) = parse_skill_frontmatter(&content);
        let fallback_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let raw_name = fm.name.unwrap_or(fallback_name);
        let Ok(name) = validate_skill_name(&raw_name) else {
            continue;
        };
        let description = fm.description.unwrap_or_else(|| format!("Skill '{name}'"));
        let key = skill_key(scope, source, &name);
        let enabled = !disabled_keys.contains(&key);
        found.push(SkillInfo {
            key,
            name,
            description,
            scope,
            source,
            path: skill_md.to_string_lossy().to_string(),
            dir_path: dir.to_string_lossy().to_string(),
            enabled,
            allowed_tools: fm.allowed_tools,
            disable_model_invocation: fm.disable_model_invocation,
            license: fm.license,
            compatibility: fm.compatibility,
            removable: source == SkillSource::Orbit,
        });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Discover all skills across global and workspace roots.
///
/// When multiple roots define a skill with the same `name`, higher-priority
/// roots replace lower-priority ones:
/// `~/.claude/skills` < `~/.orbit/skills` < `<ws>/.claude/skills` < `<ws>/.orbit/skills`.
pub fn load_skills(
    workspace_root: Option<&Path>,
    disabled_keys: &HashSet<String>,
) -> Vec<SkillInfo> {
    let mut by_name: HashMap<String, SkillInfo> = HashMap::new();

    if let Some(dir) = global_claude_skills_dir() {
        for skill in scan_skills_root(&dir, SkillScope::Global, SkillSource::Claude, disabled_keys)
        {
            by_name.insert(skill.name.clone(), skill);
        }
    }
    if let Some(dir) = global_orbit_skills_dir() {
        for skill in scan_skills_root(&dir, SkillScope::Global, SkillSource::Orbit, disabled_keys) {
            by_name.insert(skill.name.clone(), skill);
        }
    }
    if let Some(ws) = workspace_root {
        for skill in scan_skills_root(
            &workspace_claude_skills_dir(ws),
            SkillScope::Workspace,
            SkillSource::Claude,
            disabled_keys,
        ) {
            by_name.insert(skill.name.clone(), skill);
        }
        for skill in scan_skills_root(
            &workspace_orbit_skills_dir(ws),
            SkillScope::Workspace,
            SkillSource::Orbit,
            disabled_keys,
        ) {
            by_name.insert(skill.name.clone(), skill);
        }
    }

    let mut list: Vec<SkillInfo> = by_name.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

/// Build the progressive-disclosure `<available_skills>` section for the system prompt.
pub fn roster_prompt(skills: &[SkillInfo]) -> String {
    let visible: Vec<&SkillInfo> = skills
        .iter()
        .filter(|s| s.enabled && !s.disable_model_invocation)
        .collect();
    if visible.is_empty() {
        return String::new();
    }

    let mut out = String::from(
        "\n\nAvailable skills (progressive disclosure — call `read_skill` with the skill `name` \
         to load its full SKILL.md instructions before executing a matching task):\n",
    );
    for skill in visible {
        out.push_str(&format!("- {}: {}\n", skill.name, skill.description));
    }
    out
}

/// Find all enabled skills explicitly invoked via `/<skill-name>` anywhere in
/// a user message (at the start of the message or preceded by whitespace).
///
/// Matches are returned in first-seen order, deduplicated by skill name, along
/// with each skill's `SKILL.md` body.
pub fn match_slash_skills<'a>(
    skills: &'a [SkillInfo],
    user_text: &str,
) -> Vec<(&'a SkillInfo, String)> {
    let mut matched = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    for token in user_text.split_whitespace() {
        let Some(rest) = token.strip_prefix('/') else {
            continue;
        };
        let raw_name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        // Ignore path-like tokens such as `/foo/bar` so file paths never
        // accidentally invoke a skill named `foo`.
        if raw_name.is_empty() || rest[raw_name.len()..].starts_with('/') {
            continue;
        }
        let needle = raw_name.to_ascii_lowercase();
        let Some(skill) = skills.iter().find(|s| s.enabled && s.name == needle) else {
            continue;
        };
        if !seen.insert(skill.name.as_str()) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&skill.path) else {
            continue;
        };
        let (_, body) = parse_skill_frontmatter(&content);
        matched.push((skill, body));
    }

    matched
}

/// Check if a user message invokes a `/<skill-name>` and return the first
/// matching skill along with its full `SKILL.md` body.
#[allow(dead_code)]
pub fn match_slash_skill<'a>(
    skills: &'a [SkillInfo],
    user_text: &str,
) -> Option<(&'a SkillInfo, String)> {
    match_slash_skills(skills, user_text).into_iter().next()
}

/// Safely read `SKILL.md` (or a relative file inside the skill directory, such as
/// `references/guide.md`) for an enabled skill.
pub fn read_skill_file(
    skills: &[SkillInfo],
    skill_name: &str,
    relative_path: Option<&str>,
) -> Result<String, String> {
    let needle = skill_name.trim().to_ascii_lowercase();
    let skill = skills
        .iter()
        .find(|s| s.enabled && s.name == needle)
        .ok_or_else(|| {
            let available: Vec<&str> = skills
                .iter()
                .filter(|s| s.enabled)
                .map(|s| s.name.as_str())
                .collect();
            if available.is_empty() {
                format!(
                    "Unknown or disabled skill '{skill_name}'. No skills are currently enabled."
                )
            } else {
                format!(
                    "Unknown or disabled skill '{skill_name}'. Enabled skills: {}.",
                    available.join(", ")
                )
            }
        })?;

    let base_dir = fs::canonicalize(&skill.dir_path)
        .map_err(|e| format!("Skill directory unavailable: {e}"))?;

    let rel = relative_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("SKILL.md");

    let rel_path = Path::new(rel);
    if rel_path.is_absolute()
        || rel_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("Skill file path must be relative to the skill directory.".into());
    }

    let target = fs::canonicalize(base_dir.join(rel_path))
        .map_err(|e| format!("Could not open '{rel}' in skill '{needle}': {e}"))?;

    if !target.starts_with(&base_dir) {
        return Err("Skill file path escapes the skill directory.".into());
    }
    let meta = fs::metadata(&target).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("'{rel}' is not a file."));
    }
    if meta.len() > MAX_SKILL_FILE_BYTES {
        return Err(format!("'{rel}' is too large to read."));
    }

    fs::read_to_string(&target).map_err(|e| format!("Could not read '{rel}': {e}"))
}

/* -------------------------------------------------------------------------- */
/* SQLite persistence for disabled skills                                     */
/* -------------------------------------------------------------------------- */

async fn ensure_table(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_disabled_skills ( \
             skill_key TEXT PRIMARY KEY, \
             disabled_at INTEGER NOT NULL \
         )",
    )
    .execute(pool)
    .await
    .map_err(|e| format!("Failed to initialise agent_disabled_skills: {e}"))?;
    Ok(())
}

pub async fn load_disabled_skills(pool: &SqlitePool) -> HashSet<String> {
    if ensure_table(pool).await.is_err() {
        return HashSet::new();
    }
    let rows: Vec<(String,)> = sqlx::query_as("SELECT skill_key FROM agent_disabled_skills")
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    rows.into_iter().map(|(k,)| k).collect()
}

pub async fn set_skill_enabled(
    pool: &SqlitePool,
    skill_key: &str,
    enabled: bool,
) -> Result<(), String> {
    ensure_table(pool).await?;
    if enabled {
        sqlx::query("DELETE FROM agent_disabled_skills WHERE skill_key = ?1")
            .bind(skill_key)
            .execute(pool)
            .await
            .map_err(|e| format!("Failed to enable skill: {e}"))?;
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        sqlx::query(
            "INSERT OR REPLACE INTO agent_disabled_skills (skill_key, disabled_at) VALUES (?1, ?2)",
        )
        .bind(skill_key)
        .bind(now)
        .execute(pool)
        .await
        .map_err(|e| format!("Failed to disable skill: {e}"))?;
    }
    Ok(())
}

/* -------------------------------------------------------------------------- */
/* Install, create, and remove helpers                                        */
/* -------------------------------------------------------------------------- */

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Could not create {}: {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("Could not read {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        if file_name == ".git" {
            continue;
        }
        let target = dst.join(file_name);
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else if path.is_file() {
            fs::copy(&path, &target)
                .map_err(|e| format!("Could not copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Discover all directories containing a `SKILL.md` under `root` (up to depth 3).
fn find_skill_dirs(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if root.join("SKILL.md").is_file() {
        out.push(root.to_path_buf());
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if p.is_dir()
            && !matches!(
                name.as_ref(),
                ".git" | "node_modules" | "target" | "dist" | "build"
            )
        {
            find_skill_dirs(&p, depth - 1, out);
        }
    }
}

/// Install one or more skills from a local directory into `target_root`.
pub fn install_from_folder(
    folder: &Path,
    target_root: &Path,
    scope: SkillScope,
) -> Result<Vec<SkillInfo>, String> {
    if !folder.is_dir() {
        return Err(format!("'{}' is not a directory.", folder.display()));
    }
    let mut skill_dirs = Vec::new();
    find_skill_dirs(folder, 3, &mut skill_dirs);
    if skill_dirs.is_empty() {
        return Err("No SKILL.md found in that folder.".into());
    }

    fs::create_dir_all(target_root)
        .map_err(|e| format!("Could not create skills directory: {e}"))?;

    let mut installed = Vec::new();
    for dir in skill_dirs {
        let content = fs::read_to_string(dir.join("SKILL.md"))
            .map_err(|e| format!("Could not read SKILL.md: {e}"))?;
        let (fm, _) = parse_skill_frontmatter(&content);
        let fallback_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let name = validate_skill_name(&fm.name.unwrap_or(fallback_name))?;
        let dest = target_root.join(&name);
        if dest.exists() {
            fs::remove_dir_all(&dest)
                .map_err(|e| format!("Could not replace existing skill '{name}': {e}"))?;
        }
        copy_dir_recursive(&dir, &dest)?;
        let description = fm.description.unwrap_or_else(|| format!("Skill '{name}'"));
        installed.push(SkillInfo {
            key: skill_key(scope, SkillSource::Orbit, &name),
            name,
            description,
            scope,
            source: SkillSource::Orbit,
            path: dest.join("SKILL.md").to_string_lossy().to_string(),
            dir_path: dest.to_string_lossy().to_string(),
            enabled: true,
            allowed_tools: fm.allowed_tools,
            disable_model_invocation: fm.disable_model_invocation,
            license: fm.license,
            compatibility: fm.compatibility,
            removable: true,
        });
    }
    Ok(installed)
}

/// Normalize a GitHub shorthand (`owner/repo`, `owner/repo/subpath`), GitHub browser URL
/// (`https://github.com/owner/repo/tree/branch/subpath`), or full Git URL into
/// `(clone_url, optional_subpath)`.
pub fn parse_git_source(raw: &str) -> Result<(String, Option<String>), String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Please enter a GitHub repository or Git URL.".into());
    }
    if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
    {
        let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            let owner = parts[0];
            let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
            let clone_url = format!("https://github.com/{owner}/{repo}.git");
            let subpath = if parts.len() >= 5 && matches!(parts[2], "tree" | "blob") {
                let mut sub_parts = parts[4..].to_vec();
                if sub_parts
                    .last()
                    .is_some_and(|p| p.eq_ignore_ascii_case("SKILL.md"))
                {
                    sub_parts.pop();
                }
                if sub_parts.is_empty() {
                    None
                } else {
                    Some(sub_parts.join("/"))
                }
            } else if parts.len() > 2 && !matches!(parts[2], "tree" | "blob") {
                Some(parts[2..].join("/"))
            } else {
                None
            };
            return Ok((clone_url, subpath));
        }
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("git@")
    {
        return Ok((trimmed.to_string(), None));
    }
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return Err("Use `owner/repo`, `owner/repo/path/to/skill`, or a full Git URL.".into());
    }
    let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
    let clone_url = format!("https://github.com/{}/{repo}.git", parts[0]);
    let subpath = if parts.len() > 2 {
        Some(parts[2..].join("/"))
    } else {
        None
    };
    Ok((clone_url, subpath))
}

/// Shallow-clone a Git repository to a temporary directory and install any discovered skills.
pub fn install_from_git(
    source: &str,
    target_root: &Path,
    scope: SkillScope,
) -> Result<Vec<SkillInfo>, String> {
    let (clone_url, subpath) = parse_git_source(source)?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir().join(format!("orbit-skill-install-{stamp}"));

    let mut cmd = Command::new("git");
    cmd.args(["clone", "--depth", "1", &clone_url])
        .arg(&temp_dir);
    crate::command_no_window(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run git: {e}"))?;

    if !output.status.success() {
        let _ = fs::remove_dir_all(&temp_dir);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git clone failed: {}", stderr.trim()));
    }

    let search_root = match subpath {
        Some(sub) => temp_dir.join(sub),
        None => temp_dir.clone(),
    };
    let result = install_from_folder(&search_root, target_root, scope);
    let _ = fs::remove_dir_all(&temp_dir);
    result
}

/// Create a new ORBIT-managed skill with `SKILL.md`.
pub fn create_skill(
    raw_name: &str,
    description: &str,
    body: &str,
    target_root: &Path,
    scope: SkillScope,
) -> Result<SkillInfo, String> {
    let name = validate_skill_name(raw_name)?;
    let desc = description.trim();
    if desc.is_empty() {
        return Err("Skill description cannot be empty.".into());
    }
    let dir = target_root.join(&name);
    if dir.exists() {
        return Err(format!("Skill '{name}' already exists."));
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create skill folder: {e}"))?;
    let skill_md = dir.join("SKILL.md");
    let quoted_desc =
        serde_json::to_string(desc).unwrap_or_else(|_| format!("\"{}\"", desc.replace('"', "'")));
    let content = format!(
        "---\nname: {name}\ndescription: {quoted_desc}\n---\n\n{}\n",
        body.trim()
    );
    fs::write(&skill_md, content).map_err(|e| format!("Could not write SKILL.md: {e}"))?;
    Ok(SkillInfo {
        key: skill_key(scope, SkillSource::Orbit, &name),
        name,
        description: desc.to_string(),
        scope,
        source: SkillSource::Orbit,
        path: skill_md.to_string_lossy().to_string(),
        dir_path: dir.to_string_lossy().to_string(),
        enabled: true,
        allowed_tools: Vec::new(),
        disable_model_invocation: false,
        license: None,
        compatibility: None,
        removable: true,
    })
}

/// Delete an ORBIT-managed skill directory. Refuses to delete anything outside
/// `~/.orbit/skills` or `<workspace>/.orbit/skills`.
pub fn remove_skill(dir_path: &Path, workspace_root: Option<&Path>) -> Result<(), String> {
    let target =
        fs::canonicalize(dir_path).map_err(|e| format!("Skill directory not found: {e}"))?;

    let mut allowed_roots = Vec::new();
    if let Some(g) = global_orbit_skills_dir().and_then(|p| fs::canonicalize(p).ok()) {
        allowed_roots.push(g);
    }
    if let Some(ws) =
        workspace_root.and_then(|r| fs::canonicalize(workspace_orbit_skills_dir(r)).ok())
    {
        allowed_roots.push(ws);
    }

    let is_direct_child = allowed_roots
        .iter()
        .any(|root| target.parent() == Some(root.as_path()));
    if !is_direct_child {
        return Err("Only ORBIT-managed skills can be removed from Settings.".into());
    }

    fs::remove_dir_all(&target).map_err(|e| format!("Could not remove skill: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_extended_frontmatter() {
        let raw = "\u{feff}---\nname: release-notes\ndescription: \"Generates release notes.\"\nallowed-tools: Read, Bash\ndisable-model-invocation: true\nlicense: MIT\n---\n\n# Body\nDo the thing.";
        let (fm, body) = parse_skill_frontmatter(raw);
        assert_eq!(fm.name.as_deref(), Some("release-notes"));
        assert_eq!(fm.description.as_deref(), Some("Generates release notes."));
        assert_eq!(fm.allowed_tools, vec!["read_file", "run_command"]);
        assert!(fm.disable_model_invocation);
        assert_eq!(fm.license.as_deref(), Some("MIT"));
        assert_eq!(body, "# Body\nDo the thing.");
    }

    #[test]
    fn validates_skill_names() {
        assert_eq!(validate_skill_name("my-skill-1").unwrap(), "my-skill-1");
        assert!(validate_skill_name("-bad").is_err());
        assert!(validate_skill_name("bad-").is_err());
        assert!(validate_skill_name("bad name").is_err());
        assert!(validate_skill_name("").is_err());
    }

    #[test]
    fn read_skill_file_rejects_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let skill_dir = tmp.path().join("demo");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: demo\ndescription: Demo\n---\nHello",
        )
        .unwrap();
        let skills = vec![SkillInfo {
            key: "workspace:orbit:demo".into(),
            name: "demo".into(),
            description: "Demo".into(),
            scope: SkillScope::Workspace,
            source: SkillSource::Orbit,
            path: skill_dir.join("SKILL.md").to_string_lossy().to_string(),
            dir_path: skill_dir.to_string_lossy().to_string(),
            enabled: true,
            allowed_tools: vec![],
            disable_model_invocation: false,
            license: None,
            compatibility: None,
            removable: true,
        }];
        assert!(
            read_skill_file(&skills, "demo", None)
                .unwrap()
                .contains("Hello")
        );
        assert!(read_skill_file(&skills, "demo", Some("../secret.txt")).is_err());
    }

    #[test]
    fn parses_git_shorthand_and_urls() {
        let (url, sub) = parse_git_source("anthropics/skills").unwrap();
        assert_eq!(url, "https://github.com/anthropics/skills.git");
        assert_eq!(sub, None);

        let (url, sub) = parse_git_source("anthropics/skills/skills/pdf").unwrap();
        assert_eq!(url, "https://github.com/anthropics/skills.git");
        assert_eq!(sub.as_deref(), Some("skills/pdf"));

        let (url, sub) =
            parse_git_source("https://github.com/anthropics/skills/tree/main/skills/pdf").unwrap();
        assert_eq!(url, "https://github.com/anthropics/skills.git");
        assert_eq!(sub.as_deref(), Some("skills/pdf"));

        let (url, sub) =
            parse_git_source("https://github.com/anthropics/skills/blob/main/skills/pdf/SKILL.md")
                .unwrap();
        assert_eq!(url, "https://github.com/anthropics/skills.git");
        assert_eq!(sub.as_deref(), Some("skills/pdf"));
    }

    #[test]
    fn parses_multiline_frontmatter_and_yaml_lists() {
        let raw = "---\nname: generative_ui\ndescription: >\n  Render interactive HTML\n  widgets inline.\nallowed-tools:\n  - Read\n  - Bash\n---\n\nBody text.";
        let (fm, body) = parse_skill_frontmatter(raw);
        assert_eq!(fm.name.as_deref(), Some("generative_ui"));
        assert_eq!(
            fm.description.as_deref(),
            Some("Render interactive HTML widgets inline.")
        );
        assert_eq!(fm.allowed_tools, vec!["read_file", "run_command"]);
        assert_eq!(body, "Body text.");
        assert_eq!(
            validate_skill_name("generative_ui").unwrap(),
            "generative_ui"
        );
    }

    #[test]
    fn matches_multiple_slash_skills_anywhere_in_message() {
        let tmp = tempfile::tempdir().unwrap();
        let make_skill = |name: &str, body: &str, enabled: bool| {
            let dir = tmp.path().join(name);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("SKILL.md");
            fs::write(
                &path,
                format!("---\nname: {name}\ndescription: {name}\n---\n{body}"),
            )
            .unwrap();
            SkillInfo {
                key: format!("workspace:orbit:{name}"),
                name: name.into(),
                description: name.into(),
                scope: SkillScope::Workspace,
                source: SkillSource::Orbit,
                path: path.to_string_lossy().to_string(),
                dir_path: dir.to_string_lossy().to_string(),
                enabled,
                allowed_tools: vec![],
                disable_model_invocation: false,
                license: None,
                compatibility: None,
                removable: true,
            }
        };

        let skills = vec![
            make_skill("blender", "Use Blender tools.", true),
            make_skill("ui-design", "Design clean UI.", true),
            make_skill("disabled-skill", "Should not run.", false),
        ];

        let hits = match_slash_skills(
            &skills,
            "Build a scene with /blender, /ui-design, /blender, /disabled-skill and /blender/path.py",
        );
        let names: Vec<&str> = hits.iter().map(|(s, _)| s.name.as_str()).collect();
        assert_eq!(names, vec!["blender", "ui-design"]);
        assert_eq!(hits[0].1, "Use Blender tools.");
        assert_eq!(hits[1].1, "Design clean UI.");

        // Pure file path `/blender/foo` should not trigger skill `blender`.
        assert!(match_slash_skills(&skills, "Check /blender/foo.py").is_empty());
    }
}
