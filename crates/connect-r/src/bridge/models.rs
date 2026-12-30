use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use app_model::media::RgbaFrame;
use app_model::state::{ChatListItem, MessageItem, TicketDetailVm, TicketSummaryVm};
use slint::{Image, Model, ModelRc, SharedString, VecModel};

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
    pub chat_index: HashMap<String, usize>,
    pub msg_index: HashMap<String, usize>,
    pub selected_msg_ids: HashSet<String>,
    pub pending_forward_msg_ids: Vec<String>,
    pub picker_selected_keys: HashSet<String>,
    pub avatars: HashMap<String, Image>,
    pub chat_avatar_urls: HashMap<String, String>,
    pub msg_avatar_urls: HashMap<String, String>,
    pub client_line_avatar_urls: HashMap<String, String>,
    pub previews: HashMap<String, Image>,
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
            chat_index: HashMap::new(),
            msg_index: HashMap::new(),
            selected_msg_ids: HashSet::new(),
            pending_forward_msg_ids: Vec::new(),
            picker_selected_keys: HashSet::new(),
            avatars: HashMap::new(),
            chat_avatar_urls: HashMap::new(),
            msg_avatar_urls: HashMap::new(),
            client_line_avatar_urls: HashMap::new(),
            previews: HashMap::new(),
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

pub fn chat_to_data(
    item: &ChatListItem,
    avatars: &HashMap<String, Image>,
    section_header: &str,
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
