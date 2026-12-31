use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::error::ConnectError;
use crate::service::ConnectService;
use crate::USER_AGENT;

use super::dispatch::dispatch_message;
use super::{
    build_digest_md5_first_response, encode_auth_info_for_jid, encode_bind_iq, encode_close,
    encode_open, encode_ping_iq, encode_pong_iq, encode_presence, encode_replica_p2p_ext,
    encode_sasl_auth_digest_md5, encode_sasl_response, encode_session_iq, parse_jid_localpart,
    parse_jid_resource, parse_stanza_frame, verify_digest_md5_rspauth, xmpp_timestamp_to_iso,
    DigestMd5PendingAuth, RealtimeEvent, SessionCloseReason, XmppCommand, XmppConfig, XmppStanza,
    XmppTimings,
};

fn fail_xmpp_command(cmd: XmppCommand, msg: &str) {
    let err = ConnectError::Network(msg.to_string());
    match cmd {
        XmppCommand::SendP2PMessage { ack_tx, .. } => {
            let _ = ack_tx.send(Err(err));
        }
        XmppCommand::SendStanza {
            ack_tx: Some(ack_tx),
            ..
        } => {
            let _ = ack_tx.send(Err(err));
        }
        XmppCommand::SendStanza { ack_tx: None, .. } => {}
    }
}

fn drain_cmd_rx(cmd_rx: &mut UnboundedReceiver<XmppCommand>, msg: &str) {
    while let Ok(cmd) = cmd_rx.try_recv() {
        fail_xmpp_command(cmd, msg);
    }
}

fn normalize_ws_connect_url(raw: &str) -> Result<String, ConnectError> {
    crate::api::normalize_ws_connect_url(raw)
}

fn map_stream_error(condition: &str, text: Option<&str>) -> Option<SessionCloseReason> {
    if condition == "conflict" {
        match text.map(str::trim).unwrap_or("") {
            "User removed" => Some(SessionCloseReason::UserRemoved),
            "Flood detected" => Some(SessionCloseReason::FloodDetected),
            _ => Some(SessionCloseReason::ConnectionConflict),
        }
    } else {
        None
    }
}

enum SessionOutcome {
    Stop,
    AuthFailed(String),
    Reconnect(Option<String>),
}

static JITTER_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_jitter_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = JITTER_COUNTER.fetch_add(1, Ordering::Relaxed);
    nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// Applies bounded ±20% jitter to a reconnect backoff delay (in seconds) using
/// a lightweight splitmix64 mixer so reconnecting clients don't stampede.
pub fn reconnect_delay_with_jitter(base_secs: u64, seed: u64) -> Duration {
    if base_secs == 0 {
        return Duration::ZERO;
    }
    let base_ms = base_secs.saturating_mul(1000);
    let span_ms = (base_ms / 5).max(1);
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let range = span_ms.saturating_mul(2).saturating_add(1);
    let offset = z % range;
    let delay_ms = base_ms.saturating_sub(span_ms).saturating_add(offset);
    Duration::from_millis(delay_ms)
}

enum HandshakeState {
    InitialFeatures,
    SaslFirstChallenge,
    SaslVerifyRspAuth { pending: DigestMd5PendingAuth },
    SaslAwaitSuccess,
    PostAuthFeatures,
    BindResult { id: String },
    SessionResult { id: String },
    AuthInfoReply,
}

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send_xml(
    ws_tx: &mut futures_util::stream::SplitSink<WsStream, WsMessage>,
    xml: String,
) -> Result<(), String> {
    ws_tx
        .send(WsMessage::Text(xml.into()))
        .await
        .map_err(|e| format!("ws send failed: {e}"))
}

