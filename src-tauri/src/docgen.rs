//! Pure-Rust designer document generation for PDF, DOCX, PPTX, and XLSX.
//!
//! All four formats are generated locally with zero external runtime
//! dependencies (no Python, Pandoc, or LibreOffice required):
//! * `.pdf`  — PDF 1.4 with curated themes, optional full-bleed cover pages,
//!   KPI metric cards, callout boxes, zebra-striped tables, code blocks,
//!   running headers/footers, and automatic pagination.
//! * `.docx` — OOXML WordprocessingML package with themes, cover pages,
//!   KPI metric grids, callout boxes, styled tables, and rich inline markdown.
//! * `.pptx` — OOXML 16:9 PresentationML package with themes and multiple
//!   slide layouts (`cover`, `section`, `content`, `two_column`, `metrics`,
//!   `quote`) plus speaker notes.
//! * `.xlsx` — OOXML SpreadsheetML package with theme banners, frozen headers,
//!   auto-filters, zebra striping, currency/percent/integer number formats,
//!   total-row styling, formulas, shared strings, and auto column widths.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Supported output document formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentFormat {
    Pdf,
    Docx,
    Pptx,
    Xlsx,
}

impl DocumentFormat {
    pub fn from_str_or_path(format: Option<&str>, path: &Path) -> Result<Self, String> {
        let raw = format
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                path.extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
            })
            .ok_or_else(|| {
                "Could not determine document format. Use a .pdf, .docx, .pptx, or .xlsx file extension (or pass 'format').".to_string()
            })?;

        match raw.as_str() {
            "pdf" => Ok(Self::Pdf),
            "docx" | "doc" | "word" => Ok(Self::Docx),
            "pptx" | "ppt" | "powerpoint" | "slides" => Ok(Self::Pptx),
            "xlsx" | "xls" | "excel" | "spreadsheet" => Ok(Self::Xlsx),
            other => Err(format!(
                "Unsupported document format '{other}'. Supported formats: pdf, docx, pptx, xlsx."
            )),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Pptx => "pptx",
            Self::Xlsx => "xlsx",
        }
    }
}

/* ========================================================================== */
/* Designer Theme Palette                                                     */
/* ========================================================================== */

#[derive(Debug, Clone)]
struct ThemePalette {
    name: &'static str,
    primary: [u8; 3],  // Deep brand/header color
    accent: [u8; 3],   // Highlight/accent bars & badges
    surface: [u8; 3],  // Soft tinted card/zebra surface
    canvas: [u8; 3],   // Page / slide background
    ink: [u8; 3],      // Primary body text
    muted: [u8; 3],    // Secondary / caption text
    border: [u8; 3],   // Subtle hairline border
    dark_canvas: bool, // True for dark-mode themes
    serif: bool,       // Editorial serif font pairing
}

impl ThemePalette {
    fn resolve(theme: Option<&str>, accent_override: Option<&str>) -> Self {
        let mut palette = match theme
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
            .unwrap_or("modern")
        {
            "executive" | "corporate" | "navy" => Self {
                name: "executive",
                primary: [15, 41, 66],    // #0F2942
                accent: [197, 155, 39],   // #C59B27
                surface: [241, 245, 249], // #F1F5F9
                canvas: [255, 255, 255],
                ink: [15, 23, 42],
                muted: [71, 85, 105],
                border: [203, 213, 225],
                dark_canvas: false,
                serif: false,
            },
            "editorial" | "magazine" | "serif" => Self {
                name: "editorial",
                primary: [28, 25, 23],    // #1C1917
                accent: [180, 83, 9],     // #B45309
                surface: [250, 246, 240], // #FAF6F0
                canvas: [255, 254, 252],
                ink: [28, 25, 23],
                muted: [120, 113, 108],
                border: [214, 211, 209],
                dark_canvas: false,
                serif: true,
            },
            "dark" | "tech" | "obsidian" => Self {
                name: "dark",
                primary: [15, 23, 42],  // #0F172A
                accent: [56, 189, 248], // #38BDF8
                surface: [30, 41, 59],  // #1E293B
                canvas: [11, 17, 32],   // #0B1120
                ink: [241, 245, 249],   // #F1F5F9
                muted: [148, 163, 184], // #94A3B8
                border: [51, 65, 85],   // #334155
                dark_canvas: true,
                serif: false,
            },
            "forest" | "nature" | "emerald" => Self {
                name: "forest",
                primary: [6, 78, 59],     // #064E3B
                accent: [16, 185, 129],   // #10B981
                surface: [236, 253, 245], // #ECFDF5
                canvas: [255, 255, 255],
                ink: [17, 24, 39],
                muted: [75, 85, 99],
                border: [167, 243, 208],
                dark_canvas: false,
                serif: false,
            },
            "minimal" | "mono" | "clean" => Self {
                name: "minimal",
                primary: [17, 24, 39],    // #111827
                accent: [75, 85, 99],     // #4B5563
                surface: [249, 250, 251], // #F9FAFB
                canvas: [255, 255, 255],
                ink: [17, 24, 39],
                muted: [107, 114, 128],
                border: [229, 231, 235],
                dark_canvas: false,
                serif: false,
            },
            _ => Self {
                name: "modern",
                primary: [30, 27, 75],    // #1E1B4B
                accent: [99, 102, 241],   // #6366F1
                surface: [241, 245, 255], // #F1F5FF
                canvas: [255, 255, 255],
                ink: [15, 23, 42],
                muted: [100, 116, 139],
                border: [203, 213, 225],
                dark_canvas: false,
                serif: false,
            },
        };

        if let Some(hex) = accent_override.and_then(parse_hex_rgb) {
            palette.accent = hex;
        }
        palette
    }

    fn hex(rgb: [u8; 3]) -> String {
        format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
    }

    fn pdf_rgb(rgb: [u8; 3]) -> (f32, f32, f32) {
        (
            rgb[0] as f32 / 255.0,
            rgb[1] as f32 / 255.0,
            rgb[2] as f32 / 255.0,
        )
    }

    fn docx_font(&self) -> &'static str {
        if self.serif { "Georgia" } else { "Calibri" }
    }
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

/* ========================================================================== */
/* Public Input Specification                                                 */
/* ========================================================================== */

/// High-level input specification for generating a designer document.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DocumentSpec {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    /// Visual theme preset: `modern`, `executive`, `editorial`, `dark`, `forest`, `minimal`.
    pub theme: Option<String>,
    /// Optional hex brand accent override, e.g. `#2563EB`.
    pub accent_color: Option<String>,
    /// Optional cover page for PDF / DOCX reports & proposals.
    #[serde(default)]
    pub cover_page: bool,
    /// Optional paper size for PDF / DOCX: `letter` (default) or `a4`.
    pub page_size: Option<String>,
    /// Optional page orientation for PDF / DOCX: `portrait` (default) or `landscape`.
    pub orientation: Option<String>,
    /// Optional executive KPI / metric cards shown near the top of PDF / DOCX.
    #[serde(default)]
    pub metrics: Vec<MetricCard>,
    /// Markdown content (used for PDF/DOCX, and as fallback for PPTX/XLSX).
    pub content: Option<String>,
    /// Structured slides for PPTX (optional; falls back to parsing `content`).
    pub slides: Option<Vec<SlideSpec>>,
    /// Structured worksheets for XLSX (optional; falls back to parsing `content`).
    pub sheets: Option<Vec<SheetSpec>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MetricCard {
    pub label: String,
    pub value: String,
    pub delta: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SlideSpec {
    pub title: String,
    pub subtitle: Option<String>,
    /// Slide layout: `cover`, `section`, `content`, `two_column`, `metrics`, `quote`.
    pub layout: Option<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
    pub body: Option<String>,
    pub left_title: Option<String>,
    #[serde(default)]
    pub left_bullets: Vec<String>,
    pub left_body: Option<String>,
    pub right_title: Option<String>,
    #[serde(default)]
    pub right_bullets: Vec<String>,
    pub right_body: Option<String>,
    #[serde(default)]
    pub metrics: Vec<MetricCard>,
    pub quote: Option<String>,
    pub attribution: Option<String>,
    pub table: Option<TableSpec>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TableSpec {
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SheetSpec {
    pub name: String,
    /// Optional banner title merged above the header row.
    pub title: Option<String>,
    pub subtitle: Option<String>,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<Value>>,
}

/// Summary returned after generating a document.
#[derive(Debug, Clone)]
pub struct GeneratedDocument {
    pub bytes: Vec<u8>,
    pub format: DocumentFormat,
    pub summary: String,
}

/// Generate a document in memory from a `DocumentSpec`.
pub fn generate(format: DocumentFormat, spec: &DocumentSpec) -> Result<GeneratedDocument, String> {
    let palette = ThemePalette::resolve(spec.theme.as_deref(), spec.accent_color.as_deref());
    match format {
        DocumentFormat::Pdf => generate_pdf(spec, &palette),
        DocumentFormat::Docx => generate_docx(spec, &palette),
        DocumentFormat::Pptx => generate_pptx(spec, &palette),
        DocumentFormat::Xlsx => generate_xlsx(spec, &palette),
    }
}

/* ========================================================================== */
/* Markdown Block & Inline Parser                                             */
/* ========================================================================== */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Quote,
}

impl CalloutKind {
    fn label(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Important => "IMPORTANT",
            Self::Warning => "WARNING",
            Self::Quote => "",
        }
    }

    fn accent(self, palette: &ThemePalette) -> [u8; 3] {
        match self {
            Self::Note => [37, 99, 235],
            Self::Tip => [16, 185, 129],
            Self::Important => [124, 58, 237],
            Self::Warning => [217, 119, 6],
            Self::Quote => palette.accent,
        }
    }

    fn fill(self, palette: &ThemePalette) -> [u8; 3] {
        if palette.dark_canvas {
            return palette.surface;
        }
        match self {
            Self::Note => [239, 246, 255],
            Self::Tip => [236, 253, 245],
            Self::Important => [245, 243, 255],
            Self::Warning => [255, 251, 235],
            Self::Quote => palette.surface,
        }
    }
}

#[derive(Debug, Clone)]
enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    Callout {
        kind: CalloutKind,
        text: String,
    },
    BulletList(Vec<String>),
    NumberedList(Vec<String>),
    CodeBlock {
        code: String,
    },
    MathBlock(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    HorizontalRule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InlineRun {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
}

fn parse_markdown(input: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let trimmed = lines[i].trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Display math block: $$...$$ or \[...\]
        if let Some(rest) = trimmed.strip_prefix("$$") {
            if let Some(inline_math) = rest.strip_suffix("$$") {
                let expr = inline_math.trim();
                if !expr.is_empty() {
                    blocks.push(Block::MathBlock(expr.to_string()));
                }
                i += 1;
                continue;
            }
            let mut math_lines = Vec::new();
            if !rest.trim().is_empty() {
                math_lines.push(rest.trim());
            }
            i += 1;
            while i < lines.len() && !lines[i].trim().ends_with("$$") {
                math_lines.push(lines[i].trim());
                i += 1;
            }
            if i < lines.len() {
                let last = lines[i].trim().trim_end_matches("$$").trim();
                if !last.is_empty() {
                    math_lines.push(last);
                }
                i += 1;
            }
            let expr = math_lines.join(" ");
            if !expr.trim().is_empty() {
                blocks.push(Block::MathBlock(expr));
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("\\[") {
            if let Some(inline_math) = rest.strip_suffix("\\]") {
                let expr = inline_math.trim();
                if !expr.is_empty() {
                    blocks.push(Block::MathBlock(expr.to_string()));
                }
                i += 1;
                continue;
            }
            let mut math_lines = Vec::new();
            if !rest.trim().is_empty() {
                math_lines.push(rest.trim());
            }
            i += 1;
            while i < lines.len() && !lines[i].trim().ends_with("\\]") {
                math_lines.push(lines[i].trim());
                i += 1;
            }
            if i < lines.len() {
                let last = lines[i].trim().trim_end_matches("\\]").trim();
                if !last.is_empty() {
                    math_lines.push(last);
                }
                i += 1;
            }
            let expr = math_lines.join(" ");
            if !expr.trim().is_empty() {
                blocks.push(Block::MathBlock(expr));
            }
            continue;
        }

        // Fenced code block
        if trimmed.starts_with("```") {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(Block::CodeBlock {
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Horizontal rule
        if is_horizontal_rule(trimmed) {
            blocks.push(Block::HorizontalRule);
            i += 1;
            continue;
        }

        // Heading (#, ##, ###)
        if let Some((level, text)) = parse_heading_line(trimmed) {
            blocks.push(Block::Heading {
                level,
                text: text.to_string(),
            });
            i += 1;
            continue;
        }

        // Blockquote / Callout (> [!NOTE], > [!TIP], > [!WARNING], > text)
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let stripped = lines[i]
                    .trim()
                    .strip_prefix("> ")
                    .or_else(|| lines[i].trim().strip_prefix('>'))
                    .unwrap_or("")
                    .trim();
                quote_lines.push(stripped.to_string());
                i += 1;
            }
            let (kind, body) = parse_callout_lines(&quote_lines);
            if !body.is_empty() {
                blocks.push(Block::Callout { kind, text: body });
            }
            continue;
        }

        // Markdown pipe table
        if trimmed.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1].trim()) {
            let headers = split_pipe_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_line = lines[i].trim();
                if row_line.is_empty() || !row_line.contains('|') {
                    break;
                }
                rows.push(split_pipe_row(row_line));
                i += 1;
            }
            blocks.push(Block::Table { headers, rows });
            continue;
        }

        // Bullet list
        if parse_bullet_line(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = parse_bullet_line(lines[i].trim()) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(Block::BulletList(items));
            continue;
        }

        // Numbered list (must start at 1 so quantities like "500. mL" stay paragraphs)
        if let Some((num, _)) = parse_numbered_line(trimmed) {
            if num == 1 {
                let mut items = Vec::new();
                while i < lines.len() {
                    if let Some((_, item)) = parse_numbered_line(lines[i].trim()) {
                        items.push(item.to_string());
                        i += 1;
                    } else {
                        break;
                    }
                }
                blocks.push(Block::NumberedList(items));
                continue;
            }
        }

        // Paragraph
        let mut para = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty()
                || t.starts_with("```")
                || t.starts_with("$$")
                || t.starts_with("\\[")
                || t.starts_with('>')
                || is_horizontal_rule(t)
                || parse_heading_line(t).is_some()
                || parse_bullet_line(t).is_some()
                || matches!(parse_numbered_line(t), Some((1, _)))
                || (t.contains('|')
                    && i + 1 < lines.len()
                    && is_table_separator(lines[i + 1].trim()))
            {
                break;
            }
            para.push(t);
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(Block::Paragraph(para.join(" ")));
        }
    }
    blocks
}

