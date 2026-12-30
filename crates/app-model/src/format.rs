use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use connect_core::parse_buhphone_message_xml;

const RU_MONTHS_GENITIVE: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

/// Parses timestamps produced by 1C-Connect REST/XMPP APIs into local `DateTime`.
pub fn parse_timestamp_local(raw: &str) -> Option<DateTime<Local>> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("0001-01-01")
        || trimmed.contains("0000-00-00")
    {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Local));
    }
    // Original 1C-Connect ticket deadline format: "dd.MM.yyyy HH:mm+HH:MM" (or +HHMM / Z)
    for fmt in ["%d.%m.%Y %H:%M%#z", "%d.%m.%Y %H:%M:%S%#z"] {
        if let Ok(dt) = DateTime::parse_from_str(trimmed, fmt) {
            return Some(dt.with_timezone(&Local));
        }
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(Utc.from_utc_datetime(&naive).with_timezone(&Local));
        }
    }
    None
}

/// Formats timestamp as `HH:MM` for message bubbles.
pub fn format_message_time(raw: &str) -> String {
    match parse_timestamp_local(raw) {
        Some(dt) => dt.format("%H:%M").to_string(),
        None => {
            if raw.len() >= 16 && raw.as_bytes().get(13) == Some(&b':') {
                raw[11..16].to_string()
            } else {
                String::new()
            }
        }
    }
}

/// Formats date key `YYYY-MM-DD` for grouping messages by calendar day.
pub fn date_group_key(raw: &str) -> String {
    match parse_timestamp_local(raw) {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => raw.chars().take(10).collect(),
    }
}

/// Formats a calendar date like `"17 декабря 2026"`.
pub fn format_date_separator(raw: &str) -> String {
    if let Some(dt) = parse_timestamp_local(raw) {
        return format_naive_date_ru(dt.date_naive());
    }
    if raw.len() >= 10 {
        if let Ok(d) = NaiveDate::parse_from_str(&raw[..10], "%Y-%m-%d") {
            return format_naive_date_ru(d);
        }
    }
    raw.to_string()
}

pub fn format_naive_date_ru(date: NaiveDate) -> String {
    let month_idx = (date.month().saturating_sub(1) as usize).min(11);
    format!("{} {} {}", date.day(), RU_MONTHS_GENITIVE[month_idx], date.year())
}

/// Formats timestamp for the chat list row (HH:MM if today, DD.MM if same year, DD.MM.YY otherwise).
pub fn format_chat_list_time(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return String::new();
    };
    let Some(dt) = parse_timestamp_local(raw) else {
        return raw.chars().take(5).collect();
    };
    let today = Local::now().date_naive();
    let d = dt.date_naive();
    if d == today {
        dt.format("%H:%M").to_string()
    } else if d.year() == today.year() {
        dt.format("%d.%m").to_string()
    } else {
        dt.format("%d.%m.%y").to_string()
    }
}

/// Deterministic palette index `0..8` derived from a display name.
pub fn color_index_for_name(name: &str) -> i32 {
    let mut hash: u32 = 2166136261;
    for ch in name.trim().chars() {
        hash ^= ch as u32;
        hash = hash.wrapping_mul(16777619);
    }
    (hash % 8) as i32
}

/// First uppercase letter for circular fallback avatar.
pub fn avatar_letter(name: &str) -> String {
    name.trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string())
}

/// Formats `"Смирнов Алексей Викторович"` -> `"Смирнов А.В.:"`.
pub fn format_short_author_prefix(full_name: &str) -> String {
    let parts: Vec<&str> = full_name.split_whitespace().filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        [] => String::new(),
        [only] => format!("{only}:"),
        [surname, first] => {
            let i1 = first.chars().next().unwrap_or_default().to_uppercase();
            format!("{surname} {i1}.:")
        }
        [surname, first, patronymic, ..] => {
            let i1 = first.chars().next().unwrap_or_default().to_uppercase();
            let i2 = patronymic.chars().next().unwrap_or_default().to_uppercase();
            format!("{surname} {i1}.{i2}.:")
        }
    }
}

/// Formats file size in Russian locale style (`"40,1 КБ"`, `"1,2 МБ"`).
pub fn format_file_size_ru(bytes: Option<i64>) -> String {
    let Some(b) = bytes.filter(|v| *v > 0) else {
        return String::new();
    };
    if b < 1024 {
        format!("{b} Б")
    } else if b < 1024 * 1024 {
        format!("{:.1} КБ", b as f64 / 1024.0).replace('.', ",")
    } else if b < 1024 * 1024 * 1024 {
        format!("{:.1} МБ", b as f64 / (1024.0 * 1024.0)).replace('.', ",")
    } else {
        format!("{:.2} ГБ", b as f64 / (1024.0 * 1024.0 * 1024.0)).replace('.', ",")
    }
}

