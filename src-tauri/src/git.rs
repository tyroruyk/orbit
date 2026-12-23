//! Native Git integration for ORBIT's Version inspector tab.
//!
//! Shelling out to the system `git` binary avoids heavy native-TLS / libgit2
//! build dependencies while respecting the user's existing `.gitconfig`,
//! SSH keys, and credential helpers.

use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitFileChange {
    pub path: String,
    /// Single-letter git status code (`M`, `A`, `D`, `R`, `C`, `U`, `?`).
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub is_repo: bool,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<GitFileChange>,
    pub unstaged: Vec<GitFileChange>,
    pub untracked: Vec<GitFileChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitEntry {
    pub hash: String,
    pub short_hash: String,
    pub message: String,
    pub author: String,
    pub relative_time: String,
}

fn run_git(workspace: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(workspace);
    crate::command_no_window(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run git: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("git {:?} exited with {}", args, output.status)
        })
    }
}

/// Parse `git status --porcelain=v1 -b` output into structured `GitStatus`.
pub fn parse_porcelain_status(raw: &str) -> GitStatus {
    let mut branch = String::new();
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut untracked = Vec::new();

    for line in raw.lines() {
        if let Some(header) = line.strip_prefix("## ") {
            // Examples:
            // "main...origin/main [ahead 2, behind 1]"
            // "No commits yet on main"
            // "HEAD (no branch)"
            if let Some(rest) = header.strip_prefix("No commits yet on ") {
                branch = rest.trim().to_string();
            } else {
                let (branch_part, bracket_part) = match header.find(" [") {
                    Some(idx) => (&header[..idx], Some(&header[idx + 2..])),
                    None => (header, None),
                };
                branch = branch_part
                    .split("...")
                    .next()
                    .unwrap_or(branch_part)
                    .trim()
                    .to_string();

                if let Some(brackets) = bracket_part {
                    let trimmed = brackets.trim_end_matches(']');
                    for part in trimmed.split(',') {
                        let p = part.trim();
                        if let Some(n) = p.strip_prefix("ahead ") {
                            ahead = n.trim().parse().unwrap_or(0);
                        } else if let Some(n) = p.strip_prefix("behind ") {
                            behind = n.trim().parse().unwrap_or(0);
                        }
                    }
                }
            }
            continue;
        }

        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let path = line[3..].trim().trim_matches('"').to_string();
        if path.is_empty() {
            continue;
        }

        if x == '?' && y == '?' {
            untracked.push(GitFileChange {
                path,
                status: "?".to_string(),
            });
            continue;
        }

        if x != ' ' && x != '?' {
            staged.push(GitFileChange {
                path: path.clone(),
                status: x.to_string(),
            });
        }
        if y != ' ' && y != '?' {
            unstaged.push(GitFileChange {
                path,
                status: y.to_string(),
            });
        }
    }

    GitStatus {
        is_repo: true,
        branch: if branch.is_empty() {
            "HEAD".to_string()
        } else {
            branch
        },
        ahead,
        behind,
        staged,
        unstaged,
        untracked,
    }
}

pub fn status(workspace: &Path) -> Result<GitStatus, String> {
    let check = run_git(workspace, &["rev-parse", "--is-inside-work-tree"]);
    if check.is_err() {
        return Ok(GitStatus {
            is_repo: false,
            branch: String::new(),
            ahead: 0,
            behind: 0,
            staged: Vec::new(),
            unstaged: Vec::new(),
            untracked: Vec::new(),
        });
    }

    let raw = run_git(workspace, &["status", "--porcelain=v1", "-b"])?;
    Ok(parse_porcelain_status(&raw))
}

pub fn diff_file(workspace: &Path, path: &str, staged: bool) -> Result<String, String> {
    let args: Vec<&str> = if staged {
        vec!["diff", "--cached", "--", path]
    } else {
        vec!["diff", "--", path]
    };
    run_git(workspace, &args)
}