fn parse_callout_lines(lines: &[String]) -> (CalloutKind, String) {
    let Some(first) = lines.first() else {
        return (CalloutKind::Quote, String::new());
    };
    let upper = first.trim().to_ascii_uppercase();
    let kind = if upper.starts_with("[!NOTE]") {
        Some((CalloutKind::Note, first.trim()[7..].trim()))
    } else if upper.starts_with("[!TIP]") {
        Some((CalloutKind::Tip, first.trim()[6..].trim()))
    } else if upper.starts_with("[!IMPORTANT]") {
        Some((CalloutKind::Important, first.trim()[12..].trim()))
    } else if upper.starts_with("[!WARNING]") || upper.starts_with("[!CAUTION]") {
        Some((CalloutKind::Warning, first.trim()[10..].trim()))
    } else {
        None
    };

    if let Some((k, rest)) = kind {
        let mut parts = Vec::new();
        if !rest.is_empty() {
            parts.push(rest.to_string());
        }
        for l in &lines[1..] {
            if !l.is_empty() {
                parts.push(l.clone());
            }
        }
        (k, parts.join(" "))
    } else {
        (
            CalloutKind::Quote,
            lines
                .iter()
                .filter(|l| !l.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    Some((hashes as u8, rest.trim()))
}

fn parse_bullet_line(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
        .map(str::trim)
}

fn parse_numbered_line(trimmed: &str) -> Option<(usize, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let num: usize = trimmed[..digits].parse().ok()?;
    let after = &trimmed[digits..];
    let text = after
        .strip_prefix(". ")
        .or_else(|| after.strip_prefix(") "))
        .map(str::trim)?;
    Some((num, text))
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('-') || !trimmed.contains('|') {
        return false;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_pipe_row(trimmed: &str) -> Vec<String> {
    let s = trimmed.trim().trim_start_matches('|').trim_end_matches('|');
    s.split('|').map(|cell| cell.trim().to_string()).collect()
}

fn parse_inline(text: &str) -> Vec<InlineRun> {
    let mut runs = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut buf = String::new();

    let flush_buf = |buf: &mut String, runs: &mut Vec<InlineRun>| {
        if !buf.is_empty() {
            runs.push(InlineRun::Text(std::mem::take(buf)));
        }
    };

    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                flush_buf(&mut buf, &mut runs);
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                runs.push(InlineRun::Code(code));
                i += end + 2;
                continue;
            }
        }
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_double_delim(&chars, i + 2, '*') {
                flush_buf(&mut buf, &mut runs);
                let inner: String = chars[i + 2..end].iter().collect();
                runs.push(InlineRun::Bold(inner));
                i = end + 2;
                continue;
            }
        }
        if chars[i] == '*' && (i + 1 < chars.len() && chars[i + 1] != ' ') {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '*') {
                if end > 0 {
                    flush_buf(&mut buf, &mut runs);
                    let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                    runs.push(InlineRun::Italic(inner));
                    i += end + 2;
                    continue;
                }
            }
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush_buf(&mut buf, &mut runs);
    if runs.is_empty() {
        runs.push(InlineRun::Text(String::new()));
    }
    runs
}

fn find_double_delim(chars: &[char], start: usize, delim: char) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == delim && chars[j + 1] == delim {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn strip_inline_markdown(text: &str) -> String {
    let mut out = String::new();
    for run in parse_inline(text) {
        match run {
            InlineRun::Text(s) | InlineRun::Bold(s) | InlineRun::Italic(s) | InlineRun::Code(s) => {
                out.push_str(&s);
            }
        }
    }
    out
}

/* ========================================================================== */
/* XML & ZIP Helpers                                                          */
/* ========================================================================== */

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn write_zip_entry(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    path: &str,
    content: &str,
) -> Result<(), String> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(path, options)
        .map_err(|e| format!("Failed to add ZIP entry '{path}': {e}"))?;
    zip.write_all(content.as_bytes())
        .map_err(|e| format!("Failed to write ZIP entry '{path}': {e}"))?;
    Ok(())
}

fn core_properties_xml(title: &str, author: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dc:title>{}</dc:title>
  <dc:creator>{}</dc:creator>
</cp:coreProperties>"#,
        xml_escape(title),
        xml_escape(author)
    )
}

/* ========================================================================== */
/* 1. Designer PDF Generator (Pure Rust PDF 1.4)                              */
/* ========================================================================== */

const PDF_MARGIN_X: f32 = 54.0;
const PDF_MARGIN_TOP: f32 = 60.0;
const PDF_MARGIN_BOTTOM: f32 = 54.0;

#[derive(Clone, Copy)]
enum PdfFont {
    Regular, // F1 Helvetica or Times-Roman
    Bold,    // F2 Helvetica-Bold or Times-Bold
    Italic,  // F3 Helvetica-Oblique or Times-Italic
    Mono,    // F4 Courier
}

impl PdfFont {
    fn tag(self) -> &'static str {
        match self {
            Self::Regular => "F1",
            Self::Bold => "F2",
            Self::Italic => "F3",
            Self::Mono => "F4",
        }
    }

    fn avg_char_width(self, size: f32) -> f32 {
        match self {
            Self::Mono => size * 0.60,
            Self::Bold => size * 0.54,
            Self::Regular | Self::Italic => size * 0.49,
        }
    }
}

struct PdfBuilder {
    page_w: f32,
    page_h: f32,
    pages: Vec<String>,
    current: String,
    y: f32,
    palette: ThemePalette,
    has_cover: bool,
}

impl PdfBuilder {
    fn new(page_w: f32, page_h: f32, palette: ThemePalette, has_cover: bool) -> Self {
        let mut builder = Self {
            page_w,
            page_h,
            pages: Vec::new(),
            current: String::new(),
            y: page_h - PDF_MARGIN_TOP,
            palette,
            has_cover,
        };
        builder.paint_page_canvas();
        builder
    }

    fn paint_page_canvas(&mut self) {
        if self.palette.canvas != [255, 255, 255] {
            let bg = ThemePalette::pdf_rgb(self.palette.canvas);
            self.draw_rect(0.0, 0.0, self.page_w, self.page_h, Some(bg), None);
        }
    }

    fn content_width(&self) -> f32 {
        self.page_w - 2.0 * PDF_MARGIN_X
    }

    fn ensure_space(&mut self, needed: f32) {
        if self.y - needed < PDF_MARGIN_BOTTOM {
            self.new_page();
        }
    }

    fn new_page(&mut self) {
        let finished = std::mem::take(&mut self.current);
        self.pages.push(finished);
        self.y = self.page_h - PDF_MARGIN_TOP;
        self.paint_page_canvas();
    }

    fn draw_text(
        &mut self,
        x: f32,
        y: f32,
        font: PdfFont,
        size: f32,
        rgb: (f32, f32, f32),
        text: &str,
    ) {
        let escaped = pdf_escape(text);
        self.current.push_str(&format!(
            "BT /{} {:.1} Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
            font.tag(),
            size,
            rgb.0,
            rgb.1,
            rgb.2,
            x,
            y,
            escaped
        ));
    }

