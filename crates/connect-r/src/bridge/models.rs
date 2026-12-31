use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use app_model::media::RgbaFrame;
use app_model::state::{ChatListItem, MessageItem, TicketDetailVm, TicketSummaryVm};
use slint::{Image, Model, ModelRc, SharedString, VecModel};

pub const MAX_UI_AVATARS: usize = 256;
pub const MAX_UI_PREVIEWS: usize = 128;

use crate::{
    ChatItemData, ChatSearchResultData, ClientLineData, CommonGroupData, DeviceItemData,
    HostCheckRow, MainWindow, MentionCandidate, MessageItemData, ReactionData,
    SelectableContactData, SideFileData, SideMemberData, TicketFileData, TicketItemData,
    TicketMessageData, TicketOptionData,
};

use super::helpers::presence_to_code;

#[derive(Debug, Clone)]
pub enum PendingDeviceTerminate {
    Single(String),
    AllOthers,
    ClearCache,
}

pub struct UiModels {
    pub demo_mode: bool,
    pub chats: Rc<VecModel<ChatItemData>>,
    pub messages: Rc<VecModel<MessageItemData>>,
    pub tickets: Rc<VecModel<TicketItemData>>,
    pub home_tickets: Rc<VecModel<TicketItemData>>,
    pub ticket_statuses: Rc<VecModel<TicketOptionData>>,
    pub ticket_kinds: Rc<VecModel<TicketOptionData>>,
    pub ticket_types: Rc<VecModel<TicketOptionData>>,
    pub ticket_channels: Rc<VecModel<TicketOptionData>>,
    pub ticket_executors: Rc<VecModel<TicketOptionData>>,
    pub ticket_create_lines: Rc<VecModel<TicketOptionData>>,
    pub ticket_create_clients: Rc<VecModel<TicketOptionData>>,
    pub ticket_create_kinds: Rc<VecModel<TicketOptionData>>,
    pub ticket_create_types: Rc<VecModel<TicketOptionData>>,
    pub ticket_files: Rc<VecModel<TicketFileData>>,
    pub ticket_messages: Rc<VecModel<TicketMessageData>>,
    pub emoji_items: Rc<VecModel<SharedString>>,
    pub chat_search_results: Rc<VecModel<ChatSearchResultData>>,
    pub picker_items: Rc<VecModel<SelectableContactData>>,
    pub group_picker_items: Rc<VecModel<SelectableContactData>>,
    pub side_members: Rc<VecModel<SideMemberData>>,
    pub side_files: Rc<VecModel<SideFileData>>,
    pub side_common_groups: Rc<VecModel<CommonGroupData>>,
    pub mentions: Rc<VecModel<MentionCandidate>>,
    pub client_lines: Rc<VecModel<ClientLineData>>,
    pub devices: Rc<VecModel<DeviceItemData>>,
    pub host_checks: Rc<VecModel<HostCheckRow>>,
    pub last_diagnostics_log: String,
    pub qr_expired_at_ms: Option<i64>,
    pub pending_terminate_device: Option<PendingDeviceTerminate>,
    pub birthday_notify_days: u32,
    pub chat_index: HashMap<String, usize>,
    pub msg_index: HashMap<String, usize>,
    pub selected_msg_ids: HashSet<String>,
    pub pending_forward_msg_ids: Vec<String>,
    pub picker_selected_keys: HashSet<String>,
    pub avatars: HashMap<String, Image>,
    pub avatar_order: VecDeque<String>,
    pub chat_avatar_urls: HashMap<String, String>,
    pub msg_avatar_urls: HashMap<String, String>,
    pub client_line_avatar_urls: HashMap<String, String>,
    pub previews: HashMap<String, Image>,
    pub preview_order: VecDeque<String>,
    pub preview_sizes: HashMap<String, (f32, f32)>,
    pub raw_chats: Vec<ChatListItem>,
    pub active_chat_key: String,
    pub own_agent_id: String,
    pub own_avatar_url: Option<String>,
    pub active_chat_avatar_url: Option<String>,
    pub chat_search_query: String,
    pub selected_ticket_id: Option<String>,
    pub viewer_message_id: Option<String>,
    pub viewer_last_frame: Option<(String, RgbaFrame)>,
    pub pending_prepend_height: Option<f32>,
    pub pending_scroll_msg: Option<(String, String)>,
}

