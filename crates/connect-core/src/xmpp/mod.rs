pub(crate) mod dispatch;
mod encode;
mod parse;
mod sasl;
mod transport;

use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::oneshot;
use uuid::Uuid;

use crate::error::ConnectError;
use crate::models::{ChatMessage, SessionState};
use crate::tickets::TicketHistoryItem;
use crate::APP_VERSION;

pub use encode::*;
pub use parse::parse_stanza_frame;
pub use sasl::{
    build_digest_md5_first_response, build_digest_md5_response, build_digest_md5_rspauth,
    build_digest_md5_sasl_payload, parse_digest_challenge, parse_jid_localpart,
    parse_jid_resource, verify_digest_md5_rspauth, xml_escape, xmpp_timestamp_to_iso,
    DigestMd5PendingAuth,
};
pub use transport::{reconnect_delay_with_jitter, run_xmpp_loop};

const NS_FRAMING: &str = "urn:ietf:params:xml:ns:xmpp-framing";
const NS_SASL: &str = "urn:ietf:params:xml:ns:xmpp-sasl";
const NS_BIND: &str = "urn:ietf:params:xml:ns:xmpp-bind";
const NS_SESSION: &str = "urn:ietf:params:xml:ns:xmpp-session";
const NS_PING: &str = "urn:xmpp:ping";
const NS_MUC_USER: &str = "http://jabber.org/protocol/muc#user";
const NS_CLIENT: &str = "jabber:client";

#[derive(Clone)]
pub struct XmppConfig {
    pub url: String,
    pub domain: String,
    pub username: String,
    pub password: String,
    pub resource: String,
    pub session_id: String,
    pub agent_id: String,
    pub agent_type: i32,
    pub partner_id: Option<String>,
    pub organization_id: Option<String>,
    pub app_version: String,
}

impl std::fmt::Debug for XmppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XmppConfig")
            .field("url", &self.url)
            .field("domain", &self.domain)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("resource", &self.resource)
            .field("session_id", &self.session_id)
            .field("agent_id", &self.agent_id)
            .field("agent_type", &self.agent_type)
            .field("partner_id", &self.partner_id)
            .field("organization_id", &self.organization_id)
            .field("app_version", &self.app_version)
            .finish()
    }
}

impl XmppConfig {
    pub fn from_session(session: &SessionState) -> Option<Self> {
        let url = session.xmpp_url.trim();
        let domain = session.xmpp_domain.trim();
        let agent_id = session.agent_id.trim();
        let password = session.xmpp_password.as_str();
        if url.is_empty() || domain.is_empty() || agent_id.is_empty() || password.is_empty() {
            return None;
        }
        let session_id = session.session_id.trim().to_string();
        let resource = if session_id.is_empty() {
            format!("desktop-{}", Uuid::new_v4())
        } else {
            format!("desktop-{session_id}")
        };
        let agent_type = if session.agent_type > 0 {
            session.agent_type
        } else {
            1
        };
        Some(Self {
            url: url.to_string(),
            domain: domain.to_string(),
            username: agent_id.to_string(),
            password: password.to_string(),
            resource,
            session_id,
            agent_id: agent_id.to_string(),
            agent_type,
            partner_id: session
                .partner_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            organization_id: session
                .organization_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            app_version: APP_VERSION.to_string(),
        })
    }

    pub fn bare_jid(&self) -> String {
        format!("{}@{}", self.agent_id, self.domain)
    }

    pub fn full_jid(&self) -> String {
        format!("{}@{}/{}", self.agent_id, self.domain, self.resource)
    }
}

#[derive(Debug, Clone)]
pub struct XmppTimings {
    pub handshake_timeout: Duration,
    pub ping_interval: Duration,
    pub ping_timeout: Duration,
    pub backoff_secs: Vec<u64>,
}