    fn draw_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Option<(f32, f32, f32)>,
        stroke: Option<(f32, f32, f32)>,
    ) {
        self.current.push_str("q\n");
        if let Some((r, g, b)) = fill {
            self.current
                .push_str(&format!("{:.3} {:.3} {:.3} rg\n", r, g, b));
        }
        if let Some((r, g, b)) = stroke {
            self.current
                .push_str(&format!("0.5 w {:.3} {:.3} {:.3} RG\n", r, g, b));
        }
        let op = match (fill.is_some(), stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => "n",
        };
        self.current.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} re {}\nQ\n",
            x, y, w, h, op
        ));
    }

    fn draw_hline(&mut self, y: f32, rgb: (f32, f32, f32), width: f32) {
        self.current.push_str(&format!(
            "q {:.2} w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l S Q\n",
            width,
            rgb.0,
            rgb.1,
            rgb.2,
            PDF_MARGIN_X,
            y,
            self.page_w - PDF_MARGIN_X,
            y
        ));
    }

    fn render_cover_page(&mut self, title: &str, subtitle: &str, author: &str) {
        let primary = ThemePalette::pdf_rgb(self.palette.primary);
        let accent = ThemePalette::pdf_rgb(self.palette.accent);
        let white = (1.0, 1.0, 1.0);
        let soft_white = (0.82, 0.86, 0.92);

        // Full-bleed primary hero background + side accent pillar
        self.draw_rect(0.0, 0.0, self.page_w, self.page_h, Some(primary), None);
        self.draw_rect(0.0, 0.0, 18.0, self.page_h, Some(accent), None);
        // Decorative accent bar above title
        self.draw_rect(
            PDF_MARGIN_X,
            self.page_h * 0.63,
            72.0,
            5.0,
            Some(accent),
            None,
        );

        // Oversized cover title
        let title_size = 32.0;
        let max_chars = ((self.content_width() - 20.0) / PdfFont::Bold.avg_char_width(title_size))
            .floor()
            .max(14.0) as usize;
        let title_lines = wrap_text(title, max_chars);
        let mut cursor_y = self.page_h * 0.58;
        for line in &title_lines {
            self.draw_text(
                PDF_MARGIN_X,
                cursor_y,
                PdfFont::Bold,
                title_size,
                white,
                line,
            );
            cursor_y -= 40.0;
        }

        if !subtitle.is_empty() {
            cursor_y -= 6.0;
            let sub_max = ((self.content_width() - 20.0) / PdfFont::Italic.avg_char_width(15.0))
                .floor()
                .max(24.0) as usize;
            for line in wrap_text(subtitle, sub_max) {
                self.draw_text(
                    PDF_MARGIN_X,
                    cursor_y,
                    PdfFont::Italic,
                    15.0,
                    soft_white,
                    &line,
                );
                cursor_y -= 22.0;
            }
        }

        // Bottom metadata bar
        self.draw_rect(
            PDF_MARGIN_X,
            88.0,
            self.content_width(),
            1.0,
            Some(accent),
            None,
        );
        self.draw_text(
            PDF_MARGIN_X,
            64.0,
            PdfFont::Regular,
            10.5,
            soft_white,
            &format!("Prepared by {author}"),
        );

        self.new_page();
    }

    fn write_metrics_grid(&mut self, metrics: &[MetricCard]) {
        if metrics.is_empty() {
            return;
        }
        let cols = metrics.len().min(4);
        let gap = 10.0;
        let card_w = (self.content_width() - gap * (cols as f32 - 1.0)) / cols as f32;
        let card_h = 68.0;
        let surface = ThemePalette::pdf_rgb(self.palette.surface);
        let border = ThemePalette::pdf_rgb(self.palette.border);
        let accent = ThemePalette::pdf_rgb(self.palette.accent);
        let ink = ThemePalette::pdf_rgb(self.palette.ink);
        let muted = ThemePalette::pdf_rgb(self.palette.muted);

        for chunk in metrics.chunks(cols) {
            self.ensure_space(card_h + 14.0);
            let bottom = self.y - card_h;
            for (i, card) in chunk.iter().enumerate() {
                let x = PDF_MARGIN_X + i as f32 * (card_w + gap);
                self.draw_rect(x, bottom, card_w, card_h, Some(surface), Some(border));
                self.draw_rect(x, bottom + card_h - 3.0, card_w, 3.0, Some(accent), None);

                let max_lbl = ((card_w - 16.0) / PdfFont::Regular.avg_char_width(8.5))
                    .floor()
                    .max(8.0) as usize;
                let lbl: String = card.label.chars().take(max_lbl).collect();
                self.draw_text(
                    x + 9.0,
                    bottom + card_h - 19.0,
                    PdfFont::Bold,
                    8.5,
                    muted,
                    &lbl.to_ascii_uppercase(),
                );

                let max_val = ((card_w - 16.0) / PdfFont::Bold.avg_char_width(18.0))
                    .floor()
                    .max(6.0) as usize;
                let val: String = card.value.chars().take(max_val).collect();
                self.draw_text(x + 9.0, bottom + 24.0, PdfFont::Bold, 18.0, ink, &val);

                if let Some(delta) = card.delta.as_deref().filter(|s| !s.trim().is_empty()) {
                    let d: String = delta.chars().take(max_lbl).collect();
                    self.draw_text(x + 9.0, bottom + 9.0, PdfFont::Italic, 8.5, accent, &d);
                }
            }
            self.y = bottom - 12.0;
        }
    }

    fn write_callout(&mut self, kind: CalloutKind, text: &str) {
        let size = 10.0;
        let pad_x = 14.0;
        let pad_y = 9.0;
        let max_w = (self.content_width() - pad_x * 2.0 - 4.0).max(80.0);
        let default_italic = kind == CalloutKind::Quote;
        let nodes = crate::math_render::parse_rich_inline(text, false, default_italic);
        let lines = crate::math_render::wrap_rich_nodes(&nodes, size, max_w);
        let line_metrics: Vec<crate::math_render::MathMetrics> = lines
            .iter()
            .map(|l| crate::math_render::measure_nodes(l, size))
            .collect();
        let line_heights: Vec<f32> = line_metrics
            .iter()
            .map(|m| (m.ascent + m.descent + 4.0).max(14.5))
            .collect();
        let has_label = !kind.label().is_empty();
        let extra_h = if has_label { 15.0 } else { 0.0 };
        let body_h: f32 = line_heights.iter().sum();
        let box_h = body_h + 2.0 * pad_y + extra_h;

        self.ensure_space(box_h + 10.0);
        let bottom = self.y - box_h;
        let fill = ThemePalette::pdf_rgb(kind.fill(&self.palette));
        let accent = ThemePalette::pdf_rgb(kind.accent(&self.palette));
        let ink = ThemePalette::pdf_rgb(self.palette.ink);

        self.draw_rect(
            PDF_MARGIN_X,
            bottom,
            self.content_width(),
            box_h,
            Some(fill),
            None,
        );
        self.draw_rect(PDF_MARGIN_X, bottom, 4.0, box_h, Some(accent), None);

        let mut cursor_y = self.y - pad_y;
        if has_label {
            cursor_y -= 11.0;
            self.draw_text(
                PDF_MARGIN_X + pad_x,
                cursor_y,
                PdfFont::Bold,
                8.5,
                accent,
                kind.label(),
            );
            cursor_y -= 4.0;
        }
        for (line, (m, h)) in lines
            .iter()
            .zip(line_metrics.iter().zip(line_heights.iter()))
        {
            let baseline = cursor_y - m.ascent - 1.5;
            crate::math_render::draw_nodes_pdf(
                &mut self.current,
                PDF_MARGIN_X + pad_x,
                baseline,
                line,
                size,
                ink,
            );
            cursor_y -= *h;
        }
        self.y = bottom - 10.0;
    }

    fn write_math_block(&mut self, latex: &str) {
        let nodes = crate::math_render::parse_latex(latex);
        let mut size = 12.0f32;
        let pad_x = 18.0;
        let pad_y = 12.0;
        let max_w = (self.content_width() - 2.0 * pad_x).max(120.0);
        let mut m = crate::math_render::measure_nodes(&nodes, size);
        // Scale down gracefully if a very long display equation exceeds content width
        if m.width > max_w && m.width > 1.0 {
            size = (size * (max_w / m.width)).max(8.5);
            m = crate::math_render::measure_nodes(&nodes, size);
        }

        let box_h = (m.ascent + m.descent + 2.0 * pad_y).max(36.0);
        self.ensure_space(box_h + 10.0);
        let bottom = self.y - box_h;
        let fill = ThemePalette::pdf_rgb(self.palette.surface);
        let border = ThemePalette::pdf_rgb(self.palette.border);
        let accent = ThemePalette::pdf_rgb(self.palette.accent);
        let ink = ThemePalette::pdf_rgb(self.palette.ink);

        self.draw_rect(
            PDF_MARGIN_X,
            bottom,
            self.content_width(),
            box_h,
            Some(fill),
            Some(border),
        );
        self.draw_rect(PDF_MARGIN_X, bottom, 3.0, box_h, Some(accent), None);

        let eq_x = PDF_MARGIN_X + ((self.content_width() - m.width) / 2.0).max(pad_x);
        let baseline = bottom + (box_h - (m.ascent + m.descent)) / 2.0 + m.descent;
        crate::math_render::draw_nodes_pdf(&mut self.current, eq_x, baseline, &nodes, size, ink);
        self.y = bottom - 10.0;
    }

    fn write_wrapped(
        &mut self,
        text: &str,
        font: PdfFont,
        size: f32,
        leading: f32,
        indent: f32,
        rgb: (f32, f32, f32),
        prefix: Option<&str>,
    ) {
        let max_w = (self.content_width() - indent).max(80.0);
        let default_bold = matches!(font, PdfFont::Bold);
        let default_italic = matches!(font, PdfFont::Italic);
        let nodes = crate::math_render::parse_rich_inline(text, default_bold, default_italic);
        let wrapped = crate::math_render::wrap_rich_nodes(&nodes, size, max_w);

        for (idx, line) in wrapped.iter().enumerate() {
            let m = crate::math_render::measure_nodes(line, size);
            let line_h = (m.ascent + m.descent + 3.5).max(leading);
            self.ensure_space(line_h);
            let baseline = self.y - m.ascent - 1.5;
            if idx == 0 {
                if let Some(p) = prefix {
                    self.draw_text(
                        PDF_MARGIN_X + (indent - 14.0).max(0.0),
                        baseline,
                        PdfFont::Bold,
                        size,
                        ThemePalette::pdf_rgb(self.palette.accent),
                        p,
                    );
                }
            }
            crate::math_render::draw_nodes_pdf(
                &mut self.current,
                PDF_MARGIN_X + indent,
                baseline,
                line,
                size,
                rgb,
            );
            self.y -= line_h;
        }
    }

    fn write_code_block(&mut self, code: &str) {
        let size = 9.0;
        let leading = 12.5;
        let pad = 9.0;
        let max_chars = ((self.content_width() - 2.0 * pad) / PdfFont::Mono.avg_char_width(size))
            .floor()
            .max(20.0) as usize;

        let mut code_lines = Vec::new();
        for raw_line in code.lines() {
            if raw_line.is_empty() {
                code_lines.push(String::new());
            } else {
                for chunk in wrap_hard(raw_line, max_chars) {
                    code_lines.push(chunk);
                }
            }
        }
        if code_lines.is_empty() {
            code_lines.push(String::new());
        }

        let fill = ThemePalette::pdf_rgb(self.palette.surface);
        let border = ThemePalette::pdf_rgb(self.palette.border);
        let ink = ThemePalette::pdf_rgb(self.palette.ink);

        let block_h = code_lines.len() as f32 * leading + 2.0 * pad;
        if block_h <= self.page_h - PDF_MARGIN_TOP - PDF_MARGIN_BOTTOM {
            self.ensure_space(block_h + 6.0);
            let box_bottom = self.y - block_h;
            self.draw_rect(
                PDF_MARGIN_X,
                box_bottom,
                self.content_width(),
                block_h,
                Some(fill),
                Some(border),
            );
            let mut cursor_y = self.y - pad;
            for line in &code_lines {
                cursor_y -= leading;
                self.draw_text(
                    PDF_MARGIN_X + pad,
                    cursor_y + 2.5,
                    PdfFont::Mono,
                    size,
                    ink,
                    line,
                );
            }
            self.y = box_bottom - 10.0;
        } else {
            for line in &code_lines {
                self.ensure_space(leading + 2.0);
                self.y -= leading;
                self.draw_rect(
                    PDF_MARGIN_X,
                    self.y - 2.5,
                    self.content_width(),
                    leading,
                    Some(fill),
                    None,
                );
                self.draw_text(PDF_MARGIN_X + pad, self.y, PdfFont::Mono, size, ink, line);
            }
            self.y -= 10.0;
        }
    }

    fn write_table(&mut self, headers: &[String], rows: &[Vec<String>]) {
        let col_count = headers
            .len()
            .max(rows.iter().map(Vec::len).max().unwrap_or(0));
        if col_count == 0 {
            return;
        }
        let col_w = self.content_width() / col_count as f32;
        let font_size = if col_count > 5 { 8.5 } else { 9.5 };
        let min_leading = font_size + 4.0;
        let pad_x = 6.0;
        let pad_y = 5.0;
        let cell_max_w = (col_w - 2.0 * pad_x).max(30.0);

        let primary = ThemePalette::pdf_rgb(self.palette.primary);
        let surface = ThemePalette::pdf_rgb(self.palette.surface);
        let border = ThemePalette::pdf_rgb(self.palette.border);
        let ink = ThemePalette::pdf_rgb(self.palette.ink);
        let white = (1.0, 1.0, 1.0);

        let mut render_row = |cells: &[String], is_header: bool, zebra: bool| {
            let wrapped_cols: Vec<Vec<Vec<crate::math_render::MathNode>>> = (0..col_count)
                .map(|c| {
                    let raw = cells.get(c).map(String::as_str).unwrap_or("");
                    let nodes = crate::math_render::parse_rich_inline(raw, is_header, false);
                    crate::math_render::wrap_rich_nodes(&nodes, font_size, cell_max_w)
                })
                .collect();

            let col_heights: Vec<f32> = wrapped_cols
                .iter()
                .map(|lines| {
                    lines
                        .iter()
                        .map(|l| {
                            let m = crate::math_render::measure_nodes(l, font_size);
                            (m.ascent + m.descent + 3.5).max(min_leading)
                        })
                        .sum()
                })
                .collect();
            let content_h = col_heights.into_iter().fold(min_leading, f32::max);
            let row_h = content_h + 2.0 * pad_y;
            self.ensure_space(row_h + 2.0);

            let row_bottom = self.y - row_h;
            let fill = if is_header {
                Some(primary)
            } else if zebra {
                Some(surface)
            } else {
                None
            };
            let text_rgb = if is_header { white } else { ink };

            for c in 0..col_count {
                let x = PDF_MARGIN_X + c as f32 * col_w;
                self.draw_rect(x, row_bottom, col_w, row_h, fill, Some(border));
                let mut cursor_y = self.y - pad_y;
                for line in &wrapped_cols[c] {
                    let m = crate::math_render::measure_nodes(line, font_size);
                    let lh = (m.ascent + m.descent + 3.5).max(min_leading);
                    let baseline = cursor_y - m.ascent - 1.0;
                    crate::math_render::draw_nodes_pdf(
                        &mut self.current,
                        x + pad_x,
                        baseline,
                        line,
                        font_size,
                        text_rgb,
                    );
                    cursor_y -= lh;
                }
            }
            self.y = row_bottom;
        };

        if !headers.is_empty() {
            render_row(headers, true, false);
        }
        for (idx, row) in rows.iter().enumerate() {
            render_row(row, false, idx % 2 == 1);
        }
        self.y -= 12.0;
    }

    fn finish(mut self, title: &str, author: &str) -> (Vec<u8>, usize) {
        if !self.current.is_empty() || self.pages.is_empty() {
            let last = std::mem::take(&mut self.current);
            self.pages.push(last);
        }
        let page_count = self.pages.len();
        let muted = ThemePalette::pdf_rgb(self.palette.muted);
        let border = ThemePalette::pdf_rgb(self.palette.border);

        for (idx, stream) in self.pages.iter_mut().enumerate() {
            if self.has_cover && idx == 0 {
                continue;
            }
            // Running header on content pages
            if !title.is_empty() && (idx > 0 || self.has_cover) {
                stream.push_str(&format!(
                    "BT /F1 8.0 Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
                    muted.0,
                    muted.1,
                    muted.2,
                    PDF_MARGIN_X,
                    self.page_h - 32.0,
                    pdf_escape(title)
                ));
                stream.push_str(&format!(
                    "q 0.4 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l S Q\n",
                    border.0,
                    border.1,
                    border.2,
                    PDF_MARGIN_X,
                    self.page_h - 38.0,
                    self.page_w - PDF_MARGIN_X,
                    self.page_h - 38.0
                ));
            }
            let footer = format!("{author}  •  Page {} of {}", idx + 1, page_count);
            let approx_w = footer.len() as f32 * PdfFont::Regular.avg_char_width(8.5);
            let fx = (self.page_w - approx_w) / 2.0;
            stream.push_str(&format!(
                "BT /F1 8.5 Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} 28.00 Tm ({}) Tj ET\n",
                muted.0,
                muted.1,
                muted.2,
                fx,
                pdf_escape(&footer)
            ));
        }

        let (f1, f2, f3) = if self.palette.serif {
            ("Times-Roman", "Times-Bold", "Times-Italic")
        } else {
            ("Helvetica", "Helvetica-Bold", "Helvetica-Oblique")
        };

        let mut objects: Vec<Vec<u8>> = Vec::new();
        // 1: Catalog, 2: Pages, 3..7: Fonts (F1..F5 incl. /Symbol), 8: Info
        // Per page i: content_obj = 9 + 2*i, page_obj = 10 + 2*i
        let page_obj_ids: Vec<usize> = (0..page_count).map(|i| 10 + 2 * i).collect();
        let kids_str = page_obj_ids
            .iter()
            .map(|id| format!("{id} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");

        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        objects.push(
            format!("<< /Type /Pages /Kids [ {kids_str} ] /Count {page_count} >>").into_bytes(),
        );
        objects.push(
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f1} /Encoding /WinAnsiEncoding >>")
                .into_bytes(),
        );
        objects.push(
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f2} /Encoding /WinAnsiEncoding >>")
                .into_bytes(),
        );
        objects.push(
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f3} /Encoding /WinAnsiEncoding >>")
                .into_bytes(),
        );
        objects.push(
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        );
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>".to_vec());
        objects.push(
            format!(
                "<< /Title ({}) /Author ({}) /Creator (ORBIT) >>",
                pdf_escape(title),
                pdf_escape(author)
            )
            .into_bytes(),
        );

        for (i, stream) in self.pages.iter().enumerate() {
            let content_id = 9 + 2 * i;
            let bytes = stream.as_bytes();
            let mut content_obj = format!("<< /Length {} >>\nstream\n", bytes.len()).into_bytes();
            content_obj.extend_from_slice(bytes);
            content_obj.extend_from_slice(b"endstream");
            objects.push(content_obj);

            let page_obj = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.0} {:.0}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R /F5 7 0 R >> >> /Contents {} 0 R >>",
                self.page_w, self.page_h, content_id
            );
            objects.push(page_obj.into_bytes());
        }

        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for (idx, obj) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", idx + 1).as_bytes());
            pdf.extend_from_slice(obj);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in &offsets {
            pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Info 8 0 R >>\nstartxref\n{}\n%%EOF\n",
                objects.len() + 1,
                xref_offset
            )
            .as_bytes(),
        );

        (pdf, page_count)
    }
}

fn pdf_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\t' => out.push_str("    "),
            '\n' | '\r' => out.push(' '),
            '•' => out.push_str("\\225"),
            '–' => out.push_str("\\226"),
            '—' => out.push_str("\\227"),
            '‘' | '’' => out.push('\''),
            '“' | '”' => out.push('"'),
            '…' => out.push_str("..."),
            '→' => out.push_str("->"),
            '←' => out.push_str("<-"),
            '×' => out.push('x'),
            '÷' => out.push('/'),
            '≤' => out.push_str("<="),
            '≥' => out.push_str(">="),
            '≠' => out.push_str("!="),
            c if (c as u32) >= 0x20 && (c as u32) <= 0x7E => out.push(c),
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            _ => out.push('?'),
        }
    }
    out
}