impl Default for UiModels {
    fn default() -> Self {
        Self {
            demo_mode: false,
            chats: Rc::new(VecModel::default()),
            messages: Rc::new(VecModel::default()),
            tickets: Rc::new(VecModel::default()),
            home_tickets: Rc::new(VecModel::default()),
            ticket_statuses: Rc::new(VecModel::default()),
            ticket_kinds: Rc::new(VecModel::default()),
            ticket_types: Rc::new(VecModel::default()),
            ticket_channels: Rc::new(VecModel::default()),
            ticket_executors: Rc::new(VecModel::default()),
            ticket_create_lines: Rc::new(VecModel::default()),
            ticket_create_clients: Rc::new(VecModel::default()),
            ticket_create_kinds: Rc::new(VecModel::default()),
            ticket_create_types: Rc::new(VecModel::default()),
            ticket_files: Rc::new(VecModel::default()),
            ticket_messages: Rc::new(VecModel::default()),
            emoji_items: Rc::new(VecModel::default()),
            chat_search_results: Rc::new(VecModel::default()),
            picker_items: Rc::new(VecModel::default()),
            group_picker_items: Rc::new(VecModel::default()),
            side_members: Rc::new(VecModel::default()),
            side_files: Rc::new(VecModel::default()),
            side_common_groups: Rc::new(VecModel::default()),
            mentions: Rc::new(VecModel::default()),
            client_lines: Rc::new(VecModel::default()),
            devices: Rc::new(VecModel::default()),
            host_checks: Rc::new(VecModel::default()),
            last_diagnostics_log: String::new(),
            qr_expired_at_ms: None,
            pending_terminate_device: None,
            birthday_notify_days: 7,
            chat_index: HashMap::new(),
            msg_index: HashMap::new(),
            selected_msg_ids: HashSet::new(),
            pending_forward_msg_ids: Vec::new(),
            picker_selected_keys: HashSet::new(),
            avatars: HashMap::new(),
            avatar_order: VecDeque::new(),
            chat_avatar_urls: HashMap::new(),
            msg_avatar_urls: HashMap::new(),
            client_line_avatar_urls: HashMap::new(),
            previews: HashMap::new(),
            preview_order: VecDeque::new(),
            preview_sizes: HashMap::new(),
            raw_chats: Vec::new(),
            active_chat_key: String::new(),
            own_agent_id: String::new(),
            own_avatar_url: None,
            active_chat_avatar_url: None,
            chat_search_query: String::new(),
            selected_ticket_id: None,
            viewer_message_id: None,
            viewer_last_frame: None,
            pending_prepend_height: None,
            pending_scroll_msg: None,
        }
    }
}

impl UiModels {
    pub fn insert_avatar(&mut self, url: String, img: Image) {
        self.insert_avatar_with_limit(url, img, MAX_UI_AVATARS);
    }

    pub fn insert_avatar_with_limit(&mut self, url: String, img: Image, limit: usize) {
        let cap = limit.max(1);
        if self.avatars.contains_key(&url) {
            self.avatar_order.retain(|k| k != &url);
        } else {
            while self.avatars.len() >= cap {
                let Some(oldest) = self.avatar_order.pop_front() else {
                    break;
                };
                self.avatars.remove(&oldest);
            }
        }
        self.avatar_order.push_back(url.clone());
        self.avatars.insert(url, img);
    }

    pub fn insert_preview(&mut self, message_id: String, img: Image, size: (f32, f32)) {
        self.insert_preview_with_limit(message_id, img, size, MAX_UI_PREVIEWS);
    }

    pub fn insert_preview_with_limit(
        &mut self,
        message_id: String,
        img: Image,
        size: (f32, f32),
        limit: usize,
    ) {
        let cap = limit.max(1);
        if self.previews.contains_key(&message_id) {
            self.preview_order.retain(|k| k != &message_id);
        } else {
            while self.previews.len() >= cap {
                let Some(oldest) = self.preview_order.pop_front() else {
                    break;
                };
                self.previews.remove(&oldest);
                self.preview_sizes.remove(&oldest);
            }
        }
        self.preview_order.push_back(message_id.clone());
        self.previews.insert(message_id.clone(), img);
        self.preview_sizes.insert(message_id, size);
    }

