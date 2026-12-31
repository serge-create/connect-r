use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::Local;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use url::Url;

use crate::models::{EndpointResponse, ServersResponse, SessionState};
use crate::{DEFAULT_ROUTER_URL, USER_AGENT};

pub const DEFAULT_UPDATES_URL: &str = "https://updates.1c-connect.com/desktop";
pub const DEFAULT_DOWNLOAD_URL: &str = "https://1c-connect.com/download/";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HTTPS_TOTAL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostCheckProtocol {
    Https,
    Tcp,
}

impl HostCheckProtocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Https => "https",
            Self::Tcp => "tcp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostCheckStatus {
    Checking,
    Available,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCheckTarget {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub protocol: HostCheckProtocol,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCheckResult {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub protocol: HostCheckProtocol,
    pub status: HostCheckStatus,
    pub latency_ms: Option<u64>,
    pub detail: String,
    pub remote_addr: Option<String>,
    pub checked_at: String,
}

impl HostCheckResult {
    pub fn checking(target: &HostCheckTarget) -> Self {
        Self {
            label: target.label.clone(),
            host: target.host.clone(),
            port: target.port,
            protocol: target.protocol,
            status: HostCheckStatus::Checking,
            latency_ms: None,
            detail: String::new(),
            remote_addr: None,
            checked_at: String::new(),
        }
    }
}

fn is_excluded_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    lower.is_empty() || lower.contains("sentry")
}

/// Maps a URL (`https://...`, `wss://...`, `http://...`, or bare `host[:port]`)
/// into a [`HostCheckTarget`] following original `CheckHostsDialog` rules:
/// port `443` uses HTTPS probe; any other port uses raw TCP connect.
pub fn target_from_url(label: &str, raw_url: &str) -> Option<HostCheckTarget> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = if trimmed.contains("://") {
        Url::parse(trimmed).ok()?
    } else {
        Url::parse(&format!("https://{trimmed}")).ok()?
    };
    let host = parsed.host_str()?.trim().to_string();
    if is_excluded_host(&host) {
        return None;
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let protocol = if port == 443 {
        HostCheckProtocol::Https
    } else {
        HostCheckProtocol::Tcp
    };
    Some(HostCheckTarget {
        label: label.to_string(),
        host,
        port,
        protocol,
    })
}

