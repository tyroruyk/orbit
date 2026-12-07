use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::time::Instant;

use crate::rag::{RagSource, retrieve_knowledge_base_context};

const MAX_EXPRESSION_CHARS: usize = 10_000;
const MAX_STATEMENTS: usize = 64;
const MAX_PARSE_DEPTH: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolExecutionTrace {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub summary: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

pub struct ToolExecutionOutcome {
    pub content_for_model: String,
    pub trace: ToolExecutionTrace,
    pub added_sources: Vec<RagSource>,
}

pub fn is_registered_tool(name: &str, has_knowledge_base: bool) -> bool {
    match name {
        "calculate_math" | "convert_units" | "get_current_datetime" => true,
        "search_knowledge_base" => has_knowledge_base,
        _ => false,
    }
}

pub fn tool_definitions_json(has_knowledge_base: bool) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "type": "function",
            "function": {
                "name": "calculate_math",
                "description": "Evaluate mathematical expressions with exact rational/decimal arithmetic (no floating-point rounding drift for arithmetic) and high-precision scientific math. Supports +, -, *, /, %, ^, **, ! (factorial), percentages (e.g. 15% * 200), variables and semicolon-separated steps (e.g. 'r = 0.085/12; p = 450000; p * r / (1 - (1 + r)^-360)'), constants (pi, e, tau, phi, ans), and functions (sqrt, cbrt, abs, pow, root, round, floor, ceil, trunc, sign, exp, ln, log, log10, log2, sin, cos, tan, asin, acos, atan, atan2, sinh, cosh, tanh, rad, deg, fact, ncr, npr, gcd, lcm, min, max, sum, avg, median, variance, stddev, pct, clamp). Always use this for arithmetic, percentages, equations, financial math, or statistics instead of mental math.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "expression": {
                            "type": "string",
                            "description": "Mathematical expression or semicolon-separated assignments to evaluate. Avoid currency symbols or thousands commas (use 1250000 instead of 1,250,000)."
                        }
                    },
                    "required": ["expression"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "convert_units",
                "description": "Convert a numeric value accurately between units of length, mass/weight, temperature, time, area, volume, speed, data storage, or angles.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "value": {
                            "type": "number",
                            "description": "The numeric quantity to convert."
                        },
                        "from_unit": {
                            "type": "string",
                            "description": "Source unit (e.g. 'km', 'mi', 'kg', 'lb', 'c', 'f', 'k', 'gb', 'gib', 'mph', 'm/s', 'gal', 'l', 'deg', 'rad')."
                        },
                        "to_unit": {
                            "type": "string",
                            "description": "Target unit in the same physical category."
                        }
                    },
                    "required": ["value", "from_unit", "to_unit"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_current_datetime",
                "description": "Get the current local date, time, day of week, UTC offset, and Unix timestamp from the user's machine.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }
        }),
    ];

    if has_knowledge_base {
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "search_knowledge_base",
                "description": "Run a targeted follow-up search in the currently selected knowledge base to retrieve specific numbers, tables, definitions, or passages not fully covered in the initial context.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Focused search query or keywords for the knowledge base."
                        }
                    },
                    "required": ["query"]
                }
            }
        }));
    }

    tools
}

pub fn prompt_tool_instructions(has_knowledge_base: bool) -> String {
    let mut text = String::from(
        "\n\nTOOL CALLING PROTOCOL:\n\
         You can invoke local tools when exact computation, unit conversion, or current time is needed.\n\
         To call a tool, output ONLY a single XML tag in this exact format and wait for <tool_result>:\n\
         <tool_call>{\"name\": \"calculate_math\", \"arguments\": {\"expression\": \"123 * 456\"}}</tool_call>\n\
         Available tools:\n\
         - calculate_math(expression: string): Exact arithmetic & scientific calculator (supports +, -, *, /, ^, %, !, variables with ';', pi, e, sqrt, ln, log, sin, cos, tan, ncr, npr, sum, avg, median, stddev, pct).\n\
         - convert_units(value: number, from_unit: string, to_unit: string): Accurate unit conversion.\n\
         - get_current_datetime(): Returns current local date, time, timezone, and Unix timestamp.",
    );
    if has_knowledge_base {
        text.push_str(
            "\n- search_knowledge_base(query: string): Search the selected knowledge base for specific figures or passages.",
        );
    }
    text
}

fn summarize_tool_call(name: &str, arguments: &Value) -> String {
    match name {
        "calculate_math" => arguments
            .get("expression")
            .and_then(|v| v.as_str())
            .map(|expr| expr.trim().chars().take(120).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Math calculation".into()),
        "convert_units" => {
            let value = arguments
                .get("value")
                .and_then(|v| {
                    v.as_f64()
                        .map(|n| n.to_string())
                        .or_else(|| v.as_str().map(str::to_string))
                })
                .unwrap_or_else(|| "?".into());
            let from = arguments
                .get("from_unit")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let to = arguments
                .get("to_unit")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            format!("{value} {from} -> {to}")
        }
        "get_current_datetime" => "Current local date & time".into(),
        "search_knowledge_base" => arguments
            .get("query")
            .and_then(|v| v.as_str())
            .map(|q| format!("Search: {}", q.trim().chars().take(100).collect::<String>()))
            .unwrap_or_else(|| "Knowledge base search".into()),
        _ => name.to_string(),
    }
}

pub fn initial_trace(id: String, name: String, arguments: Value) -> ToolExecutionTrace {
    let summary = summarize_tool_call(&name, &arguments);
    ToolExecutionTrace {
        id,
        name,
        arguments,
        summary,
        status: "running".into(),
        result: None,
        error: None,
        duration_ms: None,
    }
}

pub async fn execute_tool(
    id: String,
    name: &str,
    arguments: Value,
    pool: Option<&SqlitePool>,
    client: &reqwest::Client,
    knowledge_base_id: Option<&str>,
    embedding_model: Option<&str>,
) -> ToolExecutionOutcome {
    let started = Instant::now();
    let summary = summarize_tool_call(name, &arguments);

    let mut added_sources = Vec::new();
    let exec_result: Result<(String, String), String> = match name {
        "calculate_math" => {
            let expr = arguments
                .get("expression")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing string argument 'expression'.".to_string());
            expr.and_then(|raw| {
                let eval = evaluate_math_expression(raw)?;
                let model_json =
                    serde_json::to_string(&eval).unwrap_or_else(|_| eval.result.clone());
                let ui_result = match eval.exact_fraction.as_deref() {
                    Some(frac) => format!("{} (exact: {})", eval.result, frac),
                    None => eval.result.clone(),
                };
                Ok((model_json, ui_result))
            })
        }
        "convert_units" => {
            let value = arguments
                .get("value")
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                })
                .ok_or_else(|| "Missing numeric argument 'value'.".to_string());
            let from_unit = arguments
                .get("from_unit")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing string argument 'from_unit'.".to_string());
            let to_unit = arguments
                .get("to_unit")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing string argument 'to_unit'.".to_string());

            match (value, from_unit, to_unit) {
                (Ok(v), Ok(from), Ok(to)) => convert_units(v, from, to).map(|out| {
                    let model_json =
                        serde_json::to_string(&out).unwrap_or_else(|_| out.formatted.clone());
                    (model_json, out.formatted)
                }),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
            }
        }
        "get_current_datetime" => Ok(get_current_datetime_payload()),
        "search_knowledge_base" => {
            let query = arguments
                .get("query")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .ok_or_else(|| "Missing non-empty string argument 'query'.".to_string());
            match (query, pool, knowledge_base_id) {
                (Ok(q), Some(db), Some(kb_id)) => {
                    match retrieve_knowledge_base_context(
                        db,
                        client,
                        kb_id,
                        q,
                        &[],
                        false,
                        embedding_model,
                        "fast",
                    )
                    .await
                    {
                        Ok(retrieval) => {
                            let snippets: Vec<Value> = retrieval
                                .sources
                                .iter()
                                .take(5)
                                .map(|src| {
                                    json!({
                                        "name": src.name,
                                        "heading": src.heading,
                                        "matchType": src.match_type,
                                        "excerpt": src.excerpt.chars().take(1_600).collect::<String>(),
                                    })
                                })
                                .collect();
                            let count = snippets.len();
                            added_sources = retrieval.sources;
                            let model_json = serde_json::to_string(&json!({
                                "query": q,
                                "matches": snippets,
                                "retrievalMode": retrieval.retrieval_mode,
                            }))
                            .unwrap_or_default();
                            let ui_result = format!(
                                "Found {count} passage{}",
                                if count == 1 { "" } else { "s" }
                            );
                            Ok((model_json, ui_result))
                        }
                        Err(err) => Err(err),
                    }
                }
                (Err(err), _, _) => Err(err),
                _ => Err("No knowledge base is currently selected.".into()),
            }
        }
        _ => Err(format!("Unknown tool '{name}'.")),
    };

    let duration_ms = started.elapsed().as_millis() as u64;

    match exec_result {
        Ok((content_for_model, ui_result)) => ToolExecutionOutcome {
            content_for_model,
            trace: ToolExecutionTrace {
                id,
                name: name.to_string(),
                arguments,
                summary,
                status: "completed".into(),
                result: Some(ui_result),
                error: None,
                duration_ms: Some(duration_ms),
            },
            added_sources,
        },
        Err(error_msg) => ToolExecutionOutcome {
            content_for_model: serde_json::to_string(&json!({ "error": error_msg }))
                .unwrap_or_else(|_| error_msg.clone()),
            trace: ToolExecutionTrace {
                id,
                name: name.to_string(),
                arguments,
                summary,
                status: "error".into(),
                result: None,
                error: Some(error_msg),
                duration_ms: Some(duration_ms),
            },
            added_sources,
        },
    }
}

