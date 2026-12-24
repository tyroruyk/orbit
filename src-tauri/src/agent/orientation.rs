//! Zero-LLM workspace orientation snapshot for Turn 1.
//!
//! Generates a compact "mental map" of the repository before the model makes
//! its first tool call:
//! 1. Detected stack, framework, router convention, package manager & scripts.
//! 2. Compact depth-2 top-level directory layout.
//! 3. High-signal routes and entrypoints (e.g. Next.js `page.tsx`, `route.ts`,
//!    SvelteKit `+page.svelte`, Rust `main.rs` / `lib.rs`).
//!
//! Designed to stay fast (<5 ms) and small (~1 KB) so even small local models
//! get immediate IDE-like spatial awareness without extra tool rounds.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

/// Maximum top-level entries shown in the directory layout.
const MAX_TOP_LEVEL_ENTRIES: usize = 45;
/// Maximum child directories/files shown inline for each top-level folder.
const MAX_CHILDREN_PREVIEW: usize = 8;
/// Maximum route / entrypoint files listed in the snapshot.
const MAX_ENTRYPOINTS: usize = 30;
/// Maximum depth walked when discovering routes and entrypoints.
const MAX_ROUTE_DEPTH: usize = 6;
/// Maximum files visited during the bounded route walk.
const MAX_WALKED_FILES: usize = 1_500;

/// Directories always skipped during orientation walks.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".astro",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".gradle",
    ".idea",
    ".vscode",
    "vendor",
    "Pods",
    "DerivedData",
    ".terraform",
    ".cache",
    "coverage",
    ".turbo",
    ".orbit",
];

/// Compact spatial orientation snapshot of a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSnapshot {
    pub stack_summary: Vec<String>,
    pub package_info: Option<String>,
    pub directory_tree: String,
    pub entrypoints_and_routes: Vec<String>,
}

impl WorkspaceSnapshot {
    /// Whether the snapshot captured anything useful to inject into a prompt.
    pub fn is_empty(&self) -> bool {
        self.stack_summary.is_empty()
            && self.package_info.is_none()
            && self.directory_tree.trim().is_empty()
            && self.entrypoints_and_routes.is_empty()
    }

    /// Render the snapshot as a compact markdown block for the system prompt.
    pub fn format_for_prompt(&self) -> String {
        if self.is_empty() {
            return String::new();
        }

        let mut out = String::from("## Workspace mental map");

        if !self.stack_summary.is_empty() || self.package_info.is_some() {
            let mut parts = Vec::new();
            if !self.stack_summary.is_empty() {
                parts.push(self.stack_summary.join(", "));
            }
            if let Some(pkg) = &self.package_info {
                parts.push(pkg.clone());
            }
            out.push_str("\nStack: ");
            out.push_str(&parts.join(" | "));
        }

        if !self.directory_tree.trim().is_empty() {
            out.push_str("\nTop-level layout:\n");
            out.push_str(self.directory_tree.trim_end());
        }

        if !self.entrypoints_and_routes.is_empty() {
            out.push_str("\nKey routes & entrypoints:");
            for rel in &self.entrypoints_and_routes {
                out.push_str("\n  ");
                out.push_str(rel);
            }
        }

        out
    }
}

/// Build a zero-LLM mental map of `root`.
pub fn build_workspace_snapshot(root: &Path) -> WorkspaceSnapshot {
    let mut snapshot = WorkspaceSnapshot::default();
    if !root.is_dir() {
        return snapshot;
    }

    detect_node_stack(root, &mut snapshot);
    detect_rust_stack(root, &mut snapshot);
    detect_python_stack(root, &mut snapshot);
    detect_go_stack(root, &mut snapshot);

    snapshot.directory_tree = build_depth_two_tree(root);
    snapshot.entrypoints_and_routes = collect_entrypoints_and_routes(root);

    snapshot
}

fn should_skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

fn has_dep(pkg: &Value, name: &str) -> Option<String> {
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(ver) = pkg
            .get(section)
            .and_then(|s| s.get(name))
            .and_then(Value::as_str)
        {
            return Some(ver.trim().to_string());
        }
    }
    None
}

fn clean_major_version(ver: &str) -> Option<String> {
    let trimmed = ver
        .trim()
        .trim_start_matches(['^', '~', '>', '<', '=', 'v']);
    let major: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if major.is_empty() { None } else { Some(major) }
}

