use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

use chrono::Local;
use futures_util::Stream;
use md5::{Digest, Md5};
use reqwest::{Client, Method, StatusCode};
use serde::{de::DeserializeOwned, Serialize};
use tokio::io::AsyncWriteExt;
use tracing::{debug, warn};
use url::Url;
use uuid::Uuid;

use crate::diagnostics::sanitize_log_detail;
use crate::error::ConnectError;
use crate::models::{
    ActiveSessionResponse, AuthSessionRequest, AuthSessionResponse, AuthorizationQrCodeResponse,
    ChatKind, ChatSummary, CheckFileUploadedRequest, ConnectRequest, ConnectResponse,
    ContactsListsResponseV2, DeleteActiveSessionRequest, EndpointResponse, LoginRequest,
    LoginResponse, MarkConferenceChatAsReadRequest, MarkP2PChatAsReadRequest,
    MarkSupportLineChatAsReadRequest, MessageForward, MessageReply, MessageResponseV2,
    QueryDirection, SendConferenceTextMessageRequest, SendP2PTextMessageRequest,
    SendSupportLineTextMessageRequest, ServersResponse, SupportLinesListResponseV2, UploadedFile,
};
use crate::tickets::{
    parse_ticket_error_body, AgentShortResponse, ClientUsersSearchRequest,
    ClientUsersSearchResponseV2, CounterpartShortResponse, CreateTicketRequest,
    CreateTicketResponse, EditTicketRequest, EditTicketResponse, LineClientCandidate,
    TicketChannel, TicketDataResponse, TicketFullResponse, TicketKind, TicketListFilter,
    TicketResponse, TicketStatus, TicketType, TicketsSort, UploadTicketFileResponse,
};
use crate::{APP_TYPE_WINDOWS, APP_VERSION, CLIENT_MODE, USER_AGENT};

pub type ProgressCallback = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

/// Default client-side streaming download ceiling (100 MiB).
pub const DEFAULT_MAX_DOWNLOAD_BYTES: u64 = 100 * 1024 * 1024;

struct ChunkedBytesStream {
    data: bytes::Bytes,
    offset: usize,
    chunk_size: usize,
    total: u64,
    progress: Option<ProgressCallback>,
}

impl ChunkedBytesStream {
    fn new(data: bytes::Bytes, chunk_size: usize, progress: Option<ProgressCallback>) -> Self {
        let total = data.len() as u64;
        Self {
            data,
            offset: 0,
            chunk_size: chunk_size.max(1024),
            total,
            progress,
        }
    }
}

impl Stream for ChunkedBytesStream {
    type Item = Result<bytes::Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.offset >= self.data.len() {
            return Poll::Ready(None);
        }
        let end = (self.offset + self.chunk_size).min(self.data.len());
        let slice = self.data.slice(self.offset..end);
        self.offset = end;
        if let Some(ref cb) = self.progress {
            cb(self.offset as u64, Some(self.total));
        }
        Poll::Ready(Some(Ok(slice)))
    }
}

pub fn md5_hex(input: &str) -> String {
    md5_bytes_hex(input.as_bytes())
}

pub fn md5_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Md5::new();
    hasher.update(bytes);
    let result = hasher.finalize();
    result.iter().map(|b| format!("{:02x}", b)).collect()
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let canonical = unbracketed.trim_end_matches('.');
    if canonical.eq_ignore_ascii_case("localhost") {
        return true;
    }
    canonical.parse::<IpAddr>().is_ok_and(is_loopback_ip)
}

/// Returns `true` for IPs that must NEVER be reached via DNS resolution even
/// for configured proxy or same-origin hosts (link-local/cloud metadata
/// `169.254.0.0/16` and `fe80::/10`, `0.0.0.0/8`, unspecified, broadcast,
/// multicast, and documentation ranges).
pub(crate) fn is_always_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let is_this_network = o[0] == 0;
            let is_benchmark = o[0] == 198 && (o[1] & 0xfe) == 18;
            is_this_network
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || is_benchmark
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_always_blocked_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            let is_site_local = (seg0 & 0xffc0) == 0xfec0;
            v6.is_unspecified() || v6.is_multicast() || is_link_local || is_site_local
        }
    }
}

/// Returns `true` for RFC 1918 / CGNAT / IPv6 ULA corporate LAN private ranges
/// that may legitimately host an enterprise proxy or on-prem 1C-Connect server.
pub(crate) fn is_private_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let is_cgnat = o[0] == 100 && (o[1] & 0b1100_0000) == 64;
            v4.is_private() || is_cgnat
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_lan_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            (seg0 & 0xfe00) == 0xfc00
        }
    }
}

pub(crate) fn is_private_or_special_ip(ip: IpAddr) -> bool {
    is_always_blocked_ip(ip) || is_private_lan_ip(ip) || is_loopback_ip(ip)
}

fn canonicalize_host_key(host: &str) -> String {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    unbracketed.trim_end_matches('.').to_ascii_lowercase()
}

pub(crate) fn extract_proxy_hosts<'a>(
    vars: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> HashSet<String> {
    let mut hosts = HashSet::new();
    for (key, val) in vars {
        if !(key.eq_ignore_ascii_case("https_proxy")
            || key.eq_ignore_ascii_case("http_proxy")
            || key.eq_ignore_ascii_case("all_proxy"))
        {
            continue;
        }
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed = if trimmed.contains("://") {
            Url::parse(trimmed).ok()
        } else {
            Url::parse(&format!("http://{trimmed}")).ok()
        };
        if let Some(host) = parsed.and_then(|u| u.host_str().map(canonicalize_host_key)) {
            if !host.is_empty() {
                hosts.insert(host);
            }
        }
    }
    hosts
}

fn extract_proxy_hosts_from_env() -> HashSet<String> {
    let env_pairs: Vec<(String, String)> = std::env::vars().collect();
    extract_proxy_hosts(
        env_pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str())),
    )
}

pub(crate) fn is_always_blocked_host(host: &str) -> bool {
    let canonical = canonicalize_host_key(host);
    canonical.parse::<IpAddr>().is_ok_and(is_always_blocked_ip)
}

pub(crate) fn is_private_or_loopback_host(host: &str) -> bool {
    let canonical = canonicalize_host_key(host);
    if canonical == "localhost" || canonical.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = canonical.parse::<IpAddr>() {
        return is_private_or_special_ip(ip);
    }
    false
}

pub(crate) fn filter_resolved_addrs_with_policy(
    addrs: impl IntoIterator<Item = SocketAddr>,
    allow_loopback: bool,
    allow_private_lan: bool,
    allow_proxy_loopback: bool,
) -> Result<Vec<SocketAddr>, std::io::Error> {
    let mut valid = Vec::new();
    for addr in addrs {
        let ip = addr.ip();
        let blocked = if is_always_blocked_ip(ip) {
            true
        } else if is_loopback_ip(ip) {
            !(allow_loopback || allow_proxy_loopback)
        } else if is_private_lan_ip(ip) {
            !allow_private_lan
        } else {
            false
        };
        if blocked {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("DNS resolved to blocked private/special IP address: {ip}"),
            ));
        }
        valid.push(addr);
    }
    if valid.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "DNS lookup returned no addresses",
        ));
    }
    Ok(valid)
}

#[cfg(test)]
pub(crate) fn filter_resolved_addrs(
    addrs: impl IntoIterator<Item = SocketAddr>,
    allow_loopback: bool,
) -> Result<Vec<SocketAddr>, std::io::Error> {
    filter_resolved_addrs_with_policy(addrs, allow_loopback, false, false)
}

struct SafeDnsResolver {
    allow_loopback: bool,
    proxy_hosts: Arc<HashSet<String>>,
    allowed_server_hosts: Arc<RwLock<HashSet<String>>>,
}

impl reqwest::dns::Resolve for SafeDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allow_loopback = self.allow_loopback;
        let key = canonicalize_host_key(name.as_str());
        let is_proxy = self.proxy_hosts.contains(&key);
        let is_allowed_server = self
            .allowed_server_hosts
            .read()
            .map(|g| g.contains(&key))
            .unwrap_or(false);
        let allow_private_lan = is_proxy || is_allowed_server;
        Box::pin(async move {
            let host = name.as_str();
            let resolved = tokio::net::lookup_host((host, 0)).await?;
            let filtered = filter_resolved_addrs_with_policy(
                resolved,
                allow_loopback,
                allow_private_lan,
                is_proxy,
            )?;
            let addrs: reqwest::dns::Addrs = Box::new(filtered.into_iter());
            Ok(addrs)
        })
    }
}

fn is_loopback_server(fs_url: &str, rest_url: &str) -> bool {
    [fs_url, rest_url].iter().any(|base| {
        let trimmed = base.trim();
        !trimmed.is_empty()
            && Url::parse(trimmed)
                .ok()
                .and_then(|u| u.host_str().map(is_loopback_host))
                .unwrap_or(false)
    })
}