fn wrap_text(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            if word.chars().count() > max_chars {
                for chunk in wrap_hard(word, max_chars) {
                    lines.push(chunk);
                }
            } else {
                current.push_str(word);
            }
        } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            if word.chars().count() > max_chars {
                for chunk in wrap_hard(word, max_chars) {
                    lines.push(chunk);
                }
            } else {
                current.push_str(word);
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn wrap_hard(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(max_chars)
        .map(|chunk| chunk.iter().collect())
        .collect()
}

fn resolve_page_dimensions_pt(spec: &DocumentSpec) -> (f32, f32) {
    let (w, h) = match spec
        .page_size
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("a4") => (595.0, 842.0),
        _ => (612.0, 792.0), // US Letter
    };
    if spec
        .orientation
        .as_deref()
        .is_some_and(|o| o.eq_ignore_ascii_case("landscape"))
    {
        (h, w)
    } else {
        (w, h)
    }
}

fn generate_pdf(spec: &DocumentSpec, palette: &ThemePalette) -> Result<GeneratedDocument, String> {
    let (page_w, page_h) = resolve_page_dimensions_pt(spec);
    let title = spec.title.as_deref().unwrap_or("").trim();
    let subtitle = spec.subtitle.as_deref().unwrap_or("").trim();
    let author = spec.author.as_deref().unwrap_or("ORBIT");
    let use_cover = spec.cover_page && !title.is_empty();

    let mut pdf = PdfBuilder::new(page_w, page_h, palette.clone(), use_cover);
    let ink = ThemePalette::pdf_rgb(palette.ink);
    let muted = ThemePalette::pdf_rgb(palette.muted);
    let primary_text = if palette.dark_canvas {
        (1.0, 1.0, 1.0)
    } else {
        ThemePalette::pdf_rgb(palette.primary)
    };
    let accent = ThemePalette::pdf_rgb(palette.accent);
    let border = ThemePalette::pdf_rgb(palette.border);

    if use_cover {
        pdf.render_cover_page(title, subtitle, author);
    } else if !title.is_empty() {
        // Designer header accent bar
        pdf.draw_rect(PDF_MARGIN_X, pdf.y + 4.0, 46.0, 3.5, Some(accent), None);
        pdf.y -= 4.0;
        pdf.write_wrapped(title, PdfFont::Bold, 21.0, 26.0, 0.0, primary_text, None);
        if !subtitle.is_empty() {
            pdf.y -= 2.0;
            pdf.write_wrapped(subtitle, PdfFont::Italic, 11.0, 15.0, 0.0, muted, None);
        }
        pdf.y -= 8.0;
        pdf.draw_hline(pdf.y, border, 1.0);
        pdf.y -= 14.0;
    }

    if !spec.metrics.is_empty() {
        pdf.write_metrics_grid(&spec.metrics);
    }

    let blocks = parse_markdown(spec.content.as_deref().unwrap_or(""));
    for block in &blocks {
        match block {
            Block::Heading { level, text } => {
                let (size, leading) = match level {
                    1 => (15.5, 20.5),
                    2 => (13.0, 17.5),
                    _ => (11.5, 15.5),
                };
                // Keep headings attached to the content/table that follows them
                pdf.ensure_space(leading + 64.0);
                pdf.y -= 7.0;
                pdf.write_wrapped(text, PdfFont::Bold, size, leading, 0.0, primary_text, None);
                if *level == 1 {
                    pdf.y -= 3.0;
                    pdf.draw_hline(pdf.y, accent, 1.0);
                }
                pdf.y -= 5.0;
            }
            Block::Paragraph(text) => {
                pdf.write_wrapped(text, PdfFont::Regular, 10.5, 15.0, 0.0, ink, None);
                pdf.y -= 7.0;
            }
            Block::Callout { kind, text } => {
                pdf.write_callout(*kind, text);
            }
            Block::BulletList(items) => {
                for item in items {
                    pdf.write_wrapped(item, PdfFont::Regular, 10.5, 15.0, 16.0, ink, Some("•"));
                    pdf.y -= 2.5;
                }
                pdf.y -= 5.0;
            }
            Block::NumberedList(items) => {
                for (idx, item) in items.iter().enumerate() {
                    let prefix = format!("{}.", idx + 1);
                    pdf.write_wrapped(item, PdfFont::Regular, 10.5, 15.0, 20.0, ink, Some(&prefix));
                    pdf.y -= 2.5;
                }
                pdf.y -= 5.0;
            }
            Block::CodeBlock { code } => {
                pdf.write_code_block(code);
            }
            Block::MathBlock(latex) => {
                pdf.write_math_block(latex);
            }
            Block::Table { headers, rows } => {
                pdf.write_table(headers, rows);
            }
            Block::HorizontalRule => {
                pdf.y -= 6.0;
                pdf.draw_hline(pdf.y, border, 0.75);
                pdf.y -= 10.0;
            }
        }
    }

    let (bytes, pages) = pdf.finish(title, author);
    Ok(GeneratedDocument {
        summary: format!(
            "Generated {} PDF ({pages} {}, {} bytes)",
            palette.name,
            if pages == 1 { "page" } else { "pages" },
            bytes.len()
        ),
        bytes,
        format: DocumentFormat::Pdf,
    })
}

/* ========================================================================== */
/* 2. Designer DOCX Generator (OOXML WordprocessingML)                        */
/* ========================================================================== */

fn generate_docx(spec: &DocumentSpec, palette: &ThemePalette) -> Result<GeneratedDocument, String> {
    let title = spec.title.as_deref().unwrap_or("").trim();
    let subtitle = spec.subtitle.as_deref().unwrap_or("").trim();
    let author = spec.author.as_deref().unwrap_or("ORBIT");
    let blocks = parse_markdown(spec.content.as_deref().unwrap_or(""));

    let primary_hex = ThemePalette::hex(palette.primary);
    let accent_hex = ThemePalette::hex(palette.accent);
    let surface_hex = ThemePalette::hex(palette.surface);
    let border_hex = ThemePalette::hex(palette.border);
    let ink_hex = if palette.dark_canvas {
        "0F172A".to_string()
    } else {
        ThemePalette::hex(palette.ink)
    };
    let muted_hex = ThemePalette::hex(palette.muted);
    let font_name = palette.docx_font();

    let mut body_xml = String::new();
    let mut block_count = 0usize;

    if spec.cover_page && !title.is_empty() {
        // Designer cover block (accent banner table + page break)
        body_xml.push_str(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="none"/><w:left w:val="single" w:sz="36" w:color="{accent_hex}"/><w:bottom w:val="none"/><w:right w:val="none"/></w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{primary_hex}"/><w:tcMar><w:top w:w="1440" w:type="dxa"/><w:left w:w="720" w:type="dxa"/><w:bottom w:w="1440" w:type="dxa"/><w:right w:w="720" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:pPr><w:spacing w:after="200"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="56"/><w:color w:val="FFFFFF"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>{}<w:p><w:pPr><w:spacing w:before="600"/></w:pPr><w:r><w:rPr><w:sz w:val="20"/><w:color w:val="CBD5E1"/></w:rPr><w:t xml:space="preserve">Prepared by {}</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
            xml_escape(title),
            if subtitle.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<w:p><w:pPr><w:spacing w:after="200"/></w:pPr><w:r><w:rPr><w:i/><w:sz w:val="28"/><w:color w:val="E2E8F0"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                    xml_escape(subtitle)
                )
            },
            xml_escape(author)
        ));
        block_count += 1;
    } else {
        if !title.is_empty() {
            body_xml.push_str(&format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Title"/><w:pBdr><w:bottom w:val="single" w:sz="12" w:space="6" w:color="{accent_hex}"/></w:pBdr></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                xml_escape(title)
            ));
            block_count += 1;
        }
        if !subtitle.is_empty() {
            body_xml.push_str(&format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Subtitle"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                xml_escape(subtitle)
            ));
            block_count += 1;
        }
    }

    if !spec.metrics.is_empty() {
        body_xml.push_str(&docx_metrics_xml(&spec.metrics, palette));
        block_count += 1;
    }

    for block in &blocks {
        block_count += 1;
        match block {
            Block::Heading { level, text } => {
                let style = match level {
                    1 => "Heading1",
                    2 => "Heading2",
                    _ => "Heading3",
                };
                body_xml.push_str(&format!(
                    r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{}</w:p>"#,
                    docx_inline_runs(text)
                ));
            }
            Block::Paragraph(text) => {
                body_xml.push_str(&format!(
                    r#"<w:p><w:pPr><w:spacing w:after="140"/></w:pPr>{}</w:p>"#,
                    docx_inline_runs(text)
                ));
            }
            Block::Callout { kind, text } => {
                let callout_accent = ThemePalette::hex(kind.accent(palette));
                let callout_fill = ThemePalette::hex(kind.fill(palette));
                let label_xml = if kind.label().is_empty() {
                    String::new()
                } else {
                    format!(
                        r#"<w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="18"/><w:color w:val="{callout_accent}"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                        kind.label()
                    )
                };
                body_xml.push_str(&format!(
                    r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="none"/><w:left w:val="single" w:sz="24" w:color="{callout_accent}"/><w:bottom w:val="none"/><w:right w:val="none"/></w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{callout_fill}"/><w:tcMar><w:top w:w="140" w:type="dxa"/><w:left w:w="220" w:type="dxa"/><w:bottom w:w="140" w:type="dxa"/><w:right w:w="180" w:type="dxa"/></w:tcMar></w:tcPr>{label_xml}<w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:spacing w:after="100"/></w:pPr></w:p>"#,
                    docx_inline_runs(text)
                ));
            }
            Block::BulletList(items) => {
                for item in items {
                    body_xml.push_str(&format!(
                        r#"<w:p><w:pPr><w:ind w:left="480" w:hanging="240"/><w:spacing w:after="80"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="{accent_hex}"/></w:rPr><w:t xml:space="preserve">• </w:t></w:r>{}</w:p>"#,
                        docx_inline_runs(item)
                    ));
                }
            }
            Block::NumberedList(items) => {
                for (idx, item) in items.iter().enumerate() {
                    body_xml.push_str(&format!(
                        r#"<w:p><w:pPr><w:ind w:left="480" w:hanging="240"/><w:spacing w:after="80"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="{accent_hex}"/></w:rPr><w:t xml:space="preserve">{}. </w:t></w:r>{}</w:p>"#,
                        idx + 1,
                        docx_inline_runs(item)
                    ));
                }
            }
            Block::CodeBlock { code } => {
                for line in code.lines() {
                    body_xml.push_str(&format!(
                        r#"<w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="{surface_hex}"/><w:spacing w:before="20" w:after="20"/><w:ind w:left="200"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="19"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                        xml_escape(line)
                    ));
                }
                body_xml.push_str(r#"<w:p><w:pPr><w:spacing w:after="100"/></w:pPr></w:p>"#);
            }
            Block::MathBlock(latex) => {
                let nodes = crate::math_render::parse_latex(latex);
                let runs = crate::math_render::nodes_to_docx_runs(&nodes, xml_escape);
                body_xml.push_str(&format!(
                    r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="{border_hex}"/><w:left w:val="single" w:sz="18" w:color="{accent_hex}"/><w:bottom w:val="single" w:sz="4" w:color="{border_hex}"/><w:right w:val="single" w:sz="4" w:color="{border_hex}"/></w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{surface_hex}"/><w:tcMar><w:top w:w="140" w:type="dxa"/><w:left w:w="220" w:type="dxa"/><w:bottom w:w="140" w:type="dxa"/><w:right w:w="220" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr>{runs}</w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:spacing w:after="120"/></w:pPr></w:p>"#
                ));
            }
            Block::Table { headers, rows } => {
                body_xml.push_str(&docx_table_xml(headers, rows, palette));
            }
            Block::HorizontalRule => {
                body_xml.push_str(&format!(
                    r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="{border_hex}"/></w:pBdr><w:spacing w:after="160"/></w:pPr></w:p>"#
                ));
            }
        }
    }

    let (pg_w, pg_h) = match spec
        .page_size
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("a4") => (11906, 16838),
        _ => (12240, 15840),
    };
    let (pg_w, pg_h, orient_attr) = if spec
        .orientation
        .as_deref()
        .is_some_and(|o| o.eq_ignore_ascii_case("landscape"))
    {
        (pg_h, pg_w, r#" w:orient="landscape""#)
    } else {
        (pg_w, pg_h, "")
    };

    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    {body_xml}
    <w:sectPr>
      <w:pgSz w:w="{pg_w}" w:h="{pg_h}"{orient_attr}/>
      <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>
    </w:sectPr>
  </w:body>
</w:document>"#
    );

    let styles_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="{font_name}" w:hAnsi="{font_name}"/>
        <w:sz w:val="22"/>
        <w:color w:val="{ink_hex}"/>
      </w:rPr>
    </w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:styleId="Title">
    <w:name w:val="Title"/>
    <w:pPr><w:spacing w:after="120"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="46"/><w:color w:val="{primary_hex}"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Subtitle">
    <w:name w:val="Subtitle"/>
    <w:pPr><w:spacing w:after="240"/></w:pPr>
    <w:rPr><w:i/><w:sz w:val="24"/><w:color w:val="{muted_hex}"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:pPr><w:spacing w:before="280" w:after="120"/><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="4" w:color="{accent_hex}"/></w:pBdr></w:pPr>
    <w:rPr><w:b/><w:sz w:val="32"/><w:color w:val="{primary_hex}"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:pPr><w:spacing w:before="220" w:after="100"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="26"/><w:color w:val="{primary_hex}"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading3">
    <w:name w:val="heading 3"/>
    <w:pPr><w:spacing w:before="180" w:after="80"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="23"/><w:color w:val="{accent_hex}"/></w:rPr>
  </w:style>
</w:styles>"#
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    write_zip_entry(&mut zip, "[Content_Types].xml", content_types)?;
    write_zip_entry(&mut zip, "_rels/.rels", rels)?;
    write_zip_entry(
        &mut zip,
        "docProps/core.xml",
        &core_properties_xml(title, author),
    )?;
    write_zip_entry(&mut zip, "word/_rels/document.xml.rels", doc_rels)?;
    write_zip_entry(&mut zip, "word/styles.xml", &styles_xml)?;
    write_zip_entry(&mut zip, "word/document.xml", &document_xml)?;
    let bytes = zip
        .finish()
        .map_err(|e| format!("Failed to finalize DOCX archive: {e}"))?
        .into_inner();

    Ok(GeneratedDocument {
        summary: format!(
            "Generated {} Word document ({block_count} blocks, {} bytes)",
            palette.name,
            bytes.len()
        ),
        bytes,
        format: DocumentFormat::Docx,
    })
}

