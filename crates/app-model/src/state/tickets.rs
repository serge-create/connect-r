use connect_core::{status_is_closed, TicketDetail, TicketHistoryItem, TicketSummary};

use crate::format::{
    avatar_letter, color_index_for_name, date_group_key, format_chat_list_time,
    format_date_separator, format_message_time, parse_timestamp_local,
};
use crate::system_msg::{EntityNames, TicketMessageRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeTicketsFilter {
    #[default]
    All,
    My,
    Work,
}

/// Original `HomeTicketsFragment.shouldMarkUnread`:
/// - `subscription_type == "full"` -> `unread_count > 0 || has_important_events`
/// - `"messages"` / `"none"` / `None` -> `has_important_events`
pub fn ticket_is_unread_for_home(t: &TicketSummary) -> bool {
    let sub = t
        .subscription_type
        .as_deref()
        .unwrap_or("none")
        .trim()
        .to_ascii_lowercase();
    match sub.as_str() {
        "full" => t.unread_count > 0 || t.has_important_events,
        "messages" | "none" | "" => t.has_important_events,
        _ => false,
    }
}

/// Checks whether a cached ticket belongs to the current user (used only for pre-sync cache fallback).
pub fn ticket_involves_agent(t: &TicketSummary, own_agent_id: &str) -> bool {
    if own_agent_id.trim().is_empty() {
        return false;
    }
    t.executor_id == own_agent_id
        || t.initiator_id == own_agent_id
        || t.author_id.as_deref() == Some(own_agent_id)
        || t.is_subscribed
}

/// Original `HomeTicketsFragment` filter logic for `GET v1/list/ticket/my/`:
/// 1. Only unfinished (`status_type != FINISHED && != CANCELLED`) or unread-for-home tickets.
/// 2. `TicketType.OPEN` ("Заявки в работе") iff `executor_id == own_agent_id`;
///    otherwise `TicketType.MY` ("Мои заявки"); `ALL` ("Все заявки") shows both.
pub fn ticket_matches_home(
    t: &TicketSummary,
    own_agent_id: &str,
    filter: HomeTicketsFilter,
) -> bool {
    if t.is_closed() && !ticket_is_unread_for_home(t) {
        return false;
    }
    let is_work = !own_agent_id.trim().is_empty() && t.executor_id == own_agent_id;
    match filter {
        HomeTicketsFilter::All => true,
        HomeTicketsFilter::Work => is_work,
        HomeTicketsFilter::My => !is_work,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketCardVm {
    pub ticket_id: String,
    pub number: String,
    pub kind: String,
    pub author: String,
    pub title: String,
    pub deadline: String,
    pub overdue: bool,
    pub status: String,
    pub status_kind: i32,
    pub executor_letter: String,
    pub executor_color: i32,
}

pub(crate) fn format_ticket_deadline(raw: Option<&str>) -> (String, bool) {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (String::new(), false);
    };
    if let Some(dt) = parse_timestamp_local(s) {
        let overdue = dt < chrono::Local::now();
        return (dt.format("%d.%m.%Y %H:%M").to_string(), overdue);
    }
    (s.to_string(), false)
}

fn ticket_status_kind_from(status_type: &str, overdue: bool) -> i32 {
    if status_is_closed(status_type) {
        return 3;
    }
    if overdue {
        return 2;
    }
    match status_type.to_lowercase().as_str() {
        "new" | "open" | "registered" => 0,
        "in_progress" | "work" | "assigned" => 1,
        _ => 1,
    }
}

pub fn build_ticket_card_vm(
    tref: &TicketMessageRef,
    detail: Option<&TicketDetail>,
    summary: Option<&TicketSummary>,
    names: &EntityNames,
) -> TicketCardVm {
    if let Some(d) = detail {
        let t = &d.summary;
        let (deadline, raw_overdue) = format_ticket_deadline(t.deadline.as_deref());
        let overdue = raw_overdue && !status_is_closed(&t.status_type);
        let num = t
            .number
            .split_once('-')
            .map(|(_, rest)| rest.trim())
            .unwrap_or(t.number.trim());
        let author = if !t.counterpart_name.trim().is_empty() && !t.initiator_name.trim().is_empty()
        {
            format!("{} · {}", t.initiator_name.trim(), t.counterpart_name.trim())
        } else if !t.initiator_name.trim().is_empty() {
            t.initiator_name.trim().to_string()
        } else {
            t.counterpart_name.trim().to_string()
        };
        let exec = t.executor_name.trim();
        return TicketCardVm {
            ticket_id: t.id.clone(),
            number: if num.is_empty() {
                "Заявка".to_string()
            } else {
                format!("№ {num}")
            },
            kind: if t.kind_name.trim().is_empty() {
                "Заявка".to_string()
            } else {
                t.kind_name.trim().to_string()
            },
            author,
            title: t.summary.trim().to_string(),
            deadline,
            overdue,
            status: t.status_name.trim().to_string(),
            status_kind: ticket_status_kind_from(&t.status_type, overdue),
            executor_letter: avatar_letter(exec),
            executor_color: color_index_for_name(exec),
        };
    }

    if let Some(t) = summary {
        let (deadline, raw_overdue) = format_ticket_deadline(t.deadline.as_deref());
        let overdue = raw_overdue && !status_is_closed(&t.status_type);
        let num = t
            .number
            .split_once('-')
            .map(|(_, rest)| rest.trim())
            .unwrap_or(t.number.trim());
        let author = if !t.counterpart_name.trim().is_empty() && !t.initiator_name.trim().is_empty()
        {
            format!("{} · {}", t.initiator_name.trim(), t.counterpart_name.trim())
        } else if !t.initiator_name.trim().is_empty() {
            t.initiator_name.trim().to_string()
        } else {
            t.counterpart_name.trim().to_string()
        };
        let exec = t.executor_name.trim();
        return TicketCardVm {
            ticket_id: t.id.clone(),
            number: if num.is_empty() {
                "Заявка".to_string()
            } else {
                format!("№ {num}")
            },
            kind: if t.kind_name.trim().is_empty() {
                "Заявка".to_string()
            } else {
                t.kind_name.trim().to_string()
            },
            author,
            title: t.summary.trim().to_string(),
            deadline,
            overdue,
            status: t.status_name.trim().to_string(),
            status_kind: ticket_status_kind_from(&t.status_type, overdue),
            executor_letter: avatar_letter(exec),
            executor_color: color_index_for_name(exec),
        };
    }

    let author = names.resolve_agent(&tref.initiator_id, "");
    let title = if tref.number.is_empty() {
        format!("Заявка {}", tref.event_kind.verb_ru())
    } else {
        format!("Заявка № {} {}", tref.number, tref.event_kind.verb_ru())
    };
    TicketCardVm {
        ticket_id: tref.ticket_id.clone(),
        number: if tref.number.is_empty() {
            "Заявка".to_string()
        } else {
            format!("№ {}", tref.number)
        },
        kind: "Заявка".to_string(),
        author: author.clone(),
        title,
        deadline: String::new(),
        overdue: false,
        status: tref.event_kind.status_label_ru().to_string(),
        status_kind: tref.event_kind.status_kind(),
        executor_letter: avatar_letter(&author),
        executor_color: color_index_for_name(&author),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TicketStatusPreset {
    Open,
    Closed,
    #[default]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketFilterQuery {
    pub search: String,
    pub status_preset: TicketStatusPreset,
    pub status_id: Option<String>,
    pub priority: Option<String>,
    pub channel_id: Option<String>,
    pub kind_id: Option<String>,
    pub type_id: Option<String>,
    pub executor_id: Option<String>,
    pub is_subscribed: Option<bool>,
    pub sort_by_update: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketOptionVm {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketSystemOptionsVm {
    pub statuses: Vec<TicketOptionVm>,
    pub kinds: Vec<TicketOptionVm>,
    pub types: Vec<TicketOptionVm>,
    pub channels: Vec<TicketOptionVm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketFileVm {
    pub id: String,
    pub name: String,
    pub size_label: String,
    pub downloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketSummaryVm {
    pub id: String,
    pub number: String,
    pub title: String,
    pub kind_label: String,
    pub type_label: String,
    pub channel_label: String,
    pub client_name: String,
    pub client_company: String,
    pub executor_name: String,
    pub status_label: String,
    pub status_color_kind: i32, // 0 blue/new, 1 orange/warn, 2 green/work, 3 red/reject, 4 grey/closed
    pub priority_label: String,
    pub priority_kind: i32, // 0 low, 1 normal, 2 high
    pub created_label: String,
    pub deadline_label: String,
    pub deadline_overdue: bool,
    pub updated_label: String,
    pub duration_hhmm: String,
    pub is_subscribed: bool,
    pub subscription_label: String,
    pub unread_count: i32,
    pub is_closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketMessageVm {
    pub id: String,
    pub message_id: String,
    pub is_date_separator: bool,
    pub date_label: String,
    pub author_name: String,
    pub text: String,
    pub time_label: String,
    pub is_system: bool,
    pub is_outgoing: bool,
    pub is_edited: bool,
    pub is_deleted: bool,
    pub can_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDetailVm {
    pub summary: TicketSummaryVm,
    pub transaction_id: String,
    pub support_line_id: String,
    pub line_name: String,
    pub author_name: String,
    pub status_id: String,
    pub executor_id: String,
    pub executor_name: String,
    pub priority_code: String,
    pub kind_id: String,
    pub kind_label: String,
    pub type_id: String,
    pub type_label: String,
    pub channel_id: String,
    pub channel_label: String,
    pub description: String,
    pub result: String,
    pub deadline_raw: String,
    pub deadline_label: String,
    pub duration_hhmm: String,
    pub is_subscribed: bool,
    pub subscription_type: String,
    pub subscription_label: String,
    pub files: Vec<TicketFileVm>,
    pub messages: Vec<TicketMessageVm>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketCreateDefaultsVm {
    pub lines: Vec<TicketOptionVm>,
    pub line_id: String,
    pub line_name: String,
    pub initiator_id: String,
    pub initiator_name: String,
    pub executor_id: String,
    pub executor_name: String,
    pub channel_id: String,
    pub channel_name: String,
    pub status_id: String,
    pub status_name: String,
    pub priority_code: String,
    pub priority_label: String,
    pub summary: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketCreateDraft {
    pub line_id: String,
    pub initiator_id: String,
    pub executor_id: String,
    pub kind_id: String,
    pub type_id: String,
    pub channel_id: String,
    pub status_id: String,
    pub priority: String,
    pub summary: String,
    pub description: String,
    pub result: String,
    pub duration_hhmm: String,
    pub deadline: String,
}

impl TicketCreateDraft {
    pub fn validate_and_build(
        &self,
        sys: &connect_core::TicketSystemData,
    ) -> Result<connect_core::CreateTicketRequest, String> {
        let line_id = self.line_id.trim();
        if line_id.is_empty() {
            return Err("Заполните обязательное поле «Линия».".to_string());
        }
        let initiator_id = self.initiator_id.trim();
        if initiator_id.is_empty() {
            return Err("Заполните обязательное поле «Заказчик».".to_string());
        }
        let executor_id = self.executor_id.trim();
        if executor_id.is_empty() {
            return Err("Заполните обязательное поле «Исполнитель».".to_string());
        }
        let kind_id = self.kind_id.trim();
        if kind_id.is_empty() {
            return Err("Заполните обязательное поле «Услуга».".to_string());
        }
        let type_id = self.type_id.trim();
        if type_id.is_empty() {
            return Err("Заполните обязательное поле «Вид работ».".to_string());
        }
        let channel_id = self.channel_id.trim();
        if channel_id.is_empty() {
            return Err("Заполните обязательное поле «Канал».".to_string());
        }

        let Some(kind) = sys.kind_by_id(kind_id) else {
            return Err("Выбранная «Услуга» не найдена в справочнике.".to_string());
        };
        if !kind.lines.iter().any(|l| l == line_id) {
            return Err("Выбранная «Услуга» недоступна для текущей линии.".to_string());
        }
        if !kind.types.iter().any(|t| t == type_id) {
            return Err("Выбранный «Вид работ» недоступен для выбранной «Услуги».".to_string());
        }

        let duration = validate_duration_hhmm(&self.duration_hhmm)?;
        let deadline = parse_deadline_input_to_api(&self.deadline)?;

        let status_id = if !self.status_id.trim().is_empty() {
            self.status_id.trim().to_string()
        } else {
            default_new_status(sys)
                .map(|s| s.id.clone())
                .unwrap_or_default()
        };
        if status_id.is_empty() {
            return Err("Не удалось определить начальный статус заявки.".to_string());
        }

        let priority = match self.priority.trim().to_ascii_uppercase().as_str() {
            "LOW" => "LOW".to_string(),
            "HIGH" => "HIGH".to_string(),
            _ => "STANDARD".to_string(),
        };

        let summary_trimmed = self.summary.trim();
        let desc_trimmed = self.description.trim();
        let res_trimmed = self.result.trim();

        Ok(connect_core::CreateTicketRequest {
            id: uuid::Uuid::new_v4().to_string(),
            channel_id: channel_id.to_string(),
            status_id,
            kind_id: kind_id.to_string(),
            type_id: type_id.to_string(),
            line_id: line_id.to_string(),
            initiator_id: initiator_id.to_string(),
            executor_id: executor_id.to_string(),
            summary: if summary_trimmed.is_empty() {
                None
            } else {
                Some(summary_trimmed.to_string())
            },
            duration,
            description: if desc_trimmed.is_empty() {
                None
            } else {
                Some(desc_trimmed.to_string())
            },
            result: if res_trimmed.is_empty() {
                None
            } else {
                Some(res_trimmed.to_string())
            },
            priority,
            deadline,
            additional_fields: None,
        })
    }
}

fn ticket_status_type_rank(status_type: &str) -> u8 {
    match status_type.trim().to_ascii_uppercase().as_str() {
        "NEW" => 0,
        "WORK" | "IN_WORK" => 1,
        "SUSPENDED" | "WAIT" => 2,
        "VALIDATION" => 3,
        "CONFIRMED" => 4,
        "REJECTED" => 5,
        "FINISHED" => 6,
        "CANCELLED" | "CANCELED" => 7,
        _ => 8,
    }
}

pub fn default_new_status(
    sys: &connect_core::TicketSystemData,
) -> Option<&connect_core::TicketStatus> {
    if let Some(zero) = sys.statuses.iter().find(|s| s.id.trim() == ZERO_UUID) {
        let mut initial_candidates: Vec<&connect_core::TicketStatus> = zero
            .next_statuses
            .iter()
            .filter_map(|id| sys.status_by_id(id))
            .filter(|s| !s.is_deleted && s.id.trim() != ZERO_UUID)
            .collect();
        initial_candidates.sort_by(|a, b| {
            ticket_status_type_rank(&a.status_type)
                .cmp(&ticket_status_type_rank(&b.status_type))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        if let Some(first) = initial_candidates.into_iter().next() {
            return Some(first);
        }
    }
    sys.statuses
        .iter()
        .find(|s| {
            !s.is_deleted
                && s.id.trim() != ZERO_UUID
                && s.status_type.eq_ignore_ascii_case("NEW")
        })
        .or_else(|| {
            sys.statuses.iter().find(|s| {
                !s.is_deleted && s.id.trim() != ZERO_UUID && s.name.eq_ignore_ascii_case("Новая")
            })
        })
        .or_else(|| {
            sys.statuses
                .iter()
                .find(|s| !s.is_deleted && s.id.trim() != ZERO_UUID)
        })
}

pub fn default_connect_channel(
    sys: &connect_core::TicketSystemData,
) -> Option<&connect_core::TicketChannel> {
    sys.channels
        .iter()
        .find(|c| !c.is_deleted && c.is_default)
        .or_else(|| {
            sys.channels
                .iter()
                .find(|c| !c.is_deleted && c.channel_type.eq_ignore_ascii_case("CONNECT"))
        })
        .or_else(|| {
            sys.channels
                .iter()
                .find(|c| !c.is_deleted && c.name.contains("1С-Коннект"))
        })
        .or_else(|| sys.channels.iter().find(|c| !c.is_deleted))
}

pub fn ticket_kinds_for_line(
    sys: &connect_core::TicketSystemData,
    line_id: &str,
) -> Vec<TicketOptionVm> {
    let lid = line_id.trim();
    if lid.is_empty() {
        return Vec::new();
    }
    sys.kinds
        .iter()
        .filter(|k| !k.is_deleted && k.lines.iter().any(|l| l == lid))
        .map(|k| TicketOptionVm {
            id: k.id.clone(),
            label: k.name.clone(),
        })
        .collect()
}

pub fn ticket_types_for_kind(
    sys: &connect_core::TicketSystemData,
    kind_id: &str,
) -> Vec<TicketOptionVm> {
    let kid = kind_id.trim();
    if kid.is_empty() {
        return Vec::new();
    }
    let Some(kind) = sys.kind_by_id(kid) else {
        return Vec::new();
    };
    if kind.types.is_empty() {
        return Vec::new();
    }
    sys.types
        .iter()
        .filter(|t| !t.is_deleted && kind.types.iter().any(|id| id == &t.id))
        .map(|t| TicketOptionVm {
            id: t.id.clone(),
            label: t.name.clone(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TicketEditDraft {
    pub summary: String,
    pub description: String,
    pub result: String,
    pub status_id: String,
    pub executor_id: String,
    pub priority: String,
    pub kind_id: String,
    pub type_id: String,
    pub channel_id: String,
    pub deadline: String,
    pub duration_hhmm: String,
}

impl TicketEditDraft {
    pub fn build_patch_request(
        &self,
        orig: &TicketSummary,
    ) -> Result<Option<connect_core::EditTicketRequest>, String> {
        let parsed_duration = validate_duration_hhmm(&self.duration_hhmm)?;
        let mut req = connect_core::EditTicketRequest {
            id: orig.id.clone(),
            transaction_id: orig.transaction_id.clone(),
            ..Default::default()
        };
        let mut changed = false;

        if !self.status_id.trim().is_empty() && self.status_id != orig.status_id {
            req.status_id = Some(self.status_id.clone());
            changed = true;
        }
        if !self.executor_id.trim().is_empty() && self.executor_id != orig.executor_id {
            req.executor_id = Some(self.executor_id.clone());
            changed = true;
        }
        if !self.priority.trim().is_empty() && !self.priority.eq_ignore_ascii_case(&orig.priority) {
            req.priority = Some(self.priority.trim().to_ascii_uppercase());
            changed = true;
        }
        if !self.kind_id.trim().is_empty() && self.kind_id != orig.kind_id {
            req.kind_id = Some(self.kind_id.clone());
            changed = true;
        }
        if !self.type_id.trim().is_empty() && self.type_id != orig.type_id {
            req.type_id = Some(self.type_id.clone());
            changed = true;
        }
        if !self.channel_id.trim().is_empty() && self.channel_id != orig.channel_id {
            req.channel_id = Some(self.channel_id.clone());
            changed = true;
        }
        if self.summary != orig.summary {
            req.summary = Some(self.summary.clone());
            changed = true;
        }
        if self.description != orig.description {
            req.description = Some(self.description.clone());
            changed = true;
        }
        let orig_result = orig.result.as_deref().unwrap_or("");
        if self.result != orig_result {
            req.result = Some(self.result.clone());
            changed = true;
        }
        let orig_deadline = orig.deadline.as_deref().unwrap_or("").trim();
        let (orig_deadline_display, _) = format_ticket_deadline(orig.deadline.as_deref());
        let new_deadline_input = self.deadline.trim();
        if new_deadline_input != orig_deadline && new_deadline_input != orig_deadline_display {
            let parsed = parse_deadline_input_to_api(new_deadline_input)?;
            req.deadline = Some(parsed.unwrap_or_default());
            changed = true;
        }
        if parsed_duration != orig.duration {
            req.duration = Some(parsed_duration);
            changed = true;
        }
        Ok(if changed { Some(req) } else { None })
    }
}

/// Parses a user-entered deadline (`DD.MM.YYYY HH:MM`, `DD.MM.YYYY`, `DD.MM.YYYY HH:MM±HH:MM`, or RFC3339)
/// into the original 1C-Connect server format `dd.MM.yyyy HH:mm±HH:MM` (e.g. `31.12.2026 18:00+03:00`).
pub fn parse_deadline_input_to_api(input: &str) -> Result<Option<String>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    for fmt in ["%d.%m.%Y %H:%M%#z", "%d.%m.%Y %H:%M:%S%#z"] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(trimmed, fmt) {
            return Ok(Some(dt.format("%d.%m.%Y %H:%M%:z").to_string()));
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return Ok(Some(
            dt.with_timezone(&chrono::Local)
                .format("%d.%m.%Y %H:%M%:z")
                .to_string(),
        ));
    }
    use chrono::TimeZone;
    for fmt in ["%d.%m.%Y %H:%M", "%d.%m.%Y %H:%M:%S"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, fmt) {
            let local_dt = chrono::Local
                .from_local_datetime(&naive)
                .earliest()
                .ok_or_else(|| "Недопустимая локальная дата/время".to_string())?;
            return Ok(Some(local_dt.format("%d.%m.%Y %H:%M%:z").to_string()));
        }
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(trimmed, "%d.%m.%Y") {
        let naive = d.and_hms_opt(0, 0, 0).unwrap();
        let local_dt = chrono::Local
            .from_local_datetime(&naive)
            .earliest()
            .ok_or_else(|| "Недопустимая локальная дата".to_string())?;
        return Ok(Some(local_dt.format("%d.%m.%Y %H:%M%:z").to_string()));
    }
    Err("Неверный формат срока (ожидается ДД.ММ.ГГГГ ЧЧ:ММ, например 31.12.2026 18:00)".to_string())
}

pub const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";

pub fn valid_ticket_status_ids(ids: Vec<String>) -> Vec<String> {
    ids.into_iter()
        .filter(|id| {
            let t = id.trim();
            !t.is_empty() && t != ZERO_UUID
        })
        .collect()
}

pub fn build_ticket_system_options_vm(sys: &connect_core::TicketSystemData) -> TicketSystemOptionsVm {
    TicketSystemOptionsVm {
        statuses: sys
            .statuses
            .iter()
            .filter(|s| !s.is_deleted && s.id.trim() != ZERO_UUID && !s.name.trim().is_empty())
            .map(|s| TicketOptionVm {
                id: s.id.clone(),
                label: s.name.clone(),
            })
            .collect(),
        kinds: sys
            .kinds
            .iter()
            .filter(|k| !k.is_deleted)
            .map(|k| TicketOptionVm {
                id: k.id.clone(),
                label: k.name.clone(),
            })
            .collect(),
        types: sys
            .types
            .iter()
            .filter(|t| !t.is_deleted)
            .map(|t| TicketOptionVm {
                id: t.id.clone(),
                label: t.name.clone(),
            })
            .collect(),
        channels: sys
            .channels
            .iter()
            .filter(|c| !c.is_deleted)
            .map(|c| TicketOptionVm {
                id: c.id.clone(),
                label: c.name.clone(),
            })
            .collect(),
    }
}

pub fn build_ticket_summary_vm(
    t: &TicketSummary,
    sys: &connect_core::TicketSystemData,
) -> TicketSummaryVm {
    let status_def = sys.status_by_id(&t.status_id);
    let effective_status_type = if !t.status_type.trim().is_empty() {
        t.status_type.as_str()
    } else {
        status_def.map(|s| s.status_type.as_str()).unwrap_or("")
    };
    let status_label = if !t.status_name.trim().is_empty() {
        t.status_name.clone()
    } else {
        status_def
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Без статуса".to_string())
    };
    let kind_label = if !t.kind_name.trim().is_empty() {
        t.kind_name.clone()
    } else {
        sys.kind_by_id(&t.kind_id)
            .map(|k| k.name.clone())
            .unwrap_or_default()
    };
    let type_label = if !t.type_name.trim().is_empty() {
        t.type_name.clone()
    } else {
        sys.type_by_id(&t.type_id)
            .map(|ty| ty.name.clone())
            .unwrap_or_default()
    };
    let channel_label = if !t.channel_name.trim().is_empty() {
        t.channel_name.clone()
    } else {
        sys.channel_by_id(&t.channel_id)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    };

    let is_closed = connect_core::status_is_closed(effective_status_type);
    let status_lower = effective_status_type.to_lowercase();
    let status_color_kind = if is_closed {
        4
    } else if status_lower.contains("new") {
        0
    } else if status_lower.contains("valid")
        || status_lower.contains("suspend")
        || status_lower.contains("wait")
    {
        1
    } else if status_lower.contains("reject") {
        3
    } else {
        2
    };
    let priority_kind = match t.priority.trim().to_ascii_uppercase().as_str() {
        "HIGH" => 2,
        "LOW" => 0,
        _ => 1,
    };
    let (deadline_label, raw_overdue) = format_ticket_deadline(t.deadline.as_deref());
    let deadline_overdue = raw_overdue && !is_closed;

    let created_label = parse_timestamp_local(&t.creation_time)
        .map(|dt| dt.format("%d.%m.%Y").to_string())
        .unwrap_or_else(|| format_chat_list_time(Some(&t.creation_time)));

    let short_number = if t.number.trim().is_empty() {
        t.id.chars().take(6).collect()
    } else {
        let raw = t.number.trim().trim_start_matches('№').trim();
        let tail = raw.rsplit_once('-').map(|(_, r)| r).unwrap_or(raw).trim();
        let trimmed = tail.trim_start_matches('0');
        let digits = if trimmed.is_empty() { tail } else { trimmed };
        format!("№ {digits}")
    };

    let clean_title: String = t
        .summary
        .replace('\u{FFFC}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let initiator = t.initiator_name.trim();
    let counterpart = t.counterpart_name.trim();
    let (client_name, client_company) = if !initiator.is_empty() {
        let comp = if counterpart.eq_ignore_ascii_case(initiator) {
            String::new()
        } else {
            counterpart.to_string()
        };
        (initiator.to_string(), comp)
    } else {
        (counterpart.to_string(), String::new())
    };

    let updated_raw = t.effective_update_time();
    let updated_label = parse_timestamp_local(updated_raw)
        .map(|dt| {
            let today = chrono::Local::now().date_naive();
            if dt.date_naive() == today {
                dt.format("%H:%M").to_string()
            } else {
                dt.format("%d.%m.%Y").to_string()
            }
        })
        .unwrap_or_else(|| format_chat_list_time(Some(updated_raw)));

    TicketSummaryVm {
        id: t.id.clone(),
        number: short_number,
        title: if clean_title.is_empty() {
            "Без темы".to_string()
        } else {
            clean_title
        },
        kind_label,
        type_label,
        channel_label,
        client_name,
        client_company,
        executor_name: t.executor_name.clone(),
        status_label,
        status_color_kind,
        priority_label: connect_core::priority_label_ru(&t.priority).to_string(),
        priority_kind,
        created_label,
        deadline_label,
        deadline_overdue,
        updated_label,
        duration_hhmm: connect_core::format_duration_hhmm(t.duration),
        is_subscribed: t.is_subscribed,
        subscription_label: connect_core::subscription_label_ru(
            t.is_subscribed,
            t.subscription_type.as_deref(),
        )
        .to_string(),
        unread_count: t.unread_count,
        is_closed,
    }
}

pub fn build_ticket_detail_vm(
    detail: &TicketDetail,
    own_agent_id: &str,
    sys: &connect_core::TicketSystemData,
    entity_names: &EntityNames,
) -> TicketDetailVm {
    let summary = build_ticket_summary_vm(&detail.summary, sys);
    let line_name = entity_names
        .lines
        .get(&detail.summary.support_line_id)
        .cloned()
        .unwrap_or_default();
    let mut messages = Vec::with_capacity(detail.history.len() + 4);
    let mut last_date = String::new();
    for h in &detail.history {
        let day = date_group_key(&h.change_time);
        if !day.is_empty() && day != last_date {
            last_date = day.clone();
            messages.push(TicketMessageVm {
                id: format!("date:{day}"),
                message_id: String::new(),
                is_date_separator: true,
                date_label: format_date_separator(&h.change_time),
                author_name: String::new(),
                text: String::new(),
                time_label: String::new(),
                is_system: false,
                is_outgoing: false,
                is_edited: false,
                is_deleted: false,
                can_edit: false,
            });
        }
        messages.push(ticket_history_to_vm(h, own_agent_id, sys, entity_names));
    }
    let files = detail
        .files
        .iter()
        .map(|f| TicketFileVm {
            id: f.id.clone(),
            name: f.name.clone(),
            size_label: crate::format::format_file_size_ru(Some(f.size)),
            downloaded: f
                .local_path
                .as_deref()
                .map(|p| std::path::Path::new(p).exists())
                .unwrap_or(false),
        })
        .collect();
    let deadline_raw = detail.summary.deadline.clone().unwrap_or_default();
    let deadline_edit = if !summary.deadline_label.is_empty() {
        summary.deadline_label.clone()
    } else {
        deadline_raw.clone()
    };
    TicketDetailVm {
        kind_label: summary.kind_label.clone(),
        type_label: summary.type_label.clone(),
        channel_label: summary.channel_label.clone(),
        duration_hhmm: summary.duration_hhmm.clone(),
        summary,
        transaction_id: detail.summary.transaction_id.clone(),
        support_line_id: detail.summary.support_line_id.clone(),
        line_name,
        author_name: detail.summary.author_name.clone().unwrap_or_default(),
        status_id: detail.summary.status_id.clone(),
        executor_id: detail.summary.executor_id.clone(),
        executor_name: detail.summary.executor_name.clone(),
        priority_code: detail.summary.priority.trim().to_ascii_uppercase(),
        kind_id: detail.summary.kind_id.clone(),
        type_id: detail.summary.type_id.clone(),
        channel_id: detail.summary.channel_id.clone(),
        description: detail.summary.description.clone(),
        result: detail.summary.result.clone().unwrap_or_default(),
        deadline_raw,
        deadline_label: deadline_edit,
        is_subscribed: detail.summary.is_subscribed,
        subscription_type: detail.summary.subscription_type.clone().unwrap_or_else(|| {
            if detail.summary.is_subscribed {
                "full".to_string()
            } else {
                "none".to_string()
            }
        }),
        subscription_label: connect_core::subscription_label_ru(
            detail.summary.is_subscribed,
            detail.summary.subscription_type.as_deref(),
        )
        .to_string(),
        files,
        messages,
    }
}

pub fn validate_duration_hhmm(input: &str) -> Result<i64, String> {
    connect_core::parse_duration_hhmm(input)
        .ok_or_else(|| "Неверный формат длительности (ожидается ЧЧ:ММ, например 01:30)".to_string())
}

fn ticket_history_to_vm(
    h: &TicketHistoryItem,
    own_agent_id: &str,
    sys: &connect_core::TicketSystemData,
    entity_names: &EntityNames,
) -> TicketMessageVm {
    let text = if h.is_deleted {
        "Сообщение удалено".to_string()
    } else if h.is_message() {
        h.new_value.clone().unwrap_or_default()
    } else {
        let raw = connect_core::format_ticket_history_event_ru(h, sys, &|id| {
            entity_names
                .agents
                .get(id)
                .or_else(|| entity_names.lines.get(id))
                .cloned()
                .unwrap_or_else(|| id.to_string())
        });
        humanize_ticket_service_text(&raw)
    };
    let is_outgoing = h.is_outgoing || h.author_id == own_agent_id;
    let message_id = h.message_id.clone().unwrap_or_default();
    let can_edit = h.is_message() && is_outgoing && !h.is_deleted && !message_id.is_empty();
    TicketMessageVm {
        id: h.entry_key.clone(),
        message_id,
        is_date_separator: false,
        date_label: String::new(),
        author_name: h.author_name.clone(),
        text,
        time_label: format_message_time(&h.change_time),
        is_system: !h.is_message(),
        is_outgoing,
        is_edited: h.is_edited,
        is_deleted: h.is_deleted,
        can_edit,
    }
}

/// Ensures raw service prefixes like `CHANGE:`, `STAGE:`, `STATUS:`, `ASSIGN:`, `PRIORITY:`
/// never leak to users in the ticket history feed.
pub fn humanize_ticket_service_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("CHANGE:") {
        let body = rest.trim();
        if body.is_empty() {
            return "Заявка изменена".to_string();
        }
        return format!("Изменение: {body}");
    }
    if let Some(rest) = trimmed.strip_prefix("STAGE:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Изменён статус заявки".to_string()
        } else {
            format!("Статус: {body}")
        };
    }
    if let Some(rest) = trimmed.strip_prefix("STATUS:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Изменён статус заявки".to_string()
        } else {
            format!("Статус: {body}")
        };
    }
    if let Some(rest) = trimmed.strip_prefix("ASSIGN:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Изменён исполнитель".to_string()
        } else {
            format!("Назначен исполнитель: {body}")
        };
    }
    if let Some(rest) = trimmed.strip_prefix("PRIORITY:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Изменён приоритет".to_string()
        } else {
            format!("Приоритет: {body}")
        };
    }
    if let Some(rest) = trimmed.strip_prefix("CREATE:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Заявка создана".to_string()
        } else {
            format!("Заявка создана: {body}")
        };
    }
    if let Some(rest) = trimmed.strip_prefix("CLOSE:") {
        let body = rest.trim();
        return if body.is_empty() {
            "Заявка завершена".to_string()
        } else {
            format!("Заявка завершена: {body}")
        };
    }
    trimmed.to_string()
}
