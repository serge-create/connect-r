use slint::StyledText;

/// Converts message text into a `slint::StyledText` using CommonMark + `<font color="...">`.
///
/// Features handled:
/// - Escapes raw HTML `<` / `>` outside our generated tags so arbitrary text never breaks parsing.
/// - Preserves inline Markdown (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``).
/// - Auto-links URLs (`https://...`, `http://...`, `www....`).
/// - Auto-links e-mails (`name@domain.tld` -> `mailto:...`).
/// - Does NOT auto-link phone numbers (matching original 1C-Connect behavior).
/// - Auto-links `@Фамилия Имя` mentions (`mention:...`) with accent color.
/// - Highlights case-insensitive `search_query` matches (`#B0E6FF`) outside markup/URL destinations.
/// - Falls back safely to `StyledText::from_plain_text` if the parser ever rejects an input.
pub fn to_styled_text(raw: &str, search_query: &str) -> StyledText {
    if raw.is_empty() {
        return StyledText::default();
    }

    let md = format_message_markdown(raw, search_query.trim());
    match StyledText::from_markdown(&md) {
        Ok(st) => st,
        Err(_) => StyledText::from_plain_text(raw),
    }
}

/// Returns `true` only for safe external URL schemes (`http://`, `https://`, `mailto:`)
/// with no whitespace or control characters. Rejects local paths, `file://`, UNC paths
/// (`\\server\share`), `ms-msdt:`, `javascript:`, relative paths, etc.
pub fn is_safe_external_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    {
        !rest.is_empty() && !rest.starts_with('/') && !rest.starts_with('\\')
    } else if let Some(rest) = lower.strip_prefix("mailto:") {
        !rest.is_empty()
    } else {
        false
    }
}

/// Public helper exposed for unit tests and inspection.
pub fn format_message_markdown(raw: &str, search_query: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 64);
    let q_lower = if search_query.is_empty() {
        None
    } else {
        Some(search_query.to_lowercase())
    };

    // Process line by line to preserve intentional single newlines cleanly inside CommonMark.
    // Slint's StyledText starts a new paragraph on SoftBreak/HardBreak.
    let lines: Vec<&str> = raw.split('\n').collect();
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            out.push('\n');
        }
        process_line(line, q_lower.as_deref(), &mut out);
    }
    out
}

