use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use regex::Regex;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, LOCATION};
use reqwest::{Client, StatusCode, redirect};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{NcxError, Result};
use crate::ncx::client::ensure_pq_tls_provider;
use crate::ncx::types::ToolDefinition;
use crate::security::{ApprovalRequest, RiskLevel};

/// Maximum raw response body downloaded per web request (2 MiB).
pub const MAX_WEB_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Default extracted character budget returned to the LLM per fetched page.
pub const DEFAULT_WEB_MAX_CHARS: usize = 12_000;
/// Hard ceiling for extracted characters returned to the LLM per fetched page.
pub const MAX_WEB_MAX_CHARS: usize = 16_000;
/// Maximum HTTP redirect hops followed manually (each hop is re-validated against SSRF).
const MAX_REDIRECT_HOPS: usize = 5;
/// Per-hop network connect timeout.
const WEB_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Per-hop overall request timeout.
const WEB_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Returns true if `name` is one of the built-in read-only web research tools.
pub fn is_web_tool(name: &str) -> bool {
    matches!(name, "fetch_url" | "web_search")
}

/// OpenAI function-tool definitions for NCX-Agent's built-in read-only web tools.
pub fn web_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition::function(
            "fetch_url",
            "Fetch a public web page (https:// or http://) and extract its title, description, and readable text content. Use this whenever the user shares a website URL or asks to summarize, inspect, or read an online page, documentation URL, or JSON endpoint. Strictly read-only and blocks local/private/LAN/metadata addresses.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Public HTTP or HTTPS URL to fetch (e.g. https://nucomputex.com)"
                    },
                    "max_chars": {
                        "type": "integer",
                        "description": "Optional maximum characters of extracted text to return (default 12000, max 16000)"
                    }
                },
                "required": ["url"]
            }),
        ),
        ToolDefinition::function(
            "web_search",
            "Search public web knowledge APIs (DuckDuckGo Instant Answers & Wikipedia) for summaries, definitions, topics, and reference URLs. Follow up with `fetch_url` to read any returned webpage in full.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query keywords"
                    },
                    "max_results": {
                        "type": "integer",
                        "description": "Maximum number of results to return (default 6, max 10)"
                    }
                },
                "required": ["query"]
            }),
        ),
    ]
}

/// Builds an `ApprovalRequest` for a built-in read-only web tool (used under `AskAlways`
/// or for live tool card labels).
pub fn prepare_web_tool_approval(tool_name: &str, args: &Value) -> Result<ApprovalRequest> {
    match tool_name {
        "fetch_url" => {
            let raw_url = args
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    NcxError::Tool("`fetch_url` requires a non-empty `url`".to_owned())
                })?;
            let parsed = parse_and_prevalidate_public_url(raw_url)?;
            let host = parsed.host_str().unwrap_or("website");
            Ok(ApprovalRequest {
                id: uuid::Uuid::new_v4(),
                tool_name: "fetch_url".to_owned(),
                source_label: format!("Web · {host}"),
                summary: format!("Fetch public webpage {parsed}"),
                risk: RiskLevel::ReadOnly,
                warnings: vec![
                    "Sends a credential-free read-only HTTP GET to a validated public host (blocks localhost, private LAN, and cloud metadata IPs).".to_owned(),
                ],
                preview: parsed.to_string(),
                is_diff: false,
            })
        }
        "web_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    NcxError::Tool("`web_search` requires a non-empty `query`".to_owned())
                })?;
            let clipped: String = query.chars().take(120).collect();
            Ok(ApprovalRequest {
                id: uuid::Uuid::new_v4(),
                tool_name: "web_search".to_owned(),
                source_label: "Web Search".to_owned(),
                summary: format!("Search the web for \"{clipped}\""),
                risk: RiskLevel::ReadOnly,
                warnings: vec![
                    "Queries public web search APIs without sending any NCX API keys or local workspace data.".to_owned(),
                ],
                preview: clipped,
                is_diff: false,
            })
        }
        _ => Err(NcxError::Tool(format!("unknown web tool `{tool_name}`"))),
    }
}

