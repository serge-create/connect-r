use serde::{Deserialize, Deserializer, Serialize};

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn default_true() -> bool {
    true
}

fn null_as_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(true))
}

/// Normalizes a raw `yyyy-MM-dd` (or ISO) birthday string from the API,
/// returning `None` for empty strings and 1C-Connect sentinel dates
/// (`0001-01-01*`, `0000-00-00*`).
pub fn normalize_birthday_opt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("0001-01-01")
        || trimmed.starts_with("0000-00-00")
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Returns `true` when `birthday` (`yyyy-MM-dd`) falls within `[0..=window_days]`
/// calendar days from `today` (inclusive), handling Dec -> Jan year rollover and
/// leap-day (`02-29`) safely. `window_days == 0` disables birthday matching.
pub fn is_birthday_within_days(
    birthday: &str,
    today: chrono::NaiveDate,
    window_days: u32,
) -> bool {
    use chrono::Datelike;

    if window_days == 0 {
        return false;
    }
    let Some(clean) = normalize_birthday_opt(birthday) else {
        return false;
    };
    let date_part = clean.split('T').next().unwrap_or(&clean).trim();
    let Ok(parsed) = chrono::NaiveDate::parse_from_str(date_part, "%Y-%m-%d") else {
        return false;
    };
    let month = parsed.month();
    let day = parsed.day();

    let birthday_in_year = |year: i32| -> Option<chrono::NaiveDate> {
        chrono::NaiveDate::from_ymd_opt(year, month, day).or_else(|| {
            if month == 2 && day == 29 {
                chrono::NaiveDate::from_ymd_opt(year, 2, 28)
            } else {
                None
            }
        })
    };

    let Some(this_year) = birthday_in_year(today.year()) else {
        return false;
    };
    let upcoming = if this_year >= today {
        this_year
    } else {
        let Some(next_year) = birthday_in_year(today.year() + 1) else {
            return false;
        };
        next_year
    };
    let days_until = (upcoming - today).num_days();
    (0..=i64::from(window_days)).contains(&days_until)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryDirection {
    Previous,
    Next,
    Around,
}

impl QueryDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            QueryDirection::Previous => "prev",
            QueryDirection::Next => "next",
            QueryDirection::Around => "around",
        }
    }
}

// ============================================================================
// API Requests (v1 REST protocol DTOs)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectRequest {
    pub login: String,
    pub mode: String,
    pub version: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub login: String,
    pub password: String,
    pub app_type: i32,
    pub device_name: String,
}