pub fn stage_paths(workspace: &Path, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        run_git(workspace, &["add", "-A"])?;
        return Ok(());
    }
    let mut args = vec!["add", "--"];
    for p in paths {
        args.push(p.as_str());
    }
    run_git(workspace, &args)?;
    Ok(())
}

pub fn unstage_paths(workspace: &Path, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        run_git(workspace, &["reset", "HEAD"])?;
        return Ok(());
    }
    let mut args = vec!["reset", "HEAD", "--"];
    for p in paths {
        args.push(p.as_str());
    }
    run_git(workspace, &args)?;
    Ok(())
}

pub fn discard_file(workspace: &Path, path: &str, untracked: bool) -> Result<(), String> {
    if untracked {
        run_git(workspace, &["clean", "-fd", "--", path])?;
    } else {
        run_git(workspace, &["checkout", "--", path])?;
    }
    Ok(())
}

pub fn commit(workspace: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty.".to_string());
    }
    run_git(workspace, &["commit", "-m", trimmed])
}

pub fn log(workspace: &Path, limit: usize) -> Result<Vec<GitCommitEntry>, String> {
    let cap = limit.clamp(1, 100).to_string();
    let format = "%H%x1f%h%x1f%s%x1f%an%x1f%cr";
    let raw = match run_git(
        workspace,
        &["log", "-n", &cap, &format!("--format={format}")],
    ) {
        Ok(out) => out,
        Err(_) => return Ok(Vec::new()),
    };

    let mut entries = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() >= 5 {
            entries.push(GitCommitEntry {
                hash: parts[0].to_string(),
                short_hash: parts[1].to_string(),
                message: parts[2].to_string(),
                author: parts[3].to_string(),
                relative_time: parts[4].to_string(),
            });
        }
    }
    Ok(entries)
}

pub fn init_repo(workspace: &Path) -> Result<String, String> {
    run_git(workspace, &["init"])
}

pub fn pull(workspace: &Path) -> Result<String, String> {
    run_git(workspace, &["pull"])
}

pub fn push(workspace: &Path) -> Result<String, String> {
    run_git(workspace, &["push"])
}

pub fn list_branches(workspace: &Path) -> Result<Vec<String>, String> {
    let raw = match run_git(workspace, &["branch", "--format=%(refname:short)"]) {
        Ok(out) => out,
        Err(_) => return Ok(Vec::new()),
    };
    let mut branches: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    branches.sort();
    Ok(branches)
}

pub fn checkout_branch(workspace: &Path, branch: &str, create: bool) -> Result<String, String> {
    let trimmed = branch.trim();
    if trimmed.is_empty() {
        return Err("Branch name cannot be empty.".to_string());
    }
    if create {
        run_git(workspace, &["checkout", "-b", trimmed])
    } else {
        run_git(workspace, &["checkout", trimmed])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_branch_and_changes() {
        let sample = "## main...origin/main [ahead 2, behind 1]\nM  src/lib.rs\n M src/App.tsx\nMM src/both.ts\n?? new_file.txt\n";
        let st = parse_porcelain_status(sample);
        assert!(st.is_repo);
        assert_eq!(st.branch, "main");
        assert_eq!(st.ahead, 2);
        assert_eq!(st.behind, 1);
        assert_eq!(st.staged.len(), 2);
        assert_eq!(st.unstaged.len(), 2);
        assert_eq!(st.untracked.len(), 1);
        assert_eq!(st.untracked[0].path, "new_file.txt");
    }

    #[test]
    fn parses_unborn_branch_header() {
        let sample = "## No commits yet on main\n?? README.md\n";
        let st = parse_porcelain_status(sample);
        assert_eq!(st.branch, "main");
        assert_eq!(st.ahead, 0);
        assert_eq!(st.behind, 0);
        assert_eq!(st.untracked.len(), 1);
    }
}
