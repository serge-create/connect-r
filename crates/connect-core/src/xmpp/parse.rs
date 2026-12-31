use std::collections::HashMap;

use tracing::warn;

use super::{ParsedMessage, ParsedPresence, XmppStanza, NS_MUC_USER};

fn normalize_ws_xml_frame(raw: &str) -> String {
    let mut s = raw.trim_start_matches('\u{feff}').trim();
    if let Some(after_decl) = s.strip_prefix("<?xml") {
        if let Some(end_idx) = after_decl.find("?>") {
            s = after_decl[end_idx + 2..].trim();
        }
    }
    let mut out = s.to_string();
    if let Some(open_pos) = find_stream_open_tag(&out) {
        let after = &out[open_pos..];
        if let Some(gt_rel) = after.find('>') {
            let tag = &after[..=gt_rel];
            if !tag.ends_with("/>") && !out.contains("</stream:stream>") {
                out.push_str("</stream:stream>");
            }
        }
    }
    out
}

fn find_stream_open_tag(s: &str) -> Option<usize> {
    let needle = "<stream:stream";
    let mut offset = 0;
    while let Some(rel) = s[offset..].find(needle) {
        let pos = offset + rel;
        let next = s[pos + needle.len()..].chars().next();
        if matches!(next, Some(c) if c.is_whitespace() || c == '>' || c == '/') {
            return Some(pos);
        }
        offset = pos + needle.len();
    }
    None
}