fn process_line(line: &str, q_lower: Option<&str>, out: &mut String) {
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // 1. Preserve inline code spans verbatim (just escape HTML inside? pulldown treats code literally!)
        if bytes[i] == b'`' {
            if let Some(rel_end) = line[i + 1..].find('`') {
                let end = i + 1 + rel_end + 1;
                out.push_str(&line[i..end]);
                i = end;
                continue;
            }
        }

        // 2. Preserve existing markdown links [label](url) only for safe external URL schemes
        if bytes[i] == b'[' {
            if let Some((label, dest, consumed)) = parse_md_link(&line[i..]) {
                if is_safe_external_url(dest) {
                    out.push('[');
                    push_escaped_with_highlight(label, q_lower, out);
                    out.push_str("](");
                    out.push_str(dest);
                    out.push(')');
                } else {
                    // Escape brackets so pulldown-cmark / StyledText cannot turn unsafe
                    // schemes (file://, \\unc, ms-msdt:, javascript:, ...) into clickable links.
                    out.push_str("\\[");
                    push_escaped_with_highlight(&escape_md_brackets(label), q_lower, out);
                    out.push_str("\\](");
                    push_escaped_with_highlight(&escape_md_brackets(dest), q_lower, out);
                    out.push(')');
                }
                i += consumed;
                continue;
            }
        }

        // 3. Auto-link URLs: https://..., http://..., www....
        let rest = &line[i..];
        if (rest.starts_with("https://") || rest.starts_with("http://") || rest.starts_with("www."))
            && is_token_start(line, i)
        {
            let url_len = take_url_len(rest);
            if url_len >= 8 {
                let url_raw = &rest[..url_len];
                let dest = if url_raw.starts_with("www.") {
                    format!("https://{url_raw}")
                } else {
                    url_raw.to_string()
                };
                out.push('[');
                push_escaped_with_highlight(&escape_md_brackets(url_raw), q_lower, out);
                out.push_str("](");
                out.push_str(&dest);
                out.push(')');
                i += url_len;
                continue;
            }
        }

        // 4. Auto-link @Фамилия Имя mention (or @username)
        if bytes[i] == b'@' && is_token_start(line, i) {
            if let Some((display, target, consumed)) = parse_mention(&line[i..]) {
                out.push('[');
                push_colored_inline("#70B8F8", display, q_lower, out);
                out.push_str("](mention:");
                out.push_str(&encode_mention_target(target));
                out.push(')');
                i += consumed;
                continue;
            }
        }

        // 5. Auto-link e-mail addresses: user@domain.tld
        if is_email_start_candidate(line, i) {
            if let Some((email, consumed)) = parse_email(&line[i..]) {
                out.push('[');
                push_escaped_with_highlight(email, q_lower, out);
                out.push_str("](mailto:");
                out.push_str(email);
                out.push(')');
                i += consumed;
                continue;
            }
        }

        // 6. Highlight search match if starting right here
        if let Some(ql) = q_lower {
            if let Some(matched) = starts_with_ignore_case(&line[i..], ql) {
                let slice = &line[i..i + matched];
                // Avoid splitting inside ** / * / ~~ delimiters
                if !slice.contains('<') && !slice.contains('>') {
                    out.push_str("<font color=\"#B0E6FF\">");
                    out.push_str(slice);
                    out.push_str("</font>");
                    i += matched;
                    continue;
                }
            }
        }

        // 8. Normal char (escape raw `<` and `>` so arbitrary text never becomes HTML tag error)
        let ch = line[i..].chars().next().unwrap();
        match ch {
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }
}

fn push_colored_inline(color: &str, text: &str, q_lower: Option<&str>, out: &mut String) {
    out.push_str("<font color=\"");
    out.push_str(color);
    out.push_str("\">");
    push_escaped_with_highlight(text, q_lower, out);
    out.push_str("</font>");
}

fn push_escaped_with_highlight(text: &str, q_lower: Option<&str>, out: &mut String) {
    let mut i = 0usize;
    while i < text.len() {
        if let Some(ql) = q_lower {
            if let Some(matched) = starts_with_ignore_case(&text[i..], ql) {
                let slice = &text[i..i + matched];
                out.push_str("<font color=\"#B0E6FF\">");
                escape_angle_brackets(slice, out);
                out.push_str("</font>");
                i += matched;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        match ch {
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }
}

fn escape_angle_brackets(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            _ => out.push(ch),
        }
    }
}

fn escape_md_brackets(s: &str) -> String {
    s.replace('[', "\\[").replace(']', "\\]")
}

fn is_token_start(line: &str, byte_idx: usize) -> bool {
    if byte_idx == 0 {
        return true;
    }
    match line[..byte_idx].chars().next_back() {
        Some(c) => !c.is_alphanumeric() && c != '_' && c != '@',
        None => true,
    }
}

fn take_url_len(s: &str) -> usize {
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'') {
            break;
        }
        end = idx + ch.len_utf8();
    }
    // Strip trailing sentence punctuation
    let mut trimmed = &s[..end];
    while let Some(last) = trimmed.chars().next_back() {
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']') {
            // Keep balanced closing paren in URLs like wikipedia links
            if last == ')' && trimmed.matches('(').count() >= trimmed.matches(')').count() {
                break;
            }
            trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    trimmed.len()
}

fn parse_md_link(s: &str) -> Option<(&str, &str, usize)> {
    let close_bracket = s.find("](")?;
    let label = &s[1..close_bracket];
    let after = &s[close_bracket + 2..];
    let close_paren = after.find(')')?;
    let dest = &after[..close_paren];
    if dest.is_empty() {
        return None;
    }
    Some((label, dest, close_bracket + 2 + close_paren + 1))
}