/* ========================================================================== */
/* Exact Rational + High-Precision Scientific Math Evaluator                   */
/* ========================================================================== */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MathEvaluationResult {
    pub expression: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_fraction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scientific: Option<String>,
    pub is_exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rational {
    num: i128,
    den: i128,
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn lcm_u128(a: u128, b: u128) -> Option<u128> {
    if a == 0 || b == 0 {
        return Some(0);
    }
    let g = gcd_u128(a, b);
    (a / g).checked_mul(b)
}

impl Rational {
    fn from_i128(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    fn new(num: i128, den: i128) -> Result<Option<Self>, String> {
        if den == 0 {
            return Err("Division by zero.".into());
        }
        if num == 0 {
            return Ok(Some(Self { num: 0, den: 1 }));
        }
        let sign = if (num < 0) ^ (den < 0) { -1i128 } else { 1i128 };
        let abs_n = num.unsigned_abs();
        let abs_d = den.unsigned_abs();
        let g = gcd_u128(abs_n, abs_d);
        let red_n = abs_n / g;
        let red_d = abs_d / g;
        let Some(signed_n) = i128::try_from(red_n).ok().and_then(|v| v.checked_mul(sign)) else {
            return Ok(None);
        };
        let Ok(final_d) = i128::try_from(red_d) else {
            return Ok(None);
        };
        Ok(Some(Self {
            num: signed_n,
            den: final_d,
        }))
    }

    fn to_f64(self) -> f64 {
        (self.num as f64) / (self.den as f64)
    }

    fn is_integer(self) -> bool {
        self.den == 1
    }

    fn checked_add(self, rhs: Self) -> Option<Self> {
        let g = gcd_u128(self.den.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let d1 = self.den / g;
        let d2 = rhs.den / g;
        let lhs_term = self.num.checked_mul(d2)?;
        let rhs_term = rhs.num.checked_mul(d1)?;
        let num = lhs_term.checked_add(rhs_term)?;
        let den = self.den.checked_mul(d2)?;
        Self::new(num, den).ok().flatten()
    }

    fn checked_sub(self, rhs: Self) -> Option<Self> {
        let neg_rhs = Self {
            num: rhs.num.checked_neg()?,
            den: rhs.den,
        };
        self.checked_add(neg_rhs)
    }

    fn checked_mul(self, rhs: Self) -> Option<Self> {
        let g1 = gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let g2 = gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs()) as i128;
        let num = (self.num / g1).checked_mul(rhs.num / g2)?;
        let den = (self.den / g2).checked_mul(rhs.den / g1)?;
        Self::new(num, den).ok().flatten()
    }

    fn checked_div(self, rhs: Self) -> Result<Option<Self>, String> {
        if rhs.num == 0 {
            return Err("Division by zero.".into());
        }
        let inv = Self {
            num: rhs.den,
            den: rhs.num,
        };
        Ok(self.checked_mul(inv))
    }

    fn checked_rem(self, rhs: Self) -> Result<Option<Self>, String> {
        if rhs.num == 0 {
            return Err("Modulo by zero.".into());
        }
        // a % b = a - trunc(a / b) * b
        let Some(quot) = self.checked_div(rhs)? else {
            return Ok(None);
        };
        let trunc_q = quot.num / quot.den;
        let Some(prod) = Self::from_i128(trunc_q).checked_mul(rhs) else {
            return Ok(None);
        };
        Ok(self.checked_sub(prod))
    }

    fn checked_pow_i64(self, exp: i64) -> Result<Option<Self>, String> {
        if exp == 0 {
            return Ok(Some(Self::from_i128(1)));
        }
        if self.num == 0 {
            if exp < 0 {
                return Err("Division by zero (zero raised to a negative power).".into());
            }
            return Ok(Some(Self::from_i128(0)));
        }
        let (mut base, mut power) = if exp < 0 {
            let Some(inv) = Self::new(self.den, self.num)? else {
                return Ok(None);
            };
            (inv, exp.unsigned_abs())
        } else {
            (self, exp as u64)
        };
        let mut acc = Self::from_i128(1);
        while power > 0 {
            if power & 1 == 1 {
                let Some(next) = acc.checked_mul(base) else {
                    return Ok(None);
                };
                acc = next;
            }
            power >>= 1;
            if power > 0 {
                let Some(next_base) = base.checked_mul(base) else {
                    return Ok(None);
                };
                base = next_base;
            }
        }
        Ok(Some(acc))
    }

    fn terminating_decimal_string(self) -> Option<String> {
        if self.den == 1 {
            return Some(self.num.to_string());
        }
        let mut d = self.den as u128;
        let mut pow2 = 0u32;
        while d.is_multiple_of(2) {
            d /= 2;
            pow2 += 1;
        }
        let mut pow5 = 0u32;
        while d.is_multiple_of(5) {
            d /= 5;
            pow5 += 1;
        }
        if d != 1 {
            return None;
        }
        let decimals = pow2.max(pow5);
        if decimals > 24 {
            return None;
        }
        let mut scaled = self.num.unsigned_abs();
        for _ in 0..(decimals - pow2) {
            scaled = scaled.checked_mul(2)?;
        }
        for _ in 0..(decimals - pow5) {
            scaled = scaled.checked_mul(5)?;
        }
        let mut scale_pow10 = 1u128;
        for _ in 0..decimals {
            scale_pow10 = scale_pow10.checked_mul(10)?;
        }
        let int_part = scaled / scale_pow10;
        let frac_part = scaled % scale_pow10;
        let sign = if self.num < 0 { "-" } else { "" };
        if frac_part == 0 {
            Some(format!("{sign}{int_part}"))
        } else {
            let mut frac_str = format!("{frac_part:0width$}", width = decimals as usize);
            while frac_str.ends_with('0') {
                frac_str.pop();
            }
            Some(format!("{sign}{int_part}.{frac_str}"))
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum MathValue {
    Exact(Rational),
    Approx(f64),
}

impl MathValue {
    fn from_f64(v: f64) -> Result<Self, String> {
        if !v.is_finite() {
            return Err("Result is undefined or out of range (non-finite).".into());
        }
        let normalized = if v == 0.0 { 0.0 } else { v };
        Ok(Self::Approx(normalized))
    }

    fn as_f64(self) -> f64 {
        match self {
            Self::Exact(r) => r.to_f64(),
            Self::Approx(f) => f,
        }
    }

    fn as_integer_i128(self) -> Option<i128> {
        match self {
            Self::Exact(r) if r.is_integer() => Some(r.num),
            Self::Approx(f)
                if f.is_finite()
                    && f.fract() == 0.0
                    && f >= (i128::MIN as f64)
                    && f <= (i128::MAX as f64) =>
            {
                Some(f as i128)
            }
            _ => None,
        }
    }

    fn add(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Self::Exact(b)) = (self, rhs)
            && let Some(sum) = a.checked_add(b)
        {
            return Ok(Self::Exact(sum));
        }
        Self::from_f64(self.as_f64() + rhs.as_f64())
    }

    fn sub(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Self::Exact(b)) = (self, rhs)
            && let Some(diff) = a.checked_sub(b)
        {
            return Ok(Self::Exact(diff));
        }
        Self::from_f64(self.as_f64() - rhs.as_f64())
    }

    fn neg(self) -> Result<Self, String> {
        match self {
            Self::Exact(r) => {
                if let Some(neg_num) = r.num.checked_neg() {
                    Ok(Self::Exact(Rational {
                        num: neg_num,
                        den: r.den,
                    }))
                } else {
                    Self::from_f64(-r.to_f64())
                }
            }
            Self::Approx(f) => Self::from_f64(-f),
        }
    }

    fn mul(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Self::Exact(b)) = (self, rhs)
            && let Some(prod) = a.checked_mul(b)
        {
            return Ok(Self::Exact(prod));
        }
        Self::from_f64(self.as_f64() * rhs.as_f64())
    }

    fn div(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Self::Exact(b)) = (self, rhs) {
            if let Some(q) = a.checked_div(b)? {
                return Ok(Self::Exact(q));
            }
        }
        let denom = rhs.as_f64();
        if denom == 0.0 {
            return Err("Division by zero.".into());
        }
        Self::from_f64(self.as_f64() / denom)
    }

    fn rem(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Self::Exact(b)) = (self, rhs)
            && let Some(r) = a.checked_rem(b)?
        {
            return Ok(Self::Exact(r));
        }
        let denom = rhs.as_f64();
        if denom == 0.0 {
            return Err("Modulo by zero.".into());
        }
        Self::from_f64(self.as_f64() % denom)
    }

    fn pow(self, rhs: Self) -> Result<Self, String> {
        if let (Self::Exact(a), Some(exp_i)) = (self, rhs.as_integer_i128())
            && let Ok(exp_64) = i64::try_from(exp_i)
            && exp_64.abs() <= 1_000_000
            && let Some(p) = a.checked_pow_i64(exp_64)?
        {
            return Ok(Self::Exact(p));
        }
        let base = self.as_f64();
        let exp = rhs.as_f64();
        if base == 0.0 && exp < 0.0 {
            return Err("Division by zero (zero raised to a negative power).".into());
        }
        Self::from_f64(base.powf(exp))
    }
}

fn parse_exact_decimal_literal(raw: &str) -> Result<MathValue, String> {
    let cleaned = raw.replace('_', "");
    let lower = cleaned.to_ascii_lowercase();
    let (mantissa, exp10) = match lower.split_once('e') {
        Some((m, e)) => {
            let exp: i32 = e
                .parse()
                .map_err(|_| format!("Invalid scientific notation exponent in '{raw}'."))?;
            (m, exp)
        }
        None => (lower.as_str(), 0),
    };

    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((i, f)) => (i, f),
        None => (mantissa, ""),
    };

    if int_part.is_empty() && frac_part.is_empty() {
        return Err(format!("Invalid numeric literal '{raw}'."));
    }

    let combined_digits = format!("{int_part}{frac_part}");
    let total_exp = exp10 - (frac_part.len() as i32);

    if let Ok(mut num) = combined_digits.parse::<i128>() {
        if num == 0 {
            return Ok(MathValue::Exact(Rational::from_i128(0)));
        }
        if total_exp >= 0 && total_exp <= 36 {
            let mut ok = true;
            for _ in 0..total_exp {
                if let Some(next) = num.checked_mul(10) {
                    num = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                return Ok(MathValue::Exact(Rational::from_i128(num)));
            }
        } else if total_exp < 0 && total_exp >= -36 {
            let mut den = 1i128;
            let mut ok = true;
            for _ in 0..(-total_exp) {
                if let Some(next) = den.checked_mul(10) {
                    den = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && let Some(rat) = Rational::new(num, den)? {
                return Ok(MathValue::Exact(rat));
            }
        }
    }

    let f: f64 = cleaned
        .parse()
        .map_err(|_| format!("Invalid number '{raw}'."))?;
    MathValue::from_f64(f)
}

fn format_f64_clean(value: f64) -> String {
    let val = if value == 0.0 { 0.0 } else { value };
    if val == 0.0 {
        return "0".into();
    }
    let abs = val.abs();
    if (1e-6..1e15).contains(&abs) {
        // Round to 14 significant digits to eliminate IEEE-754 ULP noise like 0.49999999999999994.
        let exp = abs.log10().floor() as i32;
        let frac_digits = (13 - exp).clamp(0, 14) as usize;
        let formatted = format!("{val:.frac_digits$}");
        if formatted.contains('.') {
            let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
            if trimmed == "-0" {
                "0".into()
            } else {
                trimmed.to_string()
            }
        } else if formatted == "-0" {
            "0".into()
        } else {
            formatted
        }
    } else {
        let sci = format!("{val:.13e}");
        if let Some((mantissa, exp)) = sci.split_once('e') {
            let m = if mantissa.contains('.') {
                mantissa.trim_end_matches('0').trim_end_matches('.')
            } else {
                mantissa
            };
            format!("{m}e{exp}")
        } else {
            sci
        }
    }
}

fn format_math_value(value: MathValue) -> (String, Option<String>, Option<String>, bool) {
    match value {
        MathValue::Exact(r) => {
            if let Some(dec) = r.terminating_decimal_string() {
                let sci = if dec.len() > 16 || (r.num != 0 && r.to_f64().abs() < 1e-6) {
                    Some(format!("{:.13e}", r.to_f64()))
                } else {
                    None
                };
                (dec, None, sci, true)
            } else {
                let f = r.to_f64();
                let dec = format_f64_clean(f);
                let frac = format!("{}/{}", r.num, r.den);
                (dec, Some(frac), None, true)
            }
        }
        MathValue::Approx(f) => {
            let dec = format_f64_clean(f);
            let sci = if !dec.contains('e') && f != 0.0 && (f.abs() >= 1e12 || f.abs() < 1e-4) {
                Some(format!("{f:.12e}"))
            } else {
                None
            };
            (dec, None, sci, false)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    SqrtSymbol,
    LParen,
    RParen,
    Comma,
    Equals,
    Semicolon,
}

fn normalize_math_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '×' | '·' | '⋅' => out.push('*'),
            '÷' => out.push('/'),
            '−' | '–' | '—' => out.push('-'),
            'π' => out.push_str("pi"),
            'τ' => out.push_str("tau"),
            'φ' => out.push_str("phi"),
            '²' => out.push_str("^2"),
            '³' => out.push_str("^3"),
            _ => out.push(ch),
        }
    }
    out
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        if ch.is_ascii_digit()
            || (ch == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            let mut seen_dot = ch == '.';
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_digit() || c == '_' {
                    i += 1;
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let exp_pos = i;
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
                        j += 1;
                    }
                    i = j;
                } else {
                    i = exp_pos;
                }
            }
            let lexeme: String = chars[start..i].iter().collect();
            tokens.push(Token::Number(lexeme));
            continue;
        }

        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            if ident.eq_ignore_ascii_case("let") {
                continue;
            }
            tokens.push(Token::Ident(ident));
            continue;
        }

        match ch {
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    tokens.push(Token::Caret);
                    i += 2;
                } else {
                    tokens.push(Token::Star);
                    i += 1;
                }
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '!' => {
                tokens.push(Token::Bang);
                i += 1;
            }
            '√' => {
                tokens.push(Token::SqrtSymbol);
                i += 1;
            }
            '(' | '[' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' | ']' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '=' => {
                tokens.push(Token::Equals);
                i += 1;
            }
            ';' | '\n' => {
                tokens.push(Token::Semicolon);
                i += 1;
            }
            other => {
                return Err(format!(
                    "Unexpected character '{other}' in math expression."
                ));
            }
        }
    }

    Ok(tokens)
}