    /// Clears all account/session-scoped models, caches, and transient state on logout
    /// (`AppEvent::RequireLogin`) while preserving static launch/settings fields.
    pub fn clear_for_logout(&mut self) {
        self.chats.set_vec(Vec::new());
        self.messages.set_vec(Vec::new());
        self.tickets.set_vec(Vec::new());
        self.home_tickets.set_vec(Vec::new());
        self.ticket_statuses.set_vec(Vec::new());
        self.ticket_kinds.set_vec(Vec::new());
        self.ticket_types.set_vec(Vec::new());
        self.ticket_channels.set_vec(Vec::new());
        self.ticket_executors.set_vec(Vec::new());
        self.ticket_create_lines.set_vec(Vec::new());
        self.ticket_create_clients.set_vec(Vec::new());
        self.ticket_create_kinds.set_vec(Vec::new());
        self.ticket_create_types.set_vec(Vec::new());
        self.ticket_files.set_vec(Vec::new());
        self.ticket_messages.set_vec(Vec::new());
        self.chat_search_results.set_vec(Vec::new());
        self.picker_items.set_vec(Vec::new());
        self.group_picker_items.set_vec(Vec::new());
        self.side_members.set_vec(Vec::new());
        self.side_files.set_vec(Vec::new());
        self.side_common_groups.set_vec(Vec::new());
        self.mentions.set_vec(Vec::new());
        self.client_lines.set_vec(Vec::new());
        self.devices.set_vec(Vec::new());
        self.host_checks.set_vec(Vec::new());
        self.last_diagnostics_log.clear();
        self.qr_expired_at_ms = None;
        self.pending_terminate_device = None;
        self.chat_index.clear();
        self.msg_index.clear();
        self.selected_msg_ids.clear();
        self.pending_forward_msg_ids.clear();
        self.picker_selected_keys.clear();
        self.avatars.clear();
        self.avatar_order.clear();
        self.chat_avatar_urls.clear();
        self.msg_avatar_urls.clear();
        self.client_line_avatar_urls.clear();
        self.previews.clear();
        self.preview_order.clear();
        self.preview_sizes.clear();
        self.raw_chats.clear();
        self.active_chat_key.clear();
        self.own_agent_id.clear();
        self.own_avatar_url = None;
        self.active_chat_avatar_url = None;
        self.chat_search_query.clear();
        self.selected_ticket_id = None;
        self.viewer_message_id = None;
        self.viewer_last_frame = None;
        self.pending_prepend_height = None;
        self.pending_scroll_msg = None;
    }
}

pub fn populate_static_demo_panels(models: &UiModels) {
    models.side_members.set_vec(vec![
        SideMemberData {
            name: "Иванов Иван Иванович".into(),
            role: "Ведущий специалист".into(),
            letter: "И".into(),
            color_idx: 2,
            presence_kind: 7,
            is_admin: true,
        },
        SideMemberData {
            name: "Петрова Анна Сергеевна".into(),
            role: "Руководитель проектов".into(),
            letter: "П".into(),
            color_idx: 0,
            presence_kind: 7,
            is_admin: false,
        },
        SideMemberData {
            name: "Сидоров Алексей Викторович".into(),
            role: "Специалист ИТС".into(),
            letter: "С".into(),
            color_idx: 3,
            presence_kind: 3,
            is_admin: false,
        },
        SideMemberData {
            name: "Смирнов Дмитрий Олегович".into(),
            role: "Портал".into(),
            letter: "С".into(),
            color_idx: 1,
            presence_kind: 0,
            is_admin: false,
        },
    ]);

    models.side_files.set_vec(vec![
        SideFileData {
            month_header: "Декабрь 2026".into(),
            is_header: true,
            name: "".into(),
            size_label: "".into(),
            date_label: "".into(),
            ext: "".into(),
            downloaded: false,
        },
        SideFileData {
            month_header: "".into(),
            is_header: false,
            name: "Номенклатура для проверки.xls".into(),
            size_label: "2,2 МБ".into(),
            date_label: "16.12.2026".into(),
            ext: "XLS".into(),
            downloaded: true,
        },
        SideFileData {
            month_header: "".into(),
            is_header: false,
            name: "Номенклатура_итог.xlsx".into(),
            size_label: "439,6 КБ".into(),
            date_label: "16.12.2026".into(),
            ext: "XLSX".into(),
            downloaded: true,
        },
        SideFileData {
            month_header: "".into(),
            is_header: false,
            name: "diagram_flow.png".into(),
            size_label: "144,7 КБ".into(),
            date_label: "17.12.2026".into(),
            ext: "PNG".into(),
            downloaded: false,
        },
        SideFileData {
            month_header: "Ноябрь 2026".into(),
            is_header: true,
            name: "".into(),
            size_label: "".into(),
            date_label: "".into(),
            ext: "".into(),
            downloaded: false,
        },
        SideFileData {
            month_header: "".into(),
            is_header: false,
            name: "report_final.docx".into(),
            size_label: "40,1 КБ".into(),
            date_label: "28.11.2026".into(),
            ext: "DOCX".into(),
            downloaded: true,
        },
    ]);

    models.side_common_groups.set_vec(vec![
        CommonGroupData {
            chat_key: "conf:conf-work".into(),
            title: "Рабочая группа".into(),
            letter: "Р".into(),
            color_idx: 0,
            last_preview: "Петрова А.С.: Формализация проекта...".into(),
        },
        CommonGroupData {
            chat_key: "conf:conf-auto".into(),
            title: "Проект Автоматизация".into(),
            letter: "П".into(),
            color_idx: 1,
            last_preview: "Петрова А.С.: Подскажите статус...".into(),
        },
    ]);

    models.mentions.set_vec(vec![
        MentionCandidate {
            name: "Петрова Анна Сергеевна".into(),
            short_name: "Петрова Анна".into(),
            letter: "П".into(),
            color_idx: 0,
        },
        MentionCandidate {
            name: "Сидоров Алексей Викторович".into(),
            short_name: "Сидоров Алексей".into(),
            letter: "С".into(),
            color_idx: 3,
        },
        MentionCandidate {
            name: "Смирнов Дмитрий Олегович".into(),
            short_name: "Смирнов Дмитрий".into(),
            letter: "С".into(),
            color_idx: 1,
        },
    ]);
}

