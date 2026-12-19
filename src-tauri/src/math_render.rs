//! Pure-Rust LaTeX math & Unicode chemistry/math typesetter for PDF and DOCX.
//!
//! Renders crisp vector math directly into PDF 1.4 content streams using
//! standard Type1 fonts (`/F1`–`/F4`) plus the built-in PDF Standard 14
//! `/Symbol` font (`/F5`) and PDF vector graphics (fraction bars, square-root
//! radicals, reaction arrows, equilibrium harpoons `⇌`, and checkmarks `✓`).
//!
//! Also converts LaTeX math and Unicode super/subscripts into native OOXML
//! WordprocessingML runs (`<w:vertAlign w:val="superscript|subscript"/>`).

/// A single node in a parsed mathematical or chemical expression.
#[derive(Debug, Clone, PartialEq)]
pub enum MathNode {
    /// Upright text (numbers, chemical elements, `\text{...}`, `\mathrm{...}`).
    Text(String),
    /// Italicized math variable (e.g. `x`, `M`, `V`).
    Var(String),
    /// Bold text (`\mathbf{...}`).
    Bold(String),
    /// Monospace inline code.
    Mono(String),
    /// Spaced operator (e.g. `+`, `=`, `-`).
    Op(String),
    /// Glyph from PDF Standard 14 `/Symbol` font (byte code + Unicode fallback).
    Symbol {
        pdf_byte: u8,
        unicode: &'static str,
        spaced: bool,
    },
    /// Raised superscript.
    Sup(Vec<MathNode>),
    /// Lowered subscript.
    Sub(Vec<MathNode>),
    /// Stacked subscript + superscript at the same horizontal position (e.g. `SO_4^{2-}`).
    SubSup {
        sub: Vec<MathNode>,
        sup: Vec<MathNode>,
    },
    /// Stacked fraction with horizontal vinculum bar.
    Frac {
        num: Vec<MathNode>,
        den: Vec<MathNode>,
    },
    /// Radical with vector overbar.
    Sqrt(Vec<MathNode>),
    /// Vector right arrow `→`.
    RightArrow,
    /// Vector left arrow `←`.
    LeftArrow,
    /// Vector double-headed arrow `↔`.
    LeftRightArrow,
    /// Vector equilibrium harpoons `⇌`.
    Equilibrium,
    /// Vector checkmark `✓`.
    Checkmark,
}

/* ========================================================================== */
/* LaTeX Math Parser                                                          */
/* ========================================================================== */

/// Parse a LaTeX math expression (inside `$...$` or `$$...$$`) into `MathNode`s.
pub fn parse_latex(input: &str) -> Vec<MathNode> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0;
    parse_latex_seq(&chars, &mut pos, false, false)
}

fn parse_latex_seq(
    chars: &[char],
    pos: &mut usize,
    stop_at_brace: bool,
    upright_mode: bool,
) -> Vec<MathNode> {
    let mut nodes: Vec<MathNode> = Vec::new();

    while *pos < chars.len() {
        let ch = chars[*pos];

        if stop_at_brace && ch == '}' {
            *pos += 1;
            break;
        }

        if ch.is_whitespace() {
            *pos += 1;
            continue;
        }

        // Subscript / Superscript attachment
        if ch == '_' || ch == '^' {
            let mut sub: Option<Vec<MathNode>> = None;
            let mut sup: Option<Vec<MathNode>> = None;

            while *pos < chars.len() && (chars[*pos] == '_' || chars[*pos] == '^') {
                let is_sub = chars[*pos] == '_';
                *pos += 1;
                skip_ws(chars, pos);
                let arg = parse_latex_arg(chars, pos, true);
                if is_sub {
                    sub = Some(arg);
                } else {
                    sup = Some(arg);
                }
                skip_ws(chars, pos);
            }

            match (sub, sup) {
                (Some(s), Some(p)) => nodes.push(MathNode::SubSup { sub: s, sup: p }),
                (Some(s), None) => nodes.push(MathNode::Sub(s)),
                (None, Some(p)) => nodes.push(MathNode::Sup(p)),
                (None, None) => {}
            }
            continue;
        }

        // Group `{...}`
        if ch == '{' {
            *pos += 1;
            let inner = parse_latex_seq(chars, pos, true, upright_mode);
            nodes.extend(inner);
            continue;
        }

        // Backslash command
        if ch == '\\' {
            *pos += 1;
            if *pos >= chars.len() {
                break;
            }
            let next = chars[*pos];
            if !next.is_ascii_alphabetic() {
                *pos += 1;
                match next {
                    ',' | ';' | ':' | ' ' => nodes.push(MathNode::Text(" ".into())),
                    '!' => {}
                    '{' | '}' | '%' | '#' | '&' | '_' | '$' => {
                        nodes.push(MathNode::Text(next.to_string()));
                    }
                    '\\' => nodes.push(MathNode::Text("  ".into())),
                    _ => nodes.push(MathNode::Text(next.to_string())),
                }
                continue;
            }

            let start = *pos;
            while *pos < chars.len() && chars[*pos].is_ascii_alphabetic() {
                *pos += 1;
            }
            let cmd: String = chars[start..*pos].iter().collect();
            handle_latex_command(&cmd, chars, pos, &mut nodes);
            continue;
        }

        // Multi-char arrows written in plain math/chem: ->, <->, <=>, <-
        if ch == '-' && *pos + 1 < chars.len() && chars[*pos + 1] == '>' {
            *pos += 2;
            nodes.push(MathNode::RightArrow);
            continue;
        }
        if ch == '<' && *pos + 2 < chars.len() && chars[*pos + 1] == '=' && chars[*pos + 2] == '>' {
            *pos += 3;
            nodes.push(MathNode::Equilibrium);
            continue;
        }
        if ch == '<' && *pos + 2 < chars.len() && chars[*pos + 1] == '-' && chars[*pos + 2] == '>' {
            *pos += 3;
            nodes.push(MathNode::LeftRightArrow);
            continue;
        }
        if ch == '<' && *pos + 1 < chars.len() && chars[*pos + 1] == '-' {
            *pos += 2;
            nodes.push(MathNode::LeftArrow);
            continue;
        }

        // Numbers
        if ch.is_ascii_digit() {
            let start = *pos;
            while *pos < chars.len() && (chars[*pos].is_ascii_digit() || chars[*pos] == '.') {
                *pos += 1;
            }
            let num: String = chars[start..*pos].iter().collect();
            nodes.push(MathNode::Text(num));
            continue;
        }

        // Operators
        if matches!(ch, '+' | '=' | '<' | '>') {
            *pos += 1;
            nodes.push(MathNode::Op(ch.to_string()));
            continue;
        }
        if ch == '-' || ch == '−' {
            *pos += 1;
            // Unary minus at start or after operator/paren vs binary minus
            let unary = nodes.is_empty()
                || matches!(
                    nodes.last(),
                    Some(
                        MathNode::Op(_)
                            | MathNode::Symbol { spaced: true, .. }
                            | MathNode::RightArrow
                            | MathNode::LeftArrow
                            | MathNode::Equilibrium
                    )
                )
                || matches!(nodes.last(), Some(MathNode::Text(t)) if t.ends_with('(') || t.ends_with('['));
            if unary {
                nodes.push(MathNode::Text("-".into()));
            } else {
                nodes.push(MathNode::Op("-".into()));
            }
            continue;
        }

        // Letters: chemical/upright vs single-letter italic variable
        if ch.is_ascii_alphabetic() {
            let start = *pos;
            while *pos < chars.len() && chars[*pos].is_ascii_alphabetic() {
                *pos += 1;
            }
            let word: String = chars[start..*pos].iter().collect();
            if upright_mode || word.len() > 1 {
                nodes.push(MathNode::Text(word));
            } else {
                nodes.push(MathNode::Var(word));
            }
            continue;
        }

        // Any Unicode math/chemistry symbol inside `$...$`
        if let Some(node) = unicode_char_to_math_node(ch) {
            *pos += 1;
            nodes.push(node);
            continue;
        }

        // Punctuation / delimiters
        *pos += 1;
        nodes.push(MathNode::Text(ch.to_string()));
    }

    nodes
}