async fn run_single_session(
    config: &XmppConfig,
    timings: &XmppTimings,
    service: &ConnectService,
    events: &UnboundedSender<RealtimeEvent>,
    cmd_rx: &mut UnboundedReceiver<XmppCommand>,
    shutdown_rx: &mut watch::Receiver<bool>,
    reached_ready: &mut bool,
) -> SessionOutcome {
    drain_cmd_rx(cmd_rx, "XMPP ещё не подключён");
    let ws_url = match normalize_ws_connect_url(&config.url) {
        Ok(u) => u,
        Err(e) => {
            let _ = events.send(RealtimeEvent::SessionClosed {
                reason: SessionCloseReason::AuthFailed(e.to_string()),
            });
            return SessionOutcome::Stop;
        }
    };
    let mut request = match ws_url.into_client_request() {
        Ok(req) => req,
        Err(e) => return SessionOutcome::Reconnect(Some(format!("invalid ws url: {e}"))),
    };
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("xmpp"));
    if let Ok(ua) = HeaderValue::from_str(USER_AGENT) {
        request.headers_mut().insert("User-Agent", ua);
    }

    let connect_fut = tokio_tungstenite::connect_async(request);
    let ws_stream = tokio::select! {
        res = tokio::time::timeout(timings.handshake_timeout, connect_fut) => match res {
            Ok(Ok((stream, _resp))) => stream,
            Ok(Err(e)) => return SessionOutcome::Reconnect(Some(format!("ws connect failed: {e}"))),
            Err(_) => return SessionOutcome::Reconnect(Some("ws connect timeout".to_string())),
        },
        _ = shutdown_rx.changed() => return SessionOutcome::Stop,
    };

    let (mut ws_tx, mut ws_rx) = ws_stream.split();
    if let Err(e) = send_xml(&mut ws_tx, encode_open(&config.domain)).await {
        return SessionOutcome::Reconnect(Some(e));
    }

    let mut state = HandshakeState::InitialFeatures;
    let mut pending_session_iq = false;
    let mut bound_jid = config.full_jid();
    let handshake_deadline = tokio::time::Instant::now() + timings.handshake_timeout;

    // Handshake phase
    loop {
        if *shutdown_rx.borrow() {
            let _ = send_xml(&mut ws_tx, encode_close()).await;
            let _ = ws_tx.close().await;
            return SessionOutcome::Stop;
        }

        let frame = tokio::select! {
            _ = shutdown_rx.changed() => {
                let _ = send_xml(&mut ws_tx, encode_close()).await;
                let _ = ws_tx.close().await;
                return SessionOutcome::Stop;
            }
            Some(cmd) = cmd_rx.recv() => {
                fail_xmpp_command(cmd, "XMPP выполняет подключение");
                continue;
            }
            _ = tokio::time::sleep_until(handshake_deadline) => {
                return SessionOutcome::Reconnect(Some("xmpp handshake timeout".to_string()));
            }
            next = ws_rx.next() => match next {
                Some(Ok(msg)) => msg,
                Some(Err(e)) => return SessionOutcome::Reconnect(Some(format!("ws error during handshake: {e}"))),
                None => return SessionOutcome::Reconnect(Some("ws closed during handshake".to_string())),
            }
        };

        let text = match frame {
            WsMessage::Text(t) => t,
            WsMessage::Binary(_) => continue,
            WsMessage::Ping(p) => {
                let _ = ws_tx.send(WsMessage::Pong(p)).await;
                continue;
            }
            WsMessage::Pong(_) => continue,
            WsMessage::Close(_) => {
                return SessionOutcome::Reconnect(Some("server closed ws during handshake".to_string()));
            }
            _ => continue,
        };

        let stanzas = parse_stanza_frame(text.as_str());
        for stanza in stanzas {
            match stanza {
                XmppStanza::Close => {
                    return SessionOutcome::Reconnect(Some("server sent stream close".to_string()));
                }
                XmppStanza::StreamError { condition, text } => {
                    if let Some(reason) = map_stream_error(&condition, text.as_deref()) {
                        if reason.requires_logout() {
                            let svc = service.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = svc.clear_local_session_and_cache();
                            })
                            .await;
                        }
                        let _ = events.send(RealtimeEvent::SessionClosed { reason });
                        return SessionOutcome::Stop;
                    }
                    return SessionOutcome::Reconnect(Some(format!(
                        "stream error: {condition} {}",
                        text.unwrap_or_default()
                    )));
                }
                XmppStanza::SaslFailure { condition, text } => {
                    let detail = text.unwrap_or(condition);
                    return SessionOutcome::AuthFailed(detail);
                }
                XmppStanza::Features {
                    mechanisms,
                    has_bind,
                    has_session,
                } => match state {
                    HandshakeState::InitialFeatures => {
                        if !mechanisms.is_empty()
                            && !mechanisms
                                .iter()
                                .any(|m| m.eq_ignore_ascii_case("DIGEST-MD5"))
                        {
                            let _ = events.send(RealtimeEvent::SessionClosed {
                                reason: SessionCloseReason::AuthFailed(
                                    "server does not offer DIGEST-MD5".to_string(),
                                ),
                            });
                            return SessionOutcome::Stop;
                        }
                        if let Err(e) = send_xml(&mut ws_tx, encode_sasl_auth_digest_md5()).await {
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        state = HandshakeState::SaslFirstChallenge;
                    }
                    HandshakeState::PostAuthFeatures => {
                        pending_session_iq = has_session;
                        if has_bind {
                            let bind_id = format!("bind-{}", Uuid::new_v4());
                            if let Err(e) =
                                send_xml(&mut ws_tx, encode_bind_iq(&bind_id, &config.resource))
                                    .await
                            {
                                return SessionOutcome::Reconnect(Some(e));
                            }
                            state = HandshakeState::BindResult { id: bind_id };
                        } else if has_session {
                            let sess_id = format!("sess-{}", Uuid::new_v4());
                            if let Err(e) = send_xml(&mut ws_tx, encode_session_iq(&sess_id)).await {
                                return SessionOutcome::Reconnect(Some(e));
                            }
                            state = HandshakeState::SessionResult { id: sess_id };
                        } else {
                            let auth_id = Uuid::new_v4().to_string();
                            if let Err(e) = send_xml(
                                &mut ws_tx,
                                encode_auth_info_for_jid(config, &bound_jid, &auth_id),
                            )
                            .await
                            {
                                return SessionOutcome::Reconnect(Some(e));
                            }
                            state = HandshakeState::AuthInfoReply;
                        }
                    }
                    _ => {}
                },
                XmppStanza::SaslChallenge(challenge_b64) => match &state {
                    HandshakeState::SaslFirstChallenge => {
                        let cnonce = Uuid::new_v4().as_simple().to_string();
                        match build_digest_md5_first_response(
                            &config.username,
                            &config.password,
                            &config.domain,
                            &challenge_b64,
                            &cnonce,
                        ) {
                            Ok((payload_b64, pending)) => {
                                if let Err(e) = send_xml(
                                    &mut ws_tx,
                                    encode_sasl_response(Some(&payload_b64)),
                                )
                                .await
                                {
                                    return SessionOutcome::Reconnect(Some(e));
                                }
                                state = HandshakeState::SaslVerifyRspAuth { pending };
                            }
                            Err(e) => {
                                let _ = events.send(RealtimeEvent::SessionClosed {
                                    reason: SessionCloseReason::AuthFailed(e.to_string()),
                                });
                                return SessionOutcome::Stop;
                            }
                        }
                    }
                    HandshakeState::SaslVerifyRspAuth { pending } => {
                        if let Err(e) = verify_digest_md5_rspauth(&challenge_b64, pending) {
                            let _ = events.send(RealtimeEvent::SessionClosed {
                                reason: SessionCloseReason::AuthFailed(e.to_string()),
                            });
                            return SessionOutcome::Stop;
                        }
                        if let Err(e) = send_xml(&mut ws_tx, encode_sasl_response(None)).await {
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        state = HandshakeState::SaslAwaitSuccess;
                    }
                    _ => continue,
                },
                XmppStanza::SaslSuccess(success_b64) => match &state {
                    HandshakeState::SaslVerifyRspAuth { pending } => {
                        if let Err(e) = verify_digest_md5_rspauth(&success_b64, pending) {
                            let _ = events.send(RealtimeEvent::SessionClosed {
                                reason: SessionCloseReason::AuthFailed(e.to_string()),
                            });
                            return SessionOutcome::Stop;
                        }
                        debug!("XMPP SASL DIGEST-MD5 rspauth verified via <success>; reopening stream");
                        if let Err(e) = send_xml(&mut ws_tx, encode_open(&config.domain)).await {
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        state = HandshakeState::PostAuthFeatures;
                    }
                    HandshakeState::SaslAwaitSuccess => {
                        debug!("XMPP SASL DIGEST-MD5 succeeded; reopening stream");
                        if let Err(e) = send_xml(&mut ws_tx, encode_open(&config.domain)).await {
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        state = HandshakeState::PostAuthFeatures;
                    }
                    HandshakeState::SaslFirstChallenge => {
                        let _ = events.send(RealtimeEvent::SessionClosed {
                            reason: SessionCloseReason::AuthFailed(
                                "unexpected SASL success before challenge".to_string(),
                            ),
                        });
                        return SessionOutcome::Stop;
                    }
                    _ => continue,
                },
                XmppStanza::Iq {
                    id,
                    iq_type,
                    from,
                    bound_jid: iq_bound_jid,
                    is_ping,
                    ..
                } => {
                    if is_ping && iq_type == "get" {
                        let _ = send_xml(&mut ws_tx, encode_pong_iq(&id, from.as_deref())).await;
                        continue;
                    }
                    match &state {
                        HandshakeState::BindResult { id: expected }
                            if id == *expected && iq_type == "result" =>
                        {
                            if let Some(jid) = iq_bound_jid {
                                bound_jid = jid;
                            }
                            if pending_session_iq {
                                let sess_id = format!("sess-{}", Uuid::new_v4());
                                if let Err(e) =
                                    send_xml(&mut ws_tx, encode_session_iq(&sess_id)).await
                                {
                                    return SessionOutcome::Reconnect(Some(e));
                                }
                                state = HandshakeState::SessionResult { id: sess_id };
                            } else {
                                let auth_id = Uuid::new_v4().to_string();
                                if let Err(e) = send_xml(
                                    &mut ws_tx,
                                    encode_auth_info_for_jid(config, &bound_jid, &auth_id),
                                )
                                .await
                                {
                                    return SessionOutcome::Reconnect(Some(e));
                                }
                                state = HandshakeState::AuthInfoReply;
                            }
                        }
                        HandshakeState::SessionResult { id: expected }
                            if id == *expected && iq_type == "result" =>
                        {
                            let auth_id = Uuid::new_v4().to_string();
                            if let Err(e) = send_xml(
                                &mut ws_tx,
                                encode_auth_info_for_jid(config, &bound_jid, &auth_id),
                            )
                            .await
                            {
                                return SessionOutcome::Reconnect(Some(e));
                            }
                            state = HandshakeState::AuthInfoReply;
                        }
                        HandshakeState::BindResult { id: expected }
                        | HandshakeState::SessionResult { id: expected }
                            if id == *expected && iq_type == "error" =>
                        {
                            return SessionOutcome::Reconnect(Some("bind/session iq error".to_string()));
                        }
                        _ => {}
                    }
                }
                XmppStanza::Message(msg) => {
                    if matches!(state, HandshakeState::AuthInfoReply)
                        && msg.ext_type.as_deref() == Some("session")
                    {
                        let subtype = msg.ext_subtype.as_deref().unwrap_or("");
                        if subtype == "limit" {
                            let _ = events.send(RealtimeEvent::SessionClosed {
                                reason: SessionCloseReason::SessionLimit,
                            });
                            return SessionOutcome::Stop;
                        }
                        if subtype == "ok" || subtype == "old" {
                            let presence_id = Uuid::new_v4().to_string();
                            if let Err(e) = send_xml(
                                &mut ws_tx,
                                encode_presence(&presence_id, 1, &config.app_version),
                            )
                            .await
                            {
                                return SessionOutcome::Reconnect(Some(e));
                            }
                            info!(domain = %config.domain, "XMPP connected and authenticated");
                            *reached_ready = true;
                            let _ = events.send(RealtimeEvent::Connected);
                            return run_ready_loop(
                                config,
                                timings,
                                service,
                                events,
                                cmd_rx,
                                shutdown_rx,
                                bound_jid,
                                ws_tx,
                                ws_rx,
                            )
                            .await;
                        }
                    }
                }
                XmppStanza::Open { .. }
                | XmppStanza::StreamOpen { .. }
                | XmppStanza::Presence(_) => {}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ready_loop(
    config: &XmppConfig,
    timings: &XmppTimings,
    service: &ConnectService,
    events: &UnboundedSender<RealtimeEvent>,
    cmd_rx: &mut UnboundedReceiver<XmppCommand>,
    shutdown_rx: &mut watch::Receiver<bool>,
    bound_jid: String,
    mut ws_tx: futures_util::stream::SplitSink<WsStream, WsMessage>,
    mut ws_rx: futures_util::stream::SplitStream<WsStream>,
) -> SessionOutcome {
    let mut ping_interval = tokio::time::interval(timings.ping_interval);
    ping_interval.tick().await; // skip immediate tick
    let mut pending_ping: Option<(String, tokio::time::Instant)> = None;
    type P2PAckMap = HashMap<String, (tokio::time::Instant, oneshot::Sender<Result<Option<String>, ConnectError>>)>;
    type StanzaAckMap = HashMap<String, (tokio::time::Instant, oneshot::Sender<Result<(), ConnectError>>)>;
    let mut pending_p2p_acks: P2PAckMap = HashMap::new();
    let mut pending_stanza_acks: StanzaAckMap = HashMap::new();
    let pending_ack_ttl = Duration::from_secs(60);

    let prune_stale_pending = |p2p: &mut P2PAckMap, stanzas: &mut StanzaAckMap| {
        p2p.retain(|_, (sent_at, tx)| !tx.is_closed() && sent_at.elapsed() < pending_ack_ttl);
        stanzas.retain(|_, (sent_at, tx)| !tx.is_closed() && sent_at.elapsed() < pending_ack_ttl);
    };

    let fail_all_pending = |p2p: &mut P2PAckMap, stanzas: &mut StanzaAckMap, reason: &str| {
        for (_, (_, tx)) in p2p.drain() {
            let _ = tx.send(Err(ConnectError::Network(reason.to_string())));
        }
        for (_, (_, tx)) in stanzas.drain() {
            let _ = tx.send(Err(ConnectError::Network(reason.to_string())));
        }
    };

    loop {
        if *shutdown_rx.borrow() {
            fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "XMPP остановлен");
            let _ = send_xml(&mut ws_tx, encode_close()).await;
            let _ = ws_tx.close().await;
            return SessionOutcome::Stop;
        }

        let ping_deadline = pending_ping
            .as_ref()
            .map(|(_, sent_at)| *sent_at + timings.ping_timeout);

        tokio::select! {
            _ = shutdown_rx.changed() => {
                fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "XMPP остановлен");
                let _ = send_xml(&mut ws_tx, encode_close()).await;
                let _ = ws_tx.close().await;
                return SessionOutcome::Stop;
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    XmppCommand::SendP2PMessage {
                        to_jid,
                        message_id,
                        author_id,
                        recipient_id,
                        text,
                        reply_to,
                        forward,
                        ack_tx,
                    } => {
                        let stanza_id = Uuid::new_v4().to_string();
                        let ts_ms = Utc::now().timestamp_millis();
                        let fwd_refs = forward
                            .as_ref()
                            .map(|(fid, ftype, fmid)| (fid.as_str(), ftype.as_str(), fmid.as_str()));
                        let xml = encode_replica_p2p_ext(
                            &to_jid,
                            &bound_jid,
                            &stanza_id,
                            &message_id,
                            &author_id,
                            &recipient_id,
                            &text,
                            ts_ms,
                            reply_to.as_deref(),
                            fwd_refs,
                        );
                        if let Err(e) = send_xml(&mut ws_tx, xml).await {
                            let _ = ack_tx.send(Err(ConnectError::Network(e.clone())));
                            fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &e);
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        prune_stale_pending(&mut pending_p2p_acks, &mut pending_stanza_acks);
                        pending_p2p_acks.insert(message_id, (tokio::time::Instant::now(), ack_tx));
                    }
                    XmppCommand::SendStanza {
                        xml,
                        stanza_id,
                        ack_tx,
                    } => {
                        if let Err(e) = send_xml(&mut ws_tx, xml).await {
                            if let Some(tx) = ack_tx {
                                let _ = tx.send(Err(ConnectError::Network(e.clone())));
                            }
                            fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &e);
                            return SessionOutcome::Reconnect(Some(e));
                        }
                        if let Some(tx) = ack_tx {
                            if let Some(id) = stanza_id.filter(|s| !s.is_empty()) {
                                prune_stale_pending(&mut pending_p2p_acks, &mut pending_stanza_acks);
                                pending_stanza_acks.insert(id, (tokio::time::Instant::now(), tx));
                            } else {
                                let _ = tx.send(Ok(()));
                            }
                        }
                    }
                }
            }
            _ = async {
                match ping_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "xmpp ping timeout");
                return SessionOutcome::Reconnect(Some("xmpp ping timeout".to_string()));
            }
            _ = ping_interval.tick() => {
                prune_stale_pending(&mut pending_p2p_acks, &mut pending_stanza_acks);
                if pending_ping.is_none() {
                    let ping_id = format!("ping-{}", Uuid::new_v4());
                    if let Err(e) = send_xml(&mut ws_tx, encode_ping_iq(&ping_id, &config.domain)).await {
                        fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &e);
                        return SessionOutcome::Reconnect(Some(e));
                    }
                    pending_ping = Some((ping_id, tokio::time::Instant::now()));
                }
            }
            next = ws_rx.next() => {
                let frame = match next {
                    Some(Ok(msg)) => msg,
                    Some(Err(e)) => {
                        let reason = format!("ws read error: {e}");
                        fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &reason);
                        return SessionOutcome::Reconnect(Some(reason));
                    }
                    None => {
                        let reason = "ws stream ended".to_string();
                        fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &reason);
                        return SessionOutcome::Reconnect(Some(reason));
                    }
                };

                let text = match frame {
                    WsMessage::Text(t) => t,
                    WsMessage::Binary(_) => continue,
                    WsMessage::Ping(p) => {
                        let _ = ws_tx.send(WsMessage::Pong(p)).await;
                        continue;
                    }
                    WsMessage::Pong(_) => continue,
                    WsMessage::Close(_) => {
                        let reason = "server closed websocket".to_string();
                        fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &reason);
                        return SessionOutcome::Reconnect(Some(reason));
                    }
                    _ => continue,
                };

                for stanza in parse_stanza_frame(text.as_str()) {
                    match stanza {
                        XmppStanza::Close => {
                            fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "server sent <close/>");
                            return SessionOutcome::Reconnect(Some("server sent <close/>".to_string()));
                        }
                        XmppStanza::StreamError { condition, text } => {
                            if let Some(reason) = map_stream_error(&condition, text.as_deref()) {
                                fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "session closed");
                                if reason.requires_logout() {
                                    let svc = service.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        let _ = svc.clear_local_session_and_cache();
                                    })
                                    .await;
                                }
                                let _ = events.send(RealtimeEvent::SessionClosed { reason });
                                return SessionOutcome::Stop;
                            }
                            let reason = format!(
                                "stream error: {condition} {}",
                                text.unwrap_or_default()
                            );
                            fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, &reason);
                            return SessionOutcome::Reconnect(Some(reason));
                        }
                        XmppStanza::Iq {
                            id,
                            iq_type,
                            from,
                            is_ping,
                            ..
                        } => {
                            if is_ping && iq_type == "get" {
                                let _ = send_xml(&mut ws_tx, encode_pong_iq(&id, from.as_deref())).await;
                            } else if (iq_type == "result" || iq_type == "error")
                                && pending_ping.as_ref().map(|(pid, _)| pid == &id).unwrap_or(false)
                            {
                                pending_ping = None;
                            }
                        }
                        XmppStanza::Presence(p) => {
                            if !p.is_muc
                                && matches!(
                                    p.presence_type.as_str(),
                                    "available" | "unavailable" | ""
                                )
                            {
                                let agent_id = parse_jid_localpart(&p.from).to_string();
                                if !agent_id.is_empty() {
                                    let status = if p.presence_type == "unavailable" {
                                        0
                                    } else {
                                        p.status_value.unwrap_or(1)
                                    };
                                    let resource = parse_jid_resource(&p.from)
                                        .unwrap_or("")
                                        .to_string();
                                    let _ = events.send(RealtimeEvent::Presence {
                                        agent_id,
                                        status,
                                        resource,
                                        in_call: p.in_call,
                                    });
                                }
                            }
                        }
                        XmppStanza::Message(msg) => {
                            if !msg.id.is_empty() {
                                if let Some((_, ack_tx)) = pending_stanza_acks.remove(&msg.id) {
                                    if msg.msg_type == "error" {
                                        let _ = ack_tx.send(Err(ConnectError::ServerError {
                                            status: 400,
                                            body: "Сервер отклонил XMPP-операцию (возможно, истекло время редактирования/удаления)".to_string(),
                                        }));
                                    } else {
                                        let _ = ack_tx.send(Ok(()));
                                    }
                                }
                            }
                            if matches!(
                                (msg.ext_type.as_deref(), msg.ext_subtype.as_deref()),
                                (Some("replica"), Some("ticket"))
                                    | (Some("service-request"), Some("replica_edit"))
                                    | (Some("service-request"), Some("replica_remove"))
                            ) {
                                if let Some(uid) = msg.field("uid") {
                                    if let Some((_, ack_tx)) = pending_stanza_acks.remove(uid) {
                                        if msg.msg_type == "error" {
                                            let _ = ack_tx.send(Err(ConnectError::ServerError {
                                                status: 400,
                                                body: "Сервер отклонил операцию с сообщением заявки"
                                                    .to_string(),
                                            }));
                                        } else {
                                            let _ = ack_tx.send(Ok(()));
                                        }
                                    }
                                }
                            }
                            if msg.ext_type.as_deref() == Some("replica")
                                && msg.ext_subtype.as_deref() == Some("p2pchatecho")
                            {
                                if let Some(uid) = msg.field("uid").or_else(|| msg.field("message_id")) {
                                    if let Some((_, ack_tx)) = pending_p2p_acks.remove(uid) {
                                        if msg.msg_type == "error" {
                                            let _ = ack_tx.send(Err(ConnectError::ServerError {
                                                status: 400,
                                                body: "Сервер отклонил доставку P2P-сообщения".to_string(),
                                            }));
                                        } else {
                                            let server_ts = msg
                                                .ext_timestamp
                                                .as_deref()
                                                .map(|t| xmpp_timestamp_to_iso(Some(t)));
                                            let _ = ack_tx.send(Ok(server_ts));
                                        }
                                    }
                                }
                            }
                            let should_stop = {
                                let cfg = config.clone();
                                let svc = service.clone();
                                let ev = events.clone();
                                tokio::task::spawn_blocking(move || {
                                    dispatch_message(&cfg, &svc, &ev, &msg)
                                })
                                .await
                                .unwrap_or(false)
                            };
                            if should_stop {
                                fail_all_pending(&mut pending_p2p_acks, &mut pending_stanza_acks, "need_logout");
                                let _ = send_xml(&mut ws_tx, encode_close()).await;
                                let _ = ws_tx.close().await;
                                return SessionOutcome::Stop;
                            }
                        }
                        XmppStanza::Open { .. }
                        | XmppStanza::StreamOpen { .. }
                        | XmppStanza::Features { .. }
                        | XmppStanza::SaslChallenge(_)
                        | XmppStanza::SaslSuccess(_)
                        | XmppStanza::SaslFailure { .. } => {}
                    }
                }
            }
        }
    }
}