impl Default for XmppTimings {
    fn default() -> Self {
        Self {
            handshake_timeout: Duration::from_secs(60),
            ping_interval: Duration::from_secs(45),
            ping_timeout: Duration::from_secs(60),
            backoff_secs: vec![1, 2, 5, 10, 30],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionCloseReason {
    ConnectionConflict,
    UserRemoved,
    FloodDetected,
    SessionLimit,
    NeedLogout,
    AuthFailed(String),
}

impl SessionCloseReason {
    pub fn user_message_ru(&self) -> String {
        match self {
            SessionCloseReason::ConnectionConflict => {
                "Соединение закрыто: вход выполнен на другом устройстве.".to_string()
            }
            SessionCloseReason::UserRemoved => {
                "Учётная запись удалена. Выполните вход заново.".to_string()
            }
            SessionCloseReason::FloodDetected => {
                "Сервер временно отключил клиент (обнаружен флуд).".to_string()
            }
            SessionCloseReason::SessionLimit => {
                "Превышен лимит активных сессий XMPP.".to_string()
            }
            SessionCloseReason::NeedLogout => {
                "Сервер потребовал завершить сессию. Выполните вход повторно.".to_string()
            }
            SessionCloseReason::AuthFailed(detail) => {
                if detail.trim().is_empty() {
                    "Ошибка авторизации XMPP.".to_string()
                } else {
                    format!("Ошибка авторизации XMPP: {detail}")
                }
            }
        }
    }

    pub fn requires_logout(&self) -> bool {
        matches!(
            self,
            SessionCloseReason::NeedLogout | SessionCloseReason::UserRemoved
        )
    }
}

#[derive(Clone)]
pub enum RealtimeEvent {
    Connected,
    Disconnected {
        reason: Option<String>,
    },
    Message {
        chat_key: String,
        message: Box<ChatMessage>,
    },
    MessageEcho {
        chat_key: String,
        message_id: String,
    },
    ReadReceipt {
        chat_key: String,
        message_id: String,
        author_id: String,
        receiver_id: String,
        remaining_unread: Option<i32>,
    },
    MessageUpdated {
        chat_key: String,
        message_id: String,
        text: String,
    },
    MessageRemoved {
        chat_key: String,
        message_id: String,
    },
    Typing {
        chat_key: Option<String>,
        agent_id: String,
        user_id: String,
        service_id: String,
    },
    Presence {
        agent_id: String,
        status: i32,
        resource: String,
        in_call: bool,
    },
    PinChanged {
        chat_key: String,
        message_id: String,
        pinned: bool,
    },
    ReactionChanged {
        chat_key: String,
        message_id: String,
    },
    ConferenceNotificationsChanged {
        chat_key: String,
        notifications_enabled: bool,
    },
    TicketChanged {
        ticket_id: String,
    },
    TicketMessage {
        ticket_id: String,
        message: Box<TicketHistoryItem>,
    },
    TicketMessageUpdated {
        ticket_id: String,
        message_id: String,
        text: String,
    },
    TicketMessageRemoved {
        ticket_id: String,
        message_id: String,
    },
    TicketDataChanged,
    NeedsRefresh {
        chat_key: Option<String>,
    },
    SessionTokenKilled {
        token: String,
    },
    SessionClosed {
        reason: SessionCloseReason,
    },
}

impl std::fmt::Debug for RealtimeEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connected => f.write_str("Connected"),
            Self::Disconnected { reason } => f
                .debug_struct("Disconnected")
                .field("reason", reason)
                .finish(),
            Self::Message { chat_key, message } => f
                .debug_struct("Message")
                .field("chat_key", chat_key)
                .field("message", message)
                .finish(),
            Self::MessageEcho {
                chat_key,
                message_id,
            } => f
                .debug_struct("MessageEcho")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .finish(),
            Self::ReadReceipt {
                chat_key,
                message_id,
                author_id,
                receiver_id,
                remaining_unread,
            } => f
                .debug_struct("ReadReceipt")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .field("author_id", author_id)
                .field("receiver_id", receiver_id)
                .field("remaining_unread", remaining_unread)
                .finish(),
            Self::MessageUpdated {
                chat_key,
                message_id,
                text,
            } => f
                .debug_struct("MessageUpdated")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .field("text", text)
                .finish(),
            Self::MessageRemoved {
                chat_key,
                message_id,
            } => f
                .debug_struct("MessageRemoved")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .finish(),
            Self::Typing {
                chat_key,
                agent_id,
                user_id,
                service_id,
            } => f
                .debug_struct("Typing")
                .field("chat_key", chat_key)
                .field("agent_id", agent_id)
                .field("user_id", user_id)
                .field("service_id", service_id)
                .finish(),
            Self::Presence {
                agent_id,
                status,
                resource,
                in_call,
            } => f
                .debug_struct("Presence")
                .field("agent_id", agent_id)
                .field("status", status)
                .field("resource", resource)
                .field("in_call", in_call)
                .finish(),
            Self::PinChanged {
                chat_key,
                message_id,
                pinned,
            } => f
                .debug_struct("PinChanged")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .field("pinned", pinned)
                .finish(),
            Self::ReactionChanged {
                chat_key,
                message_id,
            } => f
                .debug_struct("ReactionChanged")
                .field("chat_key", chat_key)
                .field("message_id", message_id)
                .finish(),
            Self::ConferenceNotificationsChanged {
                chat_key,
                notifications_enabled,
            } => f
                .debug_struct("ConferenceNotificationsChanged")
                .field("chat_key", chat_key)
                .field("notifications_enabled", notifications_enabled)
                .finish(),
            Self::TicketChanged { ticket_id } => f
                .debug_struct("TicketChanged")
                .field("ticket_id", ticket_id)
                .finish(),
            Self::TicketMessage { ticket_id, message } => f
                .debug_struct("TicketMessage")
                .field("ticket_id", ticket_id)
                .field("message", message)
                .finish(),
            Self::TicketMessageUpdated {
                ticket_id,
                message_id,
                text,
            } => f
                .debug_struct("TicketMessageUpdated")
                .field("ticket_id", ticket_id)
                .field("message_id", message_id)
                .field("text", text)
                .finish(),
            Self::TicketMessageRemoved {
                ticket_id,
                message_id,
            } => f
                .debug_struct("TicketMessageRemoved")
                .field("ticket_id", ticket_id)
                .field("message_id", message_id)
                .finish(),
            Self::TicketDataChanged => f.write_str("TicketDataChanged"),
            Self::NeedsRefresh { chat_key } => f
                .debug_struct("NeedsRefresh")
                .field("chat_key", chat_key)
                .finish(),
            Self::SessionTokenKilled { token: _ } => f
                .debug_struct("SessionTokenKilled")
                .field("token", &"<redacted>")
                .finish(),
            Self::SessionClosed { reason } => f
                .debug_struct("SessionClosed")
                .field("reason", reason)
                .finish(),
        }
    }
}