fn detect_node_stack(root: &Path, snapshot: &mut WorkspaceSnapshot) {
    let pkg_path = root.join("package.json");
    let Ok(raw) = fs::read_to_string(&pkg_path) else {
        return;
    };
    let Ok(pkg) = serde_json::from_str::<Value>(&raw) else {
        return;
    };

    let mut stack = Vec::new();

    if let Some(ver) = has_dep(&pkg, "next") {
        let major = clean_major_version(&ver)
            .map(|m| format!(" {m}"))
            .unwrap_or_default();
        let has_src_app = root.join("src/app").is_dir();
        let has_app = root.join("app").is_dir();
        let has_src_pages = root.join("src/pages").is_dir();
        let has_pages = root.join("pages").is_dir();

        if has_src_app {
            stack.push(format!(
                "Next.js{major} (App Router in `src/app/<route>/page.tsx`, API in `src/app/api/<route>/route.ts`)"
            ));
        } else if has_app {
            stack.push(format!(
                "Next.js{major} (App Router in `app/<route>/page.tsx`, API in `app/api/<route>/route.ts`)"
            ));
        }
        if has_src_pages {
            stack.push(format!("Next.js{major} (Pages Router in `src/pages/`)"));
        } else if has_pages {
            stack.push(format!("Next.js{major} (Pages Router in `pages/`)"));
        }
        if !has_src_app && !has_app && !has_src_pages && !has_pages {
            stack.push(format!("Next.js{major}"));
        }
    } else if has_dep(&pkg, "@sveltejs/kit").is_some() {
        stack.push("SvelteKit (routes in `src/routes/+page.svelte`)".to_string());
    } else if has_dep(&pkg, "nuxt").is_some() {
        stack.push("Nuxt (pages in `pages/`)".to_string());
    } else if has_dep(&pkg, "astro").is_some() {
        stack.push("Astro (pages in `src/pages/`)".to_string());
    } else if has_dep(&pkg, "@remix-run/react").is_some() || has_dep(&pkg, "react-router").is_some()
    {
        stack.push("React Router / Remix".to_string());
    }

    if let Some(ver) = has_dep(&pkg, "react") {
        let major = clean_major_version(&ver)
            .map(|m| format!(" {m}"))
            .unwrap_or_default();
        stack.push(format!("React{major}"));
    } else if has_dep(&pkg, "vue").is_some() {
        stack.push("Vue".to_string());
    } else if has_dep(&pkg, "svelte").is_some() {
        stack.push("Svelte".to_string());
    }

    if has_dep(&pkg, "vite").is_some() {
        stack.push("Vite".to_string());
    }
    if has_dep(&pkg, "@tauri-apps/api").is_some() || root.join("src-tauri/Cargo.toml").is_file() {
        stack.push("Tauri".to_string());
    }
    if has_dep(&pkg, "typescript").is_some() || root.join("tsconfig.json").is_file() {
        stack.push("TypeScript".to_string());
    }
    if has_dep(&pkg, "tailwindcss").is_some() {
        stack.push("Tailwind CSS".to_string());
    }
    if has_dep(&pkg, "prisma").is_some() || has_dep(&pkg, "@prisma/client").is_some() {
        stack.push("Prisma".to_string());
    }
    if has_dep(&pkg, "drizzle-orm").is_some() {
        stack.push("Drizzle ORM".to_string());
    }

    for item in stack {
        if !snapshot.stack_summary.contains(&item) {
            snapshot.stack_summary.push(item);
        }
    }

    let pm = if root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if root.join("bun.lock").is_file() || root.join("bun.lockb").is_file() {
        "bun"
    } else if root.join("yarn.lock").is_file() {
        "yarn"
    } else {
        "npm"
    };

    let scripts: Vec<String> = pkg
        .get("scripts")
        .and_then(Value::as_object)
        .map(|obj| {
            ["dev", "build", "test", "lint", "typecheck", "check"]
                .iter()
                .filter(|k| obj.contains_key(**k))
                .map(|k| k.to_string())
                .collect()
        })
        .unwrap_or_default();

    snapshot.package_info = Some(if scripts.is_empty() {
        format!("Package manager: {pm}")
    } else {
        format!("Package manager: {pm} (scripts: {})", scripts.join(", "))
    });
}

fn detect_rust_stack(root: &Path, snapshot: &mut WorkspaceSnapshot) {
    let is_root_cargo = root.join("Cargo.toml").is_file();
    let is_tauri_cargo = root.join("src-tauri/Cargo.toml").is_file();
    if is_root_cargo {
        if !snapshot.stack_summary.iter().any(|s| s.contains("Rust")) {
            snapshot.stack_summary.push("Rust (Cargo)".to_string());
        }
    } else if is_tauri_cargo && !snapshot.stack_summary.iter().any(|s| s.contains("Rust")) {
        snapshot
            .stack_summary
            .push("Rust backend (`src-tauri/`)".to_string());
    }
}

