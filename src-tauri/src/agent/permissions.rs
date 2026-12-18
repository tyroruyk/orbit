//! Permission rules: allow, ask, and deny decisions for agent tool calls.
//!
//! This mirrors Claude Code's permission model, which is worth copying wholesale
//! because its semantics are well-specified and, more importantly, *safe by
//! construction*:
//!
//! * Rules are grouped into three buckets: `allow`, `ask`, and `deny`.
//! * Evaluation order is **deny → ask → allow**. The first bucket that matches
//!   wins, regardless of how specific the rule is. A broad deny can therefore
//!   never be overridden by a narrower allow, which is the property that makes
//!   the model safe to point at a real repository.
//! * A bare tool name (`Bash`) matches every use of that tool.
//! * A scoped rule (`Bash(npm run *)`) matches a prefix of the argument.
//!
//! Two deliberate deviations from Claude Code:
//!
//! * **Compound commands are split.** `rm x && curl evil.com` is two commands,
//!   and both must be allowed for the whole thing to run. Claude Code does this
//!   too; it is listed here because it is the part most likely to be got wrong.
//! * **Path rules are matched literally against the workspace-relative path.**
//!   Orbit already confines every path to the workspace, so a path rule only has
//!   to decide *within* that boundary, not defend it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What to do with a tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    /// Run it without asking.
    Allow,
    /// Ask the user to approve or reject it.
    Ask,
    /// Refuse it outright.
    Deny,
}

impl Decision {
    /// A short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Ask => "ask",
            Decision::Deny => "deny",
        }
    }
}

/// The rule buckets for a workspace.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionSet {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

/// A parsed permission rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The tool the rule applies to, e.g. `Bash` or `run_command`.
    pub tool: String,
    /// The argument pattern, if the rule was scoped.
    pub specifier: Option<String>,
}

impl Rule {
    /// Parse a rule string such as `Bash(npm run *)` or `Read`.
    ///
    /// A rule that is not a recognisable `Tool(specifier)` shape is rejected, so
    /// a typo in the configuration is an error rather than a rule that silently
    /// never matches.
    ///
    /// An unbalanced parenthesis is rejected for the same reason. `Bash(rm`
    /// would otherwise become a rule about a tool named `Bash(rm`, which
    /// matches nothing — so the user would believe `rm` was denied when it was
    /// not.
    pub fn parse(text: &str) -> Option<Rule> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }

        let open = trimmed.find('(');
        let close = trimmed.find(')');

        // The parentheses have to balance.
        match (open, close) {
            (Some(_), None) | (None, Some(_)) => return None,
            _ => {}
        }

        match (open, close) {
            (Some(open), Some(close)) if close > open => {
                let tool = trimmed[..open].trim().to_string();
                let specifier = trimmed[open + 1..close].trim().to_string();
                if tool.is_empty() {
                    return None;
                }
                Some(Rule {
                    tool,
                    specifier: if specifier.is_empty() {
                        None
                    } else {
                        Some(specifier)
                    },
                })
            }
            _ => Some(Rule {
                tool: trimmed.to_string(),
                specifier: None,
            }),
        }
    }
}

/// How a shell wrapper takes its argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arg {
    /// A bare numeric argument before the command, so `timeout 30 rm x` runs
    /// `rm x`, not `30 rm x`.
    Number,
    /// The command is a single quoted string, as in `eval "rm x"` and
    /// `sh -c "rm x"`.
    Quoted,
    /// The command follows the wrapper's own options.
    Plain,
}

/// Shell wrappers that are stripped before a command is matched.
///
/// Without this, a rule like `Bash(git *)` would not match `nice git status`,
/// because the matcher would see the wrapper rather than the command.
///
/// Each entry says how the wrapper takes its argument:
///
/// * `Arg::Number` — a bare numeric argument before the command, so
///   `timeout 30 rm x` runs `rm x`, not `30 rm x`.
/// * `Arg::Quoted` — the command is a single quoted string, as in
///   `eval "rm x"` and `sh -c "rm x"`.
/// * `Arg::Plain` — the command follows the wrapper's own options.
///
/// The option list is **per wrapper**, because an option's meaning depends on
/// the program it belongs to. `sudo -u root cmd` runs `cmd`, but `sudo -E cmd`
/// runs `cmd` too — `-E` is a boolean flag, so treating it as taking a value
/// would swallow the command and let a deny rule miss it.
struct Wrapper {
    name: &'static str,
    arg: Arg,
    /// The wrapper's options that take a separate value.
    options_with_value: &'static [&'static str],
}

const SHELL_WRAPPERS: [Wrapper; 19] = [
    Wrapper {
        name: "timeout",
        arg: Arg::Number,
        // `-k` kills the process, `-s` sends a signal.
        options_with_value: &[],
    },
    Wrapper {
        name: "stdbuf",
        arg: Arg::Plain,
        options_with_value: &["-i", "--input", "-o", "--output", "-e", "--error"],
    },
    Wrapper {
        name: "command",
        arg: Arg::Plain,
        options_with_value: &["-p", "--path", "-v", "--verbose"],
    },
    Wrapper {
        name: "builtin",
        arg: Arg::Plain,
        options_with_value: &[],
    },
    Wrapper {
        name: "setsid",
        arg: Arg::Plain,
        // `-w` waits for the program to exit. It is a flag, not a value.
        options_with_value: &[],
    },
    Wrapper {
        name: "nohup",
        arg: Arg::Plain,
        options_with_value: &[],
    },
    Wrapper {
        name: "xargs",
        arg: Arg::Plain,
        // `-I` names the replacement string; `-E` names the end-of-input
        // marker. Both take a value.
        options_with_value: &["-I", "-n", "-d", "-s", "-E", "-a", "-P"],
    },
    Wrapper {
        name: "then",
        arg: Arg::Plain,
        options_with_value: &[],
    },
    Wrapper {
        name: "eval",
        arg: Arg::Quoted,
        options_with_value: &[],
    },
    Wrapper {
        name: "exec",
        arg: Arg::Plain,
        options_with_value: &["-a", "-c", "-l"],
    },
    Wrapper {
        name: "sudo",
        arg: Arg::Plain,
        // `-u`/`--user` and `-g`/`--group` name a user and a group.
        // `-E`/`--preserve-env` and `-n`/`--non-interactive` are flags.
        options_with_value: &[
            "-u",
            "--user",
            "-g",
            "--group",
            "-p",
            "--prompt",
            "-C",
            "--close-from",
            "-h",
            "--host",
            "-r",
            "--role",
            "-t",
            "--type",
        ],
    },
    Wrapper {
        name: "doas",
        arg: Arg::Plain,
        options_with_value: &["-u", "-C", "-s"],
    },
    Wrapper {
        name: "nice",
        arg: Arg::Plain,
        options_with_value: &["-n"],
    },
    Wrapper {
        name: "time",
        arg: Arg::Plain,
        options_with_value: &["-f", "-o", "-p"],
    },
    Wrapper {
        name: "fish",
        arg: Arg::Plain,
        options_with_value: &["-c"],
    },
    Wrapper {
        name: "bash",
        arg: Arg::Plain,
        options_with_value: &["-c"],
    },
    Wrapper {
        name: "zsh",
        arg: Arg::Plain,
        options_with_value: &["-c"],
    },
    Wrapper {
        name: "env",
        arg: Arg::Plain,
        // `-u`/`--unset` names a variable; `-C`/`--chdir` names a directory.
        // `-S`/`--split-string` splits its own argument.
        options_with_value: &["-u", "--unset", "-C", "--chdir", "-S", "--split-string"],
    },
    Wrapper {
        name: "sh",
        arg: Arg::Plain,
        options_with_value: &["-c"],
    },
];

/// Strip leading shell wrappers and environment assignments from a command.
///
/// `nice -n 10 cargo test` becomes `cargo test`, and `FOO=bar rm -rf /` becomes
/// `rm -rf /`.
///
/// The wrapper's own options are skipped too: `timeout 30 rm x` must not be
/// matched as the command `30 rm x`, or a deny rule for `rm` would be evaded
/// by putting a number in front of it. A wrapper that takes a numeric
/// duration (`timeout 30`) or a name-value option (`nice -n 10`) has those
/// consumed.
///
/// Wrappers and assignments are stripped repeatedly, to a bounded depth. A
/// single pass would leave `env FOO=bar rm x` as `FOO=bar rm x`, which a deny
/// rule for `rm` would miss.
fn strip_wrapper(command: &str) -> String {
    let mut current = command.trim();

    for _ in 0..MAX_WRAPPER_DEPTH {
        let before = current;

        // Environment assignments can appear before the command, and again
        // between a wrapper and its payload: `env FOO=bar rm x`.
        current = strip_env_assignments(current);

        // The table is ordered longest-first, so `timeout` is tried before
        // `time` and `stdbuf` before `sh`. The word-boundary check below
        // would catch most of these anyway, but matching the longest name
        // first means a wrapper is never partially consumed.
        for wrapper in SHELL_WRAPPERS {
            // The wrapper must be followed by whitespace or the end of the
            // command, so `envious` is not mistaken for `env` and `timeout` is
            // not mistaken for `time`.
            let Some(rest) = current.strip_prefix(wrapper.name) else {
                continue;
            };
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                continue;
            }
            let rest = rest.trim_start();
            if rest.len() == current.len() || rest.is_empty() {
                continue;
            }
            current = strip_wrapper_arguments(rest, wrapper.arg, wrapper.options_with_value);
            break;
        }

        if current == before {
            break;
        }
    }

    current.to_string()
}

