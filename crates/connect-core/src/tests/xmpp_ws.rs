use crate::*;
use super::{read_http_request, write_http_response};

#[test]
fn test_xmpp_handshake_with_mock_websocket() {
    use crate::xmpp::{
        build_digest_md5_response, encode_replica_p2p, parse_digest_challenge,
        parse_stanza_frame, XmppStanza,
    };
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let subprotocol_ok = Arc::new(AtomicBool::new(false));
        let subprotocol_flag = subprotocol_ok.clone();
        let close_received = Arc::new(AtomicBool::new(false));
        let close_flag = close_received.clone();

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(
                tcp,
                move |req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                      mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    let proto = req
                        .headers()
                        .get("Sec-WebSocket-Protocol")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if proto == "xmpp" {
                        subprotocol_flag.store(true, Ordering::SeqCst);
                        resp.headers_mut().insert(
                            "Sec-WebSocket-Protocol",
                            HeaderValue::from_static("xmpp"),
                        );
                    }
                    Ok(resp)
                },
            )
            .await
            .unwrap();

            // 1. Expect initial <open/>
            let msg = ws.next().await.unwrap().unwrap();
            assert!(msg.to_text().unwrap().contains("<open"));
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/><stream:features><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#
                    .into(),
            ))
            .await
            .unwrap();

            // 2. Expect <auth mechanism="DIGEST-MD5"/>
            let auth = ws.next().await.unwrap().unwrap();
            assert!(auth.to_text().unwrap().contains("DIGEST-MD5"));
            let ch = B64.encode(br#"realm="xmpp.test",nonce="nonce42",qop="auth",charset=utf-8,algorithm=md5-sess"#);
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{ch}</challenge>"#)
                    .into(),
            ))
            .await
            .unwrap();

            // 3. Verify DIGEST-MD5 response
            let sasl_resp = ws.next().await.unwrap().unwrap();
            let resp_stanzas = parse_stanza_frame(sasl_resp.to_text().unwrap());
            assert!(resp_stanzas.is_empty()); // <response> is client-only nonza
            let b64_start = sasl_resp.to_text().unwrap().find('>').unwrap() + 1;
            let b64_end = sasl_resp.to_text().unwrap().rfind('<').unwrap();
            let decoded = String::from_utf8(
                B64.decode(&sasl_resp.to_text().unwrap()[b64_start..b64_end])
                    .unwrap(),
            )
            .unwrap();
            let params = parse_digest_challenge(&decoded);
            let expected = build_digest_md5_response(
                "me-1",
                "xmpp-pw",
                "xmpp.test",
                "nonce42",
                params.get("cnonce").unwrap(),
                "00000001",
                "auth",
                "xmpp/xmpp.test",
            );
            assert_eq!(params.get("response").map(String::as_str), Some(expected.as_str()));

            // Send valid RFC 2831 rspauth challenge
            let rspauth_hex = crate::xmpp::build_digest_md5_rspauth(
                "me-1",
                "xmpp-pw",
                "xmpp.test",
                "nonce42",
                params.get("cnonce").unwrap(),
                "00000001",
                "auth",
                "xmpp/xmpp.test",
            );
            let rspauth = B64.encode(format!("rspauth={rspauth_hex}"));
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{rspauth}</challenge>"#)
                    .into(),
            ))
            .await
            .unwrap();
            let empty_resp = ws.next().await.unwrap().unwrap();
            assert!(empty_resp.to_text().unwrap().contains("<response"));
            ws.send(WsMessage::Text(
                r#"<success xmlns="urn:ietf:params:xml:ns:xmpp-sasl"/>"#.into(),
            ))
            .await
            .unwrap();

            // 4. Expect second <open/>
            let reopen = ws.next().await.unwrap().unwrap();
            assert!(reopen.to_text().unwrap().contains("<open"));
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s2"/><stream:features><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"/><session xmlns="urn:ietf:params:xml:ns:xmpp-session"/></stream:features>"#
                    .into(),
            ))
            .await
            .unwrap();

            // 5. Bind resource desktop-s-1
            let bind = ws.next().await.unwrap().unwrap();
            let bind_text = bind.to_text().unwrap();
            assert!(bind_text.contains("<resource>desktop-s-1</resource>"));
            let bind_id = match &parse_stanza_frame(bind_text)[0] {
                XmppStanza::Iq { id, .. } => id.clone(),
                other => panic!("Expected bind IQ, got {other:?}"),
            };
            ws.send(WsMessage::Text(
                format!(r#"<iq type="result" id="{bind_id}"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><jid>me-1@xmpp.test/desktop-s-1</jid></bind></iq>"#)
                    .into(),
            ))
            .await
            .unwrap();

            // 6. Session IQ
            let sess = ws.next().await.unwrap().unwrap();
            let sess_id = match &parse_stanza_frame(sess.to_text().unwrap())[0] {
                XmppStanza::Iq { id, .. } => id.clone(),
                other => panic!("Expected session IQ, got {other:?}"),
            };
            ws.send(WsMessage::Text(format!(r#"<iq type="result" id="{sess_id}"/>"#).into()))
                .await
                .unwrap();

            // 7. AuthInfo message
            let auth_info = ws.next().await.unwrap().unwrap();
            match &parse_stanza_frame(auth_info.to_text().unwrap())[0] {
                XmppStanza::Message(m) => {
                    assert_eq!(m.ext_type.as_deref(), Some("info"));
                    assert_eq!(m.ext_subtype.as_deref(), Some("auth"));
                    assert_eq!(m.field("session_id"), Some("s-1"));
                    assert_eq!(m.field("agent_id"), Some("me-1"));
                    assert_eq!(m.field("partner_id"), Some("p-1"));
                    assert_eq!(m.field("organization_id"), Some("o-1"));
                }
                other => panic!("Expected AuthInfo message, got {other:?}"),
            }
            ws.send(WsMessage::Text(
                r#"<message from="me-1@xmpp.test/desktop-s-1" type="chat"><buhphone xmlns="jabber:client" type="session" subtype="ok"><last_status>1</last_status></buhphone></message>"#
                    .into(),
            ))
            .await
            .unwrap();

            // 8. Presence
            let presence = ws.next().await.unwrap().unwrap();
            assert!(presence.to_text().unwrap().contains("<presence"));

            // 9. Send incoming P2P replica, edit, read, remove
            let replica = encode_replica_p2p(
                "me-1@xmpp.test",
                "peer-2@xmpp.test/desktop-p",
                "st-1",
                "msg-1",
                "peer-2",
                "me-1",
                "Привет из XMPP!",
                1_730_000_000_000,
            );
            ws.send(WsMessage::Text(replica.into())).await.unwrap();

            let edit = r#"<message from="peer-2@xmpp.test/desktop-p" to="me-1@xmpp.test" type="chat" id="st-2"><body>Изменено</body><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_edit" timestamp="1730000001000"><uid>u2</uid><message_id>msg-1</message_id><author_id>peer-2</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#;
            ws.send(WsMessage::Text(edit.into())).await.unwrap();

            let read = r#"<message from="peer-2@xmpp.test/desktop-p" to="me-1@xmpp.test" type="chat" id="st-3"><buhphone xmlns="jabber:client" type="read" subtype="p2pchat" timestamp="1730000002000"><uid>u3</uid><message_id>msg-1</message_id><author_id>me-1</author_id><receiver_id>peer-2</receiver_id></buhphone></message>"#;
            ws.send(WsMessage::Text(read.into())).await.unwrap();

            let remove = r#"<message from="peer-2@xmpp.test/desktop-p" to="me-1@xmpp.test" type="chat" id="st-4"><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_remove" timestamp="1730000003000"><uid>u4</uid><message_id>msg-1</message_id><author_id>peer-2</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#;
            ws.send(WsMessage::Text(remove.into())).await.unwrap();

            // Wait for client close
            while let Some(Ok(frame)) = ws.next().await {
                if let WsMessage::Text(t) = frame {
                    if t.contains("<close") {
                        close_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                } else if matches!(frame, WsMessage::Close(_)) {
                    break;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("xmpp_mock.db");
        let session = SessionState {
            router_url: "https://router.test/".to_string(),
            rest_url: "https://rest.test/".to_string(),
            fs_url: String::new(),
            login: "me@example.com".to_string(),
            password_md5: None,
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok".to_string(),
            remember_me: true,
            session_id: "s-1".to_string(),
            xmpp_url: format!("ws://{addr}/ws"),
            xmpp_password: "xmpp-pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            partner_id: Some("p-1".to_string()),
            organization_id: Some("o-1".to_string()),
            access_to_service_desk: true,
            is_imported: false,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        let config = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), config, timings, ev_tx);

        let mut saw_connected = false;
        let mut saw_message = false;
        let mut saw_edit = false;
        let mut saw_read = false;
        let mut saw_remove = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline
            && !(saw_connected && saw_message && saw_edit && saw_read && saw_remove)
        {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv()).await
            {
                match ev {
                    RealtimeEvent::Connected => saw_connected = true,
                    RealtimeEvent::Message { chat_key, message } => {
                        assert_eq!(chat_key, "p2p:peer-2");
                        assert_eq!(message.text, "Привет из XMPP!");
                        saw_message = true;
                    }
                    RealtimeEvent::MessageUpdated { chat_key, message_id, text } => {
                        assert_eq!(chat_key, "p2p:peer-2");
                        assert_eq!(message_id, "msg-1");
                        assert_eq!(text, "Изменено");
                        saw_edit = true;
                    }
                    RealtimeEvent::ReadReceipt { chat_key, message_id, .. } => {
                        assert_eq!(chat_key, "p2p:peer-2");
                        assert_eq!(message_id, "msg-1");
                        saw_read = true;
                    }
                    RealtimeEvent::MessageRemoved { chat_key, message_id } => {
                        assert_eq!(chat_key, "p2p:peer-2");
                        assert_eq!(message_id, "msg-1");
                        saw_remove = true;
                    }
                    _ => {}
                }
            }
        }

        assert!(subprotocol_ok.load(Ordering::SeqCst), "Sec-WebSocket-Protocol: xmpp required");
        assert!(saw_connected);
        assert!(saw_message);
        assert!(saw_edit);
        assert!(saw_read);
        assert!(saw_remove);

        // Verify message was soft-deleted in SQLite (`state = "D"`) and chat row exists.
        let msgs = svc.load_cached_messages("p2p:peer-2").unwrap();
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].is_deleted());
        assert_eq!(msgs[0].state, "D");
        assert_eq!(msgs[0].text, "");
        let chats = svc.load_cached_chats().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].chat_key, "p2p:peer-2");

        svc.stop_realtime();
        let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    });
}

