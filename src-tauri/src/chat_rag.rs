//! Folder-backed RAG retrieval and chat utility tools for Chat mode.
//!
//! When Chat mode is pointed at a local folder, Orbit retrieves relevant file
//! excerpts from the workspace's SQLite FTS5 index before calling the model,
//! returning clickable source citations and injecting grounded context into
//! the system prompt (with optional strict folder-only grounding).

use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::search;

/// A single retrieved file excerpt cited in a Chat mode answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSource {
    pub path: String,
    pub name: String,
    pub excerpt: String,
    pub match_type: String,
}

/// The result of retrieving folder context for a Chat mode turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRetrievalResult {
    pub sources: Vec<ChatSource>,
    pub manifest: Vec<String>,
    pub total_files: usize,
    pub overview_requested: bool,
    pub retrieval_ms: u64,
}

const MAX_RETRIEVED_SOURCES: usize = 8;
const MAX_OVERVIEW_SOURCES: usize = 10;
const MAX_MANIFEST_ENTRIES: usize = 60;
const MAX_EXCERPT_CHARS: usize = 1200;

fn clean_excerpt(raw: &str, max_chars: usize) -> String {
    let cleaned = raw.replace(['«', '»'], "");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// Retrieve relevant file excerpts from the attached folder for a Chat turn.
///
/// Automatically indexes the folder if its FTS5 index is empty so Chat mode
/// works immediately on any newly attached folder.
pub async fn retrieve_folder_context(
    pool: &SqlitePool,
    workspace_root: &Path,
    workspace_key: &str,
    question: &str,
    prior_user_messages: &[String],
    overview_requested: bool,
) -> ChatRetrievalResult {
    let started = Instant::now();

    // Ensure the workspace has been indexed at least once.
    let summary = match search::summarize_workspace(pool, workspace_key).await {
        Ok(s) if s.file_count > 0 => Some(s),
        _ => {
            let _ = search::index_workspace(pool, workspace_key, workspace_root).await;
            search::summarize_workspace(pool, workspace_key).await.ok()
        }
    };

    let total_files = summary.as_ref().map(|s| s.file_count).unwrap_or(0);

    // Collect a compact manifest of files in the folder.
    let manifest: Vec<String> = sqlx::query(
        "SELECT path FROM workspace_files WHERE workspace = $1 ORDER BY path ASC LIMIT $2",
    )
    .bind(workspace_key)
    .bind(MAX_MANIFEST_ENTRIES as i64)
    .fetch_all(pool)
    .await
    .map(|rows| {
        rows.into_iter()
            .filter_map(|r| r.try_get::<String, _>("path").ok())
            .collect()
    })
    .unwrap_or_default();

    let mut sources = Vec::new();

    if overview_requested {
        // Overview mode: sample the largest content-bearing files in the folder.
        if let Ok(rows) = sqlx::query(
            "SELECT path, name, content FROM workspace_files \
             WHERE workspace = $1 AND content IS NOT NULL AND length(trim(content)) > 0 \
             ORDER BY size_bytes DESC LIMIT $2",
        )
        .bind(workspace_key)
        .bind(MAX_OVERVIEW_SOURCES as i64)
        .fetch_all(pool)
        .await
        {
            for row in rows {
                let path: String = row.try_get("path").unwrap_or_default();
                let name: String = row.try_get("name").unwrap_or_default();
                let content: String = row.try_get("content").unwrap_or_default();
                if !path.is_empty() && !content.trim().is_empty() {
                    sources.push(ChatSource {
                        path,
                        name,
                        excerpt: clean_excerpt(&content, MAX_EXCERPT_CHARS),
                        match_type: "overview".to_string(),
                    });
                }
            }
        }
    } else {
        // Query mode: search the FTS5 index with the current question, falling
        // back to combining with recent user messages if the query is short.
        let mut hits =
            search::search_workspace(pool, workspace_key, question, MAX_RETRIEVED_SOURCES)
                .await
                .unwrap_or_default();

        if hits.is_empty() && !prior_user_messages.is_empty() {
            let combined = format!("{} {}", prior_user_messages.join(" "), question);
            hits = search::search_workspace(pool, workspace_key, &combined, MAX_RETRIEVED_SOURCES)
                .await
                .unwrap_or_default();
        }

        for hit in hits {
            // Pull a richer excerpt from workspace_files.content when available.
            let rich_excerpt = sqlx::query(
                "SELECT content FROM workspace_files WHERE workspace = $1 AND path = $2 LIMIT 1",
            )
            .bind(workspace_key)
            .bind(&hit.path)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .and_then(|row| row.try_get::<Option<String>, _>("content").ok().flatten())
            .filter(|c| !c.trim().is_empty())
            .map(|c| {
                let hit_clean = clean_excerpt(&hit.excerpt, 400);
                let head = clean_excerpt(&c, MAX_EXCERPT_CHARS);
                if hit_clean.is_empty() || head.contains(&hit_clean) {
                    head
                } else {
                    format!("{hit_clean}\n\n{head}")
                }
            })
            .unwrap_or_else(|| clean_excerpt(&hit.excerpt, MAX_EXCERPT_CHARS));

            let match_type = match hit.match_type {
                search::MatchType::Content => "content",
                search::MatchType::Filename => "filename",
                search::MatchType::Both => "both",
            }
            .to_string();

            sources.push(ChatSource {
                path: hit.path,
                name: hit.name,
                excerpt: rich_excerpt,
                match_type,
            });
        }
    }

    ChatRetrievalResult {
        sources,
        manifest,
        total_files,
        overview_requested,
        retrieval_ms: started.elapsed().as_millis() as u64,
    }
}

/// Build the system prompt for a Chat mode turn with optional folder RAG context.
pub fn build_chat_system_prompt(
    workspace_name: Option<&str>,
    retrieval: Option<&ChatRetrievalResult>,
    strict_folder: bool,
) -> String {
    let mut prompt = String::from(
        "You are ORBIT, a helpful, concise, local-first AI assistant.\n\
         Respond clearly in Markdown. When you use facts from retrieved folder files, \
         cite the file path naturally in your answer.\n",
    );

    if let (Some(folder_name), Some(ret)) = (workspace_name, retrieval) {
        prompt.push_str(&format!(
            "\n## Attached Folder Context: `{folder_name}` ({} indexed files)\n",
            ret.total_files
        ));

        if strict_folder {
            prompt.push_str(
                "\n**STRICT FOLDER MODE IS ON**:\n\
                 - Answer ONLY using the retrieved excerpts from this folder below (or results from `search_workspace`).\n\
                 - Do NOT rely on outside general knowledge to fill in missing facts.\n\
                 - If the folder does not contain enough information to answer the question, state that clearly.\n",
            );
        } else {
            prompt.push_str(
                "\nPrefer the retrieved excerpts from this folder when they are relevant to the user's question. \
                 You may also call `search_workspace` if you need to look up additional files.\n",
            );
        }

        if ret.overview_requested && !ret.manifest.is_empty() {
            prompt.push_str("\n### Folder File Manifest\n");
            for path in &ret.manifest {
                prompt.push_str(&format!("- `{path}`\n"));
            }
        }

        if ret.sources.is_empty() {
            prompt
                .push_str("\nNo directly matching file excerpts were retrieved for this query.\n");
        } else {
            prompt.push_str("\n### Retrieved File Excerpts\n");
            for (idx, src) in ret.sources.iter().enumerate() {
                prompt.push_str(&format!(
                    "\n[Source {}: `{}` ({})]\n{}\n",
                    idx + 1,
                    src.path,
                    src.match_type,
                    src.excerpt
                ));
            }
        }
    }

    prompt
}

// ---------------------------------------------------------------------------
// Chat Utility Tools: calculate_math, convert_units, get_current_datetime
// ---------------------------------------------------------------------------

/// Evaluate a basic arithmetic expression safely (no shell, no arbitrary code).
/// Supports `+`, `-`, `*`, `/`, `^`, parentheses, and constants `pi`, `e`.
pub fn evaluate_math(expression: &str) -> Result<f64, String> {
    let tokens = tokenize_math(expression)?;
    let mut pos = 0;
    let val = parse_add_sub(&tokens, &mut pos)?;
    if pos != tokens.len() {
        return Err(format!("Unexpected token at position {pos}"));
    }
    if !val.is_finite() {
        return Err("Result is not a finite number".to_string());
    }
    Ok(val)
}

#[derive(Debug, Clone, PartialEq)]
enum MathToken {
    Num(f64),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    Ident(String),
}

fn tokenize_math(input: &str) -> Result<Vec<MathToken>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            '+' => {
                tokens.push(MathToken::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(MathToken::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(MathToken::Star);
                i += 1;
            }
            '/' => {
                tokens.push(MathToken::Slash);
                i += 1;
            }
            '^' => {
                tokens.push(MathToken::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(MathToken::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(MathToken::RParen);
                i += 1;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                let n: f64 = s.parse().map_err(|_| format!("Invalid number: {s}"))?;
                tokens.push(MathToken::Num(n));
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                tokens.push(MathToken::Ident(s.to_lowercase()));
            }
            other => return Err(format!("Unsupported character '{other}' in expression")),
        }
    }
    Ok(tokens)
}

fn parse_add_sub(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_mul_div(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Plus => {
                *pos += 1;
                left += parse_mul_div(tokens, pos)?;
            }
            MathToken::Minus => {
                *pos += 1;
                left -= parse_mul_div(tokens, pos)?;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_mul_div(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_pow(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Star => {
                *pos += 1;
                left *= parse_pow(tokens, pos)?;
            }
            MathToken::Slash => {
                *pos += 1;
                let right = parse_pow(tokens, pos)?;
                if right == 0.0 {
                    return Err("Division by zero".to_string());
                }
                left /= right;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_pow(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let base = parse_unary(tokens, pos)?;
    if *pos < tokens.len() && tokens[*pos] == MathToken::Caret {
        *pos += 1;
        let exp = parse_pow(tokens, pos)?;
        return Ok(base.powf(exp));
    }
    Ok(base)
}

fn parse_unary(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    if *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Plus => {
                *pos += 1;
                return parse_unary(tokens, pos);
            }
            MathToken::Minus => {
                *pos += 1;
                return Ok(-parse_unary(tokens, pos)?);
            }
            _ => {}
        }
    }
    parse_primary(tokens, pos)
}

fn parse_primary(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    if *pos >= tokens.len() {
        return Err("Unexpected end of expression".to_string());
    }
    match &tokens[*pos] {
        MathToken::Num(n) => {
            *pos += 1;
            Ok(*n)
        }
        MathToken::LParen => {
            *pos += 1;
            let val = parse_add_sub(tokens, pos)?;
            if *pos >= tokens.len() || tokens[*pos] != MathToken::RParen {
                return Err("Missing closing parenthesis".to_string());
            }
            *pos += 1;
            Ok(val)
        }
        MathToken::Ident(name) => {
            let name = name.clone();
            *pos += 1;
            match name.as_str() {
                "pi" => Ok(std::f64::consts::PI),
                "e" => Ok(std::f64::consts::E),
                "sqrt" | "abs" | "sin" | "cos" | "tan" | "ln" | "log" => {
                    if *pos >= tokens.len() || tokens[*pos] != MathToken::LParen {
                        return Err(format!("Expected '(' after function {name}"));
                    }
                    *pos += 1;
                    let arg = parse_add_sub(tokens, pos)?;
                    if *pos >= tokens.len() || tokens[*pos] != MathToken::RParen {
                        return Err(format!("Missing ')' after {name}(...)"));
                    }
                    *pos += 1;
                    Ok(match name.as_str() {
                        "sqrt" => arg.sqrt(),
                        "abs" => arg.abs(),
                        "sin" => arg.sin(),
                        "cos" => arg.cos(),
                        "tan" => arg.tan(),
                        "ln" => arg.ln(),
                        "log" => arg.log10(),
                        _ => unreachable!(),
                    })
                }
                _ => Err(format!("Unknown identifier '{name}'")),
            }
        }
        other => Err(format!("Unexpected token: {other:?}")),
    }
}

/// Convert common length, mass, temperature, data, and time units.
pub fn convert_units(value: f64, from: &str, to: &str) -> Result<f64, String> {
    let f = from.trim().to_lowercase();
    let t = to.trim().to_lowercase();
    if f == t {
        return Ok(value);
    }

    // Temperature
    let temp = |u: &str| matches!(u, "c" | "celsius" | "f" | "fahrenheit" | "k" | "kelvin");
    if temp(&f) && temp(&t) {
        let c = match f.as_str() {
            "c" | "celsius" => value,
            "f" | "fahrenheit" => (value - 32.0) * 5.0 / 9.0,
            "k" | "kelvin" => value - 273.15,
            _ => unreachable!(),
        };
        return Ok(match t.as_str() {
            "c" | "celsius" => c,
            "f" | "fahrenheit" => c * 9.0 / 5.0 + 32.0,
            "k" | "kelvin" => c + 273.15,
            _ => unreachable!(),
        });
    }

    // Linear factor tables (to base unit)
    let length = |u: &str| -> Option<f64> {
        match u {
            "mm" => Some(0.001),
            "cm" => Some(0.01),
            "m" | "meter" | "meters" => Some(1.0),
            "km" | "kilometer" | "kilometers" => Some(1000.0),
            "in" | "inch" | "inches" => Some(0.0254),
            "ft" | "foot" | "feet" => Some(0.3048),
            "yd" | "yard" | "yards" => Some(0.9144),
            "mi" | "mile" | "miles" => Some(1609.344),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (length(&f), length(&t)) {
        return Ok(value * a / b);
    }

    let mass = |u: &str| -> Option<f64> {
        match u {
            "mg" => Some(0.000001),
            "g" | "gram" | "grams" => Some(0.001),
            "kg" | "kilogram" | "kilograms" => Some(1.0),
            "oz" | "ounce" | "ounces" => Some(0.028349523125),
            "lb" | "lbs" | "pound" | "pounds" => Some(0.45359237),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (mass(&f), mass(&t)) {
        return Ok(value * a / b);
    }

    let data = |u: &str| -> Option<f64> {
        match u {
            "b" | "byte" | "bytes" => Some(1.0),
            "kb" => Some(1024.0),
            "mb" => Some(1024.0 * 1024.0),
            "gb" => Some(1024.0 * 1024.0 * 1024.0),
            "tb" => Some(1024.0 * 1024.0 * 1024.0 * 1024.0),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (data(&f), data(&t)) {
        return Ok(value * a / b);
    }

    let time = |u: &str| -> Option<f64> {
        match u {
            "ms" => Some(0.001),
            "s" | "sec" | "second" | "seconds" => Some(1.0),
            "min" | "minute" | "minutes" => Some(60.0),
            "h" | "hr" | "hour" | "hours" => Some(3600.0),
            "d" | "day" | "days" => Some(86400.0),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (time(&f), time(&t)) {
        return Ok(value * a / b);
    }

    Err(format!(
        "Unsupported unit conversion from '{from}' to '{to}'"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_evaluator_handles_precedence_and_functions() {
        assert!((evaluate_math("2 + 3 * 4").unwrap() - 14.0).abs() < 1e-9);
        assert!((evaluate_math("(2 + 3) * 4").unwrap() - 20.0).abs() < 1e-9);
        assert!((evaluate_math("sqrt(81) + 2^3").unwrap() - 17.0).abs() < 1e-9);
    }

    #[test]
    fn unit_converter_handles_temperature_and_length() {
        assert!((convert_units(100.0, "c", "f").unwrap() - 212.0).abs() < 1e-9);
        assert!((convert_units(1.0, "km", "m").unwrap() - 1000.0).abs() < 1e-9);
    }
}
