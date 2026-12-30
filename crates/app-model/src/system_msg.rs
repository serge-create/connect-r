use std::collections::HashMap;

use connect_core::ChatKind;

use crate::format::format_duration_call_ru;

const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";
const PLACEHOLDER_SYSTEM: &str = "[Системное сообщение]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketEventKind {
    Created,   // 121
    Changed,   // 122
    Completed, // 123
    Canceled,  // 124
}

impl TicketEventKind {
    pub fn from_msg_type(msg_type: i32) -> Option<Self> {
        match msg_type {
            121 => Some(Self::Created),
            122 => Some(Self::Changed),
            123 => Some(Self::Completed),
            124 => Some(Self::Canceled),
            _ => None,
        }
    }

    pub fn verb_ru(self) -> &'static str {
        match self {
            Self::Created => "создана",
            Self::Changed => "изменена",
            Self::Completed => "завершена",
            Self::Canceled => "отменена",
        }
    }

    pub fn status_label_ru(self) -> &'static str {
        match self {
            Self::Created => "Создана",
            Self::Changed => "Изменена",
            Self::Completed => "Завершена",
            Self::Canceled => "Отменена",
        }
    }

    pub fn status_kind(self) -> i32 {
        match self {
            Self::Created => 0,
            Self::Changed => 1,
            Self::Completed | Self::Canceled => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketMessageRef {
    pub ticket_id: String,
    pub number: String,
    pub owner_id: String,
    pub initiator_id: String,
    pub event_kind: TicketEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedSystemMessage {
    pub feed_text: String,
    pub list_preview: String,
    pub ticket_ref: Option<TicketMessageRef>,
    pub is_system_pill: bool,
    pub hide_in_feed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct EntityNames {
    pub agents: HashMap<String, String>,
    pub lines: HashMap<String, String>,
    pub companies: HashMap<String, String>,
}

impl EntityNames {
    pub fn resolve_agent(&self, id: &str, fallback: &str) -> String {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return fallback.to_string();
        }
        if trimmed == ZERO_UUID {
            return if fallback.is_empty() {
                "Администратор компании".to_string()
            } else {
                fallback.to_string()
            };
        }
        self.agents
            .get(trimmed)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn resolve_line(&self, id: &str, fallback: &str) -> String {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return fallback.to_string();
        }
        self.lines
            .get(trimmed)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn resolve_company(&self, id: &str, fallback: &str) -> String {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return fallback.to_string();
        }
        self.companies
            .get(trimmed)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }
}

pub fn is_plain_text_or_file(msg_type: i32) -> bool {
    matches!(msg_type, 1 | 70)
}

pub fn is_ticket_msg_type(msg_type: i32) -> bool {
    matches!(msg_type, 121..=124)
}

pub fn is_system_pill_type(msg_type: i32) -> bool {
    matches!(
        msg_type,
        2 | 3 | 16 | 20..=38 | 40..=44 | 50..=62 | 80..=93 | 100..=104 | 110..=119
    )
}

pub fn is_bot_msg_type(msg_type: i32) -> bool {
    msg_type == 4
}

pub fn needs_raw_xml_enrichment(msg_type: i32, text: &str) -> bool {
    !is_plain_text_or_file(msg_type)
        || text.trim() == PLACEHOLDER_SYSTEM
        || text.contains("<buhphone")
}

struct ParsedBuhphoneXml {
    fields: HashMap<String, String>,
    added_members: Vec<String>,
    removed_members: Vec<String>,
    keyboard_buttons: Vec<String>,
}

impl ParsedBuhphoneXml {
    fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn get_raw(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    fn get_i32(&self, key: &str) -> i32 {
        self.get(key)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0)
    }
}

fn parse_buhphone_xml(raw: &str) -> Option<ParsedBuhphoneXml> {
    let start = raw.find("<buhphone")?;
    let end_rel = raw[start..].find("</buhphone>")?;
    let end = start + end_rel + "</buhphone>".len();
    let fragment = &raw[start..end];
    let doc = roxmltree::Document::parse(fragment).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("buhphone") {
        return None;
    }

    let mut fields = HashMap::new();
    let mut added_members = Vec::new();
    let mut removed_members = Vec::new();
    let mut keyboard_buttons = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        let name = child.tag_name().name();
        match name {
            "addname" => {
                for m in child.children().filter(|n| n.is_element() && n.has_tag_name("member")) {
                    if let Some(t) = m.text().map(str::trim).filter(|s| !s.is_empty()) {
                        added_members.push(t.to_string());
                    }
                }
            }
            "deletename" => {
                for m in child.children().filter(|n| n.is_element() && n.has_tag_name("member")) {
                    if let Some(t) = m.text().map(str::trim).filter(|s| !s.is_empty()) {
                        removed_members.push(t.to_string());
                    }
                }
            }
            "keyboard" => {
                for row in child.children().filter(|n| n.is_element() && n.has_tag_name("row")) {
                    for btn in row.children().filter(|n| n.is_element() && n.has_tag_name("button")) {
                        let mut id = None;
                        let mut text = None;
                        for bchild in btn.children().filter(|n| n.is_element()) {
                            match bchild.tag_name().name() {
                                "id" => id = bchild.text().map(str::trim).filter(|s| !s.is_empty()),
                                "text" => {
                                    text = bchild.text().map(str::trim).filter(|s| !s.is_empty())
                                }
                                _ => {}
                            }
                        }
                        if let Some(lbl) = text {
                            if let Some(bid) = id {
                                keyboard_buttons.push(format!("{bid} - {lbl}"));
                            } else {
                                keyboard_buttons.push(lbl.to_string());
                            }
                        }
                    }
                }
            }
            _ => {
                if let Some(t) = child.text() {
                    let val = if name == "citation" || name == "body" || name == "comment" {
                        t.to_string()
                    } else {
                        t.trim().to_string()
                    };
                    if !val.is_empty() {
                        fields.insert(name.to_string(), val);
                    }
                }
            }
        }
    }

    Some(ParsedBuhphoneXml {
        fields,
        added_members,
        removed_members,
        keyboard_buttons,
    })
}

fn is_missing_or_zero(id: Option<&str>) -> bool {
    match id.map(str::trim) {
        None | Some("") | Some(ZERO_UUID) => true,
        Some(_) => false,
    }
}

fn format_ticket_ref(event_kind: TicketEventKind, number: &str) -> String {
    if number.is_empty() {
        format!("Заявка {}", event_kind.verb_ru())
    } else {
        format!("Заявка № {number} {}", event_kind.verb_ru())
    }
}

/// Formats any non-plain 1C-Connect message into human-readable Russian text
/// matching original `ChatMessageModelFabric` / `LastMessageModelFabric` templates.
///
/// Returns `None` for plain text / file messages (`1`, `70`) unless they carry `<buhphone>` XML.
pub fn format_system_message(
    msg_type: i32,
    raw_text: &str,
    author_id: &str,
    chat_kind: ChatKind,
    own_agent_id: &str,
    names: &EntityNames,
) -> Option<FormattedSystemMessage> {
    if is_plain_text_or_file(msg_type) {
        return None;
    }

    let trimmed = raw_text.trim();
    let is_placeholder = trimmed.is_empty() || trimmed == PLACEHOLDER_SYSTEM;
    let xml = parse_buhphone_xml(trimmed);
    let has_xml = xml.is_some();

    // Preserve already-formatted plain Russian strings (e.g. demo fixtures or server-rendered text)
    if !has_xml && !is_placeholder && !is_ticket_msg_type(msg_type) && !is_bot_msg_type(msg_type) {
        return Some(FormattedSystemMessage {
            feed_text: trimmed.to_string(),
            list_preview: trimmed.to_string(),
            ticket_ref: None,
            is_system_pill: is_system_pill_type(msg_type),
            hide_in_feed: matches!(msg_type, 102..=104),
        });
    }

    let is_provided = chat_kind == ChatKind::SupportLineProvided;
    let is_own = !own_agent_id.is_empty() && author_id == own_agent_id;

    let msg = match msg_type {
        // ===== Support Line Treatments (80..=93) =====
        80 => {
            let spec_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or("");
            let spec = names.resolve_agent(spec_id, "");
            let text = if !spec.is_empty() {
                if is_provided {
                    format!("Обращение пользователя направлено к {spec}")
                } else {
                    format!("Обращение направлено к {spec}")
                }
            } else if is_provided {
                "Обращение пользователя".to_string()
            } else {
                "Новое обращение".to_string()
            };
            pill(text)
        }
        81 => {
            let init_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or(author_id);
            let text = if !own_agent_id.is_empty() && init_id == own_agent_id {
                "Вы инициировали обращение".to_string()
            } else {
                let spec = names.resolve_agent(init_id, "");
                if !spec.is_empty() {
                    format!("{spec} инициировал обращение")
                } else {
                    "Специалист инициировал обращение".to_string()
                }
            };
            pill(text)
        }
        82 => {
            let spec_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or(author_id);
            let text = if is_provided && !own_agent_id.is_empty() && spec_id == own_agent_id {
                "Вы завершили работу с пользователем".to_string()
            } else {
                let spec = names.resolve_agent(spec_id, "");
                if !spec.is_empty() {
                    if is_provided {
                        format!("{spec} завершил работу с обращением")
                    } else {
                        format!("{spec} завершил работу с обращением.")
                    }
                } else {
                    "Работа с обращением завершена".to_string()
                }
            };
            pill(text)
        }
        83 => {
            let text = if is_provided {
                "Отсутствуют свободные специалисты. Обращение поставлено в очередь.".to_string()
            } else {
                let user_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or("");
                let user = names.resolve_agent(user_id, "");
                if !user.is_empty() {
                    format!(
                        "{user}! Свободные специалисты отсутствуют, обращение поставлено в очередь, пожалуйста ожидайте."
                    )
                } else {
                    "Свободные специалисты отсутствуют, обращение поставлено в очередь, пожалуйста ожидайте.".to_string()
                }
            };
            pill(text)
        }
        84 => {
            let from_id = xml.as_ref().and_then(|x| x.get("from")).unwrap_or("");
            let to_id = xml.as_ref().and_then(|x| x.get("to")).unwrap_or("");
            let from = names.resolve_agent(from_id, "");
            let to = names.resolve_agent(to_id, "");
            let text = if !from.is_empty() && !to.is_empty() {
                format!("{from} перевел обращение на {to}")
            } else if !to.is_empty() {
                format!("Обращение переведено на {to}")
            } else {
                "Обращение переведено на другого специалиста".to_string()
            };
            pill(text)
        }
        85 => {
            let from_id = xml.as_ref().and_then(|x| x.get("from")).unwrap_or("");
            let to_id = xml.as_ref().and_then(|x| x.get("to"));
            let vendor_id = xml.as_ref().and_then(|x| x.get("vendor")).unwrap_or("");
            let from = names.resolve_agent(from_id, "Специалист");
            let vendor = names.resolve_company(vendor_id, "другую компанию");
            let text = if xml.is_none() {
                "Обращение переведено в другую компанию".to_string()
            } else if is_missing_or_zero(to_id) {
                if is_provided {
                    format!(
                        "{from} перевел обращение в {vendor}, но свободные специалисты отсутствуют. Обращение поставлено в очередь."
                    )
                } else {
                    format!(
                        "{from} перевел обращение в {vendor}. Свободные специалисты отсутствуют, обращение поставлено в очередь, пожалуйста ожидайте."
                    )
                }
            } else {
                let to = names.resolve_agent(to_id.unwrap_or(""), "специалиста");
                format!("{from} перевел обращение в {vendor} на {to}")
            };
            pill(text)
        }
        86 => {
            let spec_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or("");
            let spec = names.resolve_agent(spec_id, "");
            let text = if !spec.is_empty() {
                format!("Появился свободный специалист {spec}")
            } else {
                "Появился свободный специалист".to_string()
            };
            pill(text)
        }
        87 => {
            let text = if is_provided {
                "Пользователь обратился в нерабочее время. Обращение поставлено в очередь"
                    .to_string()
            } else {
                let user_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or("");
                let user = names.resolve_agent(user_id, "");
                if !user.is_empty() {
                    format!(
                        "{user}! Вы обратились в нерабочее время. Обращение поставлено в очередь"
                    )
                } else {
                    "Вы обратились в нерабочее время. Обращение поставлено в очередь".to_string()
                }
            };
            pill(text)
        }
        88 => {
            let spec_id = xml.as_ref().and_then(|x| x.get("name")).unwrap_or("");
            let org_id = xml.as_ref().and_then(|x| x.get("organization")).unwrap_or("");
            let spec = names.resolve_agent(spec_id, "Специалист");
            let org = names.resolve_company(org_id, "другую компанию");
            let text = if xml.is_none() {
                "Обращение переведено в другую компанию в нерабочее время. Обращение поставлено в очередь.".to_string()
            } else {
                format!(
                    "{spec} перевел работу с обращением в {org} в нерабочее время. Обращение поставлено в очередь."
                )
            };
            pill(text)
        }
        89 => {
            let spec_id = xml.as_ref().and_then(|x| x.get("agent_id")).unwrap_or("");
            let line_id = xml.as_ref().and_then(|x| x.get("service_id")).unwrap_or("");
            let dir = xml
                .as_ref()
                .and_then(|x| x.get("direction"))
                .unwrap_or("")
                .to_uppercase();
            let citation = xml
                .as_ref()
                .and_then(|x| x.get_raw("citation"))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let spec = names.resolve_agent(spec_id, "Специалист");
            let line = names.resolve_line(line_id, "поддержки");
            let list_text = if dir == "FROM" {
                format!("{spec} перевел обращение с линии {line}")
            } else if dir == "TO" {
                format!("{spec} перевел обращение на линию {line}")
            } else {
                "Обращение переведено на другую линию".to_string()
            };
            let feed_text = match citation {
                Some(q) => format!("{list_text}\n«{q}»"),
                None => list_text.clone(),
            };
            FormattedSystemMessage {
                feed_text,
                list_preview: list_text,
                ticket_ref: None,
                is_system_pill: true,
                hide_in_feed: false,
            }
        }
        90 => pill("Обращение завершено автоматически из-за отсутствия активности".to_string()),
        91 => pill("Обращение завершено автоматически из-за удаления линии".to_string()),
        92 => pill("Обращение завершено автоматически из-за удаления подписки".to_string()),
        93 => pill("Обращение завершено автоматически из-за удаления пользователя".to_string()),

        // ===== Support Line Tickets (121..=124) =====
        121..=124 => {
            let event_kind = TicketEventKind::from_msg_type(msg_type).unwrap();
            let ticket_id = xml
                .as_ref()
                .and_then(|x| x.get("service_request_id"))
                .unwrap_or("")
                .to_string();
            let raw_num = xml
                .as_ref()
                .and_then(|x| x.get("service_request_number"))
                .unwrap_or("");
            let number = raw_num
                .split_once('-')
                .map(|(_, rest)| rest.trim())
                .unwrap_or(raw_num.trim())
                .to_string();
            let owner_id = xml
                .as_ref()
                .and_then(|x| x.get("owner_id"))
                .unwrap_or("")
                .to_string();
            let initiator_id = xml
                .as_ref()
                .and_then(|x| x.get("initiator_id"))
                .unwrap_or(author_id)
                .to_string();
            let text = format_ticket_ref(event_kind, &number);
            FormattedSystemMessage {
                feed_text: text.clone(),
                list_preview: text,
                ticket_ref: Some(TicketMessageRef {
                    ticket_id,
                    number,
                    owner_id,
                    initiator_id,
                    event_kind,
                }),
                is_system_pill: false,
                hide_in_feed: false,
            }
        }

        // ===== Conference (110..=117, 119) =====
        110 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            pill(format!("{who} создал группу"))
        }
        111 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            let new_name = xml.as_ref().and_then(|x| x.get("conferencename"));
            let text = match new_name {
                Some(n) => format!("{who} изменил название группы на «{n}»"),
                None => format!("{who} изменил название группы"),
            };
            pill(text)
        }
        112 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            pill(format!("{who} изменил аватар группы"))
        }
        113 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            let members: Vec<String> = xml
                .as_ref()
                .map(|x| {
                    x.added_members
                        .iter()
                        .map(|id| names.resolve_agent(id, "участника"))
                        .collect()
                })
                .unwrap_or_default();
            let text = if !members.is_empty() {
                format!("{who} добавил в группу {}", members.join(", "))
            } else {
                format!("{who} присоединился к группе по ссылке")
            };
            pill(text)
        }
        114 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            let members: Vec<String> = xml
                .as_ref()
                .map(|x| {
                    x.removed_members
                        .iter()
                        .map(|id| names.resolve_agent(id, "участника"))
                        .collect()
                })
                .unwrap_or_default();
            let text = if !members.is_empty() {
                format!("{who} удалил из группы {}", members.join(", "))
            } else {
                format!("{who} удалил участника из группы")
            };
            pill(text)
        }
        115 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            pill(format!("{who} покинул группу"))
        }
        116 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            pill(format!("{who} закрыл группу"))
        }
        117 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            let admin_id = xml.as_ref().and_then(|x| x.get("admin")).unwrap_or("");
            let admin = names.resolve_agent(admin_id, "участника");
            pill(format!("{who} назначил администратором {admin}"))
        }
        119 => {
            let who = resolve_xml_actor(xml.as_ref(), "name", author_id, names, "Участник");
            pill(format!("{who} присоединился к группе по ссылке"))
        }

        // ===== Calls (20..=38, 40..=44, 118) =====
        20 => {
            let to_id = xml.as_ref().and_then(|x| x.get("to")).unwrap_or("");
            let to = names.resolve_agent(to_id, "");
            let feed = if !to.is_empty() {
                format!("Звонок · Начало разговора с {to}")
            } else {
                "Звонок · Начало разговора".to_string()
            };
            pill_split(feed, "Звонок".to_string())
        }
        21 | 40 => pill_split("Звонок · Начало разговора".to_string(), "Звонок".to_string()),
        22 | 41 => {
            let dur = xml.as_ref().map(|x| x.get_i32("duration")).unwrap_or(0);
            let feed = if dur > 0 {
                format!("Звонок завершен · {}", format_duration_call_ru(dur))
            } else {
                "Звонок завершен".to_string()
            };
            pill_split(feed, "Звонок завершён".to_string())
        }
        23 | 42 => pill_split(
            "Звонок не состоялся · Вызов отменен".to_string(),
            "Звонок не состоялся".to_string(),
        ),
        24 | 43 => pill_split(
            "Звонок не состоялся · Превышено время ожидания".to_string(),
            "Звонок не состоялся".to_string(),
        ),
        25 => pill_split(
            "Звонок не состоялся · Специалисты отсутствуют".to_string(),
            "Звонок не состоялся".to_string(),
        ),
        26 | 118 => pill_split(
            "Звонок не состоялся · Вызов отклонен".to_string(),
            "Звонок не состоялся".to_string(),
        ),
        27 | 29 | 30 => {
            let target_id = xml.as_ref().and_then(|x| x.get("reroute")).unwrap_or("");
            let target = names.resolve_agent(target_id, "специалиста");
            let dur = xml.as_ref().map(|x| x.get_i32("duration")).unwrap_or(0);
            let list = format!("Звонок переведен на {target}");
            let feed = if dur > 0 {
                format!("{list} · {}", format_duration_call_ru(dur))
            } else {
                list.clone()
            };
            pill_split(feed, list)
        }
        28 | 31 => {
            let vendor_id = xml.as_ref().and_then(|x| x.get("vendor")).unwrap_or("");
            let target_id = xml.as_ref().and_then(|x| x.get("reroute"));
            let vendor = names.resolve_company(vendor_id, "другую компанию");
            let text = if is_missing_or_zero(target_id) {
                format!("Звонок переведен в {vendor}")
            } else {
                let target = names.resolve_agent(target_id.unwrap_or(""), "специалиста");
                format!("Звонок переведен в {vendor} к {target}")
            };
            pill(text)
        }
        32..=36 | 44 => pill_split(
            "Звонок не состоялся · Ошибка связи".to_string(),
            "Звонок не состоялся".to_string(),
        ),
        38 => pill_split(
            "Звонок не состоялся · Нерабочее время".to_string(),
            "Звонок не состоялся".to_string(),
        ),

        // ===== Remote Access (50..=62) =====
        50 | 51 | 58 => pill_split(
            "Удаленное подключение · Начало сеанса".to_string(),
            "Удаленное подключение".to_string(),
        ),
        52 | 53 => {
            let dur = xml.as_ref().map(|x| x.get_i32("duration")).unwrap_or(0);
            let mut feed = if dur > 0 {
                format!("Сеанс завершен · {}", format_duration_call_ru(dur))
            } else {
                "Сеанс завершен".to_string()
            };
            if msg_type == 52 {
                let dl = xml
                    .as_ref()
                    .map(|x| x.get_i32("downloadfiles_count"))
                    .unwrap_or(0);
                let ul = xml
                    .as_ref()
                    .map(|x| x.get_i32("uploadfiles_count"))
                    .unwrap_or(0);
                let total = dl + ul;
                if total > 0 {
                    feed = format!("{feed} · файлов: {total}");
                }
            }
            pill_split(feed, "Сеанс завершён".to_string())
        }
        54 => pill_split(
            "Сеанс завершен · Сеанс отменен".to_string(),
            "Сеанс не состоялся".to_string(),
        ),
        55 => pill_split(
            "Сеанс завершен · Сеанс отклонен".to_string(),
            "Сеанс не состоялся".to_string(),
        ),
        56 => pill_split(
            "Сеанс завершен · Превышено время ожидания".to_string(),
            "Сеанс не состоялся".to_string(),
        ),
        57 | 59 | 60 => pill_split(
            "Сеанс завершен · Ошибка".to_string(),
            "Сеанс не состоялся".to_string(),
        ),
        61 => pill_split(
            "Сеанс не состоялся · Несовместимая версия компонентов удаленного доступа".to_string(),
            "Сеанс не состоялся".to_string(),
        ),
        62 => pill_split(
            "Сеанс не состоялся · Удаленный доступ не поддерживается".to_string(),
            "Сеанс не состоялся".to_string(),
        ),

        // ===== Business Contacts (100..=104) =====
        100 => {
            let feed = if is_own {
                "Запрос отправлен, ожидайте подтверждения."
            } else {
                "Разрешите добавить вас в свой список контактов?"
            };
            pill_split(feed.to_string(), "Запрос на добавление в коллеги".to_string())
        }
        101 => {
            let feed = if is_own {
                "Вы отменили запрос на добавление в коллеги"
            } else {
                "Запрос на добавление в коллеги был отменен"
            };
            pill_split(
                feed.to_string(),
                "Отмена запроса на добавление в коллеги".to_string(),
            )
        }
        102..=104 => FormattedSystemMessage {
            feed_text: String::new(),
            list_preview: "Системное сообщение".to_string(),
            ticket_ref: None,
            is_system_pill: true,
            hide_in_feed: true,
        },

        // ===== Notification (2), Report (3), Bot (4), Conversation Record (16) =====
        2 => {
            let body = xml
                .as_ref()
                .and_then(|x| x.get("body").or_else(|| x.get("theme")))
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if !is_placeholder {
                        trimmed.to_string()
                    } else {
                        "Сообщение рассылки".to_string()
                    }
                });
            pill_split(body, "Сообщение рассылки".to_string())
        }
        3 => pill("Отчёт о работе сервиса".to_string()),
        4 => {
            let body = xml
                .as_ref()
                .and_then(|x| x.get_raw("body"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if !is_placeholder {
                        trimmed.to_string()
                    } else {
                        "Сообщение бота".to_string()
                    }
                });
            let mut feed = body.clone();
            if let Some(ref x) = xml {
                if !x.keyboard_buttons.is_empty() {
                    if !feed.is_empty() {
                        feed.push('\n');
                    }
                    feed.push_str(&x.keyboard_buttons.join("\n"));
                }
            }
            FormattedSystemMessage {
                feed_text: feed,
                list_preview: body,
                ticket_ref: None,
                is_system_pill: false,
                hide_in_feed: false,
            }
        }
        16 => pill("Запись разговора".to_string()),

        // Unknown non-plain message type
        _ => pill("Системное сообщение".to_string()),
    };

    Some(msg)
}