fn detect_python_stack(root: &Path, snapshot: &mut WorkspaceSnapshot) {
    let pyproject = fs::read_to_string(root.join("pyproject.toml")).ok();
    let reqs = fs::read_to_string(root.join("requirements.txt")).ok();
    if pyproject.is_none() && reqs.is_none() {
        return;
    }
    let combined = format!(
        "{}\n{}",
        pyproject.unwrap_or_default(),
        reqs.unwrap_or_default()
    )
    .to_ascii_lowercase();

    let mut frameworks = Vec::new();
    if combined.contains("fastapi") {
        frameworks.push("FastAPI");
    }
    if combined.contains("django") {
        frameworks.push("Django");
    }
    if combined.contains("flask") {
        frameworks.push("Flask");
    }
    if combined.contains("pytest") {
        frameworks.push("pytest");
    }
    if frameworks.is_empty() {
        snapshot.stack_summary.push("Python".to_string());
    } else {
        snapshot
            .stack_summary
            .push(format!("Python ({})", frameworks.join(", ")));
    }
}

fn detect_go_stack(root: &Path, snapshot: &mut WorkspaceSnapshot) {
    if root.join("go.mod").is_file() {
        snapshot.stack_summary.push("Go".to_string());
    }
}

fn build_depth_two_tree(root: &Path) -> String {
    let Ok(read_dir) = fs::read_dir(root) else {
        return String::new();
    };
    let mut paths: Vec<_> = read_dir.flatten().map(|e| e.path()).collect();
    paths.sort_by(|a, b| {
        let a_dir = a.is_dir();
        let b_dir = b.is_dir();
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.file_name().cmp(&b.file_name()))
    });

    let mut lines = Vec::new();
    for path in paths {
        if lines.len() >= MAX_TOP_LEVEL_ENTRIES {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.is_empty() || name == ".DS_Store" {
            continue;
        }
        if meta.is_dir() {
            if should_skip_dir(&name) || (name.starts_with('.') && name != ".github") {
                continue;
            }
            let preview = preview_children(&path);
            if preview.is_empty() {
                lines.push(format!("  {name}/"));
            } else {
                lines.push(format!("  {name}/ ({})", preview.join(", ")));
            }
        } else {
            if name.starts_with('.')
                && !matches!(
                    name.as_str(),
                    ".env.example" | ".gitignore" | ".eslintrc.json" | ".prettierrc"
                )
            {
                continue;
            }
            lines.push(format!("  {name}"));
        }
    }

    lines.join("\n")
}

fn preview_children(dir: &Path) -> Vec<String> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = read_dir.flatten().map(|e| e.path()).collect();
    paths.sort_by(|a, b| {
        let a_dir = a.is_dir();
        let b_dir = b.is_dir();
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.file_name().cmp(&b.file_name()))
    });

    let mut items = Vec::new();
    let mut total = 0usize;
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.is_empty() || name.starts_with('.') || should_skip_dir(&name) {
            continue;
        }
        total += 1;
        if items.len() < MAX_CHILDREN_PREVIEW {
            if meta.is_dir() {
                items.push(format!("{name}/"));
            } else {
                items.push(name);
            }
        }
    }
    if total > MAX_CHILDREN_PREVIEW {
        items.push("...".to_string());
    }
    items
}