fn docx_metrics_xml(metrics: &[MetricCard], palette: &ThemePalette) -> String {
    let cols = metrics.len().min(4);
    if cols == 0 {
        return String::new();
    }
    let col_w = 9360 / cols;
    let accent_hex = ThemePalette::hex(palette.accent);
    let surface_hex = if palette.dark_canvas {
        "F1F5F9".to_string()
    } else {
        ThemePalette::hex(palette.surface)
    };
    let primary_hex = ThemePalette::hex(palette.primary);
    let muted_hex = ThemePalette::hex(palette.muted);

    let mut xml = String::new();
    for chunk in metrics.chunks(cols) {
        xml.push_str(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="18" w:color="{accent_hex}"/><w:left w:val="single" w:sz="4" w:color="FFFFFF"/><w:bottom w:val="single" w:sz="4" w:color="CBD5E1"/><w:right w:val="single" w:sz="4" w:color="FFFFFF"/><w:insideV w:val="single" w:sz="16" w:color="FFFFFF"/></w:tblBorders></w:tblPr><w:tr>"#
        ));
        for card in chunk {
            let delta_xml = card
                .delta
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|d| {
                    format!(
                        r#"<w:p><w:r><w:rPr><w:i/><w:sz w:val="17"/><w:color w:val="{accent_hex}"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                        xml_escape(d)
                    )
                })
                .unwrap_or_default();
            xml.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{col_w}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{surface_hex}"/><w:tcMar><w:top w:w="140" w:type="dxa"/><w:left w:w="160" w:type="dxa"/><w:bottom w:w="140" w:type="dxa"/><w:right w:w="160" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="16"/><w:color w:val="{muted_hex}"/></w:rPr><w:t>{}</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="36"/><w:color w:val="{primary_hex}"/></w:rPr><w:t>{}</w:t></w:r></w:p>{delta_xml}</w:tc>"#,
                xml_escape(&card.label.to_ascii_uppercase()),
                xml_escape(&card.value)
            ));
        }
        xml.push_str(r#"</w:tr></w:tbl><w:p><w:pPr><w:spacing w:after="120"/></w:pPr></w:p>"#);
    }
    xml
}

fn docx_inline_runs(text: &str) -> String {
    let nodes = crate::math_render::parse_rich_inline(text, false, false);
    crate::math_render::nodes_to_docx_runs(&nodes, xml_escape)
}

fn docx_table_xml(headers: &[String], rows: &[Vec<String>], palette: &ThemePalette) -> String {
    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        return String::new();
    }
    let col_w = 9360 / col_count;
    let primary_hex = ThemePalette::hex(palette.primary);
    let surface_hex = if palette.dark_canvas {
        "F8FAFC".to_string()
    } else {
        ThemePalette::hex(palette.surface)
    };
    let border_hex = ThemePalette::hex(palette.border);

    let mut xml = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="{border_hex}"/><w:left w:val="single" w:sz="4" w:color="{border_hex}"/><w:bottom w:val="single" w:sz="4" w:color="{border_hex}"/><w:right w:val="single" w:sz="4" w:color="{border_hex}"/><w:insideH w:val="single" w:sz="4" w:color="{border_hex}"/><w:insideV w:val="single" w:sz="4" w:color="{border_hex}"/></w:tblBorders></w:tblPr>"#
    );

    if !headers.is_empty() {
        xml.push_str("<w:tr>");
        for c in 0..col_count {
            let text = headers.get(c).map(String::as_str).unwrap_or("");
            xml.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{col_w}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{primary_hex}"/><w:tcMar><w:top w:w="100" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:bottom w:w="100" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:r><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p></w:tc>"#,
                xml_escape(&strip_inline_markdown(text))
            ));
        }
        xml.push_str("</w:tr>");
    }

    for (idx, row) in rows.iter().enumerate() {
        let shd = if idx % 2 == 1 {
            format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{surface_hex}"/>"#)
        } else {
            String::new()
        };
        xml.push_str("<w:tr>");
        for c in 0..col_count {
            let text = row.get(c).map(String::as_str).unwrap_or("");
            xml.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{col_w}" w:type="dxa"/>{shd}<w:tcMar><w:top w:w="80" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tcMar></w:tcPr><w:p>{}</w:p></w:tc>"#,
                docx_inline_runs(text)
            ));
        }
        xml.push_str("</w:tr>");
    }

    xml.push_str("</w:tbl><w:p><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:p>");
    xml
}

/* ========================================================================== */
/* 3. Designer PPTX Generator (OOXML 16:9 PresentationML)                     */
/* ========================================================================== */

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlideLayoutKind {
    Cover,
    Section,
    TwoColumn,
    Metrics,
    Quote,
    Content,
}

fn infer_slide_layout(slide: &SlideSpec, idx: usize) -> SlideLayoutKind {
    if let Some(raw) = slide.layout.as_deref() {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cover" | "title" | "hero" => return SlideLayoutKind::Cover,
            "section" | "divider" => return SlideLayoutKind::Section,
            "two_column" | "two-column" | "columns" | "comparison" | "split" => {
                return SlideLayoutKind::TwoColumn;
            }
            "metrics" | "kpi" | "stats" => return SlideLayoutKind::Metrics,
            "quote" | "callout" => return SlideLayoutKind::Quote,
            "content" | "bullets" | "table" => return SlideLayoutKind::Content,
            _ => {}
        }
    }

    if !slide.metrics.is_empty() {
        return SlideLayoutKind::Metrics;
    }
    if slide.quote.as_deref().is_some_and(|q| !q.trim().is_empty()) {
        return SlideLayoutKind::Quote;
    }
    if !slide.left_bullets.is_empty()
        || !slide.right_bullets.is_empty()
        || slide.left_body.is_some()
        || slide.right_body.is_some()
    {
        return SlideLayoutKind::TwoColumn;
    }
    let has_body = !slide.bullets.is_empty()
        || slide.body.as_deref().is_some_and(|b| !b.trim().is_empty())
        || slide.table.is_some();
    if idx == 0 && !has_body {
        SlideLayoutKind::Cover
    } else if !has_body {
        SlideLayoutKind::Section
    } else {
        SlideLayoutKind::Content
    }
}

fn generate_pptx(spec: &DocumentSpec, palette: &ThemePalette) -> Result<GeneratedDocument, String> {
    let slides = resolve_slides(spec);
    if slides.is_empty() {
        return Err(
            "Presentation needs at least one slide (pass 'slides' or markdown 'content').".into(),
        );
    }

    let title = spec
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slides[0].title.as_str());
    let author = spec.author.as_deref().unwrap_or("ORBIT");

    let mut content_type_overrides = String::new();
    let mut pres_rels = String::from(
        r#"  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>"#,
    );
    let mut sld_id_list = String::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));

    for (idx, slide) in slides.iter().enumerate() {
        let num = idx + 1;
        let r_id = num + 1;
        let sld_id = 256 + idx;
        content_type_overrides.push_str(&format!(
            "\n  <Override PartName=\"/ppt/slides/slide{num}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
        pres_rels.push_str(&format!(
            "\n  <Relationship Id=\"rId{r_id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{num}.xml\"/>"
        ));
        sld_id_list.push_str(&format!(
            "\n    <p:sldId id=\"{sld_id}\" r:id=\"rId{r_id}\"/>"
        ));

        let layout = infer_slide_layout(slide, idx);
        let slide_xml = render_pptx_slide(slide, num, slides.len(), layout, palette, author);
        write_zip_entry(&mut zip, &format!("ppt/slides/slide{num}.xml"), &slide_xml)?;

        let has_notes = slide
            .notes
            .as_deref()
            .map(|n| !n.trim().is_empty())
            .unwrap_or(false);

        let slide_rels = if has_notes {
            content_type_overrides.push_str(&format!(
                "\n  <Override PartName=\"/ppt/notesSlides/notesSlide{num}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
            ));
            let notes_xml = render_pptx_notes(slide.notes.as_deref().unwrap_or(""));
            write_zip_entry(
                &mut zip,
                &format!("ppt/notesSlides/notesSlide{num}.xml"),
                &notes_xml,
            )?;
            let notes_rels = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide{num}.xml"/>
</Relationships>"#
            );
            write_zip_entry(
                &mut zip,
                &format!("ppt/notesSlides/_rels/notesSlide{num}.xml.rels"),
                &notes_rels,
            )?;
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide{num}.xml"/>
</Relationships>"#
            )
        } else {
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>"#
                .to_string()
        };
        write_zip_entry(
            &mut zip,
            &format!("ppt/slides/_rels/slide{num}.xml.rels"),
            &slide_rels,
        )?;
    }

    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{content_type_overrides}
</Types>"#
    );

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;

    let presentation_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst>
    <p:sldMasterId id="2147483648" r:id="rId1"/>
  </p:sldMasterIdLst>
  <p:sldIdLst>{sld_id_list}
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"#
    );

    let pres_rels_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
{pres_rels}
</Relationships>"#
    );

    let slide_master_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
</p:sldMaster>"#;

    let slide_master_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"#;

    let slide_layout_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank">
  <p:cSld name="Blank">
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
    </p:spTree>
  </p:cSld>
</p:sldLayout>"#;

    let slide_layout_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"#;

    let accent_hex = ThemePalette::hex(palette.accent);
    let primary_hex = ThemePalette::hex(palette.primary);
    let theme_font = palette.docx_font();
    let theme_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="OrbitTheme">
  <a:themeElements>
    <a:clrScheme name="Orbit">
      <a:dk1><a:srgbClr val="{primary_hex}"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="334155"/></a:dk2>
      <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="{accent_hex}"/></a:accent1>
      <a:accent2><a:srgbClr val="0EA5E9"/></a:accent2>
      <a:accent3><a:srgbClr val="10B981"/></a:accent3>
      <a:accent4><a:srgbClr val="F59E0B"/></a:accent4>
      <a:accent5><a:srgbClr val="EC4899"/></a:accent5>
      <a:accent6><a:srgbClr val="8B5CF6"/></a:accent6>
      <a:hlink><a:srgbClr val="{accent_hex}"/></a:hlink>
      <a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="OrbitFonts">
      <a:majorFont><a:latin typeface="{theme_font}"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>
      <a:minorFont><a:latin typeface="{theme_font}"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="OrbitFmt">
      <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"#
    );

    write_zip_entry(&mut zip, "[Content_Types].xml", &content_types)?;
    write_zip_entry(&mut zip, "_rels/.rels", root_rels)?;
    write_zip_entry(
        &mut zip,
        "docProps/core.xml",
        &core_properties_xml(title, author),
    )?;
    write_zip_entry(&mut zip, "ppt/presentation.xml", &presentation_xml)?;
    write_zip_entry(&mut zip, "ppt/_rels/presentation.xml.rels", &pres_rels_xml)?;
    write_zip_entry(
        &mut zip,
        "ppt/slideMasters/slideMaster1.xml",
        slide_master_xml,
    )?;
    write_zip_entry(
        &mut zip,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        slide_master_rels,
    )?;
    write_zip_entry(
        &mut zip,
        "ppt/slideLayouts/slideLayout1.xml",
        slide_layout_xml,
    )?;
    write_zip_entry(
        &mut zip,
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        slide_layout_rels,
    )?;
    write_zip_entry(&mut zip, "ppt/theme/theme1.xml", &theme_xml)?;

    let bytes = zip
        .finish()
        .map_err(|e| format!("Failed to finalize PPTX archive: {e}"))?
        .into_inner();

    let count = slides.len();
    Ok(GeneratedDocument {
        summary: format!(
            "Generated {} PowerPoint presentation ({count} {}, {} bytes)",
            palette.name,
            if count == 1 { "slide" } else { "slides" },
            bytes.len()
        ),
        bytes,
        format: DocumentFormat::Pptx,
    })
}

fn resolve_slides(spec: &DocumentSpec) -> Vec<SlideSpec> {
    if let Some(slides) = &spec.slides {
        if !slides.is_empty() {
            return slides.clone();
        }
    }

    let mut slides = Vec::new();
    if let Some(title) = spec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        slides.push(SlideSpec {
            title: title.to_string(),
            subtitle: spec.subtitle.clone(),
            layout: Some("cover".into()),
            ..Default::default()
        });
    }

    let blocks = parse_markdown(spec.content.as_deref().unwrap_or(""));
    let mut current: Option<SlideSpec> = None;

    for block in blocks {
        match block {
            Block::HorizontalRule => {
                if let Some(s) = current.take() {
                    slides.push(s);
                }
            }
            Block::Heading { level, text } if level <= 2 => {
                if let Some(s) = current.take() {
                    slides.push(s);
                }
                current = Some(SlideSpec {
                    title: text,
                    ..Default::default()
                });
            }
            Block::Heading { text, .. } => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: "Overview".into(),
                    ..Default::default()
                });
                if s.subtitle.is_none() {
                    s.subtitle = Some(text);
                } else {
                    s.bullets.push(text);
                }
            }
            Block::Callout { text, .. } => {
                if let Some(s) = current.take() {
                    slides.push(s);
                }
                slides.push(SlideSpec {
                    title: "Highlight".into(),
                    layout: Some("quote".into()),
                    quote: Some(text),
                    ..Default::default()
                });
            }
            Block::BulletList(items) | Block::NumberedList(items) => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: spec.title.clone().unwrap_or_else(|| "Key Points".into()),
                    ..Default::default()
                });
                s.bullets.extend(items);
            }
            Block::Paragraph(text) => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: spec.title.clone().unwrap_or_else(|| "Overview".into()),
                    ..Default::default()
                });
                match &mut s.body {
                    Some(existing) => {
                        existing.push('\n');
                        existing.push_str(&text);
                    }
                    None => s.body = Some(text),
                }
            }
            Block::Table { headers, rows } => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: spec.title.clone().unwrap_or_else(|| "Data".into()),
                    ..Default::default()
                });
                s.table = Some(TableSpec { headers, rows });
            }
            Block::CodeBlock { code } => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: spec.title.clone().unwrap_or_else(|| "Code".into()),
                    ..Default::default()
                });
                match &mut s.body {
                    Some(existing) => {
                        existing.push('\n');
                        existing.push_str(&code);
                    }
                    None => s.body = Some(code),
                }
            }
            Block::MathBlock(latex) => {
                let s = current.get_or_insert_with(|| SlideSpec {
                    title: spec.title.clone().unwrap_or_else(|| "Equation".into()),
                    ..Default::default()
                });
                match &mut s.body {
                    Some(existing) => {
                        existing.push('\n');
                        existing.push_str(&latex);
                    }
                    None => s.body = Some(latex),
                }
            }
        }
    }

    if let Some(s) = current {
        slides.push(s);
    }

    slides
}

