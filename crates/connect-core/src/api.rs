use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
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

/// Resolves the file server base URL from `POST v1/auth/session/` (`servers.fs`).
///
/// The protocol uses the highest-priority (first) FS endpoint and builds
/// `<scheme>://<host><urlPath>`, ignoring the `port` field.
pub fn fs_base_url(servers: &ServersResponse) -> Option<String> {
    let endpoint: &EndpointResponse = servers.fs.iter().find(|e| {
        e.host
            .as_deref()
            .map(|h| !h.trim().is_empty())
            .unwrap_or(false)
    })?;
    let host = endpoint.host.as_deref()?.trim();
    let protocol = endpoint.protocol.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    let scheme = match protocol.as_str() {
        "http" => {
            if endpoint.secure {
                "https"
            } else {
                "http"
            }
        }
        "ws" => {
            if endpoint.secure {
                "wss"
            } else {
                "ws"
            }
        }
        "tcp" => return None,
        // Be lenient when the server omits `protocol`.
        _ => {
            if endpoint.secure {
                "https"
            } else {
                "http"
            }
        }
    };
    let mut path = endpoint.url.clone().unwrap_or_default();
    if !path.is_empty() && !path.starts_with('/') {
        path.insert(0, '/');
    }
    let mut base = format!("{scheme}://{host}{path}");
    if !base.ends_with('/') {
        base.push('/');
    }
    Some(base)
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
        if host.is_empty() {
            return None;
        }
        let protocol = endpoint
            .protocol
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let scheme = match protocol.as_str() {
            "ws" | "" => {
                if endpoint.secure {
                    "wss"
                } else {
                    "ws"
                }
            }
            "http" => {
                if endpoint.secure {
                    "https"
                } else {
                    "http"
                }
            }
            "tcp" => return None,
            _ => return None,
        };
        let mut path = endpoint.url.as_deref().unwrap_or("").trim().to_string();
        if !path.is_empty() && !path.starts_with('/') {
            path.insert(0, '/');
        }
        Some(format!("{scheme}://{host}{path}"))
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
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme)
        .map_err(|e| ConnectError::InvalidServerUrl(format!("{raw} ({e})")))?;
    let mut normalized = parsed.to_string();
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    Ok(normalized)
}

#[derive(Clone)]
pub struct ConnectApiClient {
    http: Client,
    transfer_http: Client,
    device_name: String,
}