/// Executes a built-in read-only web tool (`fetch_url` or `web_search`).
pub async fn execute_web_tool(
    tool_name: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<String> {
    match tool_name {
        "fetch_url" => {
            let raw_url = args
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    NcxError::Tool("`fetch_url` requires a non-empty `url`".to_owned())
                })?;
            let max_chars = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .map(|n| (n as usize).clamp(500, MAX_WEB_MAX_CHARS))
                .unwrap_or(DEFAULT_WEB_MAX_CHARS);
            fetch_public_url(raw_url, max_chars, cancel).await
        }
        "web_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    NcxError::Tool("`web_search` requires a non-empty `query`".to_owned())
                })?;
            let max_results = args
                .get("max_results")
                .and_then(Value::as_u64)
                .map(|n| (n as usize).clamp(1, 10))
                .unwrap_or(6);
            run_public_web_search(query, max_results, cancel).await
        }
        _ => Err(NcxError::Tool(format!("unknown web tool `{tool_name}`"))),
    }
}

/// Parses and statically validates a URL before any DNS lookup or network I/O.
/// Automatically prepends `https://` when a bare domain like `nucomputex.com` is supplied.
pub fn parse_and_prevalidate_public_url(raw: &str) -> Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(NcxError::Security(
            "URL must be non-empty and at most 2048 characters".to_owned(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(NcxError::Security(
            "URL must not contain control characters".to_owned(),
        ));
    }

    let candidate = if !trimmed.contains("://")
        && trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        format!("https://{trimmed}")
    } else {
        trimmed.to_owned()
    };

    let parsed = Url::parse(&candidate)
        .map_err(|e| NcxError::Security(format!("invalid URL '{trimmed}': {e}")))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(NcxError::Security(format!(
                "blocked unsupported URL scheme '{other}://' (only http:// and https:// are permitted)"
            )));
        }
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(NcxError::Security(
            "URLs with embedded credentials are blocked".to_owned(),
        ));
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| NcxError::Security("URL is missing a hostname".to_owned()))?;
    validate_hostname_not_internal(host)?;

    Ok(parsed)
}

fn validate_hostname_not_internal(raw_host: &str) -> Result<()> {
    let host = raw_host
        .trim()
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();

    if host.is_empty() {
        return Err(NcxError::Security("URL hostname is empty".to_owned()));
    }

    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
        || host.ends_with(".home.arpa")
        || host.ends_with(".localdomain")
        || host == "metadata.google.internal"
        || host == "metadata.goog"
        || host == "instance-data"
    {
        return Err(NcxError::Security(format!(
            "blocked access to internal/local hostname '{raw_host}'"
        )));
    }

    if let Ok(ip) = host.parse::<IpAddr>()
        && !is_public_unicast_ip(ip)
    {
        return Err(NcxError::Security(format!(
            "blocked access to non-public IP address '{ip}'"
        )));
    }

    Ok(())
}