fn target_from_endpoint(label: &str, ep: &EndpointResponse) -> Option<HostCheckTarget> {
    let raw_host = ep
        .host
        .as_deref()
        .or(ep.domain.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let (host, embedded_port) = split_host_port(raw_host);
    if is_excluded_host(&host) {
        return None;
    }
    let port = ep
        .port
        .filter(|p| *p > 0)
        .or(embedded_port)
        .unwrap_or(if ep.secure { 443 } else { 80 });
    // Original contract: any non-443 port (even with secure=true) is downgraded to TCP probe.
    let protocol = if port == 443 {
        HostCheckProtocol::Https
    } else {
        HostCheckProtocol::Tcp
    };
    Some(HostCheckTarget {
        label: label.to_string(),
        host,
        port,
        protocol,
    })
}

fn split_host_port(raw: &str) -> (String, Option<u16>) {
    let trimmed = raw.trim();
    if let Some(after_scheme) = trimmed.split_once("://").map(|(_, rest)| rest) {
        if let Ok(u) = Url::parse(trimmed) {
            if let Some(h) = u.host_str() {
                return (h.to_string(), u.port());
            }
        }
        return split_host_port(after_scheme.split('/').next().unwrap_or(""));
    }
    let without_path = trimmed.split('/').next().unwrap_or("");
    if let Some((h, p_str)) = without_path.rsplit_once(':') {
        if !h.contains(':') {
            if let Ok(p) = p_str.parse::<u16>() {
                return (h.trim().to_string(), Some(p));
            }
        }
    }
    (without_path.trim().to_string(), None)
}

/// Extracts diagnostic probe targets from `POST v1/auth/session/` `servers` payload.
pub fn extract_targets_from_servers(servers: &ServersResponse) -> Vec<HostCheckTarget> {
    let mut out = Vec::new();
    for ep in &servers.fs {
        if let Some(t) = target_from_endpoint("Файловый сервер (FS)", ep) {
            out.push(t);
        }
    }
    if let Some(ref xmpp) = servers.xmpp {
        for ep in &xmpp.endpoints {
            if let Some(t) = target_from_endpoint("Сервер сообщений (XMPP)", ep) {
                out.push(t);
            }
        }
    }
    if let Some(ref media) = servers.media {
        for ep in &media.endpoints {
            if let Some(t) = target_from_endpoint("Медиа-сервер (Media)", ep) {
                out.push(t);
            }
        }
    }
    for ep in &servers.rda {
        if let Some(t) = target_from_endpoint("Удалённый доступ (RDA)", ep) {
            out.push(t);
        }
    }
    for vcs in &servers.vcs {
        if !vcs.endpoints.is_empty() {
            for ep in &vcs.endpoints {
                if let Some(t) = target_from_endpoint("Видеосвязь (VCS)", ep) {
                    out.push(t);
                }
            }
        } else {
            let synthetic = EndpointResponse {
                domain: vcs.domain.clone(),
                host: vcs.host.clone(),
                port: vcs.port,
                url: vcs.url.clone(),
                protocol: vcs.protocol.clone(),
                secure: vcs.secure,
            };
            if let Some(t) = target_from_endpoint("Видеосвязь (VCS)", &synthetic) {
                out.push(t);
            }
        }
    }
    for ep in &servers.noip {
        if let Some(t) = target_from_endpoint("Сервер NoIP", ep) {
            out.push(t);
        }
    }
    for ep in &servers.tunnel {
        if let Some(t) = target_from_endpoint("Туннель", ep) {
            out.push(t);
        }
    }
    for ep in &servers.log {
        if let Some(t) = target_from_endpoint("Сервер логов", ep) {
            out.push(t);
        }
    }
    dedup_targets(out)
}

pub(crate) fn dedup_targets(targets: Vec<HostCheckTarget>) -> Vec<HostCheckTarget> {
    let mut seen: HashSet<(String, u16)> = HashSet::new();
    let mut out = Vec::with_capacity(targets.len());
    for t in targets {
        if is_excluded_host(&t.host) {
            continue;
        }
        let key = (t.host.to_ascii_lowercase(), t.port);
        if seen.insert(key) {
            out.push(t);
        }
    }
    out
}

/// Collects and deduplicates host-check targets matching original
/// `LocalPreferenceInteractor.collectEndpointsForCheck`:
/// - Always includes Updates, Router, and Download hosts.
/// - When authenticated (`session.is_some()`), appends `rest`, `fs`, `xmpp`, and
///   all cached `extra_endpoints` (`media`, `rda`, `vcs`, `noip`, `tunnel`, `log`).
/// - Excludes any `sentry` hosts and deduplicates by `(host, port)`.
pub fn collect_host_check_targets(
    session: Option<&SessionState>,
    extra_endpoints: &[HostCheckTarget],
    fallback_router_url: Option<&str>,
) -> Vec<HostCheckTarget> {
    let mut raw = Vec::new();
    if let Some(t) = target_from_url("Сервер обновлений", DEFAULT_UPDATES_URL) {
        raw.push(t);
    }
    let router_raw = session
        .map(|s| s.router_url.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| fallback_router_url.filter(|s| !s.trim().is_empty()))
        .unwrap_or(DEFAULT_ROUTER_URL);
    if let Some(t) = target_from_url("Сервер маршрутизации (Router)", router_raw) {
        raw.push(t);
    }
    if let Some(t) = target_from_url("Сервер загрузок", DEFAULT_DOWNLOAD_URL) {
        raw.push(t);
    }

    if let Some(s) = session {
        if let Some(t) = target_from_url("REST API", &s.rest_url) {
            raw.push(t);
        }
        if let Some(t) = target_from_url("Файловый сервер (FS)", &s.fs_url) {
            raw.push(t);
        }
        if let Some(t) = target_from_url("Сервер сообщений (XMPP)", &s.xmpp_url) {
            raw.push(t);
        }
        raw.extend(extra_endpoints.iter().cloned());
    }

    dedup_targets(raw)
}

/// Probes a single host via HTTPS GET (port 443) or raw TCP connect (non-443).
pub async fn probe_single_host(target: &HostCheckTarget) -> HostCheckResult {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(HTTPS_TOTAL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(USER_AGENT)
        .build()
        .ok();
    probe_single_host_with_client(target, client.as_ref()).await
}

async fn probe_single_host_with_client(
    target: &HostCheckTarget,
    shared_client: Option<&reqwest::Client>,
) -> HostCheckResult {
    let started = Instant::now();
    match target.protocol {
        HostCheckProtocol::Https => {
            let owned_client;
            let client = match shared_client {
                Some(c) => c,
                None => match reqwest::Client::builder()
                    .connect_timeout(CONNECT_TIMEOUT)
                    .timeout(HTTPS_TOTAL_TIMEOUT)
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent(USER_AGENT)
                    .build()
                {
                    Ok(c) => {
                        owned_client = c;
                        &owned_client
                    }
                    Err(e) => {
                        return HostCheckResult {
                            label: target.label.clone(),
                            host: target.host.clone(),
                            port: target.port,
                            protocol: target.protocol,
                            status: HostCheckStatus::Unavailable,
                            latency_ms: Some(started.elapsed().as_millis() as u64),
                            detail: sanitize_log_detail(&e.to_string()),
                            remote_addr: None,
                            checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                        };
                    }
                },
            };
            let url = format!("https://{}:{}/", target.host, target.port);
            match client.get(&url).send().await {
                Ok(resp) => {
                    let remote_addr = resp.remote_addr().map(|a| a.ip().to_string());
                    let code = resp.status().as_u16();
                    let ver = format!("{:?}", resp.version());
                    HostCheckResult {
                        label: target.label.clone(),
                        host: target.host.clone(),
                        port: target.port,
                        protocol: target.protocol,
                        status: HostCheckStatus::Available,
                        latency_ms: Some(started.elapsed().as_millis() as u64),
                        detail: format!("HTTP {code} ({ver})"),
                        remote_addr,
                        checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                    }
                }
                Err(e) => HostCheckResult {
                    label: target.label.clone(),
                    host: target.host.clone(),
                    port: target.port,
                    protocol: target.protocol,
                    status: HostCheckStatus::Unavailable,
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    detail: sanitize_log_detail(&e.to_string()),
                    remote_addr: None,
                    checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                },
            }
        }
        HostCheckProtocol::Tcp => {
            let addr = (target.host.as_str(), target.port);
            match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
                Ok(Ok(stream)) => {
                    let remote_addr = stream.peer_addr().ok().map(|a| a.ip().to_string());
                    HostCheckResult {
                        label: target.label.clone(),
                        host: target.host.clone(),
                        port: target.port,
                        protocol: target.protocol,
                        status: HostCheckStatus::Available,
                        latency_ms: Some(started.elapsed().as_millis() as u64),
                        detail: "TCP OK".to_string(),
                        remote_addr,
                        checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                    }
                }
                Ok(Err(e)) => HostCheckResult {
                    label: target.label.clone(),
                    host: target.host.clone(),
                    port: target.port,
                    protocol: target.protocol,
                    status: HostCheckStatus::Unavailable,
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    detail: sanitize_log_detail(&e.to_string()),
                    remote_addr: None,
                    checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                },
                Err(_) => HostCheckResult {
                    label: target.label.clone(),
                    host: target.host.clone(),
                    port: target.port,
                    protocol: target.protocol,
                    status: HostCheckStatus::Unavailable,
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    detail: "connect timed out".to_string(),
                    remote_addr: None,
                    checked_at: Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string(),
                },
            }
        }
    }
}

/// Probes all targets concurrently using a shared HTTP client, preserving input order.
pub async fn probe_hosts_parallel(targets: Vec<HostCheckTarget>) -> Vec<HostCheckResult> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(HTTPS_TOTAL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(USER_AGENT)
        .build()
        .ok();
    let futs = targets
        .iter()
        .map(|t| probe_single_host_with_client(t, client.as_ref()));
    join_all(futs).await
}

fn is_sensitive_param_key(key: &str) -> bool {
    let kl = key
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .to_ascii_lowercase();
    kl.contains("password")
        || kl.contains("passwd")
        || kl.contains("token")
        || kl.contains("secret")
        || kl.contains("authorization")
        || kl.contains("cookie")
        || kl == "pwd"
        || kl == "auth"
}

fn sanitize_query_or_kv_segment(seg: &str) -> String {
    let Some((k, v)) = seg.split_once('=') else {
        return seg.to_string();
    };
    if is_sensitive_param_key(k) {
        let trailing_punct_start = v
            .rfind(|c: char| !matches!(c, ')' | ']' | '}' | '"' | '\'' | ',' | ';'))
            .map(|idx| idx + v[idx..].chars().next().map_or(0, char::len_utf8))
            .unwrap_or(0);
        let trailing = &v[trailing_punct_start..];
        format!("{k}=<redacted>{trailing}")
    } else {
        seg.to_string()
    }
}

fn sanitize_word_kv_params(word: &str) -> String {
    if !word.contains('=') {
        return word.to_string();
    }
    let (prefix, rest) = match word.split_once('?') {
        Some((p, q)) => (Some(p), q),
        None => (None, word),
    };
    let (query_body, fragment) = match rest.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (rest, None),
    };
    let sanitized_query = query_body
        .split('&')
        .map(sanitize_query_or_kv_segment)
        .collect::<Vec<_>>()
        .join("&");
    let sanitized_fragment = fragment.map(|f| {
        if f.contains('=') {
            f.split('&')
                .map(sanitize_query_or_kv_segment)
                .collect::<Vec<_>>()
                .join("&")
        } else {
            f.to_string()
        }
    });
    let mut out = String::with_capacity(word.len());
    if let Some(p) = prefix {
        out.push_str(p);
        out.push('?');
    }
    out.push_str(&sanitized_query);
    if let Some(f) = sanitized_fragment {
        out.push('#');
        out.push_str(&f);
    }
    out
}