impl ConnectApiClient {
    pub fn new() -> Result<Self, ConnectError> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(45))
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(e.to_string()))?;

        // Dedicated file-transfer client without a short global total timeout so
        // large uploads/downloads (up to 100 MiB) do not abort on slow links.
        let transfer_http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .tcp_keepalive(Duration::from_secs(15))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| ConnectError::Network(e.to_string()))?;

        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
        let device_name = format!("{host} Коннект-Р {APP_VERSION}");

        Ok(Self {
            http,
            transfer_http,
            device_name,
        })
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

            debug!(%method, %url, attempt, "HTTP request");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text = resp
                        .text()
                        .await
                        .map_err(|e| ConnectError::Network(e.to_string()))?;

                    if status.is_server_error() && attempt + 1 < attempts {
                        warn!(%url, %status, attempt, "Server 5xx, retrying");
                        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    return Ok((status, text));
                }
                Err(e) => {
                    warn!(%url, error = %e, attempt, "HTTP transport error");
                    last_err = Some(e.to_string());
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
                body: text,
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
                body: text,
            }),
        }
    }

    pub async fn logout(&self, rest_url: &str, token: &str) -> Result<(), ConnectError> {
        let base = normalize_base_url(rest_url)?;
        let url = format!("{base}v1/auth/logout/");
        let (status, text) = self
            .send_with_retry::<serde_json::Value>(Method::POST, &url, Some(token), None)
            .await?;
        if status.is_success() || status == StatusCode::UNAUTHORIZED {
            Ok(())
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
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
        let (status, text) = self
            .send_with_retry(Method::DELETE, &url, Some(bearer_token), Some(&payload))
            .await?;
        if status.is_success() {
            Ok(())
        } else if status == StatusCode::UNAUTHORIZED {
            Err(ConnectError::TokenExpired)
        } else {
            Err(ConnectError::ServerError {
                status: status.as_u16(),
                body: text,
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
                body: text,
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

    fn join_fs(fs_url: &str, path: &str) -> String {
        format!("{}/{}", fs_url.trim_end_matches('/'), path.trim_start_matches('/'))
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
        let url = Self::join_fs(fs_url, "app/api/v1/check/");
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
        let url = Self::join_fs(fs_url, &format!("app/api/v1/upload/{file_kind}/"));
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
            .transfer_http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .header("X-App-Version", APP_VERSION)
            .header("Authorization", format!("Bearer {token}"))
            .multipart(form);

        debug!(%url, bytes = data.len(), "FS multipart upload");
        let resp = req.send().await.map_err(|e| {
            warn!(%url, error = %e, "FS upload transport error");
            ConnectError::Network(e.to_string())
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ConnectError::Network(e.to_string()))?;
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
        max_bytes: Option<usize>,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let mut req = self
                .transfer_http
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION);
            if attach_auth && !token.is_empty() {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            debug!(url, attempt, attach_auth, "HTTP file download");
            match req.send().await {
                Ok(mut resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(%url, %status, attempt, "download 5xx, retrying");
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
                            .map_err(|e| ConnectError::Network(e.to_string()))?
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
                    warn!(%url, error = %e, attempt, "download transport error");
                    last_err = Some(e.to_string());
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

    fn resolve_download_url(
        fs_url: &str,
        rest_url: &str,
        url: &str,
    ) -> Result<(String, bool), ConnectError> {
        if url.starts_with("http://") || url.starts_with("https://") {
            let same_origin = should_attach_auth(url, &[fs_url, rest_url]);
            Ok((url.to_string(), same_origin))
        } else if !fs_url.trim().is_empty() {
            let base = Url::parse(fs_url)
                .map_err(|e| ConnectError::InvalidServerUrl(format!("{fs_url} ({e})")))?;
            let joined = base
                .join(url)
                .map_err(|e| ConnectError::InvalidServerUrl(format!("{url} ({e})")))?
                .to_string();
            let same_origin = should_attach_auth(&joined, &[fs_url, rest_url]);
            Ok((joined, same_origin))
        } else {
            Err(ConnectError::InvalidServerUrl(url.to_string()))
        }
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
                .map_err(|e| ConnectError::Network(e.to_string()))?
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

        if let Some(ref cb) = progress {
            cb(written, total.or(Some(written)));
        }
        Ok(written)
    }

    async fn download_get_to_file(
        &self,
        url: &str,
        token: &str,
        attach_auth: bool,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let mut req = self
                .transfer_http
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION);
            if attach_auth && !token.is_empty() {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            debug!(url, attempt, attach_auth, "HTTP streaming file download");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(%url, %status, attempt, "streaming download 5xx, retrying");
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
                    warn!(%url, error = %e, attempt, "streaming download transport error");
                    last_err = Some(e.to_string());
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
        self.download_get_to_file(&resolved, token, attach_auth, dest_path, max_bytes, progress)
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
        let url = Self::join_fs(fs_url, "files.php");
        let json = serde_json::to_string(&DownloadEnvelope {
            kind: "DownloadFile",
            data: DownloadData { file: file_id },
        })
        .map_err(|e| ConnectError::Deserialization(e.to_string()))?;

        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let req = self
                .transfer_http
                .post(&url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION)
                .header("Authorization", format!("Bearer {token}"))
                .form(&[("request", json.as_str())]);
            debug!(%url, attempt, "FS streaming download by file id");
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(%url, %status, attempt, "files.php streaming 5xx, retrying");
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
                    warn!(%url, error = %e, attempt, "files.php streaming transport error");
                    last_err = Some(e.to_string());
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
        self.download_get_bytes(&resolved, token, attach_auth, None, progress)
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
        self.download_get_bytes(&resolved, token, attach_auth, Some(max_bytes), None)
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
        let url = Self::join_fs(fs_url, "files.php");
        let json = serde_json::to_string(&DownloadEnvelope {
            kind: "DownloadFile",
            data: DownloadData { file: file_id },
        })
        .map_err(|e| ConnectError::Deserialization(e.to_string()))?;

        let mut last_err: Option<String> = None;
        for attempt in 0..3u32 {
            let req = self
                .transfer_http
                .post(&url)
                .header("User-Agent", USER_AGENT)
                .header("X-App-Version", APP_VERSION)
                .header("Authorization", format!("Bearer {token}"))
                .form(&[("request", json.as_str())]);
            debug!(%url, attempt, "FS download by file id");
            match req.send().await {
                Ok(mut resp) => {
                    let status = resp.status();
                    if status.is_server_error() && attempt < 2 {
                        warn!(%url, %status, attempt, "files.php 5xx, retrying");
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
                            .map_err(|e| ConnectError::Network(e.to_string()))?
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
                    warn!(%url, error = %e, attempt, "files.php transport error");
                    last_err = Some(e.to_string());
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
        let url = Self::join_fs(fs_url, "app/api/v1/check/");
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
        let url = Self::join_fs(fs_url, "app/api/v1/upload/ticket/");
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
            .transfer_http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .header("X-App-Version", APP_VERSION)
            .header("Authorization", format!("Bearer {token}"))
            .multipart(form);

        debug!(%url, bytes = data.len(), "FS ticket multipart upload");
        let resp = req.send().await.map_err(|e| {
            warn!(%url, error = %e, "FS ticket upload transport error");
            ConnectError::Network(e.to_string())
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ConnectError::Network(e.to_string()))?;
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
        let encoded_id = url::form_urlencoded::byte_serialize(file_id.as_bytes()).collect::<String>();
        let url = Self::join_fs(fs_url, &format!("app/api/v1/download/ticket/{encoded_id}"));
        self.download_get_bytes(&url, token, true, max_bytes, progress)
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
        let encoded_id = url::form_urlencoded::byte_serialize(file_id.as_bytes()).collect::<String>();
        let url = Self::join_fs(fs_url, &format!("app/api/v1/download/ticket/{encoded_id}"));
        self.download_get_to_file(&url, token, true, dest_path, max_bytes, progress)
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
