//! Upgraded zero-config Web Search & structure-preserving URL reader.
//!
//! Used by both Chat and Code modes when Web access is enabled:
//! - Shared connection-pooled `reqwest::Client` with redirect-safe SSRF guard.
//! - Multi-backend fallback: DuckDuckGo HTML -> DuckDuckGo Lite.
//! - Supports `recency` (`day | week | month | year`), `domains` (`site:` scoping),
//!   and optional parallel top-result excerpt pre-fetching (`include_excerpts`).
//! - `fetch_url` extracts `<main>` / `<article>` as readable Markdown preserving
//!   headings, list items, and fenced `<pre><code>` blocks, plus `offset` pagination.

use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::agent::tools::{MAX_COMMAND_OUTPUT_CHARS, ToolOutcome};

const MAX_WEB_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_EXCERPT_CHARS: usize = 1_400;
const EXCERPT_FETCH_TIMEOUT: Duration = Duration::from_millis(2_500);
const WEB_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Return today's UTC date as `YYYY-MM-DD` (zero external dependencies).
pub fn current_utc_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m, d)
}

/// Check whether a URL host points to localhost, link-local, or private RFC1918 space.
pub fn is_disallowed_web_host(url: &str) -> bool {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let authority = without_scheme.split('/').next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();

    host.is_empty()
        || host == "localhost"
        || host == "0.0.0.0"
        || host == "::1"
        || host.ends_with(".local")
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || (host.starts_with("172.")
            && host
                .split('.')
                .nth(1)
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|octet| (16..=31).contains(&octet)))
}

fn shared_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let res = CLIENT.get_or_init(|| {
        let policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("Too many redirects");
            }
            let target = attempt.url().as_str();
            if is_disallowed_web_host(target) {
                return attempt.error("Redirect target is a disallowed private/local address");
            }
            attempt.follow()
        });
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(WEB_USER_AGENT)
            .redirect(policy)
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(6)
            .build()
            .map_err(|err| format!("Failed to initialize HTTP client: {err}"))
    });
    res.as_ref().map_err(Clone::clone)
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn strip_tag_block(html: &str, open_prefix: &str, close_tag: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let lower = html.to_ascii_lowercase();
    let mut i = 0usize;
    while i < html.len() {
        if let Some(rel_start) = lower[i..].find(open_prefix) {
            let abs_start = i + rel_start;
            out.push_str(&html[i..abs_start]);
            if let Some(rel_end) = lower[abs_start..].find(close_tag) {
                i = abs_start + rel_end + close_tag.len();
            } else {
                break;
            }
        } else {
            out.push_str(&html[i..]);
            break;
        }
    }
    out
}

fn extract_preferred_main(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    for (open, close) in [("<main", "</main>"), ("<article", "</article>")] {
        if let Some(start) = lower.find(open)
            && let Some(rel_gt) = lower[start..].find('>')
            && let Some(rel_end) = lower[start + rel_gt + 1..].rfind(close)
        {
            let slice = &html[start + rel_gt + 1..start + rel_gt + 1 + rel_end];
            if slice.len() >= 200 {
                return slice;
            }
        }
    }
    html
}

/// Convert HTML into readable Markdown preserving headings, list items,
/// paragraph breaks, and fenced `<pre><code>` blocks while stripping noise.
pub fn html_to_readable_markdown(html: &str) -> String {
    let mut s = extract_preferred_main(html).to_string();
    for (open, close) in [
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<noscript", "</noscript>"),
        ("<svg", "</svg>"),
        ("<nav", "</nav>"),
        ("<footer", "</footer>"),
        ("<aside", "</aside>"),
        ("<form", "</form>"),
        ("<iframe", "</iframe>"),
    ] {
        s = strip_tag_block(&s, open, close);
    }

    let mut out = String::with_capacity(s.len() / 2);
    let mut in_pre = false;
    let mut in_tag = false;
    let mut tag_buf = String::new();
    let mut last_was_space = false;

    for ch in s.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tag = tag_buf.trim().to_ascii_lowercase();
                let name = tag.split_whitespace().next().unwrap_or("");
                match name {
                    "pre" => {
                        out.push_str("\n```\n");
                        in_pre = true;
                        last_was_space = true;
                    }
                    "/pre" => {
                        out.push_str("\n```\n");
                        in_pre = false;
                        last_was_space = true;
                    }
                    "h1" => {
                        out.push_str("\n\n# ");
                        last_was_space = true;
                    }
                    "h2" => {
                        out.push_str("\n\n## ");
                        last_was_space = true;
                    }
                    "h3" => {
                        out.push_str("\n\n### ");
                        last_was_space = true;
                    }
                    "h4" => {
                        out.push_str("\n\n#### ");
                        last_was_space = true;
                    }
                    "/h1" | "/h2" | "/h3" | "/h4" | "/p" | "/div" | "/tr" | "/section" => {
                        if !in_pre {
                            out.push('\n');
                            last_was_space = true;
                        }
                    }
                    "br" => {
                        out.push('\n');
                        last_was_space = true;
                    }
                    "li" => {
                        out.push_str("\n- ");
                        last_was_space = true;
                    }
                    _ => {}
                }
                tag_buf.clear();
            } else {
                tag_buf.push(ch);
            }
            continue;
        }

        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }

        if in_pre {
            out.push(ch);
            last_was_space = ch.is_whitespace();
        } else if ch.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(ch);
            last_was_space = false;
        }
    }

    let decoded = decode_html_entities(&out);
    let mut lines = Vec::new();
    let mut blank_run = 0usize;
    for line in decoded.lines() {
        let trimmed = if line.starts_with("```") {
            line.trim()
        } else {
            line.trim_end()
        };
        if trimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                lines.push(String::new());
            }
        } else {
            blank_run = 0;
            lines.push(trimmed.trim_start().to_string());
        }
    }
    lines.join("\n").trim().to_string()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        } else if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