#[test]
fn test_xmpp_conflict_stops_without_reconnect() {
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_clone = accepts.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                accepts_clone.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(
                    tcp,
                    |_req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                     mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                        resp.headers_mut().insert(
                            "Sec-WebSocket-Protocol",
                            tokio_tungstenite::tungstenite::http::HeaderValue::from_static(
                                "xmpp",
                            ),
                        );
                        Ok(resp)
                    },
                )
                .await
                {
                    let _ = ws.next().await;
                    let _ = ws
                        .send(WsMessage::Text(
                            r#"<stream:error><conflict xmlns="urn:ietf:params:xml:ns:xmpp-streams"/><text>Replaced by new connection</text></stream:error>"#
                                .into(),
                        ))
                        .await;
                    let _ = ws.close(None).await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("conflict.db");
        let session = SessionState {
            agent_id: "me-1".to_string(),
            session_id: "s-1".to_string(),
            xmpp_url: format!("ws://{addr}/ws"),
            xmpp_password: "pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        let config = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(3),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(3),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), config, timings, ev_tx);

        let ev = tokio::time::timeout(Duration::from_secs(3), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(
                ev,
                RealtimeEvent::SessionClosed {
                    reason: SessionCloseReason::ConnectionConflict
                }
            ),
            "unexpected event: {ev:?}"
        );

        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(accepts.load(Ordering::SeqCst), 1, "must not reconnect after conflict");
        svc.stop_realtime();
        server.abort();
    });
}