pub fn set_emoji_category(ui: &MainWindow, models: &UiModels, idx: i32, recent: &[String]) {
    let (label, list): (&str, Vec<SharedString>) = if idx == 0 {
        let mut items: Vec<SharedString> = recent
            .iter()
            .map(|s| SharedString::from(s.as_str()))
            .collect();
        if items.is_empty() {
            items = crate::emoji_data::DEFAULT_RECENT
                .iter()
                .map(|s| SharedString::from(*s))
                .collect();
        }
        ("Недавние", items)
    } else {
        let (lbl, arr) = crate::emoji_data::category_emojis(idx);
        (lbl, arr.iter().map(|s| SharedString::from(*s)).collect())
    };
    models.emoji_items.set_vec(list);
    ui.set_emoji_category_label(SharedString::from(label));
    ui.set_emoji_active_category(idx);
}

pub fn rebuild_picker_items(models: &UiModels) {
    let mut rows = Vec::with_capacity(models.raw_chats.len());
    let mut group_rows = Vec::with_capacity(models.raw_chats.len());
    for c in &models.raw_chats {
        let item = SelectableContactData {
            chat_key: SharedString::from(c.chat_key.as_str()),
            title: SharedString::from(c.title.as_str()),
            subtitle: SharedString::from(c.subtitle.as_str()),
            letter: SharedString::from(c.avatar_letter.as_str()),
            color_idx: c.avatar_color_idx,
            selected: models.picker_selected_keys.contains(&c.chat_key),
        };
        if !c.is_group && c.chat_key.starts_with("p2p:") {
            group_rows.push(item.clone());
        }
        rows.push(item);
    }
    models.picker_items.set_vec(rows);
    models.group_picker_items.set_vec(group_rows);
}

pub fn rebuild_chat_search_results(models: &UiModels, query: &str) {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        models.chat_search_results.set_vec(Vec::new());
        return;
    }
    let mut out = Vec::new();
    for i in 0..models.messages.row_count() {
        if let Some(m) = models.messages.row_data(i) {
            if !m.is_date_separator && m.text.to_lowercase().contains(&q) {
                out.push(ChatSearchResultData {
                    message_id: m.id.clone(),
                    author_name: m.author_name.clone(),
                    snippet: m.text.clone(),
                    time_label: m.time_label.clone(),
                });
            }
        }
    }
    models.chat_search_results.set_vec(out);
}

pub fn format_selected_ui_messages(models: &UiModels) -> (usize, String) {
    let mut blocks = Vec::new();
    let mut count = 0usize;
    for i in 0..models.messages.row_count() {
        if let Some(m) = models.messages.row_data(i) {
            if models.selected_msg_ids.contains(m.id.as_str()) {
                count += 1;
                let author = if !m.author_name.is_empty() {
                    m.author_name.as_str()
                } else if m.is_outgoing {
                    "Вы"
                } else {
                    "Собеседник"
                };
                let body = if !m.text.is_empty() {
                    m.text.to_string()
                } else if !m.file_name.is_empty() {
                    format!("[Файл: {}]", m.file_name)
                } else {
                    String::new()
                };
                if m.time_label.is_empty() {
                    blocks.push(format!("{author}:\n{body}"));
                } else {
                    blocks.push(format!("{author} ({}):\n{body}", m.time_label));
                }
            }
        }
    }
    (count, blocks.join("\n\n"))
}

pub fn refresh_chat_birthdays(models: &UiModels) {
    let today = chrono::Local::now().date_naive();
    let window = models.birthday_notify_days;
    for c in &models.raw_chats {
        if let Some(&idx) = models.chat_index.get(&c.chat_key) {
            if let Some(mut row) = models.chats.row_data(idx) {
                let bday = !c.is_group
                    && c.birthday
                        .as_deref()
                        .map(|b| app_model::is_birthday_within_days(b, today, window))
                        .unwrap_or(false);
                if row.has_birthday != bday {
                    row.has_birthday = bday;
                    models.chats.set_row_data(idx, row);
                }
            }
        }
    }
}