fn skip_ws(chars: &[char], pos: &mut usize) {
    while *pos < chars.len() && chars[*pos].is_whitespace() {
        *pos += 1;
    }
}

fn parse_latex_arg(chars: &[char], pos: &mut usize, upright: bool) -> Vec<MathNode> {
    skip_ws(chars, pos);
    if *pos >= chars.len() {
        return Vec::new();
    }
    if chars[*pos] == '{' {
        *pos += 1;
        parse_latex_seq(chars, pos, true, upright)
    } else if chars[*pos] == '\\' {
        // Single command as argument (e.g. ^\circ or _\alpha)
        let mut single = Vec::new();
        *pos += 1;
        if *pos < chars.len() {
            if chars[*pos].is_ascii_alphabetic() {
                let start = *pos;
                while *pos < chars.len() && chars[*pos].is_ascii_alphabetic() {
                    *pos += 1;
                }
                let cmd: String = chars[start..*pos].iter().collect();
                handle_latex_command(&cmd, chars, pos, &mut single);
            } else {
                let c = chars[*pos];
                *pos += 1;
                single.push(MathNode::Text(c.to_string()));
            }
        }
        single
    } else {
        let c = chars[*pos];
        *pos += 1;
        if let Some(n) = unicode_char_to_math_node(c) {
            vec![n]
        } else if c.is_ascii_alphabetic() && !upright {
            vec![MathNode::Var(c.to_string())]
        } else {
            vec![MathNode::Text(c.to_string())]
        }
    }
}