#[test]
fn test_xmpp_p2p_send_echo_and_rest_fallback() {
    use crate::xmpp::{encode_replica_p2p, parse_stanza_frame, XmppStanza};
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Mock HTTP server for REST fallback verification
        let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http_listener.local_addr().unwrap();
        let http_base = format!("http://{http_addr}/");
        let rest_send_calls = Arc::new(AtomicUsize::new(0));
        let rest_send_calls_srv = rest_send_calls.clone();
        let last_rest_body: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let last_rest_body_srv = last_rest_body.clone();
        let http_server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = http_listener.accept().await else {
                    break;
                };
                let (headers, body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                if first.starts_with("PUT /v1/chat/p2p/send/text/") {
                    rest_send_calls_srv.fetch_add(1, Ordering::SeqCst);
                    *last_rest_body_srv.lock().unwrap() =
                        String::from_utf8_lossy(&body).to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        // Mock WebSocket server that completes handshake and echoes p2pchatecho
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_addr = ws_listener.local_addr().unwrap();
        let ws_server = tokio::spawn(async move {
            let (tcp, _) = ws_listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(
                tcp,
                |_req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                 mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    resp.headers_mut().insert(
                        "Sec-WebSocket-Protocol",
                        HeaderValue::from_static("xmpp"),
                    );
                    Ok(resp)
                },
            )
            .await
            .unwrap();

            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/><stream:features><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
            )).await.unwrap();
            let _ = ws.next().await;
            let ch = B64.encode(br#"realm="xmpp.test",nonce="n1",qop="auth",charset=utf-8,algorithm=md5-sess"#);
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{ch}</challenge>"#).into(),
            )).await.unwrap();
            let sasl_resp = ws.next().await.unwrap().unwrap();
            let resp_txt = sasl_resp.to_text().unwrap();
            let b64_start = resp_txt.find('>').unwrap() + 1;
            let b64_end = resp_txt.rfind('<').unwrap();
            let decoded = String::from_utf8(B64.decode(&resp_txt[b64_start..b64_end]).unwrap()).unwrap();
            let cnonce = crate::xmpp::parse_digest_challenge(&decoded)["cnonce"].clone();
            let rspauth_hex = crate::xmpp::build_digest_md5_rspauth(
                "me-1",
                "pw",
                "xmpp.test",
                "n1",
                &cnonce,
                "00000001",
                "auth",
                "xmpp/xmpp.test",
            );
            let rsp = B64.encode(format!("rspauth={rspauth_hex}"));
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{rsp}</challenge>"#).into(),
            )).await.unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(r#"<success xmlns="urn:ietf:params:xml:ns:xmpp-sasl"/>"#.into())).await.unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s2"/><stream:features><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"/></stream:features>"#.into(),
            )).await.unwrap();
            let bind = ws.next().await.unwrap().unwrap();
            let bind_id = match &parse_stanza_frame(bind.to_text().unwrap())[0] {
                XmppStanza::Iq { id, .. } => id.clone(),
                other => panic!("expected bind iq, got {other:?}"),
            };
            ws.send(WsMessage::Text(
                format!(r#"<iq type="result" id="{bind_id}"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><jid>me-1@xmpp.test/desktop-s-1</jid></bind></iq>"#).into(),
            )).await.unwrap();
            let _ = ws.next().await; // AuthInfo
            ws.send(WsMessage::Text(
                r#"<message from="me-1@xmpp.test/desktop-s-1" type="chat"><buhphone xmlns="jabber:client" type="session" subtype="ok"><last_status>1</last_status></buhphone></message>"#.into(),
            )).await.unwrap();
            let _ = ws.next().await; // presence

            while let Some(Ok(frame)) = ws.next().await {
                if let WsMessage::Text(t) = frame {
                    if t.contains("<close") {
                        break;
                    }
                    for stanza in parse_stanza_frame(t.as_str()) {
                        if let XmppStanza::Message(m) = stanza {
                            if m.ext_type.as_deref() == Some("replica")
                                && m.ext_subtype.as_deref() == Some("p2pchat")
                            {
                                let uid = m.field("uid").unwrap_or("").to_string();
                                let echo = encode_replica_p2p(
                                    "me-1@xmpp.test",
                                    "me-1@xmpp.test/desktop-s-1",
                                    "st-echo",
                                    &uid,
                                    "me-1",
                                    "peer-2",
                                    m.body.as_deref().unwrap_or(""),
                                    1_730_000_000_500,
                                )
                                .replace(r#"subtype="p2pchat""#, r#"subtype="p2pchatecho""#);
                                let _ = ws.send(WsMessage::Text(echo.into())).await;
                            }
                        }
                    }
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("xmpp_echo.db");
        let session = SessionState {
            router_url: http_base.clone(),
            rest_url: http_base.clone(),
            fs_url: String::new(),
            login: "me@example.com".to_string(),
            password_md5: None,
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok".to_string(),
            remember_me: true,
            session_id: "s-1".to_string(),
            xmpp_url: format!("ws://{ws_addr}/ws"),
            xmpp_password: "pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            partner_id: None,
            organization_id: None,
            access_to_service_desk: false,
            is_imported: false,
            ..SessionState::default()
        };
        let chat = ChatSummary {
            chat_key: "p2p:peer-2".to_string(),
            kind: ChatKind::P2P,
            target_id: "peer-2".to_string(),
            line_id: None,
            user_id: None,
            title: "Peer 2".to_string(),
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
            unread_count: 0,
            pinned_position: None,
            xmpp_domain: Some("xmpp.test".to_string()),
            notifications_enabled: true,
            birthday: None,
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            store.upsert_chats(std::slice::from_ref(&chat)).unwrap();
        }
        let config = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), config, timings, ev_tx);

        // Wait until XMPP is connected
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut connected = false;
        while tokio::time::Instant::now() < deadline && !connected {
            if let Ok(Some(RealtimeEvent::Connected)) =
                tokio::time::timeout(Duration::from_secs(2), ev_rx.recv()).await
            {
                connected = true;
            }
        }
        assert!(connected, "XMPP did not connect");

        // Scenario A: sent over XMPP with p2pchatecho -> NO REST call
        let msgs = svc
            .send_message_with_options(&chat, "Привет через XMPP", SendMessageOptions::default())
            .await
            .unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].state, "delivered");
        assert_eq!(msgs[0].text, "Привет через XMPP");
        assert_eq!(rest_send_calls.load(Ordering::SeqCst), 0);

        // Scenario B: stop XMPP -> seamless REST fallback with reply option
        svc.stop_realtime();
        let opts = SendMessageOptions {
            reply_to_id: Some("orig-42".to_string()),
            reply_preview: Some("Исходное".to_string()),
            forward: None,
        };
        let msgs2 = svc
            .send_message_with_options(&chat, "Ответ через REST", opts)
            .await
            .unwrap();
        assert_eq!(msgs2.len(), 2);
        assert_eq!(msgs2[1].state, "sent");
        assert_eq!(rest_send_calls.load(Ordering::SeqCst), 1);
        let body_json: serde_json::Value =
            serde_json::from_str(&last_rest_body.lock().unwrap()).unwrap();
        assert_eq!(body_json["reply"]["to"], "orig-42");

        ws_server.abort();
        http_server.abort();
    });
}