fn parse_mention(s: &str) -> Option<(&str, &str, usize)> {
    if !s.starts_with('@') {
        return None;
    }
    let after = &s[1..];
    let mut chars = after.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_uppercase() {
        return None;
    }
    // First word (Surname)
    let mut word1_end = first.len_utf8();
    for (idx, ch) in after[first.len_utf8()..].char_indices() {
        if ch.is_alphabetic() || ch == '-' {
            word1_end = first.len_utf8() + idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if word1_end < 2 {
        return None;
    }

    // Optional second capitalized word (First name), separated by a single space
    let mut total_after = word1_end;
    if after[word1_end..].starts_with(' ') {
        let w2_start = word1_end + 1;
        if let Some(w2_first) = after[w2_start..].chars().next() {
            if w2_first.is_uppercase() {
                let mut w2_end = w2_start + w2_first.len_utf8();
                for (idx, ch) in after[w2_end..].char_indices() {
                    if ch.is_alphabetic() || ch == '-' {
                        w2_end = w2_start + w2_first.len_utf8() + idx + ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if w2_end > w2_start + w2_first.len_utf8() {
                    total_after = w2_end;
                }
            }
        }
    }

    let consumed = 1 + total_after;
    Some((&s[..consumed], &after[..total_after], consumed))
}

fn encode_mention_target(name: &str) -> String {
    let mut out = String::with_capacity(name.len() * 2);
    for b in name.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode_mention_target(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn is_email_start_candidate(line: &str, i: usize) -> bool {
    let b = line.as_bytes()[i];
    (b.is_ascii_alphanumeric() || b == b'_' || b == b'.') && is_token_start(line, i)
}

fn parse_email(s: &str) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let mut at_pos = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'@' {
            if i == 0 {
                return None;
            }
            at_pos = Some(i);
            i += 1;
            break;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-') {
            i += 1;
        } else {
            return None;
        }
    }
    let at = at_pos?;
    let domain_start = at + 1;
    let mut has_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'.' {
            has_dot = true;
            i += 1;
        } else if b.is_ascii_alphanumeric() || b == b'-' {
            i += 1;
        } else {
            break;
        }
    }
    let mut end = i;
    while end > domain_start && bytes[end - 1] == b'.' {
        end -= 1;
    }
    let domain = &s[domain_start..end];
    if !has_dot || !domain.contains('.') {
        return None;
    }
    let tld = domain.rsplit('.').next()?;
    if tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some((&s[..end], end))
}

fn starts_with_ignore_case(haystack: &str, needle_lower: &str) -> Option<usize> {
    let mut h_chars = haystack.char_indices();
    let n_chars = needle_lower.chars();
    let mut end = 0usize;
    for nc in n_chars {
        let (idx, hc) = h_chars.next()?;
        let mut lower_it = hc.to_lowercase();
        if lower_it.next() != Some(nc) || lower_it.next().is_some() {
            return None;
        }
        end = idx + hc.len_utf8();
    }
    if needle_lower.is_empty() {
        None
    } else {
        Some(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_rich_text_constructs_without_error() {
        let samples = [
            "Ссылка: https://slint.dev/docs и http://example.org/test?a=1",
            "Почта: support@1c-connect.com и телефон +7 (495) 123-45-67",
            "Стили: **жирный**, *курсив*, ~~зачёркнутый~~ и `inline_code()` в одной строке.",
            "Упоминание: @Петров Алексей посмотри макет!",
            "Эмодзи: Привет 👍🔥😂🎉✅🚀",
            "Длинный URL: https://support.1c-connect.com/very/long/path/without/any/spaces/at/all/20261226/abcdefghijklmnopqrstuvwxyz0123456789/report_final_v2.pdf",
            "Угловые скобки: <T> и List<String> без ошибок парсера",
            "Многострочный\nтекст\nс выделением",
        ];

        for s in samples {
            let md = format_message_markdown(s, "");
            assert!(
                StyledText::from_markdown(&md).is_ok(),
                "Failed to parse markdown for sample `{s}` -> `{md}`"
            );
        }
    }

    #[test]
    fn search_highlight_parses_cleanly() {
        let s = "Проверка **жирного** текста и https://slint.dev/docs про релиз";
        let md = format_message_markdown(s, "релиз");
        assert!(md.contains("<font color=\"#B0E6FF\">релиз</font>"), "md={md}");
        assert!(StyledText::from_markdown(&md).is_ok(), "md={md}");
    }

    #[test]
    fn mention_roundtrip() {
        let s = "@Петрова Анна привет!";
        let md = format_message_markdown(s, "");
        assert!(md.contains("mention:"), "md={md}");
        assert!(StyledText::from_markdown(&md).is_ok(), "md={md}");
        let encoded = encode_mention_target("Петрова Анна");
        assert_eq!(decode_mention_target(&encoded), "Петрова Анна");
    }

    #[test]
    fn email_linkified_and_phone_not_linkified() {
        let md = format_message_markdown("Звоните +7 (900) 000-00-00 или 8 (495) 123-45-67 или user@example.com", "");
        assert!(!md.contains("tel:"), "phones must NOT be linkified: md={md}");
        assert!(md.contains("(mailto:user@example.com)"), "md={md}");
        assert!(StyledText::from_markdown(&md).is_ok(), "md={md}");
    }

    #[test]
    fn external_url_allowlist_and_markdown_link_filtering() {
        // Allowed schemes (case-insensitive)
        assert!(is_safe_external_url("https://slint.dev/docs"));
        assert!(is_safe_external_url("http://example.org/test?a=1"));
        assert!(is_safe_external_url("HTTPS://EXAMPLE.COM/Path"));
        assert!(is_safe_external_url("mailto:support@example.com"));
        assert!(is_safe_external_url("MAILTO:user@example.org"));

        // Rejected schemes / paths / control chars / whitespace
        let unsafe_urls = [
            "file:///C:/Windows/System32/cmd.exe",
            "FILE:///C:/Windows/System32/calc.exe",
            r"\\attacker\share\payload.exe",
            "ms-msdt:foo",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "relative/path.exe",
            "C:\\Windows\\System32\\cmd.exe",
            "https://example.com/with space",
            "https://example.com/\nnewline",
            "http://",
            "https://",
            "mailto:",
            "",
        ];
        for url in unsafe_urls {
            assert!(
                !is_safe_external_url(url),
                "unsafe URL must be rejected: `{url}`"
            );
        }

        // Safe markdown links remain clickable links
        for (label, url) in [
            ("Docs", "https://slint.dev/docs"),
            ("Site", "http://example.org"),
            ("Mail", "mailto:user@example.com"),
        ] {
            let raw = format!("[{label}]({url})");
            let md = format_message_markdown(&raw, "");
            assert_eq!(md, raw, "safe markdown link should be preserved");
            assert!(StyledText::from_markdown(&md).is_ok(), "md={md}");
        }

        // Unsafe markdown links (including ones with markdown title) are escaped and never linkified
        for raw in [
            "[run](file:///C:/Windows/System32/cmd.exe)",
            r"[smb](\\attacker\share\payload.exe)",
            "[vuln](ms-msdt:foo)",
            "[xss](javascript:alert(1))",
            "[titled](file:///C:/Windows/System32/cmd.exe \"title\")",
        ] {
            let md = format_message_markdown(raw, "");
            assert!(
                md.starts_with("\\["),
                "unsafe markdown link must be escaped as plain text: raw=`{raw}` -> md=`{md}`"
            );
            assert!(StyledText::from_markdown(&md).is_ok(), "md={md}");
        }
    }
}
