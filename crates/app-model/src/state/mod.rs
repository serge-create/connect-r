pub mod chats;
pub mod messages;
pub mod tickets;

pub use chats::*;
pub use messages::*;
pub use tickets::*;

use std::path::PathBuf;

use chrono::{DateTime, Local, NaiveDateTime, Utc};
use connect_core::{
    ActiveSessionResponse, ChatKind, ChatSummary, HostCheckResult, HostCheckStatus,
    HostCheckTarget, TicketSummary, MAX_UPLOAD_FILE_BYTES,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting(String),
    Polling,
}

impl ConnectionState {
    pub fn label_ru(&self) -> String {
        match self {
            ConnectionState::Disconnected => "Нет подключения".to_string(),
            ConnectionState::Connecting => "Подключение…".to_string(),
            ConnectionState::Connected => "В сети".to_string(),
            ConnectionState::Reconnecting(reason) => {
                if reason.is_empty() {
                    "Переподключение…".to_string()
                } else {
                    format!("Переподключение ({reason})")
                }
            }
            ConnectionState::Polling => "Обновление (REST)".to_string(),
        }
    }

    pub fn is_quiet_warning(&self) -> bool {
        matches!(
            self,
            ConnectionState::Disconnected
                | ConnectionState::Reconnecting(_)
                | ConnectionState::Polling
        )
    }