/// Strictly returns `true` ONLY for globally routable public unicast IPv4 / IPv6 addresses.
/// Rejects loopback, RFC1918 LAN, link-local / cloud metadata (`169.254.169.254`), CGNAT,
/// multicast, broadcast, unspecified, documentation, benchmarking, ULA, and IPv4-mapped IPv6
/// representations of any blocked IPv4 range.
pub fn is_public_unicast_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    // 0.0.0.0/8 ("This network" / unspecified)
    if a == 0 {
        return false;
    }
    // 10.0.0.0/8 (RFC1918 private)
    if a == 10 {
        return false;
    }
    // 100.64.0.0/10 (RFC6598 CGNAT / Tailscale / shared address space)
    if a == 100 && (64..=127).contains(&b) {
        return false;
    }
    // 127.0.0.0/8 (loopback)
    if a == 127 {
        return false;
    }
    // 169.254.0.0/16 (link-local & AWS/GCP/Azure cloud metadata 169.254.169.254)
    if a == 169 && b == 254 {
        return false;
    }
    // 172.16.0.0/12 (RFC1918 private)
    if a == 172 && (16..=31).contains(&b) {
        return false;
    }
    // 192.0.0.0/24 (IETF protocol assignments) & 192.0.2.0/24 (TEST-NET-1)
    if a == 192 && b == 0 && (c == 0 || c == 2) {
        return false;
    }
    // 192.168.0.0/16 (RFC1918 private)
    if a == 192 && b == 168 {
        return false;
    }
    // 198.18.0.0/15 (benchmarking)
    if a == 198 && (18..=19).contains(&b) {
        return false;
    }
    // 198.51.100.0/24 (TEST-NET-2)
    if a == 198 && b == 51 && c == 100 {
        return false;
    }
    // 203.0.113.0/24 (TEST-NET-3)
    if a == 203 && b == 0 && c == 113 {
        return false;
    }
    // 224.0.0.0/4 (multicast) & 240.0.0.0/4 (reserved + 255.255.255.255 broadcast)
    if a >= 224 {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    let segs = ip.segments();
    // fc00::/7 (Unique Local Addresses - private IPv6)
    if (segs[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // fe80::/10 (Link-local) and fec0::/10 (Deprecated site-local)
    if (segs[0] & 0xffc0) == 0xfe80 || (segs[0] & 0xffc0) == 0xfec0 {
        return false;
    }
    // 2001:db8::/32 (Documentation)
    if segs[0] == 0x2001 && segs[1] == 0x0db8 {
        return false;
    }
    // 64:ff9b::/96 (NAT64 well-known prefix -> embeds IPv4 in last 32 bits)
    if segs[0] == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
    {
        let embedded = Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    // Only allow global unicast range 2000::/3
    (segs[0] & 0xe000) == 0x2000
}

async fn resolve_public_socket_addr(url: &Url, cancel: &CancellationToken) -> Result<SocketAddr> {
    let host = url
        .host_str()
        .ok_or_else(|| NcxError::Security("URL is missing a hostname".to_owned()))?;
    validate_hostname_not_internal(host)?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| NcxError::Security("URL is missing a valid port".to_owned()))?;

    let lookup_host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = tokio::select! {
        _ = cancel.cancelled() => return Err(NcxError::Cancelled),
        res = tokio::net::lookup_host((lookup_host, port)) => {
            res.map_err(|e| NcxError::Network(format!("DNS lookup failed for '{host}': {e}")))?
                .collect()
        }
    };

    if addrs.is_empty() {
        return Err(NcxError::Network(format!(
            "DNS lookup returned no IP addresses for '{host}'"
        )));
    }

    // Fail closed if ANY resolved record points at a non-public/internal IP (blocks split-horizon /
    // mixed-record DNS rebinding tricks).
    for addr in &addrs {
        if !is_public_unicast_ip(addr.ip()) {
            return Err(NcxError::Security(format!(
                "blocked SSRF target: '{host}' resolved to non-public IP {}",
                addr.ip()
            )));
        }
    }

    // Prefer IPv4 when available for fastest connectivity on dual-stack networks without IPv6 routing.
    Ok(addrs
        .iter()
        .copied()
        .find(|a| a.is_ipv4())
        .unwrap_or(addrs[0]))
}

fn build_pinned_web_client(host: &str, pinned_addr: SocketAddr) -> Result<Client> {
    let _ = ensure_pq_tls_provider();
    let clean_host = host.trim_start_matches('[').trim_end_matches(']');
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static(
            "text/html, application/xhtml+xml, application/json, text/plain;q=0.9, */*;q=0.1",
        ),
    );
    let builder = Client::builder()
        .user_agent(format!(
            "NCX-Agent/{} (+https://github.com/y3tiCrypto/ncx-agent)",
            env!("CARGO_PKG_VERSION")
        ))
        .default_headers(headers)
        .connect_timeout(WEB_CONNECT_TIMEOUT)
        .timeout(WEB_REQUEST_TIMEOUT)
        .redirect(redirect::Policy::none());

    // Pin DNS to the exact pre-validated public IP (anti-DNS-rebinding) unless host is already an IP literal.
    let builder = if clean_host.parse::<IpAddr>().is_err() {
        builder.resolve(clean_host, pinned_addr)
    } else {
        builder
    };

    builder
        .build()
        .map_err(|e| NcxError::Network(format!("failed constructing web HTTP client: {e}")))
}

struct FetchedHttpBody {
    final_url: Url,
    status: StatusCode,
    content_type: String,
    bytes: Vec<u8>,
}

async fn fetch_public_http_bytes(
    raw_url: &str,
    max_bytes: usize,
    cancel: &CancellationToken,
) -> Result<FetchedHttpBody> {
    let mut current_url = parse_and_prevalidate_public_url(raw_url)?;

    for hop in 0..=MAX_REDIRECT_HOPS {
        let pinned_addr = resolve_public_socket_addr(&current_url, cancel).await?;
        let host = current_url
            .host_str()
            .ok_or_else(|| NcxError::Security("URL is missing a hostname".to_owned()))?;
        let client = build_pinned_web_client(host, pinned_addr)?;

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = client.get(current_url.clone()).send() => {
                res.map_err(|e| NcxError::Network(format!("failed fetching {current_url}: {e}")))?
            }
        };

        let status = resp.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECT_HOPS {
                return Err(NcxError::Network(format!(
                    "too many HTTP redirects (>{MAX_REDIRECT_HOPS}) while fetching {current_url}"
                )));
            }
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    NcxError::Network(format!(
                        "{current_url} returned redirect {status} without a Location header"
                    ))
                })?;
            let next_url = current_url
                .join(loc.trim())
                .map_err(|e| NcxError::Security(format!("invalid redirect target '{loc}': {e}")))?;
            // Re-validate scheme, credentials, and hostname on every hop.
            current_url = parse_and_prevalidate_public_url(next_url.as_str())?;
            continue;
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        if !status.is_success() {
            return Err(NcxError::ApiHttp {
                status: status.as_u16(),
                message: format!(
                    "website returned HTTP {} for {current_url}",
                    status.as_u16()
                ),
            });
        }

        if !is_allowed_readable_content_type(&content_type) {
            return Err(NcxError::Tool(format!(
                "unsupported content type '{content_type}' at {current_url} (only text, HTML, Markdown, JSON, and XML pages are readable)"
            )));
        }

        let init_cap = resp
            .content_length()
            .and_then(|n| usize::try_from(n).ok())
            .map(|n| n.min(max_bytes))
            .unwrap_or(8192);
        let mut out = Vec::with_capacity(init_cap);
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            next = stream.next() => next,
        } {
            let bytes = chunk.map_err(|e| {
                NcxError::Network(format!("stream read error from {current_url}: {e}"))
            })?;
            let remaining = max_bytes.saturating_sub(out.len());
            if remaining == 0 {
                break;
            }
            if bytes.len() > remaining {
                out.extend_from_slice(&bytes[..remaining]);
                break;
            }
            out.extend_from_slice(&bytes);
        }

        return Ok(FetchedHttpBody {
            final_url: current_url,
            status,
            content_type,
            bytes: out,
        });
    }

    Err(NcxError::Network(
        "exceeded maximum HTTP redirect limit".to_owned(),
    ))
}