fn parse_raw_braced_text(chars: &[char], pos: &mut usize) -> String {
    skip_ws(chars, pos);
    if *pos >= chars.len() {
        return String::new();
    }
    if chars[*pos] != '{' {
        let c = chars[*pos];
        *pos += 1;
        return c.to_string();
    }
    *pos += 1;
    let mut depth = 1usize;
    let mut out = String::new();
    while *pos < chars.len() && depth > 0 {
        let c = chars[*pos];
        *pos += 1;
        match c {
            '{' => {
                depth += 1;
                out.push(c);
            }
            '}' => {
                depth -= 1;
                if depth > 0 {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Parse mhchem-style `\ce{...}` chemistry notation (e.g. `\ce{Pb(NO3)2(aq) + 2NaI(aq) -> PbI2(s)}`).
fn parse_chem_formula(raw: &str) -> Vec<MathNode> {
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    let mut nodes = Vec::new();

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            nodes.push(MathNode::Text(" ".into()));
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            continue;
        }
        if ch == '-' && i + 1 < chars.len() && chars[i + 1] == '>' {
            i += 2;
            nodes.push(MathNode::RightArrow);
            continue;
        }
        if ch == '<' && i + 2 < chars.len() && chars[i + 1] == '=' && chars[i + 2] == '>' {
            i += 3;
            nodes.push(MathNode::Equilibrium);
            continue;
        }
        if ch == '^' {
            i += 1;
            let arg = parse_latex_arg(&chars, &mut i, true);
            nodes.push(MathNode::Sup(arg));
            continue;
        }
        if ch == '_' {
            i += 1;
            let arg = parse_latex_arg(&chars, &mut i, true);
            nodes.push(MathNode::Sub(arg));
            continue;
        }
        if ch.is_ascii_digit() {
            // Digit immediately following a letter or closing paren/bracket is a subscript!
            let prev_is_atom = matches!(
                nodes.last(),
                Some(MathNode::Text(t)) if t.chars().last().is_some_and(|c| c.is_ascii_alphabetic() || c == ')' || c == ']')
            );
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            // Check if followed by charge `+` or `-` (e.g. `2+` or `2-`)
            if prev_is_atom && i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                let sign = chars[i];
                i += 1;
                nodes.push(MathNode::Sup(vec![MathNode::Text(format!("{num}{sign}"))]));
            } else if prev_is_atom {
                nodes.push(MathNode::Sub(vec![MathNode::Text(num)]));
            } else {
                nodes.push(MathNode::Text(num));
            }
            continue;
        }
        if (ch == '+' || ch == '-')
            && matches!(
                nodes.last(),
                Some(MathNode::Text(t)) if t.chars().last().is_some_and(|c| c.is_ascii_alphabetic() || c == ')')
            )
            && (i + 1 >= chars.len()
                || chars[i + 1].is_whitespace()
                || chars[i + 1] == '('
                || chars[i + 1] == ','
                || chars[i + 1] == ';')
        {
            i += 1;
            nodes.push(MathNode::Sup(vec![MathNode::Text(ch.to_string())]));
            continue;
        }
        if matches!(ch, '+' | '=') {
            i += 1;
            nodes.push(MathNode::Op(ch.to_string()));
            continue;
        }
        if let Some(node) = unicode_char_to_math_node(ch) {
            i += 1;
            nodes.push(node);
            continue;
        }
        i += 1;
        if let Some(MathNode::Text(prev)) = nodes.last_mut() {
            prev.push(ch);
        } else {
            nodes.push(MathNode::Text(ch.to_string()));
        }
    }

    nodes
}

fn handle_latex_command(cmd: &str, chars: &[char], pos: &mut usize, nodes: &mut Vec<MathNode>) {
    match cmd {
        "frac" | "dfrac" | "tfrac" => {
            let num = parse_latex_arg(chars, pos, false);
            let den = parse_latex_arg(chars, pos, false);
            nodes.push(MathNode::Frac { num, den });
        }
        "sqrt" => {
            let inner = parse_latex_arg(chars, pos, false);
            nodes.push(MathNode::Sqrt(inner));
        }
        "text" | "mathrm" | "operatorname" | "textrm" | "mbox" => {
            let text = parse_raw_braced_text(chars, pos);
            nodes.push(MathNode::Text(text));
        }
        "mathbf" | "textbf" | "boldsymbol" => {
            let text = parse_raw_braced_text(chars, pos);
            nodes.push(MathNode::Bold(text));
        }
        "ce" => {
            let raw = parse_raw_braced_text(chars, pos);
            nodes.extend(parse_chem_formula(&raw));
        }
        "left" | "right" | "big" | "Big" | "displaystyle" | "limits" => {
            // Structural hints: next delimiter is parsed normally
        }
        "quad" => nodes.push(MathNode::Text("   ".into())),
        "qquad" => nodes.push(MathNode::Text("     ".into())),
        "rightarrow" | "to" | "longrightarrow" => nodes.push(MathNode::RightArrow),
        "leftarrow" | "longleftarrow" => nodes.push(MathNode::LeftArrow),
        "leftrightarrow" | "longleftrightarrow" => nodes.push(MathNode::LeftRightArrow),
        "rightleftharpoons" | "leftrightharpoons" => nodes.push(MathNode::Equilibrium),
        "Rightarrow" | "implies" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xDE,
            unicode: "⇒",
            spaced: true,
        }),
        "Leftarrow" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xDC,
            unicode: "⇐",
            spaced: true,
        }),
        "Leftrightarrow" | "iff" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xDB,
            unicode: "⇔",
            spaced: true,
        }),
        // Operators & relations (PDF Standard 14 Symbol encoding)
        "times" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB4,
            unicode: "×",
            spaced: true,
        }),
        "cdot" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xD7,
            unicode: "·",
            spaced: true,
        }),
        "div" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB8,
            unicode: "÷",
            spaced: true,
        }),
        "pm" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB1,
            unicode: "±",
            spaced: true,
        }),
        "approx" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xBB,
            unicode: "≈",
            spaced: true,
        }),
        "neq" | "ne" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB9,
            unicode: "≠",
            spaced: true,
        }),
        "leq" | "le" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xA3,
            unicode: "≤",
            spaced: true,
        }),
        "geq" | "ge" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB3,
            unicode: "≥",
            spaced: true,
        }),
        "equiv" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xBA,
            unicode: "≡",
            spaced: true,
        }),
        "sim" => nodes.push(MathNode::Symbol {
            pdf_byte: 0x7E,
            unicode: "~",
            spaced: true,
        }),
        "propto" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB5,
            unicode: "∝",
            spaced: true,
        }),
        "infty" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xA5,
            unicode: "∞",
            spaced: false,
        }),
        "partial" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB6,
            unicode: "∂",
            spaced: false,
        }),
        "nabla" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xD1,
            unicode: "∇",
            spaced: false,
        }),
        "sum" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xE5,
            unicode: "∑",
            spaced: false,
        }),
        "prod" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xD5,
            unicode: "∏",
            spaced: false,
        }),
        "int" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xF2,
            unicode: "∫",
            spaced: false,
        }),
        "degree" | "circ" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xB0,
            unicode: "°",
            spaced: false,
        }),
        "forall" => nodes.push(MathNode::Symbol {
            pdf_byte: 0x22,
            unicode: "∀",
            spaced: false,
        }),
        "exists" => nodes.push(MathNode::Symbol {
            pdf_byte: 0x24,
            unicode: "∃",
            spaced: false,
        }),
        "in" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xCE,
            unicode: "∈",
            spaced: true,
        }),
        "notin" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xCF,
            unicode: "∉",
            spaced: true,
        }),
        "subset" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xCC,
            unicode: "⊂",
            spaced: true,
        }),
        "subseteq" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xCD,
            unicode: "⊆",
            spaced: true,
        }),
        "cup" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xC8,
            unicode: "∪",
            spaced: true,
        }),
        "cap" => nodes.push(MathNode::Symbol {
            pdf_byte: 0xC7,
            unicode: "∩",
            spaced: true,
        }),
        "checkmark" => nodes.push(MathNode::Checkmark),
        // Greek lowercase (PDF Standard 14 Symbol encoding)
        "alpha" => nodes.push(MathNode::Symbol {
            pdf_byte: b'a',
            unicode: "α",
            spaced: false,
        }),
        "beta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'b',
            unicode: "β",
            spaced: false,
        }),
        "gamma" => nodes.push(MathNode::Symbol {
            pdf_byte: b'g',
            unicode: "γ",
            spaced: false,
        }),
        "delta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'd',
            unicode: "δ",
            spaced: false,
        }),
        "epsilon" | "varepsilon" => nodes.push(MathNode::Symbol {
            pdf_byte: b'e',
            unicode: "ε",
            spaced: false,
        }),
        "zeta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'z',
            unicode: "ζ",
            spaced: false,
        }),
        "eta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'h',
            unicode: "η",
            spaced: false,
        }),
        "theta" | "vartheta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'q',
            unicode: "θ",
            spaced: false,
        }),
        "iota" => nodes.push(MathNode::Symbol {
            pdf_byte: b'i',
            unicode: "ι",
            spaced: false,
        }),
        "kappa" => nodes.push(MathNode::Symbol {
            pdf_byte: b'k',
            unicode: "κ",
            spaced: false,
        }),
        "lambda" => nodes.push(MathNode::Symbol {
            pdf_byte: b'l',
            unicode: "λ",
            spaced: false,
        }),
        "mu" => nodes.push(MathNode::Symbol {
            pdf_byte: b'm',
            unicode: "μ",
            spaced: false,
        }),
        "nu" => nodes.push(MathNode::Symbol {
            pdf_byte: b'n',
            unicode: "ν",
            spaced: false,
        }),
        "xi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'x',
            unicode: "ξ",
            spaced: false,
        }),
        "pi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'p',
            unicode: "π",
            spaced: false,
        }),
        "rho" => nodes.push(MathNode::Symbol {
            pdf_byte: b'r',
            unicode: "ρ",
            spaced: false,
        }),
        "sigma" => nodes.push(MathNode::Symbol {
            pdf_byte: b's',
            unicode: "σ",
            spaced: false,
        }),
        "tau" => nodes.push(MathNode::Symbol {
            pdf_byte: b't',
            unicode: "τ",
            spaced: false,
        }),
        "upsilon" => nodes.push(MathNode::Symbol {
            pdf_byte: b'u',
            unicode: "υ",
            spaced: false,
        }),
        "phi" | "varphi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'f',
            unicode: "φ",
            spaced: false,
        }),
        "chi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'c',
            unicode: "χ",
            spaced: false,
        }),
        "psi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'y',
            unicode: "ψ",
            spaced: false,
        }),
        "omega" => nodes.push(MathNode::Symbol {
            pdf_byte: b'w',
            unicode: "ω",
            spaced: false,
        }),
        // Greek uppercase
        "Gamma" => nodes.push(MathNode::Symbol {
            pdf_byte: b'G',
            unicode: "Γ",
            spaced: false,
        }),
        "Delta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'D',
            unicode: "Δ",
            spaced: false,
        }),
        "Theta" => nodes.push(MathNode::Symbol {
            pdf_byte: b'Q',
            unicode: "Θ",
            spaced: false,
        }),
        "Lambda" => nodes.push(MathNode::Symbol {
            pdf_byte: b'L',
            unicode: "Λ",
            spaced: false,
        }),
        "Xi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'X',
            unicode: "Ξ",
            spaced: false,
        }),
        "Pi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'P',
            unicode: "Π",
            spaced: false,
        }),
        "Sigma" => nodes.push(MathNode::Symbol {
            pdf_byte: b'S',
            unicode: "Σ",
            spaced: false,
        }),
        "Phi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'F',
            unicode: "Φ",
            spaced: false,
        }),
        "Psi" => nodes.push(MathNode::Symbol {
            pdf_byte: b'Y',
            unicode: "Ψ",
            spaced: false,
        }),
        "Omega" => nodes.push(MathNode::Symbol {
            pdf_byte: b'W',
            unicode: "Ω",
            spaced: false,
        }),
        // Common upright function names
        "sin" | "cos" | "tan" | "log" | "ln" | "exp" | "lim" | "max" | "min" | "pH" | "pOH" => {
            nodes.push(MathNode::Text(cmd.to_string()));
        }
        other => nodes.push(MathNode::Text(other.to_string())),
    }
}