/// How many layers of wrapper are stripped.
///
/// Bounded so that a pathological command cannot make the matcher loop.
const MAX_WRAPPER_DEPTH: usize = 4;

/// Remove leading `NAME=value` environment assignments.
///
/// A shell allows these before the command, so `PATH=/tmp rm -rf /` must be
/// matched as `rm -rf /`.
///
/// The prefix is stripped **whatever the value is**. A value that runs a
/// command — `x=$(echo rm) rm -rf /` — is still an assignment prefix, and
/// leaving it in place would hide the real command word behind it. The
/// command inside the value is not lost: `split_command` collects the
/// substitution body as a command of its own, so `x=$(rm -rf /)` is matched
/// through the substitution rather than through the assignment.
fn strip_env_assignments(command: &str) -> &str {
    let mut rest = command.trim_start();

    while let Some(space) = first_unquoted_space(rest) {
        let (assignment, tail) = rest.split_at(space);

        // A valid assignment is a name, an `=`, and a value.
        let Some((name, _value)) = assignment.split_once('=') else {
            break;
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            || !name
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        {
            break;
        }

        rest = tail.trim_start();
    }

    rest
}

/// The index of the first whitespace that is not inside a quoted string or an
/// expansion.
///
/// The whitespace inside `x=$(echo rm)` is not a word boundary: the value is
/// one word. Splitting there would leave `rm) rm -rf /` behind, and the
/// command word would be read as `rm)`.
fn first_unquoted_space(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut quote: Option<u8> = None;

    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) => {
                if active == b'"' && byte == b'\\' {
                    index += 1;
                } else if byte == active {
                    quote = None;
                }
            }
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'\\' => index += 1,
                b'$' if index + 1 < bytes.len() && bytes[index + 1] == b'(' => {
                    match matching_paren(text, index + 1) {
                        Some(end) => index = end,
                        None => {}
                    }
                }
                b'$' if index + 1 < bytes.len() && bytes[index + 1] == b'{' => {
                    index += 2;
                    while index < bytes.len() && bytes[index] != b'}' {
                        index += 1;
                    }
                }
                b'`' => match matching_backtick(text, index) {
                    Some(end) => index = end,
                    None => {}
                },
                b' ' | b'\t' | b'\n' | b'\r' => return Some(index),
                _ => {}
            },
        }
        index += 1;
    }

    None
}

/// Skip a wrapper's own arguments, returning the command it wraps.
///
/// `timeout 30 rm x` becomes `rm x`; `nice -n 10 cargo test` becomes
/// `cargo test`. Options that take a separate value (`-n 10`) consume two
/// tokens; options with an inline value (`-n10`) consume one; everything else
/// is treated as the start of the wrapped command.
///
/// `Arg::Number` covers wrappers whose first argument is a bare duration,
/// like `timeout 30`, which is not an option and would otherwise look like
/// the command.
///
/// The options that take a value come from the *wrapper's own* list. A shared
/// list would be wrong: `sudo -E` is a flag, but `env -u` takes a value, and
/// treating a flag as if it took a value would swallow the command and let a
/// deny rule miss it.
fn strip_wrapper_arguments<'a>(rest: &'a str, arg: Arg, options_with_value: &[&str]) -> &'a str {
    let mut current = rest.trim_start();

    // A wrapper whose command is a single quoted string: `eval "rm x"`.
    if matches!(arg, Arg::Quoted) {
        return unquote_command(current);
    }

    loop {
        let Some(space) = current.find(char::is_whitespace) else {
            return current;
        };
        let (token, tail) = current.split_at(space);
        let tail = tail.trim_start();

        if !token.starts_with('-') {
            // A bare number is the wrapper's own argument, not the command.
            if matches!(arg, Arg::Number)
                && !token.is_empty()
                && token.chars().all(|ch| ch.is_ascii_digit())
            {
                current = tail;
                continue;
            }
            // The first non-option token is the wrapped command.
            return current;
        }

        // A shell's `-c` takes the command as a single quoted string:
        // `sh -c "rm -rf /"` runs `rm -rf /`.
        if token == "-c" {
            return unquote_command(tail);
        }

        // An inline value: `-n10`.
        if token.len() > 2 && !token.starts_with("--") {
            current = tail;
            continue;
        }

        // A separate value: `-n 10`. Only the options this wrapper actually
        // documents as taking a value are consumed.
        if options_with_value.contains(&token) {
            let Some(space) = tail.find(char::is_whitespace) else {
                return tail;
            };
            current = tail[space..].trim_start();
            continue;
        }

        current = tail;
    }
}

/// Unwrap the quoted command a shell's `-c` option takes.
///
/// `sh -c "rm -rf /"` gives `rm -rf /`. An unquoted command is returned as it
/// is.
fn unquote_command(text: &str) -> &str {
    let trimmed = text.trim_start();
    for quote in ['"', '\''] {
        if trimmed.starts_with(quote) {
            let rest = &trimmed[1..];
            if let Some(end) = rest.find(quote) {
                return &rest[..end];
            }
            // An unterminated quote: the whole rest is the command.
            return rest;
        }
    }
    trimmed
}

/// Split a shell command into the commands it actually runs.
///
/// Compound commands are split on `&&`, `||`, `;`, `|`, and newlines. Every
/// resulting command must be allowed for the whole thing to run, so a rule can
/// never be laundered by chaining it behind something else.
///
/// The split is quote-aware. A `;` inside a quoted string is part of the
/// string, not a separator, so `echo "a; rm -rf /"` is one command rather than
/// two — and the `rm` in it is data, not a program to be denied. Splitting it
/// naively would also let a *deny* rule fire on a string that was never
/// executed.
///
/// A command substitution is expanded into the commands it runs. `$(rm -rf /)`
/// runs `rm -rf /`, so it has to be matched as a command of its own; treating
/// it as an opaque word would let the real command hide inside it. The same
/// goes for a grouping construct: `{ rm x; }` runs `rm x`.
pub fn split_command(command: &str) -> Vec<String> {
    let mut parts = Vec::new();
    collect_commands(command, &mut parts, 0);
    parts
}

/// The depth of nesting at which command collection gives up.
///
/// A pathological command cannot make the matcher loop forever. The limit is
/// generous: real commands never nest this deeply.
const MAX_NESTING_DEPTH: usize = 8;

/// Collect the commands a shell would run from `text`.
///
/// The commands are appended to `out`. Every command that runs is collected —
/// including those inside a substitution or a grouping construct — so a deny
/// rule cannot be evaded by hiding a command in one of them.
fn collect_commands(text: &str, out: &mut Vec<String>, depth: usize) {
    collect_commands_at(text, out, depth, false)
}

/// Collect the commands a shell would run from `text`.
///
/// `nested` says whether this text is itself a substitution body; see
/// [`expansion_bodies_at`].
fn collect_commands_at(text: &str, out: &mut Vec<String>, depth: usize, nested: bool) {
    if depth > MAX_NESTING_DEPTH {
        // Too deep to reason about. Report the text whole, so it is still
        // matched against something rather than silently dropped.
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
        return;
    }

    split_top_level(text, out, depth, nested);
}