fn extract_ddg_target_url(href: &str) -> String {
    let decoded_href = decode_html_entities(href);
    if let Some(pos) = decoded_href.find("uddg=") {
        let rest = &decoded_href[pos + 5..];
        let encoded = rest.split('&').next().unwrap_or(rest);
        return percent_decode(encoded);
    }
    if decoded_href.starts_with("//") {
        format!("https:{decoded_href}")
    } else {
        decoded_href
    }
}

fn parse_ddg_html_results(html: &str, max_results: usize) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut cursor = html;
    while results.len() < max_results {
        let Some(anchor_idx) = cursor.find("result__a") else {
            break;
        };
        let tag_start = cursor[..anchor_idx].rfind('<').unwrap_or(anchor_idx);
        let segment = &cursor[tag_start..];
        let Some(tag_end) = segment.find('>') else {
            break;
        };
        let open_tag = &segment[..tag_end];
        let href = open_tag
            .find("href=\"")
            .and_then(|h| {
                let after = &open_tag[h + 6..];
                after.find('"').map(|end| &after[..end])
            })
            .unwrap_or("");
        let url = extract_ddg_target_url(href);

        let after_open = &segment[tag_end + 1..];
        let Some(close_a) = after_open.find("</a>") else {
            break;
        };
        let title = html_to_readable_markdown(&after_open[..close_a]).replace('\n', " ");

        let after_title = &after_open[close_a + 4..];
        let next_anchor = after_title.find("result__a").unwrap_or(after_title.len());
        let chunk = &after_title[..next_anchor];
        let snippet = chunk
            .find("result__snippet")
            .and_then(|s_idx| {
                let s_rest = &chunk[s_idx..];
                let s_open = s_rest.find('>')?;
                let body = &s_rest[s_open + 1..];
                let s_close = body.find("</a>").or_else(|| body.find("</div>"))?;
                Some(html_to_readable_markdown(&body[..s_close]).replace('\n', " "))
            })
            .unwrap_or_default();

        if !title.is_empty() && !url.is_empty() {
            results.push((title, url, snippet));
        }
        cursor = &after_title[next_anchor..];
    }
    results
}

fn parse_ddg_lite_results(html: &str, max_results: usize) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut cursor = html;
    while results.len() < max_results {
        let Some(anchor_idx) = cursor.find("class='result-link'") else {
            break;
        };
        let tag_start = cursor[..anchor_idx].rfind('<').unwrap_or(anchor_idx);
        let segment = &cursor[tag_start..];
        let Some(tag_end) = segment.find('>') else {
            break;
        };
        let open_tag = &segment[..tag_end];
        let href = open_tag
            .find("href=\"")
            .and_then(|h| {
                let after = &open_tag[h + 6..];
                after.find('"').map(|end| &after[..end])
            })
            .unwrap_or("");
        let url = extract_ddg_target_url(href);

        let after_open = &segment[tag_end + 1..];
        let Some(close_a) = after_open.find("</a>") else {
            break;
        };
        let title = html_to_readable_markdown(&after_open[..close_a]).replace('\n', " ");

        let after_title = &after_open[close_a + 4..];
        let next_anchor = after_title
            .find("class='result-link'")
            .unwrap_or(after_title.len());
        let chunk = &after_title[..next_anchor];
        let snippet = chunk
            .find("result-snippet")
            .and_then(|s_idx| {
                let s_rest = &chunk[s_idx..];
                let s_open = s_rest.find('>')?;
                let body = &s_rest[s_open + 1..];
                let s_close = body.find("</td>")?;
                Some(html_to_readable_markdown(&body[..s_close]).replace('\n', " "))
            })
            .unwrap_or_default();

        if !title.is_empty() && !url.is_empty() {
            results.push((title, url, snippet));
        }
        cursor = &after_title[next_anchor..];
    }
    results
}