pub fn parse_stanza_frame(xml: &str) -> Vec<XmppStanza> {
    let trimmed = xml.trim_start_matches('\u{feff}').trim();
    if trimmed == "</stream:stream>" {
        return vec![XmppStanza::Close];
    }
    let normalized = normalize_ws_xml_frame(xml);
    if normalized.is_empty() {
        return Vec::new();
    }
    let wrapped = format!(r#"<__frame xmlns:stream="http://etherx.jabber.org/streams">{normalized}</__frame>"#);
    let Ok(doc) = roxmltree::Document::parse(&wrapped) else {
        warn!("Failed to parse XMPP XML frame (len={})", xml.len());
        return Vec::new();
    };

    let mut stanzas = Vec::new();
    for node in doc.root_element().children().filter(|n| n.is_element()) {
        if let Some(stanza) = parse_top_level_node(node) {
            stanzas.push(stanza);
        }
    }
    stanzas
}

fn parse_top_level_node(node: roxmltree::Node<'_, '_>) -> Option<XmppStanza> {
    match node.tag_name().name() {
        "open" => Some(XmppStanza::Open {
            id: node.attribute("id").map(str::to_string),
            from: node.attribute("from").map(str::to_string),
        }),
        "stream" => Some(XmppStanza::StreamOpen {
            id: node.attribute("id").map(str::to_string),
        }),
        "close" => Some(XmppStanza::Close),
        "features" => {
            let mut mechanisms = Vec::new();
            let mut has_bind = false;
            let mut has_session = false;
            for child in node.children().filter(|n| n.is_element()) {
                match child.tag_name().name() {
                    "mechanisms" => {
                        for mech in child
                            .children()
                            .filter(|n| n.is_element() && n.tag_name().name() == "mechanism")
                        {
                            if let Some(text) = mech.text().map(str::trim).filter(|s| !s.is_empty()) {
                                mechanisms.push(text.to_string());
                            }
                        }
                    }
                    "bind" => has_bind = true,
                    "session" => has_session = true,
                    _ => {}
                }
            }
            Some(XmppStanza::Features {
                mechanisms,
                has_bind,
                has_session,
            })
        }
        "challenge" => Some(XmppStanza::SaslChallenge(
            node.text().unwrap_or("").trim().to_string(),
        )),
        "success" => Some(XmppStanza::SaslSuccess(
            node.text().unwrap_or("").trim().to_string(),
        )),
        "failure" => {
            let mut condition = String::new();
            let mut text = None;
            for child in node.children().filter(|n| n.is_element()) {
                if child.tag_name().name() == "text" {
                    text = child.text().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
                } else if condition.is_empty() {
                    condition = child.tag_name().name().to_string();
                }
            }
            Some(XmppStanza::SaslFailure { condition, text })
        }
        "error" => {
            let mut condition = String::new();
            let mut text = None;
            for child in node.children().filter(|n| n.is_element()) {
                if child.tag_name().name() == "text" {
                    text = child.text().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
                } else if condition.is_empty() {
                    condition = child.tag_name().name().to_string();
                }
            }
            Some(XmppStanza::StreamError { condition, text })
        }
        "iq" => {
            let id = node.attribute("id").unwrap_or("").to_string();
            let iq_type = node.attribute("type").unwrap_or("").to_string();
            let from = node.attribute("from").map(str::to_string);
            let to = node.attribute("to").map(str::to_string);
            let mut bound_jid = None;
            let mut is_ping = false;
            for child in node.children().filter(|n| n.is_element()) {
                match child.tag_name().name() {
                    "bind" => {
                        for jid_node in child
                            .children()
                            .filter(|n| n.is_element() && n.tag_name().name() == "jid")
                        {
                            bound_jid = jid_node
                                .text()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                    }
                    "ping" => is_ping = true,
                    _ => {}
                }
            }
            Some(XmppStanza::Iq {
                id,
                iq_type,
                from,
                to,
                bound_jid,
                is_ping,
            })
        }
        "presence" => {
            let from = node.attribute("from").unwrap_or("").to_string();
            let id = node.attribute("id").unwrap_or("").to_string();
            let presence_type = node.attribute("type").unwrap_or("available").to_string();
            let mut is_muc = false;
            let mut status_value = None;
            let mut in_call = false;
            let mut is_auto = false;
            for child in node.children().filter(|n| n.is_element()) {
                if child.tag_name().name() == "x" {
                    if child.tag_name().namespace() == Some(NS_MUC_USER) {
                        is_muc = true;
                    } else {
                        if let Some(v) = child.attribute("value").and_then(|s| s.parse::<i32>().ok()) {
                            status_value = Some(v);
                        }
                        if child.attribute("call") == Some("1") {
                            in_call = true;
                        }
                        if let Some(auto_attr) = child.attribute("auto") {
                            is_auto = auto_attr == "1" || auto_attr.eq_ignore_ascii_case("true");
                        }
                    }
                }
            }
            Some(XmppStanza::Presence(ParsedPresence {
                from,
                id,
                presence_type,
                is_muc,
                status_value,
                in_call,
                is_auto,
            }))
        }
        "message" => {
            let from = node.attribute("from").unwrap_or("").to_string();
            let to = node.attribute("to").unwrap_or("").to_string();
            let id = node.attribute("id").unwrap_or("").to_string();
            let msg_type = node.attribute("type").unwrap_or("chat").to_string();
            let mut body = None;
            let mut ext_type = None;
            let mut ext_subtype = None;
            let mut ext_timestamp = None;
            let mut fields = HashMap::new();
            let mut multi_fields: HashMap<String, Vec<String>> = HashMap::new();
            let mut additional_fields_params = Vec::new();
            for child in node.children().filter(|n| n.is_element()) {
                match child.tag_name().name() {
                    "body" => {
                        body = Some(child.text().unwrap_or("").to_string());
                    }
                    "buhphone" => {
                        ext_type = child.attribute("type").map(str::to_string);
                        ext_subtype = child
                            .attribute("subtype")
                            .or_else(|| child.attribute("sub_type"))
                            .map(str::to_string);
                        ext_timestamp = child.attribute("timestamp").map(str::to_string);
                        for sub in child.children().filter(|n| n.is_element()) {
                            let name = sub.tag_name().name().to_string();
                            if name == "additional_fields_params" {
                                for item in sub.children().filter(|n| n.is_element()) {
                                    if item.tag_name().name() != "item" {
                                        continue;
                                    }
                                    let mut def = crate::tickets::TicketAdditionalFieldDef::default();
                                    for prop in item.children().filter(|n| n.is_element()) {
                                        let v = prop.text().unwrap_or("").trim();
                                        match prop.tag_name().name() {
                                            "field_id" | "id" => def.id = v.to_string(),
                                            "field_name" | "name" => def.name = v.to_string(),
                                            "field_hint" | "hint" => def.hint = v.to_string(),
                                            "field_visible" | "is_visible" => {
                                                def.is_visible =
                                                    v.eq_ignore_ascii_case("true") || v == "1";
                                            }
                                            _ => {}
                                        }
                                    }
                                    if !def.id.is_empty() {
                                        additional_fields_params.push(def);
                                    }
                                }
                            }
                            let value = sub.text().unwrap_or("").to_string();
                            multi_fields
                                .entry(name.clone())
                                .or_default()
                                .push(value.clone());
                            fields.entry(name).or_insert(value);
                        }
                    }
                    _ => {}
                }
            }
            Some(XmppStanza::Message(ParsedMessage {
                from,
                to,
                id,
                msg_type,
                body,
                ext_type,
                ext_subtype,
                ext_timestamp,
                fields,
                multi_fields,
                additional_fields_params,
            }))
        }
        _ => None,
    }
}