fn is_value_end(token: &Token) -> bool {
    matches!(
        token,
        Token::Number(_) | Token::Ident(_) | Token::RParen | Token::Bang
    )
}

fn starts_factor_for_implicit_mul(token: &Token) -> bool {
    matches!(
        token,
        Token::Number(_) | Token::Ident(_) | Token::LParen | Token::SqrtSymbol
    )
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    vars: &'a mut HashMap<String, MathValue>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1)
    }

    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_statement(&mut self, depth: usize) -> Result<MathValue, String> {
        if let (Some(Token::Ident(name)), Some(Token::Equals)) = (self.peek(), self.peek_next()) {
            let var_name = name.to_ascii_lowercase();
            if is_builtin_constant(&var_name) {
                return Err(format!("Cannot reassign built-in constant '{var_name}'."));
            }
            self.pos += 2;
            let val = self.parse_add_sub(depth + 1)?;
            self.vars.insert(var_name, val);
            return Ok(val);
        }
        self.parse_add_sub(depth + 1)
    }

    fn parse_add_sub(&mut self, depth: usize) -> Result<MathValue, String> {
        if depth > MAX_PARSE_DEPTH {
            return Err("Expression nesting is too deep.".into());
        }
        let mut lhs = self.parse_mul_div(depth + 1)?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.pos += 1;
                    let rhs = self.parse_mul_div(depth + 1)?;
                    lhs = lhs.add(rhs)?;
                }
                Some(Token::Minus) => {
                    self.pos += 1;
                    let rhs = self.parse_mul_div(depth + 1)?;
                    lhs = lhs.sub(rhs)?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul_div(&mut self, depth: usize) -> Result<MathValue, String> {
        if depth > MAX_PARSE_DEPTH {
            return Err("Expression nesting is too deep.".into());
        }
        let mut lhs = self.parse_unary(depth + 1)?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.pos += 1;
                    let rhs = self.parse_unary(depth + 1)?;
                    lhs = lhs.mul(rhs)?;
                }
                Some(Token::Slash) => {
                    self.pos += 1;
                    let rhs = self.parse_unary(depth + 1)?;
                    lhs = lhs.div(rhs)?;
                }
                Some(Token::Percent) => {
                    // Postfix `%` (percentage, e.g. `15% * 200` or `50 + 10%`) vs binary `%` (modulo, e.g. `17 % 5`).
                    let is_binary_modulo =
                        self.peek_next().is_some_and(starts_factor_for_implicit_mul);
                    if is_binary_modulo {
                        self.pos += 1;
                        let rhs = self.parse_unary(depth + 1)?;
                        lhs = lhs.rem(rhs)?;
                    } else {
                        break;
                    }
                }
                Some(next_tok) if starts_factor_for_implicit_mul(next_tok) => {
                    let rhs = self.parse_unary(depth + 1)?;
                    lhs = lhs.mul(rhs)?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self, depth: usize) -> Result<MathValue, String> {
        if depth > MAX_PARSE_DEPTH {
            return Err("Expression nesting is too deep.".into());
        }
        match self.peek() {
            Some(Token::Plus) => {
                self.pos += 1;
                self.parse_unary(depth + 1)
            }
            Some(Token::Minus) => {
                self.pos += 1;
                let v = self.parse_unary(depth + 1)?;
                v.neg()
            }
            Some(Token::SqrtSymbol) => {
                self.pos += 1;
                let v = self.parse_unary(depth + 1)?;
                eval_sqrt(v)
            }
            _ => self.parse_power(depth + 1),
        }
    }

    fn parse_power(&mut self, depth: usize) -> Result<MathValue, String> {
        if depth > MAX_PARSE_DEPTH {
            return Err("Expression nesting is too deep.".into());
        }
        let base = self.parse_postfix(depth + 1)?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.pos += 1;
            let exp = self.parse_unary(depth + 1)?;
            return base.pow(exp);
        }
        Ok(base)
    }

    fn parse_postfix(&mut self, depth: usize) -> Result<MathValue, String> {
        let mut val = self.parse_primary(depth + 1)?;
        loop {
            match self.peek() {
                Some(Token::Bang) => {
                    self.pos += 1;
                    val = eval_factorial(val)?;
                }
                Some(Token::Percent) => {
                    let is_binary_modulo =
                        self.peek_next().is_some_and(starts_factor_for_implicit_mul);
                    if is_binary_modulo {
                        break;
                    }
                    self.pos += 1;
                    val = val.div(MathValue::Exact(Rational::from_i128(100)))?;
                }
                _ => break,
            }
        }
        Ok(val)
    }

    fn parse_primary(&mut self, depth: usize) -> Result<MathValue, String> {
        if depth > MAX_PARSE_DEPTH {
            return Err("Expression nesting is too deep.".into());
        }
        match self.next() {
            Some(Token::Number(raw)) => parse_exact_decimal_literal(&raw),
            Some(Token::LParen) => {
                let inner = self.parse_add_sub(depth + 1)?;
                match self.next() {
                    Some(Token::RParen) => Ok(inner),
                    _ => Err("Missing closing parenthesis ')'.".into()),
                }
            }
            Some(Token::Ident(name)) => {
                let lower = name.to_ascii_lowercase();
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_add_sub(depth + 1)?);
                            match self.peek() {
                                Some(Token::Comma) => {
                                    self.pos += 1;
                                }
                                Some(Token::RParen) => break,
                                _ => {
                                    return Err(format!(
                                        "Expected ',' or ')' in call to '{name}'."
                                    ));
                                }
                            }
                        }
                    }
                    self.pos += 1; // consume ')'
                    call_math_function(&lower, &args)
                } else if let Some(constant) = resolve_builtin_constant(&lower) {
                    Ok(constant)
                } else if let Some(&var_val) = self.vars.get(&lower) {
                    Ok(var_val)
                } else {
                    Err(format!("Unknown identifier or variable '{name}'."))
                }
            }
            Some(other) => Err(format!("Unexpected token '{other:?}' in math expression.")),
            None => Err("Unexpected end of math expression.".into()),
        }
    }
}

