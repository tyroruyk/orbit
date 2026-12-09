//! Line diffs for the write-approval card.
//!
//! When the agent wants to change a file, the user is shown what will change
//! before they approve it. This module builds that preview.
//!
//! The diff is a plain line diff — removed lines prefixed with `-`, added
//! lines prefixed with `+`, unchanged lines prefixed with a space — with a
//! window of context around each change. It is intentionally simple: the
//! point is to let a human eyeball the change, not to produce a patch that
//! `git apply` would accept.

/// Maximum number of unchanged lines shown around a change.
const CONTEXT_LINES: usize = 3;

/// Maximum number of diff lines rendered in an approval card.
const MAX_DIFF_LINES: usize = 200;

/// A single line of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    /// Unchanged context.
    Context(String),
    /// A line that was removed.
    Removed(String),
    /// A line that was added.
    Added(String),
}

/// What happened to one line in the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    /// Unchanged.
    Context,
    /// Present only in the old text.
    Removed,
    /// Present only in the new text.
    Added,
}

/// Build a line diff between two texts.
///
/// Returns the diff lines: removed lines prefixed with `-`, added lines with
/// `+`, and unchanged context with a space.
pub fn diff_lines(old_text: &str, new_text: &str) -> Vec<DiffLine> {
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();

    let matrix = lcs_matrix(&old_lines, &new_lines);

    // Walk the matrix backwards to recover the edit script.
    //
    // The walk goes backwards, so removals and additions are collected in
    // reverse order. A removal must end up *before* the addition that replaces
    // it, which is the conventional diff reading: the old line disappears,
    // then the new one appears.
    let mut operations: Vec<(Operation, String)> = Vec::new();
    let (mut i, mut j) = (old_lines.len(), new_lines.len());
    while i > 0 && j > 0 {
        if old_lines[i - 1] == new_lines[j - 1] {
            operations.push((Operation::Context, new_lines[j - 1].to_string()));
            i -= 1;
            j -= 1;
        } else if matrix[i - 1][j] >= matrix[i][j - 1] {
            // The old line has no counterpart: it was removed.
            operations.push((Operation::Removed, old_lines[i - 1].to_string()));
            i -= 1;
        } else {
            operations.push((Operation::Added, new_lines[j - 1].to_string()));
            j -= 1;
        }
    }
    while j > 0 {
        operations.push((Operation::Added, new_lines[j - 1].to_string()));
        j -= 1;
    }
    while i > 0 {
        operations.push((Operation::Removed, old_lines[i - 1].to_string()));
        i -= 1;
    }
    operations.reverse();

    // The backwards walk emits an addition before the removal it replaces.
    // Swap each such pair so the diff reads old-then-new.
    for index in 1..operations.len() {
        if operations[index].0 == Operation::Removed && operations[index - 1].0 == Operation::Added
        {
            operations.swap(index - 1, index);
        }
    }

    // Group the edits into hunks with context around them.
    let changed: Vec<usize> = operations
        .iter()
        .enumerate()
        .filter(|(_, (operation, _))| *operation != Operation::Context)
        .map(|(index, _)| index)
        .collect();

    if changed.is_empty() {
        return Vec::new();
    }

    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for index in changed {
        let start = index.saturating_sub(CONTEXT_LINES);
        let end = (index + CONTEXT_LINES + 1).min(operations.len());
        match hunks.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => hunks.push((start, end)),
        }
    }

    let mut lines = Vec::new();
    for (start, end) in hunks {
        if !lines.is_empty() {
            lines.push(DiffLine::Context("…".to_string()));
        }
        for (operation, text) in &operations[start..end] {
            lines.push(match operation {
                Operation::Context => DiffLine::Context(text.clone()),
                Operation::Removed => DiffLine::Removed(text.clone()),
                Operation::Added => DiffLine::Added(text.clone()),
            });
        }
    }

    lines
}

/// Build the longest-common-subsequence matrix for two line sets.
///
/// The matrix is `old.len() + 1` by `new.len() + 1`, where each cell holds the
/// length of the longest common subsequence of the prefixes ending there.
fn lcs_matrix(old_lines: &[&str], new_lines: &[&str]) -> Vec<Vec<usize>> {
    let mut matrix = vec![vec![0usize; new_lines.len() + 1]; old_lines.len() + 1];
    for i in 1..=old_lines.len() {
        for j in 1..=new_lines.len() {
            matrix[i][j] = if old_lines[i - 1] == new_lines[j - 1] {
                matrix[i - 1][j - 1] + 1
            } else {
                matrix[i - 1][j].max(matrix[i][j - 1])
            };
        }
    }
    matrix
}