fn pptx_rect(id: usize, name: &str, x: i64, y: i64, cx: i64, cy: i64, fill_hex: &str) -> String {
    format!(
        r#"<p:sp>
        <p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          <a:solidFill><a:srgbClr val="{fill_hex}"/></a:solidFill>
          <a:ln><a:noFill/></a:ln>
        </p:spPr>
      </p:sp>"#
    )
}

fn render_pptx_slide(
    slide: &SlideSpec,
    num: usize,
    total: usize,
    layout: SlideLayoutKind,
    palette: &ThemePalette,
    author: &str,
) -> String {
    let mut shapes = String::new();
    let mut id = 2usize;

    let primary_hex = ThemePalette::hex(palette.primary);
    let accent_hex = ThemePalette::hex(palette.accent);
    let surface_hex = ThemePalette::hex(palette.surface);
    let canvas_hex = ThemePalette::hex(palette.canvas);
    let ink_hex = ThemePalette::hex(palette.ink);
    let muted_hex = ThemePalette::hex(palette.muted);

    let bg_hex = match layout {
        SlideLayoutKind::Cover | SlideLayoutKind::Section => primary_hex.clone(),
        _ => canvas_hex.clone(),
    };

    match layout {
        SlideLayoutKind::Cover => {
            // Left vertical accent pillar + geometric top accent bar
            shapes.push_str(&pptx_rect(
                id,
                "AccentPillar",
                0,
                0,
                260000,
                6858000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_rect(
                id,
                "AccentLine",
                914400,
                1850000,
                1200000,
                75000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_textbox(
                id,
                "Title",
                914400,
                2100000,
                10363200,
                1700000,
                &format!(
                    r#"<a:p><a:r><a:rPr lang="en-US" sz="4400" b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                    xml_escape(&strip_inline_markdown(&slide.title))
                ),
            ));
            id += 1;
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_textbox(
                    id,
                    "Subtitle",
                    914400,
                    3900000,
                    10363200,
                    1100000,
                    &format!(
                        r#"<a:p><a:r><a:rPr lang="en-US" sz="2200"><a:solidFill><a:srgbClr val="CBD5E1"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(sub))
                    ),
                ));
                id += 1;
            }
            shapes.push_str(&pptx_textbox(
                id,
                "Author",
                914400,
                5900000,
                6000000,
                400000,
                &format!(
                    r#"<a:p><a:r><a:rPr lang="en-US" sz="1300"><a:solidFill><a:srgbClr val="94A3B8"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                    xml_escape(author)
                ),
            ));
        }
        SlideLayoutKind::Section => {
            shapes.push_str(&pptx_rect(
                id,
                "AccentBar",
                0,
                0,
                12192000,
                140000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_rect(
                id,
                "AccentRule",
                914400,
                2650000,
                1100000,
                70000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_textbox(
                id,
                "SectionTitle",
                914400,
                2900000,
                10363200,
                1200000,
                &format!(
                    r#"<a:p><a:r><a:rPr lang="en-US" sz="4000" b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                    xml_escape(&strip_inline_markdown(&slide.title))
                ),
            ));
            id += 1;
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_textbox(
                    id,
                    "SectionSub",
                    914400,
                    4150000,
                    10363200,
                    800000,
                    &format!(
                        r#"<a:p><a:r><a:rPr lang="en-US" sz="2000"><a:solidFill><a:srgbClr val="CBD5E1"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(sub))
                    ),
                ));
            }
        }
        SlideLayoutKind::Quote => {
            shapes.push_str(&pptx_rect(
                id,
                "AccentBar",
                0,
                0,
                12192000,
                110000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_rect(
                id,
                "QuotePanel",
                914400,
                1500000,
                10363200,
                3900000,
                &surface_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_rect(
                id,
                "QuoteAccent",
                914400,
                1500000,
                110000,
                3900000,
                &accent_hex,
            ));
            id += 1;
            let quote_text = slide
                .quote
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(slide.body.as_deref())
                .unwrap_or(&slide.title);
            shapes.push_str(&pptx_textbox(
                id,
                "QuoteText",
                1400000,
                2100000,
                9500000,
                2200000,
                &format!(
                    r#"<a:p><a:r><a:rPr lang="en-US" sz="2800" i="1"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>“{}”</a:t></a:r></a:p>"#,
                    xml_escape(&strip_inline_markdown(quote_text))
                ),
            ));
            id += 1;
            if let Some(attr) = slide
                .attribution
                .as_deref()
                .or(slide.subtitle.as_deref())
                .filter(|s| !s.trim().is_empty())
            {
                shapes.push_str(&pptx_textbox(
                    id,
                    "Attribution",
                    1400000,
                    4450000,
                    9500000,
                    500000,
                    &format!(
                        r#"<a:p><a:r><a:rPr lang="en-US" sz="1600" b="1"><a:solidFill><a:srgbClr val="{accent_hex}"/></a:solidFill></a:rPr><a:t>— {}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(attr))
                    ),
                ));
                id += 1;
            }
            shapes.push_str(&pptx_slide_number(id, num, total, &muted_hex));
        }
        SlideLayoutKind::Metrics => {
            shapes.push_str(&pptx_rect(
                id,
                "AccentBar",
                0,
                0,
                12192000,
                110000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_header_title(id, &slide.title, &ink_hex));
            id += 1;
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_header_subtitle(id, sub, &muted_hex));
                id += 1;
            }
            let cards = &slide.metrics;
            let cols = cards.len().clamp(1, 4) as i64;
            let total_w: i64 = 10728960;
            let gap: i64 = 240000;
            let card_w = (total_w - gap * (cols - 1)) / cols;
            let card_h: i64 = 2500000;
            let top_y: i64 = 1950000;

            for (i, card) in cards.iter().take(4).enumerate() {
                let x = 731520 + i as i64 * (card_w + gap);
                shapes.push_str(&pptx_rect(
                    id,
                    "MetricCard",
                    x,
                    top_y,
                    card_w,
                    card_h,
                    &surface_hex,
                ));
                id += 1;
                shapes.push_str(&pptx_rect(
                    id,
                    "MetricTop",
                    x,
                    top_y,
                    card_w,
                    85000,
                    &accent_hex,
                ));
                id += 1;
                let delta_p = card
                    .delta
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|d| {
                        format!(
                            r#"<a:p><a:spcBef><a:spcPts val="800"/></a:spcBef><a:r><a:rPr lang="en-US" sz="1500" i="1"><a:solidFill><a:srgbClr val="{accent_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                            xml_escape(d)
                        )
                    })
                    .unwrap_or_default();
                shapes.push_str(&pptx_textbox(
                    id,
                    "MetricText",
                    x + 180000,
                    top_y + 260000,
                    card_w - 360000,
                    card_h - 360000,
                    &format!(
                        r#"<a:p><a:r><a:rPr lang="en-US" sz="1300" b="1"><a:solidFill><a:srgbClr val="{muted_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p><a:p><a:spcBef><a:spcPts val="1400"/></a:spcBef><a:r><a:rPr lang="en-US" sz="3600" b="1"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>{delta_p}"#,
                        xml_escape(&card.label.to_ascii_uppercase()),
                        xml_escape(&card.value)
                    ),
                ));
                id += 1;
            }
            if let Some(body) = slide.body.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_textbox(
                    id,
                    "Footnote",
                    731520,
                    4800000,
                    10728960,
                    1200000,
                    &format!(
                        r#"<a:p><a:r><a:rPr lang="en-US" sz="1600"><a:solidFill><a:srgbClr val="{muted_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(body))
                    ),
                ));
                id += 1;
            }
            shapes.push_str(&pptx_slide_number(id, num, total, &muted_hex));
        }
        SlideLayoutKind::TwoColumn => {
            shapes.push_str(&pptx_rect(
                id,
                "AccentBar",
                0,
                0,
                12192000,
                110000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_header_title(id, &slide.title, &ink_hex));
            id += 1;
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_header_subtitle(id, sub, &muted_hex));
                id += 1;
            }

            let col_w: i64 = 5200000;
            let col_h: i64 = 4350000;
            let top_y: i64 = 1650000;
            let cols = [
                (
                    731520i64,
                    slide.left_title.as_deref(),
                    slide.left_body.as_deref(),
                    &slide.left_bullets,
                ),
                (
                    6260480i64,
                    slide.right_title.as_deref(),
                    slide.right_body.as_deref(),
                    &slide.right_bullets,
                ),
            ];

            for (x, col_title, col_body, col_bullets) in cols {
                shapes.push_str(&pptx_rect(
                    id,
                    "ColCard",
                    x,
                    top_y,
                    col_w,
                    col_h,
                    &surface_hex,
                ));
                id += 1;
                shapes.push_str(&pptx_rect(
                    id,
                    "ColAccent",
                    x,
                    top_y,
                    col_w,
                    65000,
                    &accent_hex,
                ));
                id += 1;

                let mut paras = String::new();
                if let Some(ct) = col_title.filter(|s| !s.trim().is_empty()) {
                    paras.push_str(&format!(
                        r#"<a:p><a:spcAft><a:spcPts val="1200"/></a:spcAft><a:r><a:rPr lang="en-US" sz="2000" b="1"><a:solidFill><a:srgbClr val="{accent_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(ct))
                    ));
                }
                if let Some(cb) = col_body.filter(|s| !s.trim().is_empty()) {
                    paras.push_str(&format!(
                        r#"<a:p><a:spcAft><a:spcPts val="1000"/></a:spcAft><a:r><a:rPr lang="en-US" sz="1600"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(cb))
                    ));
                }
                for b in col_bullets {
                    paras.push_str(&format!(
                        r#"<a:p><a:pPr marL="280000" indent="-180000"><a:spcAft><a:spcPts val="1000"/></a:spcAft><a:buChar char="•"/></a:pPr><a:r><a:rPr lang="en-US" sz="1650"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(b))
                    ));
                }
                if !paras.is_empty() {
                    shapes.push_str(&pptx_textbox(
                        id,
                        "ColBody",
                        x + 220000,
                        top_y + 220000,
                        col_w - 440000,
                        col_h - 360000,
                        &paras,
                    ));
                    id += 1;
                }
            }
            shapes.push_str(&pptx_slide_number(id, num, total, &muted_hex));
        }
        SlideLayoutKind::Content => {
            shapes.push_str(&pptx_rect(
                id,
                "AccentBar",
                0,
                0,
                12192000,
                110000,
                &accent_hex,
            ));
            id += 1;
            shapes.push_str(&pptx_header_title(id, &slide.title, &ink_hex));
            id += 1;

            let mut content_y: i64 = 1280160;
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&pptx_header_subtitle(id, sub, &muted_hex));
                id += 1;
                content_y = 1640000;
            }

            let mut body_paras = String::new();
            if let Some(body) = slide.body.as_deref().filter(|s| !s.trim().is_empty()) {
                for line in body.lines() {
                    let t = line.trim();
                    if t.is_empty() {
                        continue;
                    }
                    body_paras.push_str(&format!(
                        r#"<a:p><a:spcAft><a:spcPts val="1000"/></a:spcAft><a:r><a:rPr lang="en-US" sz="1800"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                        xml_escape(&strip_inline_markdown(t))
                    ));
                }
            }
            for bullet in &slide.bullets {
                body_paras.push_str(&format!(
                    r#"<a:p><a:pPr marL="342900" indent="-228600"><a:spcAft><a:spcPts val="1200"/></a:spcAft><a:buChar char="•"/></a:pPr><a:r><a:rPr lang="en-US" sz="1900"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                    xml_escape(&strip_inline_markdown(bullet))
                ));
            }

            if !body_paras.is_empty() {
                let box_h = if slide.table.is_some() {
                    2000000
                } else {
                    4700000
                };
                shapes.push_str(&pptx_textbox(
                    id,
                    "Body",
                    731520,
                    content_y,
                    10728960,
                    box_h,
                    &body_paras,
                ));
                id += 1;
                content_y += box_h + 150000;
            }

            if let Some(table) = &slide.table {
                shapes.push_str(&pptx_table_xml(
                    id,
                    731520,
                    content_y,
                    10728960,
                    (6200000 - content_y).max(1500000),
                    table,
                    palette,
                ));
                id += 1;
            }

            shapes.push_str(&pptx_slide_number(id, num, total, &muted_hex));
        }
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bg_hex}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      {shapes}
    </p:spTree>
  </p:cSld>
</p:sld>"#
    )
}

fn pptx_header_title(id: usize, title: &str, color_hex: &str) -> String {
    pptx_textbox(
        id,
        "Title",
        731520,
        365760,
        10728960,
        822960,
        &format!(
            r#"<a:p><a:r><a:rPr lang="en-US" sz="3000" b="1"><a:solidFill><a:srgbClr val="{color_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
            xml_escape(&strip_inline_markdown(title))
        ),
    )
}

fn pptx_header_subtitle(id: usize, subtitle: &str, color_hex: &str) -> String {
    pptx_textbox(
        id,
        "Subtitle",
        731520,
        1120000,
        10728960,
        450000,
        &format!(
            r#"<a:p><a:r><a:rPr lang="en-US" sz="1600" i="1"><a:solidFill><a:srgbClr val="{color_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
            xml_escape(&strip_inline_markdown(subtitle))
        ),
    )
}

fn pptx_slide_number(id: usize, num: usize, total: usize, color_hex: &str) -> String {
    pptx_textbox(
        id,
        "SlideNumber",
        10600000,
        6380000,
        900000,
        320000,
        &format!(
            r#"<a:p><a:pPr algn="r"/><a:r><a:rPr lang="en-US" sz="1100"><a:solidFill><a:srgbClr val="{color_hex}"/></a:solidFill></a:rPr><a:t>{num} / {total}</a:t></a:r></a:p>"#
        ),
    )
}