fn is_allowed_readable_content_type(ct: &str) -> bool {
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.is_empty()
        || mime.starts_with("text/")
        || mime == "application/json"
        || mime == "application/ld+json"
        || mime == "application/xml"
        || mime == "application/xhtml+xml"
        || mime == "application/rss+xml"
        || mime == "application/atom+xml"
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}

/// Single hyperlink extracted from a fetched HTML page for the pure-Rust Web Reader panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPageLink {
    pub text: String,
    pub url: String,
}

/// Structured page snapshot returned by `fetch_public_web_page` for the right-hand `Web` tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPageSnapshot {
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub body: String,
    pub links: Vec<WebPageLink>,
    pub fetched_utc: String,
}

/// Fetches a validated public web URL and returns a structured `WebPageSnapshot` including
/// extracted clickable links (re-validated against the SSRF public-URL policy).
pub async fn fetch_public_web_page(
    raw_url: &str,
    max_chars: usize,
    cancel: &CancellationToken,
) -> Result<WebPageSnapshot> {
    let fetched = fetch_public_http_bytes(raw_url, MAX_WEB_RESPONSE_BYTES, cancel).await?;
    let raw_text = String::from_utf8_lossy(&fetched.bytes);
    let is_html = fetched.content_type.contains("html")
        || raw_text.trim_start().starts_with("<!DOCTYPE")
        || raw_text.trim_start().starts_with("<!doctype")
        || raw_text.trim_start().starts_with("<html");

    let fetched_utc = jiff::Timestamp::now().to_string();
    if is_html {
        let extracted = extract_readable_html(&raw_text, max_chars);
        let links = extract_html_links(&raw_text, &fetched.final_url, 40);
        Ok(WebPageSnapshot {
            url: fetched.final_url.to_string(),
            status: fetched.status.as_u16(),
            content_type: if fetched.content_type.is_empty() {
                "text/html".to_owned()
            } else {
                fetched.content_type
            },
            title: extracted.title,
            description: extracted.description,
            body: extracted.body,
            links,
            fetched_utc,
        })
    } else {
        Ok(WebPageSnapshot {
            url: fetched.final_url.to_string(),
            status: fetched.status.as_u16(),
            content_type: if fetched.content_type.is_empty() {
                "text/plain".to_owned()
            } else {
                fetched.content_type
            },
            title: None,
            description: None,
            body: truncate_chars(raw_text.trim(), max_chars),
            links: Vec::new(),
            fetched_utc,
        })
    }
}