fn is_builtin_constant(name: &str) -> bool {
    matches!(name, "pi" | "e" | "tau" | "phi")
}

fn resolve_builtin_constant(name: &str) -> Option<MathValue> {
    match name {
        "pi" => Some(MathValue::Approx(std::f64::consts::PI)),
        "e" => Some(MathValue::Approx(std::f64::consts::E)),
        "tau" => Some(MathValue::Approx(std::f64::consts::TAU)),
        "phi" => Some(MathValue::Approx((1.0 + 5.0_f64.sqrt()) / 2.0)),
        _ => None,
    }
}

fn integer_sqrt_u128(n: u128) -> Option<u128> {
    if n < 2 {
        return Some(n);
    }
    let mut x = (n as f64).sqrt() as u128;
    if x == 0 {
        x = 1;
    }
    loop {
        let next = (x + n / x) / 2;
        if next >= x {
            break;
        }
        x = next;
    }
    while x.saturating_mul(x) < n {
        x += 1;
    }
    while x.saturating_mul(x) > n {
        x -= 1;
    }
    if x.checked_mul(x) == Some(n) {
        Some(x)
    } else {
        None
    }
}

fn eval_sqrt(v: MathValue) -> Result<MathValue, String> {
    match v {
        MathValue::Exact(r) => {
            if r.num < 0 {
                return Err("Square root of a negative number is not real.".into());
            }
            if let (Some(sn), Some(sd)) = (
                integer_sqrt_u128(r.num as u128),
                integer_sqrt_u128(r.den as u128),
            ) && let (Ok(in_i), Ok(id_i)) = (i128::try_from(sn), i128::try_from(sd))
                && let Some(rat) = Rational::new(in_i, id_i)?
            {
                return Ok(MathValue::Exact(rat));
            }
            MathValue::from_f64(r.to_f64().sqrt())
        }
        MathValue::Approx(f) => {
            if f < 0.0 {
                return Err("Square root of a negative number is not real.".into());
            }
            MathValue::from_f64(f.sqrt())
        }
    }
}

fn eval_factorial(v: MathValue) -> Result<MathValue, String> {
    let Some(n) = v.as_integer_i128() else {
        return Err("Factorial requires a non-negative integer.".into());
    };
    if n < 0 {
        return Err("Factorial requires a non-negative integer.".into());
    }
    if n > 170 {
        return Err("Factorial argument is too large (max 170).".into());
    }
    if n <= 34 {
        let mut acc = 1i128;
        for k in 2..=n {
            acc = acc.checked_mul(k).expect("<= 34! fits in i128");
        }
        return Ok(MathValue::Exact(Rational::from_i128(acc)));
    }
    let mut acc = 1.0_f64;
    for k in 2..=(n as u64) {
        acc *= k as f64;
    }
    MathValue::from_f64(acc)
}