fn resolve_xml_actor(
    xml: Option<&ParsedBuhphoneXml>,
    field: &str,
    author_id: &str,
    names: &EntityNames,
    fallback: &str,
) -> String {
    let id = xml
        .and_then(|x| x.get(field))
        .unwrap_or(author_id);
    names.resolve_agent(id, fallback)
}

fn pill(text: String) -> FormattedSystemMessage {
    FormattedSystemMessage {
        list_preview: text.clone(),
        feed_text: text,
        ticket_ref: None,
        is_system_pill: true,
        hide_in_feed: false,
    }
}

fn pill_split(feed_text: String, list_preview: String) -> FormattedSystemMessage {
    FormattedSystemMessage {
        feed_text,
        list_preview,
        ticket_ref: None,
        is_system_pill: true,
        hide_in_feed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_names() -> EntityNames {
        let mut n = EntityNames::default();
        n.agents.insert("a-1".into(), "Иванов Иван".into());
        n.agents.insert("a-2".into(), "Петрова Анна".into());
        n.agents.insert("a-3".into(), "Сидоров Алексей".into());
        n.lines.insert("l-1".into(), "1С:Бухгалтерия".into());
        n.companies.insert("c-1".into(), "ООО Ромашка".into());
        n
    }

    #[test]
    fn support_line_treatments_80_to_93() {
        let n = sample_names();

        let m80_p = format_system_message(
            80,
            "<buhphone><name>a-1</name></buhphone>",
            "a-2",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m80_p.feed_text, "Обращение пользователя направлено к Иванов Иван");
        assert!(m80_p.is_system_pill);

        let m80_r = format_system_message(
            80,
            "<buhphone><name>a-1</name></buhphone>",
            "a-2",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m80_r.feed_text, "Обращение направлено к Иванов Иван");

        let m81_self = format_system_message(
            81,
            "<buhphone><name>me</name></buhphone>",
            "me",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m81_self.feed_text, "Вы инициировали обращение");

        let m81_other = format_system_message(
            81,
            "<buhphone><name>a-2</name></buhphone>",
            "a-2",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m81_other.feed_text, "Петрова Анна инициировал обращение");

        let m82_self = format_system_message(
            82,
            "<buhphone><name>me</name></buhphone>",
            "me",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m82_self.feed_text, "Вы завершили работу с пользователем");

        let m82_other = format_system_message(
            82,
            "<buhphone><name>a-1</name></buhphone>",
            "a-1",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m82_other.feed_text, "Иванов Иван завершил работу с обращением.");

        let m83 = format_system_message(
            83,
            "<buhphone><name>a-2</name></buhphone>",
            "",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert!(m83.feed_text.starts_with("Петрова Анна! Свободные специалисты отсутствуют"));

        let m84 = format_system_message(
            84,
            "<buhphone><from>a-1</from><to>a-2</to></buhphone>",
            "a-1",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m84.feed_text, "Иванов Иван перевел обращение на Петрова Анна");

        let m85_with = format_system_message(
            85,
            "<buhphone><from>a-1</from><vendor>c-1</vendor><to>a-2</to></buhphone>",
            "a-1",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(
            m85_with.feed_text,
            "Иванов Иван перевел обращение в ООО Ромашка на Петрова Анна"
        );

        let m85_no = format_system_message(
            85,
            "<buhphone><from>a-1</from><vendor>c-1</vendor><to>00000000-0000-0000-0000-000000000000</to></buhphone>",
            "a-1",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert!(m85_no.feed_text.contains("свободные специалисты отсутствуют"));

        let m86 = format_system_message(
            86,
            "<buhphone><name>a-3</name></buhphone>",
            "",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(m86.feed_text, "Появился свободный специалист Сидоров Алексей");

        let m87 = format_system_message(
            87,
            "<buhphone><name>a-2</name></buhphone>",
            "",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert!(m87.feed_text.contains("нерабочее время"));

        let m88 = format_system_message(
            88,
            "<buhphone><name>a-1</name><organization>c-1</organization></buhphone>",
            "",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(
            m88.feed_text,
            "Иванов Иван перевел работу с обращением в ООО Ромашка в нерабочее время. Обращение поставлено в очередь."
        );

        let m89_to = format_system_message(
            89,
            "<buhphone><agent_id>a-1</agent_id><service_id>l-1</service_id><direction>TO</direction><citation>Нужна помощь</citation></buhphone>",
            "a-1",
            ChatKind::SupportLineProvided,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(
            m89_to.list_preview,
            "Иванов Иван перевел обращение на линию 1С:Бухгалтерия"
        );
        assert!(m89_to.feed_text.contains("«Нужна помощь»"));

        let m89_from = format_system_message(
            89,
            "<buhphone><agent_id>a-2</agent_id><service_id>l-1</service_id><direction>FROM</direction></buhphone>",
            "a-2",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert_eq!(
            m89_from.feed_text,
            "Петрова Анна перевел обращение с линии 1С:Бухгалтерия"
        );

        assert!(format_system_message(90, "[Системное сообщение]", "", ChatKind::SupportLineReceived, "me", &n)
            .unwrap()
            .feed_text
            .contains("отсутствия активности"));
        assert!(format_system_message(91, "[Системное сообщение]", "", ChatKind::SupportLineReceived, "me", &n)
            .unwrap()
            .feed_text
            .contains("удаления линии"));
        assert!(format_system_message(92, "[Системное сообщение]", "", ChatKind::SupportLineReceived, "me", &n)
            .unwrap()
            .feed_text
            .contains("удаления подписки"));
        assert!(format_system_message(93, "[Системное сообщение]", "", ChatKind::SupportLineReceived, "me", &n)
            .unwrap()
            .feed_text
            .contains("удаления пользователя"));
    }

    #[test]
    fn tickets_121_to_124() {
        let n = sample_names();
        let xml = "<buhphone><service_request_id>tk-94</service_request_id><service_request_number>ORG-94</service_request_number><owner_id>c-1</owner_id><initiator_id>a-1</initiator_id></buhphone>";
        for (ty, word) in [(121, "создана"), (122, "изменена"), (123, "завершена"), (124, "отменена")] {
            let m = format_system_message(ty, xml, "a-1", ChatKind::SupportLineProvided, "me", &n).unwrap();
            assert!(!m.is_system_pill);
            assert_eq!(m.list_preview, format!("Заявка № 94 {word}"));
            let tr = m.ticket_ref.expect("ticket_ref");
            assert_eq!(tr.ticket_id, "tk-94");
            assert_eq!(tr.number, "94");
            assert_eq!(tr.owner_id, "c-1");
            assert_eq!(tr.initiator_id, "a-1");
        }
    }

    #[test]
    fn conference_calls_ra_business_bot_notification() {
        let n = sample_names();
        assert_eq!(
            format_system_message(110, "<buhphone><name>a-1</name></buhphone>", "a-1", ChatKind::Conference, "me", &n)
                .unwrap()
                .feed_text,
            "Иванов Иван создал группу"
        );
        assert_eq!(
            format_system_message(
                111,
                "<buhphone><name>a-1</name><conferencename>Релизы</conferencename></buhphone>",
                "a-1",
                ChatKind::Conference,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Иванов Иван изменил название группы на «Релизы»"
        );
        assert_eq!(
            format_system_message(
                113,
                "<buhphone><name>a-1</name><addname><member>a-2</member><member>a-3</member></addname></buhphone>",
                "a-1",
                ChatKind::Conference,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Иванов Иван добавил в группу Петрова Анна, Сидоров Алексей"
        );
        assert_eq!(
            format_system_message(113, "<buhphone><name>a-2</name></buhphone>", "a-2", ChatKind::Conference, "me", &n)
                .unwrap()
                .feed_text,
            "Петрова Анна присоединился к группе по ссылке"
        );
        assert_eq!(
            format_system_message(
                114,
                "<buhphone><name>a-1</name><deletename><member>a-3</member></deletename></buhphone>",
                "a-1",
                ChatKind::Conference,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Иванов Иван удалил из группы Сидоров Алексей"
        );
        assert_eq!(
            format_system_message(
                117,
                "<buhphone><name>a-1</name><admin>a-2</admin></buhphone>",
                "a-1",
                ChatKind::Conference,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Иванов Иван назначил администратором Петрова Анна"
        );

        assert_eq!(
            format_system_message(
                22,
                "<buhphone><duration>135</duration></buhphone>",
                "a-1",
                ChatKind::P2P,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Звонок завершен · 02:15"
        );
        assert_eq!(
            format_system_message(
                28,
                "<buhphone><vendor>c-1</vendor><reroute>a-2</reroute></buhphone>",
                "a-1",
                ChatKind::SupportLineReceived,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Звонок переведен в ООО Ромашка к Петрова Анна"
        );
        assert_eq!(
            format_system_message(
                52,
                "<buhphone><duration>65</duration><downloadfiles_count>2</downloadfiles_count><uploadfiles_count>1</uploadfiles_count></buhphone>",
                "a-1",
                ChatKind::P2P,
                "me",
                &n
            )
            .unwrap()
            .feed_text,
            "Сеанс завершен · 01:05 · файлов: 3"
        );
        assert!(format_system_message(61, "[Системное сообщение]", "a-1", ChatKind::P2P, "me", &n)
            .unwrap()
            .feed_text
            .contains("Несовместимая версия"));
        assert!(format_system_message(102, "[Системное сообщение]", "a-1", ChatKind::BusinessContact, "me", &n)
            .unwrap()
            .hide_in_feed);
        let bot = format_system_message(
            4,
            "<buhphone><body>Выберите тему:</body><keyboard><row><button><id>1</id><text>Оплата</text></button></row></keyboard></buhphone>",
            "bot",
            ChatKind::SupportLineReceived,
            "me",
            &n,
        )
        .unwrap();
        assert!(!bot.is_system_pill);
        assert_eq!(bot.feed_text, "Выберите тему:\n1 - Оплата");
    }

    #[test]
    fn placeholder_fallbacks_never_return_placeholder_literal() {
        let n = EntityNames::default();
        for ty in [
            2, 3, 4, 16, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 38, 40, 41, 42, 43,
            44, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 80, 81, 82, 83, 84, 85, 86,
            87, 88, 89, 90, 91, 92, 93, 100, 101, 102, 110, 111, 112, 113, 114, 115, 116, 117,
            118, 119, 121, 122, 123, 124,
        ] {
            let m = format_system_message(ty, PLACEHOLDER_SYSTEM, "", ChatKind::SupportLineReceived, "me", &n)
                .expect("should format");
            assert_ne!(
                m.feed_text, PLACEHOLDER_SYSTEM,
                "msg_type={ty} leaked placeholder in feed_text"
            );
            assert_ne!(
                m.list_preview, PLACEHOLDER_SYSTEM,
                "msg_type={ty} leaked placeholder in list_preview"
            );
        }
    }
}