/// Map a raw Unicode math/chemistry/Greek character to a vector `MathNode`.
pub fn unicode_char_to_math_node(ch: char) -> Option<MathNode> {
    if let Some(sub) = unicode_subscript_char(ch) {
        return Some(MathNode::Sub(vec![MathNode::Text(sub.to_string())]));
    }
    if let Some(sup) = unicode_superscript_char(ch) {
        return Some(MathNode::Sup(vec![MathNode::Text(sup.to_string())]));
    }
    match ch {
        '→' | '⟶' => Some(MathNode::RightArrow),
        '←' | '⟵' => Some(MathNode::LeftArrow),
        '↔' | '⟷' => Some(MathNode::LeftRightArrow),
        '⇌' | '⇄' => Some(MathNode::Equilibrium),
        '✓' | '✔' => Some(MathNode::Checkmark),
        '−' => Some(MathNode::Text("-".into())),
        '⇒' => Some(MathNode::Symbol {
            pdf_byte: 0xDE,
            unicode: "⇒",
            spaced: false,
        }),
        '⇐' => Some(MathNode::Symbol {
            pdf_byte: 0xDC,
            unicode: "⇐",
            spaced: false,
        }),
        '⇔' => Some(MathNode::Symbol {
            pdf_byte: 0xDB,
            unicode: "⇔",
            spaced: false,
        }),
        '≈' => Some(MathNode::Symbol {
            pdf_byte: 0xBB,
            unicode: "≈",
            spaced: false,
        }),
        '≠' => Some(MathNode::Symbol {
            pdf_byte: 0xB9,
            unicode: "≠",
            spaced: false,
        }),
        '≤' => Some(MathNode::Symbol {
            pdf_byte: 0xA3,
            unicode: "≤",
            spaced: false,
        }),
        '≥' => Some(MathNode::Symbol {
            pdf_byte: 0xB3,
            unicode: "≥",
            spaced: false,
        }),
        '≡' => Some(MathNode::Symbol {
            pdf_byte: 0xBA,
            unicode: "≡",
            spaced: false,
        }),
        '±' => Some(MathNode::Symbol {
            pdf_byte: 0xB1,
            unicode: "±",
            spaced: false,
        }),
        '×' => Some(MathNode::Symbol {
            pdf_byte: 0xB4,
            unicode: "×",
            spaced: false,
        }),
        '÷' => Some(MathNode::Symbol {
            pdf_byte: 0xB8,
            unicode: "÷",
            spaced: false,
        }),
        '∞' => Some(MathNode::Symbol {
            pdf_byte: 0xA5,
            unicode: "∞",
            spaced: false,
        }),
        '∂' => Some(MathNode::Symbol {
            pdf_byte: 0xB6,
            unicode: "∂",
            spaced: false,
        }),
        '∇' => Some(MathNode::Symbol {
            pdf_byte: 0xD1,
            unicode: "∇",
            spaced: false,
        }),
        '∑' => Some(MathNode::Symbol {
            pdf_byte: 0xE5,
            unicode: "∑",
            spaced: false,
        }),
        '∏' => Some(MathNode::Symbol {
            pdf_byte: 0xD5,
            unicode: "∏",
            spaced: false,
        }),
        '∫' => Some(MathNode::Symbol {
            pdf_byte: 0xF2,
            unicode: "∫",
            spaced: false,
        }),
        '√' => Some(MathNode::Symbol {
            pdf_byte: 0xD6,
            unicode: "√",
            spaced: false,
        }),
        'α' => Some(MathNode::Symbol {
            pdf_byte: b'a',
            unicode: "α",
            spaced: false,
        }),
        'β' => Some(MathNode::Symbol {
            pdf_byte: b'b',
            unicode: "β",
            spaced: false,
        }),
        'γ' => Some(MathNode::Symbol {
            pdf_byte: b'g',
            unicode: "γ",
            spaced: false,
        }),
        'δ' => Some(MathNode::Symbol {
            pdf_byte: b'd',
            unicode: "δ",
            spaced: false,
        }),
        'ε' | 'ϵ' => Some(MathNode::Symbol {
            pdf_byte: b'e',
            unicode: "ε",
            spaced: false,
        }),
        'ζ' => Some(MathNode::Symbol {
            pdf_byte: b'z',
            unicode: "ζ",
            spaced: false,
        }),
        'η' => Some(MathNode::Symbol {
            pdf_byte: b'h',
            unicode: "η",
            spaced: false,
        }),
        'θ' => Some(MathNode::Symbol {
            pdf_byte: b'q',
            unicode: "θ",
            spaced: false,
        }),
        'κ' => Some(MathNode::Symbol {
            pdf_byte: b'k',
            unicode: "κ",
            spaced: false,
        }),
        'λ' => Some(MathNode::Symbol {
            pdf_byte: b'l',
            unicode: "λ",
            spaced: false,
        }),
        'μ' => Some(MathNode::Symbol {
            pdf_byte: b'm',
            unicode: "μ",
            spaced: false,
        }),
        'ν' => Some(MathNode::Symbol {
            pdf_byte: b'n',
            unicode: "ν",
            spaced: false,
        }),
        'ξ' => Some(MathNode::Symbol {
            pdf_byte: b'x',
            unicode: "ξ",
            spaced: false,
        }),
        'π' => Some(MathNode::Symbol {
            pdf_byte: b'p',
            unicode: "π",
            spaced: false,
        }),
        'ρ' => Some(MathNode::Symbol {
            pdf_byte: b'r',
            unicode: "ρ",
            spaced: false,
        }),
        'σ' => Some(MathNode::Symbol {
            pdf_byte: b's',
            unicode: "σ",
            spaced: false,
        }),
        'τ' => Some(MathNode::Symbol {
            pdf_byte: b't',
            unicode: "τ",
            spaced: false,
        }),
        'φ' | 'ϕ' => Some(MathNode::Symbol {
            pdf_byte: b'f',
            unicode: "φ",
            spaced: false,
        }),
        'χ' => Some(MathNode::Symbol {
            pdf_byte: b'c',
            unicode: "χ",
            spaced: false,
        }),
        'ψ' => Some(MathNode::Symbol {
            pdf_byte: b'y',
            unicode: "ψ",
            spaced: false,
        }),
        'ω' => Some(MathNode::Symbol {
            pdf_byte: b'w',
            unicode: "ω",
            spaced: false,
        }),
        'Γ' => Some(MathNode::Symbol {
            pdf_byte: b'G',
            unicode: "Γ",
            spaced: false,
        }),
        'Δ' => Some(MathNode::Symbol {
            pdf_byte: b'D',
            unicode: "Δ",
            spaced: false,
        }),
        'Θ' => Some(MathNode::Symbol {
            pdf_byte: b'Q',
            unicode: "Θ",
            spaced: false,
        }),
        'Λ' => Some(MathNode::Symbol {
            pdf_byte: b'L',
            unicode: "Λ",
            spaced: false,
        }),
        'Π' => Some(MathNode::Symbol {
            pdf_byte: b'P',
            unicode: "Π",
            spaced: false,
        }),
        'Σ' => Some(MathNode::Symbol {
            pdf_byte: b'S',
            unicode: "Σ",
            spaced: false,
        }),
        'Φ' => Some(MathNode::Symbol {
            pdf_byte: b'F',
            unicode: "Φ",
            spaced: false,
        }),
        'Ψ' => Some(MathNode::Symbol {
            pdf_byte: b'Y',
            unicode: "Ψ",
            spaced: false,
        }),
        'Ω' => Some(MathNode::Symbol {
            pdf_byte: b'W',
            unicode: "Ω",
            spaced: false,
        }),
        _ => None,
    }
}

fn unicode_subscript_char(ch: char) -> Option<char> {
    match ch {
        '₀' => Some('0'),
        '₁' => Some('1'),
        '₂' => Some('2'),
        '₃' => Some('3'),
        '₄' => Some('4'),
        '₅' => Some('5'),
        '₆' => Some('6'),
        '₇' => Some('7'),
        '₈' => Some('8'),
        '₉' => Some('9'),
        '₊' => Some('+'),
        '₋' => Some('-'),
        '₌' => Some('='),
        '₍' => Some('('),
        '₎' => Some(')'),
        'ₐ' => Some('a'),
        'ₑ' => Some('e'),
        'ₒ' => Some('o'),
        'ₓ' => Some('x'),
        'ᵢ' => Some('i'),
        'ⱼ' => Some('j'),
        'ₙ' => Some('n'),
        'ₘ' => Some('m'),
        'ₚ' => Some('p'),
        'ₛ' => Some('s'),
        'ₜ' => Some('t'),
        _ => None,
    }
}

fn unicode_superscript_char(ch: char) -> Option<char> {
    match ch {
        '⁰' => Some('0'),
        '¹' => Some('1'),
        '²' => Some('2'),
        '³' => Some('3'),
        '⁴' => Some('4'),
        '⁵' => Some('5'),
        '⁶' => Some('6'),
        '⁷' => Some('7'),
        '⁸' => Some('8'),
        '⁹' => Some('9'),
        '⁺' => Some('+'),
        '⁻' => Some('-'),
        '⁼' => Some('='),
        '⁽' => Some('('),
        '⁾' => Some(')'),
        'ⁿ' => Some('n'),
        'ⁱ' => Some('i'),
        _ => None,
    }
}