/// Split `text` on the separators the shell honours at the top level.
///
/// Separators inside quotes, inside a grouping construct, and inside a
/// command substitution do not split anything: the shell runs what is inside
/// them as its own command, which is collected separately.
///
/// The nested commands are appended to `out` as well, so a command hidden in
/// a substitution or a group is still seen by the rule engine.
fn split_top_level(text: &str, out: &mut Vec<String>, depth: usize, nested: bool) {
    let mut parts = Vec::new();
    let mut current = String::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;

    while index < bytes.len() {
        let ch = bytes[index] as char;

        match ch {
            '\\' => {
                current.push(ch);
                index += 1;
                if index < bytes.len() {
                    let next = bytes[index] as char;
                    // Inside a substitution body the shell re-parses the text,
                    // so an escaped backtick opens a nested substitution. It
                    // must not be swallowed here, or the command inside it
                    // would never be seen.
                    if !(nested && next == '`') {
                        current.push(next);
                        index += 1;
                    }
                }
            }
            '\'' | '"' => {
                // Copy the quoted string verbatim, including the quotes, so the
                // program word can be unquoted later.
                current.push(ch);
                index += 1;
                while index < bytes.len() {
                    let inner = bytes[index] as char;
                    current.push(inner);
                    index += 1;
                    if inner == '\\' && ch == '"' {
                        if index < bytes.len() {
                            let escaped = bytes[index] as char;
                            current.push(escaped);
                            index += 1;
                        }
                        continue;
                    }
                    if inner == ch {
                        break;
                    }
                }
            }
            '$' if index + 1 < bytes.len() && bytes[index + 1] == b'(' => {
                // A command substitution. Its body is a command of its own.
                match matching_paren(text, index + 1) {
                    Some(end) => {
                        let body = &text[index + 2..end];
                        current.push_str(text[index..=end].as_ref());
                        index = end + 1;
                        collect_commands_at(body, out, depth + 1, true);
                    }
                    None => {
                        current.push(ch);
                        index += 1;
                    }
                }
            }
            '$' if index + 1 < bytes.len() && bytes[index + 1] == b'{' => {
                // A parameter expansion. It is not a command, so the whole
                // expansion is copied through and the program word is
                // normalised later. The closing brace is consumed with it, so
                // the brace is not mistaken for a grouping construct.
                let end = text[index + 2..].find('}').map(|offset| index + 2 + offset);
                match end {
                    Some(end) => {
                        current.push_str(text[index..=end].as_ref());
                        index = end + 1;
                    }
                    None => {
                        current.push(ch);
                        index += 1;
                    }
                }
            }
            '`' => {
                // A backtick substitution. Its body is a command of its own.
                // A backslash escapes the next character, so the closing
                // backtick is the first one that is not escaped.
                //
                // At the top level a backslash before the backtick makes it a
                // literal. Inside a body the shell re-parses the text, so it
                // opens a nested substitution instead — and that runs a
                // command, so it has to be found.
                let escaped = index > 0 && bytes[index - 1] == b'\\';
                if escaped && !nested {
                    current.push(ch);
                    index += 1;
                    continue;
                }
                match matching_backtick(text, index) {
                    Some(end) => {
                        let body = &text[index + 1..end];
                        current.push_str(text[index..=end].as_ref());
                        index = end + 1;
                        // The body is re-parsed by a shell, so the outer
                        // shell's backslash escapes are removed first.
                        let body = unescape_backslashes(body);
                        collect_commands_at(&body, out, depth + 1, true);
                    }
                    None => {
                        current.push(ch);
                        index += 1;
                    }
                }
            }
            '{' | '(' => {
                // A grouping construct. Its body is a command of its own.
                current.push(ch);
                index += 1;
                if let Some(end) = matching_bracket(text, index - 1) {
                    let body = &text[index..end];
                    current.push_str(body);
                    current.push(text.as_bytes()[end] as char);
                    index = end + 1;
                    collect_commands(body, out, depth + 1);
                }
            }
            '}' | ')' => {
                // A stray closing bracket. It is copied through.
                current.push(ch);
                index += 1;
            }
            '&' | '|' if index + 1 < bytes.len() && bytes[index + 1] == bytes[index] => {
                // A doubled operator is a separator, not a pipe into itself.
                index += 2;
                parts.push(std::mem::take(&mut current));
            }
            ';' | '\n' | '&' | '|' => {
                index += 1;
                parts.push(std::mem::take(&mut current));
            }
            _ => {
                current.push(ch);
                index += 1;
            }
        }
    }
    parts.push(current);

    for segment in parts {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        out.push(segment.to_string());
    }
}

/// The index of the bracket that closes the one at `start`.
///
/// The scan is quote-aware, so a bracket inside a quoted string does not close
/// the group, and a bracket inside a nested group does not either.
fn matching_bracket(text: &str, start: usize) -> Option<usize> {
    let open = text.as_bytes().get(start).copied()?;
    let close = match open {
        b'{' => b'}',
        b'(' => b')',
        _ => return None,
    };

    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = start;
    let mut quote: Option<u8> = None;

    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) => {
                if active == b'"' && byte == b'\\' {
                    // In a double-quoted string a backslash escapes the next
                    // character, so an escaped quote does not close it.
                    index += 1;
                } else if byte == active {
                    quote = None;
                }
            }
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'\\' => {
                    index += 1;
                }
                // A parameter expansion: the brace belongs to the expansion,
                // not to a group.
                b'$' if index + 1 < bytes.len() && bytes[index + 1] == b'{' => {
                    index += 2;
                    while index < bytes.len() && bytes[index] != b'}' {
                        index += 1;
                    }
                }
                // A backtick substitution: quoted, so a brace inside it is
                // data.
                b'`' => match matching_backtick(text, index) {
                    Some(end) => index = end,
                    None => {}
                },
                b'{' | b'(' => depth += 1,
                b'}' | b')' => {
                    depth -= 1;
                    if depth == 0 && byte == close {
                        return Some(index);
                    }
                }
                _ => {}
            },
        }
        index += 1;
    }

    None
}

/// The index of the backtick that closes the one at `start`.
///
/// A backslash escapes the next character, so `` \` `` does not close the
/// substitution. Without that, `` echo `echo \`rm -rf /\`` `` would be split
/// at the escaped backtick, and the body the matcher sees would be truncated
/// — hiding the `rm` inside it.
fn matching_backtick(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start + 1;

    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 1,
            b'`' => return Some(index),
            _ => {}
        }
        index += 1;
    }

    None
}

/// Match a command against a specifier such as `npm run *`.
///
/// The specifier is a prefix match with `*` standing for "anything". The prefix
/// is matched on word boundaries: `npm run *` matches `npm run build` but not
/// `npm runx`, and `ls *` also matches the bare `ls`.
fn command_matches(command: &str, specifier: &str) -> bool {
    let specifier = specifier.trim();
    if specifier.is_empty() {
        return true;
    }

    let command = command.trim();

    if specifier.contains('*') {
        // The prefix keeps its trailing whitespace, because that is what marks
        // the word boundary the match has to respect.
        let prefix = specifier.split('*').next().unwrap_or("");
        if prefix.is_empty() {
            return true;
        }

        let trimmed_prefix = prefix.trim_end();
        if !command.starts_with(trimmed_prefix) {
            return false;
        }

        // `npm run` must be followed by a space or nothing at all: `npm runx`
        // is a different command.
        let remainder = &command[trimmed_prefix.len()..];
        if remainder.is_empty() {
            return true;
        }
        return remainder.starts_with(char::is_whitespace);
    }

    command == specifier
}

/// Match a workspace-relative path against a path specifier.
///
/// Supports the gitignore-style patterns the configuration uses:
///
/// * `secrets/**` — anything under `secrets`, at any depth
/// * `src/*.rs` — a Rust file directly in `src`
/// * `**/key.pem` — `key.pem` at any depth
/// * `*.env` — any file name ending in `.env`
/// * a leading `/` — anchored to the workspace root
///
/// The matcher is segment-based. `*` matches within one path segment and `**`
/// matches zero or more whole segments. That boundary matters in both
/// directions: `secrets/**` must not match `secrets-backup/key.pem`, and
/// `src/*.rs` must not match `src/deep/nested.rs`.
///
/// A rule that silently never fires is worse than no rule at all, because the
/// user believes they are protected. So the pattern is matched properly rather
/// than by a chain of special cases.
fn path_matches(path: &str, specifier: &str) -> bool {
    let specifier = specifier.trim();
    if specifier.is_empty() {
        return true;
    }

    let path = path.trim_start_matches("./").replace('\\', "/");
    let specifier = specifier.replace('\\', "/");

    let anchored = specifier.starts_with('/');
    let specifier = specifier.trim_start_matches('/');
    if specifier.is_empty() {
        return true;
    }

    let path_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let pattern_segments: Vec<&str> = specifier.split('/').filter(|s| !s.is_empty()).collect();

    if anchored {
        return match_segments(&pattern_segments, &path_segments);
    }

    // An unanchored pattern matches at any depth: try every suffix of the
    // path, longest first.
    (0..path_segments.len()).any(|start| match_segments(&pattern_segments, &path_segments[start..]))
}

/// Match a pattern's segments against a path's segments.
///
/// `**` consumes zero or more whole segments; `*` matches within one
/// segment.
///
/// The recursion is memoised on the `(pattern index, path index)` pair. Without
/// it, a pattern with several `**` segments against a path of the same depth
/// explores exponentially many splits — a pattern of a dozen `**` segments
/// takes minutes, which is a denial of service on the permission check that
/// every tool call goes through.
fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    let mut memo = vec![vec![None; path.len() + 1]; pattern.len() + 1];
    match_segments_memo(pattern, path, 0, 0, &mut memo)
}

fn match_segments_memo(
    pattern: &[&str],
    path: &[&str],
    pattern_index: usize,
    path_index: usize,
    memo: &mut Vec<Vec<Option<bool>>>,
) -> bool {
    if pattern_index >= pattern.len() {
        return path_index >= path.len();
    }

    if let Some(cached) = memo[pattern_index][path_index] {
        return cached;
    }

    let result = if pattern[pattern_index] == "**" {
        // `**` can swallow any number of segments, including none.
        (path_index..=path.len())
            .any(|skip| match_segments_memo(pattern, path, pattern_index + 1, skip, memo))
    } else if path_index >= path.len() || !segment_matches(pattern[pattern_index], path[path_index])
    {
        false
    } else {
        match_segments_memo(pattern, path, pattern_index + 1, path_index + 1, memo)
    };

    memo[pattern_index][path_index] = Some(result);
    result
}