fn pptx_textbox(
    id: usize,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    paragraphs: &str,
) -> String {
    format!(
        r#"<p:sp>
        <p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          <a:noFill/>
        </p:spPr>
        <p:txBody>
          <a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>
          <a:lstStyle/>
          {paragraphs}
        </p:txBody>
      </p:sp>"#
    )
}

fn pptx_table_xml(
    id: usize,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    table: &TableSpec,
    palette: &ThemePalette,
) -> String {
    let col_count = table
        .headers
        .len()
        .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        return String::new();
    }
    let col_w = cx / col_count as i64;
    let grid_cols: String = (0..col_count)
        .map(|_| format!("<a:gridCol w=\"{col_w}\"/>"))
        .collect();
    let primary_hex = ThemePalette::hex(palette.primary);
    let surface_hex = ThemePalette::hex(palette.surface);
    let canvas_hex = ThemePalette::hex(palette.canvas);
    let ink_hex = ThemePalette::hex(palette.ink);

    let mut rows_xml = String::new();
    if !table.headers.is_empty() {
        rows_xml.push_str("<a:tr h=\"420000\">");
        for c in 0..col_count {
            let text = table.headers.get(c).map(String::as_str).unwrap_or("");
            rows_xml.push_str(&format!(
                r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1400" b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p></a:txBody><a:tcPr><a:solidFill><a:srgbClr val="{primary_hex}"/></a:solidFill></a:tcPr></a:tc>"#,
                xml_escape(&strip_inline_markdown(text))
            ));
        }
        rows_xml.push_str("</a:tr>");
    }
    for (idx, row) in table.rows.iter().enumerate() {
        let row_fill = if idx % 2 == 1 {
            &surface_hex
        } else {
            &canvas_hex
        };
        rows_xml.push_str("<a:tr h=\"380000\">");
        for c in 0..col_count {
            let text = row.get(c).map(String::as_str).unwrap_or("");
            rows_xml.push_str(&format!(
                r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1300"><a:solidFill><a:srgbClr val="{ink_hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p></a:txBody><a:tcPr><a:solidFill><a:srgbClr val="{row_fill}"/></a:solidFill></a:tcPr></a:tc>"#,
                xml_escape(&strip_inline_markdown(text))
            ));
        }
        rows_xml.push_str("</a:tr>");
    }

    format!(
        r#"<p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="{id}" name="Table"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm>
        <a:graphic>
          <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
            <a:tbl>
              <a:tblPr firstRow="1" bandRow="1"/>
              <a:tblGrid>{grid_cols}</a:tblGrid>
              {rows_xml}
            </a:tbl>
          </a:graphicData>
        </a:graphic>
      </p:graphicFrame>"#
    )
}

fn render_pptx_notes(notes: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr txBox="1"/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>
        <p:spPr/>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
          <a:p><a:r><a:rPr lang="en-US" sz="1200"/><a:t>{}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:notes>"#,
        xml_escape(notes)
    )
}

/* ========================================================================== */
/* 4. Designer XLSX Generator (OOXML SpreadsheetML)                           */
/* ========================================================================== */

struct SharedStrings {
    index: HashMap<String, usize>,
    items: Vec<String>,
}

impl SharedStrings {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            items: Vec::new(),
        }
    }

    fn intern(&mut self, value: &str) -> usize {
        if let Some(&idx) = self.index.get(value) {
            return idx;
        }
        let idx = self.items.len();
        self.items.push(value.to_string());
        self.index.insert(value.to_string(), idx);
        idx
    }

    fn to_xml(&self) -> String {
        let mut xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{}" uniqueCount="{}">"#,
            self.items.len(),
            self.items.len()
        );
        for item in &self.items {
            xml.push_str(&format!(
                "<si><t xml:space=\"preserve\">{}</t></si>",
                xml_escape(item)
            ));
        }
        xml.push_str("</sst>");
        xml
    }
}

fn generate_xlsx(spec: &DocumentSpec, palette: &ThemePalette) -> Result<GeneratedDocument, String> {
    let sheets = resolve_sheets(spec);
    if sheets.is_empty() {
        return Err(
            "Spreadsheet needs at least one sheet (pass 'sheets' or markdown table / CSV 'content')."
                .into(),
        );
    }

    let title = spec.title.as_deref().unwrap_or("Workbook");
    let author = spec.author.as_deref().unwrap_or("ORBIT");
    let mut sst = SharedStrings::new();
    let mut used_names = HashSet::new();

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut sheet_entries = String::new();
    let mut wb_rels = String::new();
    let mut ct_overrides = String::new();
    let mut total_rows = 0usize;

    for (idx, sheet) in sheets.iter().enumerate() {
        let num = idx + 1;
        let name = sanitize_sheet_name(&sheet.name, num, &mut used_names);
        let sheet_xml = render_xlsx_sheet(sheet, &mut sst);
        total_rows += sheet.rows.len() + usize::from(!sheet.headers.is_empty());

        write_zip_entry(
            &mut zip,
            &format!("xl/worksheets/sheet{num}.xml"),
            &sheet_xml,
        )?;
        sheet_entries.push_str(&format!(
            "\n    <sheet name=\"{}\" sheetId=\"{num}\" r:id=\"rId{num}\"/>",
            xml_escape(&name)
        ));
        wb_rels.push_str(&format!(
            "\n  <Relationship Id=\"rId{num}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{num}.xml\"/>"
        ));
        ct_overrides.push_str(&format!(
            "\n  <Override PartName=\"/xl/worksheets/sheet{num}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }

    let styles_rid = sheets.len() + 1;
    let sst_rid = sheets.len() + 2;

    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{ct_overrides}
</Types>"#
    );

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;

    let workbook_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>{sheet_entries}
  </sheets>
</workbook>"#
    );

    let workbook_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{wb_rels}
  <Relationship Id="rId{styles_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId{sst_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#
    );

    let primary_hex = ThemePalette::hex(palette.primary);
    let surface_hex = if palette.dark_canvas {
        "F1F5F9".to_string()
    } else {
        ThemePalette::hex(palette.surface)
    };
    let border_hex = ThemePalette::hex(palette.border);

    // Style index map (cellXfs):
    // 0: normal data cell
    // 1: header cell (bold white on primary fill)
    // 2: zebra data cell (surface fill + thin border)
    // 3: title banner (14pt bold white on primary fill)
    // 4: subtitle banner (10pt italic muted)
    // 5: total row (bold + top border + surface fill)
    // 6: currency ($#,##0.00)
    // 7: percent (0.0%)
    // 8: currency zebra
    // 9: percent zebra
    // 10: currency total (bold + surface fill + top border)
    let styles_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="$#,##0.00"/>
    <numFmt numFmtId="165" formatCode="0.0%"/>
  </numFmts>
  <fonts count="5">
    <font><sz val="11"/><color rgb="FF0F172A"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font>
    <font><b/><sz val="14"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font>
    <font><i/><sz val="10"/><color rgb="FF64748B"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><color rgb="FF0F172A"/><name val="Calibri"/></font>
  </fonts>
  <fills count="4">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF{primary_hex}"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF{surface_hex}"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="3">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border><left/><right/><top/><bottom style="thin"><color rgb="FF{border_hex}"/></bottom><diagonal/></border>
    <border><left/><right/><top style="medium"><color rgb="FF{primary_hex}"/></top><bottom style="double"><color rgb="FF{primary_hex}"/></bottom><diagonal/></border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="11">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="0" fillId="3" borderId="1" xfId="0" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="2" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/>
    <xf numFmtId="0" fontId="3" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="0" fontId="4" fillId="3" borderId="2" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="164" fontId="0" fillId="3" borderId="1" xfId="0" applyNumberFormat="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="165" fontId="0" fillId="3" borderId="1" xfId="0" applyNumberFormat="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="164" fontId="4" fillId="3" borderId="2" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1"/>
  </cellXfs>
</styleSheet>"#
    );

    write_zip_entry(&mut zip, "[Content_Types].xml", &content_types)?;
    write_zip_entry(&mut zip, "_rels/.rels", root_rels)?;
    write_zip_entry(
        &mut zip,
        "docProps/core.xml",
        &core_properties_xml(title, author),
    )?;
    write_zip_entry(&mut zip, "xl/workbook.xml", &workbook_xml)?;
    write_zip_entry(&mut zip, "xl/_rels/workbook.xml.rels", &workbook_rels)?;
    write_zip_entry(&mut zip, "xl/styles.xml", &styles_xml)?;
    write_zip_entry(&mut zip, "xl/sharedStrings.xml", &sst.to_xml())?;

    let bytes = zip
        .finish()
        .map_err(|e| format!("Failed to finalize XLSX archive: {e}"))?
        .into_inner();

    let count = sheets.len();
    Ok(GeneratedDocument {
        summary: format!(
            "Generated {} Excel workbook ({count} {}, {total_rows} rows, {} bytes)",
            palette.name,
            if count == 1 { "sheet" } else { "sheets" },
            bytes.len()
        ),
        bytes,
        format: DocumentFormat::Xlsx,
    })
}

fn resolve_sheets(spec: &DocumentSpec) -> Vec<SheetSpec> {
    if let Some(sheets) = &spec.sheets {
        if !sheets.is_empty() {
            return sheets.clone();
        }
    }

    let content = spec.content.as_deref().unwrap_or("").trim();
    if content.is_empty() {
        return Vec::new();
    }

    let blocks = parse_markdown(content);
    let mut sheets = Vec::new();
    let mut last_heading: Option<String> = None;
    for block in blocks {
        match block {
            Block::Heading { text, .. } => last_heading = Some(text),
            Block::Table { headers, rows } => {
                let name = last_heading
                    .take()
                    .unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1));
                let json_rows = rows
                    .into_iter()
                    .map(|r| r.into_iter().map(parse_csv_cell).collect())
                    .collect();
                sheets.push(SheetSpec {
                    name: name.clone(),
                    title: Some(name),
                    subtitle: None,
                    headers,
                    rows: json_rows,
                });
            }
            _ => {}
        }
    }
    if !sheets.is_empty() {
        return sheets;
    }

    let mut lines = content.lines().filter(|l| !l.trim().is_empty());
    if let Some(first) = lines.next() {
        let delimiter = if first.contains('\t') { '\t' } else { ',' };
        let headers = split_delimited_row(first, delimiter);
        let rows: Vec<Vec<Value>> = lines
            .map(|line| {
                split_delimited_row(line, delimiter)
                    .into_iter()
                    .map(parse_csv_cell)
                    .collect()
            })
            .collect();
        sheets.push(SheetSpec {
            name: spec.title.clone().unwrap_or_else(|| "Sheet1".into()),
            title: spec.title.clone(),
            subtitle: spec.subtitle.clone(),
            headers,
            rows,
        });
    }

    sheets
}

fn split_delimited_row(line: &str, delimiter: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if ch == delimiter && !in_quotes {
            out.push(std::mem::take(&mut cur).trim().to_string());
        } else {
            cur.push(ch);
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn parse_csv_cell(raw: String) -> Value {
    let t = raw.trim();
    if t.starts_with('=') {
        return Value::String(t.to_string());
    }
    if let Ok(n) = t.parse::<f64>() {
        if n.is_finite() {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return Value::Number(num);
            }
        }
    }
    match t.to_ascii_lowercase().as_str() {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(raw),
    }
}

fn parse_formatted_number(raw: &str) -> Option<(f64, &'static str)> {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix('$') {
        let cleaned = rest.replace(',', "");
        if let Ok(n) = cleaned.parse::<f64>() {
            if n.is_finite() {
                return Some((n, "currency"));
            }
        }
    } else if let Some(rest) = t.strip_suffix('%') {
        let cleaned = rest.replace(',', "");
        if let Ok(n) = cleaned.parse::<f64>() {
            if n.is_finite() {
                return Some((n / 100.0, "percent"));
            }
        }
    }
    None
}