/// Extracts up to `max_links` safe public HTTP/HTTPS hyperlinks from HTML for in-panel navigation.
pub fn extract_html_links(html: &str, base_url: &Url, max_links: usize) -> Vec<WebPageLink> {
    static ANCHOR_RE: OnceLock<Regex> = OnceLock::new();
    let re = ANCHOR_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\s+[^>]*href\s*=\s*(?:"([^"]+)"|'([^']+)')[^>]*>([\s\S]*?)</a>"#)
            .expect("valid anchor regex")
    });
    let tag_re = html_tag_regex();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();

    for cap in re.captures_iter(html) {
        if out.len() >= max_links {
            break;
        }
        let href = cap
            .get(1)
            .or_else(|| cap.get(2))
            .map(|m| m.as_str().trim())
            .unwrap_or("");
        if href.is_empty()
            || href.starts_with('#')
            || href.to_ascii_lowercase().starts_with("javascript:")
            || href.to_ascii_lowercase().starts_with("mailto:")
        {
            continue;
        }
        let Ok(resolved) = base_url.join(href) else {
            continue;
        };
        let Ok(validated) = parse_and_prevalidate_public_url(resolved.as_str()) else {
            continue;
        };
        let url_str = validated.to_string();
        if !seen.insert(url_str.clone()) {
            continue;
        }
        let inner_raw = cap.get(3).map(|m| m.as_str()).unwrap_or("");
        let stripped = tag_re.replace_all(inner_raw, " ");
        let label = decode_html_entities(&stripped)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let text = if label.is_empty() {
            url_str.clone()
        } else {
            truncate_chars(&label, 88)
        };
        out.push(WebPageLink { text, url: url_str });
    }

    out
}

/// Fetches a validated public web URL and formats its readable content cleanly for the LLM.
pub async fn fetch_public_url(
    raw_url: &str,
    max_chars: usize,
    cancel: &CancellationToken,
) -> Result<String> {
    let fetched = fetch_public_http_bytes(raw_url, MAX_WEB_RESPONSE_BYTES, cancel).await?;
    let raw_text = String::from_utf8_lossy(&fetched.bytes);
    let is_html = fetched.content_type.contains("html")
        || raw_text.trim_start().starts_with("<!DOCTYPE")
        || raw_text.trim_start().starts_with("<!doctype")
        || raw_text.trim_start().starts_with("<html");

    if is_html {
        let extracted = extract_readable_html(&raw_text, max_chars);
        let mut out = format!(
            "URL: {}\nHTTP Status: {}\n",
            fetched.final_url,
            fetched.status.as_u16()
        );
        if let Some(title) = &extracted.title {
            out.push_str(&format!("Title: {title}\n"));
        }
        if let Some(desc) = &extracted.description {
            out.push_str(&format!("Meta Description: {desc}\n"));
        }
        out.push_str("\n--- Page Content ---\n");
        out.push_str(&extracted.body);
        Ok(out)
    } else {
        let body = truncate_chars(raw_text.trim(), max_chars);
        Ok(format!(
            "URL: {}\nHTTP Status: {}\nContent-Type: {}\n\n{}",
            fetched.final_url,
            fetched.status.as_u16(),
            if fetched.content_type.is_empty() {
                "text/plain"
            } else {
                &fetched.content_type
            },
            body
        ))
    }
}

/// Queries official public developer search APIs (DuckDuckGo Instant Answer JSON API +
/// Wikipedia MediaWiki Search API) in parallel with zero credentials and strict SSRF validation.
pub async fn run_public_web_search(
    query: &str,
    max_results: usize,
    cancel: &CancellationToken,
) -> Result<String> {
    let mut ddg_url = Url::parse("https://api.duckduckgo.com/")
        .map_err(|e| NcxError::Tool(format!("failed constructing search URL: {e}")))?;
    ddg_url
        .query_pairs_mut()
        .append_pair("q", query)
        .append_pair("format", "json")
        .append_pair("no_html", "1")
        .append_pair("skip_disambig", "1");

    let mut wiki_url = Url::parse("https://en.wikipedia.org/w/api.php")
        .map_err(|e| NcxError::Tool(format!("failed constructing wiki search URL: {e}")))?;
    wiki_url
        .query_pairs_mut()
        .append_pair("action", "query")
        .append_pair("list", "search")
        .append_pair("srsearch", query)
        .append_pair("srlimit", &max_results.clamp(1, 8).to_string())
        .append_pair("utf8", "1")
        .append_pair("format", "json");

    let (ddg_res, wiki_res) = tokio::join!(
        fetch_public_http_bytes(ddg_url.as_str(), 512 * 1024, cancel),
        fetch_public_http_bytes(wiki_url.as_str(), 512 * 1024, cancel),
    );

    let mut sections: Vec<String> = Vec::new();
    let mut result_count = 0usize;

    if let Ok(ddg) = ddg_res
        && let Ok(val) = serde_json::from_slice::<Value>(&ddg.bytes)
        && let Some((ddg_text, n)) = format_ddg_instant_answer(&val, max_results)
    {
        result_count += n;
        sections.push(ddg_text);
    }

    if let Ok(wiki) = wiki_res
        && let Ok(val) = serde_json::from_slice::<Value>(&wiki.bytes)
        && let Some((wiki_text, n)) = format_wikipedia_search(&val, max_results)
    {
        result_count += n;
        sections.push(wiki_text);
    }

    if sections.is_empty() {
        return Ok(format!(
            "No instant public web search results found for \"{query}\". If you know the exact website URL or domain (e.g. https://example.com), call `fetch_url` directly to read the live site."
        ));
    }

    Ok(format!(
        "Web Search Results for \"{query}\" ({result_count} items):\n\n{}\n\nTip: Call `fetch_url` on any URL above to read the full webpage.",
        sections.join("\n\n")
    ))
}