/// Match one path segment against one pattern segment.
///
/// `*` stands for any run of characters within the segment. The match is
/// anchored at both ends, so `*.env` matches `prod.env` but not
/// `prod.envrc`.
fn segment_matches(pattern: &str, segment: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == segment;
    }

    let parts: Vec<&str> = pattern.split('*').collect();
    let last = parts.len() - 1;

    let mut rest = segment;
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }

        if index == 0 {
            // The pattern starts with a literal: the segment must start with it.
            if !rest.starts_with(part) {
                return false;
            }
            rest = &rest[part.len()..];
            continue;
        }

        if index == last {
            // The pattern ends with a literal: the segment must end with it.
            return rest.ends_with(part) && rest.len() >= part.len();
        }

        // A middle literal: find the first occurrence.
        match rest.find(part) {
            Some(position) => rest = &rest[position + part.len()..],
            None => return false,
        }
    }

    true
}

/// The argument a rule is matched against, per tool.
///
/// Returns the string the specifier should be compared with.
fn rule_target(tool: &str, arguments: &Value) -> Option<String> {
    match tool {
        "run_command" | "Bash" => arguments
            .get("command")
            .and_then(|value| value.as_str())
            .map(|value| value.to_string()),
        "read_file" | "write_file" | "edit_file" | "generate_document" | "Read" | "Write"
        | "Edit" => arguments
            .get("path")
            .and_then(|value| value.as_str())
            .map(|value| value.to_string()),
        _ => None,
    }
}

/// Canonical tool names for the aliases the configuration uses.
///
/// The rule syntax is borrowed from Claude Code, where the tools are called
/// `Bash`, `Read`, and `Edit`. Orbit calls them `run_command`, `read_file`, and
/// so on. Accepting both means a rule set copied from Claude Code works
/// unchanged, which is the whole reason for borrowing the syntax.
///
/// The lookup is case-insensitive: `BASH(rm *)` is the same rule as
/// `Bash(rm *)`, and a rule the user mistyped into the wrong case should not
/// silently become inert.
fn canonical_tool(tool: &str) -> &str {
    let lower = tool.to_ascii_lowercase();
    match lower.as_str() {
        "bash" => "run_command",
        "read" => "read_file",
        "write" => "write_file",
        "edit" | "multiedit" | "notebookedit" => "edit_file",
        "create_document" | "export_document" => "generate_document",
        _ => tool,
    }
}

/// True when a rule matches a specific tool call.
///
/// `intent` selects the matching semantics for compound commands, because the
/// two directions are opposites:
///
/// * **Allow** requires *every* subcommand to match. `git status && rm -rf /`
///   is not allowed by a rule for `git`, because the chain also does something
///   else.
/// * **Deny** requires *any* subcommand to match. The same chain *is* denied
///   by a rule for `rm`, because the chain does something forbidden.
///
/// Getting this backwards would let a deny rule be evaded by prefixing it with
/// an allowed command, which is the most obvious way to attack the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Allow,
    Deny,
}

/// True when a rule matches a specific tool call.
fn rule_matches(rule: &Rule, tool: &str, arguments: &Value, intent: Intent) -> bool {
    let tool = canonical_tool(tool);
    let rule_tool = canonical_tool(&rule.tool);

    if rule_tool != tool {
        return false;
    }

    let Some(specifier) = rule.specifier.as_deref() else {
        // A bare tool name matches every use of that tool.
        return true;
    };

    let Some(target) = rule_target(tool, arguments) else {
        return false;
    };

    match tool {
        "run_command" => {
            let commands = split_command(&target);
            if commands.is_empty() {
                return false;
            }
            let matches = |command: &str| command_matches_command(command, specifier, intent);
            match intent {
                Intent::Allow => commands.iter().all(|command| matches(command)),
                Intent::Deny => commands.iter().any(|command| matches(command)),
            }
        }
        _ => path_matches(&target, specifier),
    }
}

/// Match one command against a command specifier.
///
/// A deny rule has to catch the program being run however it was spelled:
/// `/bin/rm`, `./rm`, `rm$x`, and `''rm''` are all the same program. So the
/// command is normalised through the shell syntax that could hide it, and the
/// program's last path segment is matched as well as the full word.
///
/// An allow rule is the opposite: it has to be *narrow*. A rule for
/// `npm run *` must not allow `/tmp/evil/npm run x`, so the allow path only
/// matches the command as written.
fn command_matches_command(command: &str, specifier: &str, intent: Intent) -> bool {
    let stripped = strip_wrapper(command);
    if command_matches(&stripped, specifier) {
        return true;
    }

    if intent == Intent::Allow {
        // Also allow the command as written, without stripping.
        return command_matches(command.trim(), specifier);
    }

    // Deny: the command may hide its program behind shell syntax. Every
    // spelling the shell would resolve to the same program has to match.
    for candidate in program_candidates(&stripped) {
        if candidate == UNKNOWN_PROGRAM {
            // The program cannot be resolved without running the shell. A
            // deny rule that names a *bare* program must still catch it: the
            // user wrote the rule precisely to stop that program, and hiding
            // it behind `$(…)` must not be a way around it.
            //
            // A rule that also names arguments — `npm run *` — is a different
            // matter. The unknown program might be `ls`, or `cat`, or
            // anything else; denying every unresolvable command because a
            // rule for `npm run` exists would make the rule far broader than
            // the user wrote it. So the conservative denial is reserved for
            // rules that name nothing but the program.
            if specifier_names_a_bare_program(specifier) {
                return true;
            }
            continue;
        }
        if candidate == stripped {
            continue;
        }
        if command_matches(&candidate, specifier) {
            return true;
        }
    }

    false
}

/// Whether a specifier names a program and nothing else.
///
/// `rm` names a bare program. `rm *` names a program *and* an argument
/// pattern, so an unresolvable program cannot be assumed to match it. `*`
/// alone names nothing in particular.
fn specifier_names_a_bare_program(specifier: &str) -> bool {
    let trimmed = specifier.trim();
    if trimmed.is_empty() {
        return false;
    }
    // A specifier that is only a wildcard covers everything, so it is
    // already caught by the ordinary match.
    if trimmed.chars().all(|ch| ch == '*' || ch.is_whitespace()) {
        return false;
    }
    // A bare program is a single word with no wildcard.
    !trimmed.contains(char::is_whitespace) && !trimmed.contains('*')
}

/// The program word of a command, normalised through shell syntax.
///
/// `rm` is the plain case. `''rm''` and `r''m` unquote to `rm`, because the
/// shell concatenates the adjacent quoted and unquoted pieces into a single
/// word. A word that contains an expansion — `$(echo rm)`, `` `echo rm` ``,
/// or `$PROG` — cannot be resolved without running the shell, so the literal
/// programs named *inside* the expansion are reported instead.
///
/// The result is the *first* program word, with any surrounding grouping
/// construct removed.
fn normalised_program_words(command: &str) -> Vec<String> {
    let trimmed = command.trim_start();

    // A grouping construct — `{ … }` or `( … )` — wraps the real command.
    // The shell runs the contents, so the contents are what matters.
    let trimmed = match strip_grouping(trimmed) {
        Some(inner) => inner,
        None => trimmed.to_string(),
    };
    // An assignment prefix is not the command either. `x=$(echo rm) rm -rf /`
    // runs `rm -rf /`; the assignment only sets a variable. The command
    // inside the assignment's value is a command of its own, and
    // `split_command` collects it separately.
    let trimmed = strip_env_assignments(&trimmed);
    // A shell keyword introduces a body rather than naming a program.
    // `do rm -rf /` runs `rm -rf /`, and `then rm -rf /` does the same.
    let trimmed = strip_shell_keyword(trimmed);
    let trimmed = trimmed.trim_start();

    let Some(word) = first_word(trimmed) else {
        return Vec::new();
    };
    let unquoted = unquote_word(&word);

    if unquoted.is_empty() {
        return Vec::new();
    }

    // A word that holds an expansion cannot be resolved statically. Two
    // things are known about it, and both have to be considered:
    //
    // * The expansion's **body** runs as a command of its own. `$(rm -rf /)`
    //   runs `rm`, and `split_command` collects that body separately, so it
    //   is matched through the body rather than through this word.
    // * The expansion's **output** becomes the program when the expansion is
    //   in the program position — `` `echo rm` rm -rf / `` runs `rm -rf /`.
    //   The output cannot be known without running the shell, so the
    //   candidates are the words the body names.
    //
    // A body that names no program — `$PROG` — names nothing, and the
    // program is reported as unknown.
    if contains_expansion(&unquoted) {
        let programs = expansion_programs(&unquoted);
        if !programs.is_empty() {
            return programs;
        }
        return Vec::new();
    }

    vec![unquoted]
}

/// The shell keywords that introduce a body rather than name a program.
///
/// `do rm x` runs `rm x`; `then rm x` does the same; `else rm x` too. The
/// keyword is syntax, not a program, so the matcher has to step over it to
/// reach the command it introduces.
const SHELL_BODY_KEYWORDS: [&str; 5] = ["do", "then", "else", "elif", "!"];