fn build_scoped_query(query: &str, domains: &[String]) -> String {
    if domains.is_empty() {
        return query.to_string();
    }
    let sites: Vec<String> = domains
        .iter()
        .map(|d| d.trim().trim_start_matches("site:"))
        .filter(|d| !d.is_empty())
        .map(|d| format!("site:{d}"))
        .collect();
    if sites.is_empty() {
        query.to_string()
    } else if sites.len() == 1 {
        format!("{query} {}", sites[0])
    } else {
        format!("{query} ({})", sites.join(" OR "))
    }
}

fn recency_to_ddg_df(recency: Option<&str>) -> Option<&'static str> {
    match recency.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
        Some("day" | "d" | "24h" | "today") => Some("d"),
        Some("week" | "w" | "7d") => Some("w"),
        Some("month" | "m" | "30d") => Some("m"),
        Some("year" | "y" | "1y") => Some("y"),
        _ => None,
    }
}

async fn fetch_quick_excerpt(client: &reqwest::Client, url: &str) -> Option<String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) || is_disallowed_web_host(url) {
        return None;
    }
    let resp = tokio::time::timeout(EXCERPT_FETCH_TIMEOUT, client.get(url).send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = tokio::time::timeout(EXCERPT_FETCH_TIMEOUT, resp.bytes())
        .await
        .ok()?
        .ok()?;
    let slice = &bytes[..bytes.len().min(MAX_WEB_RESPONSE_BYTES)];
    let raw = String::from_utf8_lossy(slice);
    let md = html_to_readable_markdown(&raw);
    if md.is_empty() {
        return None;
    }
    let excerpt: String = md.chars().take(MAX_EXCERPT_CHARS).collect();
    Some(excerpt)
}

/// Search the public web with DuckDuckGo HTML -> Lite fallback, optional
/// recency/domain filters, and optional parallel top-result excerpt fetching.
pub async fn web_search(arguments: &Value) -> Result<ToolOutcome, String> {
    let raw_query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'query' argument.".to_string())?;
    let max_results = arguments
        .get("max_results")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(1, 10))
        .unwrap_or(6);
    let recency = arguments.get("recency").and_then(|v| v.as_str());
    let domains: Vec<String> = arguments
        .get("domains")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let include_excerpts = arguments
        .get("include_excerpts")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let scoped_query = build_scoped_query(raw_query, &domains);
    let client = shared_client()?;
    let df_param = recency_to_ddg_df(recency)
        .map(|df| format!("&df={df}"))
        .unwrap_or_default();

    let mut results = Vec::new();
    let mut engine = "duckduckgo-html";

    // Primary: DuckDuckGo HTML
    let html_url = format!(
        "https://html.duckduckgo.com/html/?q={}{df_param}",
        percent_encode_query(&scoped_query)
    );
    if let Ok(resp) = client.get(&html_url).send().await
        && resp.status().is_success()
        && let Ok(body) = resp.text().await
    {
        results = parse_ddg_html_results(&body, max_results);
    }

    // Fallback: DuckDuckGo Lite
    if results.is_empty() {
        engine = "duckduckgo-lite";
        let lite_url = format!(
            "https://lite.duckduckgo.com/lite/?q={}{df_param}",
            percent_encode_query(&scoped_query)
        );
        if let Ok(resp) = client.get(&lite_url).send().await
            && resp.status().is_success()
            && let Ok(body) = resp.text().await
        {
            results = parse_ddg_lite_results(&body, max_results);
        }
    }

    if results.is_empty() {
        let msg = format!("No web results found for \"{raw_query}\".");
        return Ok(ToolOutcome {
            content_for_model: msg.clone(),
            ui_result: msg,
        });
    }

    // Optionally pre-fetch top 2 results concurrently to save an LLM round-trip.
    let mut excerpts: Vec<Option<String>> = vec![None; results.len()];
    if include_excerpts {
        let first_url = results.first().map(|r| r.1.clone());
        let second_url = results.get(1).map(|r| r.1.clone());
        let (e0, e1) = tokio::join!(
            async {
                match first_url {
                    Some(u) => fetch_quick_excerpt(client, &u).await,
                    None => None,
                }
            },
            async {
                match second_url {
                    Some(u) => fetch_quick_excerpt(client, &u).await,
                    None => None,
                }
            }
        );
        if let Some(slot) = excerpts.get_mut(0) {
            *slot = e0;
        }
        if let Some(slot) = excerpts.get_mut(1) {
            *slot = e1;
        }
    }

    let mut lines = Vec::with_capacity(results.len() * 4 + 1);
    lines.push(format!(
        "Web results for \"{raw_query}\" (engine: {engine}, date: {}):",
        current_utc_date()
    ));
    for (idx, (title, url, snippet)) in results.iter().enumerate() {
        lines.push(format!("{}. {title}", idx + 1));
        lines.push(format!("   URL: {url}"));
        if !snippet.is_empty() {
            lines.push(format!("   Snippet: {snippet}"));
        }
        if let Some(excerpt) = &excerpts[idx] {
            lines.push(format!("   Excerpt:\n{excerpt}"));
        }
    }

    Ok(ToolOutcome {
        content_for_model: lines.join("\n"),
        ui_result: format!("Found {} web result(s) for \"{raw_query}\".", results.len()),
    })
}