pub fn chat_to_data(
    item: &ChatListItem,
    avatars: &HashMap<String, Image>,
    section_header: &str,
    birthday_notify_days: u32,
) -> ChatItemData {
    let (has_avatar, avatar) = if let Some(ref url) = item.avatar_url {
        if let Some(img) = avatars.get(url) {
            (true, img.clone())
        } else {
            (false, Image::default())
        }
    } else {
        (false, Image::default())
    };
    let has_birthday = !item.is_group
        && item
            .birthday
            .as_deref()
            .map(|b| {
                app_model::is_birthday_within_days(
                    b,
                    chrono::Local::now().date_naive(),
                    birthday_notify_days,
                )
            })
            .unwrap_or(false);
    ChatItemData {
        chat_key: SharedString::from(item.chat_key.as_str()),
        title: SharedString::from(item.title.as_str()),
        subtitle: SharedString::from(item.subtitle.as_str()),
        avatar_letter: SharedString::from(item.avatar_letter.as_str()),
        avatar_color_idx: item.avatar_color_idx,
        has_avatar,
        avatar,
        is_group: item.is_group,
        is_mobile: item.is_mobile,
        has_birthday,
        presence_kind: presence_to_code(item.presence),
        show_presence: !item.is_group,
        last_prefix: SharedString::from(item.last_msg_prefix.as_str()),
        last_prefix_own: item.last_msg_prefix_is_own,
        last_preview: SharedString::from(item.last_msg_preview.as_str()),
        last_time: SharedString::from(item.last_msg_time_label.as_str()),
        last_is_outgoing: item.last_msg_is_outgoing,
        last_is_read: item.last_msg_is_read,
        unread_count: item.unread_count,
        is_pinned: item.is_pinned,
        is_selected: item.is_selected,
        section_header: SharedString::from(section_header),
    }
}

pub fn message_to_data(
    m: &MessageItem,
    avatars: &HashMap<String, Image>,
    previews: &HashMap<String, Image>,
    preview_sizes: &HashMap<String, (f32, f32)>,
    search_query: &str,
    selected_ids: &HashSet<String>,
) -> MessageItemData {
    let (has_author_avatar, author_avatar) = m
        .author_avatar_url
        .as_deref()
        .and_then(|u| avatars.get(u))
        .map(|img| (true, img.clone()))
        .unwrap_or((false, Image::default()));
    let (has_preview, preview_image) = if let Some(img) = previews.get(&m.id) {
        (true, img.clone())
    } else {
        (false, Image::default())
    };
    let (preview_width, preview_height) = preview_sizes
        .get(&m.id)
        .copied()
        .unwrap_or((280.0, 180.0));
    let reactions: Vec<ReactionData> = m
        .reactions
        .iter()
        .map(|r| ReactionData {
            emoji: SharedString::from(r.emoji.as_str()),
            count: r.count as i32,
            own: r.own,
        })
        .collect();
    let styled_text = if m.is_deleted || m.is_date_separator || m.is_system {
        slint::StyledText::from_plain_text(&m.text)
    } else {
        crate::rich_text::to_styled_text(&m.text, search_query)
    };
    let (
        is_ticket_card,
        ticket_id,
        ticket_number,
        ticket_kind,
        ticket_author,
        ticket_title,
        ticket_deadline,
        ticket_overdue,
        ticket_status,
        ticket_status_kind,
        ticket_executor_letter,
        ticket_executor_color,
    ) = if let Some(ref tc) = m.ticket_card {
        (
            true,
            SharedString::from(tc.ticket_id.as_str()),
            SharedString::from(tc.number.as_str()),
            SharedString::from(tc.kind.as_str()),
            SharedString::from(tc.author.as_str()),
            SharedString::from(tc.title.as_str()),
            SharedString::from(tc.deadline.as_str()),
            tc.overdue,
            SharedString::from(tc.status.as_str()),
            tc.status_kind,
            SharedString::from(tc.executor_letter.as_str()),
            tc.executor_color,
        )
    } else {
        (
            false,
            SharedString::default(),
            SharedString::default(),
            SharedString::default(),
            SharedString::default(),
            SharedString::default(),
            SharedString::default(),
            false,
            SharedString::default(),
            0,
            SharedString::default(),
            0,
        )
    };
    MessageItemData {
        id: SharedString::from(m.id.as_str()),
        is_date_separator: m.is_date_separator,
        date_label: SharedString::from(m.date_label.as_str()),
        is_system: m.is_system,
        author_name: SharedString::from(m.author_name.as_str()),
        author_color_idx: m.author_color_idx,
        author_letter: SharedString::from(m.author_letter.as_str()),
        has_author_avatar,
        author_avatar,
        show_author_name: m.show_author_name,
        show_avatar: m.show_avatar,
        is_outgoing: m.is_outgoing,
        text: SharedString::from(m.text.as_str()),
        styled_text,
        time_label: SharedString::from(m.time_label.as_str()),
        is_read: m.is_read,
        is_edited: m.is_edited,
        is_deleted: m.is_deleted,
        is_pinned: m.is_pinned,
        reply_author: SharedString::from(m.reply_author.as_str()),
        reply_preview: SharedString::from(m.reply_preview.as_str()),
        forward_from: SharedString::from(m.forward_from.as_str()),
        has_file: m.has_file,
        is_image: m.is_image,
        is_audio: m.is_audio,
        file_name: SharedString::from(m.file_name.as_str()),
        file_size: SharedString::from(m.file_size_label.as_str()),
        audio_duration: SharedString::from(m.audio_duration_label.as_str()),
        is_audio_playing: m.is_audio_playing,
        is_audio_paused: m.is_audio_paused,
        has_preview,
        preview_image,
        preview_width,
        preview_height,
        file_downloaded: m.file_downloaded,
        download_progress: m.download_progress,
        reactions_summary: ModelRc::new(VecModel::from(reactions)),
        selected: selected_ids.contains(&m.id),
        is_ticket_card,
        ticket_id,
        ticket_number,
        ticket_kind,
        ticket_author,
        ticket_title,
        ticket_deadline,
        ticket_overdue,
        ticket_status,
        ticket_status_kind,
        ticket_executor_letter,
        ticket_executor_color,
    }
}