pub enum XmppCommand {
    SendP2PMessage {
        to_jid: String,
        message_id: String,
        author_id: String,
        recipient_id: String,
        text: String,
        reply_to: Option<String>,
        forward: Option<(String, String, String)>, // (from_id, from_type, message_id)
        ack_tx: oneshot::Sender<Result<Option<String>, ConnectError>>,
    },
    SendStanza {
        xml: String,
        stanza_id: Option<String>,
        ack_tx: Option<oneshot::Sender<Result<(), ConnectError>>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaslChallengeAction {
    Response(String),
    EmptyResponse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPresence {
    pub from: String,
    pub id: String,
    pub presence_type: String,
    pub is_muc: bool,
    pub status_value: Option<i32>,
    pub in_call: bool,
    pub is_auto: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMessage {
    pub from: String,
    pub to: String,
    pub id: String,
    pub msg_type: String,
    pub body: Option<String>,
    pub ext_type: Option<String>,
    pub ext_subtype: Option<String>,
    pub ext_timestamp: Option<String>,
    pub fields: HashMap<String, String>,
    pub multi_fields: HashMap<String, Vec<String>>,
    pub additional_fields_params: Vec<crate::tickets::TicketAdditionalFieldDef>,
}

impl ParsedMessage {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .get(name)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn field_values(&self, name: &str) -> Vec<String> {
        self.multi_fields
            .get(name)
            .map(|vals| {
                vals.iter()
                    .map(|v| v.trim())
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmppStanza {
    Open {
        id: Option<String>,
        from: Option<String>,
    },
    StreamOpen {
        id: Option<String>,
    },
    Close,
    Features {
        mechanisms: Vec<String>,
        has_bind: bool,
        has_session: bool,
    },
    SaslChallenge(String),
    SaslSuccess(String),
    SaslFailure {
        condition: String,
        text: Option<String>,
    },
    StreamError {
        condition: String,
        text: Option<String>,
    },
    Iq {
        id: String,
        iq_type: String,
        from: Option<String>,
        to: Option<String>,
        bound_jid: Option<String>,
        is_ping: bool,
    },
    Presence(ParsedPresence),
    Message(ParsedMessage),
}