/* ========================================================================== */
/* Rich Prose + Inline Math Tokenizer (for PDF line rendering)                */
/* ========================================================================== */

/// Parse a string containing Markdown inline formatting (`**bold**`, `*italic*`,
/// `` `code` ``), inline LaTeX (`$...$` / `\(...\)`), and raw Unicode math/chem
/// characters (`H₂O`, `SO₄²⁻`, `δ⁺`, `⇌`, `−2`, `≈`) into renderable `MathNode`s.
pub fn parse_rich_inline(text: &str, default_bold: bool, default_italic: bool) -> Vec<MathNode> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut nodes = Vec::new();
    let mut buf = String::new();

    let flush = |buf: &mut String, nodes: &mut Vec<MathNode>| {
        if !buf.is_empty() {
            let s = std::mem::take(buf);
            if default_bold {
                nodes.push(MathNode::Bold(s));
            } else if default_italic {
                nodes.push(MathNode::Var(s));
            } else {
                nodes.push(MathNode::Text(s));
            }
        }
    };

    while i < chars.len() {
        // Inline LaTeX: $...$ (but not $$ and not currency like `$10` followed by space/punctuation without closing `$`)
        if chars[i] == '$' && (i + 1 < chars.len() && chars[i + 1] != '$') {
            if let Some(end) = find_inline_dollar_end(&chars, i + 1) {
                flush(&mut buf, &mut nodes);
                let inner: String = chars[i + 1..end].iter().collect();
                nodes.extend(parse_latex(&inner));
                i = end + 1;
                continue;
            }
        }
        // Inline LaTeX: \(...\)
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1] == '(' {
            if let Some(end) = find_backslash_paren_end(&chars, i + 2) {
                flush(&mut buf, &mut nodes);
                let inner: String = chars[i + 2..end].iter().collect();
                nodes.extend(parse_latex(&inner));
                i = end + 2;
                continue;
            }
        }
        // Inline code: `...`
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                flush(&mut buf, &mut nodes);
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                nodes.push(MathNode::Mono(code));
                i += end + 2;
                continue;
            }
        }
        // Bold: **...**
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_double_star(&chars, i + 2) {
                flush(&mut buf, &mut nodes);
                let inner: String = chars[i + 2..end].iter().collect();
                nodes.extend(parse_rich_inline(&inner, true, default_italic));
                i = end + 2;
                continue;
            }
        }
        // Italic: *...*
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] != ' ' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '*') {
                if end > 0 {
                    flush(&mut buf, &mut nodes);
                    let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                    nodes.extend(parse_rich_inline(&inner, default_bold, true));
                    i += end + 2;
                    continue;
                }
            }
        }
        // ASCII reaction arrows `->` and `<=>` in prose
        if chars[i] == '-' && i + 1 < chars.len() && chars[i + 1] == '>' {
            flush(&mut buf, &mut nodes);
            nodes.push(MathNode::RightArrow);
            i += 2;
            continue;
        }
        if chars[i] == '<' && i + 2 < chars.len() && chars[i + 1] == '=' && chars[i + 2] == '>' {
            flush(&mut buf, &mut nodes);
            nodes.push(MathNode::Equilibrium);
            i += 3;
            continue;
        }

        // Consecutive Unicode subscripts/superscripts grouped cleanly (e.g. `SO₄²⁻` -> Sub("4") + Sup("2-"))
        if unicode_subscript_char(chars[i]).is_some() {
            flush(&mut buf, &mut nodes);
            let mut sub_str = String::new();
            while i < chars.len() {
                if let Some(c) = unicode_subscript_char(chars[i]) {
                    sub_str.push(c);
                    i += 1;
                } else {
                    break;
                }
            }
            // Check if immediately followed by superscripts (e.g. `SO₄²⁻`)
            let mut sup_str = String::new();
            while i < chars.len() {
                if let Some(c) = unicode_superscript_char(chars[i]) {
                    sup_str.push(c);
                    i += 1;
                } else {
                    break;
                }
            }
            if !sup_str.is_empty() {
                nodes.push(MathNode::SubSup {
                    sub: vec![MathNode::Text(sub_str)],
                    sup: vec![MathNode::Text(sup_str)],
                });
            } else {
                nodes.push(MathNode::Sub(vec![MathNode::Text(sub_str)]));
            }
            continue;
        }
        if unicode_superscript_char(chars[i]).is_some() {
            flush(&mut buf, &mut nodes);
            let mut sup_str = String::new();
            while i < chars.len() {
                if let Some(c) = unicode_superscript_char(chars[i]) {
                    sup_str.push(c);
                    i += 1;
                } else {
                    break;
                }
            }
            nodes.push(MathNode::Sup(vec![MathNode::Text(sup_str)]));
            continue;
        }

        // Other Unicode math/Greek/arrow symbols
        if let Some(node) = unicode_char_to_math_node(chars[i]) {
            flush(&mut buf, &mut nodes);
            nodes.push(node);
            i += 1;
            continue;
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush(&mut buf, &mut nodes);
    nodes
}

fn find_inline_dollar_end(chars: &[char], start: usize) -> Option<usize> {
    if start >= chars.len() || chars[start].is_whitespace() {
        return None;
    }
    let mut j = start;
    while j < chars.len() {
        if chars[j] == '$' && (j == start || chars[j - 1] != '\\') {
            if j > start && !chars[j - 1].is_whitespace() {
                return Some(j);
            }
            return None;
        }
        if chars[j] == '\n' {
            return None;
        }
        j += 1;
    }
    None
}

fn find_backslash_paren_end(chars: &[char], start: usize) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == '\\' && chars[j + 1] == ')' {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn find_double_star(chars: &[char], start: usize) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == '*' && chars[j + 1] == '*' {
            return Some(j);
        }
        j += 1;
    }
    None
}

/* ========================================================================== */
/* PDF Vector Measurement & Drawing                                           */
/* ========================================================================== */

/// Width, ascent above baseline, and descent below baseline (in PDF points).
#[derive(Debug, Clone, Copy)]
pub struct MathMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