#[test]
fn test_xmpp_conference_and_line_direct_dispatch() {
    use crate::xmpp::{parse_stanza_frame, XmppStanza};
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(
                tcp,
                |_req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                 mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    resp.headers_mut().insert(
                        "Sec-WebSocket-Protocol",
                        HeaderValue::from_static("xmpp"),
                    );
                    Ok(resp)
                },
            )
            .await
            .unwrap();

            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/><stream:features><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
            )).await.unwrap();
            let _ = ws.next().await;
            let ch = B64.encode(br#"realm="xmpp.test",nonce="n2",qop="auth",charset=utf-8,algorithm=md5-sess"#);
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{ch}</challenge>"#).into(),
            )).await.unwrap();
            let sasl_resp = ws.next().await.unwrap().unwrap();
            let resp_txt = sasl_resp.to_text().unwrap();
            let b64_start = resp_txt.find('>').unwrap() + 1;
            let b64_end = resp_txt.rfind('<').unwrap();
            let decoded = String::from_utf8(B64.decode(&resp_txt[b64_start..b64_end]).unwrap()).unwrap();
            let cnonce = crate::xmpp::parse_digest_challenge(&decoded)["cnonce"].clone();
            let rspauth_hex = crate::xmpp::build_digest_md5_rspauth(
                "me-1",
                "pw",
                "xmpp.test",
                "n2",
                &cnonce,
                "00000001",
                "auth",
                "xmpp/xmpp.test",
            );
            let rsp = B64.encode(format!("rspauth={rspauth_hex}"));
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{rsp}</challenge>"#).into(),
            )).await.unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(r#"<success xmlns="urn:ietf:params:xml:ns:xmpp-sasl"/>"#.into())).await.unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s2"/><stream:features><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"/></stream:features>"#.into(),
            )).await.unwrap();
            let bind = ws.next().await.unwrap().unwrap();
            let bind_id = match &parse_stanza_frame(bind.to_text().unwrap())[0] {
                XmppStanza::Iq { id, .. } => id.clone(),
                other => panic!("expected bind iq, got {other:?}"),
            };
            ws.send(WsMessage::Text(
                format!(r#"<iq type="result" id="{bind_id}"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><jid>me-1@xmpp.test/desktop-s-1</jid></bind></iq>"#).into(),
            )).await.unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<message from="me-1@xmpp.test/desktop-s-1" type="chat"><buhphone xmlns="jabber:client" type="session" subtype="ok"><last_status>1</last_status></buhphone></message>"#.into(),
            )).await.unwrap();
            let _ = ws.next().await; // presence

            let frames = [
                // Conference
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s1"><body>Привет в группе</body><buhphone xmlns="jabber:client" type="replica" subtype="conference" timestamp="1730000000100"><uid>cm-1</uid><author_id>peer-2</author_id><conference_id>c-1</conference_id></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s2"><body>Группа ред.</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit" timestamp="1730000001"><uid>ce-1</uid><message_id>cm-1</message_id><author_id>peer-2</author_id><conference_id>c-1</conference_id></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s3"><buhphone xmlns="jabber:client" type="conference" subtype="read" timestamp="1730000002000"><uid>crd-1</uid><message_id>cm-1</message_id><author_id>peer-2</author_id><receiver_id>me-1</receiver_id><conference_id>c-1</conference_id><remaining_unread>0</remaining_unread></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s4"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message" timestamp="1730000003000"><uid>cp-1</uid><agent_id>peer-2</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>c-1</chat_id></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s5"><buhphone xmlns="jabber:client" type="reaction" subtype="add" timestamp="1730000004000"><uid>cra-1</uid><agent_id>peer-2</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>c-1</chat_id><value>👍</value></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s6"><buhphone xmlns="jabber:client" type="reaction" subtype="remove" timestamp="1730000005000"><uid>crr-1</uid><agent_id>peer-2</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>c-1</chat_id></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s7"><buhphone xmlns="jabber:client" type="pinning" subtype="unpin_message" timestamp="1730000006000"><uid>cup-1</uid><agent_id>peer-2</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>c-1</chat_id></buhphone></message>"#,
                r#"<message from="c-1@conference.xmpp.test/peer-2" type="groupchat" id="s8"><buhphone xmlns="jabber:client" type="conference" subtype="replica_remove" timestamp="1730000007"><uid>crm-1</uid><message_id>cm-1</message_id><author_id>peer-2</author_id><conference_id>c-1</conference_id></buhphone></message>"#,
                // Support line (received: user_id == self.agent_id)
                r#"<message from="me-1-l-9@conference.xmpp.test/supp-1" type="groupchat" id="s9"><body>Ответ линии</body><buhphone xmlns="jabber:client" type="replica" subtype="userchat" timestamp="1730000008000"><uid>lm-1</uid><author_id>supp-1</author_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
                r#"<message from="me-1-l-9@conference.xmpp.test/supp-1" type="groupchat" id="s10"><body>Линия ред.</body><buhphone xmlns="jabber:client" type="service" subtype="replica_edit" timestamp="1730000009"><uid>le-1</uid><message_id>lm-1</message_id><author_id>supp-1</author_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
                r#"<message from="me-1-l-9@conference.xmpp.test/supp-1" type="groupchat" id="s11"><buhphone xmlns="jabber:client" type="read" subtype="service" timestamp="1730000010000"><uid>lrd-1</uid><owner_user_id>me-1</owner_user_id><service_id>l-9</service_id><message_id>lm-1</message_id><receiver_id>me-1</receiver_id><remaining_unread>0</remaining_unread></buhphone></message>"#,
                r#"<message from="me-1-l-9@conference.xmpp.test/supp-1" type="groupchat" id="s12"><buhphone xmlns="jabber:client" type="service" subtype="replica_remove" timestamp="1730000011"><uid>lrm-1</uid><message_id>lm-1</message_id><author_id>supp-1</author_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
            ];
            for f in frames {
                ws.send(WsMessage::Text(f.into())).await.unwrap();
            }

            while let Some(Ok(frame)) = ws.next().await {
                if let WsMessage::Text(t) = frame {
                    if t.contains("<close") {
                        break;
                    }
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("xmpp_conf_line.db");
        let session = SessionState {
            router_url: "https://router.test/".to_string(),
            rest_url: "https://rest.test/".to_string(),
            fs_url: String::new(),
            login: "me@example.com".to_string(),
            password_md5: None,
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok".to_string(),
            remember_me: true,
            session_id: "s-1".to_string(),
            xmpp_url: format!("ws://{addr}/ws"),
            xmpp_password: "pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            partner_id: None,
            organization_id: None,
            access_to_service_desk: false,
            is_imported: false,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        let config = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), config, timings, ev_tx);

        let mut msg_keys = Vec::new();
        let mut edit_keys = Vec::new();
        let mut read_keys = Vec::new();
        let mut rm_keys = Vec::new();
        let mut pin_events = Vec::new();
        let mut react_events = Vec::new();
        let mut saw_refresh = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline && rm_keys.len() < 2 {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv()).await
            {
                match ev {
                    RealtimeEvent::Message { chat_key, .. } => msg_keys.push(chat_key),
                    RealtimeEvent::MessageUpdated { chat_key, .. } => edit_keys.push(chat_key),
                    RealtimeEvent::ReadReceipt { chat_key, .. } => read_keys.push(chat_key),
                    RealtimeEvent::MessageRemoved { chat_key, .. } => rm_keys.push(chat_key),
                    RealtimeEvent::PinChanged { chat_key, pinned, .. } => {
                        pin_events.push((chat_key, pinned));
                    }
                    RealtimeEvent::ReactionChanged { chat_key, message_id } => {
                        react_events.push((chat_key, message_id));
                    }
                    RealtimeEvent::NeedsRefresh { .. } => saw_refresh = true,
                    _ => {}
                }
            }
        }

        assert!(!saw_refresh, "conference/line events must be handled directly without NeedsRefresh");
        assert_eq!(msg_keys, vec!["conf:c-1", "line_rec:l-9:me-1"]);
        assert_eq!(edit_keys, vec!["conf:c-1", "line_rec:l-9:me-1"]);
        assert_eq!(read_keys, vec!["conf:c-1", "line_rec:l-9:me-1"]);
        assert_eq!(rm_keys, vec!["conf:c-1", "line_rec:l-9:me-1"]);
        assert_eq!(
            pin_events,
            vec![("conf:c-1".to_string(), true), ("conf:c-1".to_string(), false)]
        );
        assert_eq!(
            react_events,
            vec![
                ("conf:c-1".to_string(), "cm-1".to_string()),
                ("conf:c-1".to_string(), "cm-1".to_string()),
            ]
        );
        let conf_msgs = svc.load_cached_messages("conf:c-1").unwrap();
        assert_eq!(conf_msgs.len(), 1);
        assert!(conf_msgs[0].is_deleted());
        let line_msgs = svc.load_cached_messages("line_rec:l-9:me-1").unwrap();
        assert_eq!(line_msgs.len(), 1);
        assert!(line_msgs[0].is_deleted());

        svc.stop_realtime();
        server.abort();
    });
}