fn expect_arity(name: &str, args: &[MathValue], min: usize, max: usize) -> Result<(), String> {
    if args.len() < min || args.len() > max {
        if min == max {
            return Err(format!(
                "Function '{name}' expects {min} argument{}, got {}.",
                if min == 1 { "" } else { "s" },
                args.len()
            ));
        }
        return Err(format!(
            "Function '{name}' expects {min}..={max} arguments, got {}.",
            args.len()
        ));
    }
    Ok(())
}

fn call_math_function(name: &str, args: &[MathValue]) -> Result<MathValue, String> {
    match name {
        "abs" => {
            expect_arity(name, args, 1, 1)?;
            match args[0] {
                MathValue::Exact(r) => Ok(MathValue::Exact(Rational {
                    num: r
                        .num
                        .checked_abs()
                        .ok_or_else(|| "Overflow in abs().".to_string())?,
                    den: r.den,
                })),
                MathValue::Approx(f) => MathValue::from_f64(f.abs()),
            }
        }
        "sqrt" => {
            expect_arity(name, args, 1, 1)?;
            eval_sqrt(args[0])
        }
        "cbrt" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().cbrt())
        }
        "pow" => {
            expect_arity(name, args, 2, 2)?;
            args[0].pow(args[1])
        }
        "root" => {
            expect_arity(name, args, 2, 2)?;
            let x = args[0].as_f64();
            let n = args[1].as_f64();
            if n == 0.0 {
                return Err("Root degree cannot be zero.".into());
            }
            if x < 0.0 {
                if n.fract() == 0.0 && (n as i64).abs() % 2 == 1 {
                    return MathValue::from_f64(-((-x).powf(1.0 / n)));
                }
                return Err("Even root of a negative number is not real.".into());
            }
            MathValue::from_f64(x.powf(1.0 / n))
        }
        "mod" => {
            expect_arity(name, args, 2, 2)?;
            args[0].rem(args[1])
        }
        "floor" => {
            expect_arity(name, args, 1, 1)?;
            match args[0] {
                MathValue::Exact(r) => {
                    let q = r.num.div_euclid(r.den);
                    Ok(MathValue::Exact(Rational::from_i128(q)))
                }
                MathValue::Approx(f) => MathValue::from_f64(f.floor()),
            }
        }
        "ceil" => {
            expect_arity(name, args, 1, 1)?;
            match args[0] {
                MathValue::Exact(r) => {
                    let q = r.num.div_euclid(r.den);
                    let rem = r.num.rem_euclid(r.den);
                    let res = if rem == 0 { q } else { q + 1 };
                    Ok(MathValue::Exact(Rational::from_i128(res)))
                }
                MathValue::Approx(f) => MathValue::from_f64(f.ceil()),
            }
        }
        "trunc" => {
            expect_arity(name, args, 1, 1)?;
            match args[0] {
                MathValue::Exact(r) => Ok(MathValue::Exact(Rational::from_i128(r.num / r.den))),
                MathValue::Approx(f) => MathValue::from_f64(f.trunc()),
            }
        }
        "round" => {
            expect_arity(name, args, 1, 2)?;
            let decimals = if args.len() == 2 {
                let d = args[1]
                    .as_integer_i128()
                    .ok_or_else(|| "round() decimal places must be an integer.".to_string())?;
                if !(-12..=15).contains(&d) {
                    return Err("round() decimal places must be between -12 and 15.".into());
                }
                d as i32
            } else {
                0
            };
            let factor = 10_f64.powi(decimals);
            if let MathValue::Exact(r) = args[0]
                && decimals >= 0
                && decimals <= 12
            {
                let mut scale = 1i128;
                for _ in 0..decimals {
                    scale *= 10;
                }
                if let Some(scaled) = Rational::from_i128(scale).checked_mul(r) {
                    // Half away from zero.
                    let q = scaled.num / scaled.den;
                    let rem_abs = (scaled.num % scaled.den).abs();
                    let rounded = if rem_abs.saturating_mul(2) >= scaled.den {
                        if scaled.num >= 0 { q + 1 } else { q - 1 }
                    } else {
                        q
                    };
                    if let Some(rat) = Rational::new(rounded, scale)? {
                        return Ok(MathValue::Exact(rat));
                    }
                }
            }
            MathValue::from_f64((args[0].as_f64() * factor).round() / factor)
        }
        "sign" => {
            expect_arity(name, args, 1, 1)?;
            let v = args[0].as_f64();
            let s = if v > 0.0 {
                1
            } else if v < 0.0 {
                -1
            } else {
                0
            };
            Ok(MathValue::Exact(Rational::from_i128(s)))
        }
        "exp" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().exp())
        }
        "ln" => {
            expect_arity(name, args, 1, 1)?;
            let v = args[0].as_f64();
            if v <= 0.0 {
                return Err("ln() requires a positive argument.".into());
            }
            MathValue::from_f64(v.ln())
        }
        "log" => {
            expect_arity(name, args, 1, 2)?;
            let x = args[0].as_f64();
            if x <= 0.0 {
                return Err("log() requires a positive value.".into());
            }
            if args.len() == 2 {
                let base = args[1].as_f64();
                if base <= 0.0 || base == 1.0 {
                    return Err("log() base must be positive and not equal to 1.".into());
                }
                MathValue::from_f64(x.log(base))
            } else {
                MathValue::from_f64(x.log10())
            }
        }
        "log10" => {
            expect_arity(name, args, 1, 1)?;
            let x = args[0].as_f64();
            if x <= 0.0 {
                return Err("log10() requires a positive argument.".into());
            }
            MathValue::from_f64(x.log10())
        }
        "log2" => {
            expect_arity(name, args, 1, 1)?;
            let x = args[0].as_f64();
            if x <= 0.0 {
                return Err("log2() requires a positive argument.".into());
            }
            MathValue::from_f64(x.log2())
        }
        "sin" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().sin())
        }
        "cos" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().cos())
        }
        "tan" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().tan())
        }
        "asin" => {
            expect_arity(name, args, 1, 1)?;
            let x = args[0].as_f64();
            if !(-1.0..=1.0).contains(&x) {
                return Err("asin() requires an argument in [-1, 1].".into());
            }
            MathValue::from_f64(x.asin())
        }
        "acos" => {
            expect_arity(name, args, 1, 1)?;
            let x = args[0].as_f64();
            if !(-1.0..=1.0).contains(&x) {
                return Err("acos() requires an argument in [-1, 1].".into());
            }
            MathValue::from_f64(x.acos())
        }
        "atan" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().atan())
        }
        "atan2" => {
            expect_arity(name, args, 2, 2)?;
            MathValue::from_f64(args[0].as_f64().atan2(args[1].as_f64()))
        }
        "sinh" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().sinh())
        }
        "cosh" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().cosh())
        }
        "tanh" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().tanh())
        }
        "rad" | "deg_to_rad" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().to_radians())
        }
        "deg" | "rad_to_deg" => {
            expect_arity(name, args, 1, 1)?;
            MathValue::from_f64(args[0].as_f64().to_degrees())
        }
        "fact" | "factorial" => {
            expect_arity(name, args, 1, 1)?;
            eval_factorial(args[0])
        }
        "ncr" | "comb" => {
            expect_arity(name, args, 2, 2)?;
            let (Some(n), Some(k)) = (args[0].as_integer_i128(), args[1].as_integer_i128()) else {
                return Err(format!("{name}() requires integer arguments."));
            };
            if n < 0 || k < 0 || k > n {
                return Err(format!("{name}() requires 0 <= k <= n."));
            }
            let k = k.min(n - k) as u128;
            let n = n as u128;
            let mut exact: Option<u128> = Some(1);
            for i in 1..=k {
                if let Some(acc) = exact {
                    let g = gcd_u128(acc, i);
                    let reduced_acc = acc / g;
                    let reduced_i = i / g;
                    let factor = (n - k + i) / reduced_i;
                    exact = reduced_acc.checked_mul(factor);
                }
            }
            if let Some(val) = exact
                && let Ok(signed) = i128::try_from(val)
            {
                return Ok(MathValue::Exact(Rational::from_i128(signed)));
            }
            let mut f = 1.0_f64;
            for i in 1..=k {
                f = (f * ((n - k + i) as f64)) / (i as f64);
            }
            MathValue::from_f64(f)
        }
        "npr" | "perm" => {
            expect_arity(name, args, 2, 2)?;
            let (Some(n), Some(k)) = (args[0].as_integer_i128(), args[1].as_integer_i128()) else {
                return Err(format!("{name}() requires integer arguments."));
            };
            if n < 0 || k < 0 || k > n {
                return Err(format!("{name}() requires 0 <= k <= n."));
            }
            let mut exact: Option<i128> = Some(1);
            for i in 0..k {
                if let Some(acc) = exact {
                    exact = acc.checked_mul(n - i);
                }
            }
            if let Some(val) = exact {
                return Ok(MathValue::Exact(Rational::from_i128(val)));
            }
            let mut f = 1.0_f64;
            for i in 0..k {
                f *= (n - i) as f64;
            }
            MathValue::from_f64(f)
        }
        "gcd" => {
            expect_arity(name, args, 2, 64)?;
            let mut acc = 0u128;
            for arg in args {
                let Some(v) = arg.as_integer_i128() else {
                    return Err("gcd() requires integer arguments.".into());
                };
                acc = gcd_u128(acc, v.unsigned_abs());
            }
            let signed = i128::try_from(acc).map_err(|_| "Overflow in gcd().".to_string())?;
            Ok(MathValue::Exact(Rational::from_i128(signed)))
        }
        "lcm" => {
            expect_arity(name, args, 2, 64)?;
            let mut acc = args[0]
                .as_integer_i128()
                .ok_or_else(|| "lcm() requires integer arguments.".to_string())?
                .unsigned_abs();
            for arg in &args[1..] {
                let v = arg
                    .as_integer_i128()
                    .ok_or_else(|| "lcm() requires integer arguments.".to_string())?
                    .unsigned_abs();
                acc = lcm_u128(acc, v).ok_or_else(|| "Overflow in lcm().".to_string())?;
            }
            let signed = i128::try_from(acc).map_err(|_| "Overflow in lcm().".to_string())?;
            Ok(MathValue::Exact(Rational::from_i128(signed)))
        }
        "min" => {
            expect_arity(name, args, 1, 256)?;
            let mut best = args[0];
            for &arg in &args[1..] {
                if arg.as_f64() < best.as_f64() {
                    best = arg;
                }
            }
            Ok(best)
        }
        "max" => {
            expect_arity(name, args, 1, 256)?;
            let mut best = args[0];
            for &arg in &args[1..] {
                if arg.as_f64() > best.as_f64() {
                    best = arg;
                }
            }
            Ok(best)
        }
        "sum" => {
            expect_arity(name, args, 1, 256)?;
            let mut total = args[0];
            for &arg in &args[1..] {
                total = total.add(arg)?;
            }
            Ok(total)
        }
        "avg" | "mean" => {
            expect_arity(name, args, 1, 256)?;
            let mut total = args[0];
            for &arg in &args[1..] {
                total = total.add(arg)?;
            }
            total.div(MathValue::Exact(Rational::from_i128(args.len() as i128)))
        }
        "median" => {
            expect_arity(name, args, 1, 256)?;
            let mut sorted = args.to_vec();
            sorted.sort_by(|a, b| {
                a.as_f64()
                    .partial_cmp(&b.as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mid = sorted.len() / 2;
            if sorted.len() % 2 == 1 {
                Ok(sorted[mid])
            } else {
                sorted[mid - 1]
                    .add(sorted[mid])?
                    .div(MathValue::Exact(Rational::from_i128(2)))
            }
        }
        "variance" | "var" => {
            expect_arity(name, args, 1, 256)?;
            if args.len() == 1 {
                return Ok(MathValue::Exact(Rational::from_i128(0)));
            }
            let n = MathValue::Exact(Rational::from_i128(args.len() as i128));
            let mut sum = MathValue::Exact(Rational::from_i128(0));
            for &x in args {
                sum = sum.add(x)?;
            }
            let mean = sum.div(n)?;
            let mut sq_sum = MathValue::Exact(Rational::from_i128(0));
            for &x in args {
                let diff = x.sub(mean)?;
                sq_sum = sq_sum.add(diff.mul(diff)?)?;
            }
            sq_sum.div(MathValue::Exact(Rational::from_i128(
                (args.len() - 1) as i128,
            )))
        }
        "stddev" | "stdev" => {
            expect_arity(name, args, 1, 256)?;
            let var = call_math_function("variance", args)?;
            eval_sqrt(var)
        }
        "pct" => {
            expect_arity(name, args, 2, 2)?;
            args[0]
                .div(args[1])?
                .mul(MathValue::Exact(Rational::from_i128(100)))
        }
        "clamp" => {
            expect_arity(name, args, 3, 3)?;
            let x = args[0].as_f64();
            let lo = args[1].as_f64();
            let hi = args[2].as_f64();
            if lo > hi {
                return Err("clamp() requires min <= max.".into());
            }
            if x < lo {
                Ok(args[1])
            } else if x > hi {
                Ok(args[2])
            } else {
                Ok(args[0])
            }
        }
        _ => Err(format!("Unknown math function '{name}'.")),
    }
}

pub fn evaluate_math_expression(raw: &str) -> Result<MathEvaluationResult, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Math expression cannot be empty.".into());
    }
    if trimmed.chars().count() > MAX_EXPRESSION_CHARS {
        return Err("Math expression is too long.".into());
    }

    let normalized = normalize_math_input(trimmed);
    let tokens = tokenize(&normalized)?;
    if tokens.is_empty() {
        return Err("Math expression cannot be empty.".into());
    }

    // Split by Semicolon into statements so multi-step assignments work cleanly.
    let statements: Vec<&[Token]> = tokens
        .split(|tok| matches!(tok, Token::Semicolon))
        .filter(|slice| !slice.is_empty())
        .collect();

    if statements.is_empty() {
        return Err("Math expression cannot be empty.".into());
    }
    if statements.len() > MAX_STATEMENTS {
        return Err("Too many semicolon-separated statements in one math call.".into());
    }

    let mut vars: HashMap<String, MathValue> = HashMap::new();
    let mut last_value = MathValue::Exact(Rational::from_i128(0));

    for stmt in statements {
        // Sanity check for consecutive binary operators etc. handled by parser;
        // also guard unused variable `is_value_end` warning if not needed outside.
        let mut parser = Parser {
            tokens: stmt,
            pos: 0,
            vars: &mut vars,
        };
        let value = parser.parse_statement(0)?;
        if parser.pos < stmt.len() {
            return Err(format!(
                "Unexpected trailing token '{:?}' in expression.",
                stmt[parser.pos]
            ));
        }
        vars.insert("ans".into(), value);
        last_value = value;
    }

    // Keep `is_value_end` referenced cleanly or remove if unused.
    let _ = is_value_end(&Token::RParen);

    let (result, exact_fraction, scientific, is_exact) = format_math_value(last_value);
    Ok(MathEvaluationResult {
        expression: trimmed.to_string(),
        result,
        exact_fraction,
        scientific,
        is_exact,
    })
}