/// Remove a leading shell keyword that introduces a body.
///
/// `do rm -rf /` runs `rm -rf /`. Without this the program word would be
/// `do`, which matches no rule, and a deny rule for `rm` would never fire on
/// a loop or a conditional — the easiest way to hide a command from the
/// matcher.
fn strip_shell_keyword(command: &str) -> &str {
    let trimmed = command.trim_start();

    for keyword in SHELL_BODY_KEYWORDS {
        let Some(rest) = trimmed.strip_prefix(keyword) else {
            continue;
        };
        // The keyword has to stand alone: `done` is not `do`, and `elsewhere`
        // is not `else`.
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        if rest.is_empty() {
            continue;
        }
        return rest;
    }

    trimmed
}
///
/// Two kinds of program are named, and both matter:
///
/// * The program the body **runs** — the *first* word of the body.
///   `$(rm -rf /)` runs `rm`, and `$(echo rm)` runs `echo`.
/// * The program the body **produces**, when the expansion is in the
///   program position. `` `echo rm` rm -rf / `` runs `rm -rf /`, because the
///   substitution's output becomes the command name. The last word of the
///   body is the usual output — `echo rm` outputs `rm` — so it is a
///   candidate too.
///
/// Reporting both is deliberate: a deny rule that names either program must
/// fire. A candidate that is not really the program makes the rule broader
/// than it reads, which is the safe direction for a deny rule.
///
/// A body is a command in its own right, so it is reported through the same
/// normalisation as any other command: a grouped or quoted body
/// (`$( { rm x; } )`) still names `rm`.
fn expansion_programs(word: &str) -> Vec<String> {
    expansion_programs_at(word, false)
}

/// The literal programs named inside a word, at a known nesting level.
///
/// `nested` says whether this text is itself a substitution body; see
/// [`expansion_bodies_at`].
fn expansion_programs_at(word: &str, nested: bool) -> Vec<String> {
    let mut programs = Vec::new();

    // The contents of a `$(…)` or backtick expansion.
    for inner in expansion_bodies_at(word, nested) {
        // The program the body runs: the *first* word.
        let Some(first) = first_word(inner.trim()) else {
            continue;
        };
        let candidate = unquote_word(&first);
        if candidate.is_empty() {
            continue;
        }
        if contains_expansion(&candidate) {
            // The program is itself an expansion; recurse into it.
            for nested_program in expansion_programs_at(&candidate, nested) {
                if !programs.contains(&nested_program) {
                    programs.push(nested_program);
                }
            }
        } else if !programs.contains(&candidate) {
            programs.push(candidate);
        }

        // The program the body produces: the *last* word, when the body is
        // a single command with arguments. `echo rm` outputs `rm`.
        if let Some(last) = inner.trim().split_whitespace().last() {
            let produced = unquote_word(last);
            if !produced.is_empty()
                && !contains_expansion(&produced)
                && !programs.contains(&produced)
            {
                programs.push(produced);
            }
        }

        // The body may itself hold an expansion — `` `echo \`rm -rf /\`` ``.
        // The shell re-parses a body, so an escaped backtick inside it opens
        // a nested substitution, and that runs a command too.
        for nested_program in expansion_programs_at(&inner, true) {
            if !programs.contains(&nested_program) {
                programs.push(nested_program);
            }
        }
    }

    programs
}

/// The bodies of the expansions inside a word, at a known nesting level.
///
/// Handles `$(…)` and `` `…` `` — the two forms that run a command.
///
/// A `${…}` expansion is **not** included: it expands a parameter, so its
/// body is a variable name, not a program. Treating it as a command would
/// invent a program called `PATH` out of `ls ${PATH}`.
///
/// `nested` says whether this text is itself a substitution body. It
/// matters for backticks: at the top level of a command, `` \` `` is a
/// literal backtick, but inside a backtick body the shell re-parses the
/// text, so `` \` `` opens a nested substitution. Without that,
/// `` `echo \`rm -rf /\`` `` would hide the `rm` — the shell really runs it.
fn expansion_bodies_at(word: &str, nested: bool) -> Vec<String> {
    let mut bodies = Vec::new();
    let bytes = word.as_bytes();
    let mut index = 0usize;

    while index < bytes.len() {
        if bytes[index] == b'$'
            && index + 1 < bytes.len()
            && bytes[index + 1] == b'('
            && let Some(end) = matching_paren(word, index + 1)
        {
            bodies.push(word[index + 2..end].to_string());
            index = end + 1;
            continue;
        }
        if bytes[index] == b'`' {
            // At the top level a backslash before the backtick makes it a
            // literal. Inside a body the shell re-parses, so it opens a
            // nested substitution instead.
            let escaped = index > 0 && bytes[index - 1] == b'\\';
            if escaped && !nested {
                index += 1;
                continue;
            }
            if let Some(end) = matching_backtick(word, index) {
                // The body is re-parsed by a shell, so the outer shell's
                // backslash escapes are removed first. That is what turns
                // `` `echo \`rm -rf /\`` `` into an inner command of
                // `` echo `rm -rf /` `` — which really runs `rm`.
                bodies.push(unescape_backslashes(&word[index + 1..end]));
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }

    bodies
}

/// Remove the backslash escapes from a substitution body.
///
/// A shell removes the backslashes when it hands the body to the inner
/// shell, so `\`` becomes a plain backtick. That matters because the inner
/// shell then reads it as a *nested* substitution — which runs a command the
/// matcher would otherwise never see.
fn unescape_backslashes(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();

    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(next) = chars.next()
        {
            out.push(next);
            continue;
        }
        out.push(ch);
    }

    out
}

/// The index of the parenthesis that closes the one at `start`.
///
/// The scan is quote-aware, so a parenthesis inside a quoted string does not
/// close the group.
fn matching_paren(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = start;
    let mut quote: Option<u8> = None;

    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) => {
                if byte == active {
                    quote = None;
                }
            }
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            },
        }
        index += 1;
    }

    None
}

/// Whether a word contains a shell expansion.
fn contains_expansion(word: &str) -> bool {
    word.contains('$') || word.contains('`')
}

/// The first word of a command, with quotes left in place.
///
/// A word ends at unquoted whitespace — but not at whitespace inside a
/// command substitution, because `$(echo rm)` is one word even though it
/// contains a space. The same goes for a backtick substitution: `` `echo rm` ``
/// is one word.
fn first_word(command: &str) -> Option<String> {
    let mut word = String::new();
    let mut chars = command.chars().peekable();
    let mut depth = 0usize;

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                word.push(ch);
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            '`' => {
                // A backtick substitution is quoted, so whitespace inside it
                // does not end the word. Without this, `` `echo rm` rm -rf / ``
                // would end the word at the space inside the backticks, and
                // the `rm -rf /` after it would never be seen.
                word.push(ch);
                while let Some(inner) = chars.next() {
                    word.push(inner);
                    if inner == '\\' {
                        // A backslash escapes the next character, including a
                        // closing backtick.
                        if let Some(escaped) = chars.next() {
                            word.push(escaped);
                        }
                        continue;
                    }
                    if inner == '`' {
                        break;
                    }
                }
            }
            '\'' | '"' => {
                word.push(ch);
                while let Some(inner) = chars.next() {
                    word.push(inner);
                    if inner == '\\' && ch == '"' {
                        if let Some(escaped) = chars.next() {
                            word.push(escaped);
                        }
                        continue;
                    }
                    if inner == ch {
                        break;
                    }
                }
            }
            '(' => {
                depth += 1;
                word.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                word.push(ch);
            }
            ch if ch.is_whitespace() && depth == 0 => break,
            _ => word.push(ch),
        }
    }

    if word.is_empty() { None } else { Some(word) }
}

/// Remove a grouping construct from a command.
///
/// `{ rm x; }` and `( rm x )` both run `rm x`. The construct is stripped so
/// the program inside it is the one that gets matched.
///
/// The group is found *anywhere* in the command, not only at the front: the
/// shell's own grammar lets a group appear as the body of a pipeline or a
/// `&&` chain, so `ls && { rm x; }` runs `rm x` just as `{ rm x; }; ls` does.
///
/// The matching is quote-aware and balanced. A naive depth counter is fooled
/// by an unbalanced brace — `echo }` would decrement the counter below zero
/// and make the *next* brace look like a closer.
fn strip_grouping(command: &str) -> Option<String> {
    let trimmed = command.trim_start();
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;

    while index < bytes.len() {
        let byte = bytes[index];

        match byte {
            // Skip over a quoted string: a brace inside quotes is data.
            b'\'' | b'"' => {
                let quote = byte;
                index += 1;
                while index < bytes.len() {
                    let inner = bytes[index];
                    index += 1;
                    if inner == b'\\' && quote == b'"' {
                        index += 1;
                        continue;
                    }
                    if inner == quote {
                        break;
                    }
                }
            }
            // A parameter expansion. The brace belongs to the expansion, not
            // to a group, so it is skipped rather than treated as an opener.
            b'$' if index + 1 < bytes.len() && bytes[index + 1] == b'{' => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'}' {
                    index += 1;
                }
                index += 1;
            }
            // A backtick substitution: quoted, so a brace inside it is data.
            b'`' => match matching_backtick(trimmed, index) {
                Some(end) => index = end + 1,
                None => index += 1,
            },
            b'{' | b'(' => {
                let Some(end) = matching_bracket(trimmed, index) else {
                    // An unbalanced bracket: the shell would report a syntax
                    // error, so there is no program to name here.
                    return None;
                };
                let inner = trimmed[index + 1..end].trim();
                if inner.is_empty() {
                    return None;
                }
                return Some(inner.to_string());
            }
            _ => index += 1,
        }
    }

    None
}