pub fn ticket_to_data(t: &TicketSummaryVm, selected_id: Option<&str>) -> TicketItemData {
    let client_letter = app_model::format::avatar_letter(&t.client_name);
    let client_color = app_model::format::color_index_for_name(&t.client_name);
    let exec_letter = app_model::format::avatar_letter(&t.executor_name);
    let exec_color = app_model::format::color_index_for_name(&t.executor_name);
    let (deadline_date, deadline_time) = match t.deadline_label.trim().split_once(' ') {
        Some((d, tm)) => (d.trim(), tm.trim()),
        None => (t.deadline_label.trim(), ""),
    };
    TicketItemData {
        id: SharedString::from(t.id.as_str()),
        number: SharedString::from(t.number.as_str()),
        title: SharedString::from(t.title.as_str()),
        kind_label: SharedString::from(if t.kind_label.is_empty() {
            t.type_label.as_str()
        } else {
            t.kind_label.as_str()
        }),
        client_name: SharedString::from(t.client_name.as_str()),
        client_company: SharedString::from(t.client_company.as_str()),
        client_letter: SharedString::from(client_letter),
        client_color_idx: client_color,
        executor_name: SharedString::from(t.executor_name.as_str()),
        executor_company: SharedString::default(),
        executor_letter: SharedString::from(exec_letter),
        executor_color_idx: exec_color,
        status_label: SharedString::from(t.status_label.as_str()),
        status_color_kind: t.status_color_kind,
        priority_label: SharedString::from(t.priority_label.as_str()),
        priority_kind: t.priority_kind,
        created_label: SharedString::from(t.created_label.as_str()),
        deadline_label: SharedString::from(t.deadline_label.as_str()),
        deadline_date: SharedString::from(deadline_date),
        deadline_time: SharedString::from(deadline_time),
        deadline_overdue: t.deadline_overdue,
        updated_label: SharedString::from(t.updated_label.as_str()),
        unread_count: t.unread_count,
        is_watched: t.is_subscribed,
        is_selected: selected_id == Some(t.id.as_str()),
    }
}