/* ========================================================================== */
/* Unit Converter                                                             */
/* ========================================================================== */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitConversionResult {
    pub value: f64,
    pub from_unit: String,
    pub to_unit: String,
    pub result: String,
    pub formatted: String,
    pub category: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitCategory {
    Length,
    Mass,
    Temperature,
    Time,
    Area,
    Volume,
    Speed,
    Data,
    Angle,
}

impl UnitCategory {
    fn label(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::Mass => "mass",
            Self::Temperature => "temperature",
            Self::Time => "time",
            Self::Area => "area",
            Self::Volume => "volume",
            Self::Speed => "speed",
            Self::Data => "data",
            Self::Angle => "angle",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum UnitSpec {
    Linear {
        category: UnitCategory,
        canonical: &'static str,
        to_base_factor: f64,
    },
    Temperature {
        canonical: &'static str,
        kind: TempUnit,
    },
}

#[derive(Debug, Clone, Copy)]
enum TempUnit {
    Celsius,
    Fahrenheit,
    Kelvin,
}

fn lookup_unit(raw: &str) -> Option<UnitSpec> {
    let key = raw
        .trim()
        .to_ascii_lowercase()
        .replace('°', "")
        .replace(' ', "");
    match key.as_str() {
        // Length (base: meter)
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => {
            Some(UnitSpec::Linear {
                category: UnitCategory::Length,
                canonical: "mm",
                to_base_factor: 0.001,
            })
        }
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
            Some(UnitSpec::Linear {
                category: UnitCategory::Length,
                canonical: "cm",
                to_base_factor: 0.01,
            })
        }
        "m" | "meter" | "meters" | "metre" | "metres" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "m",
            to_base_factor: 1.0,
        }),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "km",
            to_base_factor: 1_000.0,
        }),
        "in" | "inch" | "inches" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "in",
            to_base_factor: 0.0254,
        }),
        "ft" | "foot" | "feet" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "ft",
            to_base_factor: 0.3048,
        }),
        "yd" | "yard" | "yards" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "yd",
            to_base_factor: 0.9144,
        }),
        "mi" | "mile" | "miles" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "mi",
            to_base_factor: 1_609.344,
        }),
        "nmi" | "nauticalmile" | "nauticalmiles" => Some(UnitSpec::Linear {
            category: UnitCategory::Length,
            canonical: "nmi",
            to_base_factor: 1_852.0,
        }),

        // Mass (base: kilogram)
        "mg" | "milligram" | "milligrams" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "mg",
            to_base_factor: 1e-6,
        }),
        "g" | "gram" | "grams" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "g",
            to_base_factor: 0.001,
        }),
        "kg" | "kilogram" | "kilograms" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "kg",
            to_base_factor: 1.0,
        }),
        "t" | "tonne" | "tonnes" | "metricton" | "metrictons" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "t",
            to_base_factor: 1_000.0,
        }),
        "oz" | "ounce" | "ounces" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "oz",
            to_base_factor: 0.028_349_523_125,
        }),
        "lb" | "lbs" | "pound" | "pounds" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "lb",
            to_base_factor: 0.453_592_37,
        }),
        "st" | "stone" | "stones" => Some(UnitSpec::Linear {
            category: UnitCategory::Mass,
            canonical: "st",
            to_base_factor: 6.350_293_18,
        }),

        // Temperature
        "c" | "celsius" | "centigrade" => Some(UnitSpec::Temperature {
            canonical: "°C",
            kind: TempUnit::Celsius,
        }),
        "f" | "fahrenheit" => Some(UnitSpec::Temperature {
            canonical: "°F",
            kind: TempUnit::Fahrenheit,
        }),
        "k" | "kelvin" => Some(UnitSpec::Temperature {
            canonical: "K",
            kind: TempUnit::Kelvin,
        }),

        // Time (base: second)
        "ms" | "millisecond" | "milliseconds" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "ms",
            to_base_factor: 0.001,
        }),
        "s" | "sec" | "secs" | "second" | "seconds" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "s",
            to_base_factor: 1.0,
        }),
        "min" | "mins" | "minute" | "minutes" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "min",
            to_base_factor: 60.0,
        }),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "h",
            to_base_factor: 3_600.0,
        }),
        "d" | "day" | "days" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "day",
            to_base_factor: 86_400.0,
        }),
        "wk" | "wks" | "week" | "weeks" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "wk",
            to_base_factor: 604_800.0,
        }),
        "yr" | "yrs" | "year" | "years" => Some(UnitSpec::Linear {
            category: UnitCategory::Time,
            canonical: "yr",
            to_base_factor: 31_536_000.0,
        }),

        // Area (base: m^2)
        "mm2" | "mm^2" | "sqmm" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "mm²",
            to_base_factor: 1e-6,
        }),
        "cm2" | "cm^2" | "sqcm" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "cm²",
            to_base_factor: 1e-4,
        }),
        "m2" | "m^2" | "sqm" | "squaremeter" | "squaremeters" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "m²",
            to_base_factor: 1.0,
        }),
        "km2" | "km^2" | "sqkm" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "km²",
            to_base_factor: 1_000_000.0,
        }),
        "ha" | "hectare" | "hectares" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "ha",
            to_base_factor: 10_000.0,
        }),
        "ft2" | "ft^2" | "sqft" | "squarefoot" | "squarefeet" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "ft²",
            to_base_factor: 0.092_903_04,
        }),
        "ac" | "acre" | "acres" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "acre",
            to_base_factor: 4_046.856_422_4,
        }),
        "mi2" | "mi^2" | "sqmi" | "squaremile" | "squaremiles" => Some(UnitSpec::Linear {
            category: UnitCategory::Area,
            canonical: "mi²",
            to_base_factor: 2_589_988.110_336,
        }),

        // Volume (base: liter)
        "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => {
            Some(UnitSpec::Linear {
                category: UnitCategory::Volume,
                canonical: "mL",
                to_base_factor: 0.001,
            })
        }
        "l" | "liter" | "liters" | "litre" | "litres" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "L",
            to_base_factor: 1.0,
        }),
        "m3" | "m^3" | "cubicmeter" | "cubicmeters" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "m³",
            to_base_factor: 1_000.0,
        }),
        "tsp" | "teaspoon" | "teaspoons" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "tsp",
            to_base_factor: 0.004_928_921_593_75,
        }),
        "tbsp" | "tablespoon" | "tablespoons" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "tbsp",
            to_base_factor: 0.014_786_764_781_25,
        }),
        "floz" | "fl.oz" | "fluidounce" | "fluidounces" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "fl oz",
            to_base_factor: 0.029_573_529_562_5,
        }),
        "cup" | "cups" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "cup",
            to_base_factor: 0.236_588_236_5,
        }),
        "pt" | "pint" | "pints" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "pt",
            to_base_factor: 0.473_176_473,
        }),
        "qt" | "quart" | "quarts" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "qt",
            to_base_factor: 0.946_352_946,
        }),
        "gal" | "gallon" | "gallons" => Some(UnitSpec::Linear {
            category: UnitCategory::Volume,
            canonical: "gal",
            to_base_factor: 3.785_411_784,
        }),

        // Speed (base: m/s)
        "m/s" | "mps" => Some(UnitSpec::Linear {
            category: UnitCategory::Speed,
            canonical: "m/s",
            to_base_factor: 1.0,
        }),
        "km/h" | "kmh" | "kph" => Some(UnitSpec::Linear {
            category: UnitCategory::Speed,
            canonical: "km/h",
            to_base_factor: 1.0 / 3.6,
        }),
        "mph" | "mi/h" => Some(UnitSpec::Linear {
            category: UnitCategory::Speed,
            canonical: "mph",
            to_base_factor: 0.44704,
        }),
        "kn" | "kt" | "knot" | "knots" => Some(UnitSpec::Linear {
            category: UnitCategory::Speed,
            canonical: "kn",
            to_base_factor: 1_852.0 / 3_600.0,
        }),
        "ft/s" | "fps" => Some(UnitSpec::Linear {
            category: UnitCategory::Speed,
            canonical: "ft/s",
            to_base_factor: 0.3048,
        }),

        // Data storage (base: byte)
        "bit" | "bits" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "bit",
            to_base_factor: 0.125,
        }),
        "b" | "byte" | "bytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "B",
            to_base_factor: 1.0,
        }),
        "kb" | "kilobyte" | "kilobytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "KB",
            to_base_factor: 1_000.0,
        }),
        "mb" | "megabyte" | "megabytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "MB",
            to_base_factor: 1_000_000.0,
        }),
        "gb" | "gigabyte" | "gigabytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "GB",
            to_base_factor: 1_000_000_000.0,
        }),
        "tb" | "terabyte" | "terabytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "TB",
            to_base_factor: 1_000_000_000_000.0,
        }),
        "pb" | "petabyte" | "petabytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "PB",
            to_base_factor: 1_000_000_000_000_000.0,
        }),
        "kib" | "kibibyte" | "kibibytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "KiB",
            to_base_factor: 1_024.0,
        }),
        "mib" | "mebibyte" | "mebibytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "MiB",
            to_base_factor: 1_048_576.0,
        }),
        "gib" | "gibibyte" | "gibibytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "GiB",
            to_base_factor: 1_073_741_824.0,
        }),
        "tib" | "tebibyte" | "tebibytes" => Some(UnitSpec::Linear {
            category: UnitCategory::Data,
            canonical: "TiB",
            to_base_factor: 1_099_511_627_776.0,
        }),

        // Angle (base: radian)
        "rad" | "radian" | "radians" => Some(UnitSpec::Linear {
            category: UnitCategory::Angle,
            canonical: "rad",
            to_base_factor: 1.0,
        }),
        "deg" | "degree" | "degrees" => Some(UnitSpec::Linear {
            category: UnitCategory::Angle,
            canonical: "deg",
            to_base_factor: std::f64::consts::PI / 180.0,
        }),
        "grad" | "gradian" | "gradians" => Some(UnitSpec::Linear {
            category: UnitCategory::Angle,
            canonical: "grad",
            to_base_factor: std::f64::consts::PI / 200.0,
        }),
        "turn" | "turns" | "rev" | "revolution" | "revolutions" => Some(UnitSpec::Linear {
            category: UnitCategory::Angle,
            canonical: "turn",
            to_base_factor: std::f64::consts::TAU,
        }),
        _ => None,
    }
}