fn is_route_or_entrypoint(rel: &str, file_name: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let in_app_dir = lower.starts_with("src/app/") || lower.starts_with("app/");
    let in_pages_dir = lower.starts_with("src/pages/") || lower.starts_with("pages/");
    let in_routes_dir = lower.starts_with("src/routes/") || lower.starts_with("routes/");

    if in_app_dir
        && matches!(
            file_name,
            "page.tsx"
                | "page.ts"
                | "page.jsx"
                | "page.js"
                | "layout.tsx"
                | "layout.ts"
                | "layout.jsx"
                | "layout.js"
                | "route.ts"
                | "route.js"
        )
    {
        return true;
    }

    if in_pages_dir
        && matches!(
            Path::new(file_name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or(""),
            "tsx" | "ts" | "jsx" | "js" | "astro" | "vue"
        )
    {
        return true;
    }

    if in_routes_dir
        && matches!(
            file_name,
            "+page.svelte" | "+layout.svelte" | "+page.server.ts" | "+server.ts"
        )
    {
        return true;
    }

    matches!(
        rel,
        "src/App.tsx"
            | "src/App.jsx"
            | "src/main.tsx"
            | "src/main.ts"
            | "src/index.ts"
            | "src/index.tsx"
            | "src/main.rs"
            | "src/lib.rs"
            | "src-tauri/src/main.rs"
            | "src-tauri/src/lib.rs"
            | "main.py"
            | "app.py"
            | "main.go"
            | "cmd/main.go"
    )
}

fn collect_entrypoints_and_routes(root: &Path) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut walked = 0usize;
    let mut stack: Vec<(std::path::PathBuf, usize)> = vec![(root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_ROUTE_DEPTH
            || walked >= MAX_WALKED_FILES
            || found.len() >= MAX_ENTRYPOINTS * 2
        {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().map(|e| e.path()).collect();
        entries.sort();

        for path in entries {
            if walked >= MAX_WALKED_FILES {
                break;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                if !should_skip_dir(&name) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            walked += 1;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if is_route_or_entrypoint(&rel, &name) {
                found.insert(rel);
            }
        }
    }

    found.into_iter().take(MAX_ENTRYPOINTS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_nextjs_app_router_and_routes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();

        fs::write(
            root.join("package.json"),
            r#"{
                "dependencies": { "next": "^15.1.0", "react": "^19.0.0" },
                "devDependencies": { "typescript": "^5.7.0", "tailwindcss": "^4.0.0" },
                "scripts": { "dev": "next dev", "build": "next build", "lint": "next lint" }
            }"#,
        )
        .unwrap();
        fs::write(root.join("pnpm-lock.yaml"), "").unwrap();
        fs::create_dir_all(root.join("src/app/dashboard")).unwrap();
        fs::create_dir_all(root.join("src/app/api/auth")).unwrap();
        fs::create_dir_all(root.join("src/components")).unwrap();
        fs::write(root.join("src/app/layout.tsx"), "").unwrap();
        fs::write(root.join("src/app/page.tsx"), "").unwrap();
        fs::write(root.join("src/app/dashboard/page.tsx"), "").unwrap();
        fs::write(root.join("src/app/api/auth/route.ts"), "").unwrap();
        fs::write(root.join("src/components/Header.tsx"), "").unwrap();

        let snap = build_workspace_snapshot(root);
        let text = snap.format_for_prompt();

        assert!(text.contains("Next.js 15 (App Router in `src/app/<route>/page.tsx`"));
        assert!(text.contains("React 19"));
        assert!(text.contains("TypeScript"));
        assert!(text.contains("Tailwind CSS"));
        assert!(text.contains("Package manager: pnpm (scripts: dev, build, lint)"));
        assert!(text.contains("src/app/dashboard/page.tsx"));
        assert!(text.contains("src/app/api/auth/route.ts"));
    }

    #[test]
    fn detects_nextjs_pages_router() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();

        fs::write(
            root.join("package.json"),
            r#"{ "dependencies": { "next": "14.2.0", "react": "18.3.1" } }"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("pages")).unwrap();
        fs::write(root.join("pages/index.tsx"), "").unwrap();
        fs::write(root.join("pages/settings.tsx"), "").unwrap();

        let snap = build_workspace_snapshot(root);
        let text = snap.format_for_prompt();

        assert!(text.contains("Pages Router in `pages/`"));
        assert!(text.contains("pages/settings.tsx"));
    }

    #[test]
    fn detects_tauri_and_vite_entrypoints() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();

        fs::write(
            root.join("package.json"),
            r#"{ "dependencies": { "react": "19.0.0", "@tauri-apps/api": "2.0.0" }, "devDependencies": { "vite": "6.0.0" } }"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("src-tauri/src")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src-tauri/Cargo.toml"),
            "[package]\nname = \"app\"\n",
        )
        .unwrap();
        fs::write(root.join("src-tauri/src/lib.rs"), "").unwrap();
        fs::write(root.join("src/App.tsx"), "").unwrap();

        let snap = build_workspace_snapshot(root);
        let text = snap.format_for_prompt();

        assert!(text.contains("Tauri"));
        assert!(text.contains("Vite"));
        assert!(text.contains("Rust backend (`src-tauri/`)"));
        assert!(text.contains("src-tauri/src/lib.rs"));
        assert!(text.contains("src/App.tsx"));
    }

    #[test]
    fn empty_folder_produces_empty_snapshot() {
        let dir = tempfile::tempdir().expect("temp dir");
        let snap = build_workspace_snapshot(dir.path());
        assert!(snap.is_empty());
        assert_eq!(snap.format_for_prompt(), "");
    }
}