fn url_targets_loopback(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false)
}

fn validate_endpoint_host_and_path(host: &str, path: &str) -> bool {
    if host.is_empty()
        || host
            .chars()
            .any(|c| matches!(c, '@' | '?' | '#' | '/' | '\\') || c.is_whitespace() || c.is_control())
    {
        return false;
    }
    if path
        .chars()
        .any(|c| matches!(c, '?' | '#' | '\\') || c.is_whitespace() || c.is_control())
    {
        return false;
    }
    true
}

fn validate_strict_url(
    parsed: &Url,
    secure_scheme: &str,
    insecure_scheme: &str,
    raw: &str,
) -> Result<(), ConnectError> {
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ConnectError::InvalidServerUrl(format!(
            "адрес сервера не должен содержать userinfo: {}",
            redact_url_for_log(raw)
        )));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(ConnectError::InvalidServerUrl(format!(
            "базовый адрес сервера не должен содержать query/fragment: {}",
            redact_url_for_log(raw)
        )));
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| ConnectError::InvalidServerUrl("отсутствует хост сервера".to_string()))?;
    let scheme = parsed.scheme();
    if scheme == secure_scheme || (scheme == insecure_scheme && is_loopback_host(host)) {
        Ok(())
    } else {
        Err(ConnectError::InvalidServerUrl(format!(
            "требуется {secure_scheme}:// для не-loopback хоста ({host})"
        )))
    }
}

pub(crate) fn redact_url_for_log(raw: &str) -> String {
    if let Ok(mut parsed) = Url::parse(raw) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        if parsed.query().is_some() {
            parsed.set_query(Some("<redacted>"));
        }
        parsed.set_fragment(None);
        return parsed.to_string();
    }
    sanitize_log_detail(raw)
}

fn sanitize_network_error(err: &reqwest::Error) -> String {
    sanitize_log_detail(&err.to_string())
}

fn validate_ticket_file_id(file_id: &str) -> Result<&str, ConnectError> {
    let trimmed = file_id.trim();
    if trimmed.is_empty()
        || trimmed != file_id
        || trimmed == "."
        || trimmed == ".."
        || trimmed
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '?' | '#') || c.is_control())
    {
        return Err(ConnectError::InvalidServerUrl(
            "некорректный идентификатор файла заявки".to_string(),
        ));
    }
    Ok(trimmed)
}

/// Validates and normalizes an XMPP WebSocket URL (`wss://`, or `ws://` strictly
/// on loopback hosts; `https://`/`http://` are upgraded to `wss://`/`ws://`).
pub(crate) fn normalize_ws_connect_url(raw: &str) -> Result<String, ConnectError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConnectError::InvalidServerUrl(
            "пустой адрес XMPP WebSocket".to_string(),
        ));
    }
    let rewritten = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        trimmed.to_string()
    };
    let parsed = Url::parse(&rewritten)
        .map_err(|e| ConnectError::InvalidServerUrl(format!("некорректный XMPP URL ({e})")))?;
    validate_strict_url(&parsed, "wss", "ws", raw)?;
    Ok(parsed.to_string())
}

/// Resolves the file server base URL from `POST v1/auth/session/` (`servers.fs`).
///
/// The protocol uses the highest-priority (first) FS endpoint and builds
/// `<scheme>://<host><urlPath>`, ignoring the `port` field.
pub fn fs_base_url(servers: &ServersResponse) -> Option<String> {
    servers.fs.iter().find_map(|endpoint: &EndpointResponse| {
        let host = endpoint.host.as_deref()?.trim();
        let protocol = endpoint
            .protocol
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let scheme = match protocol.as_str() {
            "http" | "" => {
                if endpoint.secure {
                    "https"
                } else {
                    "http"
                }
            }
            // Reject ws/wss/tcp or unknown protocols for HTTP file server base URL.
            _ => return None,
        };
        let mut path = endpoint.url.as_deref().unwrap_or("").trim().to_string();
        if !validate_endpoint_host_and_path(host, &path) {
            return None;
        }
        if !path.is_empty() && !path.starts_with('/') {
            path.insert(0, '/');
        }
        let candidate = format!("{scheme}://{host}{path}");
        let parsed = Url::parse(&candidate).ok()?;
        validate_strict_url(&parsed, "https", "http", &candidate).ok()?;
        let mut base = parsed.to_string();
        if !base.ends_with('/') {
            base.push('/');
        }
        Some(base)
    })
}

/// Resolves the XMPP WebSocket URL from `POST v1/auth/session/` (`servers.xmpp.endpoints`).
///
/// Mirrors original `XmppService.connectAndLogin`: picks the first non-TCP endpoint
/// with a non-empty host and constructs `scheme + "://" + host + url_path`,
/// ignoring `port` (`WS` -> `ws`/`wss`, `HTTP` -> `http`/`https`).
pub fn xmpp_ws_url(servers: &ServersResponse) -> Option<String> {
    let xmpp = servers.xmpp.as_ref()?;
    xmpp.endpoints.iter().find_map(|endpoint| {
        let host = endpoint.host.as_deref()?.trim();
        let protocol = endpoint
            .protocol
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let (scheme, secure_scheme, insecure_scheme) = match protocol.as_str() {
            "ws" | "" => (if endpoint.secure { "wss" } else { "ws" }, "wss", "ws"),
            "http" => (
                if endpoint.secure { "https" } else { "http" },
                "https",
                "http",
            ),
            _ => return None,
        };
        let mut path = endpoint.url.as_deref().unwrap_or("").trim().to_string();
        if !validate_endpoint_host_and_path(host, &path) {
            return None;
        }
        if !path.is_empty() && !path.starts_with('/') {
            path.insert(0, '/');
        }
        let candidate = format!("{scheme}://{host}{path}");
        let parsed = Url::parse(&candidate).ok()?;
        validate_strict_url(&parsed, secure_scheme, insecure_scheme, &candidate).ok()?;
        Some(parsed.to_string())
    })
}

/// Parses the 429 body of `POST v1/auth/login/` like the original
/// `AuthRepository.parseRetryAfterSeconds` (`AuthLimitTimeoutResponse.limitTimeout`
/// serialized as `limit_timeout`); positive values are honoured, otherwise 60s.
pub fn parse_limit_timeout(body: &str) -> u64 {
    fn positive_u64(v: &serde_json::Value) -> Option<u64> {
        v.as_u64().filter(|n| *n > 0).or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|n| *n > 0)
        })
    }
    let parsed = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("limit_timeout").and_then(positive_u64));
    parsed.unwrap_or(60)
}

/// Returns `true` iff `target_url` has the same origin (scheme, host, port)
/// as at least one non-empty base URL in `allowed_bases`.
pub fn should_attach_auth(target_url: &str, allowed_bases: &[&str]) -> bool {
    let Ok(target) = Url::parse(target_url) else {
        return false;
    };
    let Some(target_host) = target.host_str() else {
        return false;
    };
    let target_port = target.port_or_known_default();
    allowed_bases.iter().any(|base| {
        if base.trim().is_empty() {
            return false;
        }
        let Ok(base_url) = Url::parse(base) else {
            return false;
        };
        let Some(base_host) = base_url.host_str() else {
            return false;
        };
        base_url.scheme().eq_ignore_ascii_case(target.scheme())
            && base_host.eq_ignore_ascii_case(target_host)
            && base_url.port_or_known_default() == target_port
    })
}

pub fn normalize_base_url(raw: &str) -> Result<String, ConnectError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConnectError::InvalidServerUrl(
            "пустой адрес сервера".to_string(),
        ));
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme)
        .map_err(|e| ConnectError::InvalidServerUrl(format!("{} ({e})", redact_url_for_log(raw))))?;
    validate_strict_url(&parsed, "https", "http", raw)?;
    let mut normalized = parsed.to_string();
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    Ok(normalized)
}