pub fn convert_units(
    value: f64,
    from_unit: &str,
    to_unit: &str,
) -> Result<UnitConversionResult, String> {
    if !value.is_finite() {
        return Err("Value must be a finite number.".into());
    }
    let from =
        lookup_unit(from_unit).ok_or_else(|| format!("Unsupported source unit '{from_unit}'."))?;
    let to = lookup_unit(to_unit).ok_or_else(|| format!("Unsupported target unit '{to_unit}'."))?;

    match (from, to) {
        (
            UnitSpec::Linear {
                category: c1,
                canonical: from_c,
                to_base_factor: f1,
            },
            UnitSpec::Linear {
                category: c2,
                canonical: to_c,
                to_base_factor: f2,
            },
        ) => {
            if c1 != c2 {
                return Err(format!(
                    "Cannot convert between {} ('{from_c}') and {} ('{to_c}').",
                    c1.label(),
                    c2.label()
                ));
            }
            let converted = (value * f1) / f2;
            if !converted.is_finite() {
                return Err("Converted value is out of numeric range.".into());
            }
            let result = format_f64_clean(converted);
            let formatted = format!("{result} {to_c}");
            Ok(UnitConversionResult {
                value,
                from_unit: from_c.into(),
                to_unit: to_c.into(),
                result,
                formatted,
                category: c1.label().into(),
            })
        }
        (
            UnitSpec::Temperature {
                canonical: from_c,
                kind: k1,
            },
            UnitSpec::Temperature {
                canonical: to_c,
                kind: k2,
            },
        ) => {
            let celsius = match k1 {
                TempUnit::Celsius => value,
                TempUnit::Fahrenheit => (value - 32.0) * (5.0 / 9.0),
                TempUnit::Kelvin => value - 273.15,
            };
            let converted = match k2 {
                TempUnit::Celsius => celsius,
                TempUnit::Fahrenheit => celsius * (9.0 / 5.0) + 32.0,
                TempUnit::Kelvin => celsius + 273.15,
            };
            let result = format_f64_clean(converted);
            let formatted = format!("{result} {to_c}");
            Ok(UnitConversionResult {
                value,
                from_unit: from_c.into(),
                to_unit: to_c.into(),
                result,
                formatted,
                category: UnitCategory::Temperature.label().into(),
            })
        }
        _ => Err(format!(
            "Cannot convert incompatible unit types '{from_unit}' and '{to_unit}'."
        )),
    }
}