/// Formats audio duration in seconds as `M:SS`.
pub fn format_audio_duration(seconds: Option<i32>) -> String {
    let secs = seconds.unwrap_or(0).max(0);
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}

/// Formats call or remote-access session duration in seconds as `MM:SS` or `H:MM:SS`.
pub fn format_duration_call_ru(seconds: i32) -> String {
    let secs = seconds.max(0);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Detects system/event messages (group creation, user additions, session markers, etc.).
/// Ticket events (`121..=124`) return `false` because they render as embedded ticket cards.
pub fn is_system_message(msg_type: i32, text: &str) -> bool {
    if crate::system_msg::is_ticket_msg_type(msg_type) || crate::system_msg::is_bot_msg_type(msg_type)
    {
        return false;
    }
    if crate::system_msg::is_system_pill_type(msg_type) {
        return true;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if parse_buhphone_message_xml(trimmed).is_some()
        && !trimmed.contains("<filename>")
        && !trimmed.contains("<comment>")
    {
        return true;
    }
    let lower = trimmed.to_lowercase();
    lower.contains("создал группу")
        || lower.contains("создала группу")
        || lower.contains("добавил в группу")
        || lower.contains("добавила в группу")
        || lower.contains("удалил из группы")
        || lower.contains("удалила из группы")
        || lower.contains("покинул группу")
        || lower.contains("покинула группу")
        || lower == "сеанс завершён"
        || lower == "сеанс завершен"
}

/// Human-readable preview for the chat list row (single-line, trimmed).
pub fn sanitize_chat_preview(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let single_line: String = trimmed
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let collapsed = single_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(rest) = collapsed.strip_prefix("[Файл: ") {
        return rest.strip_suffix(']').unwrap_or(rest).to_string();
    }
    collapsed
}

/// Formats participants count in Russian (`"1 участник"`, `"4 участника"`/`"4 участников"` matching original).
pub fn format_members_ru(count: usize) -> String {
    let n10 = count % 10;
    let n100 = count % 100;
    let word = if n10 == 1 && n100 != 11 {
        "участник"
    } else if (2..=4).contains(&n10) && !(12..=14).contains(&n100) {
        "участника"
    } else {
        "участников"
    };
    format!("{count} {word}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_separator_russian_genitive() {
        assert_eq!(format_date_separator("2026-12-17T13:50:00Z"), "17 декабря 2026");
        assert_eq!(format_date_separator("2026-01-05T08:00:00Z"), "5 января 2026");
        assert_eq!(format_date_separator("2026-05-09T12:00:00Z"), "9 мая 2026");
    }

    #[test]
    fn short_author_prefix_variants() {
        assert_eq!(
            format_short_author_prefix("Смирнов Алексей Викторович"),
            "Смирнов А.В.:"
        );
        assert_eq!(format_short_author_prefix("Иванов Иван"), "Иванов И.:");
        assert_eq!(format_short_author_prefix("Админ"), "Админ:");
        assert_eq!(format_short_author_prefix("   "), "");
    }

    #[test]
    fn file_size_russian_comma() {
        assert_eq!(format_file_size_ru(None), "");
        assert_eq!(format_file_size_ru(Some(512)), "512 Б");
        assert_eq!(format_file_size_ru(Some(41062)), "40,1 КБ");
        assert_eq!(format_file_size_ru(Some(1_048_576)), "1,0 МБ");
    }

    #[test]
    fn system_message_detection() {
        assert!(is_system_message(1, "Смирнов Алексей Викторович создал группу"));
        assert!(is_system_message(
            1,
            "Смирнов Алексей Викторович добавил в группу Петров Дмитрий Иванович"
        ));
        assert!(is_system_message(80, "Любой текст"));
        assert!(is_system_message(110, "Любой текст"));
        assert!(!is_system_message(4, "Ответ бота"));
        assert!(!is_system_message(121, "Заявка № 94 создана"));
        assert!(!is_system_message(1, "Добрый день, проверил заявку."));
        assert_eq!(format_duration_call_ru(135), "02:15");
        assert_eq!(format_duration_call_ru(3725), "1:02:05");
    }

    #[test]
    fn avatar_helpers_and_preview() {
        assert_eq!(avatar_letter("Проектный отдел"), "П");
        assert_eq!(avatar_letter("  сидоров"), "С");
        assert_eq!(
            sanitize_chat_preview("[Файл: report-draft.pdf]"),
            "report-draft.pdf"
        );
        assert_eq!(sanitize_chat_preview("строка 1\nстрока 2"), "строка 1 строка 2");
        assert_eq!(color_index_for_name("Анна"), color_index_for_name("Анна"));
        assert!((0..8).contains(&color_index_for_name("Тест")));
    }
}
