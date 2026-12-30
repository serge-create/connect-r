use serde::{Deserialize, Deserializer, Serialize};

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

// ============================================================================
// API DTOs (v1 ticket REST protocol requests / responses)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentShortResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub surname: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub patronymic: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub login: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub email: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub phone: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub post: String,
    #[serde(default)]
    pub avatar_small_url: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub counterpart_id: Option<String>,
    #[serde(default)]
    pub counterpart_owner_id: Option<String>,
}

impl AgentShortResponse {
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
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CounterpartShortResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub short_name: String,
    #[serde(default)]
    pub brand_name: Option<String>,
    #[serde(default)]
    pub region_name: Option<String>,
}

impl CounterpartShortResponse {
    pub fn display_name(&self) -> String {
        if !self.short_name.trim().is_empty() {
            self.short_name.trim().to_string()
        } else if let Some(brand) = self.brand_name.as_deref().filter(|s| !s.trim().is_empty()) {
            brand.trim().to_string()
        } else {
            self.id.clone()
        }
    }

    /// Original `TicketsFragment.createInitiatorsList` prefers `brand_name` over `short_name`
    /// when rendering cloud-searched initiator subtitles.
    pub fn brand_or_short_name(&self) -> String {
        if let Some(brand) = self.brand_name.as_deref().filter(|s| !s.trim().is_empty()) {
            brand.trim().to_string()
        } else if !self.short_name.trim().is_empty() {
            self.short_name.trim().to_string()
        } else {
            self.id.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketAdditionalFieldDef {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub hint: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_visible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketAdditionalFieldValue {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketChannel {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub channel_type: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_default: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketStatus {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub status_type: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub next_statuses: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub next_statuses_for_receiver: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketKind {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub types: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketType {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub additional_fields: Vec<TicketAdditionalFieldDef>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketDataResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub channels: Vec<TicketChannel>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kinds: Vec<TicketKind>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub statuses: Vec<TicketStatus>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub types: Vec<TicketType>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub unread_tickets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketHistoryItemResponse {
    #[serde(default)]
    pub author_id: Option<String>,
    #[serde(default, rename = "type")]
    pub item_type: Option<String>,
    #[serde(default)]
    pub changed_field: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub change_time: String,
    #[serde(default)]
    pub old_value: Option<String>,
    #[serde(default)]
    pub new_value: Option<String>,
    #[serde(default)]
    pub transaction_id: Option<String>,
    #[serde(default)]
    pub previous_transaction_id: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketFileResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub author_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub hash: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub size: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub uploaded_at: String,
    #[serde(default)]
    pub preview_size: Option<String>,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub transaction_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub line_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub number: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub creation_time: String,
    #[serde(default)]
    pub update_time: Option<String>,
    #[serde(default)]
    pub channel: Option<TicketChannel>,
    #[serde(default)]
    pub status: Option<TicketStatus>,
    #[serde(default)]
    pub kind: Option<TicketKind>,
    #[serde(default)]
    pub type_: Option<TicketType>,
    #[serde(default, rename = "type")]
    pub ticket_type: Option<TicketType>,
    #[serde(default)]
    pub initiator: Option<AgentShortResponse>,
    #[serde(default)]
    pub counterpart_initiator: Option<CounterpartShortResponse>,
    #[serde(default)]
    pub executor: Option<AgentShortResponse>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub duration: i64,
    #[serde(default)]
    pub deadline: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_subscribed: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_important_events: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub unread_count: i32,
    #[serde(default)]
    pub last_read_time: Option<String>,
    #[serde(default)]
    pub subscription_type: Option<String>,
}

impl TicketResponse {
    pub fn resolved_type(&self) -> Option<&TicketType> {
        self.ticket_type.as_ref().or(self.type_.as_ref())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketFullResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub transaction_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub line_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub number: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub creation_time: String,
    #[serde(default)]
    pub update_time: Option<String>,
    #[serde(default)]
    pub channel: Option<TicketChannel>,
    #[serde(default)]
    pub status: Option<TicketStatus>,
    #[serde(default)]
    pub kind: Option<TicketKind>,
    #[serde(default, rename = "type")]
    pub ticket_type: Option<TicketType>,
    #[serde(default)]
    pub initiator: Option<AgentShortResponse>,
    #[serde(default)]
    pub counterpart_initiator: Option<CounterpartShortResponse>,
    #[serde(default)]
    pub executor: Option<AgentShortResponse>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub duration: i64,
    #[serde(default)]
    pub deadline: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default, rename = "fields")]
    pub additional_fields: Option<Vec<TicketAdditionalFieldValue>>,
    #[serde(default)]
    pub history: Option<Vec<TicketHistoryItemResponse>>,
    #[serde(default)]
    pub author: Option<AgentShortResponse>,
    #[serde(default)]
    pub files: Option<Vec<TicketFileResponse>>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_subscribed: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_important_events: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub unread_count: i32,
    #[serde(default)]
    pub last_read_time: Option<String>,
    #[serde(default)]
    pub subscription_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateTicketRequest {
    pub id: String,
    pub channel_id: String,
    pub status_id: String,
    pub kind_id: String,
    pub type_id: String,
    pub line_id: String,
    pub initiator_id: String,
    pub executor_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub duration: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    pub priority: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_fields: Option<Vec<TicketAdditionalFieldValue>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateTicketResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub number: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub transaction_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UploadTicketFileResponse {
    #[serde(default, rename = "id", deserialize_with = "null_as_default")]
    pub file_id: String,
    #[serde(default, rename = "file", deserialize_with = "null_as_default")]
    pub file_transfer_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub size: i64,
    #[serde(default, rename = "preview_hi_url")]
    pub preview_hi_url: Option<String>,
    #[serde(default, rename = "preview_hi_sizes")]
    pub preview_hi_sizes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientUsersSearchRequest {
    pub q: String,
    pub exclude: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    pub line_id: String,
    pub limit: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct LineClientCandidate {
    pub agent_id: String,
    pub display_name: String,
    pub counterpart_id: String,
    pub counterpart_name: String,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ClientUsersSearchResponseV2 {
    #[serde(default, deserialize_with = "null_as_default")]
    pub users: Vec<ClientUserSearchItemV2>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ClientUserSearchItemV2 {
    #[serde(default)]
    pub agent: ClientUserSearchAgentV2,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ClientUserSearchAgentV2 {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub surname: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub patronymic: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub login: String,
    #[serde(default)]
    pub avatar_small_url: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub counterpart: Option<CounterpartShortResponse>,
}

impl ClientUserSearchAgentV2 {
    pub fn into_candidate(self) -> LineClientCandidate {
        let parts: Vec<&str> = [self.surname.trim(), self.name.trim(), self.patronymic.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        let display_name = if !parts.is_empty() {
            parts.join(" ")
        } else if !self.login.trim().is_empty() {
            self.login.trim().to_string()
        } else {
            self.id.clone()
        };
        let (counterpart_id, counterpart_name) = match self.counterpart {
            Some(cp) => {
                let name = cp.brand_or_short_name();
                (cp.id, name)
            }
            None => (String::new(), String::new()),
        };
        LineClientCandidate {
            agent_id: self.id,
            display_name,
            counterpart_id,
            counterpart_name,
            avatar_url: self.avatar_small_url.or(self.avatar_url),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EditTicketRequest {
    pub id: String,
    pub transaction_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executor_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_fields: Option<Vec<TicketAdditionalFieldValue>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EditTicketResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub transaction_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketErrorDataResponse {
    #[serde(
        default,
        rename = "Errors",
        alias = "errors",
        deserialize_with = "null_as_default"
    )]
    pub errors: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub error_codes: Vec<String>,
}

// ============================================================================
// Domain & Cache Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TicketsSort {
    #[default]
    Creation,
    Update,
}

impl TicketsSort {
    pub fn as_api_str(&self) -> &'static str {
        match self {
            TicketsSort::Creation => "creation",
            TicketsSort::Update => "update",
        }
    }

    pub fn label_ru(&self) -> &'static str {
        match self {
            TicketsSort::Creation => "По дате создания",
            TicketsSort::Update => "По дате изменения",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TicketListFilter {
    pub status_ids: Vec<String>,
    pub line_id: Option<String>,
    pub user_id: Option<String>,
    pub kind_id: Option<String>,
    pub type_id: Option<String>,
    pub executor_id: Option<String>,
    pub counterpart_initiator_id: Option<String>,
    pub date_start: Option<String>,
    pub date_end: Option<String>,
    pub priority: Option<String>,
    pub limit: Option<i32>,
    pub sort: TicketsSort,
    pub exclude: Vec<String>,
    pub is_subscribed: Option<bool>,
    pub query: Option<String>,
    pub subscription_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketSystemData {
    pub channels: Vec<TicketChannel>,
    pub statuses: Vec<TicketStatus>,
    pub kinds: Vec<TicketKind>,
    pub types: Vec<TicketType>,
}

impl TicketSystemData {
    pub fn status_by_id(&self, id: &str) -> Option<&TicketStatus> {
        self.statuses.iter().find(|s| s.id == id)
    }

    pub fn channel_by_id(&self, id: &str) -> Option<&TicketChannel> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn kind_by_id(&self, id: &str) -> Option<&TicketKind> {
        self.kinds.iter().find(|k| k.id == id)
    }

    pub fn type_by_id(&self, id: &str) -> Option<&TicketType> {
        self.types.iter().find(|t| t.id == id)
    }

    pub fn open_status_ids(&self) -> Vec<String> {
        self.statuses
            .iter()
            .filter(|s| {
                let id = s.id.trim();
                !s.is_deleted
                    && !id.is_empty()
                    && id != "00000000-0000-0000-0000-000000000000"
                    && !status_is_closed(&s.status_type)
            })
            .map(|s| s.id.clone())
            .collect()
    }

    pub fn closed_status_ids(&self) -> Vec<String> {
        self.statuses
            .iter()
            .filter(|s| {
                let id = s.id.trim();
                !s.is_deleted
                    && !id.is_empty()
                    && id != "00000000-0000-0000-0000-000000000000"
                    && status_is_closed(&s.status_type)
            })
            .map(|s| s.id.clone())
            .collect()
    }

    pub fn all_active_status_ids(&self) -> Vec<String> {
        self.statuses
            .iter()
            .filter(|s| {
                let id = s.id.trim();
                !s.is_deleted && !id.is_empty() && id != "00000000-0000-0000-0000-000000000000"
            })
            .map(|s| s.id.clone())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketSummary {
    pub id: String,
    pub owner_id: String,
    pub transaction_id: String,
    pub support_line_id: String,
    pub number: String,
    pub creation_time: String,
    pub update_time: Option<String>,
    pub channel_id: String,
    pub channel_name: String,
    pub status_id: String,
    pub status_name: String,
    pub status_type: String,
    pub kind_id: String,
    pub kind_name: String,
    pub type_id: String,
    pub type_name: String,
    pub initiator_id: String,
    pub initiator_name: String,
    pub counterpart_id: String,
    pub counterpart_name: String,
    pub executor_id: String,
    pub executor_name: String,
    pub author_id: Option<String>,
    pub author_name: Option<String>,
    pub summary: String,
    pub description: String,
    pub priority: String,
    pub duration: i64,
    pub deadline: Option<String>,
    pub result: Option<String>,
    #[serde(default)]
    pub additional_fields: Vec<TicketAdditionalFieldValue>,
    pub is_subscribed: bool,
    pub has_important_events: bool,
    pub unread_count: i32,
    pub last_read_time: Option<String>,
    pub subscription_type: Option<String>,
}

impl TicketSummary {
    pub fn is_closed(&self) -> bool {
        status_is_closed(&self.status_type)
    }

    pub fn effective_update_time(&self) -> &str {
        self.update_time
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(self.creation_time.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketHistoryItem {
    pub entry_key: String,
    pub ticket_id: String,
    pub author_id: String,
    pub author_name: String,
    pub item_type: String,
    pub changed_field: Option<String>,
    pub change_time: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub transaction_id: Option<String>,
    pub message_id: Option<String>,
    pub is_outgoing: bool,
    pub is_edited: bool,
    pub is_deleted: bool,
}

impl TicketHistoryItem {
    pub fn is_message(&self) -> bool {
        self.item_type.eq_ignore_ascii_case("MESSAGE")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TicketFile {
    pub id: String,
    pub ticket_id: String,
    pub author_id: String,
    pub hash: String,
    pub name: String,
    pub size: i64,
    pub uploaded_at: String,
    pub preview_url: Option<String>,
    pub url: String,
    pub local_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TicketDetail {
    pub summary: TicketSummary,
    pub history: Vec<TicketHistoryItem>,
    pub files: Vec<TicketFile>,
}

// ============================================================================
// Formatting & Domain Helpers
// ============================================================================

pub fn status_is_closed(status_type: &str) -> bool {
    let upper = status_type.trim().to_ascii_uppercase();
    matches!(upper.as_str(), "FINISHED" | "CANCELLED" | "CANCELED")
}

pub fn priority_label_ru(priority: &str) -> &'static str {
    match priority.trim().to_ascii_uppercase().as_str() {
        "LOW" => "Низкий",
        "STANDARD" => "Стандартный",
        "HIGH" => "Высокий",
        _ => "Не указан",
    }
}

pub fn subscription_label_ru(is_subscribed: bool, subscription_type: Option<&str>) -> &'static str {
    match subscription_type
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "full" => "Отслеживаю все",
        "messages" => "Отслеживаю только сообщения",
        "none" => "Не отслеживаю",
        _ => {
            if is_subscribed {
                "Отслеживаю все"
            } else {
                "Не отслеживаю"
            }
        }
    }
}

/// Formats ticket duration in seconds as `HH:MM` (matching original `DurationTextField`).
pub fn format_duration_hhmm(seconds: i64) -> String {
    let clamped = seconds.max(0);
    let total_minutes = clamped / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    format!("{hours:02}:{minutes:02}")
}

/// Parses `HH:MM` (or `H:MM`) string into seconds.
pub fn parse_duration_hhmm(input: &str) -> Option<i64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let (h_str, m_str) = trimmed.split_once(':')?;
    let hours: i64 = h_str.trim().parse().ok()?;
    let minutes: i64 = m_str.trim().parse().ok()?;
    if hours < 0 || !(0..60).contains(&minutes) {
        return None;
    }
    hours.checked_mul(3600)?.checked_add(minutes * 60)
}

pub fn translate_ticket_error_code_ru(code: &str) -> Option<&'static str> {
    match code.trim().to_ascii_uppercase().as_str() {
        "SD_SR_RESULT_IS_EMPTY_IN_CLOSED_STATE" => {
            Some("Для перевода заявки в закрытый статус необходимо заполнить «Отчет о решении».")
        }
        "SD_SR_RESULT_OVER_LENGTH" => {
            Some("Поле «Отчет о решении» превышает допустимую длину.")
        }
        "SD_SR_DESCRIPTION_OVER_LENGTH" => {
            Some("Поле «Описание» превышает допустимую длину.")
        }
        "SD_SR_DURATION_EXCEEDED" => {
            Some("Превышена максимально допустимая длительность работы.")
        }
        "SD_SR_VERSION_MISMATCH" => {
            Some("Заявка была изменена другим пользователем. Данные обновлены — проверьте и сохраните повторно.")
        }
        "SD_SR_SOME_PROPERTIES_IS_EMPTY" => {
            Some("Не заполнены обязательные поля заявки.")
        }
        "SD_SR_AUTHOR_IS_EMPTY" => Some("Не указан автор заявки."),
        "SD_SR_REQUEST_NOT_FOUND" => Some("Заявка не найдена на сервере."),
        "SD_SR_STATUS_IS_CANCELED_OR_COMPLETED" => {
            Some("Заявка уже завершена или отменена — редактирование недоступно.")
        }
        "SD_SR_STATUS_IS_NOT_CURRENT_OR_SUBSEQUENT"
        | "SD_SR_TRANSITION_NOT_EXISTS"
        | "SD_SR_TRANSITION_NOT_ALLOWED"
        | "SD_SR_TRANSITION_EMPTY" => {
            Some("Переход в выбранный статус не разрешён.")
        }
        "SD_SR_SERVICEKIND_AND_REQUESTTYPE_ARE_NOT_LINKED" => {
            Some("Выбранный «Вид работ» не относится к выбранной «Услуге».")
        }
        "SD_SR_SUPPORTLINE_AND_EXECUTOR_ARE_NOT_LINKED" => {
            Some("Выбранный исполнитель не привязан к этой линии поддержки.")
        }
        "SD_SR_SUPPORTLINE_AND_INITIATOR_ARE_NOT_LINKED" => {
            Some("Заказчик не подключён к этой линии поддержки.")
        }
        "SD_SR_SUPPORTLINE_AND_SERVICEKIND_ARE_NOT_LINKED" => {
            Some("Выбранная «Услуга» не привязана к этой линии поддержки.")
        }
        "SD_SR_CHANNEL_IS_DELETED" => Some("Выбранный канал удалён."),
        "SD_SR_EXECUTOR_IS_DELETED" => Some("Выбранный исполнитель удалён."),
        "SD_SR_INITIATOR_IS_DELETED" => Some("Заказчик удалён."),
        "SD_SR_REQUESTTYPE_IS_DELETED" => Some("Выбранный «Вид работ» удалён."),
        "SD_SR_SERVICEKIND_IS_DELETED" => Some("Выбранная «Услуга» удалена."),
        "SD_SR_STATUS_IS_DELETED" => Some("Выбранный статус удалён."),
        "SD_SR_SUPPORTLINE_IS_DELETED" => Some("Линия поддержки удалена."),
        "SD_SR_CHANNEL_BELONGS_TO_OTHER_PARTNER"
        | "SD_SR_REQUESTTYPE_BELONGS_TO_OTHER_PARTNER"
        | "SD_SR_SERVICEKIND_BELONGS_TO_OTHER_PARTNER"
        | "SD_SR_STATUS_BELONGS_TO_OTHER_PARTNER" => {
            Some("Выбранное справочное значение принадлежит другому партнёру.")
        }
        "SD_SR_SUPPORTLINE_OR_INITIATOR_CHANGED" => {
            Some("Нельзя изменить линию поддержки или заказчика у существующей заявки.")
        }
        "SD_SR_SERVICEKIND_OR_REQUESTTYPE_CHANGED" => {
            Some("Нельзя изменить услугу или вид работ у этой заявки.")
        }
        "SD_SR_ADDITIONAL_FIELD1_IS_HIDDEN"
        | "SD_SR_ADDITIONAL_FIELD2_IS_HIDDEN"
        | "SD_SR_ADDITIONAL_FIELD3_IS_HIDDEN"
        | "SD_SR_ADDITIONAL_FIELD4_IS_HIDDEN"
        | "SD_SR_ADDITIONAL_FIELD5_IS_HIDDEN" => {
            Some("Одно из дополнительных полей скрыто и недоступно для заполнения.")
        }
        "SD_SR_COMMON_HEADER" => Some("Невозможно сохранить заявку."),
        "SD_SR_HISTORY_WRITE_FAILED" | "SD_SR_STATUS_HISTORY_WRITE_FAILED" => {
            Some("Ошибка записи истории заявки на сервере. Повторите попытку.")
        }
        _ => None,
    }
}

pub fn parse_ticket_error_body(body: &str) -> Option<String> {
    let parsed: TicketErrorDataResponse = serde_json::from_str(body).ok()?;
    let mut msgs: Vec<String> = Vec::new();
    let mut unknown_codes: Vec<String> = Vec::new();

    for code in parsed.error_codes {
        let trimmed = code.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("UNCLASSIFIED_ERROR") {
            continue;
        }
        if let Some(ru) = translate_ticket_error_code_ru(trimmed) {
            if !msgs.iter().any(|m| m == ru) {
                msgs.push(ru.to_string());
            }
        } else if !unknown_codes.iter().any(|c| c == trimmed) {
            unknown_codes.push(trimmed.to_string());
        }
    }

    for err in parsed.errors {
        let trimmed = err.trim();
        if !trimmed.is_empty() && !msgs.iter().any(|m| m == trimmed) {
            if let Some(ru) = translate_ticket_error_code_ru(trimmed) {
                msgs.push(ru.to_string());
            } else {
                msgs.push(trimmed.to_string());
            }
        }
    }

    if msgs.is_empty() && !unknown_codes.is_empty() {
        msgs.extend(unknown_codes);
    }

    if msgs.is_empty() {
        None
    } else {
        Some(msgs.join(" "))
    }
}

pub fn format_ticket_history_event_ru(
    item: &TicketHistoryItem,
    system_data: &TicketSystemData,
    resolve_agent: &dyn Fn(&str) -> String,
) -> String {
    let old_raw = item.old_value.as_deref().unwrap_or("").trim();
    let new_raw = item.new_value.as_deref().unwrap_or("").trim();
    match item.item_type.trim().to_ascii_uppercase().as_str() {
        "MESSAGE" => {
            if item.is_deleted {
                "Сообщение удалено".to_string()
            } else {
                new_raw.to_string()
            }
        }
        "STAGE" => {
            let old_name = system_data
                .status_by_id(old_raw)
                .map(|s| s.name.as_str())
                .unwrap_or(old_raw);
            let new_name = system_data
                .status_by_id(new_raw)
                .map(|s| s.name.as_str())
                .unwrap_or(new_raw);
            if old_name.is_empty() {
                format!("Заявка создана (статус: {new_name})")
            } else {
                format!("Статус заявки «{old_name}» изменен на «{new_name}»")
            }
        }
        "EXECUTOR" => {
            let new_name = if new_raw.is_empty() {
                "не назначен".to_string()
            } else {
                resolve_agent(new_raw)
            };
            if old_raw.is_empty() {
                format!("Назначен исполнитель: {new_name}")
            } else {
                let old_name = resolve_agent(old_raw);
                format!("Исполнитель изменен: {old_name} → {new_name}")
            }
        }
        "PRIORITY" => {
            let new_lbl = priority_label_ru(new_raw);
            if old_raw.is_empty() {
                format!("Установлен приоритет: {new_lbl}")
            } else {
                let old_lbl = priority_label_ru(old_raw);
                format!("Приоритет изменен: {old_lbl} → {new_lbl}")
            }
        }
        "CHANNEL" => {
            let new_name = system_data
                .channel_by_id(new_raw)
                .map(|c| c.name.as_str())
                .unwrap_or(new_raw);
            format!("Канал изменен на «{new_name}»")
        }
        "SERVICE_KIND" => {
            let new_name = system_data
                .kind_by_id(new_raw)
                .map(|k| k.name.as_str())
                .unwrap_or(new_raw);
            format!("Услуга изменена на «{new_name}»")
        }
        "SERVICE_REQUEST_TYPE" => {
            let new_name = system_data
                .type_by_id(new_raw)
                .map(|t| t.name.as_str())
                .unwrap_or(new_raw);
            format!("Вид работ изменен на «{new_name}»")
        }
        "DURATION" => {
            let secs = new_raw.parse::<i64>().unwrap_or(0);
            format!("Длительность работы: {}", format_duration_hhmm(secs))
        }
        "FILE" => {
            if !new_raw.is_empty() {
                format!("Прикреплен файл: {new_raw}")
            } else if !old_raw.is_empty() {
                format!("Удален файл: {old_raw}")
            } else {
                "Изменены файлы заявки".to_string()
            }
        }
        "TEXT" => {
            let field_upper = item
                .changed_field
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            let field_label = match field_upper.as_str() {
                "SUMMARY" => "Тема",
                "DESCRIPTION" => "Описание",
                "RESULT" => "Отчет о решении",
                "DEADLINE" => "Срок исполнения",
                "FIELD1" => "Доп. поле 1",
                "FIELD2" => "Доп. поле 2",
                "FIELD3" => "Доп. поле 3",
                "FIELD4" => "Доп. поле 4",
                "FIELD5" => "Доп. поле 5",
                other if !other.is_empty() => other,
                _ => "Поле",
            };
            if new_raw.is_empty() {
                format!("Очищено поле «{field_label}»")
            } else {
                let preview: String = new_raw.chars().take(120).collect();
                let ellipsis = if new_raw.chars().count() > 120 { "…" } else { "" };
                format!("Изменено поле «{field_label}»: {preview}{ellipsis}")
            }
        }
        other => {
            if !new_raw.is_empty() {
                format!("{other}: {new_raw}")
            } else {
                format!("Событие заявки ({other})")
            }
        }
    }
}