pub(crate) fn validate_transfer_redirect(
    next: &Url,
    previous: &[Url],
    status: StatusCode,
) -> Result<(), &'static str> {
    if previous.len() >= 5 {
        return Err("too many redirects");
    }
    if !next.username().is_empty() || next.password().is_some() {
        return Err("redirect target with userinfo blocked");
    }
    let Some(next_host) = next.host_str().filter(|h| !h.is_empty()) else {
        return Err("redirect target missing host");
    };
    let Some(orig) = previous.first() else {
        return Err("missing original request url");
    };
    let orig_is_loopback = orig.host_str().is_some_and(is_loopback_host);

    // Forbid https -> http downgrade and non-http(s) schemes.
    match next.scheme() {
        "https" => {}
        "http" => {
            let prev_was_https = previous.iter().any(|u| u.scheme() == "https");
            if prev_was_https || !orig_is_loopback || !is_loopback_host(next_host) {
                return Err("insecure redirect blocked");
            }
        }
        _ => return Err("unsupported redirect scheme"),
    }

    // Always forbid redirecting to link-local/metadata/0.0.0.0/8/multicast.
    if is_always_blocked_host(next_host) {
        return Err("redirect to blocked special/metadata host blocked");
    }

    let same_origin_as_orig = orig.scheme().eq_ignore_ascii_case(next.scheme())
        && orig
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case(next_host))
        && orig.port_or_known_default() == next.port_or_known_default();

    // Forbid redirecting to loopback/private/link-local IPs unless origin itself is loopback
    // or the redirect stays on the exact same configured private LAN origin.
    if !orig_is_loopback && is_private_or_loopback_host(next_host) && !same_origin_as_orig {
        return Err("redirect to private/loopback host blocked");
    }
    if orig_is_loopback
        && is_private_or_loopback_host(next_host)
        && !is_loopback_host(next_host)
    {
        return Err("redirect to private/link-local host blocked");
    }

    // Method-preserving 307/308 redirects must never leave the current origin
    // (protects non-GET/HEAD request bodies from cross-host exfiltration).
    if matches!(
        status,
        StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT
    ) {
        let prev = previous.last().unwrap_or(orig);
        let same_origin = prev.scheme().eq_ignore_ascii_case(next.scheme())
            && prev
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(next_host))
            && prev.port_or_known_default() == next.port_or_known_default();
        if !same_origin {
            return Err("cross-origin 307/308 redirect blocked");
        }
    }

    Ok(())
}

/// Strict same-origin redirect validator for authenticated REST API calls:
/// max 3 hops, exact same scheme/host/port, no userinfo, never downgrades
/// `https://` to `http://`. Stops (returns 3xx to caller without following)
/// on any cross-origin or disallowed redirect so tokens never leave origin.
pub(crate) fn validate_same_origin_redirect(
    next: &Url,
    previous: &[Url],
) -> Result<(), &'static str> {
    if previous.len() >= 3 {
        return Err("too many same-origin redirects");
    }
    if !next.username().is_empty() || next.password().is_some() {
        return Err("redirect target with userinfo blocked");
    }
    let Some(next_host) = next.host_str().filter(|h| !h.is_empty()) else {
        return Err("redirect target missing host");
    };
    let Some(orig) = previous.first() else {
        return Err("missing original request url");
    };
    let Some(orig_host) = orig.host_str().filter(|h| !h.is_empty()) else {
        return Err("original url missing host");
    };
    // Never downgrade HTTPS -> HTTP; require exact scheme, host, and port match.
    if previous.iter().any(|u| u.scheme().eq_ignore_ascii_case("https"))
        && !next.scheme().eq_ignore_ascii_case("https")
    {
        return Err("https downgrade redirect blocked");
    }
    let same_origin = orig.scheme().eq_ignore_ascii_case(next.scheme())
        && orig_host.eq_ignore_ascii_case(next_host)
        && orig.port_or_known_default() == next.port_or_known_default();
    if !same_origin {
        return Err("cross-origin api redirect blocked");
    }
    Ok(())
}

fn same_origin_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        match validate_same_origin_redirect(attempt.url(), attempt.previous()) {
            Ok(()) => attempt.follow(),
            Err(_) => attempt.stop(),
        }
    })
}

fn transfer_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        match validate_transfer_redirect(attempt.url(), attempt.previous(), attempt.status()) {
            Ok(()) => attempt.follow(),
            Err(reason) => attempt.error(reason),
        }
    })
}

#[derive(Clone)]
pub struct ConnectApiClient {
    http: Client,
    transfer_http: Client,
    transfer_http_loopback: Client,
    upload_http: Client,
    allowed_server_hosts: Arc<RwLock<HashSet<String>>>,
    device_name: String,
}

impl ConnectApiClient {
    pub fn new() -> Result<Self, ConnectError> {
        let proxy_hosts = Arc::new(extract_proxy_hosts_from_env());
        let allowed_server_hosts = Arc::new(RwLock::new(HashSet::new()));

        let http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(45))
            .redirect(same_origin_redirect_policy())
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;

        // Dedicated file-transfer client without a short global total timeout so
        // large downloads (up to 100 MiB) do not abort on slow links. Blocks DNS
        // resolution to any third-party private, loopback, or special-use IP
        // while exempting configured corporate proxies and same-origin servers
        // (link-local/metadata 169.254.0.0/16 and fe80::/10 are ALWAYS blocked).
        let transfer_http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .redirect(transfer_redirect_policy())
            .dns_resolver(Arc::new(SafeDnsResolver {
                allow_loopback: false,
                proxy_hosts: proxy_hosts.clone(),
                allowed_server_hosts: allowed_server_hosts.clone(),
            }))
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;

        // Loopback-enabled transfer client used only when the configured server
        // and target are loopback (e.g. `--demo` mock server / local tests);
        // still blocks third-party RFC1918, link-local (169.254.0.0/16), and
        // other special IPs.
        let transfer_http_loopback = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .redirect(transfer_redirect_policy())
            .dns_resolver(Arc::new(SafeDnsResolver {
                allow_loopback: true,
                proxy_hosts,
                allowed_server_hosts: allowed_server_hosts.clone(),
            }))
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;

        // Non-GET file upload / POST-transfer client: never follows redirects so
        // multipart payloads and auth headers cannot be bounced to another host.
        let upload_http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;

        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
        let device_name = format!("{host} Коннект-Р {APP_VERSION}");

