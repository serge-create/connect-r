use chrono::Utc;
use uuid::Uuid;

use crate::APP_TYPE_WINDOWS;

use super::{
    xml_escape, XmppConfig, NS_BIND, NS_CLIENT, NS_FRAMING, NS_PING, NS_SASL, NS_SESSION,
};

pub fn encode_open(domain: &str) -> String {
    format!(
        r#"<open xmlns="{NS_FRAMING}" to="{}" version="1.0"/>"#,
        xml_escape(domain)
    )
}

pub fn encode_close() -> String {
    format!(r#"<close xmlns="{NS_FRAMING}"/>"#)
}

pub fn encode_sasl_auth_digest_md5() -> String {
    format!(r#"<auth xmlns="{NS_SASL}" mechanism="DIGEST-MD5"/>"#)
}

pub fn encode_sasl_response(payload_b64: Option<&str>) -> String {
    match payload_b64 {
        Some(p) if !p.is_empty() => format!(r#"<response xmlns="{NS_SASL}">{}</response>"#, xml_escape(p)),
        _ => format!(r#"<response xmlns="{NS_SASL}"/>"#),
    }
}

pub fn encode_bind_iq(id: &str, resource: &str) -> String {
    format!(
        r#"<iq type="set" id="{}"><bind xmlns="{NS_BIND}"><resource>{}</resource></bind></iq>"#,
        xml_escape(id),
        xml_escape(resource)
    )
}

pub fn encode_session_iq(id: &str) -> String {
    format!(r#"<iq type="set" id="{}"><session xmlns="{NS_SESSION}"/></iq>"#, xml_escape(id))
}

pub fn encode_ping_iq(id: &str, domain: &str) -> String {
    format!(
        r#"<iq type="get" id="{}" to="{}"><ping xmlns="{NS_PING}"/></iq>"#,
        xml_escape(id),
        xml_escape(domain)
    )
}

pub fn encode_pong_iq(id: &str, to: Option<&str>) -> String {
    match to.filter(|s| !s.trim().is_empty()) {
        Some(target) => format!(r#"<iq type="result" id="{}" to="{}"/>"#, xml_escape(id), xml_escape(target)),
        None => format!(r#"<iq type="result" id="{}"/>"#, xml_escape(id)),
    }
}

pub fn encode_auth_info(config: &XmppConfig, stanza_id: &str) -> String {
    encode_auth_info_for_jid(config, &config.full_jid(), stanza_id)
}

pub fn encode_auth_info_for_jid(config: &XmppConfig, full_jid: &str, stanza_id: &str) -> String {
    let full_jid = xml_escape(full_jid);
    let partner = config.partner_id.as_deref().unwrap_or("");
    let organization = config.organization_id.as_deref().unwrap_or("");
    format!(
        r#"<message to="{full_jid}" from="{full_jid}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="info" subtype="auth"><session_id>{}</session_id><agent_id>{}</agent_id><agent_type>{}</agent_type><partner_id>{}</partner_id><organization_id>{}</organization_id><agent_version>{}</agent_version><app_type>{APP_TYPE_WINDOWS}</app_type></buhphone></message>"#,
        xml_escape(stanza_id),
        xml_escape(&config.session_id),
        xml_escape(&config.agent_id),
        config.agent_type,
        xml_escape(partner),
        xml_escape(organization),
        xml_escape(&config.app_version),
    )
}

pub fn encode_presence(stanza_id: &str, status_value: i32, app_version: &str) -> String {
    encode_presence_with_auto(stanza_id, status_value, app_version, false)
}

pub fn encode_presence_with_auto(
    stanza_id: &str,
    status_value: i32,
    app_version: &str,
    is_auto: bool,
) -> String {
    let auto_str = if is_auto { "true" } else { "false" };
    format!(
        r#"<presence type="available" id="{}"><x xmlns="{NS_CLIENT}" value="{status_value}" version="{}" app_type="{APP_TYPE_WINDOWS}" auto="{auto_str}" call="0" need_sync="1" can_accept_call="0" can_accept_rda="0"/></presence>"#,
        xml_escape(stanza_id),
        xml_escape(app_version),
    )
}

pub fn encode_conference_set_options(
    conf_jid: &str,
    stanza_id: &str,
    agent_id: &str,
    conference_id: &str,
    notifications_enabled: bool,
) -> String {
    let opts = crate::models::ConferenceOptionsPayload {
        notifications_enabled,
        ..Default::default()
    };
    encode_conference_set_options_full(conf_jid, stanza_id, agent_id, conference_id, &opts)
}

pub fn encode_conference_set_options_full(
    conf_jid: &str,
    stanza_id: &str,
    agent_id: &str,
    conference_id: &str,
    opts: &crate::models::ConferenceOptionsPayload,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    let uid = Uuid::new_v4().to_string();
    let enabled_str = if opts.notifications_enabled {
        "true"
    } else {
        "false"
    };
    let mut extras = String::new();
    if let Some(v) = opts.allow_view_full_history {
        extras.push_str(&format!(
            "<allow_view_full_history>{}</allow_view_full_history>",
            if v { "1" } else { "0" }
        ));
    }
    if let Some(v) = opts.allow_add_members_by_members {
        extras.push_str(&format!(
            "<allow_add_members_by_members>{}</allow_add_members_by_members>",
            if v { "1" } else { "0" }
        ));
    }
    if let Some(v) = opts.access_by_public_link {
        extras.push_str(&format!(
            "<access_by_public_link>{}</access_by_public_link>",
            if v { "1" } else { "0" }
        ));
    }
    if let Some(ref id) = opts.public_conference_id {
        extras.push_str(&format!(
            "<public_conference_id>{}</public_conference_id>",
            xml_escape(id)
        ));
    }
    if let Some(ref link) = opts.public_link {
        extras.push_str(&format!(
            "<public_link>{}</public_link>",
            xml_escape(link)
        ));
    }
    format!(
        r#"<message type="groupchat" to="{}" id="{}"><buhphone xmlns="{NS_CLIENT}" type="conference" subtype="set_options" timestamp="{ts_ms}"><uid>{uid}</uid><agent_id>{}</agent_id><conference_id>{}</conference_id>{extras}<notifications_enabled>{enabled_str}</notifications_enabled></buhphone></message>"#,
        xml_escape(conf_jid),
        xml_escape(stanza_id),
        xml_escape(agent_id),
        xml_escape(conference_id),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_replica_p2p(
    to_jid: &str,
    from_full_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    recipient_id: &str,
    body: &str,
    timestamp_ms: i64,
) -> String {
    encode_replica_p2p_ext(
        to_jid,
        from_full_jid,
        stanza_id,
        message_id,
        author_id,
        recipient_id,
        body,
        timestamp_ms,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_replica_p2p_ext(
    to_jid: &str,
    from_full_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    recipient_id: &str,
    body: &str,
    timestamp_ms: i64,
    reply_to: Option<&str>,
    forward: Option<(&str, &str, &str)>,
) -> String {
    let mut linked = String::new();
    if let Some(reply_id) = reply_to.map(str::trim).filter(|s| !s.is_empty()) {
        linked.push_str(&format!("<reply_to>{}</reply_to>", xml_escape(reply_id)));
    } else if let Some((from_id, from_type, fwd_msg_id)) = forward {
        if !from_id.is_empty() && !from_type.is_empty() && !fwd_msg_id.is_empty() {
            linked.push_str(&format!(
                "<forward_from_id>{}</forward_from_id><forward_from_type>{}</forward_from_type><forward_message_id>{}</forward_message_id>",
                xml_escape(from_id),
                xml_escape(from_type),
                xml_escape(fwd_msg_id),
            ));
        }
    }
    format!(
        r#"<message to="{}" from="{}" type="chat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="replica" subtype="p2pchat" timestamp="{timestamp_ms}"><author_id>{}</author_id>{linked}<uid>{}</uid><recepient_id>{}</recepient_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(from_full_jid),
        xml_escape(stanza_id),
        xml_escape(body),
        xml_escape(author_id),
        xml_escape(message_id),
        xml_escape(recipient_id),
    )
}

pub fn encode_replica_p2p_edit(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    recipient_id: &str,
    new_text: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="chat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="p2pchat" subtype="replica_edit" timestamp="{ts_sec}"><author_id>{}</author_id><uid>{uid}</uid><message_id>{}</message_id><recepient_id>{}</recepient_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(new_text),
        xml_escape(author_id),
        xml_escape(message_id),
        xml_escape(recipient_id),
    )
}

pub fn encode_replica_p2p_remove(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    recipient_id: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="p2pchat" subtype="replica_remove" timestamp="{ts_sec}"><uid>{uid}</uid><message_id>{}</message_id><author_id>{}</author_id><recepient_id>{}</recepient_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(recipient_id),
    )
}

pub fn encode_replica_conference_edit(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    conference_id: &str,
    new_text: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="groupchat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="conference" subtype="replica_edit" timestamp="{ts_sec}"><author_id>{}</author_id><uid>{uid}</uid><message_id>{}</message_id><conference_id>{}</conference_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(new_text),
        xml_escape(author_id),
        xml_escape(message_id),
        xml_escape(conference_id),
    )
}

pub fn encode_replica_conference_remove(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    conference_id: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="groupchat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="conference" subtype="replica_remove" timestamp="{ts_sec}"><uid>{uid}</uid><message_id>{}</message_id><author_id>{}</author_id><conference_id>{}</conference_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(conference_id),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_replica_line_edit(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    client_user_id: &str,
    service_id: &str,
    new_text: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="groupchat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="service" subtype="replica_edit" timestamp="{ts_sec}"><author_id>{}</author_id><uid>{uid}</uid><message_id>{}</message_id><user_id>{}</user_id><service_id>{}</service_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(new_text),
        xml_escape(author_id),
        xml_escape(message_id),
        xml_escape(client_user_id),
        xml_escape(service_id),
    )
}

pub fn encode_replica_line_remove(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    client_user_id: &str,
    service_id: &str,
) -> String {
    let ts_sec = Utc::now().timestamp();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="groupchat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="service" subtype="replica_remove" timestamp="{ts_sec}"><uid>{uid}</uid><message_id>{}</message_id><author_id>{}</author_id><user_id>{}</user_id><service_id>{}</service_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(client_user_id),
        xml_escape(service_id),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_pin_message(
    to_jid: &str,
    is_group: bool,
    stanza_id: &str,
    message_id: &str,
    agent_id: &str,
    chat_type: &str,
    chat_id: &str,
    visible_for_user: Option<bool>,
) -> String {
    let msg_type = if is_group { "groupchat" } else { "chat" };
    let ts_ms = Utc::now().timestamp_millis();
    let uid = Uuid::new_v4().to_string();
    let visible_xml = match visible_for_user {
        Some(true) => "<visible_for_user>true</visible_for_user>",
        Some(false) => "<visible_for_user>false</visible_for_user>",
        None => "",
    };
    format!(
        r#"<message to="{}" type="{msg_type}" id="{}"><buhphone xmlns="{NS_CLIENT}" type="pinning" subtype="pin_message" timestamp="{ts_ms}"><uid>{uid}</uid><agent_id>{}</agent_id><message_id>{}</message_id><type>{}</type><chat_id>{}</chat_id>{visible_xml}</buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(agent_id),
        xml_escape(message_id),
        xml_escape(chat_type),
        xml_escape(chat_id),
    )
}

pub fn encode_unpin_message(
    to_jid: &str,
    is_group: bool,
    stanza_id: &str,
    message_id: &str,
    agent_id: &str,
    chat_type: &str,
    chat_id: &str,
) -> String {
    let msg_type = if is_group { "groupchat" } else { "chat" };
    let ts_ms = Utc::now().timestamp_millis();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="{msg_type}" id="{}"><buhphone xmlns="{NS_CLIENT}" type="pinning" subtype="unpin_message" timestamp="{ts_ms}"><uid>{uid}</uid><agent_id>{}</agent_id><message_id>{}</message_id><type>{}</type><chat_id>{}</chat_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(agent_id),
        xml_escape(message_id),
        xml_escape(chat_type),
        xml_escape(chat_id),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_reaction_add(
    to_jid: &str,
    is_group: bool,
    stanza_id: &str,
    message_id: &str,
    agent_id: &str,
    chat_type: &str,
    chat_id: &str,
    value: &str,
) -> String {
    let msg_type = if is_group { "groupchat" } else { "chat" };
    let ts_ms = Utc::now().timestamp_millis();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="{msg_type}" id="{}"><buhphone xmlns="{NS_CLIENT}" type="reaction" subtype="add" timestamp="{ts_ms}"><uid>{uid}</uid><agent_id>{}</agent_id><message_id>{}</message_id><type>{}</type><chat_id>{}</chat_id><value>{}</value></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(agent_id),
        xml_escape(message_id),
        xml_escape(chat_type),
        xml_escape(chat_id),
        xml_escape(value),
    )
}

pub fn encode_reaction_remove(
    to_jid: &str,
    is_group: bool,
    stanza_id: &str,
    message_id: &str,
    agent_id: &str,
    chat_type: &str,
    chat_id: &str,
) -> String {
    let msg_type = if is_group { "groupchat" } else { "chat" };
    let ts_ms = Utc::now().timestamp_millis();
    let uid = Uuid::new_v4().to_string();
    format!(
        r#"<message to="{}" type="{msg_type}" id="{}"><buhphone xmlns="{NS_CLIENT}" type="reaction" subtype="remove" timestamp="{ts_ms}"><uid>{uid}</uid><agent_id>{}</agent_id><message_id>{}</message_id><type>{}</type><chat_id>{}</chat_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(agent_id),
        xml_escape(message_id),
        xml_escape(chat_type),
        xml_escape(chat_id),
    )
}

pub fn encode_ticket_replica(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    ticket_id: &str,
    text: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    format!(
        r#"<message to="{}" type="chat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="replica" subtype="ticket" timestamp="{ts_ms}"><uid>{}</uid><author_id>{}</author_id><ticket_id>{}</ticket_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(text),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(ticket_id),
    )
}

pub fn encode_ticket_replica_edit(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    ticket_id: &str,
    text: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    format!(
        r#"<message to="{}" type="chat" id="{}"><body>{}</body><buhphone xmlns="{NS_CLIENT}" type="service-request" subtype="replica_edit" timestamp="{ts_ms}"><uid>{}</uid><author_id>{}</author_id><ticket_id>{}</ticket_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(text),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(ticket_id),
    )
}

pub fn encode_ticket_replica_remove(
    to_jid: &str,
    stanza_id: &str,
    message_id: &str,
    author_id: &str,
    ticket_id: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    format!(
        r#"<message to="{}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="service-request" subtype="replica_remove" timestamp="{ts_ms}"><uid>{}</uid><author_id>{}</author_id><ticket_id>{}</ticket_id></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(message_id),
        xml_escape(author_id),
        xml_escape(ticket_id),
    )
}

pub fn encode_ticket_replica_read(
    to_jid: &str,
    stanza_id: &str,
    receiver_id: &str,
    ticket_id: &str,
    at_time: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    format!(
        r#"<message to="{}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="read" subtype="service-request" timestamp="{ts_ms}"><receiver_id>{}</receiver_id><ticket_id>{}</ticket_id><at>{}</at></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(receiver_id),
        xml_escape(ticket_id),
        xml_escape(at_time),
    )
}

pub fn encode_ticket_shadowing(
    to_jid: &str,
    stanza_id: &str,
    author_id: &str,
    ticket_id: &str,
    is_enabled: bool,
    subscription_type: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    let enabled_str = if is_enabled { "true" } else { "false" };
    format!(
        r#"<message to="{}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="shadowing" subtype="service-request" timestamp="{ts_ms}"><author_id>{}</author_id><ticket_id>{}</ticket_id><is_enabled>{enabled_str}</is_enabled><subscription_type>{}</subscription_type></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(author_id),
        xml_escape(ticket_id),
        xml_escape(subscription_type),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_service_request_file_deleted(
    to_jid: &str,
    stanza_id: &str,
    file_id: &str,
    ticket_id: &str,
    transaction_id: &str,
    author_id: &str,
    hash: &str,
    file_name: &str,
    file_size: i64,
    file_url: &str,
) -> String {
    let ts_ms = Utc::now().timestamp_millis();
    format!(
        r#"<message to="{}" type="chat" id="{}"><buhphone xmlns="{NS_CLIENT}" type="service-request-file" subtype="deleted" timestamp="{ts_ms}"><uid>{}</uid><service_request_id>{}</service_request_id><transaction_id>{}</transaction_id><author_id>{}</author_id><hash>{}</hash><file_name>{}</file_name><filesize>{file_size}</filesize><file_url>{}</file_url></buhphone></message>"#,
        xml_escape(to_jid),
        xml_escape(stanza_id),
        xml_escape(file_id),
        xml_escape(ticket_id),
        xml_escape(transaction_id),
        xml_escape(author_id),
        xml_escape(hash),
        xml_escape(file_name),
        xml_escape(file_url),
    )
}