pub fn format_ddg_instant_answer(val: &Value, max_topics: usize) -> Option<(String, usize)> {
    let mut lines = Vec::new();
    let mut count = 0usize;

    let heading = val
        .get("Heading")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let abstract_text = val
        .get("AbstractText")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let abstract_url = val
        .get("AbstractURL")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let answer = val
        .get("Answer")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    if !answer.is_empty() {
        lines.push(format!("Instant Answer: {}", decode_html_entities(answer)));
        count += 1;
    }
    if !abstract_text.is_empty() {
        let title_prefix = if heading.is_empty() {
            String::new()
        } else {
            format!("**{}** — ", decode_html_entities(heading))
        };
        let url_suffix = if abstract_url.is_empty() {
            String::new()
        } else {
            format!("\nSource: {abstract_url}")
        };
        lines.push(format!(
            "{title_prefix}{}{url_suffix}",
            decode_html_entities(abstract_text)
        ));
        count += 1;
    }

    if let Some(topics) = val.get("RelatedTopics").and_then(Value::as_array) {
        let mut added_topics = 0usize;
        for item in topics {
            if added_topics >= max_topics {
                break;
            }
            if let (Some(text), Some(url)) = (
                item.get("Text").and_then(Value::as_str),
                item.get("FirstURL").and_then(Value::as_str),
            ) {
                let clean = decode_html_entities(text.trim());
                if !clean.is_empty() {
                    lines.push(format!("- {clean} ({url})"));
                    added_topics += 1;
                    count += 1;
                }
            } else if let Some(sub) = item.get("Topics").and_then(Value::as_array) {
                for nested in sub {
                    if added_topics >= max_topics {
                        break;
                    }
                    if let (Some(text), Some(url)) = (
                        nested.get("Text").and_then(Value::as_str),
                        nested.get("FirstURL").and_then(Value::as_str),
                    ) {
                        let clean = decode_html_entities(text.trim());
                        if !clean.is_empty() {
                            lines.push(format!("- {clean} ({url})"));
                            added_topics += 1;
                            count += 1;
                        }
                    }
                }
            }
        }
    }

    if lines.is_empty() {
        None
    } else {
        Some((
            format!("### DuckDuckGo Instant Results\n{}", lines.join("\n")),
            count,
        ))
    }
}

pub fn format_wikipedia_search(val: &Value, max_results: usize) -> Option<(String, usize)> {
    let items = val
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)?;
    if items.is_empty() {
        return None;
    }
    let tag_re = html_tag_regex();
    let mut lines = Vec::new();
    for (idx, item) in items.iter().take(max_results).enumerate() {
        let Some(title) = item.get("title").and_then(Value::as_str) else {
            continue;
        };
        let snippet_raw = item.get("snippet").and_then(Value::as_str).unwrap_or("");
        let snippet_plain = decode_html_entities(&tag_re.replace_all(snippet_raw, ""));
        let slug = title.replace(' ', "_");
        let url = format!("https://en.wikipedia.org/wiki/{slug}");
        lines.push(format!(
            "{}. **{}** — {}\n   {}",
            idx + 1,
            decode_html_entities(title),
            snippet_plain.trim(),
            url
        ));
    }
    if lines.is_empty() {
        None
    } else {
        let count = lines.len();
        Some((
            format!("### Reference Articles\n{}", lines.join("\n")),
            count,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedHtml {
    pub title: Option<String>,
    pub description: Option<String>,
    pub body: String,
}

fn title_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>([\s\S]*?)</title>").expect("valid regex"))
}

fn meta_desc_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?is)<meta\s+[^>]*(?:name|property)\s*=\s*["'](?:description|og:description)["'][^>]*content\s*=\s*["']([^"']+)["'][^>]*>"#,
        )
        .expect("valid regex")
    })
}