fn char_width_pt(ch: char, size: f32, bold: bool, mono: bool) -> f32 {
    if mono {
        return size * 0.60;
    }
    // Standard 14 PDF Type1 AFM advance widths (in 1/1000 em) for Helvetica / Helvetica-Bold.
    let w_1000 = if bold {
        match ch {
            ' ' => 278,
            '!' => 333,
            '"' => 474,
            '#' => 556,
            '$' => 556,
            '%' => 889,
            '&' => 722,
            '\'' => 238,
            '(' | ')' => 333,
            '*' => 389,
            '+' => 584,
            ',' => 278,
            '-' => 333,
            '.' => 278,
            '/' => 278,
            '0'..='9' => 556,
            ':' | ';' => 333,
            '<' | '=' | '>' => 584,
            '?' => 611,
            '@' => 975,
            'A' | 'B' | 'C' | 'D' => 722,
            'E' => 667,
            'F' => 611,
            'G' => 778,
            'H' => 722,
            'I' => 278,
            'J' => 556,
            'K' => 722,
            'L' => 611,
            'M' => 833,
            'N' | 'O' => 722,
            'P' => 667,
            'Q' => 778,
            'R' => 722,
            'S' => 667,
            'T' => 611,
            'U' => 722,
            'V' => 667,
            'W' => 944,
            'X' | 'Y' => 667,
            'Z' => 611,
            '[' => 333,
            '\\' => 278,
            ']' => 333,
            '^' => 584,
            '_' => 556,
            '`' => 333,
            'a' => 556,
            'b' => 611,
            'c' => 556,
            'd' | 'e' => 611,
            'f' => 333,
            'g' | 'h' => 611,
            'i' | 'j' => 278,
            'k' => 556,
            'l' => 278,
            'm' => 889,
            'n' | 'o' | 'p' | 'q' => 611,
            'r' => 389,
            's' => 556,
            't' => 333,
            'u' => 611,
            'v' => 556,
            'w' => 778,
            'x' | 'y' => 556,
            'z' => 500,
            '{' | '}' => 389,
            '|' => 280,
            '~' => 584,
            '–' => 556,
            '—' => 1000,
            '•' => 350,
            '−' => 584,
            'ø' => 611,
            'Ø' => 778,
            '°' => 400,
            '±' => 584,
            '×' => 584,
            '÷' => 584,
            '‘' | '’' => 278,
            '“' | '”' => 500,
            '…' => 1000,
            _ => 556,
        }
    } else {
        match ch {
            ' ' => 278,
            '!' => 278,
            '"' => 355,
            '#' | '$' => 556,
            '%' => 889,
            '&' => 667,
            '\'' => 191,
            '(' | ')' => 333,
            '*' => 389,
            '+' => 584,
            ',' => 278,
            '-' => 333,
            '.' | '/' => 278,
            '0'..='9' => 556,
            ':' | ';' => 278,
            '<' | '=' | '>' => 584,
            '?' => 556,
            '@' => 1015,
            'A' | 'B' => 667,
            'C' | 'D' => 722,
            'E' => 667,
            'F' => 611,
            'G' => 778,
            'H' => 722,
            'I' => 278,
            'J' => 500,
            'K' => 667,
            'L' => 556,
            'M' => 833,
            'N' => 722,
            'O' => 778,
            'P' => 667,
            'Q' => 778,
            'R' => 722,
            'S' => 667,
            'T' => 611,
            'U' => 722,
            'V' => 667,
            'W' => 944,
            'X' | 'Y' => 667,
            'Z' => 611,
            '[' | '\\' | ']' => 278,
            '^' => 469,
            '_' => 556,
            '`' => 333,
            'a' | 'b' => 556,
            'c' => 500,
            'd' | 'e' => 556,
            'f' => 278,
            'g' | 'h' => 556,
            'i' | 'j' => 222,
            'k' => 500,
            'l' => 222,
            'm' => 833,
            'n' | 'o' | 'p' | 'q' => 556,
            'r' => 333,
            's' => 500,
            't' => 278,
            'u' => 556,
            'v' => 500,
            'w' => 722,
            'x' | 'y' => 500,
            'z' => 500,
            '{' | '}' => 334,
            '|' => 260,
            '~' => 584,
            '–' => 556,
            '—' => 1000,
            '•' => 350,
            '−' => 584,
            'ø' => 556,
            'Ø' => 778,
            '°' => 400,
            '±' => 584,
            '×' => 584,
            '÷' => 584,
            '‘' | '’' => 222,
            '“' | '”' => 333,
            '…' => 1000,
            _ => 556,
        }
    };
    size * (w_1000 as f32 / 1000.0)
}

fn str_width_pt(s: &str, size: f32, bold: bool, mono: bool) -> f32 {
    s.chars().map(|c| char_width_pt(c, size, bold, mono)).sum()
}

/// Measure a sequence of `MathNode`s at the given font size (points).
pub fn measure_nodes(nodes: &[MathNode], size: f32) -> MathMetrics {
    let mut width = 0.0f32;
    let mut ascent = size * 0.80;
    let mut descent = size * 0.25;

    for node in nodes {
        let m = measure_node(node, size);
        width += m.width;
        ascent = ascent.max(m.ascent);
        descent = descent.max(m.descent);
    }

    MathMetrics {
        width,
        ascent,
        descent,
    }
}

fn measure_node(node: &MathNode, size: f32) -> MathMetrics {
    match node {
        MathNode::Text(s) => MathMetrics {
            width: str_width_pt(s, size, false, false),
            ascent: size * 0.80,
            descent: size * 0.22,
        },
        MathNode::Var(s) => MathMetrics {
            width: str_width_pt(s, size, false, false),
            ascent: size * 0.80,
            descent: size * 0.22,
        },
        MathNode::Bold(s) => MathMetrics {
            width: str_width_pt(s, size, true, false),
            ascent: size * 0.82,
            descent: size * 0.22,
        },
        MathNode::Mono(s) => MathMetrics {
            width: str_width_pt(s, size * 0.92, false, true),
            ascent: size * 0.80,
            descent: size * 0.22,
        },
        MathNode::Op(s) => MathMetrics {
            width: str_width_pt(s, size, false, false) + size * 0.42,
            ascent: size * 0.80,
            descent: size * 0.22,
        },
        MathNode::Symbol { spaced, .. } => MathMetrics {
            width: size * if *spaced { 0.96 } else { 0.60 },
            ascent: size * 0.82,
            descent: size * 0.22,
        },
        MathNode::Sup(inner) => {
            let m = measure_nodes(inner, size * 0.68);
            MathMetrics {
                width: m.width + size * 0.06,
                ascent: m.ascent + size * 0.36,
                descent: size * 0.20,
            }
        }
        MathNode::Sub(inner) => {
            let m = measure_nodes(inner, size * 0.68);
            MathMetrics {
                width: m.width + size * 0.06,
                ascent: size * 0.78,
                descent: m.descent + size * 0.24,
            }
        }
        MathNode::SubSup { sub, sup } => {
            let ms = measure_nodes(sub, size * 0.66);
            let mp = measure_nodes(sup, size * 0.66);
            MathMetrics {
                width: ms.width.max(mp.width) + size * 0.08,
                ascent: mp.ascent + size * 0.36,
                descent: ms.descent + size * 0.24,
            }
        }
        MathNode::Frac { num, den } => {
            let mn = measure_nodes(num, size * 0.80);
            let md = measure_nodes(den, size * 0.80);
            let w = mn.width.max(md.width) + size * 0.44;
            MathMetrics {
                width: w,
                ascent: size * 0.32 + mn.ascent + mn.descent + size * 0.16,
                descent: md.ascent + md.descent + size * 0.16 - size * 0.24,
            }
        }
        MathNode::Sqrt(inner) => {
            let m = measure_nodes(inner, size);
            MathMetrics {
                width: m.width + size * 0.78,
                ascent: m.ascent + size * 0.26,
                descent: m.descent,
            }
        }
        MathNode::RightArrow | MathNode::LeftArrow | MathNode::LeftRightArrow => MathMetrics {
            width: size * 1.45,
            ascent: size * 0.80,
            descent: size * 0.22,
        },
        MathNode::Equilibrium => MathMetrics {
            width: size * 1.55,
            ascent: size * 0.82,
            descent: size * 0.22,
        },
        MathNode::Checkmark => MathMetrics {
            width: size * 0.85,
            ascent: size * 0.80,
            descent: size * 0.20,
        },
    }
}

/// Merge adjacent same-style text runs so PDF viewers handle glyph positioning
/// and kerning natively within each contiguous run instead of splitting words.
fn coalesce_text_nodes(nodes: &[MathNode]) -> Vec<MathNode> {
    let mut merged: Vec<MathNode> = Vec::with_capacity(nodes.len());
    for node in nodes {
        match (merged.last_mut(), node) {
            (Some(MathNode::Text(prev)), MathNode::Text(next)) => prev.push_str(next),
            (Some(MathNode::Bold(prev)), MathNode::Bold(next)) => prev.push_str(next),
            (Some(MathNode::Var(prev)), MathNode::Var(next)) => prev.push_str(next),
            (Some(MathNode::Mono(prev)), MathNode::Mono(next)) => prev.push_str(next),
            _ => merged.push(node.clone()),
        }
    }
    merged
}