/// Redacts embedded credentials (`user:pass@`, `Bearer <token>`, `password=...`,
/// `token=...`) across all URLs and query parameters before writing diagnostic
/// details into an exportable log file.
pub fn sanitize_log_detail(raw: &str) -> String {
    let mut out = raw.replace(['\r', '\n'], " ");
    // Strip URL userinfo like https://user:secret@host -> https://<redacted>@host
    // across EVERY URL in the message (e.g., target URL + proxy URL).
    let mut search_from = 0usize;
    while let Some(rel) = out[search_from..].find("://") {
        let rest_start = search_from + rel + 3;
        let rest = &out[rest_start..];
        let end_rel = rest
            .find(|c: char| c.is_whitespace() || c == '/' || c == ')' || c == '\'' || c == '"')
            .unwrap_or(rest.len());
        let authority = &rest[..end_rel];
        if let Some(at_rel) = authority.rfind('@') {
            let replacement = "<redacted>";
            out.replace_range(rest_start..rest_start + at_rel, replacement);
            search_from = rest_start + replacement.len() + 1;
        } else {
            search_from = rest_start + end_rel;
        }
    }
    // Redact Bearer tokens (including punctuation-wrapped forms like `(Bearer TOK2)`)
    // and all `&`-separated key=value secret parameters.
    let mut redacted_tokens = Vec::new();
    let mut redact_next = false;
    for word in out.split_whitespace() {
        if redact_next {
            let trailing_start = word
                .rfind(|c: char| !matches!(c, ')' | ']' | '}' | '"' | '\'' | ',' | ';'))
                .map(|idx| idx + word[idx..].chars().next().map_or(0, char::len_utf8))
                .unwrap_or(0);
            let trailing = &word[trailing_start..];
            redacted_tokens.push(format!("<redacted>{trailing}"));
            redact_next = false;
            continue;
        }
        let trimmed_word = word.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | ',' | ';' | ':')
        });
        if trimmed_word.eq_ignore_ascii_case("bearer") {
            let prefix_len = word
                .find(|c: char| !matches!(c, '(' | '[' | '{' | '"' | '\''))
                .unwrap_or(0);
            let prefix = &word[..prefix_len];
            redacted_tokens.push(format!("{prefix}Bearer"));
            redact_next = true;
            continue;
        }
        redacted_tokens.push(sanitize_word_kv_params(word));
    }
    redacted_tokens.join(" ")
}

