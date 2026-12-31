use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;

use crate::service::ConnectService;

use super::{ParsedMessage, RealtimeEvent, SessionCloseReason, XmppConfig};

/// Returns `true` iff `from` is a trusted server/self origin for session control
/// stanzas (`kill/*`, `need_logout`): empty, `config.domain`, or `config.bare_jid()`
/// (with or without a `/resource` suffix such as `/desktop-...` or `/server`).
pub(crate) fn is_trusted_control_from(config: &XmppConfig, from: &str) -> bool {
    let trimmed = from.trim();
    if trimmed.is_empty() {
        return true;
    }
    if !config.domain.is_empty() && trimmed.eq_ignore_ascii_case(&config.domain) {
        return true;
    }
    let bare = trimmed.split('/').next().unwrap_or("").trim();
    !bare.is_empty() && bare.eq_ignore_ascii_case(&config.bare_jid())
}

/// Returns `true` if the XMPP loop must stop permanently.
pub(crate) fn dispatch_message(
    config: &XmppConfig,
    service: &ConnectService,
    events: &UnboundedSender<RealtimeEvent>,
    msg: &ParsedMessage,
) -> bool {
    let ext_type = msg.ext_type.as_deref().unwrap_or("");
    let ext_subtype = msg.ext_subtype.as_deref().unwrap_or("");

    match (ext_type, ext_subtype) {
        ("p2pchat", "need_logout") | ("kill", "need_logout") | ("kill", "session") => {
            if !is_trusted_control_from(config, &msg.from) {
                warn!(
                    from = %msg.from,
                    ext_type,
                    ext_subtype,
                    "Ignoring untrusted XMPP session-control stanza"
                );
                return false;
            }
            let _ = service.clear_local_session_and_cache();
            let _ = events.send(RealtimeEvent::SessionClosed {
                reason: SessionCloseReason::NeedLogout,
            });
            return true;
        }
        ("kill", "token") => {
            if !is_trusted_control_from(config, &msg.from) {
                warn!(
                    from = %msg.from,
                    "Ignoring untrusted XMPP kill/token stanza"
                );
                return false;
            }
            let killed_token = msg.field("token").unwrap_or("").trim().to_string();
            let own_token = service
                .load_saved_session()
                .ok()
                .flatten()
                .map(|s| s.token)
                .unwrap_or_default();
            if killed_token.is_empty() || (!own_token.is_empty() && killed_token == own_token) {
                let _ = service.clear_local_session_and_cache();
                let _ = events.send(RealtimeEvent::SessionClosed {
                    reason: SessionCloseReason::NeedLogout,
                });
                return true;
            }
            let _ = events.send(RealtimeEvent::SessionTokenKilled {
                token: killed_token,
            });
        }
        ("replica", "p2pchat") => {
            match service.handle_incoming_p2p_replica(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message))) => {
                    let _ = events.send(RealtimeEvent::Message {
                        chat_key,
                        message: Box::new(message),
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to persist incoming P2P replica"),
            }
        }
        ("replica", "p2pchatecho") if msg.msg_type != "error" => {
            match service.handle_incoming_p2p_echo(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::MessageEcho {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle P2P echo"),
            }
        }
        ("p2pchat", "replica_edit") if msg.msg_type != "error" => {
            match service.handle_incoming_p2p_edit(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id, text))) => {
                    let _ = events.send(RealtimeEvent::MessageUpdated {
                        chat_key,
                        message_id,
                        text,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle P2P edit"),
            }
        }
        ("p2pchat", "replica_remove") if msg.msg_type != "error" => {
            match service.handle_incoming_p2p_remove(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::MessageRemoved {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle P2P remove"),
            }
        }
        ("read", "p2pchat") => {
            match service.handle_incoming_read_p2p(&config.agent_id, &config.domain, msg) {
                Ok(Some(ev)) => {
                    let _ = events.send(ev);
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle P2P read receipt"),
            }
        }
        ("replica", "typing") => {
            let agent_id = msg.field("agent_id").unwrap_or("").to_string();
            let user_id = msg.field("user_id").unwrap_or("").to_string();
            let service_id = msg.field("service_id").unwrap_or("").to_string();
            let chat_key = if !service_id.is_empty() && !user_id.is_empty() {
                if user_id == config.agent_id {
                    Some(format!("line_rec:{service_id}:{}", config.agent_id))
                } else {
                    Some(format!("line_prov:{service_id}:{user_id}"))
                }
            } else if !agent_id.is_empty() && agent_id != config.agent_id {
                service.find_chat_key_for_peer(&agent_id).unwrap_or(None)
            } else {
                None
            };
            let _ = events.send(RealtimeEvent::Typing {
                chat_key,
                agent_id,
                user_id,
                service_id,
            });
        }
        ("replica", "conference") => {
            match service.handle_incoming_conference_replica(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message))) => {
                    let _ = events.send(RealtimeEvent::Message {
                        chat_key,
                        message: Box::new(message),
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to persist incoming conference replica"),
            }
        }
        ("conference", "replica_edit") if msg.msg_type != "error" => {
            match service.handle_incoming_conference_edit(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id, text))) => {
                    let _ = events.send(RealtimeEvent::MessageUpdated {
                        chat_key,
                        message_id,
                        text,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle conference edit"),
            }
        }
        ("conference", "replica_remove") if msg.msg_type != "error" => {
            match service.handle_incoming_conference_remove(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::MessageRemoved {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle conference remove"),
            }
        }
        ("conference", "read") => {
            match service.handle_incoming_conference_read(&config.agent_id, &config.domain, msg) {
                Ok(Some(ev)) => {
                    let _ = events.send(ev);
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle conference read receipt"),
            }
        }
        ("conference", "set_options") if msg.msg_type != "error" => {
            match service.handle_incoming_conference_set_options(
                &config.agent_id,
                &config.domain,
                msg,
            ) {
                Ok(Some((chat_key, notifications_enabled))) => {
                    let _ = events.send(RealtimeEvent::ConferenceNotificationsChanged {
                        chat_key,
                        notifications_enabled,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle conference set_options"),
            }
        }
        ("replica", "userchat") => {
            match service.handle_incoming_line_replica(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message))) => {
                    let _ = events.send(RealtimeEvent::Message {
                        chat_key,
                        message: Box::new(message),
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to persist incoming support line replica"),
            }
        }
        ("service", "replica_edit") if msg.msg_type != "error" => {
            match service.handle_incoming_line_edit(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id, text))) => {
                    let _ = events.send(RealtimeEvent::MessageUpdated {
                        chat_key,
                        message_id,
                        text,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle support line edit"),
            }
        }
        ("service", "replica_remove") if msg.msg_type != "error" => {
            match service.handle_incoming_line_remove(&config.agent_id, &config.domain, msg) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::MessageRemoved {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle support line remove"),
            }
        }
        ("read", "service") => {
            match service.handle_incoming_line_read(&config.agent_id, &config.domain, msg) {
                Ok(Some(ev)) => {
                    let _ = events.send(ev);
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle support line read receipt"),
            }
        }
        ("pinning", "pin_message") if msg.msg_type != "error" => {
            match service.handle_incoming_pin_change(&config.agent_id, &config.domain, msg, true) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::PinChanged {
                        chat_key,
                        message_id,
                        pinned: true,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle pin_message"),
            }
        }
        ("pinning", "unpin_message") if msg.msg_type != "error" => {
            match service.handle_incoming_pin_change(&config.agent_id, &config.domain, msg, false) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::PinChanged {
                        chat_key,
                        message_id,
                        pinned: false,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle unpin_message"),
            }
        }
        ("reaction", "add") if msg.msg_type != "error" => {
            match service.handle_incoming_reaction_change(
                &config.agent_id,
                &config.domain,
                msg,
                true,
            ) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::ReactionChanged {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle reaction add"),
            }
        }
        ("reaction", "remove") if msg.msg_type != "error" => {
            match service.handle_incoming_reaction_change(
                &config.agent_id,
                &config.domain,
                msg,
                false,
            ) {
                Ok(Some((chat_key, message_id))) => {
                    let _ = events.send(RealtimeEvent::ReactionChanged {
                        chat_key,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle reaction remove"),
            }
        }
        ("replica", "ticket") if msg.msg_type != "error" => {
            match service.handle_incoming_ticket_replica(&config.agent_id, msg) {
                Ok(Some((ticket_id, message))) => {
                    let _ = events.send(RealtimeEvent::TicketMessage {
                        ticket_id,
                        message: Box::new(message),
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle incoming ticket replica"),
            }
        }
        ("service-request", "replica_edit") if msg.msg_type != "error" => {
            match service.handle_incoming_ticket_replica_edit(msg) {
                Ok(Some((ticket_id, message_id, text))) => {
                    let _ = events.send(RealtimeEvent::TicketMessageUpdated {
                        ticket_id,
                        message_id,
                        text,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket replica edit"),
            }
        }
        ("service-request", "replica_remove") if msg.msg_type != "error" => {
            match service.handle_incoming_ticket_replica_remove(msg) {
                Ok(Some((ticket_id, message_id))) => {
                    let _ = events.send(RealtimeEvent::TicketMessageRemoved {
                        ticket_id,
                        message_id,
                    });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket replica remove"),
            }
        }
        ("read", "service-request") => {
            match service.handle_incoming_ticket_read(msg) {
                Ok(Some(ticket_id)) => {
                    let _ = events.send(RealtimeEvent::TicketChanged { ticket_id });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket read receipt"),
            }
        }
        ("shadowing", "service-request") => {
            match service.handle_incoming_ticket_shadowing(msg) {
                Ok(Some(ticket_id)) => {
                    let _ = events.send(RealtimeEvent::TicketChanged { ticket_id });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket shadowing"),
            }
        }
        ("service-request", "add") | ("service-request", "update") => {
            match service.handle_incoming_ticket_upsert(&config.agent_id, msg) {
                Ok(Some(ticket_id)) => {
                    let _ = events.send(RealtimeEvent::TicketChanged { ticket_id });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket add/update"),
            }
        }
        ("service-request-file", "add")
        | ("service-request-file", "deleted")
        | ("service-request-file", "expire") => {
            match service.handle_incoming_ticket_file_event(msg, ext_subtype) {
                Ok(Some(ticket_id)) => {
                    let _ = events.send(RealtimeEvent::TicketChanged { ticket_id });
                }
                Ok(None) => {}
                Err(e) => warn!(error = %e, "Failed to handle ticket file event"),
            }
        }
        ("service-request-status", _)
        | ("service-kind", _)
        | ("service-request-type", _)
        | ("service-kind-in-support-line-kind", _)
        | ("service-request-type-in-service-kind", _) => {
            if let Err(e) =
                service.handle_incoming_ticket_dictionary_event(ext_type, ext_subtype, msg)
            {
                warn!(error = %e, ext_type, ext_subtype, "Failed to handle ticket dictionary event");
            }
            let _ = events.send(RealtimeEvent::TicketDataChanged);
        }
        ("p2pchatecho", "replica_edit") | ("p2pchatecho", "replica_remove") => {}
        ("bussines_contact", "p2pchatecho")
        | ("bussines_contact", "add")
        | ("bussines_contact", "accept")
        | ("bussines_contact", "remove")
        | ("upload", "done")
        | ("upload", "p2pchatecho")
        | ("upload", "deleted")
        | ("conference", "file_done")
        | ("conference", "file_delete")
        | ("replica", "bot") => {
            let _ = events.send(RealtimeEvent::NeedsRefresh { chat_key: None });
        }
        _ => {}
    }
    false
}