impl std::fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginRequest")
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .field("app_type", &self.app_type)
            .field("device_name", &self.device_name)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSessionRequest {
    pub app_type: i32,
    pub app_version: String,
    pub device_name: String,
    pub use_proxy: bool,
    pub cpu_model: String,
    pub ram_size: i64,
    pub audio_available: bool,
    pub video_available: bool,
    pub local_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageReply {
    pub to: String,
    pub coord: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageForward {
    #[serde(rename = "from_type")]
    pub from_type: String,
    #[serde(rename = "from_id")]
    pub from_id: String,
    #[serde(rename = "message_id")]
    pub message_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct ForwardSource {
    pub from_type: String,
    pub from_id: String,
    pub message_id: String,
    pub label: String,
    pub original_text: String,
    pub original_time: String,
}

#[derive(Debug, Clone, Default)]
pub struct SendMessageOptions {
    pub reply_to_id: Option<String>,
    pub reply_preview: Option<String>,
    pub forward: Option<ForwardSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendP2PTextMessageRequest {
    pub id: String,
    pub message_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<MessageReply>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<MessageForward>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendConferenceTextMessageRequest {
    pub id: String,
    pub message_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendSupportLineTextMessageRequest {
    pub line_id: String,
    pub user_id: String,
    pub message_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<MessageReply>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<MessageForward>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkP2PChatAsReadRequest {
    pub id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkConferenceChatAsReadRequest {
    pub id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkSupportLineChatAsReadRequest {
    pub line_id: String,
    pub user_id: String,
    pub message_id: String,
}

// ============================================================================
// API Responses (v1/v2 REST protocol DTOs with resilient defaults)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectResponse {
    #[serde(default)]
    pub rda: String,
    pub rest: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    pub agent_id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub deleted_at: Option<String>,
    pub token: String,
}

impl std::fmt::Debug for LoginResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginResponse")
            .field("agent_id", &self.agent_id)
            .field("created_at", &self.created_at)
            .field("deleted_at", &self.deleted_at)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EndpointResponse {
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub secure: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct XmppServerResponse {
    #[serde(default)]
    pub endpoints: Vec<EndpointResponse>,
    #[serde(default)]
    pub password: String,
}

impl std::fmt::Debug for XmppServerResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XmppServerResponse")
            .field("endpoints", &self.endpoints)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaServerResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub endpoints: Vec<EndpointResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VcsServerResponse {
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub secure: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub endpoints: Vec<EndpointResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServersResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub fs: Vec<EndpointResponse>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub log: Vec<EndpointResponse>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub noip: Vec<EndpointResponse>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tunnel: Vec<EndpointResponse>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub rda: Vec<EndpointResponse>,
    #[serde(default)]
    pub media: Option<MediaServerResponse>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub vcs: Vec<VcsServerResponse>,
    #[serde(default)]
    pub xmpp: Option<XmppServerResponse>,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ActiveSessionResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub token: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub session_id: String,
    #[serde(default)]
    pub end_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub device_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub location_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub app_type: i32,
}

impl std::fmt::Debug for ActiveSessionResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveSessionResponse")
            .field("token", &"<redacted>")
            .field("session_id", &self.session_id)
            .field("end_at", &self.end_at)
            .field("device_name", &self.device_name)
            .field("location_name", &self.location_name)
            .field("app_type", &self.app_type)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DeleteActiveSessionRequest {
    pub token: Option<String>,
}

impl std::fmt::Debug for DeleteActiveSessionRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteActiveSessionRequest")
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AuthorizationQrCodeResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub token: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub expired_at: String,
}

impl std::fmt::Debug for AuthorizationQrCodeResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthorizationQrCodeResponse")
            .field("token", &"<redacted>")
            .field("expired_at", &self.expired_at)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentShortRef {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub short_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub brand_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub region_name: String,
}

impl AgentShortRef {
    pub fn display_name(&self) -> &str {
        let brand = self.brand_name.trim();
        if !brand.is_empty() {
            brand
        } else {
            self.short_name.trim()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DepartmentRef {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub login: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub surname: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub patronymic: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub email: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub post: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub phone: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub birthday: String,
    #[serde(default)]
    pub department: Option<DepartmentRef>,
    #[serde(default)]
    pub avatar_small_url: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub xmpp_domain: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub agent_type: i32,
    #[serde(default)]
    pub counterpart: Option<AgentShortRef>,
    #[serde(default)]
    pub counterpart_owner: Option<AgentShortRef>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

impl AgentResponse {
    pub fn display_name(&self) -> String {
        let parts: Vec<&str> = [self.surname.trim(), self.name.trim(), self.patronymic.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() {
            parts.join(" ")
        } else if !self.login.trim().is_empty() {
            self.login.trim().to_string()
        } else {
            self.id.clone()
        }
    }

    pub fn best_avatar_url(&self) -> Option<String> {
        [self.avatar_url.as_deref(), self.avatar_small_url.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(str::to_string)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CurrentUserResponse {
    #[serde(default)]
    pub agent: AgentResponse,
    #[serde(default)]
    pub access_to_service_desk: bool,
    #[serde(default)]
    pub is_imported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthSessionResponse {
    #[serde(default)]
    pub servers: ServersResponse,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub time_gmt: String,
    #[serde(default)]
    pub user: CurrentUserResponse,
    #[serde(default)]
    pub white_ip: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AudioFileInfoResponse {
    #[serde(default)]
    pub duration: i32,
    #[serde(default)]
    pub signal: Vec<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileInfoResponse {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub file_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default, alias = "file_url")]
    pub url: Option<String>,
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub preview_link: Option<String>,
    #[serde(default)]
    pub preview_sizes: Option<String>,
    #[serde(default)]
    pub audio_message: Option<AudioFileInfoResponse>,
}

impl FileInfoResponse {
    pub fn best_file_id(&self) -> Option<String> {
        [self.file_id.as_deref(), self.id.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn best_url(&self) -> Option<String> {
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(str::to_string)
    }

    pub fn best_preview_url(&self) -> Option<String> {
        self.preview_link
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn display_name(&self) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Вложение")
            .to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinkedMessageV2 {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub chat_type: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub message: Box<MessageResponseV2>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PinnedInfo {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub by: String,
    #[serde(default, rename = "for")]
    pub pin_for: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReactionInfo {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MessageResponseV2 {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub read_time: Option<String>,
    #[serde(default)]
    pub update_time: Option<String>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub r#type: i32,
    #[serde(default)]
    pub file_info: Option<FileInfoResponse>,
    #[serde(default)]
    pub linked_message: Option<LinkedMessageV2>,
    #[serde(default)]
    pub pinned: Option<PinnedInfo>,
    #[serde(default)]
    pub reactions: Option<std::collections::HashMap<String, ReactionInfo>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuhphoneMessageXml {
    pub filename: Option<String>,
    pub filesize: Option<i64>,
    pub comment: Option<String>,
    pub body: Option<String>,
}

/// Parses legacy/embedded `<buhphone>...</buhphone>` XML payloads that 1C-Connect
/// stores inside `message` text for file and system messages.
pub fn parse_buhphone_message_xml(raw: &str) -> Option<BuhphoneMessageXml> {
    let start = raw.find("<buhphone")?;
    let end_rel = raw[start..].find("</buhphone>")?;
    let end = start + end_rel + "</buhphone>".len();
    let fragment = &raw[start..end];
    let doc = roxmltree::Document::parse(fragment).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("buhphone") {
        return None;
    }

    let mut out = BuhphoneMessageXml::default();
    for child in root.children().filter(|n| n.is_element()) {
        let text = child.text().map(str::trim).filter(|s| !s.is_empty());
        match child.tag_name().name() {
            "filename" => out.filename = text.map(str::to_string),
            "filesize" => {
                out.filesize = text.and_then(|s| s.parse::<i64>().ok()).filter(|v| *v > 0);
            }
            "comment" => out.comment = text.map(str::to_string),
            "body" | "text" | "theme" if out.body.is_none() => {
                out.body = text.map(str::to_string);
            }
            _ => {}
        }
    }
    Some(out)
}

/// Returns the original message payload when it carries a `<buhphone>` XML
/// fragment or a non-plain/non-file system/ticket/bot message type so UI
/// layers can render rich system pills and embedded ticket cards without
/// re-fetching raw history.
pub fn extract_raw_message(msg_type: i32, raw_text: &str, is_deleted: bool) -> Option<String> {
    if is_deleted {
        return None;
    }
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("<buhphone") || !matches!(msg_type, 1 | 70) {
        Some(raw_text.to_string())
    } else {
        None
    }
}

/// Produces a human-readable preview string when `raw` contains an embedded
/// `<buhphone>...</buhphone>` XML payload.
pub fn sanitize_buhphone_preview(raw: &str, file_name: Option<&str>) -> String {
    if let Some(xml) = parse_buhphone_message_xml(raw) {
        if let Some(comment) = xml.comment.filter(|s| !s.trim().is_empty()) {
            return comment;
        }
        if let Some(body) = xml.body.filter(|s| !s.trim().is_empty()) {
            return body;
        }
        if let Some(name) = xml
            .filename
            .as_deref()
            .or(file_name)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return format!("[Файл: {name}]");
        }
        return "[Системное сообщение]".to_string();
    }
    raw.trim().to_string()
}

impl MessageResponseV2 {
    pub fn is_deleted(&self) -> bool {
        self.state.eq_ignore_ascii_case("D") || self.state.eq_ignore_ascii_case("deleted")
    }

    pub fn preview_text(&self) -> String {
        if self.is_deleted() {
            return "Сообщение удалено".to_string();
        }
        let trimmed = self.message.trim();
        let file_name = self.file_info.as_ref().and_then(|f| f.name.as_deref());
        if !trimmed.is_empty() {
            if parse_buhphone_message_xml(trimmed).is_some() {
                sanitize_buhphone_preview(trimmed, file_name)
            } else {
                trimmed.to_string()
            }
        } else if let Some(name) = file_name.filter(|s| !s.is_empty()) {
            format!("[Файл: {name}]")
        } else if self.file_info.is_some() {
            "[Вложение]".to_string()
        } else {
            "[Сообщение]".to_string()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ColleagueResponseV2 {
    #[serde(default)]
    pub agent: AgentResponse,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub last_message: Option<MessageResponseV2>,
    #[serde(default)]
    pub unread_count: i32,
    #[serde(default)]
    pub pinned_position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BusinessContactResponseV2 {
    #[serde(default)]
    pub agent: AgentResponse,
    #[serde(default)]
    pub last_message: Option<MessageResponseV2>,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub unread_count: i32,
    #[serde(default)]
    pub pinned_position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ConferenceMemberResponse {
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub join_time: String,
    #[serde(default)]
    pub leave_time: Option<String>,
    #[serde(default)]
    pub permission_level: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConferenceOptionsPayload {
    pub notifications_enabled: bool,
    pub allow_view_full_history: Option<bool>,
    pub allow_add_members_by_members: Option<bool>,
    pub access_by_public_link: Option<bool>,
    pub public_conference_id: Option<String>,
    pub public_link: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ConferenceResponseV2 {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub avatar_small_url: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub last_message: Option<MessageResponseV2>,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub members: Vec<ConferenceMemberResponse>,
    #[serde(default)]
    pub unread_count: i32,
    #[serde(default)]
    pub pinned_position: Option<i32>,
    #[serde(default)]
    pub xmpp_domain: String,
    #[serde(default = "default_true", deserialize_with = "null_as_true")]
    pub notifications_enabled: bool,
}

impl ConferenceResponseV2 {
    /// Counts active conference members (excluding members with a non-empty `leave_time`).
    /// Returns `None` when the server omitted `members` or no active members remain.
    pub fn active_member_count(&self) -> Option<u32> {
        if self.members.is_empty() {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let mut count = 0u32;
        for m in &self.members {
            let left = m
                .leave_time
                .as_deref()
                .map(str::trim)
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            if left {
                continue;
            }
            let id = m.agent_id.trim();
            if id.is_empty() || seen.insert(id) {
                count = count.saturating_add(1);
            }
        }
        (count > 0).then_some(count)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ContactsListsResponseV2 {
    #[serde(default)]
    pub colleagues: Vec<ColleagueResponseV2>,
    #[serde(default)]
    pub business_contacts: Vec<BusinessContactResponseV2>,
    #[serde(default)]
    pub conferences: Vec<ConferenceResponseV2>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SupportLineInfoResponse {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub avatar_small_url: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReceivedSupportLineResponseV2 {
    #[serde(default)]
    pub line: SupportLineInfoResponse,
    #[serde(default)]
    pub last_message: Option<MessageResponseV2>,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub unread_count: i32,
    #[serde(default)]
    pub pinned_position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClientUserResponseV2 {
    #[serde(default)]
    pub agent: AgentResponse,
    #[serde(default)]
    pub last_message: Option<MessageResponseV2>,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub unread_count: i32,
    #[serde(default)]
    pub pinned_position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProvidedSupportLineResponseV2 {
    #[serde(default)]
    pub line: SupportLineInfoResponse,
    #[serde(default)]
    pub users: Vec<ClientUserResponseV2>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SupportLinesListResponseV2 {
    #[serde(default)]
    pub provided: Vec<ProvidedSupportLineResponseV2>,
    #[serde(default)]
    pub received: Vec<ReceivedSupportLineResponseV2>,
}

// ============================================================================
// Domain Models (used by UI and SQLite cache)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatKind {
    P2P,
    BusinessContact,
    Conference,
    SupportLineReceived,
    SupportLineProvided,
}

impl ChatKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ChatKind::P2P => "p2p",
            ChatKind::BusinessContact => "business",
            ChatKind::Conference => "conference",
            ChatKind::SupportLineReceived => "line_received",
            ChatKind::SupportLineProvided => "line_provided",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "business" => ChatKind::BusinessContact,
            "conference" => ChatKind::Conference,
            "line_received" => ChatKind::SupportLineReceived,
            "line_provided" => ChatKind::SupportLineProvided,
            _ => ChatKind::P2P,
        }
    }

    pub fn label_ru(&self) -> &'static str {
        match self {
            ChatKind::P2P => "Коллега",
            ChatKind::BusinessContact => "Контакт",
            ChatKind::Conference => "Конференция",
            ChatKind::SupportLineReceived => "Линия поддержки",
            ChatKind::SupportLineProvided => "Клиент линии",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageReaction {
    pub user_id: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupportLineSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub is_provided: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSummary {
    pub chat_key: String,
    pub kind: ChatKind,
    pub target_id: String,
    pub line_id: Option<String>,
    pub user_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub avatar_url: Option<String>,
    pub last_message_id: Option<String>,
    pub last_message_text: String,
    pub last_message_time: Option<String>,
    #[serde(default)]
    pub last_message_author_id: Option<String>,
    #[serde(default)]
    pub last_message_author_name: Option<String>,
    #[serde(default)]
    pub last_message_is_outgoing: bool,
    #[serde(default)]
    pub last_message_read_time: Option<String>,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub last_message_type: Option<i32>,
    #[serde(default)]
    pub last_message_raw: Option<String>,
    #[serde(default)]
    pub member_count: Option<u32>,
    pub unread_count: i32,
    pub pinned_position: Option<i32>,
    #[serde(default)]
    pub xmpp_domain: Option<String>,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default)]
    pub birthday: Option<String>,
}

impl ChatSummary {
    pub fn xmpp_chat_type(&self) -> &'static str {
        match self.kind {
            ChatKind::P2P | ChatKind::BusinessContact => "p2p",
            ChatKind::Conference => "group",
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => "line",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub chat_key: String,
    pub author_id: String,
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    pub text: String,
    #[serde(default)]
    pub raw_message: Option<String>,
    pub time: String,
    pub read_time: Option<String>,
    pub state: String,
    pub msg_type: i32,
    pub is_outgoing: bool,
    #[serde(default)]
    pub file_id: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub file_url: Option<String>,
    #[serde(default)]
    pub file_size: Option<i64>,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub is_edited: bool,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub reply_to_id: Option<String>,
    #[serde(default)]
    pub reply_preview: Option<String>,
    #[serde(default)]
    pub forward_from: Option<String>,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub audio_duration: Option<i32>,
}

impl ChatMessage {
    pub fn is_deleted(&self) -> bool {
        self.state.eq_ignore_ascii_case("D") || self.state.eq_ignore_ascii_case("deleted")
    }

    pub fn has_attachment(&self) -> bool {
        self.file_name.is_some()
            || self.file_id.is_some()
            || self.file_url.is_some()
            || self.preview_url.is_some()
    }

    pub fn is_image_attachment(&self) -> bool {
        if self
            .preview_url
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
        {
            return true;
        }
        let Some(name) = self.file_name.as_deref() else {
            return false;
        };
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
    }

    pub fn is_audio_attachment(&self) -> bool {
        match self
            .file_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(name) => is_allowed_audio_extension(name),
            None => self.audio_duration.is_some(),
        }
    }
}

/// Returns `true` iff `file_name` ends with a strictly allowed audio extension
/// (`ogg`, `opus`, `mp3`, `wav`, `m4a`, `aac`, `oga`, `flac`) after stripping
/// Unicode BiDi/control characters and trailing whitespace/dots.
pub fn is_allowed_audio_extension(file_name: &str) -> bool {
    if is_dangerous_extension(std::path::Path::new(file_name)) {
        return false;
    }
    let stripped: String = file_name
        .chars()
        .filter(|&c| !is_bidi_control(c) && !c.is_control())
        .collect();
    let normalized = stripped.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    let Some((_, ext)) = normalized.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ogg" | "opus" | "mp3" | "wav" | "m4a" | "aac" | "oga" | "flac"
    )
}

/// Returns `true` for Unicode bidirectional override/isolate/mark control characters
/// commonly abused to spoof file extensions (e.g. RLO `\u{202E}`).
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

/// Returns `true` if `path` has a potentially dangerous Windows executable,
/// script, shortcut, or container extension.
///
/// Strips Unicode BiDi/control characters as well as trailing whitespace and
/// dots from the file name first because Windows `ShellExecuteW` / `CreateFileW`
/// silently strip trailing spaces/dots and sanitizers strip BiDi overrides
/// (preventing bypasses like `"evil.exe. ."`, `"payload.exe."`, or `"invoice.e\u{202E}xe"`).
pub fn is_dangerous_extension(path: &std::path::Path) -> bool {
    let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let stripped: String = raw_name
        .chars()
        .filter(|&c| !is_bidi_control(c) && !c.is_control())
        .collect();
    let normalized = stripped.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    let Some((_, ext)) = normalized.rsplit_once('.') else {
        return false;
    };
    if ext.is_empty() {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "com"
            | "bat"
            | "cmd"
            | "ps1"
            | "ps2"
            | "psm1"
            | "psd1"
            | "psc1"
            | "ps1xml"
            | "cdxml"
            | "msh"
            | "msh1"
            | "msh2"
            | "mshxml"
            | "msh1xml"
            | "msh2xml"
            | "vb"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "ws"
            | "wsf"
            | "wsh"
            | "wsc"
            | "sct"
            | "msi"
            | "msp"
            | "mst"
            | "msu"
            | "msix"
            | "appx"
            | "appinstaller"
            | "scr"
            | "pif"
            | "cpl"
            | "hta"
            | "reg"
            | "lnk"
            | "url"
            | "website"
            | "scf"
            | "chm"
            | "msc"
            | "inf"
            | "sys"
            | "gadget"
            | "jar"
            | "jnlp"
            | "dll"
            | "ocx"
            | "application"
            | "appref-ms"
            | "xbap"
            | "iso"
            | "img"
            | "vhd"
            | "vhdx"
            | "diagcab"
            | "library-ms"
            | "search-ms"
            | "settingcontent-ms"
            | "rdp"
            | "xll"
            | "wll"
            | "docm"
            | "xlsm"
            | "pptm"
            | "dotm"
            | "xltm"
            | "potm"
            | "xlam"
            | "ppam"
            | "ppsm"
            | "one"
            | "iqy"
            | "slk"
            | "mht"
            | "mhtml"
            | "shs"
            | "shb"
            | "job"
            | "mof"
            | "epf"
            | "erf"
            | "py"
            | "pyw"
            | "sh"
    )
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct SessionState {
    pub router_url: String,
    pub rest_url: String,
    #[serde(default)]
    pub fs_url: String,
    pub login: String,
    pub password_md5: Option<String>,
    pub agent_id: String,
    pub user_display_name: String,
    pub token: String,
    pub remember_me: bool,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub xmpp_url: String,
    #[serde(default)]
    pub xmpp_password: String,
    #[serde(default)]
    pub xmpp_domain: String,
    #[serde(default)]
    pub agent_type: i32,
    #[serde(default)]
    pub partner_id: Option<String>,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub access_to_service_desk: bool,
    #[serde(default)]
    pub is_imported: bool,
    #[serde(default)]
    pub user_surname: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub user_patronymic: String,
    #[serde(default)]
    pub user_email: String,
    #[serde(default)]
    pub user_post: String,
    #[serde(default)]
    pub user_department: String,
    #[serde(default)]
    pub user_phone: String,
    #[serde(default)]
    pub user_birthday: String,
    #[serde(default)]
    pub organization_name: String,
    #[serde(default)]
    pub user_avatar_url: Option<String>,
}

impl std::fmt::Debug for SessionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionState")
            .field("router_url", &self.router_url)
            .field("rest_url", &self.rest_url)
            .field("fs_url", &self.fs_url)
            .field("login", &self.login)
            .field(
                "password_md5",
                &self.password_md5.as_ref().map(|_| "<redacted>"),
            )
            .field("agent_id", &self.agent_id)
            .field("user_display_name", &self.user_display_name)
            .field("token", &"<redacted>")
            .field("remember_me", &self.remember_me)
            .field("session_id", &self.session_id)
            .field("xmpp_url", &self.xmpp_url)
            .field("xmpp_password", &"<redacted>")
            .field("xmpp_domain", &self.xmpp_domain)
            .field("agent_type", &self.agent_type)
            .field("partner_id", &self.partner_id)
            .field("organization_id", &self.organization_id)
            .field("access_to_service_desk", &self.access_to_service_desk)
            .field("is_imported", &self.is_imported)
            .field("user_surname", &self.user_surname)
            .field("user_name", &self.user_name)
            .field("user_patronymic", &self.user_patronymic)
            .field("user_email", &self.user_email)
            .field("user_post", &self.user_post)
            .field("user_department", &self.user_department)
            .field("user_phone", &self.user_phone)
            .field("user_birthday", &self.user_birthday)
            .field("organization_name", &self.organization_name)
            .field("user_avatar_url", &self.user_avatar_url)
            .finish()
    }
}

/// JSON body for `POST {fs_url}app/api/v1/check/`.
/// Optional fields are omitted from JSON like Gson does for nulls.
#[derive(Debug, Clone, Serialize, Default)]
pub struct CheckFileUploadedRequest {
    pub id: String,
    pub name: String,
    pub hash: String,
    pub file_type: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub contact_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mentions: Option<Vec<serde_json::Value>>,
}

/// Response of `POST app/api/v1/upload/{image,binary,audio}/` and
/// `POST app/api/v1/check/` (`UploadResponse` in the original client).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UploadedFile {
    /// `file` in JSON — server file ID used for `files.php` downloads.
    #[serde(default, alias = "file")]
    pub file_id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub size: i64,
    /// `id` in JSON — file transfer ID.
    #[serde(default, alias = "id")]
    pub transfer_id: String,
}