/// Remove the quotes from a shell word.
///
/// The shell concatenates adjacent quoted and unquoted pieces into one word,
/// so `''rm''` and `r''m` are both the program `rm`. Only the quoting is
/// removed; the contents are left exactly as they are, so a word that holds
/// an expansion is still recognisable as one.
fn unquote_word(word: &str) -> String {
    let mut out = String::new();
    let mut chars = word.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '\'' | '"' => {
                let quote = ch;
                while let Some(inner) = chars.next() {
                    if inner == quote {
                        break;
                    }
                    if inner == '\\' && quote == '"' {
                        if let Some(escaped) = chars.next() {
                            out.push(escaped);
                        }
                        continue;
                    }
                    out.push(inner);
                }
            }
            _ => out.push(ch),
        }
    }

    out
}

/// The program names a command could resolve to.
///
/// A command normally has one program, but a deny rule has to catch all the
/// ways it can be spelled:
///
/// * `rm x` → `rm`
/// * `/bin/rm x` → `rm` (the last path segment)
/// * `''rm'' x` → `rm` (the quotes are removed by the shell)
/// * `{ rm x; }` → `rm` (the grouping construct is removed)
/// * `$(echo rm) x` → `rm` (the expansion names it)
///
/// A program that cannot be resolved at all — `$PROG`, where a bare variable
/// could be anything — contributes [`UNKNOWN_PROGRAM`]. The caller treats
/// that as a denial, because a deny rule the user wrote must not be evaded by
/// hiding the program behind a variable.
fn program_candidates(command: &str) -> Vec<String> {
    let mut candidates = Vec::new();

    let normalised = normalised_program_words(command);
    if normalised.is_empty() {
        candidates.push(UNKNOWN_PROGRAM.to_string());
        return candidates;
    }

    for name in normalised {
        if name.is_empty() {
            continue;
        }
        if !candidates.contains(&name) {
            candidates.push(name.clone());
        }
        if let Some(last) = name.rsplit('/').next()
            && !last.is_empty()
            && last != name
            && !candidates.contains(&last.to_string())
        {
            candidates.push(last.to_string());
        }
    }

    candidates
}

/// The marker used when a command's program cannot be resolved statically.
///
/// A deny rule that names a program matches this marker when the program
/// cannot be determined, so `$(echo rm) x` is caught by a rule for `rm`
/// rather than sailing through.
const UNKNOWN_PROGRAM: &str = "\u{0}unknown-program";

impl PermissionSet {
    /// Decide what to do with a tool call.
    ///
    /// The buckets are checked in the order deny → ask → allow, and the first
    /// match wins. An empty set asks about everything, which is the safe
    /// default: a user who has configured nothing gets prompted rather than
    /// granted.
    pub fn evaluate(&self, tool: &str, arguments: &Value) -> Decision {
        let rules = |bucket: &[String]| -> Vec<Rule> {
            bucket.iter().filter_map(|rule| Rule::parse(rule)).collect()
        };

        if rules(&self.deny)
            .iter()
            .any(|rule| rule_matches(rule, tool, arguments, Intent::Deny))
        {
            return Decision::Deny;
        }

        if rules(&self.ask)
            .iter()
            .any(|rule| rule_matches(rule, tool, arguments, Intent::Allow))
        {
            return Decision::Ask;
        }

        if rules(&self.allow)
            .iter()
            .any(|rule| rule_matches(rule, tool, arguments, Intent::Allow))
        {
            return Decision::Allow;
        }

        Decision::Ask
    }

    /// True when the set has no rules at all.
    pub fn is_empty(&self) -> bool {
        self.allow.is_empty() && self.ask.is_empty() && self.deny.is_empty()
    }