/// Formats diagnostic probe results matching original `net_diagnostic_yyyy-MM-dd_HH-mm-ss.log`
/// format (header line omits any proxy password; every detail line is redacted).
pub fn format_diagnostics_log(results: &[HostCheckResult]) -> String {
    let mut lines = Vec::with_capacity(results.len() + 1);
    lines.push("Proxy: mode=WITHOUT_PROXY host= port= username=".to_string());
    for r in results {
        let ts = if r.checked_at.trim().is_empty() {
            Local::now().format("%Y/%m/%d %H:%M:%S%.3f").to_string()
        } else {
            r.checked_at.clone()
        };
        let ms = r.latency_ms.unwrap_or(0);
        let proto = r.protocol.as_str();
        let detail = sanitize_log_detail(&r.detail);
        match r.status {
            HostCheckStatus::Available => {
                let ip = r.remote_addr.as_deref().unwrap_or("-");
                match r.protocol {
                    HostCheckProtocol::Https => {
                        lines.push(format!(
                            "{ts} [OK] {ms}ms {proto} to {}:{} usage tls true ({detail}) remote addr {ip}",
                            r.host, r.port
                        ));
                    }
                    HostCheckProtocol::Tcp => {
                        lines.push(format!(
                            "{ts} [OK] {ms}ms {proto} to {}:{} usage tls false remote addr {ip}",
                            r.host, r.port
                        ));
                    }
                }
            }
            HostCheckStatus::Unavailable => {
                lines.push(format!(
                    "{ts} [FAIL] {ms}ms {proto} to {}:{} error: {detail}",
                    r.host, r.port
                ));
            }
            HostCheckStatus::Checking => {
                lines.push(format!(
                    "{ts} [PENDING] {proto} to {}:{}",
                    r.host, r.port
                ));
            }
        }
    }
    lines.join("\n") + "\n"
}