fn meta_desc_rev_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?is)<meta\s+[^>]*content\s*=\s*["']([^"']+)["'][^>]*(?:name|property)\s*=\s*["'](?:description|og:description)["'][^>]*>"#,
        )
        .expect("valid regex")
    })
}

fn strip_blocks_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?is)<!--[\s\S]*?-->|<script[^>]*>[\s\S]*?</script>|<style[^>]*>[\s\S]*?</style>|<noscript[^>]*>[\s\S]*?</noscript>|<svg[^>]*>[\s\S]*?</svg>|<template[^>]*>[\s\S]*?</template>|<iframe[^>]*>[\s\S]*?</iframe>",
        )
        .expect("valid regex")
    })
}

fn block_break_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)</?(?:p|div|section|article|main|header|footer|h[1-6]|li|tr|br|hr|blockquote|pre)[^>]*>")
            .expect("valid regex")
    })
}

fn html_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<[^>]+>").expect("valid regex"))
}

/// Extracts clean, readable text + title + meta description from raw HTML without external
/// HTML parser crates or unsafe code.
pub fn extract_readable_html(html: &str, max_chars: usize) -> ExtractedHtml {
    let title = title_regex().captures(html).and_then(|c| {
        let t = collapse_inline_whitespace(&decode_html_entities(&c[1]));
        (!t.is_empty()).then_some(t)
    });

    let description = meta_desc_regex()
        .captures(html)
        .or_else(|| meta_desc_rev_regex().captures(html))
        .and_then(|c| {
            let d = collapse_inline_whitespace(&decode_html_entities(&c[1]));
            (!d.is_empty()).then_some(d)
        });

    let no_scripts = strip_blocks_regex().replace_all(html, " ");
    let with_breaks = block_break_regex().replace_all(&no_scripts, "\n");
    let no_tags = html_tag_regex().replace_all(&with_breaks, " ");
    let decoded = decode_html_entities(&no_tags);

    let mut clean_lines: Vec<String> = Vec::new();
    let mut prev_line = String::new();
    for raw_line in decoded.lines() {
        let line = collapse_inline_whitespace(raw_line);
        if line.is_empty() {
            continue;
        }
        // De-duplicate immediate repeated lines common in responsive navbars.
        if line == prev_line && line.len() < 80 {
            continue;
        }
        prev_line = line.clone();
        clean_lines.push(line);
    }

    let joined = clean_lines.join("\n");
    let body = truncate_chars(&joined, max_chars);

    ExtractedHtml {
        title,
        description,
        body,
    }
}

fn collapse_inline_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("\n\n... [content truncated to fit context budget]");
    out
}