/// Render a diff as text for the approval card.
///
/// The output is a sequence of lines, each prefixed with `-`, `+`, or a space.
///
/// A long diff is truncated, and the truncation is marked. Showing only the
/// first two hundred lines of a five-thousand-line rewrite without saying so
/// would let the user approve a change they had not seen.
pub fn render_diff(old_text: &str, new_text: &str) -> String {
    let lines = diff_lines(old_text, new_text);
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for line in lines.iter().take(MAX_DIFF_LINES) {
        match line {
            DiffLine::Context(text) => {
                out.push(' ');
                out.push_str(text);
            }
            DiffLine::Removed(text) => {
                out.push('-');
                out.push_str(text);
            }
            DiffLine::Added(text) => {
                out.push('+');
                out.push_str(text);
            }
        }
        out.push('\n');
    }
    if lines.len() > MAX_DIFF_LINES {
        let hidden = lines.len() - MAX_DIFF_LINES;
        out.push_str(&format!(
            "… ({hidden} more diff line{} not shown)\n",
            if hidden == 1 { "" } else { "s" }
        ));
    }
    out
}

/// Render a preview of a brand-new file.
///
/// A file that does not exist yet has nothing to diff against, so the preview
/// shows the first lines of the new content with a `+` prefix.
pub fn render_new_file(content: &str) -> String {
    let mut out = String::new();
    for line in content.lines().take(MAX_DIFF_LINES) {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    if content.lines().count() > MAX_DIFF_LINES {
        out.push_str("… (preview truncated)\n");
    }
    out
}

/// The number of lines a file preview will show.
#[cfg(test)]
pub fn preview_line_count(content: &str) -> usize {
    content.lines().count().min(MAX_DIFF_LINES)
}

/// The maximum number of diff lines in a rendered diff.
#[cfg(test)]
pub const MAX_RENDERED_DIFF_LINES: usize = MAX_DIFF_LINES;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_file_has_no_diff() {
        let lines = diff_lines("a\nb\n", "a\nb\n");
        assert!(lines.is_empty());
    }

    #[test]
    fn a_replaced_line_shows_a_removal_and_an_addition() {
        let lines = diff_lines("a\nb\nc\n", "a\nB\nc\n");
        assert!(lines.contains(&DiffLine::Removed("b".into())));
        assert!(lines.contains(&DiffLine::Added("B".into())));
    }

    #[test]
    fn an_added_line_shows_only_an_addition() {
        let lines = diff_lines("a\nc\n", "a\nb\nc\n");
        assert!(lines.contains(&DiffLine::Added("b".into())));
        assert!(
            !lines
                .iter()
                .any(|line| matches!(line, DiffLine::Removed(_)))
        );
    }

    #[test]
    fn unchanged_lines_surround_the_change() {
        let old = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";
        let new = "one\ntwo\nthree\nfour\nFIVE\nsix\nseven\neight\n";
        let lines = diff_lines(old, new);
        let removed = lines
            .iter()
            .position(|line| matches!(line, DiffLine::Removed(_)))
            .expect("a removal");
        let added = lines
            .iter()
            .position(|line| matches!(line, DiffLine::Added(_)))
            .expect("an addition");
        assert!(
            removed < added,
            "the removal should come before the addition"
        );
    }

    #[test]
    fn distant_changes_get_separate_hunks() {
        let old: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let mut new_lines: Vec<String> = (0..40).map(|i| format!("line {i}\n")).collect();
        new_lines[2] = "changed early\n".into();
        new_lines[35] = "changed late\n".into();
        let new = new_lines.join("");
        let lines = diff_lines(&old, &new);
        let separators = lines
            .iter()
            .filter(|line| matches!(line, DiffLine::Context(text) if text == "…"))
            .count();
        assert_eq!(separators, 1, "expected two hunks separated by an ellipsis");
    }

    #[test]
    fn the_rendered_diff_marks_removals_and_additions() {
        let rendered = render_diff("a\nb\n", "a\nB\n");
        assert!(rendered.contains("-b\n"));
        assert!(rendered.contains("+B\n"));
    }

    #[test]
    fn the_rendered_diff_of_an_unchanged_file_is_empty() {
        assert_eq!(render_diff("a\n", "a\n"), "");
    }

    #[test]
    fn a_new_file_preview_marks_every_line_as_added() {
        let preview = render_new_file("one\ntwo\n");
        assert_eq!(preview, "+one\n+two\n");
    }

    #[test]
    fn the_preview_line_count_is_capped() {
        let content = (0..1000).map(|i| format!("line {i}\n")).collect::<String>();
        assert_eq!(preview_line_count(&content), MAX_RENDERED_DIFF_LINES);
    }

    #[test]
    fn a_truncated_diff_says_so() {
        // Showing the first two hundred lines of a five-thousand-line rewrite
        // without saying so would let the user approve a change they had not
        // seen.
        let old_text = (0..1000).map(|i| format!("line {i}\n")).collect::<String>();
        let new_text = (0..1000)
            .map(|i| format!("changed {i}\n"))
            .collect::<String>();
        let rendered = render_diff(&old_text, &new_text);
        assert!(
            rendered.contains("not shown"),
            "a truncated diff must say so: {rendered}"
        );
    }

    #[test]
    fn a_short_diff_is_not_marked_as_truncated() {
        let rendered = render_diff("a\nb\n", "a\nB\n");
        assert!(!rendered.contains("not shown"));
    }
}