/* ========================================================================== */
/* Current Date & Time                                                        */
/* ========================================================================== */

fn utc_components_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32, &'static str) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // 1970-01-01 was a Thursday (index 4 when Sunday=0).
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];

    // Howard Hinnant civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32, hour, minute, second, weekday)
}

fn get_current_datetime_payload() -> (String, String) {
    let unix_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    #[cfg(unix)]
    if let Ok(output) = std::process::Command::new("date")
        .arg("+%Y-%m-%d|%H:%M:%S|%z|%Z|%A|%Y-%m-%dT%H:%M:%S%z")
        .output()
        && output.status.success()
    {
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let parts: Vec<&str> = raw.split('|').collect();
        if parts.len() == 6 {
            let model_json = serde_json::to_string(&json!({
                "localDate": parts[0],
                "localTime": parts[1],
                "utcOffset": parts[2],
                "timezone": parts[3],
                "dayOfWeek": parts[4],
                "iso8601": parts[5],
                "unixTimestamp": unix_secs,
            }))
            .unwrap_or_else(|_| raw.clone());
            let ui_summary = format!("{} {} ({})", parts[0], parts[1], parts[3]);
            return (model_json, ui_summary);
        }
    }

    let (year, month, day, hour, minute, second, weekday) = utc_components_from_unix(unix_secs);
    let iso = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z");
    let model_json = serde_json::to_string(&json!({
        "utcDate": format!("{year:04}-{month:02}-{day:02}"),
        "utcTime": format!("{hour:02}:{minute:02}:{second:02}"),
        "timezone": "UTC",
        "dayOfWeek": weekday,
        "iso8601": iso,
        "unixTimestamp": unix_secs,
    }))
    .unwrap_or_else(|_| iso.clone());
    (
        model_json,
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_exact_decimal_and_integer_arithmetic() {
        let res = evaluate_math_expression("0.1 + 0.2").unwrap();
        assert_eq!(res.result, "0.3");
        assert!(res.is_exact);

        let big = evaluate_math_expression("123456789 * 987654321").unwrap();
        assert_eq!(big.result, "121932631112635269");
        assert!(big.is_exact);

        let frac = evaluate_math_expression("1 / 3 + 2 / 3").unwrap();
        assert_eq!(frac.result, "1");
        assert!(frac.is_exact);

        let repeating = evaluate_math_expression("1 / 3").unwrap();
        assert_eq!(repeating.exact_fraction.as_deref(), Some("1/3"));
        assert!(repeating.is_exact);
    }

    #[test]
    fn evaluates_precedence_percentages_and_implicit_multiplication() {
        assert_eq!(
            evaluate_math_expression("2 + 3 * 4 ^ 2").unwrap().result,
            "50"
        );
        assert_eq!(evaluate_math_expression("2^3^2").unwrap().result, "512");
        assert_eq!(evaluate_math_expression("15% * 200").unwrap().result, "30");
        assert_eq!(evaluate_math_expression("17 % 5").unwrap().result, "2");
        assert_eq!(evaluate_math_expression("2(3 + 4)").unwrap().result, "14");
        assert_eq!(evaluate_math_expression("5!").unwrap().result, "120");
        assert_eq!(evaluate_math_expression("√144 + 3").unwrap().result, "15");
    }

    #[test]
    fn evaluates_scientific_functions_stats_and_variables() {
        let trig = evaluate_math_expression("sin(pi / 6)").unwrap();
        assert_eq!(trig.result, "0.5");

        let log_res = evaluate_math_expression("log(1000) + log2(8)").unwrap();
        assert_eq!(log_res.result, "6");

        let comb = evaluate_math_expression("ncr(10, 3) + gcd(48, 18)").unwrap();
        assert_eq!(comb.result, "126");

        let stats = evaluate_math_expression("avg(10, 20, 30, 40)").unwrap();
        assert_eq!(stats.result, "25");

        let steps =
            evaluate_math_expression("r = 0.06 / 12; n = 12; p = 1000; round(p * (1 + r)^n, 2)")
                .unwrap();
        assert_eq!(steps.result, "1061.68");
    }

    #[test]
    fn rejects_invalid_math_safely() {
        assert!(evaluate_math_expression("10 / 0").is_err());
        assert!(evaluate_math_expression("sqrt(-4)").is_err());
        assert!(evaluate_math_expression("unknown_var + 1").is_err());
    }

    #[test]
    fn converts_units_accurately() {
        let len = convert_units(10.0, "km", "mi").unwrap();
        assert_eq!(len.formatted, "6.2137119223733 mi");

        let temp = convert_units(100.0, "C", "F").unwrap();
        assert_eq!(temp.result, "212");

        let data = convert_units(2.0, "GiB", "MiB").unwrap();
        assert_eq!(data.result, "2048");

        assert!(convert_units(1.0, "kg", "km").is_err());
    }
}