fn sanitize_sheet_name(raw: &str, fallback_idx: usize, used: &mut HashSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
        .collect::<String>()
        .trim()
        .to_string();
    let base = if cleaned.is_empty() {
        format!("Sheet{fallback_idx}")
    } else {
        cleaned.chars().take(31).collect()
    };
    if used.insert(base.to_ascii_lowercase()) {
        return base;
    }
    for suffix in 2..=99 {
        let tag = format!("_{suffix}");
        let prefix: String = base.chars().take(31 - tag.len()).collect();
        let candidate = format!("{prefix}{tag}");
        if used.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
    format!("Sheet{fallback_idx}")
}

fn excel_col_letter(col_idx: usize) -> String {
    let mut n = col_idx + 1;
    let mut letters = Vec::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        letters.push((b'A' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    letters.into_iter().rev().collect()
}

fn render_xlsx_sheet(sheet: &SheetSpec, sst: &mut SharedStrings) -> String {
    let col_count = sheet
        .headers
        .len()
        .max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let mut col_widths = vec![12usize; col_count];
    let mut sheet_data = String::new();
    let mut merge_cells = Vec::new();
    let mut row_num = 1usize;

    // Optional designer title banner
    if let Some(title) = sheet.title.as_deref().filter(|s| !s.trim().is_empty()) {
        let idx = sst.intern(title);
        sheet_data.push_str(&format!(
            "<row r=\"{row_num}\" ht=\"28\" customHeight=\"1\"><c r=\"A{row_num}\" t=\"s\" s=\"3\"><v>{idx}</v></c></row>"
        ));
        if col_count > 1 {
            merge_cells.push(format!(
                "A{row_num}:{}{row_num}",
                excel_col_letter(col_count - 1)
            ));
        }
        row_num += 1;

        if let Some(sub) = sheet.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
            let idx = sst.intern(sub);
            sheet_data.push_str(&format!(
                "<row r=\"{row_num}\" ht=\"20\" customHeight=\"1\"><c r=\"A{row_num}\" t=\"s\" s=\"4\"><v>{idx}</v></c></row>"
            ));
            if col_count > 1 {
                merge_cells.push(format!(
                    "A{row_num}:{}{row_num}",
                    excel_col_letter(col_count - 1)
                ));
            }
            row_num += 1;
        }
    }

    let header_row_num = if !sheet.headers.is_empty() {
        let h_row = row_num;
        sheet_data.push_str(&format!(
            "<row r=\"{row_num}\" ht=\"24\" customHeight=\"1\">"
        ));
        for (c, header) in sheet.headers.iter().enumerate() {
            if c < col_widths.len() {
                col_widths[c] = col_widths[c].max(header.chars().count() + 5);
            }
            let cell_ref = format!("{}{}", excel_col_letter(c), row_num);
            let idx = sst.intern(header);
            sheet_data.push_str(&format!(
                "<c r=\"{cell_ref}\" t=\"s\" s=\"1\"><v>{idx}</v></c>"
            ));
        }
        sheet_data.push_str("</row>");
        row_num += 1;
        Some(h_row)
    } else {
        None
    };

    for (r_idx, row) in sheet.rows.iter().enumerate() {
        let is_total = row
            .first()
            .and_then(Value::as_str)
            .map(|s| {
                let lower = s.trim().to_ascii_lowercase();
                lower == "total" || lower.starts_with("total ") || lower == "summary"
            })
            .unwrap_or(false);
        let is_zebra = !is_total && r_idx % 2 == 1;
        let base_style = if is_total {
            5
        } else if is_zebra {
            2
        } else {
            0
        };

        sheet_data.push_str(&format!("<row r=\"{row_num}\">"));
        for (c, val) in row.iter().enumerate() {
            let cell_ref = format!("{}{}", excel_col_letter(c), row_num);
            let display_len = match val {
                Value::Null => 0,
                Value::Bool(b) => {
                    sheet_data.push_str(&format!(
                        "<c r=\"{cell_ref}\" t=\"b\" s=\"{base_style}\"><v>{}</v></c>",
                        if *b { 1 } else { 0 }
                    ));
                    5
                }
                Value::Number(n) => {
                    let s = n.to_string();
                    sheet_data.push_str(&format!(
                        "<c r=\"{cell_ref}\" s=\"{base_style}\"><v>{s}</v></c>"
                    ));
                    s.len()
                }
                Value::String(s) => {
                    if let Some(formula) = s.strip_prefix('=') {
                        let s_idx = if is_total { 10 } else { base_style };
                        sheet_data.push_str(&format!(
                            "<c r=\"{cell_ref}\" s=\"{s_idx}\"><f>{}</f></c>",
                            xml_escape(formula)
                        ));
                    } else if let Some((num, kind)) = parse_formatted_number(s) {
                        let s_idx = match (kind, is_total, is_zebra) {
                            ("currency", true, _) => 10,
                            ("currency", false, true) => 8,
                            ("currency", false, false) => 6,
                            ("percent", _, true) => 9,
                            ("percent", _, false) => 7,
                            _ => base_style,
                        };
                        sheet_data.push_str(&format!(
                            "<c r=\"{cell_ref}\" s=\"{s_idx}\"><v>{num}</v></c>"
                        ));
                    } else {
                        let idx = sst.intern(s);
                        sheet_data.push_str(&format!(
                            "<c r=\"{cell_ref}\" t=\"s\" s=\"{base_style}\"><v>{idx}</v></c>"
                        ));
                    }
                    s.chars().count()
                }
                other => {
                    let s = other.to_string();
                    let idx = sst.intern(&s);
                    sheet_data.push_str(&format!(
                        "<c r=\"{cell_ref}\" t=\"s\" s=\"{base_style}\"><v>{idx}</v></c>"
                    ));
                    s.chars().count()
                }
            };
            if c < col_widths.len() {
                col_widths[c] = col_widths[c].max(display_len + 4);
            }
        }
        sheet_data.push_str("</row>");
        row_num += 1;
    }

    let last_data_row = row_num.saturating_sub(1);
    let sheet_views = if let Some(h_row) = header_row_num {
        format!(
            r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="{h_row}" topLeftCell="A{}" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>"#,
            h_row + 1
        )
    } else {
        String::new()
    };

    let auto_filter = if let Some(h_row) = header_row_num {
        if last_data_row >= h_row {
            format!(
                r#"<autoFilter ref="A{h_row}:{}{last_data_row}"/>"#,
                excel_col_letter(col_count - 1)
            )
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let merges_xml = if merge_cells.is_empty() {
        String::new()
    } else {
        let refs: String = merge_cells
            .iter()
            .map(|r| format!(r#"<mergeCell ref="{r}"/>"#))
            .collect();
        format!(
            r#"<mergeCells count="{}">{refs}</mergeCells>"#,
            merge_cells.len()
        )
    };

    let mut cols = String::from("<cols>");
    for (i, w) in col_widths.iter().enumerate() {
        let width = (*w).clamp(11, 48);
        cols.push_str(&format!(
            "<col min=\"{}\" max=\"{}\" width=\"{width}\" customWidth=\"1\"/>",
            i + 1,
            i + 1
        ));
    }
    cols.push_str("</cols>");

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  {sheet_views}
  {cols}
  <sheetData>{sheet_data}</sheetData>
  {auto_filter}
  {merges_xml}
</worksheet>"#
    )
}

/* ========================================================================== */
/* Tests (including designer layouts + round-trip reading via extraction.rs)  */
/* ========================================================================== */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extraction;
    use serde_json::json;

    #[test]
    fn generates_and_reads_back_designer_pdf() {
        let spec = DocumentSpec {
            title: Some("Quarterly Architecture Review".into()),
            subtitle: Some("Q4 2026 — Engineering".into()),
            author: Some("ORBIT Design".into()),
            theme: Some("executive".into()),
            cover_page: true,
            metrics: vec![
                MetricCard {
                    label: "P95 Latency".into(),
                    value: "12ms".into(),
                    delta: Some("-18% QoQ".into()),
                },
                MetricCard {
                    label: "Uptime".into(),
                    value: "99.98%".into(),
                    delta: Some("+0.03%".into()),
                },
            ],
            content: Some(
                "# Executive Summary\n\n> [!IMPORTANT]\n> All inference runs locally with zero telemetry.\n\n- Local PDF writer\n- Designer themes\n\n| Metric | Value |\n|---|---|\n| Latency | 12ms |\n| Throughput | 4200/s |\n\n```rust\nfn main() { println!(\"hello\"); }\n```"
                    .into(),
            ),
            ..Default::default()
        };

        let doc = generate(DocumentFormat::Pdf, &spec).expect("pdf generated");
        assert!(doc.bytes.starts_with(b"%PDF-1.4"));
        assert!(doc.summary.contains("executive"));
        assert!(doc.summary.contains("2 pages"));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.pdf");
        std::fs::write(&path, &doc.bytes).unwrap();
        let extracted = extraction::extract_file(&path, "pdf", doc.bytes.len() as u64)
            .expect("pdf readable")
            .expect("pdf has text");
        assert!(extracted.text.contains("Quarterly Architecture Review"));
        assert!(extracted.text.contains("P95 LATENCY"));
        assert!(extracted.text.contains("IMPORTANT"));
    }

    #[test]
    fn generates_and_reads_back_designer_docx() {
        let spec = DocumentSpec {
            title: Some("Editorial Brief".into()),
            subtitle: Some("Spring 2026".into()),
            theme: Some("editorial".into()),
            cover_page: true,
            metrics: vec![MetricCard {
                label: "Readers".into(),
                value: "48.2K".into(),
                delta: Some("+14%".into()),
            }],
            content: Some(
                "# Goals\n\n> [!TIP]\n> Pair **Georgia** serif headings with warm accents.\n\n1. Read documents\n2. Generate designer docs\n\n| Format | Status |\n|---|---|\n| DOCX | Ready |"
                    .into(),
            ),
            ..Default::default()
        };

        let doc = generate(DocumentFormat::Docx, &spec).expect("docx generated");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("spec.docx");
        std::fs::write(&path, &doc.bytes).unwrap();
        let extracted = extraction::extract_file(&path, "docx", doc.bytes.len() as u64)
            .expect("docx readable")
            .expect("docx has text");
        assert!(extracted.text.contains("Editorial Brief"));
        assert!(extracted.text.contains("48.2K"));
        assert!(extracted.text.contains("TIP"));
    }

    #[test]
    fn generates_and_reads_back_designer_pptx_layouts() {
        let spec = DocumentSpec {
            title: Some("Orbit Pitch Deck".into()),
            theme: Some("dark".into()),
            slides: Some(vec![
                SlideSpec {
                    title: "Orbit Pitch Deck".into(),
                    subtitle: Some("Local-first AI Workspace".into()),
                    layout: Some("cover".into()),
                    notes: Some("Welcome everyone to the demo.".into()),
                    ..Default::default()
                },
                SlideSpec {
                    title: "Traction".into(),
                    layout: Some("metrics".into()),
                    metrics: vec![
                        MetricCard {
                            label: "Stars".into(),
                            value: "12.4K".into(),
                            delta: Some("+240%".into()),
                        },
                        MetricCard {
                            label: "Local Models".into(),
                            value: "100%".into(),
                            delta: Some("Zero cloud lock-in".into()),
                        },
                    ],
                    ..Default::default()
                },
                SlideSpec {
                    title: "Before vs After".into(),
                    layout: Some("two_column".into()),
                    left_title: Some("Before".into()),
                    left_bullets: vec!["Cloud lock-in".into()],
                    right_title: Some("With ORBIT".into()),
                    right_bullets: vec!["Private local workspace".into()],
                    ..Default::default()
                },
                SlideSpec {
                    title: "Customer Voice".into(),
                    layout: Some("quote".into()),
                    quote: Some("Fastest local AI workflow we have tried.".into()),
                    attribution: Some("Principal Engineer".into()),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };

        let doc = generate(DocumentFormat::Pptx, &spec).expect("pptx generated");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.pptx");
        std::fs::write(&path, &doc.bytes).unwrap();
        let extracted = extraction::extract_file(&path, "pptx", doc.bytes.len() as u64)
            .expect("pptx readable")
            .expect("pptx has text");
        assert!(extracted.text.contains("Orbit Pitch Deck"));
        assert!(extracted.text.contains("12.4K"));
        assert!(extracted.text.contains("Private local workspace"));
        assert!(extracted.text.contains("Fastest local AI workflow"));
        assert!(extracted.text.contains("Welcome everyone"));
    }

    #[test]
    fn generates_and_reads_back_designer_xlsx() {
        let spec = DocumentSpec {
            title: Some("Budget".into()),
            theme: Some("forest".into()),
            sheets: Some(vec![SheetSpec {
                name: "Q4 Spend".into(),
                title: Some("Q4 Infrastructure Budget".into()),
                subtitle: Some("USD — Engineering".into()),
                headers: vec![
                    "Item".into(),
                    "Cost".into(),
                    "Margin".into(),
                    "Approved".into(),
                ],
                rows: vec![
                    vec![
                        json!("Compute"),
                        json!("$1,250.50"),
                        json!("42.5%"),
                        json!(true),
                    ],
                    vec![json!("Storage"), json!(320), json!("18.0%"), json!(false)],
                    vec![json!("Total"), json!("=SUM(B4:B5)"), json!(""), json!(true)],
                ],
            }]),
            ..Default::default()
        };

        let doc = generate(DocumentFormat::Xlsx, &spec).expect("xlsx generated");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("budget.xlsx");
        std::fs::write(&path, &doc.bytes).unwrap();
        let extracted = extraction::extract_file(&path, "xlsx", doc.bytes.len() as u64)
            .expect("xlsx readable")
            .expect("xlsx has text");
        assert!(extracted.text.contains("Q4 Spend"));
        assert!(extracted.text.contains("Q4 Infrastructure Budget"));
        assert!(extracted.text.contains("Compute"));
        assert!(extracted.text.contains("1250.5"));
    }

    #[test]
    fn parses_markdown_into_slides_and_sheets() {
        let pptx_spec = DocumentSpec {
            title: Some("Markdown Deck".into()),
            content: Some("## Slide A\n- Point 1\n- Point 2\n---\n## Slide B\nSummary text".into()),
            ..Default::default()
        };
        let pptx = generate(DocumentFormat::Pptx, &pptx_spec).expect("pptx from md");
        assert!(pptx.summary.contains("3 slides"));

        let xlsx_spec = DocumentSpec {
            content: Some(
                "# Revenue\n| Month | Amount |\n|---|---|\n| Jan | 100 |\n| Feb | 250 |".into(),
            ),
            ..Default::default()
        };
        let xlsx = generate(DocumentFormat::Xlsx, &xlsx_spec).expect("xlsx from md");
        assert!(xlsx.summary.contains("1 sheet"));
    }

    #[test]
    fn renders_latex_math_and_unicode_chemistry_cleanly_in_pdf_and_docx() {
        let content = r#"# Reactions in Aqueous Solution

$$M = \frac{\text{mol solute}}{\text{L solution}}$$

$$\ce{Pb(NO3)2(aq) + 2NaI(aq) -> PbI2(s) + 2NaNO3(aq)}$$

Weak acid equilibrium: $\text{CH}_3\text{COOH} \rightleftharpoons \text{CH}_3\text{COO}^- + \text{H}^+$ and raw Unicode: H₂O, SO₄²⁻, δ⁺, 10⁻³, ≈57 mL, −2.

500. mL x (1 L / 1000 mL) = 0.500 L
"#;
        let spec = DocumentSpec {
            title: Some("Chemistry Notes".into()),
            content: Some(content.into()),
            ..Default::default()
        };

        let pdf = generate(DocumentFormat::Pdf, &spec).expect("pdf math");
        let pdf_str = String::from_utf8_lossy(&pdf.bytes);
        assert!(pdf_str.contains("/BaseFont /Symbol"));
        assert!(
            !pdf_str.contains("(?)"),
            "PDF should not contain '?' fallback glyphs"
        );

        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("chem.pdf");
        std::fs::write(&pdf_path, &pdf.bytes).unwrap();
        let extracted = extraction::extract_file(&pdf_path, "pdf", pdf.bytes.len() as u64)
            .expect("pdf readable")
            .expect("pdf has text");
        // Verify "500. mL" was NOT turned into a numbered list "1. mL"
        assert!(extracted.text.contains("500."));

        let docx = generate(DocumentFormat::Docx, &spec).expect("docx math");
        let docx_path = dir.path().join("chem.docx");
        std::fs::write(&docx_path, &docx.bytes).unwrap();
        let docx_text = extraction::extract_file(&docx_path, "docx", docx.bytes.len() as u64)
            .expect("docx readable")
            .expect("docx has text");
        assert!(docx_text.text.contains("mol solute"));
        assert!(docx_text.text.contains("500."));
    }
}