#[test]
fn test_xmpp_reconnect_delay_jitter_bounds_and_spread() {
    use std::collections::HashSet;
    use std::time::Duration;

    assert_eq!(crate::xmpp::reconnect_delay_with_jitter(0, 42), Duration::ZERO);

    for base_secs in [1u64, 5, 10, 30] {
        let min_ms = base_secs * 800;
        let max_ms = base_secs * 1200;
        let mut seen = HashSet::new();
        for seed in 0..64u64 {
            let d = crate::xmpp::reconnect_delay_with_jitter(base_secs, seed);
            let ms = d.as_millis() as u64;
            assert!(
                (min_ms..=max_ms).contains(&ms),
                "jittered delay {ms}ms out of [{min_ms}, {max_ms}] for base={base_secs}s"
            );
            seen.insert(ms);
        }
        assert!(
            seen.len() > 10,
            "expected non-zero jitter spread for base={base_secs}s, got {} distinct values",
            seen.len()
        );
    }
}

#[test]
fn test_xmpp_sasl_failure_one_shot_refresh_recovers_and_stops_on_second_failure() {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    async fn accept_xmpp_ws(
        tcp: tokio::net::TcpStream,
    ) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
        tokio_tungstenite::accept_hdr_async(
            tcp,
            |_req: &tokio_tungstenite::tungstenite::handshake::server::Request,
             mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                resp.headers_mut()
                    .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("xmpp"));
                Ok(resp)
            },
        )
        .await
        .unwrap()
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // --- Part A: SaslFailure -> single refresh_session_metadata -> recovers with rotated password ---
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_addr = ws_listener.local_addr().unwrap();
        let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http_listener.local_addr().unwrap();
        let rest_base = format!("http://{http_addr}/");

        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let refresh_calls_srv = refresh_calls.clone();
        let ws_port = ws_addr.port();

        let http_srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = http_listener.accept().await else {
                    break;
                };
                let (headers, _body) = super::read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                if first.starts_with("POST /v1/auth/session/") {
                    refresh_calls_srv.fetch_add(1, Ordering::SeqCst);
                    let json = format!(
                        r#"{{"session_id":"s-rot","servers":{{"fs":[],"xmpp":{{"password":"new-xmpp-pw","endpoints":[{{"host":"127.0.0.1:{ws_port}","port":{ws_port},"url":"/ws","protocol":"ws","secure":false}}]}}}},"user":{{"agent":{{"id":"me-1","xmpp_domain":"xmpp.test","agent_type":1}}}}}}"#
                    );
                    super::write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes())
                        .await;
                } else {
                    super::write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let ws_attempts = Arc::new(AtomicUsize::new(0));
        let ws_attempts_srv = ws_attempts.clone();
        let ws_srv = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((tcp, _)) = ws_listener.accept().await else {
                    break;
                };
                let attempt = ws_attempts_srv.fetch_add(1, Ordering::SeqCst);
                let mut ws = accept_xmpp_ws(tcp).await;
                // 1. Read <open/>
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/>"#.into(),
                ))
                .await
                .unwrap();
                ws.send(WsMessage::Text(
                    r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams"><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
                ))
                .await
                .unwrap();
                // 2. Read <auth mechanism='DIGEST-MD5'/>
                let _ = ws.next().await;
                let challenge = B64.encode(b"realm=\"xmpp.test\",nonce=\"n-123\",qop=\"auth\",charset=utf-8,algorithm=md5-sess");
                ws.send(WsMessage::Text(
                    format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{challenge}</challenge>"#).into(),
                ))
                .await
                .unwrap();
                // 3. Read SASL response
                let resp_frame = ws.next().await.unwrap().unwrap().into_text().unwrap();
                if attempt == 0 {
                    // Reject stale password with SaslFailure
                    ws.send(WsMessage::Text(
                        r#"<failure xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><not-authorized/></failure>"#.into(),
                    ))
                    .await
                    .unwrap();
                    let _ = ws.close(None).await;
                    continue;
                }
                // Second attempt must have authenticated with the refreshed password!
                let expected = crate::xmpp::build_digest_md5_response(
                    "me-1",
                    "new-xmpp-pw",
                    "xmpp.test",
                    "n-123",
                    // extract cnonce from client's response
                    &{
                        let start = resp_frame.find('>').unwrap() + 1;
                        let end = resp_frame.rfind('<').unwrap();
                        let decoded = String::from_utf8(B64.decode(&resp_frame[start..end]).unwrap()).unwrap();
                        crate::xmpp::parse_digest_challenge(&decoded)["cnonce"].clone()
                    },
                    "00000001",
                    "auth",
                    "xmpp/xmpp.test",
                );
                let start = resp_frame.find('>').unwrap() + 1;
                let end = resp_frame.rfind('<').unwrap();
                let decoded = String::from_utf8(B64.decode(&resp_frame[start..end]).unwrap()).unwrap();
                let parsed_params = crate::xmpp::parse_digest_challenge(&decoded);
                assert_eq!(parsed_params["response"], expected);
                let rspauth_hex = crate::xmpp::build_digest_md5_rspauth(
                    "me-1",
                    "new-xmpp-pw",
                    "xmpp.test",
                    "n-123",
                    &parsed_params["cnonce"],
                    "00000001",
                    "auth",
                    "xmpp/xmpp.test",
                );
                let rspauth_b64 = B64.encode(format!("rspauth={rspauth_hex}"));
                ws.send(WsMessage::Text(
                    format!(r#"<success xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{rspauth_b64}</success>"#)
                        .into(),
                ))
                .await
                .unwrap();
                // Reopen + bind + auth_info -> Ready
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"/></stream:features>"#.into(),
                ))
                .await
                .unwrap();
                let bind_iq = ws.next().await.unwrap().unwrap().into_text().unwrap();
                let bind_id = bind_iq.split("id=\"").nth(1).unwrap().split('"').next().unwrap();
                ws.send(WsMessage::Text(
                    format!(r#"<iq type="result" id="{bind_id}"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><jid>me-1@xmpp.test/desktop-s-rot</jid></bind></iq>"#).into(),
                ))
                .await
                .unwrap();
                let _ = ws.next().await; // auth_info
                ws.send(WsMessage::Text(
                    r#"<message type="chat"><buhphone xmlns="jabber:client" type="session" subtype="ok"/></message>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.next().await; // presence
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("sasl_recover.db");
        let session = SessionState {
            router_url: rest_base.clone(),
            rest_url: rest_base.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "live-tok".to_string(),
            remember_me: true,
            session_id: "s-stale".to_string(),
            xmpp_url: format!("ws://{ws_addr}/ws"),
            xmpp_password: "old-stale-xmpp-pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        let cfg = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), cfg, timings, ev_tx);

        let ev = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev, RealtimeEvent::Connected),
            "expected recovery to Connected after one-shot refresh, got {ev:?}"
        );
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ws_attempts.load(Ordering::SeqCst), 2);
        svc.stop_realtime();
        http_srv.abort();
        ws_srv.abort();

        // --- Part B: Refresh returns 401 TokenExpired -> stops cleanly with AuthFailed ---
        let ws_listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_addr2 = ws_listener2.local_addr().unwrap();
        let http_listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr2 = http_listener2.local_addr().unwrap();
        let rest_base2 = format!("http://{http_addr2}/");

        let refresh_calls2 = Arc::new(AtomicUsize::new(0));
        let refresh_calls2_srv = refresh_calls2.clone();
        let http_srv2 = tokio::spawn(async move {
            if let Ok((mut sock, _)) = http_listener2.accept().await {
                let _ = super::read_http_request(&mut sock).await;
                refresh_calls2_srv.fetch_add(1, Ordering::SeqCst);
                super::write_http_response(&mut sock, "401 Unauthorized", "application/json", b"{}").await;
            }
        });
        let ws_srv2 = tokio::spawn(async move {
            if let Ok((tcp, _)) = ws_listener2.accept().await {
                let mut ws = accept_xmpp_ws(tcp).await;
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s2"/>"#.into(),
                ))
                .await
                .unwrap();
                ws.send(WsMessage::Text(
                    r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams"><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<failure xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><not-authorized/></failure>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.close(None).await;
            }
        });

        let db_path2 = dir.path().join("sasl_fail.db");
        let session2 = SessionState {
            router_url: rest_base2.clone(),
            rest_url: rest_base2.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            token: "expired-tok".to_string(),
            remember_me: true,
            session_id: "s-stale".to_string(),
            xmpp_url: format!("ws://{ws_addr2}/ws"),
            xmpp_password: "bad-pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            ..SessionState::default()
        };
        let (svc2, _secrets2) = super::open_test_service_with_session(&db_path2, &session2);
        let cfg2 = XmppConfig::from_session(&session2).unwrap();
        let timings2 = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx2, mut ev_rx2) = tokio::sync::mpsc::unbounded_channel();
        svc2.start_realtime_with_config_on(&tokio::runtime::Handle::current(), cfg2, timings2, ev_tx2);

        let ev2 = tokio::time::timeout(Duration::from_secs(5), ev_rx2.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev2, RealtimeEvent::SessionClosed { reason: SessionCloseReason::AuthFailed(_) }),
            "expected SessionClosed(AuthFailed) when refresh returns 401, got {ev2:?}"
        );
        assert_eq!(refresh_calls2.load(Ordering::SeqCst), 1);
        svc2.stop_realtime();
        http_srv2.abort();
        ws_srv2.abort();

        // --- Part C: Refresh returns 200 OK, but second consecutive SaslFailure still fails -> stops with AuthFailed, never loops ---
        let ws_listener3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_addr3 = ws_listener3.local_addr().unwrap();
        let ws_port3 = ws_addr3.port();
        let http_listener3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr3 = http_listener3.local_addr().unwrap();
        let rest_base3 = format!("http://{http_addr3}/");

        let refresh_calls3 = Arc::new(AtomicUsize::new(0));
        let refresh_calls3_srv = refresh_calls3.clone();
        let http_srv3 = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = http_listener3.accept().await else {
                    break;
                };
                let (headers, _body) = super::read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                if first.starts_with("POST /v1/auth/session/") {
                    refresh_calls3_srv.fetch_add(1, Ordering::SeqCst);
                    let json = format!(
                        r#"{{"session_id":"s-rot-3","servers":{{"fs":[],"xmpp":{{"password":"still-bad-pw","endpoints":[{{"host":"127.0.0.1:{ws_port3}","port":{ws_port3},"url":"/ws","protocol":"ws","secure":false}}]}}}},"user":{{"agent":{{"id":"me-1","xmpp_domain":"xmpp.test","agent_type":1}}}}}}"#
                    );
                    super::write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes())
                        .await;
                } else {
                    super::write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let ws_attempts3 = Arc::new(AtomicUsize::new(0));
        let ws_attempts3_srv = ws_attempts3.clone();
        let ws_srv3 = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((tcp, _)) = ws_listener3.accept().await else {
                    break;
                };
                ws_attempts3_srv.fetch_add(1, Ordering::SeqCst);
                let mut ws = accept_xmpp_ws(tcp).await;
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s3"/>"#.into(),
                ))
                .await
                .unwrap();
                ws.send(WsMessage::Text(
                    r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams"><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.next().await;
                ws.send(WsMessage::Text(
                    r#"<failure xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><not-authorized/></failure>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.close(None).await;
            }
        });

        let db_path3 = dir.path().join("sasl_second_fail.db");
        let session3 = SessionState {
            router_url: rest_base3.clone(),
            rest_url: rest_base3.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            token: "live-tok".to_string(),
            remember_me: true,
            session_id: "s-stale".to_string(),
            xmpp_url: format!("ws://{ws_addr3}/ws"),
            xmpp_password: "bad-pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            ..SessionState::default()
        };
        let (svc3, _secrets3) = super::open_test_service_with_session(&db_path3, &session3);
        let cfg3 = XmppConfig::from_session(&session3).unwrap();
        let timings3 = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx3, mut ev_rx3) = tokio::sync::mpsc::unbounded_channel();
        svc3.start_realtime_with_config_on(&tokio::runtime::Handle::current(), cfg3, timings3, ev_tx3);

        let ev3 = tokio::time::timeout(Duration::from_secs(5), ev_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev3, RealtimeEvent::SessionClosed { reason: SessionCloseReason::AuthFailed(_) }),
            "expected SessionClosed(AuthFailed) after second consecutive SaslFailure, got {ev3:?}"
        );
        assert_eq!(refresh_calls3.load(Ordering::SeqCst), 1);
        assert_eq!(ws_attempts3.load(Ordering::SeqCst), 2);
        svc3.stop_realtime();
        http_srv3.abort();
        ws_srv3.abort();
    });
}