    pub fn is_xmpp_connected(&self) -> bool {
        matches!(self, ConnectionState::Connected)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnProfile {
    pub display_name: String,
    pub surname: String,
    pub name: String,
    pub patronymic: String,
    pub login: String,
    pub email: String,
    pub post: String,
    pub department: String,
    pub phone: String,
    pub birthday: String,
    pub organization_name: String,
    pub avatar_url: Option<String>,
}

impl OwnProfile {
    pub fn from_session(session: &connect_core::SessionState) -> Self {
        Self {
            display_name: session.user_display_name.clone(),
            surname: session.user_surname.clone(),
            name: session.user_name.clone(),
            patronymic: session.user_patronymic.clone(),
            login: session.login.clone(),
            email: session.user_email.clone(),
            post: session.user_post.clone(),
            department: session.user_department.clone(),
            phone: session.user_phone.clone(),
            birthday: session.user_birthday.clone(),
            organization_name: session.organization_name.clone(),
            avatar_url: session.user_avatar_url.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCheckItem {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub protocol: String,
    pub status: HostCheckStatus,
    pub latency_ms: Option<u64>,
    pub detail: String,
}

impl HostCheckItem {
    pub fn checking(target: &HostCheckTarget) -> Self {
        Self {
            label: target.label.clone(),
            host: target.host.clone(),
            port: target.port,
            protocol: target.protocol.as_str().to_string(),
            status: HostCheckStatus::Checking,
            latency_ms: None,
            detail: String::new(),
        }
    }

    pub fn from_result(r: &HostCheckResult) -> Self {
        Self {
            label: r.label.clone(),
            host: r.host.clone(),
            port: r.port,
            protocol: r.protocol.as_str().to_string(),
            status: r.status,
            latency_ms: r.latency_ms,
            detail: r.detail.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSessionItem {
    pub token: String,
    pub session_id: String,
    pub device_name: String,
    pub location_name: String,
    pub app_type: i32,
    pub is_online: bool,
    pub is_current: bool,
    pub subtitle: String,
    pub end_at: Option<String>,
}

/// Cleans verbose OS/build strings matching original `ActiveDeviceModel.getDeviceName`:
/// - `app_type == 1` (Windows): strip prefix before `"Windows"`, strip `"build ..."` before last `'v'`.
/// - `app_type == 3` (Android): strip `"(api..."` before last `'v'`, strip trailing `"(build)"`.
/// - `app_type == 5` (Linux): strip `"build ..."` before last `'v'`.
/// - `app_type == 6` (macOS): strip prefix before `"macOS"`, strip `"build ..."` before last `'v'` (preserve leading lowercase `'m'`).
/// - `app_type == 4` (iOS) / `2` (Web) / others: raw trimmed name.
pub fn clean_device_name(raw: &str, app_type: i32) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return match app_type {
            1 => "Windows".to_string(),
            2 => "Веб-клиент".to_string(),
            3 => "Android".to_string(),
            4 => "iOS".to_string(),
            5 => "Linux".to_string(),
            6 => "macOS".to_string(),
            _ => "Устройство".to_string(),
        };
    }

    let mut s = trimmed.to_string();
    match app_type {
        1 => {
            if let Some(pos) = s.find("Windows") {
                s = s[pos..].to_string();
            }
            s = strip_segment_before_last_v(&s, "build");
        }
        3 => {
            s = strip_segment_before_last_v(&s, "(api");
            if let Some(paren) = s.rfind('(') {
                if s.ends_with(')') && paren > 0 {
                    s = s[..paren].trim_end().to_string();
                }
            }
        }
        5 => {
            s = strip_segment_before_last_v(&s, "build");
        }
        6 => {
            if let Some(pos) = s.find("macOS") {
                s = s[pos..].to_string();
            }
            s = strip_segment_before_last_v(&s, "build");
        }
        _ => {}
    }

    let cleaned = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return trimmed.to_string();
    }
    if matches!(app_type, 4 | 6) {
        cleaned
    } else {
        let mut chars = cleaned.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => cleaned,
        }
    }
}

fn strip_segment_before_last_v(s: &str, marker: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let Some(start) = lower.find(&marker.to_ascii_lowercase()) else {
        return s.to_string();
    };
    if let Some(v_rel) = lower[start..].rfind('v') {
        let v_pos = start + v_rel;
        if v_pos > start {
            let prefix = s[..start].trim_end();
            let suffix = &s[v_pos..];
            if prefix.is_empty() {
                return suffix.to_string();
            }
            return format!("{prefix} {suffix}");
        }
    }
    s[..start].trim_end().to_string()
}

/// Parses ISO-8601 timestamps returned by 1C-Connect REST endpoints (e.g., QR
/// `expired_at` and session `end_at`), accepting standard RFC3339 (`+03:00`/`Z`),
/// offsets without a colon (`+0300`), and naive UTC ISO strings.
pub fn parse_iso_timestamp_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f%z") {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f%z") {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f") {
        return Some(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
    }
    None
}

/// Formats RU device status subtitle matching `wave2_settings_contracts.md` §2.1.
pub fn format_device_subtitle(
    is_online: bool,
    end_at: Option<&str>,
    location: &str,
    is_current: bool,
) -> String {
    let loc = location.trim();
    if is_online {
        if loc.is_empty() {
            "Онлайн".to_string()
        } else {
            format!("Онлайн - {loc}")
        }
    } else if is_current {
        if loc.is_empty() {
            "Не в сети".to_string()
        } else {
            format!("Не в сети - {loc}")
        }
    } else {
        let prefix = match end_at.and_then(parse_iso_timestamp_utc) {
            Some(dt) => {
                let local_dt = dt.with_timezone(&Local);
                let today = Local::now().date_naive();
                if local_dt.date_naive() == today {
                    format!("Был в сети в {}", local_dt.format("%H:%M"))
                } else {
                    format!("Был в сети {}", local_dt.format("%d.%m.%Y"))
                }
            }
            None => "Не в сети".to_string(),
        };
        if loc.is_empty() {
            prefix
        } else {
            format!("{prefix} - {loc}")
        }
    }
}

/// Splits `GET v1/auth/login/` sessions into `(current_device, other_devices)`:
/// - Current device is matched by `session_id == current_session_id` and its `is_online`
///   tracks real `xmpp_connected`.
/// - Other devices are sorted online-first, then offline descending by `end_at`.
pub fn build_active_sessions_vm(
    raw: &[ActiveSessionResponse],
    current_session_id: &str,
    xmpp_connected: bool,
) -> (Option<ActiveSessionItem>, Vec<ActiveSessionItem>) {
    let mut current: Option<ActiveSessionItem> = None;
    let mut others_with_ts: Vec<(bool, i64, ActiveSessionItem)> = Vec::new();

    for r in raw {
        let is_current = !current_session_id.is_empty() && r.session_id == current_session_id;
        let end_at_clean = r
            .end_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let is_online = if is_current {
            xmpp_connected
        } else {
            end_at_clean.is_none()
        };
        let device_name = clean_device_name(&r.device_name, r.app_type);
        let location_name = r.location_name.trim().to_string();
        let subtitle =
            format_device_subtitle(is_online, end_at_clean.as_deref(), &location_name, is_current);

        let item = ActiveSessionItem {
            token: r.token.clone(),
            session_id: r.session_id.clone(),
            device_name,
            location_name,
            app_type: r.app_type,
            is_online,
            is_current,
            subtitle,
            end_at: end_at_clean.clone(),
        };

        if is_current {
            current = Some(item);
        } else {
            let ts = end_at_clean
                .as_deref()
                .and_then(parse_iso_timestamp_utc)
                .map(|dt| dt.timestamp_millis())
                .unwrap_or(0);
            others_with_ts.push((is_online, ts, item));
        }
    }

    // Online sessions first; offline sessions sorted descending by end_at timestamp.
    others_with_ts.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let others = others_with_ts.into_iter().map(|(_, _, it)| it).collect();
    (current, others)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoDownloadSettings {
    pub enabled_line: bool,
    pub enabled_ticket: bool,
    pub enabled_personal: bool,
    pub enabled_group: bool,
    /// Maximum size in MiB (`0` = any size up to the 100 MiB safe download cap).
    pub max_size_mb: u32,
    pub downloads_dir: Option<PathBuf>,
}

impl Default for AutoDownloadSettings {
    fn default() -> Self {
        Self {
            enabled_line: true,
            enabled_ticket: true,
            enabled_personal: true,
            enabled_group: true,
            max_size_mb: 1,
            downloads_dir: None,
        }
    }
}

/// Evaluates whether an incoming chat attachment should be auto-downloaded
/// according to per-chat-type flags and the exact binary MiB (`1024 * 1024`)
/// size limit (`max_size_mb == 0` means any size up to `MAX_UPLOAD_FILE_BYTES`).
pub fn should_auto_download(
    chat_kind: ChatKind,
    file_size: Option<i64>,
    settings: &AutoDownloadSettings,
) -> bool {
    let kind_enabled = match chat_kind {
        ChatKind::P2P | ChatKind::BusinessContact => settings.enabled_personal,
        ChatKind::Conference => settings.enabled_group,
        ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => settings.enabled_line,
    };
    if !kind_enabled {
        return false;
    }
    size_within_auto_download_limit(file_size, settings.max_size_mb)
}

/// Evaluates whether a ticket file should be auto-downloaded.
pub fn should_auto_download_ticket_file(file_size: i64, settings: &AutoDownloadSettings) -> bool {
    if !settings.enabled_ticket {
        return false;
    }
    size_within_auto_download_limit(Some(file_size), settings.max_size_mb)
}

fn size_within_auto_download_limit(file_size: Option<i64>, max_size_mb: u32) -> bool {
    match file_size {
        Some(sz) if sz < 0 => false,
        Some(sz) => {
            let sz_u64 = sz as u64;
            if sz_u64 > MAX_UPLOAD_FILE_BYTES {
                return false;
            }
            if max_size_mb == 0 {
                true
            } else {
                sz_u64 <= u64::from(max_size_mb) * 1024 * 1024
            }
        }
        None => max_size_mb == 0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnreadCounters {
    pub total: i32,
    pub contacts: i32,
    pub lines: i32,
    pub clients: i32,
    pub tickets: i32,
}

pub fn compute_unread_counters(
    chats: &[ChatSummary],
    tickets: &[TicketSummary],
    home_tickets: &[TicketSummary],
) -> UnreadCounters {
    let mut contacts = 0i32;
    let mut lines = 0i32;
    let mut clients = 0i32;
    for c in chats {
        let u = c.unread_count.max(0);
        match c.kind {
            ChatKind::P2P | ChatKind::Conference | ChatKind::BusinessContact => contacts += u,
            ChatKind::SupportLineReceived => lines += u,
            ChatKind::SupportLineProvided => clients += u,
        }
    }
    let mut seen_unread_tickets: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for t in tickets.iter().chain(home_tickets.iter()) {
        if t.unread_count > 0 && !t.id.is_empty() {
            seen_unread_tickets.insert(t.id.as_str());
        }
    }
    UnreadCounters {
        total: contacts + lines + clients,
        contacts,
        lines,
        clients,
        tickets: seen_unread_tickets.len() as i32,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::presence::PresenceTracker;
    use connect_core::{ChatMessage, MessageReaction};

    fn sample_msg(
        id: &str,
        author: &str,
        name: &str,
        text: &str,
        time: &str,
        outgoing: bool,
    ) -> ChatMessage {
        ChatMessage {
            id: id.to_string(),
            chat_key: "conf:1".to_string(),
            author_id: author.to_string(),
            author_name: name.to_string(),
            author_avatar_url: None,
            text: text.to_string(),
            raw_message: None,
            time: time.to_string(),
            read_time: None,
            state: "sent".to_string(),
            msg_type: 1,
            is_outgoing: outgoing,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id: None,
            reply_preview: None,
            forward_from: None,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        }
    }

    #[test]
    fn group_burst_shows_author_on_first_and_avatar_on_last() {
        let msgs = vec![
            sample_msg(
                "1",
                "u1",
                "Петров Алексей",
                "Привет",
                "2026-12-17T10:00:00Z",
                false,
            ),
            sample_msg(
                "2",
                "u1",
                "Петров Алексей",
                "Второе",
                "2026-12-17T10:01:00Z",
                false,
            ),
            sample_msg("3", "me", "Я", "Ок", "2026-12-17T10:02:00Z", true),
            sample_msg(
                "4",
                "u2",
                "Сидоров Дмитрий",
                "Готово",
                "2026-12-18T09:00:00Z",
                false,
            ),
        ];

        let feed = build_message_feed("conf:1", true, "me", &msgs, None, &HashMap::new());
        assert_eq!(feed.len(), 6);
        assert!(feed[0].is_date_separator);
        assert_eq!(feed[0].date_label, "17 декабря 2026");

        assert!(feed[1].show_author_name);
        assert!(!feed[1].show_avatar);
        assert!(!feed[2].show_author_name);
        assert!(feed[2].show_avatar);

        assert!(!feed[3].show_author_name);
        assert!(feed[3].show_avatar);

        assert!(feed[4].is_date_separator);
        assert_eq!(feed[4].date_label, "18 декабря 2026");
        assert!(feed[5].show_author_name);
        assert!(feed[5].show_avatar);
    }

    #[test]
    fn reactions_aggregate_correctly() {
        let raw = vec![
            MessageReaction {
                user_id: "u1".to_string(),
                value: "👍".to_string(),
            },
            MessageReaction {
                user_id: "me".to_string(),
                value: "👍".to_string(),
            },
            MessageReaction {
                user_id: "u2".to_string(),
                value: "🔥".to_string(),
            },
        ];
        let agg = aggregate_reactions(&raw, "me");
        assert_eq!(agg.len(), 2);
        assert_eq!(agg[0].emoji, "👍");
        assert_eq!(agg[0].count, 2);
        assert!(agg[0].own);
        assert_eq!(agg[1].emoji, "🔥");
        assert_eq!(agg[1].count, 1);
        assert!(!agg[1].own);
    }

    #[test]
    fn humanizes_ticket_service_prefixes() {
        assert_eq!(
            humanize_ticket_service_text("CHANGE: обновлён срок"),
            "Изменение: обновлён срок"
        );
        assert_eq!(
            humanize_ticket_service_text("STAGE: В работе"),
            "Статус: В работе"
        );
        assert_eq!(
            humanize_ticket_service_text("ASSIGN: Петрова А.С."),
            "Назначен исполнитель: Петрова А.С."
        );
        assert_eq!(
            humanize_ticket_service_text("CLOSE:"),
            "Заявка завершена"
        );
    }

    #[test]
    fn formats_selected_messages_as_plain_text() {
        let m1 = MessageItem {
            id: "1".into(),
            chat_key: "p2p:1".into(),
            is_date_separator: false,
            date_label: String::new(),
            is_system: false,
            author_id: "u1".into(),
            author_name: "Петрова Анна Сергеевна".into(),
            author_color_idx: 0,
            author_avatar_url: None,
            author_letter: "П".into(),
            show_author_name: true,
            show_avatar: true,
            is_outgoing: false,
            text: "Добрый день!".into(),
            time_label: "10:15".into(),
            time_raw: String::new(),
            is_read: true,
            is_edited: false,
            is_deleted: false,
            is_pinned: false,
            reply_to_id: String::new(),
            reply_author: String::new(),
            reply_preview: String::new(),
            forward_from: String::new(),
            has_file: false,
            is_image: false,
            is_audio: false,
            file_name: String::new(),
            file_size_label: String::new(),
            audio_duration_label: String::new(),
            local_path: String::new(),
            is_audio_playing: false,
            is_audio_paused: false,
            preview_url: None,
            file_downloaded: false,
            download_progress: -1,
            reactions: Vec::new(),
            ticket_card: None,
        };
        let mut m2 = m1.clone();
        m2.id = "2".into();
        m2.author_name = "Иванов Иван Иванович".into();
        m2.is_outgoing = true;
        m2.text = "Привет, проверяю!".into();
        m2.time_label = "10:16".into();
        let text = format_selected_messages_as_text(&[&m1, &m2]);
        assert_eq!(
            text,
            "Петрова Анна Сергеевна (10:15):\nДобрый день!\n\nИванов Иван Иванович (10:16):\nПривет, проверяю!"
        );
    }

    #[test]
    fn ticket_system_data_resolves_labels_and_durations() {
        let sys = connect_core::TicketSystemData {
            statuses: vec![
                connect_core::TicketStatus {
                    id: "st-open".into(),
                    name: "В работе".into(),
                    status_type: "in_work".into(),
                    is_deleted: false,
                    ..Default::default()
                },
                connect_core::TicketStatus {
                    id: "st-done".into(),
                    name: "Завершена".into(),
                    status_type: "finished".into(),
                    is_deleted: false,
                    ..Default::default()
                },
            ],
            channels: vec![connect_core::TicketChannel {
                id: "ch-1".into(),
                name: "Чат".into(),
                is_deleted: false,
                ..Default::default()
            }],
            kinds: vec![connect_core::TicketKind {
                id: "k-1".into(),
                name: "Консультация".into(),
                is_deleted: false,
                ..Default::default()
            }],
            types: vec![connect_core::TicketType {
                id: "t-1".into(),
                name: "Вопрос".into(),
                is_deleted: false,
                ..Default::default()
            }],
        };
        assert_eq!(sys.open_status_ids(), vec!["st-open".to_string()]);
        assert_eq!(sys.closed_status_ids(), vec!["st-done".to_string()]);
        assert_eq!(
            sys.all_active_status_ids(),
            vec!["st-open".to_string(), "st-done".to_string()]
        );
        let summary = TicketSummary {
            id: "tk-1".into(),
            number: "42".into(),
            summary: "Тест".into(),
            status_id: "st-open".into(),
            kind_id: "k-1".into(),
            type_id: "t-1".into(),
            channel_id: "ch-1".into(),
            priority: "HIGH".into(),
            duration: 5400,
            ..Default::default()
        };
        let vm = build_ticket_summary_vm(&summary, &sys);
        assert_eq!(vm.status_label, "В работе");
        assert_eq!(vm.kind_label, "Консультация");
        assert_eq!(vm.type_label, "Вопрос");
        assert_eq!(vm.channel_label, "Чат");
        assert_eq!(vm.duration_hhmm, "01:30");
        assert_eq!(validate_duration_hhmm("02:45").unwrap(), 9900);
        assert!(validate_duration_hhmm("bad").is_err());
    }

    #[test]
    fn filters_zero_uuid_and_empty_statuses() {
        let ids = valid_ticket_status_ids(vec![
            ZERO_UUID.to_string(),
            "".to_string(),
            "   ".to_string(),
            "st-work".to_string(),
        ]);
        assert_eq!(ids, vec!["st-work".to_string()]);

        let sys = connect_core::TicketSystemData {
            statuses: vec![
                connect_core::TicketStatus {
                    id: ZERO_UUID.to_string(),
                    name: String::new(),
                    status_type: "NEW".into(),
                    is_deleted: false,
                    ..Default::default()
                },
                connect_core::TicketStatus {
                    id: "st-work".to_string(),
                    name: "Выполняется".into(),
                    status_type: "WORK".into(),
                    is_deleted: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let opts = build_ticket_system_options_vm(&sys);
        assert_eq!(opts.statuses.len(), 1);
        assert_eq!(opts.statuses[0].id, "st-work");
    }

    #[test]
    fn attachment_downloaded_checks_local_and_downloads_dir() {
        let tmp = std::env::temp_dir().join(format!("app_model_dl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let mut msg = sample_msg("m-file-1", "u1", "Автор", "", "2026-12-27T10:00:00Z", false);
        msg.msg_type = 70;
        msg.file_name = Some("report.pdf".into());
        assert!(!is_attachment_downloaded(&tmp, &msg));

        let expected = expected_download_path(&tmp, &msg);
        std::fs::create_dir_all(expected.parent().unwrap()).unwrap();
        std::fs::write(&expected, b"%PDF-1.4").unwrap();
        assert!(is_attachment_downloaded(&tmp, &msg));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sanitize_file_name_and_dangerous_extensions() {
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_file_name("CON .txt"), "_CON .txt");
        assert_eq!(sanitize_file_name("NUL.pdf"), "_NUL.pdf");
        assert_eq!(sanitize_file_name("COM1"), "_COM1");
        assert_eq!(sanitize_file_name("LPT9.log"), "_LPT9.log");
        assert_eq!(sanitize_file_name("..."), "file");
        assert_eq!(sanitize_file_name("a/b:c*d?.txt"), "a_b_c_d_.txt");
        assert_eq!(sanitize_file_name("../../evil.exe"), "_.._evil.exe");

        // Alternating trailing dots/spaces must be stripped completely so Windows
        // ShellExecuteW cannot strip a trailing dot and execute evil.exe.
        let evil_trailing = sanitize_file_name("evil.exe. .");
        assert_eq!(evil_trailing, "evil.exe");
        assert!(is_dangerous_extension(std::path::Path::new(&evil_trailing)));

        // BiDi override spoofing (RLO U+202E) must be stripped.
        let bidi = sanitize_file_name("doc\u{202E}gpj.exe");
        assert!(!bidi.contains('\u{202E}'));
        assert_eq!(bidi, "docgpj.exe");
        assert!(is_dangerous_extension(std::path::Path::new(&bidi)));

        let long = format!("{}.pdf", "а".repeat(200));
        let sanitized = sanitize_file_name(&long);
        assert!(sanitized.chars().count() <= 100);
        assert!(sanitized.ends_with(".pdf"));

        // Dangerous extension checks including trailing spaces/dots & extended Windows list.
        for bad in [
            "setup.exe",
            "SCRIPT.BAT",
            "payload.ps1",
            "shortcut.lnk",
            "evil.exe. .",
            "payload.exe ",
            "payload.exe.",
            "console.msc",
            "link.url",
            "disk.iso",
            "help.chm",
            "pkg.msix",
            "drive.vhd",
            "script.pyw",
            "run.sh",
            "leak.scf",
        ] {
            assert!(
                is_dangerous_extension(std::path::Path::new(bad)),
                "expected dangerous extension for {bad:?}"
            );
        }
        assert!(!is_dangerous_extension(std::path::Path::new("report.pdf")));
        assert!(!is_dangerous_extension(std::path::Path::new("photo.png")));
        assert!(!is_dangerous_extension(std::path::Path::new("README")));

        // MAX_PATH budget: long chat_key + long msg.id + long file_name stay well under 260 chars.
        let base_media = std::path::Path::new(r"C:\Users\Administrator\AppData\Local\ConnectR\media");
        let mut long_msg = sample_msg(
            &format!("msg-{}", "b".repeat(80)),
            "u1",
            "Автор",
            "",
            "2026-12-29T10:00:00Z",
            false,
        );
        long_msg.chat_key = format!("line_prov:{}:{}", "c".repeat(40), "d".repeat(40));
        long_msg.file_name = Some(format!("{}.pdf", "x".repeat(200)));
        let dl = expected_download_path(base_media, &long_msg);
        assert!(
            dl.to_string_lossy().chars().count() < 260,
            "download path exceeded MAX_PATH: {}",
            dl.display()
        );
        // Distinct long chat keys with identical prefix must not collide (hash suffix).
        let mut long_msg2 = long_msg.clone();
        long_msg2.chat_key.push('z');
        assert_ne!(
            sanitize_path_component(&long_msg.chat_key),
            sanitize_path_component(&long_msg2.chat_key)
        );

        // Audio download path isolation: traversal neutralized & same-name voice notes don't collide.
        let mut voice1 = sample_msg("m-v1", "u1", "Автор", "", "2026-12-29T10:00:00Z", false);
        voice1.chat_key = "p2p:u1".into();
        voice1.file_name = Some("voice.ogg".into());
        let mut voice2 = voice1.clone();
        voice2.id = "m-v2".into();
        let p1 = expected_audio_path(base_media, &voice1);
        let p2 = expected_audio_path(base_media, &voice2);
        assert_ne!(p1, p2);
        assert!(p1.starts_with(base_media.join("audio")));

        let mut traversal_audio = voice1.clone();
        traversal_audio.file_name = Some("../../evil.exe".into());
        let p_trav = expected_audio_path(base_media, &traversal_audio);
        assert!(p_trav.starts_with(base_media.join("audio")));
        assert!(!p_trav.to_string_lossy().contains("..\\"));
        assert!(!p_trav.to_string_lossy().contains("../"));
    }

    #[test]
    fn deadline_input_parsing_and_no_spurious_patch() {
        assert_eq!(parse_deadline_input_to_api("").unwrap(), None);
        let parsed = parse_deadline_input_to_api("17.12.2026 14:00")
            .unwrap()
            .expect("original deadline format");
        assert!(parsed.starts_with("17.12.2026 14:00"), "got: {parsed}");
        assert!(
            !parsed.contains('T') && !parsed.contains('Z'),
            "must not be RFC3339 UTC: {parsed}"
        );
        assert!(chrono::DateTime::parse_from_str(&parsed, "%d.%m.%Y %H:%M%:z").is_ok());
        let (disp, _) = format_ticket_deadline(Some(&parsed));
        assert_eq!(disp, "17.12.2026 14:00");

        let date_only = parse_deadline_input_to_api("17.12.2026")
            .unwrap()
            .expect("date only");
        assert!(date_only.starts_with("17.12.2026 00:00"), "got: {date_only}");
        assert!(parse_deadline_input_to_api("not-a-date").is_err());

        let orig = TicketSummary {
            id: "tk-1".into(),
            transaction_id: "tx-1".into(),
            summary: "Тема".into(),
            description: "Описание".into(),
            deadline: Some("17.12.2026 14:00+03:00".into()),
            priority: "STANDARD".into(),
            duration: 3600,
            ..Default::default()
        };
        let (display_dl, _) = format_ticket_deadline(orig.deadline.as_deref());
        let draft = TicketEditDraft {
            summary: orig.summary.clone(),
            description: orig.description.clone(),
            priority: orig.priority.clone(),
            deadline: display_dl,
            duration_hhmm: "01:00".into(),
            ..Default::default()
        };
        assert!(draft.build_patch_request(&orig).unwrap().is_none());
    }

    #[test]
    fn ticket_create_strict_cascades_initial_status_and_omits_empty_additional_fields() {
        let sys = connect_core::TicketSystemData {
            statuses: vec![
                connect_core::TicketStatus {
                    id: ZERO_UUID.to_string(),
                    name: String::new(),
                    status_type: "NEW".into(),
                    next_statuses: vec![
                        "st-work-early-alpha".into(),
                        "st-initial-b".into(),
                        "st-initial-a".into(),
                    ],
                    ..Default::default()
                },
                connect_core::TicketStatus {
                    id: "st-work-early-alpha".into(),
                    name: "А-Выполняется".into(),
                    status_type: "WORK".into(),
                    ..Default::default()
                },
                connect_core::TicketStatus {
                    id: "st-initial-b".into(),
                    name: "Регистрация".into(),
                    status_type: "NEW".into(),
                    ..Default::default()
                },
                connect_core::TicketStatus {
                    id: "st-initial-a".into(),
                    name: "Новая".into(),
                    status_type: "NEW".into(),
                    ..Default::default()
                },
            ],
            kinds: vec![
                connect_core::TicketKind {
                    id: "k-linked".into(),
                    name: "Связанная".into(),
                    lines: vec!["line-1".into()],
                    types: vec!["t-1".into()],
                    ..Default::default()
                },
                connect_core::TicketKind {
                    id: "k-empty-links".into(),
                    name: "Пустые связи".into(),
                    lines: vec![],
                    types: vec![],
                    ..Default::default()
                },
            ],
            types: vec![
                connect_core::TicketType {
                    id: "t-1".into(),
                    name: "Вид 1".into(),
                    ..Default::default()
                },
                connect_core::TicketType {
                    id: "t-2".into(),
                    name: "Вид 2".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        assert!(crate::format::parse_timestamp_local("0001-01-01T00:00:00Z").is_none());
        assert!(crate::format::parse_timestamp_local("0000-00-00 00:00:00").is_none());
        assert!(parse_deadline_input_to_api("31.12.2026 18:00+0300")
            .unwrap()
            .is_some());
        assert!(parse_deadline_input_to_api("31.12.2026 18:00Z")
            .unwrap()
            .is_some());

        assert_eq!(default_new_status(&sys).unwrap().id, "st-initial-a");

        assert!(ticket_kinds_for_line(&sys, "").is_empty());
        assert_eq!(ticket_kinds_for_line(&sys, "line-1").len(), 1);
        assert_eq!(ticket_kinds_for_line(&sys, "line-1")[0].id, "k-linked");
        assert!(ticket_types_for_kind(&sys, "k-empty-links").is_empty());
        assert_eq!(ticket_types_for_kind(&sys, "k-linked").len(), 1);

        let bad_draft = TicketCreateDraft {
            line_id: "line-1".into(),
            initiator_id: "u-1".into(),
            executor_id: "me-1".into(),
            kind_id: "k-empty-links".into(),
            type_id: "t-1".into(),
            channel_id: "ch-1".into(),
            ..Default::default()
        };
        assert!(bad_draft.validate_and_build(&sys).is_err());

        let ok_draft = TicketCreateDraft {
            line_id: "line-1".into(),
            initiator_id: "u-1".into(),
            executor_id: "me-1".into(),
            kind_id: "k-linked".into(),
            type_id: "t-1".into(),
            channel_id: "ch-1".into(),
            deadline: "31.12.2026 18:00".into(),
            ..Default::default()
        };
        let req = ok_draft.validate_and_build(&sys).unwrap();
        assert_eq!(req.status_id, "st-initial-a");
        assert!(req.additional_fields.is_none());
        let dl = req.deadline.unwrap();
        assert!(dl.starts_with("31.12.2026 18:00"));
        assert!(!dl.contains('T') && !dl.contains('Z'));
    }

    #[test]
    fn chat_list_item_uses_summary_fields_without_message_cache() {
        let pres = PresenceTracker::default();
        let conf = ChatSummary {
            chat_key: "conf:c-1".into(),
            kind: ChatKind::Conference,
            target_id: "c-1".into(),
            line_id: None,
            user_id: None,
            title: "Рабочая группа".into(),
            subtitle: "Конференция".into(),
            avatar_url: None,
            last_message_id: Some("m-1".into()),
            last_message_text: "Посмотрите документ".into(),
            last_message_time: Some("2026-12-27T10:00:00Z".into()),
            last_message_author_id: Some("u-2".into()),
            last_message_author_name: Some("Петрова Анна Сергеевна".into()),
            last_message_is_outgoing: false,
            last_message_read_time: None,
            last_read_message_id: Some("m-0".into()),
            last_message_type: Some(1),
            last_message_raw: None,
            member_count: Some(11),
            unread_count: 2,
            pinned_position: None,
            xmpp_domain: None,
            notifications_enabled: true,
            birthday: None,
        };
        let item = build_chat_list_item(&conf, &pres, None);
        assert_eq!(item.subtitle, "11 участников");
        assert_eq!(item.last_msg_prefix, "Петрова А.С.:");
        assert!(!item.last_msg_prefix_is_own);
        assert!(!item.last_msg_is_outgoing);
        assert!(!item.last_msg_is_read);

        let p2p_out = ChatSummary {
            chat_key: "p2p:u-2".into(),
            kind: ChatKind::P2P,
            target_id: "u-2".into(),
            line_id: None,
            user_id: None,
            title: "Петрова Анна Сергеевна".into(),
            subtitle: "Руководитель".into(),
            avatar_url: None,
            last_message_id: Some("m-2".into()),
            last_message_text: "Готово".into(),
            last_message_time: Some("2026-12-27T11:00:00Z".into()),
            last_message_author_id: Some("me-1".into()),
            last_message_author_name: Some("Иванов Иван".into()),
            last_message_is_outgoing: true,
            last_message_read_time: Some("2026-12-27T11:01:00Z".into()),
            last_read_message_id: Some("m-2".into()),
            last_message_type: Some(1),
            last_message_raw: None,
            member_count: None,
            unread_count: 0,
            pinned_position: None,
            xmpp_domain: None,
            notifications_enabled: true,
            birthday: None,
        };
        let out_item = build_chat_list_item(&p2p_out, &pres, Some("p2p:u-2"));
        assert_eq!(out_item.last_msg_prefix, "Вы:");
        assert!(out_item.last_msg_prefix_is_own);
        assert!(out_item.last_msg_is_outgoing);
        assert!(out_item.last_msg_is_read);
        assert!(out_item.is_selected);

        let mut msg = sample_msg(
            "m-a",
            "u-2",
            "Петрова Анна",
            "Привет",
            "2026-12-27T10:00:00Z",
            false,
        );
        msg.author_avatar_url = Some("https://fs.test/ava-2.png".into());
        let feed = build_message_feed("conf:c-1", true, "me-1", &[msg], None, &HashMap::new());
        let bubble = feed.iter().find(|m| !m.is_date_separator).unwrap();
        assert_eq!(
            bubble.author_avatar_url.as_deref(),
            Some("https://fs.test/ava-2.png")
        );
    }

    #[test]
    fn home_ticket_filtering_matches_original_contract() {
        let mut work_open = TicketSummary {
            id: "t-work".into(),
            status_type: "WORK".into(),
            executor_id: "me-1".into(),
            initiator_id: "u-client".into(),
            ..Default::default()
        };
        let my_open = TicketSummary {
            id: "t-my".into(),
            status_type: "NEW".into(),
            executor_id: "u-petrova".into(),
            initiator_id: "me-1".into(),
            ..Default::default()
        };
        let closed_quiet = TicketSummary {
            id: "t-closed".into(),
            status_type: "FINISHED".into(),
            executor_id: "me-1".into(),
            unread_count: 0,
            has_important_events: false,
            subscription_type: Some("none".into()),
            ..Default::default()
        };
        let closed_unread_full = TicketSummary {
            id: "t-closed-unread".into(),
            status_type: "FINISHED".into(),
            executor_id: "u-petrova".into(),
            initiator_id: "me-1".into(),
            unread_count: 2,
            subscription_type: Some("full".into()),
            ..Default::default()
        };

        assert!(ticket_matches_home(&work_open, "me-1", HomeTicketsFilter::All));
        assert!(ticket_matches_home(&work_open, "me-1", HomeTicketsFilter::Work));
        assert!(!ticket_matches_home(&work_open, "me-1", HomeTicketsFilter::My));

        assert!(ticket_matches_home(&my_open, "me-1", HomeTicketsFilter::All));
        assert!(!ticket_matches_home(&my_open, "me-1", HomeTicketsFilter::Work));
        assert!(ticket_matches_home(&my_open, "me-1", HomeTicketsFilter::My));

        assert!(!ticket_matches_home(
            &closed_quiet,
            "me-1",
            HomeTicketsFilter::All
        ));
        assert!(ticket_matches_home(
            &closed_unread_full,
            "me-1",
            HomeTicketsFilter::All
        ));
        assert!(ticket_matches_home(
            &closed_unread_full,
            "me-1",
            HomeTicketsFilter::My
        ));

        work_open.status_type = "CANCELLED".into();
        assert!(!ticket_matches_home(&work_open, "me-1", HomeTicketsFilter::All));
        work_open.has_important_events = true;
        assert!(ticket_matches_home(&work_open, "me-1", HomeTicketsFilter::Work));
    }

    #[test]
    fn chat_filter_tab_matches_only_colleagues_section_kinds() {
        assert!(ChatFilterTab::All.matches(ChatKind::P2P));
        assert!(ChatFilterTab::All.matches(ChatKind::Conference));
        assert!(ChatFilterTab::All.matches(ChatKind::BusinessContact));
        assert!(!ChatFilterTab::All.matches(ChatKind::SupportLineReceived));
        assert!(!ChatFilterTab::All.matches(ChatKind::SupportLineProvided));

        assert!(ChatFilterTab::Groups.matches(ChatKind::Conference));
        assert!(!ChatFilterTab::Groups.matches(ChatKind::P2P));
        assert!(!ChatFilterTab::Groups.matches(ChatKind::BusinessContact));
        assert!(!ChatFilterTab::Groups.matches(ChatKind::SupportLineReceived));
        assert!(!ChatFilterTab::Groups.matches(ChatKind::SupportLineProvided));

        assert!(ChatFilterTab::Colleagues.matches(ChatKind::P2P));
        assert!(!ChatFilterTab::Colleagues.matches(ChatKind::BusinessContact));
        assert!(!ChatFilterTab::Colleagues.matches(ChatKind::Conference));
        assert!(!ChatFilterTab::Colleagues.matches(ChatKind::SupportLineReceived));
        assert!(!ChatFilterTab::Colleagues.matches(ChatKind::SupportLineProvided));

        assert!(ChatFilterTab::Other.matches(ChatKind::BusinessContact));
        assert!(!ChatFilterTab::Other.matches(ChatKind::P2P));
        assert!(!ChatFilterTab::Other.matches(ChatKind::Conference));
        assert!(!ChatFilterTab::Other.matches(ChatKind::SupportLineReceived));
        assert!(!ChatFilterTab::Other.matches(ChatKind::SupportLineProvided));
    }

    #[test]
    fn compute_unread_counters_splits_sections_independently() {
        let mk = |key: &str, kind: ChatKind, unread: i32| ChatSummary {
            chat_key: key.into(),
            kind,
            target_id: key.into(),
            line_id: None,
            user_id: None,
            title: key.into(),
            subtitle: String::new(),
            avatar_url: None,
            last_message_id: None,
            last_message_text: String::new(),
            last_message_time: None,
            last_message_author_id: None,
            last_message_author_name: None,
            last_message_is_outgoing: false,
            last_message_read_time: None,
            last_read_message_id: None,
            last_message_type: None,
            last_message_raw: None,
            member_count: None,
            unread_count: unread,
            pinned_position: None,
            xmpp_domain: None,
            notifications_enabled: true,
            birthday: None,
        };
        let chats = vec![
            mk("p2p:1", ChatKind::P2P, 2),
            mk("conf:1", ChatKind::Conference, 3),
            mk("biz:1", ChatKind::BusinessContact, 1),
            mk("lr:1", ChatKind::SupportLineReceived, 4),
            mk("lp:1", ChatKind::SupportLineProvided, 5),
        ];
        let tickets = vec![
            TicketSummary {
                id: "tk-1".into(),
                unread_count: 2,
                ..Default::default()
            },
            TicketSummary {
                id: "tk-2".into(),
                unread_count: 0,
                ..Default::default()
            },
        ];
        let home_tickets = vec![
            TicketSummary {
                id: "tk-1".into(),
                unread_count: 2,
                ..Default::default()
            },
            TicketSummary {
                id: "tk-3".into(),
                unread_count: 1,
                ..Default::default()
            },
        ];
        let c = compute_unread_counters(&chats, &tickets, &home_tickets);
        assert_eq!(c.contacts, 6);
        assert_eq!(c.lines, 4);
        assert_eq!(c.clients, 5);
        assert_eq!(c.total, 15);
        assert_eq!(c.tickets, 2);
    }

    #[test]
    fn clean_device_name_and_active_sessions_vm_sorting() {
        assert_eq!(
            clean_device_name("Microsoft Windows 11 Pro build 22631 v5.5.6", 1),
            "Windows 11 Pro v5.5.6"
        );
        assert_eq!(
            clean_device_name("Apple macOS 15.2 build 24C101 v5.5.6", 6),
            "macOS 15.2 v5.5.6"
        );
        assert_eq!(clean_device_name("iPhone 15 Pro", 4), "iPhone 15 Pro");
        assert_eq!(
            clean_device_name("Samsung S24 (api 34) v5.5.6 (999)", 3),
            "Samsung S24 v5.5.6"
        );

        let raw = vec![
            ActiveSessionResponse {
                token: "t-old".into(),
                session_id: "s-old".into(),
                end_at: Some("2026-12-20T10:00:00Z".into()),
                device_name: "Linux Ubuntu".into(),
                location_name: "Казань".into(),
                app_type: 5,
            },
            ActiveSessionResponse {
                token: "t-cur".into(),
                session_id: "s-cur".into(),
                end_at: None,
                device_name: "Windows 11".into(),
                location_name: "Москва".into(),
                app_type: 1,
            },
            ActiveSessionResponse {
                token: "t-new-off".into(),
                session_id: "s-new-off".into(),
                end_at: Some("2026-12-28T10:00:00Z".into()),
                device_name: "iPhone 15".into(),
                location_name: "СПб".into(),
                app_type: 4,
            },
            ActiveSessionResponse {
                token: "t-online".into(),
                session_id: "s-online".into(),
                end_at: None,
                device_name: "Android".into(),
                location_name: "Екатеринбург".into(),
                app_type: 3,
            },
        ];

        // When XMPP is disconnected, current device MUST show offline even though end_at is None.
        let (cur, others) = build_active_sessions_vm(&raw, "s-cur", false);
        let cur = cur.expect("current session");
        assert!(cur.is_current);
        assert!(!cur.is_online);
        assert_eq!(cur.subtitle, "Не в сети - Москва");

        // Others: online first, then offline descending by end_at.
        assert_eq!(others.len(), 3);
        assert_eq!(others[0].session_id, "s-online");
        assert!(others[0].is_online);
        assert_eq!(others[0].subtitle, "Онлайн - Екатеринбург");
        assert_eq!(others[1].session_id, "s-new-off");
        assert_eq!(others[2].session_id, "s-old");
    }

    #[test]
    fn auto_download_rules_respect_chat_type_and_binary_mib_bounds() {
        let mut settings = AutoDownloadSettings::default(); // all true, 1 MiB
        let one_mib = 1024 * 1024_i64;

        assert!(should_auto_download(ChatKind::P2P, Some(one_mib), &settings));
        assert!(!should_auto_download(ChatKind::P2P, Some(one_mib + 1), &settings));
        assert!(!should_auto_download(ChatKind::P2P, None, &settings));
        assert!(!should_auto_download(ChatKind::P2P, Some(-5), &settings));

        // Per-type toggles
        settings.enabled_personal = false;
        assert!(!should_auto_download(ChatKind::P2P, Some(100), &settings));
        assert!(!should_auto_download(ChatKind::BusinessContact, Some(100), &settings));
        assert!(should_auto_download(ChatKind::Conference, Some(100), &settings));

        settings.enabled_group = false;
        assert!(!should_auto_download(ChatKind::Conference, Some(100), &settings));
        assert!(should_auto_download(ChatKind::SupportLineReceived, Some(100), &settings));
        assert!(should_auto_download(ChatKind::SupportLineProvided, Some(100), &settings));

        settings.enabled_line = false;
        assert!(!should_auto_download(ChatKind::SupportLineReceived, Some(100), &settings));
        assert!(should_auto_download_ticket_file(one_mib, &settings));

        settings.enabled_ticket = false;
        assert!(!should_auto_download_ticket_file(100, &settings));

        // max_size_mb == 0 means any size up to 100 MiB safe cap
        settings.enabled_personal = true;
        settings.max_size_mb = 0;
        assert!(should_auto_download(ChatKind::P2P, Some(50 * 1024 * 1024), &settings));
        assert!(should_auto_download(ChatKind::P2P, None, &settings));
        assert!(!should_auto_download(
            ChatKind::P2P,
            Some((MAX_UPLOAD_FILE_BYTES as i64) + 1),
            &settings
        ));
    }

    #[test]
    fn parse_iso_timestamp_accepts_rfc3339_nocolon_offset_and_naive() {
        let t_z = parse_iso_timestamp_utc("2026-12-30T12:00:00Z").unwrap();
        let t_colon = parse_iso_timestamp_utc("2026-12-30T15:00:00+03:00").unwrap();
        let t_nocolon = parse_iso_timestamp_utc("2026-12-30T15:00:00+0300").unwrap();
        let t_nocolon_frac = parse_iso_timestamp_utc("2026-12-30T15:00:00.250+0300").unwrap();
        let t_naive = parse_iso_timestamp_utc("2026-12-30T12:00:00").unwrap();
        let t_naive_frac = parse_iso_timestamp_utc("2026-12-30T12:00:00.500").unwrap();

        assert_eq!(t_z.timestamp(), t_colon.timestamp());
        assert_eq!(t_z.timestamp(), t_nocolon.timestamp());
        assert_eq!(t_z.timestamp_millis() + 250, t_nocolon_frac.timestamp_millis());
        assert_eq!(t_z.timestamp(), t_naive.timestamp());
        assert_eq!(t_z.timestamp_millis() + 500, t_naive_frac.timestamp_millis());
        assert!(parse_iso_timestamp_utc("").is_none());
        assert!(parse_iso_timestamp_utc("not-a-timestamp").is_none());
    }

    #[test]
    fn audio_allowlist_blocks_disguised_non_audio_attachments() {
        let tmp = tempfile::tempdir().unwrap();
        let mut rdp_msg = sample_msg("m-rdp", "u1", "Автор", "", "2026-12-30T10:00:00Z", false);
        rdp_msg.msg_type = 70;
        rdp_msg.file_name = Some("voice.rdp".into());
        rdp_msg.audio_duration = Some(5);

        assert!(!has_allowed_audio_extension(std::path::Path::new("voice.rdp")));
        assert!(!has_allowed_audio_extension(std::path::Path::new("voice.xll")));
        assert!(!has_allowed_audio_extension(std::path::Path::new("voice.docm")));
        assert!(!has_allowed_audio_extension(std::path::Path::new("voice.html")));
        assert!(!is_safe_audio_message(&rdp_msg));

        let feed = build_message_feed("p2p:u1", false, "me", &[rdp_msg.clone()], None, &HashMap::new());
        let item = feed.iter().find(|i| i.id == "m-rdp").unwrap();
        assert!(!item.is_audio, "voice.rdp with audio_duration must not be treated as audio");

        let audio_path = expected_audio_path(tmp.path(), &rdp_msg);
        assert_eq!(
            audio_path.extension().and_then(|e| e.to_str()),
            Some("ogg"),
            "expected_audio_path must not preserve non-audio .rdp extension: {}",
            audio_path.display()
        );

        for ext in ["ogg", "opus", "mp3", "wav", "m4a", "aac", "oga", "flac"] {
            let mut ok_msg = sample_msg("m-ok", "u1", "Автор", "", "2026-12-30T10:00:00Z", false);
            ok_msg.msg_type = 70;
            ok_msg.file_name = Some(format!("clip.{ext}"));
            ok_msg.audio_duration = Some(5);
            assert!(has_allowed_audio_extension(std::path::Path::new(&format!("clip.{ext}"))));
            assert!(is_safe_audio_message(&ok_msg));
            let p = expected_audio_path(tmp.path(), &ok_msg);
            assert_eq!(p.extension().and_then(|e| e.to_str()), Some(ext));
        }
    }
}