pub fn apply_ticket_detail(ui: &MainWindow, models: &mut UiModels, detail: TicketDetailVm) {
    models.selected_ticket_id = Some(detail.summary.id.clone());
    for i in 0..models.tickets.row_count() {
        if let Some(mut row) = models.tickets.row_data(i) {
            let should_select = row.id.as_str() == detail.summary.id.as_str();
            if row.is_selected != should_select {
                row.is_selected = should_select;
                models.tickets.set_row_data(i, row);
            }
        }
    }
    ui.set_ticket_number(SharedString::from(detail.summary.number.as_str()));
    ui.set_ticket_created(SharedString::from(detail.summary.created_label.as_str()));
    ui.set_ticket_title(SharedString::from(detail.summary.title.as_str()));
    ui.set_ticket_status_id(SharedString::from(detail.status_id.as_str()));
    ui.set_ticket_status(SharedString::from(detail.summary.status_label.as_str()));
    ui.set_ticket_status_kind(detail.summary.status_color_kind);
    ui.set_ticket_priority_code(SharedString::from(detail.priority_code.as_str()));
    ui.set_ticket_priority(SharedString::from(detail.summary.priority_label.as_str()));
    ui.set_ticket_client(SharedString::from(detail.summary.client_name.as_str()));
    ui.set_ticket_line(SharedString::from(detail.line_name.as_str()));
    ui.set_ticket_author(SharedString::from(detail.author_name.as_str()));
    ui.set_ticket_executor_id(SharedString::from(detail.executor_id.as_str()));
    ui.set_ticket_executor(SharedString::from(detail.executor_name.as_str()));
    ui.set_ticket_channel_id(SharedString::from(detail.channel_id.as_str()));
    ui.set_ticket_channel(SharedString::from(detail.channel_label.as_str()));
    ui.set_ticket_type_id(SharedString::from(detail.type_id.as_str()));
    ui.set_ticket_type(SharedString::from(detail.type_label.as_str()));
    ui.set_ticket_kind_id(SharedString::from(detail.kind_id.as_str()));
    ui.set_ticket_kind(SharedString::from(detail.kind_label.as_str()));
    ui.set_ticket_duration_hhmm(SharedString::from(detail.duration_hhmm.as_str()));
    ui.set_ticket_deadline(SharedString::from(detail.deadline_label.as_str()));
    ui.set_ticket_description(SharedString::from(detail.description.as_str()));
    ui.set_ticket_result(SharedString::from(detail.result.as_str()));
    ui.set_ticket_is_subscribed(detail.is_subscribed);
    ui.set_ticket_subscription_label(SharedString::from(detail.subscription_label.as_str()));

    let files: Vec<TicketFileData> = detail
        .files
        .iter()
        .map(|f| TicketFileData {
            id: SharedString::from(f.id.as_str()),
            name: SharedString::from(f.name.as_str()),
            size_label: SharedString::from(f.size_label.as_str()),
        })
        .collect();
    models.ticket_files.set_vec(files);

    let msgs: Vec<TicketMessageData> = detail
        .messages
        .iter()
        .map(|m| TicketMessageData {
            id: SharedString::from(m.id.as_str()),
            message_id: SharedString::from(m.message_id.as_str()),
            is_date_separator: m.is_date_separator,
            date_label: SharedString::from(m.date_label.as_str()),
            author_name: SharedString::from(m.author_name.as_str()),
            author_letter: SharedString::from(app_model::format::avatar_letter(&m.author_name)),
            author_color_idx: app_model::format::color_index_for_name(&m.author_name),
            text: SharedString::from(m.text.as_str()),
            time_label: SharedString::from(m.time_label.as_str()),
            is_system: m.is_system,
            is_outgoing: m.is_outgoing,
            is_edited: m.is_edited,
            is_deleted: m.is_deleted,
            can_edit: m.can_edit,
        })
        .collect();
    models.ticket_messages.set_vec(msgs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn ui_models_evicts_oldest_avatars_and_previews_at_limit() {
        let mut m = UiModels::default();
        m.insert_avatar_with_limit("av1".into(), Image::default(), 2);
        m.insert_avatar_with_limit("av2".into(), Image::default(), 2);
        // Touch av1 so av2 becomes oldest
        m.insert_avatar_with_limit("av1".into(), Image::default(), 2);
        m.insert_avatar_with_limit("av3".into(), Image::default(), 2);
        assert_eq!(m.avatars.len(), 2);
        assert!(m.avatars.contains_key("av1"));
        assert!(!m.avatars.contains_key("av2"));
        assert!(m.avatars.contains_key("av3"));

        m.insert_preview_with_limit("m1".into(), Image::default(), (100.0, 80.0), 2);
        m.insert_preview_with_limit("m2".into(), Image::default(), (120.0, 90.0), 2);
        m.insert_preview_with_limit("m3".into(), Image::default(), (140.0, 100.0), 2);
        assert_eq!(m.previews.len(), 2);
        assert_eq!(m.preview_sizes.len(), 2);
        assert!(!m.previews.contains_key("m1"));
        assert!(!m.preview_sizes.contains_key("m1"));
        assert!(m.previews.contains_key("m2"));
        assert!(m.previews.contains_key("m3"));
    }

    #[test]
    fn ui_models_clear_for_logout_resets_all_session_fields() {
        let mut m = UiModels {
            demo_mode: true,
            birthday_notify_days: 14,
            ..Default::default()
        };
        m.insert_avatar("https://example.test/a.png".into(), Image::default());
        m.insert_preview("msg-1".into(), Image::default(), (200.0, 120.0));
        m.viewer_message_id = Some("msg-1".into());
        m.viewer_last_frame = Some((
            "secret.png".into(),
            RgbaFrame {
                width: 1,
                height: 1,
                pixels: Arc::new(vec![0, 0, 0, 255]),
            },
        ));
        m.tickets.push(TicketItemData::default());
        m.home_tickets.push(TicketItemData::default());
        m.ticket_statuses.push(TicketOptionData::default());
        m.ticket_kinds.push(TicketOptionData::default());
        m.ticket_types.push(TicketOptionData::default());
        m.ticket_channels.push(TicketOptionData::default());
        m.ticket_executors.push(TicketOptionData::default());
        m.ticket_create_lines.push(TicketOptionData::default());
        m.ticket_create_clients.push(TicketOptionData::default());
        m.ticket_create_kinds.push(TicketOptionData::default());
        m.ticket_create_types.push(TicketOptionData::default());
        m.ticket_files.push(TicketFileData::default());
        m.ticket_messages.push(TicketMessageData::default());
        m.chat_search_results.push(ChatSearchResultData::default());
        m.side_members.push(SideMemberData::default());
        m.side_files.push(SideFileData::default());
        m.side_common_groups.push(CommonGroupData::default());
        m.mentions.push(MentionCandidate::default());
        m.client_lines.push(ClientLineData::default());
        m.devices.push(DeviceItemData::default());
        m.host_checks.push(HostCheckRow::default());
        m.last_diagnostics_log = "sensitive diagnostic log".into();
        m.selected_ticket_id = Some("tk-42".into());
        m.own_agent_id = "me-1".into();
        m.own_avatar_url = Some("https://example.test/me.png".into());
        m.active_chat_key = "p2p:u1".into();
        m.active_chat_avatar_url = Some("https://example.test/u1.png".into());
        m.chat_search_query = "секрет".into();
        m.chat_avatar_urls.insert("p2p:u1".into(), "u".into());
        m.msg_avatar_urls.insert("m1".into(), "u".into());
        m.client_line_avatar_urls.insert("l1".into(), "u".into());
        m.qr_expired_at_ms = Some(123456);
        m.pending_terminate_device = Some(PendingDeviceTerminate::AllOthers);
        m.pending_prepend_height = Some(420.0);
        m.pending_scroll_msg = Some(("p2p:u1".into(), "m1".into()));

        m.clear_for_logout();

        assert!(m.demo_mode, "launch flag demo_mode must be preserved");
        assert_eq!(m.birthday_notify_days, 14, "settings field must be preserved");
        assert!(m.avatars.is_empty());
        assert!(m.avatar_order.is_empty());
        assert!(m.previews.is_empty());
        assert!(m.preview_order.is_empty());
        assert!(m.preview_sizes.is_empty());
        assert!(m.viewer_message_id.is_none());
        assert!(m.viewer_last_frame.is_none());
        assert_eq!(m.tickets.row_count(), 0);
        assert_eq!(m.home_tickets.row_count(), 0);
        assert_eq!(m.ticket_statuses.row_count(), 0);
        assert_eq!(m.ticket_kinds.row_count(), 0);
        assert_eq!(m.ticket_types.row_count(), 0);
        assert_eq!(m.ticket_channels.row_count(), 0);
        assert_eq!(m.ticket_executors.row_count(), 0);
        assert_eq!(m.ticket_create_lines.row_count(), 0);
        assert_eq!(m.ticket_create_clients.row_count(), 0);
        assert_eq!(m.ticket_create_kinds.row_count(), 0);
        assert_eq!(m.ticket_create_types.row_count(), 0);
        assert_eq!(m.ticket_files.row_count(), 0);
        assert_eq!(m.ticket_messages.row_count(), 0);
        assert_eq!(m.chat_search_results.row_count(), 0);
        assert_eq!(m.side_members.row_count(), 0);
        assert_eq!(m.side_files.row_count(), 0);
        assert_eq!(m.side_common_groups.row_count(), 0);
        assert_eq!(m.mentions.row_count(), 0);
        assert_eq!(m.client_lines.row_count(), 0);
        assert_eq!(m.devices.row_count(), 0);
        assert_eq!(m.host_checks.row_count(), 0);
        assert!(m.last_diagnostics_log.is_empty());
        assert!(m.selected_ticket_id.is_none());
        assert!(m.own_agent_id.is_empty());
        assert!(m.own_avatar_url.is_none());
        assert!(m.active_chat_key.is_empty());
        assert!(m.active_chat_avatar_url.is_none());
        assert!(m.chat_search_query.is_empty());
        assert!(m.chat_avatar_urls.is_empty());
        assert!(m.msg_avatar_urls.is_empty());
        assert!(m.client_line_avatar_urls.is_empty());
        assert!(m.qr_expired_at_ms.is_none());
        assert!(m.pending_terminate_device.is_none());
        assert!(m.pending_prepend_height.is_none());
        assert!(m.pending_scroll_msg.is_none());
    }
}