#[test]
fn test_xmpp_kill_token_other_device_emits_event_and_own_token_closes_session() {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    // 1. Parser must recognize both `sub_type="token"` and `subtype="token"`.
    let parsed = crate::xmpp::parse_stanza_frame(
        r#"<message type="chat"><buhphone xmlns="jabber:client" type="kill" sub_type="token"><uid>u1</uid><token>other-dev-tok</token></buhphone></message>"#,
    );
    assert_eq!(parsed.len(), 1);
    match &parsed[0] {
        crate::xmpp::XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("kill"));
            assert_eq!(m.ext_subtype.as_deref(), Some("token"));
            assert_eq!(m.field("token"), Some("other-dev-tok"));
        }
        other => panic!("expected message stanza, got {other:?}"),
    }

    // 2. Live WebSocket dispatch: other token -> SessionTokenKilled (stays connected);
    //    own token -> SessionClosed(NeedLogout).
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let ws_srv = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(
                tcp,
                |_req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                 mut resp: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    resp.headers_mut()
                        .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("xmpp"));
                    Ok(resp)
                },
            )
            .await
            .unwrap();

            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/><stream:features xmlns:stream="http://etherx.jabber.org/streams"><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
            ))
            .await
            .unwrap();
            let _ = ws.next().await;
            let ch = B64.encode(b"realm=\"xmpp.test\",nonce=\"n1\",qop=\"auth\",charset=utf-8,algorithm=md5-sess");
            ws.send(WsMessage::Text(
                format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{ch}</challenge>"#).into(),
            ))
            .await
            .unwrap();
            let resp_frame = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let start = resp_frame.find('>').unwrap() + 1;
            let end = resp_frame.rfind('<').unwrap();
            let decoded = String::from_utf8(B64.decode(&resp_frame[start..end]).unwrap()).unwrap();
            let cnonce = crate::xmpp::parse_digest_challenge(&decoded)["cnonce"].clone();
            let rspauth_hex = crate::xmpp::build_digest_md5_rspauth(
                "me-1",
                "pw",
                "xmpp.test",
                "n1",
                &cnonce,
                "00000001",
                "auth",
                "xmpp/xmpp.test",
            );
            let rspauth_b64 = B64.encode(format!("rspauth={rspauth_hex}"));
            ws.send(WsMessage::Text(
                format!(r#"<success xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{rspauth_b64}</success>"#)
                    .into(),
            ))
            .await
            .unwrap();
            let _ = ws.next().await;
            ws.send(WsMessage::Text(
                r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"/></stream:features>"#.into(),
            ))
            .await
            .unwrap();
            let bind_iq = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let bind_id = bind_iq.split("id=\"").nth(1).unwrap().split('"').next().unwrap();
            ws.send(WsMessage::Text(
                format!(r#"<iq type="result" id="{bind_id}"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><jid>me-1@xmpp.test/desktop-s1</jid></bind></iq>"#).into(),
            ))
            .await
            .unwrap();
            let _ = ws.next().await; // auth_info
            ws.send(WsMessage::Text(
                r#"<message type="chat"><buhphone xmlns="jabber:client" type="session" subtype="ok"/></message>"#.into(),
            ))
            .await
            .unwrap();
            let _ = ws.next().await; // presence

            // Push KillToken for ANOTHER device first -> must NOT close our session
            ws.send(WsMessage::Text(
                r#"<message type="chat"><buhphone xmlns="jabber:client" type="kill" sub_type="token"><token>other-dev-tok</token></buhphone></message>"#.into(),
            ))
            .await
            .unwrap();

            // Push KillToken for OUR OWN token -> must emit SessionClosed(NeedLogout)
            ws.send(WsMessage::Text(
                r#"<message type="chat"><buhphone xmlns="jabber:client" type="kill" sub_type="token"><token>own-live-tok</token></buhphone></message>"#.into(),
            ))
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("kill_token.db");
        let session = SessionState {
            router_url: "https://r.test/".to_string(),
            rest_url: "https://api.test/".to_string(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            token: "own-live-tok".to_string(),
            remember_me: true,
            session_id: "s1".to_string(),
            xmpp_url: format!("ws://{addr}/ws"),
            xmpp_password: "pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        let cfg = XmppConfig::from_session(&session).unwrap();
        let timings = XmppTimings {
            handshake_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(5),
            backoff_secs: vec![1],
        };
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), cfg, timings, ev_tx);

        let e1 = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv()).await.unwrap().unwrap();
        assert!(matches!(e1, RealtimeEvent::Connected), "expected Connected, got {e1:?}");

        let e2 = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv()).await.unwrap().unwrap();
        assert!(
            matches!(e2, RealtimeEvent::SessionTokenKilled { ref token } if token == "other-dev-tok"),
            "expected SessionTokenKilled(other-dev-tok), got {e2:?}"
        );

        let e3 = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv()).await.unwrap().unwrap();
        assert!(
            matches!(e3, RealtimeEvent::SessionClosed { reason: SessionCloseReason::NeedLogout }),
            "expected SessionClosed(NeedLogout) for own token, got {e3:?}"
        );

        svc.stop_realtime();
        ws_srv.abort();
    });
}
