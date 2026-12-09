//! Workspace path confinement for the coding agent.
//!
//! The agent may read files inside the folder the user chose as its workspace, and
//! nothing else. This module is the *only* sanctioned way for agent tools to touch
//! the filesystem: every path a model supplies passes through [`Workspace::resolve`],
//! which canonicalizes it and verifies containment.
//!
//! The checks are deliberately conservative:
//!
//! * The root is canonicalized once, at construction.
//! * Symlinks are rejected *before* canonicalization, so a link inside the
//!   workspace cannot point outside it and be silently followed.
//! * Containment is checked on the canonical path, so `..` traversal and
//!   redundant separators cannot escape.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// A workspace root that agent file access is confined to.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Create a workspace from a user-chosen directory.
    ///
    /// The path is canonicalized so that comparisons later are apples-to-apples.
    pub fn new(root: &Path) -> Result<Self, String> {
        let canonical = fs::canonicalize(root)
            .map_err(|error| format!("Could not open that folder: {error}"))?;
        if !canonical.is_dir() {
            return Err("The workspace must be a folder.".into());
        }
        Ok(Self { root: canonical })
    }

    /// The canonical root path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a model-supplied path to an absolute path inside the workspace.
    ///
    /// Relative paths are joined to the root. Absolute paths are accepted only if
    /// they land inside the root. The result is canonicalized, so the returned
    /// path is safe to open.
    pub fn resolve(&self, candidate: &str) -> Result<PathBuf, String> {
        self.resolve_inner(candidate, false)
    }

    /// Resolve a path for reading, rejecting symlinks.
    ///
    /// Symlinks are checked on the *pre-canonicalization* path. Canonicalizing
    /// first would resolve the link and hide it, which is exactly what we want
    /// to catch.
    pub fn resolve_readable(&self, candidate: &str) -> Result<PathBuf, String> {
        self.resolve_inner(candidate, true)
    }

    /// Resolve a path for writing.
    ///
    /// The file need not exist yet, so a missing target is not an error — but
    /// every other guarantee still holds:
    ///
    /// * `..` traversal is rejected syntactically.
    /// * A symlink at the target is rejected, so a write can never be diverted
    ///   through a link that points outside the workspace.
    /// * An existing file is canonicalized and checked for containment, so
    ///   replacing it stays inside the root.
    ///
    /// The parent directory must already exist; the caller creates it.
    pub fn resolve_writable(&self, candidate: &str) -> Result<PathBuf, String> {
        let raw = candidate.trim();
        if raw.is_empty() {
            return Err("A file path is required.".into());
        }
        if raw.contains('\0') {
            return Err("That path is not valid.".into());
        }

        let requested = Path::new(raw);
        let joined = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };

        if joined
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err("That path escapes the workspace folder.".into());
        }

        // A symlink at the target is refused, whether or not it points inside
        // the workspace: writing through a link would put the file somewhere
        // other than where the approval card said it would go.
        match fs::symlink_metadata(&joined) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("That path is a symbolic link and cannot be written.".into());
            }
            Ok(_) => {}
            Err(_) => {
                // The file does not exist yet, which is fine for a write.
            }
        }

        // If the file exists, canonicalize it so containment is checked against
        // the real location rather than the requested one.
        let canonical = match fs::canonicalize(&joined) {
            Ok(path) => path,
            Err(_) => joined.clone(),
        };

        // A path that does not exist yet cannot be canonicalized, so check the
        // deepest existing ancestor for containment instead. This is what
        // keeps a write into a not-yet-created folder inside the workspace.
        if !canonical.exists() {
            let mut ancestor = canonical.parent();
            while let Some(path) = ancestor {
                if path.exists() {
                    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                    self.assert_contained(&real)?;
                    break;
                }
                ancestor = path.parent();
            }
            return Ok(canonical);
        }

        self.assert_contained(&canonical)?;
        Ok(canonical)
    }

    fn resolve_inner(&self, candidate: &str, reject_links: bool) -> Result<PathBuf, String> {
        let raw = candidate.trim();
        if raw.is_empty() {
            return Err("A file path is required.".into());
        }
        // Reject NUL bytes outright; they cannot appear in a real path.
        if raw.contains('\0') {
            return Err("That path is not valid.".into());
        }

        let requested = Path::new(raw);
        let joined = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };

        // Reject traversal syntactically before touching the filesystem. This
        // catches `../` even when it would resolve back inside the root, which
        // keeps the model's attempts from depending on path normalisation.
        if joined
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err("That path escapes the workspace folder.".into());
        }

        // Check for a symlink before canonicalizing, otherwise the link is
        // resolved away and the check becomes a no-op.
        if reject_links {
            Self::reject_symlink(&joined)?;
        }

        // The root itself may contain symlinked ancestors (e.g. /tmp on macOS),
        // so compare against the canonical root rather than the joined path.
        let canonical = match fs::canonicalize(&joined) {
            Ok(path) => path,
            Err(_) => {
                return Err("That file does not exist in the workspace.".into());
            }
        };

        self.assert_contained(&canonical)?;
        Ok(canonical)
    }

    /// Verify that a canonical path lies inside the workspace root.
    fn assert_contained(&self, canonical: &Path) -> Result<(), String> {
        if canonical == self.root {
            return Ok(());
        }
        if canonical.starts_with(&self.root) {
            return Ok(());
        }
        Err("That path escapes the workspace folder.".into())
    }

    /// Verify that a canonical path lies inside the workspace root.
    ///
    /// The public counterpart of [`Workspace::assert_contained`], for callers
    /// that need to re-check containment after the path has been resolved
    /// elsewhere — immediately before a write, for instance.
    pub fn assert_contained_path(&self, canonical: &Path) -> Result<(), String> {
        self.assert_contained(canonical)
    }

    /// Reject symlinks before following them.
    ///
    /// Called on the path a caller intends to read, so a symlink inside the
    /// workspace pointing at `/etc/passwd` is refused rather than followed.
    pub fn reject_symlink(path: &Path) -> Result<(), String> {
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("Could not inspect that path: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("That path is a symbolic link and cannot be read.".into());
        }
        Ok(())
    }

    /// Render a path relative to the workspace root for display.
    pub fn display_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// The workspace root as a display string.
    pub fn display_root(&self) -> String {
        self.root.to_string_lossy().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_workspace() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().expect("temp dir");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        (dir, workspace)
    }

    #[test]
    fn resolves_files_inside_the_root() {
        let (dir, workspace) = temp_workspace();
        fs::write(dir.path().join("a.txt"), "hello").unwrap();
        let resolved = workspace.resolve("a.txt").expect("resolved");
        assert!(resolved.ends_with("a.txt"));
        assert_eq!(fs::read_to_string(resolved).unwrap(), "hello");
    }

    #[test]
    fn rejects_parent_traversal() {
        let (_dir, workspace) = temp_workspace();
        let error = workspace.resolve("../secret.txt").unwrap_err();
        assert!(error.contains("escapes"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_deep_traversal() {
        let (_dir, workspace) = temp_workspace();
        assert!(workspace.resolve("a/../../b").is_err());
    }

    #[test]
    fn rejects_absolute_path_outside_root() {
        let (_dir, workspace) = temp_workspace();
        assert!(workspace.resolve("/etc/passwd").is_err());
    }

    #[test]
    fn rejects_nonexistent_file() {
        let (_dir, workspace) = temp_workspace();
        assert!(workspace.resolve("missing.txt").is_err());
    }

    #[test]
    fn rejects_symlink_pointing_outside() {
        let (dir, workspace) = temp_workspace();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "top secret").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, dir.path().join("link.txt")).unwrap();

        // Resolving follows the link to the canonical target, which is outside
        // the root, so containment catches it.
        #[cfg(unix)]
        {
            let result = workspace.resolve("link.txt");
            assert!(result.is_err(), "symlink escape was not blocked");
        }
    }

    #[test]
    fn rejects_symlink_to_file_inside_root() {
        let (dir, workspace) = temp_workspace();
        fs::write(dir.path().join("real.txt"), "content").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("real.txt"), dir.path().join("alias.txt"))
            .unwrap();

        #[cfg(unix)]
        {
            // Even a link that stays inside the workspace is refused: reading it
            // would make the reported path differ from the real one.
            assert!(workspace.resolve_readable("alias.txt").is_err());
        }
    }

    #[test]
    fn display_path_is_relative() {
        let (dir, workspace) = temp_workspace();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("main.rs"), "fn main() {}").unwrap();
        // Compare against the canonical path: on macOS a temp dir lives under
        // /var, which is itself a symlink to /private/var.
        let canonical = fs::canonicalize(dir.path().join("src").join("main.rs")).unwrap();
        let shown = workspace.display_path(&canonical);
        assert_eq!(shown, "src/main.rs");
    }

    /* ------------------------------------------------------------------ */
    /* Writes                                                              */
    /* ------------------------------------------------------------------ */

    #[test]
    fn resolves_a_path_that_does_not_exist_yet() {
        let (_dir, workspace) = temp_workspace();
        let resolved = workspace.resolve_writable("new.txt").expect("resolved");
        assert!(resolved.ends_with("new.txt"));
    }

    #[test]
    fn resolves_a_path_in_a_folder_that_does_not_exist_yet() {
        let (_dir, workspace) = temp_workspace();
        let resolved = workspace
            .resolve_writable("src/deep/new.txt")
            .expect("resolved");
        assert!(resolved.ends_with("new.txt"));
    }

    #[test]
    fn write_rejects_parent_traversal() {
        let (_dir, workspace) = temp_workspace();
        let error = workspace.resolve_writable("../secret.txt").unwrap_err();
        assert!(error.contains("escapes"), "unexpected error: {error}");
    }

    #[test]
    fn write_rejects_an_absolute_path_outside_the_root() {
        let (_dir, workspace) = temp_workspace();
        assert!(workspace.resolve_writable("/etc/passwd").is_err());
    }

    #[test]
    fn write_rejects_a_symlink_pointing_outside_the_workspace() {
        let (dir, workspace) = temp_workspace();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "top secret").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, dir.path().join("link.txt")).unwrap();
            let error = workspace.resolve_writable("link.txt").unwrap_err();
            assert!(
                error.contains("symbolic link"),
                "a write through a symlink must be refused: {error}"
            );
        }
    }

    #[test]
    fn write_rejects_a_symlink_to_a_file_inside_the_root() {
        let (dir, workspace) = temp_workspace();
        fs::write(dir.path().join("real.txt"), "content").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("real.txt"), dir.path().join("alias.txt"))
                .unwrap();
            assert!(workspace.resolve_writable("alias.txt").is_err());
        }
    }

    #[test]
    fn write_resolves_an_existing_file_inside_the_root() {
        let (dir, workspace) = temp_workspace();
        fs::write(dir.path().join("a.txt"), "hello").unwrap();
        let resolved = workspace.resolve_writable("a.txt").expect("resolved");
        assert!(resolved.ends_with("a.txt"));
        assert!(resolved.is_absolute());
    }
}