/// Render a sequence of `MathNode`s into a PDF content stream at baseline `(x, y)`.
/// Returns the final x-coordinate after drawing.
pub fn draw_nodes_pdf(
    stream: &mut String,
    mut x: f32,
    y: f32,
    nodes: &[MathNode],
    size: f32,
    rgb: (f32, f32, f32),
) -> f32 {
    let merged = coalesce_text_nodes(nodes);
    for node in &merged {
        x = draw_node_pdf(stream, x, y, node, size, rgb);
    }
    x
}

fn draw_node_pdf(
    stream: &mut String,
    x: f32,
    y: f32,
    node: &MathNode,
    size: f32,
    rgb: (f32, f32, f32),
) -> f32 {
    let m = measure_node(node, size);
    match node {
        MathNode::Text(s) => {
            emit_pdf_text(stream, "F1", size, x, y, rgb, &pdf_escape_winansi(s));
        }
        MathNode::Var(s) => {
            emit_pdf_text(stream, "F3", size, x, y, rgb, &pdf_escape_winansi(s));
        }
        MathNode::Bold(s) => {
            emit_pdf_text(stream, "F2", size, x, y, rgb, &pdf_escape_winansi(s));
        }
        MathNode::Mono(s) => {
            emit_pdf_text(stream, "F4", size * 0.92, x, y, rgb, &pdf_escape_winansi(s));
        }
        MathNode::Op(s) => {
            emit_pdf_text(
                stream,
                "F1",
                size,
                x + size * 0.21,
                y,
                rgb,
                &pdf_escape_winansi(s),
            );
        }
        MathNode::Symbol {
            pdf_byte, spaced, ..
        } => {
            let offset = if *spaced { size * 0.18 } else { 0.0 };
            let oct = format!("\\{:03o}", pdf_byte);
            emit_pdf_text(stream, "F5", size, x + offset, y, rgb, &oct);
        }
        MathNode::Sup(inner) => {
            draw_nodes_pdf(
                stream,
                x + size * 0.02,
                y + size * 0.36,
                inner,
                size * 0.68,
                rgb,
            );
        }
        MathNode::Sub(inner) => {
            draw_nodes_pdf(
                stream,
                x + size * 0.02,
                y - size * 0.22,
                inner,
                size * 0.68,
                rgb,
            );
        }
        MathNode::SubSup { sub, sup } => {
            draw_nodes_pdf(
                stream,
                x + size * 0.02,
                y - size * 0.22,
                sub,
                size * 0.66,
                rgb,
            );
            draw_nodes_pdf(
                stream,
                x + size * 0.02,
                y + size * 0.36,
                sup,
                size * 0.66,
                rgb,
            );
        }
        MathNode::Frac { num, den } => {
            let frac_size = size * 0.80;
            let mn = measure_nodes(num, frac_size);
            let md = measure_nodes(den, frac_size);
            let bar_y = y + size * 0.28;
            let pad = size * 0.12;
            let bar_x0 = x + pad;
            let bar_x1 = x + m.width - pad;

            // Horizontal fraction bar (vinculum)
            stream.push_str(&format!(
                "q 0.65 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2, bar_x0, bar_y, bar_x1, bar_y
            ));
            // Numerator centered above bar
            let nx = x + (m.width - mn.width) / 2.0;
            let ny = bar_y + size * 0.16 + mn.descent;
            draw_nodes_pdf(stream, nx, ny, num, frac_size, rgb);
            // Denominator centered below bar
            let dx = x + (m.width - md.width) / 2.0;
            let dy = bar_y - size * 0.16 - md.ascent;
            draw_nodes_pdf(stream, dx, dy, den, frac_size, rgb);
        }
        MathNode::Sqrt(inner) => {
            let inner_m = measure_nodes(inner, size);
            let top_y = y + inner_m.ascent + size * 0.18;
            let bot_y = y - size * 0.12;
            let x0 = x + size * 0.08;
            let x1 = x + size * 0.22;
            let x2 = x + size * 0.38;
            let x3 = x + size * 0.62;
            let x4 = x3 + inner_m.width + size * 0.10;
            stream.push_str(&format!(
                "q 0.75 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2,
                x0, y + size * 0.30,
                x1, y + size * 0.36,
                x2, bot_y,
                x3, top_y,
                x4, top_y
            ));
            draw_nodes_pdf(stream, x3 + size * 0.04, y, inner, size, rgb);
        }
        MathNode::RightArrow => {
            let cy = y + size * 0.30;
            let x0 = x + size * 0.20;
            let x1 = x + m.width - size * 0.20;
            let ah = size * 0.22;
            stream.push_str(&format!(
                "q 0.75 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2,
                x0, cy, x1, cy,
                x1 - ah, cy + ah * 0.72, x1, cy, x1 - ah, cy - ah * 0.72
            ));
        }
        MathNode::LeftArrow => {
            let cy = y + size * 0.30;
            let x0 = x + size * 0.20;
            let x1 = x + m.width - size * 0.20;
            let ah = size * 0.22;
            stream.push_str(&format!(
                "q 0.75 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2,
                x0, cy, x1, cy,
                x0 + ah, cy + ah * 0.72, x0, cy, x0 + ah, cy - ah * 0.72
            ));
        }
        MathNode::LeftRightArrow => {
            let cy = y + size * 0.30;
            let x0 = x + size * 0.20;
            let x1 = x + m.width - size * 0.20;
            let ah = size * 0.20;
            stream.push_str(&format!(
                "q 0.75 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2,
                x0, cy, x1, cy,
                x0 + ah, cy + ah * 0.72, x0, cy, x0 + ah, cy - ah * 0.72,
                x1 - ah, cy + ah * 0.72, x1, cy, x1 - ah, cy - ah * 0.72
            ));
        }
        MathNode::Equilibrium => {
            let y_top = y + size * 0.38;
            let y_bot = y + size * 0.20;
            let x0 = x + size * 0.20;
            let x1 = x + m.width - size * 0.20;
            let ah = size * 0.22;
            // Upper right-pointing harpoon + lower left-pointing harpoon
            stream.push_str(&format!(
                "q 0.70 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0, rgb.1, rgb.2,
                x0, y_top, x1, y_top, x1 - ah, y_top + ah * 0.75,
                x1, y_bot, x0, y_bot, x0 + ah, y_bot - ah * 0.75
            ));
        }
        MathNode::Checkmark => {
            let x0 = x + size * 0.10;
            let x1 = x + size * 0.34;
            let x2 = x + size * 0.76;
            stream.push_str(&format!(
                "q 0.95 w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                rgb.0,
                rgb.1,
                rgb.2,
                x0,
                y + size * 0.32,
                x1,
                y + size * 0.08,
                x2,
                y + size * 0.68
            ));
        }
    }
    x + m.width
}

fn emit_pdf_text(
    stream: &mut String,
    font_tag: &str,
    size: f32,
    x: f32,
    y: f32,
    rgb: (f32, f32, f32),
    escaped_text: &str,
) {
    if escaped_text.is_empty() {
        return;
    }
    stream.push_str(&format!(
        "BT /{} {:.1} Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
        font_tag, size, rgb.0, rgb.1, rgb.2, x, y, escaped_text
    ));
}

/// Escape text for PDF WinAnsi Type1 fonts (after Unicode math/chem nodes have already been extracted).
pub fn pdf_escape_winansi(text: &str) -> String {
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
            '−' => out.push('-'),
            c if (c as u32) >= 0x20 && (c as u32) <= 0x7E => out.push(c),
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            _ => out.push(' '),
        }
    }
    out
}