pub async fn run_xmpp_loop(
    mut config: XmppConfig,
    timings: XmppTimings,
    service: ConnectService,
    events: UnboundedSender<RealtimeEvent>,
    mut cmd_rx: UnboundedReceiver<XmppCommand>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff_idx = 0usize;
    let mut auth_refresh_attempted = false;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let attempt_start = Instant::now();
        let mut reached_ready = false;
        let outcome = run_single_session(
            &config,
            &timings,
            &service,
            &events,
            &mut cmd_rx,
            &mut shutdown_rx,
            &mut reached_ready,
        )
        .await;
        if reached_ready {
            auth_refresh_attempted = false;
            backoff_idx = 0;
        }
        match outcome {
            SessionOutcome::Stop => break,
            SessionOutcome::AuthFailed(detail) => {
                if !auth_refresh_attempted {
                    auth_refresh_attempted = true;
                    warn!(detail = %detail, "XMPP SASL auth failed; refreshing session metadata once");
                    match service.refresh_session_metadata_inner(false).await {
                        Ok(refreshed) => {
                            if let Some(new_cfg) = XmppConfig::from_session(&refreshed) {
                                config = new_cfg;
                                info!("Refreshed XMPP credentials via v1/auth/session/; retrying connection");
                                continue;
                            }
                            warn!("Refreshed session metadata missing XMPP credentials");
                        }
                        Err(err) => {
                            warn!(error = %err, "Failed to refresh session metadata after XMPP SASL failure");
                        }
                    }
                }
                let _ = events.send(RealtimeEvent::SessionClosed {
                    reason: SessionCloseReason::AuthFailed(detail),
                });
                break;
            }
            SessionOutcome::Reconnect(reason) => {
                if attempt_start.elapsed() > Duration::from_secs(30) {
                    backoff_idx = 0;
                }
                if let Some(ref r) = reason {
                    warn!(reason = %r, "XMPP disconnected; will reconnect");
                }
                let _ = events.send(RealtimeEvent::Disconnected { reason });

                let base_secs = timings
                    .backoff_secs
                    .get(backoff_idx)
                    .copied()
                    .or_else(|| timings.backoff_secs.last().copied())
                    .unwrap_or(30);
                if backoff_idx + 1 < timings.backoff_secs.len() {
                    backoff_idx += 1;
                }

                let delay = reconnect_delay_with_jitter(base_secs, next_jitter_seed());
                let sleep = tokio::time::sleep(delay);
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        _ = shutdown_rx.changed() => {
                            drain_cmd_rx(&mut cmd_rx, "XMPP остановлен");
                            debug!("XMPP loop exited");
                            return;
                        }
                        Some(cmd) = cmd_rx.recv() => {
                            fail_xmpp_command(cmd, "XMPP переподключается");
                        }
                        _ = &mut sleep => break,
                    }
                }
            }
        }
    }
    drain_cmd_rx(&mut cmd_rx, "XMPP остановлен");
    debug!("XMPP loop exited");
}