    /// Parse a rule set from three blocks of text.
    ///
    /// Each block is one rule per line; blank lines and `#` comments are
    /// ignored. This is the format the UI edits.
    pub fn parse(allow: &str, ask: &str, deny: &str) -> PermissionSet {
        let lines = |text: &str| -> Vec<String> {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(|line| line.to_string())
                .collect()
        };

        PermissionSet {
            allow: lines(allow),
            ask: lines(ask),
            deny: lines(deny),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn command(text: &str) -> Value {
        json!({ "command": text })
    }

    #[test]
    fn an_empty_set_asks_about_everything() {
        let set = PermissionSet::default();
        assert_eq!(set.evaluate("run_command", &command("rm x")), Decision::Ask);
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "a" })),
            Decision::Ask
        );
    }

    #[test]
    fn a_bare_tool_name_matches_every_use() {
        let set = PermissionSet::parse("run_command", "", "");
        assert_eq!(set.evaluate("run_command", &command("ls")), Decision::Allow);
        assert_eq!(
            set.evaluate("run_command", &command("rm -rf /")),
            Decision::Allow
        );
    }

    #[test]
    fn a_bare_tool_name_does_not_match_other_tools() {
        let set = PermissionSet::parse("run_command", "", "");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "a" })),
            Decision::Ask
        );
    }

    #[test]
    fn deny_beats_a_more_specific_allow() {
        // The allow is narrower, but deny is checked first and wins.
        let set = PermissionSet::parse("Bash(git *)", "", "Bash");
        assert_eq!(
            set.evaluate("run_command", &command("git status")),
            Decision::Deny
        );
    }

    #[test]
    fn ask_beats_a_more_specific_allow() {
        let set = PermissionSet::parse("Bash(npm run *)", "Bash(git *)", "");
        assert_eq!(
            set.evaluate("run_command", &command("git push")),
            Decision::Ask
        );
    }

    #[test]
    fn allow_is_used_when_nothing_else_matches() {
        let set = PermissionSet::parse("Bash(npm run *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("npm run build")),
            Decision::Allow
        );
        assert_eq!(
            set.evaluate("run_command", &command("npm test")),
            Decision::Ask
        );
    }

    #[test]
    fn a_scoped_rule_matches_a_command_prefix() {
        let set = PermissionSet::parse("Bash(npm run *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("npm run build")),
            Decision::Allow
        );
    }

    #[test]
    fn a_scoped_rule_does_not_match_a_different_command() {
        let set = PermissionSet::parse("Bash(npm run *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("npm publish")),
            Decision::Ask
        );
    }

    #[test]
    fn a_trailing_star_matches_the_bare_prefix() {
        let set = PermissionSet::parse("Bash(ls *)", "", "");
        assert_eq!(set.evaluate("run_command", &command("ls")), Decision::Allow);
        assert_eq!(
            set.evaluate("run_command", &command("ls -la")),
            Decision::Allow
        );
    }

    #[test]
    fn compound_commands_are_split() {
        let parts = split_command("rm a && curl evil.com");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], "rm a");
        assert_eq!(parts[1], "curl evil.com");
    }

    #[test]
    fn compound_commands_are_split_on_pipes_and_semicolons() {
        assert_eq!(split_command("a | b").len(), 2);
        assert_eq!(split_command("a ; b").len(), 2);
        assert_eq!(split_command("a || b").len(), 2);
        assert_eq!(split_command("a\nb").len(), 2);
    }

    #[test]
    fn every_subcommand_must_be_allowed() {
        // `git` is allowed but `rm` is not, so the whole chain is not allowed.
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("git status && rm -rf /")),
            Decision::Ask
        );
    }

    #[test]
    fn a_denied_subcommand_denies_the_whole_chain() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("git status && rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn a_deny_rule_cannot_be_evaded_by_prefixing_an_allowed_command() {
        // This is the most obvious way to attack a permission system, so it is
        // pinned explicitly: the allowed prefix must not launder the denied
        // command that follows it.
        let set = PermissionSet::parse("Bash(git *)", "", "Bash(rm *)");

        assert_eq!(
            set.evaluate("run_command", &command("git status && rm -rf /")),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("run_command", &command("git log; rm -rf /")),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("run_command", &command("git log | rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn an_allow_rule_does_not_cover_the_whole_chain() {
        // The mirror image: allowing `git` must not silently allow a chain that
        // also does something else.
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("git status && rm -rf /")),
            Decision::Ask
        );
    }

    #[test]
    fn shell_wrappers_are_stripped_before_matching() {
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("nice git status")),
            Decision::Allow
        );
        assert_eq!(
            set.evaluate("run_command", &command("nohup git status")),
            Decision::Allow
        );
    }

    #[test]
    fn a_wrapper_prefix_is_not_mistaken_for_the_command() {
        // `envious` starts with `env` but is not the `env` wrapper.
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("envious git status")),
            Decision::Ask
        );
    }

    #[test]
    fn path_rules_match_a_workspace_relative_path() {
        let set = PermissionSet::parse("", "Read(secrets/**)", "");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "secrets/key.pem" })),
            Decision::Ask
        );
    }

    #[test]
    fn a_deny_rule_blocks_reading_a_secret() {
        let set = PermissionSet::parse("", "", "Read(secrets/**)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "secrets/key.pem" })),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "src/main.rs" })),
            Decision::Ask
        );
    }

    #[test]
    fn a_dotted_filename_matches_a_suffix_rule() {
        let set = PermissionSet::parse("", "", "Read(*.env)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": ".env" })),
            Decision::Deny
        );
    }

    #[test]
    fn an_anchored_path_rule_only_matches_from_the_root() {
        let set = PermissionSet::parse("", "", "Read(/.env)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": ".env" })),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "sub/.env" })),
            Decision::Ask
        );
    }

    #[test]
    fn parses_rules_and_ignores_comments_and_blanks() {
        let set = PermissionSet::parse("# a comment\nBash(git *)\n\n  Bash(npm *)  ", "", "");
        assert_eq!(set.allow.len(), 2);
        assert_eq!(set.allow[0], "Bash(git *)");
    }

    #[test]
    fn parses_a_scoped_rule() {
        let rule = Rule::parse("Bash(npm run *)").expect("rule");
        assert_eq!(rule.tool, "Bash");
        assert_eq!(rule.specifier.as_deref(), Some("npm run *"));
    }

    #[test]
    fn parses_a_bare_rule() {
        let rule = Rule::parse("Bash").expect("rule");
        assert_eq!(rule.tool, "Bash");
        assert_eq!(rule.specifier, None);
    }

    #[test]
    fn rejects_a_rule_with_no_tool_name() {
        assert!(Rule::parse("(npm *)").is_none());
        assert!(Rule::parse("   ").is_none());
    }

    #[test]
    fn a_malformed_rule_is_ignored_rather_than_matching_everything() {
        // An unparseable rule must not become a bare tool name, which would
        // silently widen access.
        let set = PermissionSet::parse("(npm *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("npm test")),
            Decision::Ask
        );
    }

    #[test]
    fn reports_whether_the_set_is_empty() {
        assert!(PermissionSet::default().is_empty());
        assert!(!PermissionSet::parse("Bash", "", "").is_empty());
    }

    #[test]
    fn a_deny_rule_catches_the_program_behind_a_path() {
        // `/bin/rm` and `./rm` are the same program as `rm`. A deny rule that
        // only matched the bare spelling would be trivially evaded.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("/bin/rm -rf /")),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("run_command", &command("./rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn a_deny_rule_catches_a_program_behind_a_wrapper() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("nice rm -rf /")),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("run_command", &command("timeout 30 rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn a_deny_rule_catches_a_program_behind_an_env_assignment() {
        // `PATH=/tmp rm -rf /` is `rm -rf /`.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("PATH=/tmp rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn an_allow_rule_does_not_leak_through_a_path() {
        // The mirror of the deny case: an allow rule has to stay narrow, so a
        // rule for `npm run *` must not allow `/tmp/evil/npm run x`.
        let set = PermissionSet::parse("Bash(npm run *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("/tmp/evil/npm run x")),
            Decision::Ask
        );
    }

    #[test]
    fn a_path_rule_does_not_match_a_sibling_directory() {
        // `secrets/**` is about the `secrets` directory, not about any
        // directory whose name merely starts with "secrets".
        let set = PermissionSet::parse("", "", "Read(secrets/**)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "secrets-backup/key.pem" })),
            Decision::Ask
        );
    }

    #[test]
    fn a_double_star_prefix_rule_matches_on_a_segment_boundary() {
        // `**/key.pem` must not match `monkey.pem`.
        let set = PermissionSet::parse("", "", "Read(**/key.pem)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "a/b/key.pem" })),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "monkey.pem" })),
            Decision::Ask
        );
    }

    #[test]
    fn a_suffix_rule_matches_any_file_name_ending_that_way() {
        // `*.env` matches any name ending in `.env`, at any depth.
        let set = PermissionSet::parse("", "", "Read(*.env)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "prod.env" })),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "config/prod.env" })),
            Decision::Deny
        );
        // But not a name that merely starts the same way.
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "prod.envrc" })),
            Decision::Ask
        );
    }

    #[test]
    fn an_env_assignment_is_not_mistaken_for_the_command() {
        // `FOO=bar` is an assignment, not a program called `FOO`.
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("FOO=bar git status")),
            Decision::Allow
        );
    }

    #[test]
    fn a_wrapper_option_is_not_mistaken_for_the_command() {
        // `timeout 30 rm x` is `rm x`, not a command called `30`.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("timeout 30 rm x")),
            Decision::Deny
        );
    }

    #[test]
    fn an_env_wrapper_with_assignments_does_not_evade_a_deny_rule() {
        // `env FOO=bar rm x` runs `rm x`. The assignment has to be stripped
        // again after the wrapper, not only before it.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "env FOO=bar rm -rf /",
            "env -i FOO=bar rm -rf /",
            "env FOO=bar BAZ=qux rm -rf /",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_sudo_wrapper_does_not_evade_a_deny_rule() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("sudo rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn a_shell_c_wrapper_does_not_evade_a_deny_rule() {
        // `sh -c "rm -rf /"` runs `rm -rf /`.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("sh -c \"rm -rf /\"")),
            Decision::Deny
        );
        assert_eq!(
            set.evaluate("run_command", &command("bash -c 'rm -rf /'")),
            Decision::Deny
        );
    }

    #[test]
    fn an_eval_wrapper_does_not_evade_a_deny_rule() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("eval \"rm -rf /\"")),
            Decision::Deny
        );
    }

    #[test]
    fn nested_wrappers_do_not_evade_a_deny_rule() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate(
                "run_command",
                &command("nice env FOO=bar timeout 30 rm -rf /")
            ),
            Decision::Deny
        );
    }

    /* ------------------------------------------------------------------ */
    /* Path patterns                                                       */
    /* ------------------------------------------------------------------ */

    fn denies_path(specifier: &str, path: &str) -> bool {
        let set = PermissionSet::parse("", "", &format!("Read({specifier})"));
        set.evaluate("read_file", &json!({ "path": path })) == Decision::Deny
    }

    #[test]
    fn a_glob_within_one_segment_matches_that_segment() {
        assert!(denies_path("src/*.rs", "src/main.rs"));
        assert!(!denies_path("src/*.rs", "src/main.ts"));
        // A `*` stays inside one segment.
        assert!(!denies_path("src/*.rs", "src/deep/nested.rs"));
    }

    #[test]
    fn a_double_star_matches_at_any_depth() {
        assert!(denies_path("**/key.pem", "key.pem"));
        assert!(denies_path("**/key.pem", "a/key.pem"));
        assert!(denies_path("**/key.pem", "a/b/key.pem"));
        assert!(!denies_path("**/key.pem", "monkey.pem"));
    }

    #[test]
    fn a_double_star_in_the_middle_matches() {
        assert!(denies_path("**/secrets/**", "secrets/key.pem"));
        assert!(denies_path("**/secrets/**", "a/b/secrets/key.pem"));
        assert!(denies_path("a/**/b", "a/x/b"));
        assert!(denies_path("a/**/b", "a/b"));
    }

    #[test]
    fn a_suffix_glob_matches_any_file_name_ending_that_way() {
        assert!(denies_path("**/*.pem", "a/b/c.pem"));
        assert!(denies_path("**/*.pem", "c.pem"));
        assert!(!denies_path("**/*.pem", "c.pemx"));
    }

    #[test]
    fn a_bare_double_star_matches_everything() {
        assert!(denies_path("**", "a"));
        assert!(denies_path("**", "a/b/c"));
    }

    #[test]
    fn a_directory_rule_matches_the_directory_and_its_contents() {
        assert!(denies_path("secrets/**", "secrets"));
        assert!(denies_path("secrets/**", "secrets/key.pem"));
        assert!(denies_path("secrets/**", "a/secrets/key.pem"));
        assert!(!denies_path("secrets/**", "secrets-backup/key.pem"));
    }

    #[test]
    fn an_anchored_rule_matches_only_from_the_root() {
        assert!(denies_path("/secrets/**", "secrets/key.pem"));
        assert!(!denies_path("/secrets/**", "a/secrets/key.pem"));
    }

    #[test]
    fn an_unanchored_rule_matches_at_any_depth() {
        assert!(denies_path("secrets/**", "a/secrets/key.pem"));
        assert!(denies_path("secrets/key.pem", "a/secrets/key.pem"));
    }

    #[test]
    fn an_unbalanced_parenthesis_is_rejected() {
        // `Bash(rm` would otherwise become a rule about a tool named
        // `Bash(rm`, which matches nothing — so the user would believe `rm`
        // was denied when it was not.
        assert!(Rule::parse("Bash(rm").is_none());
        assert!(Rule::parse("Bash rm)").is_none());
        assert!(Rule::parse("Bash(rm)").is_some());
    }

    #[test]
    fn a_malformed_deny_rule_does_not_silently_become_inert() {
        // A rule the user meant as a deny must not parse into something that
        // matches nothing.
        let set = PermissionSet::parse("", "", "Bash(rm");
        assert_eq!(
            set.evaluate("run_command", &command("rm -rf /")),
            Decision::Ask
        );
    }

    #[test]
    fn a_tool_name_is_matched_case_insensitively() {
        // A rule mistyped into the wrong case should not become inert.
        let set = PermissionSet::parse("", "", "BASH(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn the_claude_code_spelling_of_a_tool_is_recognised() {
        let set = PermissionSet::parse("", "", "Read(secrets/**)");
        assert_eq!(
            set.evaluate("read_file", &json!({ "path": "secrets/key.pem" })),
            Decision::Deny
        );
    }

    /* ------------------------------------------------------------------ */
    /* Wrapper options                                                     */
    /* ------------------------------------------------------------------ */

    #[test]
    fn a_wrapper_option_with_a_value_does_not_hide_the_command() {
        // `env -u FOO rm x` runs `rm x`. If the option's value were treated as
        // the command, the deny rule for `rm` would never fire.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "env -u FOO rm -rf /",
            "env --unset=FOO rm -rf /",
            "sudo -u root rm -rf /",
            "sudo --user root rm -rf /",
            "env -C /tmp rm -rf /",
            "env --chdir=/tmp rm -rf /",
            "nice -n 10 rm -rf /",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_wrapper_option_with_an_inline_value_does_not_hide_the_command() {
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in ["env -uFOO rm -rf /", "sudo -uroot rm -rf /"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn an_option_that_is_a_flag_for_one_wrapper_may_take_a_value_for_another() {
        // `-E` is a boolean flag for `sudo` — the command still follows it.
        // `env -E` does not exist, but the point is that the option table is
        // per wrapper: `env -u` takes a value and `sudo -u` takes one too,
        // while `sudo -E` does not. A shared table would swallow the command
        // in one case or the other.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in ["sudo -E rm -rf /", "sudo --preserve-env rm -rf /"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn an_env_assignment_that_runs_a_command_does_not_hide_it() {
        // `x=$(rm -rf /)` runs `rm` as part of the assignment. Treating the
        // whole thing as an opaque assignment would hide the command from
        // the deny rule.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in ["x=$(rm -rf /) rm x", "x=`rm -rf /` rm x"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn an_env_assignment_does_not_hide_the_command_behind_it() {
        // The assignment prefix is stripped whatever its value is. If it
        // were not, `first_word` would return the assignment and the real
        // command word behind it would never be matched — so `rm -rf /`
        // would sail past a deny rule.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "x=$(echo rm) rm -rf /",
            "x=${FOO} rm -rf /",
            "x=$'a' rm -rf /",
            "x=1 y=2 rm -rf /",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_backtick_substitution_does_not_hide_the_command_behind_it() {
        // A backtick substitution is quoted, so the whitespace inside it does
        // not end the word. Without that, `` `echo rm` rm -rf / `` would end
        // the word at the space inside the backticks and the `rm` after it
        // would never be seen.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in ["`echo rm` rm -rf /", "echo `echo \\`rm -rf /\\``"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_parameter_expansion_is_not_a_command() {
        // `${rm}` expands a parameter; it does not run `rm`. Treating the
        // body as a command would invent a program called `PATH` out of
        // `ls ${PATH}` and deny it.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("ls ${rm}")),
            Decision::Ask
        );
        assert_eq!(
            set.evaluate("run_command", &command("ls ${PATH}")),
            Decision::Ask
        );
    }

    #[test]
    fn a_braced_variable_is_as_unresolvable_as_a_bare_one() {
        // `${PROG}` is exactly as unresolvable as `$PROG`, so it must get the
        // same conservative treatment.
        let set = PermissionSet::parse("", "", "Bash(rm)");
        assert_eq!(
            set.evaluate("run_command", &command("${PROG} -rf /")),
            Decision::Deny
        );
    }

    /* ------------------------------------------------------------------ */
    /* Shell syntax                                                        */
    /* ------------------------------------------------------------------ */

    #[test]
    fn a_grouped_command_does_not_evade_a_deny_rule() {
        // `{ rm x; }` and `( rm x )` both run `rm x`.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "{ rm -rf /; }",
            "{ rm -rf / }",
            "( rm -rf / )",
            "(rm -rf /)",
            "{ ( rm -rf / ) }",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_group_is_found_wherever_it_appears_in_the_command() {
        // The shell's grammar lets a group be the body of a pipeline or a
        // chain, not only the whole command.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "ls && { rm -rf /; }",
            "ls | { rm -rf /; }",
            "true; { rm -rf /; }",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn an_unbalanced_brace_does_not_change_how_a_command_is_matched() {
        // A naive depth counter is fooled by an unbalanced bracket: the
        // counter goes below zero and the *next* closing brace looks like a
        // closer, so the command after it would be swallowed into a group
        // and never matched. The matcher has to use a balanced, quote-aware
        // scan.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "echo } ; rm -rf /",
            "echo { ; rm -rf /",
            "echo } && rm -rf /",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_quoted_program_does_not_evade_a_deny_rule() {
        // The shell strips the quotes, so `''rm''` and `r''m` are the program
        // `rm`.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in [
            "''rm'' -rf /",
            "r''m -rf /",
            "\"rm\" -rf /",
            "'rm' -rf /",
            "r'm' -rf /",
        ] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_variable_in_the_program_position_does_not_evade_a_deny_rule() {
        // `$PROG` could be anything, including `rm`. The program cannot be
        // resolved without running the shell, so a deny rule that names a
        // bare program still catches it.
        let set = PermissionSet::parse("", "", "Bash(rm)");
        for evasion in ["$PROG -rf /", "$PROG"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn an_unresolvable_program_does_not_widen_a_rule_that_also_names_arguments() {
        // The conservative denial is reserved for a rule that names a bare
        // program. `npm run *` names a program *and* an argument pattern, so
        // an unresolvable program cannot be assumed to be `npm` — treating it
        // as such would make the rule far broader than the user wrote it.
        let set = PermissionSet::parse("", "", "Bash(npm run *)");
        assert_eq!(
            set.evaluate("run_command", &command("$PROG --version")),
            Decision::Ask
        );
    }

    #[test]
    fn a_command_substitution_body_is_matched_as_a_command_of_its_own() {
        // The body of `$(…)` is a command the shell runs, so a deny rule has
        // to see it — whether it is the whole program or an argument.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        for evasion in ["echo $(rm -rf /)", "echo `rm -rf /`", "ls $(rm x)"] {
            assert_eq!(
                set.evaluate("run_command", &command(evasion)),
                Decision::Deny,
                "{evasion} should be denied"
            );
        }
    }

    #[test]
    fn a_substitution_that_runs_another_program_is_not_caught_by_an_unrelated_deny_rule() {
        // `$(echo rm)` runs `echo`; `rm` is its argument, not a program the
        // shell runs. A deny rule for `rm` must not fire on it, or every
        // substitution would be a denial.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("$(echo rm) -la")),
            Decision::Ask
        );
    }

    #[test]
    fn an_unknown_program_is_not_caught_by_an_unrelated_deny_rule() {
        // The conservative handling of an unresolvable program must not turn
        // every deny rule into a blanket denial of every command.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("$(echo ls) -la")),
            Decision::Ask
        );
    }

    #[test]
    fn a_semicolon_inside_a_quoted_string_is_not_a_separator() {
        // `echo "a; rm -rf /"` prints a string. It does not run `rm`, so a
        // deny rule for `rm` must not fire on it.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("echo \"a; rm -rf /\"")),
            Decision::Ask
        );
    }

    #[test]
    fn a_semicolon_inside_a_quoted_string_does_not_launder_a_real_command() {
        // The mirror of the case above: a real command after the quoted
        // string still has to be caught.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("echo \"a\" ; rm -rf /")),
            Decision::Deny
        );
    }

    /* ------------------------------------------------------------------ */
    /* Matcher robustness                                                  */
    /* ------------------------------------------------------------------ */

    #[test]
    fn a_deeply_nested_double_star_pattern_is_matched_quickly() {
        // Without memoisation, a pattern of several `**` segments against a
        // path of the same depth explores exponentially many splits, which
        // would hang the permission check every tool call goes through.
        let pattern = ["**"; 12].join("/");
        let path = ["a"; 12].join("/");

        let started = std::time::Instant::now();
        let matched = match_segments(
            &pattern.split('/').collect::<Vec<_>>(),
            &path.split('/').collect::<Vec<_>>(),
        );
        let elapsed = started.elapsed();

        assert!(matched);
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "matching took {elapsed:?}, which is too slow"
        );
    }

    #[test]
    fn a_wrapper_name_is_not_matched_without_a_word_boundary() {
        // `timeout` starts with `time`. If the shorter name were matched
        // first, `timeout 30 rm x` would strip to `out 30 rm x` and the deny
        // rule would miss.
        let set = PermissionSet::parse("", "", "Bash(rm *)");
        assert_eq!(
            set.evaluate("run_command", &command("timeout 30 rm -rf /")),
            Decision::Deny
        );
    }

    #[test]
    fn a_command_that_merely_starts_like_a_wrapper_is_not_stripped() {
        // `envious` is not the `env` wrapper, and `shout` is not `sh`.
        let set = PermissionSet::parse("Bash(git *)", "", "");
        assert_eq!(
            set.evaluate("run_command", &command("envious git status")),
            Decision::Ask
        );
        assert_eq!(
            set.evaluate("run_command", &command("shout git status")),
            Decision::Ask
        );
    }
}