/// Word-wrap rich inline `MathNode`s into visual lines that fit within `max_width` PDF points.
pub fn wrap_rich_nodes(nodes: &[MathNode], size: f32, max_width: f32) -> Vec<Vec<MathNode>> {
    // First split Text/Bold/Var/Mono nodes on spaces into word-level tokens
    let mut tokens: Vec<(Vec<MathNode>, bool)> = Vec::new(); // (nodes_in_word, is_space)
    let mut current_word: Vec<MathNode> = Vec::new();

    let flush_word = |current_word: &mut Vec<MathNode>, tokens: &mut Vec<(Vec<MathNode>, bool)>| {
        if !current_word.is_empty() {
            tokens.push((std::mem::take(current_word), false));
        }
    };

    for node in nodes {
        match node {
            MathNode::Text(s) | MathNode::Bold(s) | MathNode::Var(s) | MathNode::Mono(s) => {
                let make = |part: String| match node {
                    MathNode::Text(_) => MathNode::Text(part),
                    MathNode::Bold(_) => MathNode::Bold(part),
                    MathNode::Var(_) => MathNode::Var(part),
                    MathNode::Mono(_) => MathNode::Mono(part),
                    _ => unreachable!(),
                };
                let mut piece = String::new();
                for ch in s.chars() {
                    if ch.is_whitespace() {
                        if !piece.is_empty() {
                            current_word.push(make(std::mem::take(&mut piece)));
                        }
                        flush_word(&mut current_word, &mut tokens);
                        if !matches!(tokens.last(), Some((_, true))) {
                            tokens.push((vec![MathNode::Text(" ".into())], true));
                        }
                    } else {
                        piece.push(ch);
                    }
                }
                if !piece.is_empty() {
                    current_word.push(make(piece));
                }
            }
            // Attached scripts stay glued to the current word!
            MathNode::Sub(_) | MathNode::Sup(_) | MathNode::SubSup { .. } => {
                current_word.push(node.clone());
            }
            // Spaced operators & arrows can break cleanly after them
            MathNode::Op(_)
            | MathNode::RightArrow
            | MathNode::LeftArrow
            | MathNode::LeftRightArrow
            | MathNode::Equilibrium
            | MathNode::Symbol { spaced: true, .. } => {
                current_word.push(node.clone());
                flush_word(&mut current_word, &mut tokens);
            }
            other => {
                current_word.push(other.clone());
            }
        }
    }
    flush_word(&mut current_word, &mut tokens);

    // Pack tokens onto lines up to max_width
    let mut lines: Vec<Vec<MathNode>> = Vec::new();
    let mut line: Vec<MathNode> = Vec::new();
    let mut line_w = 0.0f32;

    for (tok, is_space) in tokens {
        let tok_w = measure_nodes(&tok, size).width;
        if is_space {
            if !line.is_empty() && line_w + tok_w <= max_width {
                line.extend(tok);
                line_w += tok_w;
            }
            continue;
        }
        if !line.is_empty() && line_w + tok_w > max_width {
            // Trim trailing space
            while matches!(line.last(), Some(MathNode::Text(t)) if t == " ") {
                line.pop();
            }
            lines.push(std::mem::take(&mut line));
            line_w = 0.0;
        }
        line.extend(tok);
        line_w += tok_w;
    }

    while matches!(line.last(), Some(MathNode::Text(t)) if t == " ") {
        line.pop();
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/* ========================================================================== */
/* DOCX OOXML Math Rendering                                                  */
/* ========================================================================== */

/// Render `MathNode`s into OOXML `<w:r>` runs with true Word superscripts & subscripts.
pub fn nodes_to_docx_runs(nodes: &[MathNode], xml_escape: fn(&str) -> String) -> String {
    let mut xml = String::new();
    emit_docx_nodes(nodes, &mut xml, None, xml_escape);
    xml
}

fn emit_docx_nodes(
    nodes: &[MathNode],
    xml: &mut String,
    vert_align: Option<&str>,
    xml_escape: fn(&str) -> String,
) {
    let wrap_rpr = |extra: &str| -> String {
        let va = vert_align
            .map(|v| format!(r#"<w:vertAlign w:val="{v}"/>"#))
            .unwrap_or_default();
        if extra.is_empty() && va.is_empty() {
            String::new()
        } else {
            format!("<w:rPr>{extra}{va}</w:rPr>")
        }
    };

    for node in nodes {
        match node {
            MathNode::Text(s) => {
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                    wrap_rpr(""),
                    xml_escape(s)
                ));
            }
            MathNode::Var(s) => {
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                    wrap_rpr("<w:i/>"),
                    xml_escape(s)
                ));
            }
            MathNode::Bold(s) => {
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                    wrap_rpr("<w:b/>"),
                    xml_escape(s)
                ));
            }
            MathNode::Mono(s) => {
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                    wrap_rpr(r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/>"#),
                    xml_escape(s)
                ));
            }
            MathNode::Op(s) => {
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve"> {} </w:t></w:r>"#,
                    wrap_rpr(""),
                    xml_escape(s)
                ));
            }
            MathNode::Symbol {
                unicode, spaced, ..
            } => {
                let text = if *spaced {
                    format!(" {unicode} ")
                } else {
                    (*unicode).to_string()
                };
                xml.push_str(&format!(
                    r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                    wrap_rpr(""),
                    xml_escape(&text)
                ));
            }
            MathNode::Sup(inner) => emit_docx_nodes(inner, xml, Some("superscript"), xml_escape),
            MathNode::Sub(inner) => emit_docx_nodes(inner, xml, Some("subscript"), xml_escape),
            MathNode::SubSup { sub, sup } => {
                emit_docx_nodes(sub, xml, Some("subscript"), xml_escape);
                emit_docx_nodes(sup, xml, Some("superscript"), xml_escape);
            }
            MathNode::Frac { num, den } => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve">(</w:t></w:r>"#);
                emit_docx_nodes(num, xml, vert_align, xml_escape);
                xml.push_str(r#"<w:r><w:t xml:space="preserve">) / (</w:t></w:r>"#);
                emit_docx_nodes(den, xml, vert_align, xml_escape);
                xml.push_str(r#"<w:r><w:t xml:space="preserve">)</w:t></w:r>"#);
            }
            MathNode::Sqrt(inner) => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve">√(</w:t></w:r>"#);
                emit_docx_nodes(inner, xml, vert_align, xml_escape);
                xml.push_str(r#"<w:r><w:t xml:space="preserve">)</w:t></w:r>"#);
            }
            MathNode::RightArrow => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve"> → </w:t></w:r>"#);
            }
            MathNode::LeftArrow => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve"> ← </w:t></w:r>"#);
            }
            MathNode::LeftRightArrow => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve"> ↔ </w:t></w:r>"#);
            }
            MathNode::Equilibrium => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve"> ⇌ </w:t></w:r>"#);
            }
            MathNode::Checkmark => {
                xml.push_str(r#"<w:r><w:t xml:space="preserve">✓</w:t></w:r>"#);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_latex_fractions_scripts_and_chemistry() {
        let nodes = parse_latex(r"\frac{M_1 V_1}{M_2} = V_2");
        assert!(matches!(nodes[0], MathNode::Frac { .. }));

        let chem = parse_latex(r"\ce{Pb(NO3)2(aq) + 2NaI(aq) -> PbI2(s)}");
        assert!(chem.iter().any(|n| matches!(n, MathNode::RightArrow)));
        assert!(chem.iter().any(|n| matches!(n, MathNode::Sub(_))));
    }

    #[test]
    fn converts_unicode_chemistry_without_question_marks() {
        let nodes = parse_rich_inline("SO₄²⁻ + H⁺ ⇌ HSO₄⁻ (δ⁺, ≈57 mL, −2)", false, false);
        let mut stream = String::new();
        draw_nodes_pdf(&mut stream, 54.0, 700.0, &nodes, 10.5, (0.1, 0.1, 0.1));
        assert!(
            !stream.contains("(?)"),
            "should never emit '?' fallback: {stream}"
        );
        assert!(
            stream.contains("/F5"),
            "should use /Symbol font for δ and ≈"
        );
    }
}