        Ok(Self {
            http,
            transfer_http,
            transfer_http_loopback,
            upload_http,
            allowed_server_hosts,
            device_name,
        })
    }

    fn allow_configured_server_hosts(&self, urls: &[&str]) {
        if let Ok(mut guard) = self.allowed_server_hosts.write() {
            for raw in urls {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(parsed) = Url::parse(trimmed) {
                    if let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) {
                        let key = canonicalize_host_key(host);
                        if !key.is_empty() {
                            guard.insert(key);
                        }
                    }
                }
            }
        }
    }

    fn transfer_client(&self, allow_loopback: bool) -> &Client {
        if allow_loopback {
            &self.transfer_http_loopback
        } else {
            &self.transfer_http
        }
    }

    async fn send_once<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: &str,
        token: Option<&str>,
        body: Option<&B>,
    ) -> Result<(StatusCode, String), ConnectError> {
        self.send_request(method, url, token, body, 1).await
    }

    async fn send_with_retry<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: &str,
        token: Option<&str>,
        body: Option<&B>,
    ) -> Result<(StatusCode, String), ConnectError> {
        self.send_request(method, url, token, body, 3).await
    }

    async fn send_request<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: &str,
        token: Option<&str>,
        body: Option<&B>,
        max_attempts: u32,
    ) -> Result<(StatusCode, String), ConnectError> {
        let attempts = max_attempts.max(1);
        let mut last_err = None;
        for attempt in 0..attempts {
            let mut req = self
                .http
                .request(method.clone(), url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION);

            if let Some(tok) = token {
                if !tok.is_empty() {
                    req = req.header("Authorization", format!("Bearer {tok}"));
                }
            }
            if let Some(b) = body {
                req = req.json(b);
            }

            let log_url = redact_url_for_log(url);
            debug!(%method, url = %log_url, attempt, "HTTP request");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text = resp
                        .text()
                        .await
                        .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;

                    if status.is_server_error() && attempt + 1 < attempts {
                        warn!(url = %log_url, %status, attempt, "Server 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    return Ok((status, text));
                }
                Err(e) => {
                    let err_msg = sanitize_network_error(&e);
                    warn!(url = %log_url, error = %err_msg, attempt, "HTTP transport error");
                    last_err = Some(err_msg);
                    if attempt + 1 < attempts {
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(ConnectError::Network(
            last_err.unwrap_or_else(|| "unknown network error".to_string()),
        ))
    }

    pub(crate) fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T, ConnectError> {
        serde_json::from_str::<T>(text).map_err(|e| {
            let preview: String = text.chars().take(200).collect();
            ConnectError::Deserialization(format!("{e}: {preview}"))
        })
    }

    /// Parses JSON for auth endpoints without echoing raw response body snippets
    /// into error strings (prevents tokens or XMPP passwords leaking into logs/UI).
    pub(crate) fn parse_json_redacted<T: DeserializeOwned>(text: &str) -> Result<T, ConnectError> {
        serde_json::from_str::<T>(text)
            .map_err(|e| ConnectError::Deserialization(format!("{e} (response body redacted)")))
    }

    pub async fn resolve_route(
        &self,
        router_url: &str,
        login: &str,
    ) -> Result<ConnectResponse, ConnectError> {
        let base = normalize_base_url(router_url)?;
        let url = format!("{base}v1/connect/");
        let payload = ConnectRequest {
            login: login.trim().to_string(),
            mode: CLIENT_MODE.to_string(),
            version: APP_VERSION.to_string(),
        };

        let (status, text) = self
            .send_with_retry(Method::POST, &url, None, Some(&payload))
            .await?;

        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::NOT_FOUND => Err(ConnectError::WrongLogin),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn login(
        &self,
        rest_url: &str,
        login: &str,
        password_md5: &str,
    ) -> Result<LoginResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/login/");
        let payload = LoginRequest {
            login: login.trim().to_string(),
            password: password_md5.to_string(),
            app_type: APP_TYPE_WINDOWS,
            device_name: self.device_name.clone(),
        };

        let (status, text) = self
            .send_once(Method::POST, &url, None, Some(&payload))
            .await?;

        match status {
            StatusCode::OK => Self::parse_json_redacted(&text),
            // Original AuthRepository.login: only 403 means wrong password,
            // 405 means active session limit, 429 carries "limit_timeout".
            StatusCode::FORBIDDEN => Err(ConnectError::WrongPassword),
            StatusCode::METHOD_NOT_ALLOWED => Err(ConnectError::SessionLimit),
            StatusCode::TOO_MANY_REQUESTS => Err(ConnectError::RateLimited(parse_limit_timeout(&text))),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            }),
        }
    }

    pub async fn fetch_auth_session(
        &self,
        rest_url: &str,
        token: &str,
    ) -> Result<AuthSessionResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/session/");
        let local_time = Local::now().format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string();
        let payload = AuthSessionRequest {
            app_type: APP_TYPE_WINDOWS,
            app_version: APP_VERSION.to_string(),
            device_name: self.device_name.clone(),
            use_proxy: false,
            cpu_model: std::env::consts::ARCH.to_string(),
            ram_size: 8 * 1024 * 1024 * 1024,
            audio_available: true,
            video_available: false,
            local_time,
        };

        let (status, text) = self
            .send_with_retry(Method::POST, &url, Some(token), Some(&payload))
            .await?;

        match status {
            StatusCode::OK => Self::parse_json_redacted(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            }),
        }
    }

    pub async fn logout(&self, rest_url: &str, token: &str) -> Result<(), ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/logout/");
        let (status, _text) = self
            .send_with_retry::<serde_json::Value>(Method::POST, &url, Some(token), None)
            .await?;
        if status.is_success() || status == StatusCode::UNAUTHORIZED {
            Ok(())
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            })
        }
    }

    pub async fn fetch_active_sessions(
        &self,
        rest_url: &str,
        token: &str,
    ) -> Result<Vec<ActiveSessionResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/login/");
        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, &url, Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json_redacted(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            }),
        }
    }

    /// Updates per-conference mute/notifications setting via
    /// `PATCH v2/conference/?id=<conference_id>` (`multipart/form-data`,
    /// part `is_notifications_enabled="true"|"false"`), returning the authoritative
    /// conference options from the server response for XMPP broadcast parity.
    pub async fn patch_conference_notifications(
        &self,
        rest_url: &str,
        token: &str,
        conference_id: &str,
        enabled: bool,
    ) -> Result<crate::models::ConferenceOptionsPayload, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v2/conference/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("id", conference_id);

        let form = reqwest::multipart::Form::new().text(
            "is_notifications_enabled",
            if enabled { "true" } else { "false" },
        );
        let resp = self
            .http
            .patch(url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .bearer_auth(token)
            .multipart(form)
            .send()
            .await
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;
        match status {
            StatusCode::OK | StatusCode::NO_CONTENT => {
                let mut opts = crate::models::ConferenceOptionsPayload {
                    notifications_enabled: enabled,
                    ..Default::default()
                };
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(v) = val.get("notifications_enabled").and_then(|b| b.as_bool()) {
                        opts.notifications_enabled = v;
                    }
                    opts.allow_view_full_history =
                        val.get("allow_view_full_history").and_then(|b| b.as_bool());
                    opts.allow_add_members_by_members = val
                        .get("allow_add_members_by_members")
                        .and_then(|b| b.as_bool());
                    opts.access_by_public_link =
                        val.get("access_by_public_link").and_then(|b| b.as_bool());
                    opts.public_conference_id = val
                        .get("public_conference_id")
                        .and_then(|s| s.as_str())
                        .map(str::to_string);
                    opts.public_link = val
                        .get("public_link")
                        .and_then(|s| s.as_str())
                        .map(str::to_string);
                }
                Ok(opts)
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn delete_active_session(
        &self,
        rest_url: &str,
        bearer_token: &str,
        target_token: Option<&str>,
    ) -> Result<(), ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/login/");
        let payload = DeleteActiveSessionRequest {
            token: target_token.map(str::to_string),
        };
        let (status, _text) = self
            .send_with_retry(Method::DELETE, &url, Some(bearer_token), Some(&payload))
            .await?;
        if status.is_success() {
            Ok(())
        } else if status == StatusCode::UNAUTHORIZED {
            Err(ConnectError::TokenExpired)
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            })
        }
    }

    pub async fn fetch_login_qr_token(
        &self,
        rest_url: &str,
        token: &str,
    ) -> Result<AuthorizationQrCodeResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/login/token/");
        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, &url, Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json_redacted(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: "(response body redacted)".to_string(),
            }),
        }
    }

    pub async fn fetch_contacts(
        &self,
        rest_url: &str,
        token: &str,
    ) -> Result<ContactsListsResponseV2, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v2/list/contacts/");
        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, &url, Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn fetch_support_lines(
        &self,
        rest_url: &str,
        token: &str,
        period: i32,
    ) -> Result<SupportLinesListResponseV2, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v2/list/lines/?period={period}");
        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, &url, Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn fetch_chat_history(
        &self,
        rest_url: &str,
        token: &str,
        chat: &ChatSummary,
        date_start: Option<&str>,
        dir: QueryDirection,
        limit: u32,
    ) -> Result<Vec<MessageResponseV2>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => {
                let mut u = Url::parse(&format!("{base}v2/chat/p2p/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                u.query_pairs_mut().append_pair("id", &chat.target_id);
                u
            }
            ChatKind::Conference => {
                let mut u = Url::parse(&format!("{base}v2/chat/conference/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                u.query_pairs_mut().append_pair("id", &chat.target_id);
                u
            }
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let mut u = Url::parse(&format!("{base}v2/chat/line/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                let line_id = chat.line_id.as_deref().unwrap_or(&chat.target_id);
                let user_id = chat.user_id.as_deref().unwrap_or("");
                u.query_pairs_mut()
                    .append_pair("user_id", user_id)
                    .append_pair("line_id", line_id);
                u
            }
        };

        {
            let mut pairs = url.query_pairs_mut();
            if let Some(ds) = date_start {
                if !ds.is_empty() {
                    pairs.append_pair("date_start", ds);
                }
            }
            pairs.append_pair("dir", dir.as_str());
            pairs.append_pair("limit", &limit.to_string());
        }

        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, url.as_str(), Some(token), None)
            .await?;

        match status {
            StatusCode::OK => {
                if text.trim().is_empty() {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn fetch_pinned_messages(
        &self,
        rest_url: &str,
        token: &str,
        chat: &ChatSummary,
        limit: u32,
    ) -> Result<Vec<MessageResponseV2>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => {
                let mut u = Url::parse(&format!("{base}v2/chat/p2p/pinned/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                u.query_pairs_mut().append_pair("id", &chat.target_id);
                u
            }
            ChatKind::Conference => {
                let mut u = Url::parse(&format!("{base}v2/chat/conference/pinned/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                u.query_pairs_mut().append_pair("id", &chat.target_id);
                u
            }
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let mut u = Url::parse(&format!("{base}v2/chat/line/pinned/"))
                    .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
                let line_id = chat.line_id.as_deref().unwrap_or(&chat.target_id);
                let user_id = chat.user_id.as_deref().unwrap_or("");
                u.query_pairs_mut()
                    .append_pair("user_id", user_id)
                    .append_pair("line_id", line_id);
                u
            }
        };

        url.query_pairs_mut()
            .append_pair("dir", QueryDirection::Previous.as_str())
            .append_pair("limit", &limit.to_string());

        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::GET, url.as_str(), Some(token), None)
            .await?;

        match status {
            StatusCode::OK => {
                if text.trim().is_empty() {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn send_text_message(
        &self,
        rest_url: &str,
        token: &str,
        chat: &ChatSummary,
        message_id: &str,
        text: &str,
    ) -> Result<(), ConnectError> {
        self.send_text_message_with_options(rest_url, token, chat, message_id, text, None, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn send_text_message_with_options(
        &self,
        rest_url: &str,
        token: &str,
        chat: &ChatSummary,
        message_id: &str,
        text: &str,
        reply: Option<MessageReply>,
        forward: Option<MessageForward>,
    ) -> Result<(), ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let (status, body) = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => {
                let url = format!("{base}v1/chat/p2p/send/text/");
                let payload = SendP2PTextMessageRequest {
                    id: chat.target_id.clone(),
                    message_id: message_id.to_string(),
                    text: text.to_string(),
                    reply,
                    forward,
                };
                self.send_with_retry(Method::PUT, &url, Some(token), Some(&payload))
                    .await?
            }
            ChatKind::Conference => {
                let url = format!("{base}v1/chat/conference/send/text/");
                let payload = SendConferenceTextMessageRequest {
                    id: chat.target_id.clone(),
                    message_id: message_id.to_string(),
                    text: text.to_string(),
                };
                self.send_with_retry(Method::PUT, &url, Some(token), Some(&payload))
                    .await?
            }
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let url = format!("{base}v1/chat/line/send/text/");
                let payload = SendSupportLineTextMessageRequest {
                    line_id: chat
                        .line_id
                        .clone()
                        .unwrap_or_else(|| chat.target_id.clone()),
                    user_id: chat.user_id.clone().unwrap_or_default(),
                    message_id: message_id.to_string(),
                    text: text.to_string(),
                    reply,
                    forward,
                };
                self.send_with_retry(Method::PUT, &url, Some(token), Some(&payload))
                    .await?
            }
        };

        if status.is_success() {
            Ok(())
        } else if status == StatusCode::UNAUTHORIZED {
            Err(ConnectError::TokenExpired)
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body,
            })
        }
    }

    pub async fn mark_chat_as_read(
        &self,
        rest_url: &str,
        token: &str,
        chat: &ChatSummary,
        message_id: &str,
    ) -> Result<(), ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let (status, body) = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => {
                let url = format!("{base}v1/chat/p2p/read/");
                let payload = MarkP2PChatAsReadRequest {
                    id: chat.target_id.clone(),
                    message_id: message_id.to_string(),
                };
                self.send_with_retry(Method::PATCH, &url, Some(token), Some(&payload))
                    .await?
            }
            ChatKind::Conference => {
                let url = format!("{base}v1/chat/conference/read/");
                let payload = MarkConferenceChatAsReadRequest {
                    id: chat.target_id.clone(),
                    message_id: message_id.to_string(),
                };
                self.send_with_retry(Method::PATCH, &url, Some(token), Some(&payload))
                    .await?
            }
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let url = format!("{base}v1/chat/line/read/");
                let payload = MarkSupportLineChatAsReadRequest {
                    line_id: chat
                        .line_id
                        .clone()
                        .unwrap_or_else(|| chat.target_id.clone()),
                    user_id: chat.user_id.clone().unwrap_or_default(),
                    message_id: message_id.to_string(),
                };
                self.send_with_retry(Method::PATCH, &url, Some(token), Some(&payload))
                    .await?
            }
        };

        if status.is_success() {
            Ok(())
        } else if status == StatusCode::UNAUTHORIZED {
            Err(ConnectError::TokenExpired)
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body,
            })
        }
    }

    // ------------------------------------------------------------------------
    // File server (FSApi): upload/check/download
    // ------------------------------------------------------------------------

    fn join_fs(fs_url: &str, path: &str) -> Result<String, ConnectError> {
        let base = normalize_base_url(fs_url)?;
        Ok(format!("{base}{}", path.trim_start_matches('/')))
    }

    /// `POST app/api/v1/check/` (FSApi file deduplication check).
    /// Returns `Ok(Some(file))` when the server already has the file
    /// (HTTP 200), `Ok(None)` when it must be uploaded (HTTP 404/204).
    pub async fn check_file_uploaded(
        &self,
        fs_url: &str,
        token: &str,
        payload: &CheckFileUploadedRequest,
    ) -> Result<Option<UploadedFile>, ConnectError> {
        let url = Self::join_fs(fs_url, "app/api/v1/check/")?;
        let (status, text) = self
            .send_with_retry(Method::POST, &url, Some(token), Some(payload))
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Self::parse_json::<UploadedFile>(&text)?))
                }
            }
            StatusCode::NOT_FOUND | StatusCode::NO_CONTENT => Ok(None),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            StatusCode::PAYLOAD_TOO_LARGE => Err(classify_ticket_upload_413(&text)),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    /// Multipart upload to `POST app/api/v1/upload/{file_kind}/` with the exact
    /// fields from `UploadRequestBuilder`/`UploadFileWork`.
    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file(
        &self,
        fs_url: &str,
        token: &str,
        file_kind: &str,
        contact_type: &str,
        message_id: &str,
        to: &str,
        line_id: Option<&str>,
        md5: &str,
        file_name: &str,
        comment: Option<&str>,
        data: bytes::Bytes,
    ) -> Result<UploadedFile, ConnectError> {
        self.upload_file_with_progress(
            fs_url,
            token,
            file_kind,
            contact_type,
            message_id,
            to,
            line_id,
            md5,
            file_name,
            comment,
            data,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file_with_progress(
        &self,
        fs_url: &str,
        token: &str,
        file_kind: &str,
        contact_type: &str,
        message_id: &str,
        to: &str,
        line_id: Option<&str>,
        md5: &str,
        file_name: &str,
        comment: Option<&str>,
        data: bytes::Bytes,
        progress: Option<ProgressCallback>,
    ) -> Result<UploadedFile, ConnectError> {
        let url = Self::join_fs(fs_url, &format!("app/api/v1/upload/{file_kind}/"))?;
        if let Some(ref cb) = progress {
            cb(0, Some(data.len() as u64));
        }
        let mut form = reqwest::multipart::Form::new()
            .text("id", message_id.to_string())
            .text("to", to.to_string())
            .text("md5", md5.to_string())
            .text("name", file_name.to_string())
            .text("type", contact_type.to_string())
            .text("auto_done", "false".to_string())
            .text("mentions", "[]".to_string());
        if let Some(line) = line_id.filter(|s| !s.trim().is_empty()) {
            form = form.text("line_id", line.to_string());
        }
        if let Some(c) = comment.filter(|s| !s.trim().is_empty()) {
            form = form.text("comment", c.to_string());
        }
        let total_len = data.len() as u64;
        let body = if progress.is_some() {
            let stream = ChunkedBytesStream::new(data.clone(), 64 * 1024, progress);
            reqwest::Body::wrap_stream(stream)
        } else {
            reqwest::Body::from(data.clone())
        };
        let part = reqwest::multipart::Part::stream_with_length(body, total_len)
            .file_name(file_name.to_string());
        form = form.part("data", part);

        let req = self
            .upload_http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .header("X-App-Version", APP_VERSION)
            .header("Authorization", format!("Bearer {token}"))
            .multipart(form);

        let log_url = redact_url_for_log(&url);
        debug!(url = %log_url, bytes = data.len(), "FS multipart upload");
        let resp = req.send().await.map_err(|e| {
            let err_msg = sanitize_network_error(&e);
            warn!(url = %log_url, error = %err_msg, "FS upload transport error");
            ConnectError::Network(err_msg)
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;
        match status {
            s if s.is_success() => {
                if text.trim().is_empty() {
                    Err(ConnectError::Deserialization(
                        "пустой ответ загрузки файла".to_string(),
                    ))
                } else {
                    Self::parse_json::<UploadedFile>(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            StatusCode::PAYLOAD_TOO_LARGE => Err(classify_ticket_upload_413(&text)),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    async fn download_get_bytes(
        &self,
        url: &str,
        token: &str,
        attach_auth: bool,
        allow_loopback: bool,
        max_bytes: Option<usize>,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let mut req = self
                .transfer_client(allow_loopback)
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION);
            if attach_auth && !token.is_empty() {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            let log_url = redact_url_for_log(url);
            debug!(url = %log_url, attempt, attach_auth, "HTTP file download");
            match req.send().await {
                Ok(mut resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(url = %log_url, %status, attempt, "download 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    if status.is_success() {
                        let total = resp.content_length();
                        if let (Some(limit), Some(len)) = (max_bytes, total) {
                            if len > limit as u64 {
                                return Err(ConnectError::FileTooLarge);
                            }
                        }
                        if let Some(ref cb) = progress {
                            cb(0, total);
                        }
                        let mut out = Vec::new();
                        let mut last_reported: u64 = 0;
                        while let Some(chunk) = resp
                            .chunk()
                            .await
                            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?
                        {
                            if let Some(limit) = max_bytes {
                                if out.len() + chunk.len() > limit {
                                    return Err(ConnectError::FileTooLarge);
                                }
                            }
                            out.extend_from_slice(&chunk);
                            if let Some(ref cb) = progress {
                                let cur = out.len() as u64;
                                if cur.saturating_sub(last_reported) >= 16 * 1024 {
                                    cb(cur, total);
                                    last_reported = cur;
                                }
                            }
                        }
                        if let Some(ref cb) = progress {
                            cb(out.len() as u64, total.or(Some(out.len() as u64)));
                        }
                        return Ok(out);
                    }
                    if status == StatusCode::UNAUTHORIZED {
                        return Err(ConnectError::TokenExpired);
                    }
                    let body: String = resp
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    return Err(ConnectError::ServerError {
                        status: status.as_u16(),
                        body,
                    });
                }
                Err(e) => {
                    let err_msg = sanitize_network_error(&e);
                    warn!(url = %log_url, error = %err_msg, attempt, "download transport error");
                    last_err = Some(err_msg);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(ConnectError::Network(
            last_err.unwrap_or_else(|| "unknown network error".to_string()),
        ))
    }

    pub(crate) fn resolve_download_url(
        fs_url: &str,
        rest_url: &str,
        url: &str,
    ) -> Result<(String, bool), ConnectError> {
        let server_is_loopback = is_loopback_server(fs_url, rest_url);

        let parsed = if url.starts_with("http://") || url.starts_with("https://") {
            Url::parse(url).map_err(|e| {
                ConnectError::InvalidServerUrl(format!("{} ({e})", redact_url_for_log(url)))
            })?
        } else if !fs_url.trim().is_empty() {
            let base = Url::parse(fs_url).map_err(|e| {
                ConnectError::InvalidServerUrl(format!("{} ({e})", redact_url_for_log(fs_url)))
            })?;
            base.join(url).map_err(|e| {
                ConnectError::InvalidServerUrl(format!("{} ({e})", redact_url_for_log(url)))
            })?
        } else {
            return Err(ConnectError::InvalidServerUrl(redact_url_for_log(url)));
        };

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(ConnectError::InvalidServerUrl(
                "URL загрузки не должен содержать userinfo".to_string(),
            ));
        }
        let host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| {
                ConnectError::InvalidServerUrl("URL загрузки не содержит хост".to_string())
            })?;

        match parsed.scheme() {
            "https" => {}
            "http" => {
                if !server_is_loopback || !is_loopback_host(host) {
                    return Err(ConnectError::InvalidServerUrl(format!(
                        "загрузка по http:// запрещена для хоста {host}"
                    )));
                }
            }
            other => {
                return Err(ConnectError::InvalidServerUrl(format!(
                    "неподдерживаемая схема загрузки: {other}"
                )));
            }
        }

        let resolved = parsed.to_string();
        let same_origin = should_attach_auth(&resolved, &[fs_url, rest_url]);

        if is_always_blocked_host(host) {
            return Err(ConnectError::InvalidServerUrl(format!(
                "загрузка с локального/служебного адреса запрещена ({host})"
            )));
        }

        if is_private_or_loopback_host(host)
            && !(server_is_loopback && is_loopback_host(host))
            && !(same_origin && !is_loopback_host(host))
        {
            return Err(ConnectError::InvalidServerUrl(format!(
                "загрузка с локального/приватного адреса запрещена ({host})"
            )));
        }

        Ok((resolved, same_origin))
    }

    /// Download by direct URL (`FSApi.downloadFile(@Url)`). Relative URLs are
    /// resolved against the FS base URL as a fallback. The `Authorization`
    /// header is attached only when the target URL shares the exact origin
    /// (scheme, host, port) with `fs_url` or `rest_url` to avoid leaking the
    /// session bearer token to third-party hosts.
    fn build_part_path(dest_path: &Path) -> PathBuf {
        let base_name = dest_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download");
        let unique = Uuid::new_v4().as_simple().to_string();
        let part_name = format!("{base_name}.{}.part", &unique[..12]);
        match dest_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(part_name),
            _ => PathBuf::from(part_name),
        }
    }

    async fn stream_response_to_file(
        mut resp: reqwest::Response,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let total = resp.content_length();
        if let (Some(limit), Some(len)) = (max_bytes, total) {
            if len > limit {
                return Err(ConnectError::FileTooLarge);
            }
        }
        if let Some(parent) = dest_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| ConnectError::File(format!("{}: {e}", parent.display())))?;
            }
        }
        if let Some(ref cb) = progress {
            cb(0, total);
        }

        let part_path = Self::build_part_path(dest_path);
        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| ConnectError::File(format!("{}: {e}", part_path.display())))?;

        let mut written: u64 = 0;
        let mut last_reported: u64 = 0;

        let stream_res: Result<(), ConnectError> = async {
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?
            {
                let next_written = written.saturating_add(chunk.len() as u64);
                if let Some(limit) = max_bytes {
                    if next_written > limit {
                        return Err(ConnectError::FileTooLarge);
                    }
                }
                file.write_all(&chunk)
                    .await
                    .map_err(|e| ConnectError::File(format!("{}: {e}", part_path.display())))?;
                written = next_written;
                if let Some(ref cb) = progress {
                    if written.saturating_sub(last_reported) >= 16 * 1024 {
                        cb(written, total);
                        last_reported = written;
                    }
                }
            }
            file.flush()
                .await
                .map_err(|e| ConnectError::File(format!("{}: {e}", part_path.display())))?;
            Ok(())
        }
        .await;

        // Release file handle before removing or renaming (required on Windows).
        drop(file);

        if let Err(err) = stream_res {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(err);
        }

        if let Err(err) = tokio::fs::rename(&part_path, dest_path).await {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(ConnectError::File(format!(
                "rename {} -> {}: {err}",
                part_path.display(),
                dest_path.display()
            )));
        }

        #[cfg(windows)]
        Self::write_mark_of_the_web(dest_path).await;

        if let Some(ref cb) = progress {
            cb(written, total.or(Some(written)));
        }
        Ok(written)
    }

    #[cfg(windows)]
    async fn write_mark_of_the_web(dest_path: &Path) {
        let mut ads = dest_path.as_os_str().to_os_string();
        ads.push(":Zone.Identifier");
        let ads_path = PathBuf::from(ads);
        if let Err(err) = tokio::fs::write(&ads_path, b"[ZoneTransfer]\r\nZoneId=3\r\n").await {
            warn!(
                path = %dest_path.display(),
                error = %err,
                "Failed to write Mark-of-the-Web Zone.Identifier ADS (non-NTFS?)"
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_get_to_file(
        &self,
        url: &str,
        token: &str,
        attach_auth: bool,
        allow_loopback: bool,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let mut req = self
                .transfer_client(allow_loopback)
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION);
            if attach_auth && !token.is_empty() {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            let log_url = redact_url_for_log(url);
            debug!(url = %log_url, attempt, attach_auth, "HTTP streaming file download");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(url = %log_url, %status, attempt, "streaming download 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    if status.is_success() {
                        return Self::stream_response_to_file(resp, dest_path, max_bytes, progress)
                            .await;
                    }
                    if status == StatusCode::UNAUTHORIZED {
                        return Err(ConnectError::TokenExpired);
                    }
                    let body: String = resp
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    return Err(ConnectError::ServerError {
                        status: status.as_u16(),
                        body,
                    });
                }
                Err(e) => {
                    let err_msg = sanitize_network_error(&e);
                    warn!(url = %log_url, error = %err_msg, attempt, "streaming download transport error");
                    last_err = Some(err_msg);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(ConnectError::Network(
            last_err.unwrap_or_else(|| "unknown network error".to_string()),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_by_url_to_file(
        &self,
        fs_url: &str,
        rest_url: &str,
        token: &str,
        url: &str,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let (resolved, attach_auth) = Self::resolve_download_url(fs_url, rest_url, url)?;
        self.allow_configured_server_hosts(&[fs_url, rest_url]);
        let allow_loopback =
            is_loopback_server(fs_url, rest_url) && url_targets_loopback(&resolved);
        self.download_get_to_file(
            &resolved,
            token,
            attach_auth,
            allow_loopback,
            dest_path,
            max_bytes,
            progress,
        )
        .await
    }

    pub async fn download_by_file_id_to_file(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        #[derive(Serialize)]
        struct DownloadEnvelope<'a> {
            #[serde(rename = "Type")]
            kind: &'a str,
            #[serde(rename = "Data")]
            data: DownloadData<'a>,
        }
        #[derive(Serialize)]
        struct DownloadData<'a> {
            #[serde(rename = "File")]
            file: &'a str,
        }
        let url = Self::join_fs(fs_url, "files.php")?;
        let json = serde_json::to_string(&DownloadEnvelope {
            kind: "DownloadFile",
            data: DownloadData { file: file_id },
        })
        .map_err(|e| ConnectError::Deserialization(e.to_string()))?;

        let mut last_err: Option<String> = None;
        let log_url = redact_url_for_log(&url);
        for attempt in 0..3u32 {
            let req = self
                .upload_http
                .post(&url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION)
                .header("Authorization", format!("Bearer {token}"))
                .form(&[("request", json.as_str())]);
            debug!(url = %log_url, attempt, "FS streaming download by file id");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(url = %log_url, %status, attempt, "files.php streaming 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    if status.is_success() {
                        return Self::stream_response_to_file(resp, dest_path, max_bytes, progress)
                            .await;
                    }
                    if status == StatusCode::UNAUTHORIZED {
                        return Err(ConnectError::TokenExpired);
                    }
                    let body: String = resp
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    return Err(ConnectError::ServerError {
                        status: status.as_u16(),
                        body,
                    });
                }
                Err(e) => {
                    let err_msg = sanitize_network_error(&e);
                    warn!(url = %log_url, error = %err_msg, attempt, "files.php streaming transport error");
                    last_err = Some(err_msg);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(ConnectError::Network(
            last_err.unwrap_or_else(|| "unknown network error".to_string()),
        ))
    }

    pub async fn download_by_url(
        &self,
        fs_url: &str,
        rest_url: &str,
        token: &str,
        url: &str,
    ) -> Result<Vec<u8>, ConnectError> {
        self.download_by_url_with_progress(fs_url, rest_url, token, url, None)
            .await
    }

    pub async fn download_by_url_with_progress(
        &self,
        fs_url: &str,
        rest_url: &str,
        token: &str,
        url: &str,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        let (resolved, attach_auth) = Self::resolve_download_url(fs_url, rest_url, url)?;
        self.allow_configured_server_hosts(&[fs_url, rest_url]);
        let allow_loopback =
            is_loopback_server(fs_url, rest_url) && url_targets_loopback(&resolved);
        self.download_get_bytes(&resolved, token, attach_auth, allow_loopback, None, progress)
            .await
    }

    pub async fn download_media_bytes(
        &self,
        fs_url: &str,
        rest_url: &str,
        token: &str,
        url: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ConnectError> {
        let (resolved, attach_auth) = Self::resolve_download_url(fs_url, rest_url, url)?;
        self.allow_configured_server_hosts(&[fs_url, rest_url]);
        let allow_loopback =
            is_loopback_server(fs_url, rest_url) && url_targets_loopback(&resolved);
        self.download_get_bytes(
            &resolved,
            token,
            attach_auth,
            allow_loopback,
            Some(max_bytes),
            None,
        )
        .await
    }

    /// Download by file ID: `POST {fs_url}files.php` with
    /// `application/x-www-form-urlencoded` field `request` containing the Gson
    /// envelope `{"Type":"DownloadFile","Data":{"File":"<file_id>"}}`
    /// (`BaseRequest.toRequestBody` + `DownloadFileRequestData`).
    pub async fn download_by_file_id(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
    ) -> Result<Vec<u8>, ConnectError> {
        self.download_by_file_id_with_progress(fs_url, token, file_id, None, None)
            .await
    }

    pub async fn download_by_file_id_with_progress(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
        max_bytes: Option<usize>,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        #[derive(Serialize)]
        struct DownloadEnvelope<'a> {
            #[serde(rename = "Type")]
            kind: &'a str,
            #[serde(rename = "Data")]
            data: DownloadData<'a>,
        }
        #[derive(Serialize)]
        struct DownloadData<'a> {
            #[serde(rename = "File")]
            file: &'a str,
        }
        let url = Self::join_fs(fs_url, "files.php")?;
        let json = serde_json::to_string(&DownloadEnvelope {
            kind: "DownloadFile",
            data: DownloadData { file: file_id },
        })
        .map_err(|e| ConnectError::Deserialization(e.to_string()))?;

        let mut last_err: Option<String> = None;
        let log_url = redact_url_for_log(&url);
        for attempt in 0..3u32 {
            let req = self
                .upload_http
                .post(&url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION)
                .header("Authorization", format!("Bearer {token}"))
                .form(&[("request", json.as_str())]);
            debug!(url = %log_url, attempt, "FS download by file id");
            match req.send().await {
                Ok(mut resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(url = %log_url, %status, attempt, "files.php 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    if status.is_success() {
                        let total = resp.content_length();
                        if let (Some(limit), Some(len)) = (max_bytes, total) {
                            if len > limit as u64 {
                                return Err(ConnectError::FileTooLarge);
                            }
                        }
                        if let Some(ref cb) = progress {
                            cb(0, total);
                        }
                        let mut out = Vec::new();
                        let mut last_reported: u64 = 0;
                        while let Some(chunk) = resp
                            .chunk()
                            .await
                            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?
                        {
                            if let Some(limit) = max_bytes {
                                if out.len().saturating_add(chunk.len()) > limit {
                                    return Err(ConnectError::FileTooLarge);
                                }
                            }
                            out.extend_from_slice(&chunk);
                            if let Some(ref cb) = progress {
                                let cur = out.len() as u64;
                                if cur.saturating_sub(last_reported) >= 16 * 1024 {
                                    cb(cur, total);
                                    last_reported = cur;
                                }
                            }
                        }
                        if let Some(ref cb) = progress {
                            cb(out.len() as u64, total.or(Some(out.len() as u64)));
                        }
                        return Ok(out);
                    }
                    if status == StatusCode::UNAUTHORIZED {
                        return Err(ConnectError::TokenExpired);
                    }
                    let body: String = resp
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    return Err(ConnectError::ServerError {
                        status: status.as_u16(),
                        body,
                    });
                }
                Err(e) => {
                    let err_msg = sanitize_network_error(&e);
                    warn!(url = %log_url, error = %err_msg, attempt, "files.php transport error");
                    last_err = Some(err_msg);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(ConnectError::Network(
            last_err.unwrap_or_else(|| "unknown network error".to_string()),
        ))
    }

    // ========================================================================
    // Tickets (Service Desk) REST endpoints
    // ========================================================================

    pub async fn get_tickets_data(
        &self,
        rest_url: &str,
        token: &str,
        owner_id: &str,
    ) -> Result<TicketDataResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("owner_id", owner_id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_tickets(
        &self,
        rest_url: &str,
        token: &str,
        filter: &TicketListFilter,
    ) -> Result<Vec<TicketResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/list/ticket/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            for sid in &filter.status_ids {
                if !sid.trim().is_empty() {
                    pairs.append_pair("status_ids", sid.trim());
                }
            }
            if let Some(ref v) = filter.line_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("line_id", v.trim());
                }
            }
            if let Some(ref v) = filter.user_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("user_id", v.trim());
                }
            }
            if let Some(ref v) = filter.kind_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("kind_id", v.trim());
                }
            }
            if let Some(ref v) = filter.type_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("type_id", v.trim());
                }
            }
            if let Some(ref v) = filter.executor_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("executor_id", v.trim());
                }
            }
            if let Some(ref v) = filter.counterpart_initiator_id {
                if !v.trim().is_empty() {
                    pairs.append_pair("counterpart_initiator_id", v.trim());
                }
            }
            if let Some(ref v) = filter.date_start {
                if !v.trim().is_empty() {
                    pairs.append_pair("date_start", v.trim());
                }
            }
            if let Some(ref v) = filter.date_end {
                if !v.trim().is_empty() {
                    pairs.append_pair("date_end", v.trim());
                }
            }
            if let Some(ref v) = filter.priority {
                if !v.trim().is_empty() {
                    pairs.append_pair("priority", v.trim());
                }
            }
            if let Some(limit) = filter.limit {
                pairs.append_pair("limit", &limit.to_string());
            }
            pairs.append_pair("sort", filter.sort.as_api_str());
            for ex in &filter.exclude {
                if !ex.trim().is_empty() {
                    pairs.append_pair("exclude", ex.trim());
                }
            }
            if let Some(sub) = filter.is_subscribed {
                pairs.append_pair("is_subscribed", if sub { "true" } else { "false" });
            }
            if let Some(ref q) = filter.query {
                if !q.trim().is_empty() {
                    pairs.append_pair("q", q.trim());
                }
            }
            if let Some(ref st) = filter.subscription_type {
                if !st.trim().is_empty() {
                    pairs.append_pair("subscription_type", st.trim());
                }
            }
        }

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_tickets_my(
        &self,
        rest_url: &str,
        token: &str,
        iam: Option<&str>,
        sort: TicketsSort,
        limit: Option<i32>,
    ) -> Result<Vec<TicketResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/list/ticket/my/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(role) = iam.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("iam", role);
            }
            pairs.append_pair("sort", sort.as_api_str());
            if let Some(lim) = limit {
                pairs.append_pair("limit", &lim.to_string());
            }
        }

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_support_line_tickets(
        &self,
        rest_url: &str,
        token: &str,
        line_id: Option<&str>,
        limit: Option<i32>,
        query: Option<&str>,
    ) -> Result<Vec<TicketResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/list/ticket/line/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(lid) = line_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("line_id", lid);
            }
            if let Some(lim) = limit {
                pairs.append_pair("limit", &lim.to_string());
            }
            if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("q", q);
            }
        }

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket(
        &self,
        rest_url: &str,
        token: &str,
        ticket_id: &str,
    ) -> Result<TicketFullResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("id", ticket_id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_executors(
        &self,
        rest_url: &str,
        token: &str,
        line_id: Option<&str>,
    ) -> Result<Vec<AgentShortResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/executors/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        if let Some(lid) = line_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("line_id", lid);
        }

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_channel(
        &self,
        rest_url: &str,
        token: &str,
        id: &str,
    ) -> Result<TicketChannel, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/channel/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("id", id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_kind(
        &self,
        rest_url: &str,
        token: &str,
        id: &str,
    ) -> Result<TicketKind, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/kind/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("id", id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_status(
        &self,
        rest_url: &str,
        token: &str,
        id: &str,
        owner_id: &str,
    ) -> Result<TicketStatus, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/status/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("id", id)
            .append_pair("owner_id", owner_id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_type(
        &self,
        rest_url: &str,
        token: &str,
        id: &str,
    ) -> Result<TicketType, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/type/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("id", id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_cancel_status(
        &self,
        rest_url: &str,
        token: &str,
        owner_id: &str,
    ) -> Result<TicketStatus, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/data/cancel/status/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("owner_id", owner_id);

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn create_ticket(
        &self,
        rest_url: &str,
        token: &str,
        req: &CreateTicketRequest,
    ) -> Result<CreateTicketResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/ticket/");

        let (status, text) = self
            .send_once(Method::PUT, &url, Some(token), Some(req))
            .await?;
        match status {
            StatusCode::OK | StatusCode::CREATED => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn get_ticket_clients(
        &self,
        rest_url: &str,
        token: &str,
        query: &str,
        line_id: Option<&str>,
    ) -> Result<Vec<CounterpartShortResponse>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let mut url = Url::parse(&format!("{base}v1/ticket/clients/"))
            .map_err(|e| ConnectError::InvalidServerUrl(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("q", query);
            if let Some(lid) = line_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("line_id", lid);
            }
        }

        let (status, text) = self
            .send_with_retry::<()>(Method::GET, url.as_str(), Some(token), None)
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    Self::parse_json(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search_provided_line_users(
        &self,
        rest_url: &str,
        token: &str,
        line_id: &str,
        query: &str,
        exclude: &[String],
        after: Option<&str>,
        limit: i32,
    ) -> Result<Vec<LineClientCandidate>, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v2/search/provided/line/users/");
        let body = ClientUsersSearchRequest {
            q: query.to_string(),
            exclude: exclude.to_vec(),
            after: after.map(str::to_string),
            line_id: line_id.to_string(),
            limit,
        };
        let (status, text) = self
            .send_with_retry(Method::POST, &url, Some(token), Some(&body))
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() || text.trim() == "null" {
                    Ok(Vec::new())
                } else {
                    let resp: ClientUsersSearchResponseV2 = Self::parse_json(&text)?;
                    Ok(resp
                        .users
                        .into_iter()
                        .map(|u| u.agent.into_candidate())
                        .filter(|c| !c.agent_id.is_empty())
                        .collect())
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn check_ticket_file_uploaded(
        &self,
        fs_url: &str,
        token: &str,
        payload: &CheckFileUploadedRequest,
    ) -> Result<Option<UploadTicketFileResponse>, ConnectError> {
        let url = Self::join_fs(fs_url, "app/api/v1/check/")?;
        let (status, text) = self
            .send_with_retry(Method::POST, &url, Some(token), Some(payload))
            .await?;
        match status {
            StatusCode::OK => {
                if text.trim().is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Self::parse_json::<UploadTicketFileResponse>(&text)?))
                }
            }
            StatusCode::NOT_FOUND | StatusCode::NO_CONTENT => Ok(None),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            StatusCode::PAYLOAD_TOO_LARGE => Err(classify_ticket_upload_413(&text)),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_ticket_file_with_progress(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
        md5: &str,
        file_name: &str,
        ticket_id: &str,
        data: bytes::Bytes,
        progress: Option<ProgressCallback>,
    ) -> Result<UploadTicketFileResponse, ConnectError> {
        let url = Self::join_fs(fs_url, "app/api/v1/upload/ticket/")?;
        if let Some(ref cb) = progress {
            cb(0, Some(data.len() as u64));
        }
        let total_len = data.len() as u64;
        let body = if progress.is_some() {
            let stream = ChunkedBytesStream::new(data.clone(), 64 * 1024, progress.clone());
            reqwest::Body::wrap_stream(stream)
        } else {
            reqwest::Body::from(data.clone())
        };
        let part = reqwest::multipart::Part::stream_with_length(body, total_len)
            .file_name(file_name.to_string());
        let form = reqwest::multipart::Form::new()
            .text("id", file_id.to_string())
            .text("md5", md5.to_string())
            .text("name", file_name.to_string())
            .text("request_id", ticket_id.to_string())
            .part("data", part);

        let req = self
            .upload_http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .header("X-App-Version", APP_VERSION)
            .header("Authorization", format!("Bearer {token}"))
            .multipart(form);

        let log_url = redact_url_for_log(&url);
        debug!(url = %log_url, bytes = data.len(), "FS ticket multipart upload");
        let resp = req.send().await.map_err(|e| {
            let err_msg = sanitize_network_error(&e);
            warn!(url = %log_url, error = %err_msg, "FS ticket upload transport error");
            ConnectError::Network(err_msg)
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ConnectError::Network(sanitize_network_error(&e)))?;
        match status {
            s if s.is_success() => {
                if text.trim().is_empty() {
                    Err(ConnectError::Deserialization(
                        "пустой ответ загрузки файла заявки".to_string(),
                    ))
                } else {
                    if let Some(ref cb) = progress {
                        cb(total_len, Some(total_len));
                    }
                    Self::parse_json::<UploadTicketFileResponse>(&text)
                }
            }
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            StatusCode::PAYLOAD_TOO_LARGE => Err(classify_ticket_upload_413(&text)),
            _ => Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    pub async fn patch_ticket(
        &self,
        rest_url: &str,
        token: &str,
        req: &EditTicketRequest,
    ) -> Result<EditTicketResponse, ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/ticket/");

        let (status, text) = self
            .send_with_retry(Method::PATCH, &url, Some(token), Some(req))
            .await?;
        match status {
            StatusCode::OK => Self::parse_json(&text),
            StatusCode::UNAUTHORIZED => Err(ConnectError::TokenExpired),
            _ => Err(ticket_http_error(status, text)),
        }
    }

    pub async fn download_ticket_file_with_progress(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
        max_bytes: Option<usize>,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        let valid_id = validate_ticket_file_id(file_id)?;
        self.allow_configured_server_hosts(&[fs_url]);
        let encoded_id =
            url::form_urlencoded::byte_serialize(valid_id.as_bytes()).collect::<String>();
        let url = Self::join_fs(fs_url, &format!("app/api/v1/download/ticket/{encoded_id}"))?;
        let allow_loopback = is_loopback_server(fs_url, "") && url_targets_loopback(&url);
        self.download_get_bytes(&url, token, true, allow_loopback, max_bytes, progress)
            .await
    }

    pub async fn download_ticket_file_to_file(
        &self,
        fs_url: &str,
        token: &str,
        file_id: &str,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let valid_id = validate_ticket_file_id(file_id)?;
        self.allow_configured_server_hosts(&[fs_url]);
        let encoded_id =
            url::form_urlencoded::byte_serialize(valid_id.as_bytes()).collect::<String>();
        let url = Self::join_fs(fs_url, &format!("app/api/v1/download/ticket/{encoded_id}"))?;
        let allow_loopback = is_loopback_server(fs_url, "") && url_targets_loopback(&url);
        self.download_get_to_file(
            &url,
            token,
            true,
            allow_loopback,
            dest_path,
            max_bytes,
            progress,
        )
        .await
    }
}

fn ticket_http_error(status: StatusCode, body: String) -> ConnectError {
    if let Some(msg) = parse_ticket_error_body(&body) {
        ConnectError::TicketValidation(msg)
    } else {
        ConnectError::ServerError {
            status: status.as_u16(),
            body,
        }
    }
}

/// The ticket upload protocol distinguishes HTTP 413 `code == 7`
/// (maximum files per ticket reached) from `code == 6` / generic file-too-large by reading
/// the numeric code from the JSON body (checking known keys and falling back to the first
/// top-level numeric field).
fn classify_ticket_upload_413(body: &str) -> ConnectError {
    let parse_i64 = |val: &serde_json::Value| -> Option<i64> {
        val.as_i64()
            .or_else(|| val.as_str().and_then(|s| s.trim().parse().ok()))
    };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let code = ["code", "Code", "error_code", "errorCode", "error"]
            .into_iter()
            .find_map(|k| {
                let field = v.get(k)?;
                parse_i64(field).or_else(|| field.get("code").and_then(parse_i64))
            })
            .or_else(|| {
                v.as_object()
                    .and_then(|map| map.values().find_map(parse_i64))
            });
        if code == Some(7) {
            return ConnectError::TicketFileLimitReached;
        }
    }
    ConnectError::FileTooLarge
}