/// Fetch and extract readable Markdown/text from a public HTTP(S) URL.
/// Supports `offset` pagination for long documentation pages.
pub async fn fetch_url(arguments: &Value) -> Result<ToolOutcome, String> {
    let url = arguments
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'url' argument.".to_string())?;
    let offset = arguments
        .get("offset")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(0);

    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only http:// and https:// URLs are supported.".to_string());
    }
    if is_disallowed_web_host(url) {
        return Err("Refusing to fetch localhost or private network addresses.".to_string());
    }

    let client = shared_client()?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("Failed to fetch {url}: {err}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Fetching {url} returned HTTP {}",
            response.status()
        ));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("Failed reading response body: {err}"))?
    {
        if bytes.len() >= MAX_WEB_RESPONSE_BYTES {
            break;
        }
        let remaining = MAX_WEB_RESPONSE_BYTES - bytes.len();
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }

    let raw = String::from_utf8_lossy(&bytes);
    let extracted = if content_type.contains("json") {
        serde_json::from_str::<Value>(&raw)
            .and_then(|v| serde_json::to_string_pretty(&v))
            .unwrap_or_else(|_| raw.trim().to_string())
    } else if content_type.contains("html") || raw.trim_start().starts_with('<') {
        html_to_readable_markdown(&raw)
    } else {
        raw.trim().to_string()
    };

    let total_chars = extracted.chars().count();
    let window: String = extracted
        .chars()
        .skip(offset)
        .take(MAX_COMMAND_OUTPUT_CHARS)
        .collect();
    let shown_chars = window.chars().count();
    let has_more = offset + shown_chars < total_chars;
    let suffix = if has_more {
        format!(
            "\n\n[Showing chars {offset}..{} of {total_chars}. Call fetch_url with offset={} to read more.]",
            offset + shown_chars,
            offset + shown_chars
        )
    } else {
        String::new()
    };

    Ok(ToolOutcome {
        content_for_model: format!("URL: {url}\n\n{window}{suffix}"),
        ui_result: format!("Fetched {shown_chars} chars from {url}."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_markdown_preserves_headings_and_code_blocks() {
        let html = r#"
            <html><body>
                <nav>Skip menu</nav>
                <main>
                    <h1>Next.js Guide</h1>
                    <p>Use this snippet:</p>
                    <pre><code>export default function Page() {
  return &lt;div&gt;Hi&lt;/div&gt;;
}</code></pre>
                </main>
                <footer>Copyright 2026</footer>
            </body></html>
        "#;
        let md = html_to_readable_markdown(html);
        assert!(md.contains("# Next.js Guide"));
        assert!(md.contains("```"));
        assert!(md.contains("return <div>Hi</div>;"));
        assert!(!md.contains("Skip menu"));
        assert!(!md.contains("Copyright 2026"));
    }

    #[test]
    fn ssrf_guard_blocks_private_and_local_hosts() {
        assert!(is_disallowed_web_host("http://localhost:8080/api"));
        assert!(is_disallowed_web_host("http://127.0.0.1/secret"));
        assert!(is_disallowed_web_host("http://192.168.1.5/admin"));
        assert!(is_disallowed_web_host("http://10.0.0.1/internal"));
        assert!(is_disallowed_web_host("http://172.16.0.1/meta"));
        assert!(is_disallowed_web_host("http://169.254.169.254/latest"));
        assert!(!is_disallowed_web_host("https://nextjs.org/docs"));
    }

    #[test]
    fn scoped_query_and_recency_formatting() {
        assert_eq!(
            build_scoped_query("useEffect", &["react.dev".into()]),
            "useEffect site:react.dev"
        );
        assert_eq!(
            build_scoped_query("routing", &["nextjs.org".into(), "react.dev".into()]),
            "routing (site:nextjs.org OR site:react.dev)"
        );
        assert_eq!(recency_to_ddg_df(Some("week")), Some("w"));
        assert_eq!(recency_to_ddg_df(Some("year")), Some("y"));
        assert_eq!(recency_to_ddg_df(None), None);
    }

    #[test]
    fn current_utc_date_is_iso_formatted() {
        let d = current_utc_date();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
        assert_eq!(&d[7..8], "-");
    }
}