/// Decodes common named HTML entities and numeric (`&#123;` / `&#x1F4A1;`) character references.
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(semi_idx) = after_amp.find(';').filter(|&i| i <= 12) {
            let entity = &after_amp[..semi_idx];
            if let Some(decoded) = decode_single_entity(entity) {
                out.push_str(&decoded);
                rest = &after_amp[semi_idx + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_single_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        return Some(ch.to_string());
    }
    let mapped = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "bull" | "middot" => "·",
        "rarr" => "→",
        "larr" => "←",
        "rsquo" | "lsquo" => "'",
        "rdquo" | "ldquo" => "\"",
        _ => return None,
    };
    Some(mapped.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn ssrf_guard_blocks_loopback_private_metadata_and_ipv4_mapped_ipv6() {
        // Blocked IPv4 ranges
        for blocked in [
            IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), // Cloud metadata
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),      // CGNAT
            IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),       // Multicast
            IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)), // Broadcast
        ] {
            assert!(
                !is_public_unicast_ip(blocked),
                "expected {blocked} to be blocked"
            );
        }

        // Blocked IPv6 ranges (including IPv4-mapped metadata/loopback)
        for blocked in [
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            IpAddr::V6("fc00::1".parse().unwrap()),
            IpAddr::V6("fd12:3456::1".parse().unwrap()),
            IpAddr::V6("fe80::1".parse().unwrap()),
            IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
            IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
            IpAddr::V6("::ffff:10.0.0.5".parse().unwrap()),
            IpAddr::V6("64:ff9b::169.254.169.254".parse().unwrap()),
        ] {
            assert!(
                !is_public_unicast_ip(blocked),
                "expected {blocked} to be blocked"
            );
        }

        // Valid public IPs allowed
        for allowed in [
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            IpAddr::V4(Ipv4Addr::new(104, 21, 55, 10)),
            IpAddr::V6("2606:4700:4700::1111".parse().unwrap()),
        ] {
            assert!(
                is_public_unicast_ip(allowed),
                "expected public IP {allowed} to be allowed"
            );
        }
    }

    #[test]
    fn url_prevalidation_rejects_local_schemes_credentials_and_normalizes_domains() {
        assert!(parse_and_prevalidate_public_url("file:///etc/passwd").is_err());
        assert!(parse_and_prevalidate_public_url("gopher://127.0.0.1:6379/").is_err());
        assert!(parse_and_prevalidate_public_url("http://localhost:8080/admin").is_err());
        assert!(
            parse_and_prevalidate_public_url("http://169.254.169.254/latest/meta-data/").is_err()
        );
        assert!(parse_and_prevalidate_public_url("http://router.local/").is_err());
        assert!(parse_and_prevalidate_public_url("https://user:pass@example.com/").is_err());
        assert!(parse_and_prevalidate_public_url("http://[::ffff:127.0.0.1]/").is_err());

        let normalized = parse_and_prevalidate_public_url("nucomputex.com").unwrap();
        assert_eq!(normalized.as_str(), "https://nucomputex.com/");
        let explicit = parse_and_prevalidate_public_url("https://nucomputex.com/about").unwrap();
        assert_eq!(explicit.as_str(), "https://nucomputex.com/about");
    }

    #[test]
    fn extracts_readable_html_stripping_scripts_and_decoding_entities() {
        let sample = r#"<!DOCTYPE html>
<html>
<head>
  <title>NuComputeX &mdash; One Platform</title>
  <meta name="description" content="Sovereign AI &amp; distributed compute platform.">
  <style>body { color: red; }</style>
  <script>alert("ignore me");</script>
</head>
<body>
  <!-- hidden comment -->
  <h1>One Platform for Compute.</h1>
  <p>NCX connects compute across data centres, private cloud, &amp; edge&#x2014;securely.</p>
  <svg><path d="M0 0"/></svg>
</body>
</html>"#;

        let extracted = extract_readable_html(sample, 4000);
        assert_eq!(
            extracted.title.as_deref(),
            Some("NuComputeX — One Platform")
        );
        assert_eq!(
            extracted.description.as_deref(),
            Some("Sovereign AI & distributed compute platform.")
        );
        assert!(extracted.body.contains("One Platform for Compute."));
        assert!(
            extracted
                .body
                .contains("data centres, private cloud, & edge—securely.")
        );
        assert!(!extracted.body.contains("alert("));
        assert!(!extracted.body.contains("color: red"));
        assert!(!extracted.body.contains("hidden comment"));
    }

    #[test]
    fn formats_ddg_and_wikipedia_search_payloads_cleanly() {
        let ddg = serde_json::json!({
            "Heading": "Rust",
            "AbstractText": "A systems programming language.",
            "AbstractURL": "https://www.rust-lang.org/",
            "RelatedTopics": [
                { "Text": "Cargo — Rust package manager", "FirstURL": "https://doc.rust-lang.org/cargo/" }
            ]
        });
        let (ddg_txt, ddg_n) = format_ddg_instant_answer(&ddg, 5).unwrap();
        assert_eq!(ddg_n, 2);
        assert!(ddg_txt.contains("Rust"));
        assert!(ddg_txt.contains("https://www.rust-lang.org/"));

        let wiki = serde_json::json!({
            "query": {
                "search": [
                    { "title": "Quantum computing", "snippet": "Uses <span class=\"searchmatch\">quantum</span> mechanics." }
                ]
            }
        });
        let (wiki_txt, wiki_n) = format_wikipedia_search(&wiki, 5).unwrap();
        assert_eq!(wiki_n, 1);
        assert!(wiki_txt.contains("Quantum computing"));
        assert!(wiki_txt.contains("Uses quantum mechanics."));
        assert!(wiki_txt.contains("https://en.wikipedia.org/wiki/Quantum_computing"));
    }

    #[tokio::test]
    #[ignore = "hits live public https://nucomputex.com; run with -- --ignored"]
    async fn live_fetch_public_url_reads_nucomputex() {
        let out = fetch_public_url("https://nucomputex.com", 4000, &CancellationToken::new())
            .await
            .expect("live fetch of https://nucomputex.com should succeed");
        assert!(out.contains("HTTP Status: 200"), "unexpected output: {out}");
        assert!(
            out.to_ascii_lowercase().contains("nucomputex")
                || out.to_ascii_lowercase().contains("compute"),
            "expected readable NuComputeX summary text, got: {out}"
        );
    }
}
