use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::models::{EndpointResponse, ServersResponse, XmppServerResponse};
use crate::xmpp::{
    build_digest_md5_first_response, parse_stanza_frame, verify_digest_md5_rspauth, XmppStanza,
};
use crate::*;

use super::{read_http_request, write_http_response};

#[test]
fn test_auth01_rejects_spoofed_kill_and_p2p_stanzas_and_checks_edit_remove_author() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("auth01.db");
    let session = SessionState {
        router_url: "https://router.test/".to_string(),
        rest_url: "https://rest.test/".to_string(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        user_display_name: "Я".to_string(),
        token: "own-tok-123".to_string(),
        remember_me: true,
        session_id: "s-1".to_string(),
        xmpp_url: "wss://xmpp.test/ws".to_string(),
        xmpp_password: "pw".to_string(),
        xmpp_domain: "xmpp.test".to_string(),
        agent_type: 1,
        ..SessionState::default()
    };
    let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
    let cfg = XmppConfig::from_session(&session).unwrap();
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();

    // 1. Spoofed kill/* and need_logout from another user must be ignored.
    for spoofed_xml in [
        r#"<message from="mallory@xmpp.test/res" type="chat"><buhphone xmlns="jabber:client" type="kill" subtype="session"/></message>"#,
        r#"<message from="mallory@xmpp.test" type="chat"><buhphone xmlns="jabber:client" type="kill" subtype="need_logout"/></message>"#,
        r#"<message from="mallory@xmpp.test" type="chat"><buhphone xmlns="jabber:client" type="p2pchat" subtype="need_logout"/></message>"#,
        r#"<message from="mallory@xmpp.test" type="chat"><buhphone xmlns="jabber:client" type="kill" sub_type="token"><token/></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test" type="chat"><buhphone xmlns="jabber:client" type="kill" sub_type="token"><token>own-tok-123</token></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(spoofed_xml)[0] else {
            panic!("expected message stanza");
        };
        let should_stop = crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
        assert!(!should_stop, "spoofed kill stanza must not stop session: {spoofed_xml}");
    }
    assert!(ev_rx.try_recv().is_err(), "spoofed kill stanzas must emit no events");
    assert!(svc.load_saved_session().unwrap().is_some(), "session must remain intact");

    // 2. Spoofed P2P replica from mallory claiming author_id=alice must be ignored.
    let spoofed_replica = r#"<message from="mallory@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="s-spoof"><body>Fake Alice</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000000000"><uid>m-fake</uid><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(spoofed_replica)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(ev_rx.try_recv().is_err());
    assert!(svc.load_cached_messages("p2p:alice").unwrap().is_empty());

    // 3. Legitimate messages in p2p:alice (one from alice, one outgoing from me-1).
    let legit_alice = r#"<message from="alice@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="s-legit"><body>Hello from Alice</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000001000"><uid>m-alice</uid><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(legit_alice)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));

    let legit_me = r#"<message from="me-1@xmpp.test/other" to="alice@xmpp.test" type="chat" id="s-me"><body>My message</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000002000"><uid>m-me</uid><author_id>me-1</author_id><recepient_id>alice</recepient_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(legit_me)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));

    // 4. Spoofed edit/remove from mallory claiming author_id=alice, AND alice trying to edit/remove me-1's message.
    for bad_mut in [
        r#"<message from="mallory@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="e1"><body>Hacked</body><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_edit"><message_id>m-alice</message_id><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="r1"><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_remove"><message_id>m-alice</message_id><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="alice@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="e2"><body>Alice hijacks me</body><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_edit"><message_id>m-me</message_id><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="alice@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="r2"><buhphone xmlns="jabber:client" type="p2pchat" subtype="replica_remove"><message_id>m-me</message_id><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(bad_mut)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(ev_rx.try_recv().is_err(), "spoofed edits/removes must emit no events");

    let msgs = svc.load_cached_messages("p2p:alice").unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].id, "m-alice");
    assert_eq!(msgs[0].text, "Hello from Alice");
    assert!(!msgs[0].is_deleted());
    assert_eq!(msgs[1].id, "m-me");
    assert_eq!(msgs[1].text, "My message");
    assert!(!msgs[1].is_deleted());
}

#[test]
fn test_auth02_rest_and_transfer_block_307_redirect_to_trap_server() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let trap_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let trap_addr = trap_listener.local_addr().unwrap();
        let trap_hits = Arc::new(AtomicUsize::new(0));
        let trap_hits_srv = trap_hits.clone();
        let trap_server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = trap_listener.accept().await else {
                    break;
                };
                trap_hits_srv.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_request(&mut sock).await;
                write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
            }
        });

        let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let api_base = format!("http://{api_addr}/");
        let trap_url = format!("http://{trap_addr}/steal");
        let trap_url_srv = trap_url.clone();

        let api_server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = api_listener.accept().await else {
                    break;
                };
                let _ = read_http_request(&mut sock).await;
                let resp = format!(
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: {trap_url_srv}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let api = ConnectApiClient::new().unwrap();

        // 1. POST v1/auth/login/ receiving 307 must NOT follow redirect to trap.
        let login_res = api.login(&api_base, "user@example.com", &md5_hex("pw")).await;
        assert!(matches!(login_res, Err(ConnectError::ServerError { status: 307, .. })));

        // 2. DELETE v1/auth/login/ receiving 307 must NOT follow redirect to trap.
        let del_res = api
            .delete_active_session(&api_base, "live-tok", Some("other-tok"))
            .await;
        assert!(matches!(del_res, Err(ConnectError::ServerError { status: 307, .. })));

        // 3. POST upload receiving 307 must NOT follow redirect to trap.
        let up_res = api
            .upload_file(
                &api_base,
                "live-tok",
                "binary",
                "colleague",
                "m-1",
                "u-2",
                None,
                &md5_hex("data"),
                "a.txt",
                None,
                bytes::Bytes::from_static(b"data"),
            )
            .await;
        assert!(matches!(up_res, Err(ConnectError::ServerError { status: 307, .. })));

        // 4. GET transfer_http receiving cross-origin 307 must NOT follow redirect to trap.
        let dl_url = format!("{api_base}dl/file.bin");
        let dl_res = api
            .download_by_url(&api_base, &api_base, "live-tok", &dl_url)
            .await;
        assert!(dl_res.is_err(), "cross-origin 307 download redirect must be blocked");

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            trap_hits.load(Ordering::SeqCst),
            0,
            "trap server must receive 0 requests on 307 redirects"
        );

        api_server.abort();
        trap_server.abort();
    });
}

#[test]
fn test_auth03_strict_base_fs_and_xmpp_url_validation() {
    // normalize_base_url rejects http:// for non-loopback, userinfo, query, fragment
    for bad in [
        "http://example.com",
        "http://example.com/api/",
        "https://user:pass@example.com/",
        "https://example.com/?q=1",
        "https://example.com/#frag",
        "ftp://example.com/",
    ] {
        assert!(
            normalize_base_url(bad).is_err(),
            "normalize_base_url must reject {bad:?}"
        );
    }
    assert_eq!(
        normalize_base_url("http://127.0.0.1:8080").unwrap(),
        "http://127.0.0.1:8080/"
    );
    assert_eq!(
        normalize_base_url("http://localhost:9000/").unwrap(),
        "http://localhost:9000/"
    );
    assert_eq!(
        normalize_base_url("https://router.1c-connect.com").unwrap(),
        "https://router.1c-connect.com/"
    );

    // fs_base_url rejects secure=false on remote host, ws protocol, userinfo/query in host
    for bad_ep in [
        EndpointResponse {
            host: Some("fs.example.com".to_string()),
            protocol: Some("http".to_string()),
            secure: false,
            ..Default::default()
        },
        EndpointResponse {
            host: Some("fs.example.com".to_string()),
            protocol: Some("ws".to_string()),
            secure: true,
            ..Default::default()
        },
        EndpointResponse {
            host: Some("a@evil.com".to_string()),
            protocol: Some("http".to_string()),
            secure: true,
            ..Default::default()
        },
        EndpointResponse {
            host: Some("fs.example.com".to_string()),
            url: Some("/dl?x=1".to_string()),
            protocol: Some("http".to_string()),
            secure: true,
            ..Default::default()
        },
    ] {
        let servers = ServersResponse {
            fs: vec![bad_ep],
            ..Default::default()
        };
        assert_eq!(fs_base_url(&servers), None);
    }

    // xmpp_ws_url rejects secure=false on external host and malformed host
    for bad_ep in [
        EndpointResponse {
            host: Some("xmpp.example.com".to_string()),
            protocol: Some("ws".to_string()),
            secure: false,
            ..Default::default()
        },
        EndpointResponse {
            host: Some("a@evil.com".to_string()),
            protocol: Some("ws".to_string()),
            secure: true,
            ..Default::default()
        },
        EndpointResponse {
            host: Some("xmpp.example.com".to_string()),
            url: Some("/ws#frag".to_string()),
            protocol: Some("ws".to_string()),
            secure: true,
            ..Default::default()
        },
    ] {
        let servers = ServersResponse {
            xmpp: Some(XmppServerResponse {
                endpoints: vec![bad_ep],
                password: String::new(),
            }),
            ..Default::default()
        };
        assert_eq!(xmpp_ws_url(&servers), None);
    }

    // Direct WebSocket connect URL validation
    assert!(crate::api::normalize_ws_connect_url("ws://xmpp.example.com/ws").is_err());
    assert!(crate::api::normalize_ws_connect_url("wss://u:p@xmpp.example.com/ws").is_err());
    assert!(crate::api::normalize_ws_connect_url("wss://xmpp.example.com/ws?a=1").is_err());
    assert_eq!(
        crate::api::normalize_ws_connect_url("http://127.0.0.1:5280/ws").unwrap(),
        "ws://127.0.0.1:5280/ws"
    );
    assert_eq!(
        crate::api::normalize_ws_connect_url("https://xmpp.example.com/ws").unwrap(),
        "wss://xmpp.example.com/ws"
    );
}

#[test]
fn test_auth04_digest_md5_rejects_bad_rspauth_and_first_challenge_without_nonce() {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    // Unit checks
    let only_rspauth = B64.encode(b"rspauth=ea40f60335c427b5527b84dbabcdfffd");
    assert!(build_digest_md5_first_response("u", "p", "d", &only_rspauth, "cn").is_err());

    let ch1 = B64.encode(br#"realm="d",nonce="n1",qop="auth",charset=utf-8,algorithm=md5-sess"#);
    let (_resp, pending) = build_digest_md5_first_response("u", "p", "d", &ch1, "cn").unwrap();
    assert!(verify_digest_md5_rspauth("", &pending).is_err());
    assert!(verify_digest_md5_rspauth(&B64.encode(b"rspauth=deadbeef"), &pending).is_err());
    assert!(
        verify_digest_md5_rspauth(&B64.encode(format!("rspauth={}", pending.expected_rspauth())), &pending)
            .is_ok()
    );

    // Live WebSocket tests: (A) wrong rspauth in 2nd challenge, (B) first challenge missing nonce
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        async fn run_bad_sasl_case(send_first_without_nonce: bool) -> RealtimeEvent {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let srv = tokio::spawn(async move {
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

                let _ = ws.next().await; // <open>
                ws.send(WsMessage::Text(
                    r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="s1"/><stream:features><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#.into(),
                ))
                .await
                .unwrap();
                let _ = ws.next().await; // <auth>

                if send_first_without_nonce {
                    let bad_ch = B64.encode(b"rspauth=00112233445566778899aabbccddeeff");
                    let _ = ws
                        .send(WsMessage::Text(
                            format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{bad_ch}</challenge>"#).into(),
                        ))
                        .await;
                } else {
                    let ch = B64.encode(br#"realm="xmpp.test",nonce="n1",qop="auth",charset=utf-8,algorithm=md5-sess"#);
                    let _ = ws
                        .send(WsMessage::Text(
                            format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{ch}</challenge>"#).into(),
                        ))
                        .await;
                    let _ = ws.next().await; // client <response>
                    let wrong_rsp = B64.encode(b"rspauth=00000000000000000000000000000000");
                    let _ = ws
                        .send(WsMessage::Text(
                            format!(r#"<challenge xmlns="urn:ietf:params:xml:ns:xmpp-sasl">{wrong_rsp}</challenge>"#).into(),
                        ))
                        .await;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            });

            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("sasl_bad.db");
            let session = SessionState {
                agent_id: "me-1".to_string(),
                session_id: "s-1".to_string(),
                xmpp_url: format!("ws://{addr}/ws"),
                xmpp_password: "pw".to_string(),
                xmpp_domain: "xmpp.test".to_string(),
                ..SessionState::default()
            };
            let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
            let cfg = XmppConfig::from_session(&session).unwrap();
            let timings = XmppTimings {
                handshake_timeout: Duration::from_secs(3),
                ping_interval: Duration::from_secs(30),
                ping_timeout: Duration::from_secs(3),
                backoff_secs: vec![1],
            };
            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
            svc.start_realtime_with_config_on(&tokio::runtime::Handle::current(), cfg, timings, ev_tx);
            let ev = tokio::time::timeout(Duration::from_secs(3), ev_rx.recv())
                .await
                .unwrap()
                .unwrap();
            svc.stop_realtime();
            srv.abort();
            ev
        }

        let ev_wrong_rspauth = run_bad_sasl_case(false).await;
        assert!(
            matches!(
                ev_wrong_rspauth,
                RealtimeEvent::SessionClosed {
                    reason: SessionCloseReason::AuthFailed(_)
                }
            ),
            "wrong rspauth must fail with AuthFailed, got {ev_wrong_rspauth:?}"
        );

        let ev_no_nonce = run_bad_sasl_case(true).await;
        assert!(
            matches!(
                ev_no_nonce,
                RealtimeEvent::SessionClosed {
                    reason: SessionCloseReason::AuthFailed(_)
                }
            ),
            "first challenge without nonce must fail with AuthFailed, got {ev_no_nonce:?}"
        );
    });
}

#[test]
fn test_auth05_cache_cleared_on_account_switch_need_logout_and_keyring_error() {
    use tokio::net::TcpListener;

    struct FailingDeleteSecretStore {
        inner: MemorySecretStore,
    }
    impl SecretStore for FailingDeleteSecretStore {
        fn get_session_secrets(&self, account: &str) -> Result<Option<SessionSecrets>, ConnectError> {
            self.inner.get_session_secrets(account)
        }
        fn set_session_secrets(&self, account: &str, secrets: &SessionSecrets) -> Result<(), ConnectError> {
            self.inner.set_session_secrets(account, secrets)
        }
        fn delete_session_secrets(&self, _account: &str) -> Result<(), ConnectError> {
            Err(ConnectError::Storage("simulated keyring delete failure".to_string()))
        }
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                if first.starts_with("POST /v1/connect/") {
                    let b = format!(r#"{{"rest":"{base_srv}","rda":"{base_srv}"}}"#);
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/login/") {
                    let b = r#"{"agent_id":"agent_b","token":"tok-b"}"#;
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/session/") {
                    let b = r#"{"session_id":"s-b","servers":{"fs":[]},"user":{"agent":{"id":"agent_b","login":"b@example.com","name":"Б"}}}"#;
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/logout/") {
                    write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("auth05_switch.db");

        // Seed agent_a session + chats + messages + tickets
        let session_a = SessionState {
            router_url: base.clone(),
            rest_url: base.clone(),
            login: "a@example.com".to_string(),
            agent_id: "agent_a".to_string(),
            token: "tok-a".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session_a);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            let chat_key = store.ensure_p2p_chat_exists("peer-a", "Peer A").unwrap();
            store
                .upsert_messages(&[ChatMessage {
                    id: "m-a1".to_string(),
                    chat_key,
                    author_id: "peer-a".to_string(),
                    author_name: "Peer A".to_string(),
                    author_avatar_url: None,
                    text: "Private message for agent_a".to_string(),
                    raw_message: None,
                    time: "2026-12-30T10:00:00Z".to_string(),
                    read_time: None,
                    state: "delivered".to_string(),
                    msg_type: 1,
                    is_outgoing: false,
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
                }])
                .unwrap();
            store
                .upsert_tickets(&[TicketSummary {
                    id: "tk-a1".to_string(),
                    number: "101".to_string(),
                    summary: "Agent A ticket".to_string(),
                    ..Default::default()
                }])
                .unwrap();
        }
        assert_eq!(svc.load_cached_chats().unwrap().len(), 1);
        assert_eq!(svc.load_cached_messages("p2p:peer-a").unwrap().len(), 1);
        assert_eq!(svc.load_cached_tickets().unwrap().len(), 1);

        // 1. After clear_local_session_only() + login as agent_b, all agent_a cache tables must be empty.
        svc.clear_local_session_only().unwrap();
        let sess_b = svc.login(&base, "b@example.com", "pass", true).await.unwrap();
        assert_eq!(sess_b.agent_id, "agent_b");
        assert!(svc.load_cached_chats().unwrap().is_empty());
        assert!(svc.load_cached_messages("p2p:peer-a").unwrap().is_empty());
        assert!(svc.load_cached_tickets().unwrap().is_empty());

        // 2. Trusted NeedLogout stanza via XMPP clears SQLite cache as well as session.
        {
            let store = LocalStore::open(&db_path).unwrap();
            store.ensure_p2p_chat_exists("peer-b", "Peer B").unwrap();
        }
        assert_eq!(svc.load_cached_chats().unwrap().len(), 1);
        let cfg_b = XmppConfig {
            url: "wss://xmpp.test/ws".to_string(),
            domain: "xmpp.test".to_string(),
            username: "agent_b".to_string(),
            password: "pw".to_string(),
            resource: "r1".to_string(),
            session_id: "s-b".to_string(),
            agent_id: "agent_b".to_string(),
            agent_type: 1,
            partner_id: None,
            organization_id: None,
            app_version: APP_VERSION.to_string(),
        };
        let (ev_tx, _ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let XmppStanza::Message(kill_msg) = &parse_stanza_frame(
            r#"<message from="xmpp.test" type="chat"><buhphone xmlns="jabber:client" type="kill" subtype="session"/></message>"#,
        )[0] else {
            panic!("expected message");
        };
        assert!(crate::xmpp::dispatch::dispatch_message(&cfg_b, &svc, &ev_tx, kill_msg));
        assert!(svc.load_saved_session().unwrap().is_none());
        assert!(svc.load_cached_chats().unwrap().is_empty());

        // 3. Failing SecretStore::delete_session_secrets must STILL clear SQLite during logout().
        let db_path2 = dir.path().join("auth05_keyring_err.db");
        let failing_secrets = Arc::new(FailingDeleteSecretStore {
            inner: MemorySecretStore::new(),
        });
        let svc2 = ConnectService::open_with_secret_store(&db_path2, failing_secrets).unwrap();
        svc2.login(&base, "b@example.com", "pass", true).await.unwrap();
        {
            let store = LocalStore::open(&db_path2).unwrap();
            store.ensure_p2p_chat_exists("peer-k", "Peer K").unwrap();
        }
        assert!(svc2.logout().await.is_err(), "keyring error should still be reported");
        let raw_store = LocalStore::open(&db_path2).unwrap();
        assert!(raw_store.load_session().unwrap().is_none(), "SQLite session must be cleared despite keyring error");
        assert!(raw_store.load_chats().unwrap().is_empty(), "SQLite cache must be cleared despite keyring error");

        server.abort();
    });
}

#[test]
fn test_auth06_resolve_download_url_ssrf_and_ticket_file_id_traversal() {
    let fs_pub = "https://fs.1c-connect.com/";
    let rest_pub = "https://api.1c-connect.com/";

    for bad_url in [
        "http://127.0.0.1/secret",
        "http://169.254.169.254/latest/meta-data/",
        "https://169.254.169.254/latest/meta-data/",
        "https://10.0.0.5/internal.bin",
        "https://192.168.1.10/router.bin",
        "https://172.16.0.1/corp.bin",
        "https://[::1]/local.bin",
        "https://localhost/local.bin",
        "http://cdn.example.com/file.png",
        "https://user:pass@fs.1c-connect.com/file.png",
    ] {
        let res = ConnectApiClient::resolve_download_url(fs_pub, rest_pub, bad_url);
        assert!(
            matches!(res, Err(ConnectError::InvalidServerUrl(_))),
            "expected InvalidServerUrl for {bad_url:?}, got {res:?}"
        );
    }

    let (same_url, attach_auth) =
        ConnectApiClient::resolve_download_url(fs_pub, rest_pub, "https://fs.1c-connect.com/dl/1")
            .unwrap();
    assert_eq!(same_url, "https://fs.1c-connect.com/dl/1");
    assert!(attach_auth);

    let (ext_url, attach_ext) =
        ConnectApiClient::resolve_download_url(fs_pub, rest_pub, "https://cdn.example.com/a.png")
            .unwrap();
    assert_eq!(ext_url, "https://cdn.example.com/a.png");
    assert!(!attach_ext);

    // Loopback server allows loopback download, but still blocks link-local/RFC1918.
    assert!(
        ConnectApiClient::resolve_download_url(
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080/f.bin"
        )
        .is_ok()
    );
    assert!(
        ConnectApiClient::resolve_download_url(
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080/",
            "http://169.254.169.254/latest"
        )
        .is_err()
    );

    // download_ticket_file_* must reject empty, ., .., /, \, ?, #
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let api = ConnectApiClient::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out.bin");
        for bad_id in ["", "   ", ".", "..", "a/b", "a\\b", "a?b", "a#b", "../etc"] {
            let err1 = api
                .download_ticket_file_with_progress(fs_pub, "tok", bad_id, None, None)
                .await
                .unwrap_err();
            assert!(
                matches!(err1, ConnectError::InvalidServerUrl(_)),
                "download_ticket_file_with_progress({bad_id:?}) got {err1:?}"
            );
            let err2 = api
                .download_ticket_file_to_file(fs_pub, "tok", bad_id, &dest, None, None)
                .await
                .unwrap_err();
            assert!(
                matches!(err2, ConnectError::InvalidServerUrl(_)),
                "download_ticket_file_to_file({bad_id:?}) got {err2:?}"
            );
        }
    });
}

#[test]
fn test_auth07_redacts_realtime_event_token_sanitize_log_detail_and_auth_server_error() {
    use tokio::net::TcpListener;

    // 1. RealtimeEvent::SessionTokenKilled Debug redaction
    let ev = RealtimeEvent::SessionTokenKilled {
        token: "SUPER_SECRET_TOKEN_XYZ".to_string(),
    };
    let dbg = format!("{ev:?}");
    assert!(dbg.contains("<redacted>"));
    assert!(!dbg.contains("SUPER_SECRET_TOKEN_XYZ"));

    // 2. sanitize_log_detail across multi-& query params and punctuation-wrapped Bearer
    let cleaned = sanitize_log_detail(
        "https://h/p?a=1&token=SECRET&password=PW2 (Bearer TOK2) \"bearer TOK3\"",
    );
    assert!(!cleaned.contains("SECRET"), "leaked SECRET: {cleaned}");
    assert!(!cleaned.contains("PW2"), "leaked PW2: {cleaned}");
    assert!(!cleaned.contains("TOK2"), "leaked TOK2: {cleaned}");
    assert!(!cleaned.contains("TOK3"), "leaked TOK3: {cleaned}");
    assert!(cleaned.contains("a=1"));

    // 3. Auth endpoint ServerError.body redaction
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let _ = read_http_request(&mut sock).await;
                write_http_response(
                    &mut sock,
                    "500 Internal Server Error",
                    "application/json",
                    br#"{"echo":"SENSITIVE_AUTH_ECHO_999"}"#,
                )
                .await;
            }
        });
        let api = ConnectApiClient::new().unwrap();
        let err = api.login(&base, "u@example.com", &md5_hex("pw")).await.unwrap_err();
        match err {
            ConnectError::ServerError { status, body } => {
                assert_eq!(status, 500);
                assert!(!body.contains("SENSITIVE_AUTH_ECHO_999"));
            }
            other => panic!("expected ServerError, got {other:?}"),
        }
        srv.abort();
    });
}

#[test]
fn test_auth08_xml_escape_strips_invalid_xml10_control_chars() {
    let payload = "\0\x07\x0b\x0c\x1b\u{FFFE}\u{FFFF}Hello\t\n\rWorld & <tag>";
    let xml = crate::xmpp::encode_replica_p2p(
        "peer@xmpp.test",
        "me@xmpp.test/res",
        "st-1",
        "m-1",
        "me",
        "peer",
        payload,
        1_730_000_000_000,
    );
    let doc = roxmltree::Document::parse(&xml)
        .expect("encoded stanza with stripped XML 1.0 illegal chars must parse cleanly");
    let body = doc
        .descendants()
        .find(|n| n.has_tag_name("body"))
        .and_then(|n| n.text())
        .unwrap_or("");
    // Per XML 1.0 §2.11, parsers normalize standalone CR (\r) to LF (\n).
    assert_eq!(body, "Hello\t\n\nWorld & <tag>");
    assert!(xml.contains('\r'), "valid XML 1.0 CR must be preserved by xml_escape");
}

#[test]
fn test_io01_io02_audio_allowlist_and_expanded_dangerous_extensions() {
    let make_msg = |file_name: Option<&str>, audio_duration: Option<i32>| ChatMessage {
        id: "m-1".to_string(),
        chat_key: "p2p:u-1".to_string(),
        author_id: "u-1".to_string(),
        author_name: "U".to_string(),
        author_avatar_url: None,
        text: String::new(),
        raw_message: None,
        time: "2026-12-30T10:00:00Z".to_string(),
        read_time: None,
        state: "delivered".to_string(),
        msg_type: 70,
        is_outgoing: false,
        file_id: Some("f-1".to_string()),
        file_name: file_name.map(str::to_string),
        file_url: None,
        file_size: Some(128),
        local_path: None,
        is_edited: false,
        is_pinned: false,
        reply_to_id: None,
        reply_preview: None,
        forward_from: None,
        reactions: Vec::new(),
        preview_url: None,
        audio_duration,
    };

    // Non-audio extensions with audio_duration must NOT be treated as audio (IO-01).
    for non_audio in [
        "voice.rdp",
        "voice.xll",
        "voice.sct",
        "voice.docm",
        "voice.appinstaller",
        "voice.html",
        "voice.pdf",
        "voice.webm",
        "voice_no_ext",
    ] {
        assert!(
            !make_msg(Some(non_audio), Some(5)).is_audio_attachment(),
            "{non_audio} must not be treated as audio"
        );
    }

    // Strict allowlist audio extensions ARE treated as audio.
    for ok_audio in [
        "v.ogg", "v.opus", "v.mp3", "v.wav", "v.m4a", "v.aac", "v.oga", "v.flac",
    ] {
        assert!(
            make_msg(Some(ok_audio), None).is_audio_attachment(),
            "{ok_audio} should be treated as audio"
        );
    }
    assert!(make_msg(None, Some(5)).is_audio_attachment());

    // Expanded dangerous extensions (IO-02 + FFI-03), including trailing dots/spaces and BiDi RLO.
    let all_new_dangerous = [
        "xll", "wll", "sct", "wsc", "ws", "appinstaller", "msu", "rdp", "docm", "xlsm", "pptm",
        "dotm", "xltm", "potm", "xlam", "ppam", "ppsm", "iqy", "slk", "vb", "ps1xml", "cdxml",
        "msh", "msh1", "msh2", "mshxml", "msh1xml", "msh2xml", "shs", "shb", "job", "website",
        "mof", "one", "mht", "mhtml", "xbap", "epf", "erf",
    ];
    for ext in all_new_dangerous {
        let plain = format!("file.{ext}");
        let trailing = format!("file.{ext}. . ");
        let bidi = format!("file.\u{202E}{ext}");
        assert!(
            is_dangerous_extension(Path::new(&plain)),
            "expected {plain} to be dangerous"
        );
        assert!(
            is_dangerous_extension(Path::new(&trailing)),
            "expected {trailing} to be dangerous"
        );
        assert!(
            is_dangerous_extension(Path::new(&bidi)),
            "expected {bidi:?} to be dangerous"
        );
    }
}

#[test]
fn test_io03_expected_ticket_file_path_preserves_extension_and_bounds_reserved() {
    let base = Path::new("dl");

    let disguised = TicketFile {
        id: "f-1".to_string(),
        ticket_id: "tk-1".to_string(),
        name: format!("{}.xll.pdf", "a".repeat(116)),
        ..Default::default()
    };
    let p1 = expected_ticket_file_path(base, &disguised);
    let n1 = p1.file_name().unwrap().to_str().unwrap();
    assert!(n1.ends_with(".pdf"), "must preserve final .pdf extension, got {n1}");
    assert!(!n1.ends_with(".xll"), "must not truncate into .xll, got {n1}");
    assert!(n1.chars().count() <= 120, "length {} > 120", n1.chars().count());
    assert!(!n1.ends_with(' ') && !n1.ends_with('.'));

    let reserved_long = TicketFile {
        id: "f-2".to_string(),
        ticket_id: "tk-1".to_string(),
        name: format!("CON.{}.pdf", "a".repeat(300)),
        ..Default::default()
    };
    let p2 = expected_ticket_file_path(base, &reserved_long);
    let n2 = p2.file_name().unwrap().to_str().unwrap();
    assert!(n2.starts_with("_CON."), "reserved stem must be prefixed, got {n2}");
    assert!(n2.ends_with(".pdf"), "reserved long name must preserve .pdf, got {n2}");
    assert!(n2.chars().count() <= 120, "reserved branch length {} > 120", n2.chars().count());
    assert!(!n2.ends_with(' ') && !n2.ends_with('.'));

    let trailing_at_boundary = TicketFile {
        id: "f-3".to_string(),
        ticket_id: "tk-1".to_string(),
        name: format!("{} . .pdf", "b".repeat(114)),
        ..Default::default()
    };
    let p3 = expected_ticket_file_path(base, &trailing_at_boundary);
    let n3 = p3.file_name().unwrap().to_str().unwrap();
    assert!(n3.ends_with(".pdf"));
    assert!(!n3.contains(" .pdf") && !n3.contains("..pdf"), "got {n3}");
}

#[test]
fn test_io07_clear_session_and_cache_wipes_raw_db_and_wal_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("io07_wipe.db");
    let marker = "IO07_CONFIDENTIAL_MARKER_9F8E7D6C5B4A3210";

    let mut store = LocalStore::open(&db_path).unwrap();
    let chat_key = store.ensure_p2p_chat_exists("u-secret", "Secret Peer").unwrap();
    store
        .upsert_messages(&[ChatMessage {
            id: "m-sec".to_string(),
            chat_key,
            author_id: "u-secret".to_string(),
            author_name: "Secret Peer".to_string(),
            author_avatar_url: None,
            text: format!("Top secret message: {marker}"),
            raw_message: None,
            time: "2026-12-30T11:00:00Z".to_string(),
            read_time: None,
            state: "delivered".to_string(),
            msg_type: 1,
            is_outgoing: false,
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
        }])
        .unwrap();
    store
        .upsert_tickets(&[TicketSummary {
            id: "tk-sec".to_string(),
            number: "777".to_string(),
            summary: format!("Ticket {marker}"),
            ..Default::default()
        }])
        .unwrap();

    let needle = marker.as_bytes();
    let wal_path = dir.path().join("io07_wipe.db-wal");
    let before_db = std::fs::read(&db_path).unwrap();
    let before_wal = std::fs::read(&wal_path).unwrap_or_default();
    assert!(
        before_db.windows(needle.len()).any(|w| w == needle)
            || before_wal.windows(needle.len()).any(|w| w == needle),
        "marker should exist on disk before clearing"
    );

    store.clear_session_and_cache().unwrap();
    drop(store);

    let after_db = std::fs::read(&db_path).unwrap();
    let after_wal = std::fs::read(&wal_path).unwrap_or_default();
    assert!(
        !after_db.windows(needle.len()).any(|w| w == needle),
        "marker must not linger in raw .db bytes after clear_session_and_cache"
    );
    assert!(
        !after_wal.windows(needle.len()).any(|w| w == needle),
        "marker must not linger in raw .db-wal bytes after clear_session_and_cache"
    );
}

#[cfg(windows)]
#[test]
fn test_ffi03_downloaded_file_gets_zone_identifier_motw_on_windows() {
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let _ = read_http_request(&mut sock).await;
                write_http_response(
                    &mut sock,
                    "200 OK",
                    "application/octet-stream",
                    b"downloaded-attachment-bytes",
                )
                .await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("report.docx");
        let api = ConnectApiClient::new().unwrap();
        let written = api
            .download_by_url_to_file(
                &base,
                &base,
                "tok",
                &format!("{base}dl/report.docx"),
                &dest,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(written, 27);

        let mut ads = dest.as_os_str().to_os_string();
        ads.push(":Zone.Identifier");
        let ads_content = std::fs::read_to_string(std::path::PathBuf::from(ads))
            .expect("Zone.Identifier ADS must exist on NTFS after download");
        assert!(ads_content.contains("[ZoneTransfer]"));
        assert!(ads_content.contains("ZoneId=3"));

        srv.abort();
    });
}

#[test]
fn test_ffi05_default_data_dir_owner_only_dacl_and_private_import_snapshots() {
    #[cfg(windows)]
    {
        let known = crate::windows_local_appdata_known_folder()
            .expect("SHGetKnownFolderPath(FOLDERID_LocalAppData) must succeed on Windows");
        assert!(known.is_absolute(), "known folder must be absolute: {known:?}");
        assert!(known.exists(), "LocalAppData folder must exist: {known:?}");
        assert_ne!(known, Path::new("."));

        // Apply protected DACL (current user + SYSTEM + Administrators) and verify
        // SE_DACL_PROTECTED with zero Users/Authenticated Users/Everyone ACEs.
        let dacl_dir = tempfile::tempdir().unwrap();
        apply_owner_only_dacl(dacl_dir.path()).expect("apply_owner_only_dacl must succeed");

        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree};
        use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows_sys::Win32::Security::{
            AclSizeInformation, CreateWellKnownSid, EqualSid, GetAce, GetAclInformation,
            GetSecurityDescriptorControl, GetTokenInformation, TokenUser,
            WinAuthenticatedUserSid, WinBuiltinAdministratorsSid, WinBuiltinUsersSid,
            WinLocalSystemSid, WinWorldSid, ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION,
            DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
            SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut wide: Vec<u16> = dacl_dir.path().as_os_str().encode_wide().collect();
        wide.push(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let rc = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(rc, ERROR_SUCCESS);
        assert!(!dacl.is_null());
        let mut control: u16 = 0;
        let mut rev: u32 = 0;
        assert_ne!(unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) }, 0);
        assert_ne!(
            control & SE_DACL_PROTECTED,
            0,
            "DACL must have SE_DACL_PROTECTED set"
        );
        let mut acl_info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        assert_ne!(
            unsafe {
                GetAclInformation(
                    dacl,
                    (&mut acl_info as *mut ACL_SIZE_INFORMATION).cast(),
                    std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                )
            },
            0
        );
        assert!(
            (2..=3).contains(&acl_info.AceCount),
            "protected DACL must contain only current user + SYSTEM + Administrators (2..=3 ACEs), got {}",
            acl_info.AceCount
        );

        // Query current user SID + well-known SIDs to verify exact trustee allowlist.
        let mut token: HANDLE = std::ptr::null_mut();
        assert_ne!(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }, 0);
        let mut needed = 0u32;
        unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
        let mut user_buf = crate::alloc_token_user_buf(needed as usize);
        let mut ret = 0u32;
        assert_ne!(
            unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    user_buf.as_mut_ptr().cast(),
                    std::mem::size_of_val(user_buf.as_slice()) as u32,
                    &mut ret,
                )
            },
            0
        );
        let user_sid = unsafe { (*(user_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };

        let make_wk = |wk| {
            let mut buf = [0u64; 10];
            let mut len = SECURITY_MAX_SID_SIZE;
            assert_ne!(
                unsafe { CreateWellKnownSid(wk, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) },
                0
            );
            buf
        };
        let mut sys_sid = make_wk(WinLocalSystemSid);
        let mut adm_sid = make_wk(WinBuiltinAdministratorsSid);
        let mut users_sid = make_wk(WinBuiltinUsersSid);
        let mut auth_sid = make_wk(WinAuthenticatedUserSid);
        let mut world_sid = make_wk(WinWorldSid);

        let (mut has_user, mut has_sys, mut has_adm) = (false, false, false);
        for idx in 0..acl_info.AceCount {
            let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            assert_ne!(unsafe { GetAce(dacl, idx, &mut ace_ptr) }, 0);
            let ace = unsafe { &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>()) };
            let sid_ptr = (&ace.SidStart as *const u32).cast_mut().cast();
            assert_eq!(unsafe { EqualSid(sid_ptr, users_sid.as_mut_ptr().cast()) }, 0, "Users SID must be stripped");
            assert_eq!(unsafe { EqualSid(sid_ptr, auth_sid.as_mut_ptr().cast()) }, 0, "Authenticated Users SID must be stripped");
            assert_eq!(unsafe { EqualSid(sid_ptr, world_sid.as_mut_ptr().cast()) }, 0, "Everyone SID must be stripped");
            if unsafe { EqualSid(sid_ptr, user_sid) } != 0 {
                has_user = true;
            }
            if unsafe { EqualSid(sid_ptr, sys_sid.as_mut_ptr().cast()) } != 0 {
                has_sys = true;
            }
            if unsafe { EqualSid(sid_ptr, adm_sid.as_mut_ptr().cast()) } != 0 {
                has_adm = true;
            }
        }
        assert!(has_user && has_sys && has_adm, "expected user={has_user}, SYSTEM={has_sys}, Admins={has_adm}");
        unsafe {
            CloseHandle(token);
            LocalFree(sd);
        }
    }

    // Verify orphaned import snapshot inside data_dir/import_snapshots is cleaned on LocalStore::open.
    let data_dir = tempfile::tempdir().unwrap();
    let orphan_dir = data_dir.path().join("import_snapshots").join("snap-orphan-crash");
    std::fs::create_dir_all(&orphan_dir).unwrap();
    std::fs::write(orphan_dir.join("shared.settings"), b"stale-snapshot").unwrap();
    assert!(orphan_dir.exists());

    let db_path = data_dir.path().join("connect.db");
    let _store = LocalStore::open(&db_path).unwrap();
    assert!(
        !orphan_dir.exists(),
        "orphaned import snapshot must be removed during LocalStore initialization"
    );

    // Verify import_snapshots_dir() lives inside default_data_dir(), not %TEMP%.
    assert!(import_snapshots_dir().starts_with(default_data_dir()));
}

#[test]
fn test_ffi06_sqlite3mc_hardened_reads_valid_db_under_defensive_and_query_only() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hardened_shared.settings");
    write_encrypted_test_shared_settings(
        &db_path,
        "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
         CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
         INSERT INTO authData VALUES ('u-hard', 'hard@example.com', 'hard-tok', 0, 1);
         INSERT INTO prefsGlobalData VALUES ('https://api.example.com/', '');",
        false,
    )
    .unwrap();

    let detected = detect_original_connect_session_from_path(&db_path, None)
        .expect("reading valid shared.settings must succeed with defensive=1, trusted_schema=0, query_only=ON")
        .expect("expected session row");
    assert_eq!(detected.user_id, "u-hard");
    assert_eq!(detected.login, "hard@example.com");
    assert_eq!(detected.token, "hard-tok");
    assert_eq!(detected.api_url, "https://api.example.com/");
}

#[test]
fn test_ffi07_bundled_sqlite_version_at_least_3_50_2() {
    let ver_num = rusqlite::version_number();
    assert!(
        ver_num >= 3_050_002,
        "bundled SQLite version must be >= 3.50.2 (3050002), got {} ({})",
        rusqlite::version(),
        ver_num
    );
}

#[test]
fn test_r2_auth01_rejects_cross_chat_pin_reaction_read_and_missing_author_edits() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("r2_auth01.db");
    let session = SessionState {
        router_url: "https://router.test/".to_string(),
        rest_url: "https://rest.test/".to_string(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        user_display_name: "Я".to_string(),
        token: "own-tok-r2".to_string(),
        remember_me: true,
        session_id: "s-r2".to_string(),
        xmpp_url: "wss://xmpp.test/ws".to_string(),
        xmpp_password: "pw".to_string(),
        xmpp_domain: "xmpp.test".to_string(),
        agent_type: 1,
        ..SessionState::default()
    };
    let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
    let cfg = XmppConfig::from_session(&session).unwrap();
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();

    // Seed legitimate messages in p2p:alice, conf:secret, and line_rec:l-9:me-1.
    // Intentionally do NOT create p2p:mallory so find_chat_key_for_peer("mallory") returns None.
    for seed_xml in [
        r#"<message from="alice@xmpp.test/res" to="me-1@xmpp.test" type="chat" id="s1"><body>Alice P2P</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000001000"><uid>m-alice</uid><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="secret@conference.xmpp.test/alice" type="groupchat" id="s2"><body>Conf Secret</body><buhphone xmlns="jabber:client" type="replica" subtype="conference" timestamp="1730000002000"><uid>cm-secret</uid><author_id>alice</author_id><conference_id>secret</conference_id></buhphone></message>"#,
        r#"<message from="me-1-l-9@conference.xmpp.test/supp-1" type="groupchat" id="s3"><body>Line Secret</body><buhphone xmlns="jabber:client" type="replica" subtype="userchat" timestamp="1730000003000"><uid>lm-secret</uid><author_id>supp-1</author_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(seed_xml)[0] else {
            panic!("expected message stanza");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
        assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));
    }

    // 1. Cross-chat pin / reaction bypass attempts from mallory@xmpp.test must all be rejected:
    //    - empty chat_id on p2p
    //    - unknown or empty chat_type
    //    - p2p chat_id="mallory" (no local chat) with message_id from p2p:alice / conf:secret
    //    - nonexistent line room with message_id from line_rec:l-9:me-1
    for bad_pin_or_react in [
        r#"<message from="mallory@xmpp.test/res" type="chat" id="p1"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>mallory</agent_id><message_id>m-alice</message_id><type>p2p</type><chat_id></chat_id></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="p2"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>mallory</agent_id><message_id>m-alice</message_id><type>unknown_type</type><chat_id>mallory</chat_id></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="p3"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>mallory</agent_id><message_id>m-alice</message_id><type>p2p</type><chat_id>mallory</chat_id></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="p4"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>mallory</agent_id><message_id>cm-secret</message_id><type>p2p</type><chat_id>mallory</chat_id></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="r1"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>mallory</agent_id><message_id>m-alice</message_id><type>p2p</type><chat_id></chat_id><value>😈</value></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="r2"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>mallory</agent_id><message_id>cm-secret</message_id><type>custom</type><chat_id>secret</chat_id><value>😈</value></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="r3"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>mallory</agent_id><message_id>m-alice</message_id><type>p2p</type><chat_id>mallory</chat_id><value>😈</value></buhphone></message>"#,
        r#"<message from="mallory-fake@conference.xmpp.test/mallory" type="groupchat" id="r4"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>mallory</agent_id><message_id>lm-secret</message_id><type>line</type><chat_id>mallory-fake</chat_id><value>😈</value></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(bad_pin_or_react)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(
        ev_rx.try_recv().is_err(),
        "spoofed pin/reaction stanzas must emit no events"
    );

    // 2. Spoofed conference/read and read/service from mallory@xmpp.test must be rejected.
    for bad_read in [
        r#"<message from="mallory@xmpp.test/res" type="chat" id="rd1"><buhphone xmlns="jabber:client" type="conference" subtype="read" timestamp="1730000099000"><message_id>cm-secret</message_id><author_id>alice</author_id><receiver_id>me-1</receiver_id><conference_id>secret</conference_id><remaining_unread>0</remaining_unread></buhphone></message>"#,
        r#"<message from="other@conference.xmpp.test/mallory" type="groupchat" id="rd2"><buhphone xmlns="jabber:client" type="conference" subtype="read" timestamp="1730000099000"><message_id>cm-secret</message_id><author_id>alice</author_id><receiver_id>me-1</receiver_id><conference_id>secret</conference_id><remaining_unread>0</remaining_unread></buhphone></message>"#,
        r#"<message from="mallory@xmpp.test/res" type="chat" id="rd3"><buhphone xmlns="jabber:client" type="read" subtype="service" timestamp="1730000099000"><message_id>lm-secret</message_id><owner_user_id>me-1</owner_user_id><service_id>l-9</service_id><receiver_id>me-1</receiver_id><remaining_unread>0</remaining_unread></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(bad_read)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(
        ev_rx.try_recv().is_err(),
        "spoofed conference/line read receipts must emit no events"
    );

    // 3. Conference/line edit & remove from non-server JID with omitted author_id (and bare from) must be rejected.
    for bad_edit_rm in [
        r#"<message from="secret@conference.xmpp.test" type="groupchat" id="ce1"><body>Hijacked Conf</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-secret</message_id><conference_id>secret</conference_id></buhphone></message>"#,
        r#"<message from="me-1@xmpp.test" type="chat" id="ce2"><body>Hijacked Conf 2</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-secret</message_id><conference_id>secret</conference_id></buhphone></message>"#,
        r#"<message from="secret@conference.xmpp.test" type="groupchat" id="cr1"><buhphone xmlns="jabber:client" type="conference" subtype="replica_remove"><message_id>cm-secret</message_id><conference_id>secret</conference_id></buhphone></message>"#,
        r#"<message from="me-1-l-9@conference.xmpp.test" type="groupchat" id="le1"><body>Hijacked Line</body><buhphone xmlns="jabber:client" type="service" subtype="replica_edit"><message_id>lm-secret</message_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
        r#"<message from="me-1-l-9@conference.xmpp.test" type="groupchat" id="lr1"><buhphone xmlns="jabber:client" type="service" subtype="replica_remove"><message_id>lm-secret</message_id><user_id>me-1</user_id><service_id>l-9</service_id></buhphone></message>"#,
        r#"<message from="me-1@xmpp.test" type="chat" id="lr2"><buhphone xmlns="jabber:client" type="service" subtype="replica_remove"><message_id>lm-secret</message_id><user_id>me-1</user_id><service_id>l-9</service_id><author_id>me-1</author_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(bad_edit_rm)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(
        ev_rx.try_recv().is_err(),
        "conference/line edit/remove without matching non-empty author_id must emit no events"
    );

    // Verify all seeded messages and unread counts remain completely intact.
    let p2p_msgs = svc.load_cached_messages("p2p:alice").unwrap();
    assert_eq!(p2p_msgs.len(), 1);
    assert!(!p2p_msgs[0].is_pinned);
    assert!(p2p_msgs[0].reactions.is_empty());

    let conf_msgs = svc.load_cached_messages("conf:secret").unwrap();
    assert_eq!(conf_msgs.len(), 1);
    assert_eq!(conf_msgs[0].text, "Conf Secret");
    assert!(!conf_msgs[0].is_deleted());
    assert!(!conf_msgs[0].is_pinned);
    assert!(conf_msgs[0].reactions.is_empty());
    assert!(conf_msgs[0].read_time.is_none());

    let line_msgs = svc.load_cached_messages("line_rec:l-9:me-1").unwrap();
    assert_eq!(line_msgs.len(), 1);
    assert_eq!(line_msgs[0].text, "Line Secret");
    assert!(!line_msgs[0].is_deleted());
    assert!(!line_msgs[0].is_pinned);
    assert!(line_msgs[0].reactions.is_empty());
    assert!(line_msgs[0].read_time.is_none());

    let chats = svc.load_cached_chats().unwrap();
    let conf_chat = chats.iter().find(|c| c.chat_key == "conf:secret").unwrap();
    assert_eq!(conf_chat.unread_count, 1);
    let line_chat = chats
        .iter()
        .find(|c| c.chat_key == "line_rec:l-9:me-1")
        .unwrap();
    assert_eq!(line_chat.unread_count, 1);

    // Legitimate edit from the room with resource matching author_id still works.
    let legit_edit = r#"<message from="secret@conference.xmpp.test/alice" type="groupchat" id="ce-ok"><body>Conf Updated</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-secret</message_id><conference_id>secret</conference_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(legit_edit)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(
        ev_rx.try_recv(),
        Ok(RealtimeEvent::MessageUpdated { .. })
    ));
    let conf_msgs = svc.load_cached_messages("conf:secret").unwrap();
    assert_eq!(conf_msgs[0].text, "Conf Updated");
}

#[test]
fn test_r2_auth02_ssrf_trailing_dot_zero_net_userinfo_redirect_and_dns_filter() {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    let fs_pub = "https://fs.1c-connect.com/";
    let rest_pub = "https://api.1c-connect.com/";

    // 1. resolve_download_url rejects trailing-dot localhost, 0.0.0.0/8, and userinfo.
    for bad in [
        "https://localhost./x",
        "https://sub.localhost./x",
        "https://0.1.2.3/x",
        "https://[::ffff:0.1.2.3]/x",
        "https://user:pass@example.com/x",
    ] {
        let res = ConnectApiClient::resolve_download_url(fs_pub, rest_pub, bad);
        assert!(
            matches!(res, Err(ConnectError::InvalidServerUrl(_))),
            "resolve_download_url must reject {bad}, got {res:?}"
        );
    }

    // 2. transfer_redirect_policy validator rejects trailing-dot localhost, 0.0.0.0/8, and userinfo.
    let orig = url::Url::parse("https://cdn.example.com/file.bin").unwrap();
    for bad_loc in [
        "https://localhost./x",
        "https://sub.localhost./x",
        "https://0.1.2.3/x",
        "https://user:pass@example.com/x",
        "https://user@example.com/x",
    ] {
        let next = url::Url::parse(bad_loc).unwrap();
        let res = crate::api::validate_transfer_redirect(
            &next,
            std::slice::from_ref(&orig),
            reqwest::StatusCode::FOUND,
        );
        assert!(
            res.is_err(),
            "validate_transfer_redirect must reject {bad_loc}, got {res:?}"
        );
    }
    let ok_next = url::Url::parse("https://cdn2.example.com/file.bin").unwrap();
    assert!(crate::api::validate_transfer_redirect(
        &ok_next,
        std::slice::from_ref(&orig),
        reqwest::StatusCode::FOUND,
    )
    .is_ok());

    // 3. DNS filter rejects private/loopback/link-local/special IPs (including mixed lists).
    let public_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
    let blocked_ips = [
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
    ];
    for ip in blocked_ips {
        let addr = SocketAddr::new(ip, 443);
        assert!(
            crate::api::filter_resolved_addrs([addr], false).is_err(),
            "DNS filter must reject {ip} when allow_loopback=false"
        );
        assert!(
            crate::api::filter_resolved_addrs([public_addr, addr], false).is_err(),
            "DNS filter must reject mixed response containing {ip}"
        );
    }
    assert!(crate::api::filter_resolved_addrs(Vec::<SocketAddr>::new(), false).is_err());
    assert_eq!(
        crate::api::filter_resolved_addrs([public_addr], false).unwrap(),
        vec![public_addr]
    );

    // Loopback-allowed resolver permits loopback for --demo/tests, but still blocks metadata/RFC1918/0.0.0.0/8.
    let loopback_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);
    let loopback_v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 8080);
    assert_eq!(
        crate::api::filter_resolved_addrs([loopback_v4, loopback_v6], true).unwrap(),
        vec![loopback_v4, loopback_v6]
    );
    for still_blocked in [
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
    ] {
        assert!(
            crate::api::filter_resolved_addrs([SocketAddr::new(still_blocked, 80)], true).is_err(),
            "loopback resolver must still reject {still_blocked}"
        );
    }
}

#[test]
fn test_r2_auth03_join_fs_rejects_insecure_and_userinfo_fs_urls() {
    use crate::models::CheckFileUploadedRequest;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let api = ConnectApiClient::new().unwrap();
        let check_req = CheckFileUploadedRequest {
            id: "f-1".to_string(),
            name: "a.txt".to_string(),
            hash: md5_hex("abc"),
            file_type: "binary".to_string(),
            contact_type: Some("colleague".to_string()),
            to: Some("u-2".to_string()),
            line_id: None,
            request_id: None,
            comment: None,
            duration: None,
            signal: None,
            mentions: None,
        };

        for bad_fs in [
            "http://fs.example.com/",
            "https://u:p@fs.example.com/",
            "https://fs.example.com/?q=1",
        ] {
            let e1 = api
                .check_file_uploaded(bad_fs, "tok", &check_req)
                .await
                .unwrap_err();
            assert!(
                matches!(e1, ConnectError::InvalidServerUrl(_)),
                "check_file_uploaded({bad_fs}) expected InvalidServerUrl, got {e1:?}"
            );

            let e2 = api
                .download_by_file_id(bad_fs, "tok", "file-123")
                .await
                .unwrap_err();
            assert!(
                matches!(e2, ConnectError::InvalidServerUrl(_)),
                "download_by_file_id({bad_fs}) expected InvalidServerUrl, got {e2:?}"
            );

            let e3 = api
                .download_ticket_file_with_progress(bad_fs, "tok", "tfile-123", None, None)
                .await
                .unwrap_err();
            assert!(
                matches!(e3, ConnectError::InvalidServerUrl(_)),
                "download_ticket_file_with_progress({bad_fs}) expected InvalidServerUrl, got {e3:?}"
            );
        }
    });
}

#[test]
fn test_r2_auth04_reauth_clear_wipes_cache_and_stream_error_redacts_secret() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // 1. reauth_or_clear on 401 wipes chats, messages, and tickets tables (not just session).
        let listener_401 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_401 = listener_401.local_addr().unwrap();
        let base_401 = format!("http://{addr_401}/");
        let srv_401 = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener_401.accept().await else {
                    break;
                };
                let _ = read_http_request(&mut sock).await;
                write_http_response(
                    &mut sock,
                    "401 Unauthorized",
                    "application/json",
                    br#"{"error":"unauthorized"}"#,
                )
                .await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("r2_auth04_reauth.db");
        let session = SessionState {
            router_url: base_401.clone(),
            rest_url: base_401.clone(),
            login: "u401@example.com".to_string(),
            agent_id: "ag-401".to_string(),
            token: "expired-tok-401".to_string(),
            remember_me: true,
            is_imported: false,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            let chat_key = store.ensure_p2p_chat_exists("peer-401", "Peer 401").unwrap();
            store
                .upsert_messages(&[ChatMessage {
                    id: "m-401".to_string(),
                    chat_key,
                    author_id: "peer-401".to_string(),
                    author_name: "Peer 401".to_string(),
                    author_avatar_url: None,
                    text: "Confidential cached message".to_string(),
                    raw_message: None,
                    time: "2026-12-30T12:00:00Z".to_string(),
                    read_time: None,
                    state: "delivered".to_string(),
                    msg_type: 1,
                    is_outgoing: false,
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
                }])
                .unwrap();
            store
                .upsert_tickets(&[TicketSummary {
                    id: "tk-401".to_string(),
                    number: "401".to_string(),
                    summary: "Confidential ticket".to_string(),
                    ..Default::default()
                }])
                .unwrap();
        }
        assert_eq!(svc.load_cached_chats().unwrap().len(), 1);
        assert_eq!(svc.load_cached_messages("p2p:peer-401").unwrap().len(), 1);
        assert_eq!(svc.load_cached_tickets().unwrap().len(), 1);

        let err = svc.fetch_active_sessions().await.unwrap_err();
        assert!(
            matches!(err, ConnectError::TokenExpired),
            "expected TokenExpired, got {err:?}"
        );
        assert!(svc.load_saved_session().unwrap().is_none());
        assert!(
            svc.load_cached_chats().unwrap().is_empty(),
            "chats table must be empty after reauth_or_clear on 401"
        );
        assert!(
            svc.load_cached_messages("p2p:peer-401").unwrap().is_empty(),
            "messages table must be empty after reauth_or_clear on 401"
        );
        assert!(
            svc.load_cached_tickets().unwrap().is_empty(),
            "tickets table must be empty after reauth_or_clear on 401"
        );
        srv_401.abort();

        // 2. stream_response_to_file on mid-body drop for URL with ?token=SECRET must NOT leak SECRET.
        let listener_drop = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_drop = listener_drop.local_addr().unwrap();
        let base_drop = format!("http://{addr_drop}/");
        let srv_drop = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener_drop.accept().await else {
                    break;
                };
                let _ = read_http_request(&mut sock).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\npartial",
                    )
                    .await;
                let _ = sock.shutdown().await;
            }
        });

        let api = ConnectApiClient::new().unwrap();
        let dest = dir.path().join("truncated.bin");
        let secret_url = format!("{base_drop}dl/file.bin?token=SECRET");
        let err = api
            .download_by_url_to_file(&base_drop, &base_drop, "tok", &secret_url, &dest, None, None)
            .await
            .unwrap_err();
        match err {
            ConnectError::Network(msg) => {
                assert!(
                    !msg.contains("SECRET"),
                    "stream_response_to_file error leaked query secret: {msg}"
                );
            }
            other => panic!("expected ConnectError::Network on truncated body, got {other:?}"),
        }
        srv_drop.abort();
    });
}

#[test]
fn test_r3_muc_desktop_session_resource_accepted_and_spoofed_edit_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("r3_muc.db");
    let session = SessionState {
        router_url: "https://router.1c-connect.com/".to_string(),
        rest_url: "https://rest.1c-connect.com/".to_string(),
        login: "me@example.com".to_string(),
        agent_id: "me-uuid".to_string(),
        user_display_name: "Я".to_string(),
        token: "tok-muc".to_string(),
        remember_me: true,
        session_id: "sess-me".to_string(),
        xmpp_url: "wss://ru-xmpp5.1c-connect.com/ws".to_string(),
        xmpp_password: "pw".to_string(),
        xmpp_domain: "ru-xmpp5.1c-connect.com".to_string(),
        agent_type: 1,
        ..SessionState::default()
    };
    let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
    let cfg = XmppConfig::from_session(&session).unwrap();
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();

    // 1. Official client MUC conference replica arriving with /desktop-<session> resource.
    let conf_replica = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-12345" type="groupchat" id="s1"><body>Hello group</body><buhphone xmlns="jabber:client" type="replica" subtype="conference" timestamp="1730000001000"><uid>cm-1</uid><author_id>alice-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_replica)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));

    // 2. Legitimate edit from /desktop-12345 with matching <author_id>alice-uuid</author_id>.
    let conf_edit_ok = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-12345" type="groupchat" id="s2"><body>Edited group</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-1</message_id><author_id>alice-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_edit_ok)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::MessageUpdated { .. })));
    assert_eq!(svc.load_cached_messages("conf:conf-1").unwrap()[0].text, "Edited group");

    // 3. Pin & reaction & set_options from /desktop-<session> resource must all be ACCEPTED.
    let conf_pin = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-999" type="groupchat" id="s3"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>alice-uuid</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>conf-1</chat_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_pin)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::PinChanged { pinned: true, .. })));

    let conf_react = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-999" type="groupchat" id="s4"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>alice-uuid</agent_id><message_id>cm-1</message_id><type>group</type><chat_id>conf-1</chat_id><value>👍</value></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_react)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::ReactionChanged { .. })));

    let conf_opts = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-other" type="groupchat" id="s5"><buhphone xmlns="jabber:client" type="conference" subtype="set_options"><agent_id>me-uuid</agent_id><conference_id>conf-1</conference_id><notifications_enabled>false</notifications_enabled></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_opts)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(
        ev_rx.try_recv(),
        Ok(RealtimeEvent::ConferenceNotificationsChanged { notifications_enabled: false, .. })
    ));

    // 4. Support line replica + edit + remove with /desktop-<session> resource.
    let line_rep = r#"<message from="me-uuid-line-7@conference.ru-xmpp5.1c-connect.com/desktop-555" type="groupchat" id="l1"><body>Support hi</body><buhphone xmlns="jabber:client" type="replica" subtype="userchat" timestamp="1730000002000"><uid>lm-1</uid><author_id>spec-uuid</author_id><user_id>me-uuid</user_id><service_id>line-7</service_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(line_rep)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));

    // 5. Security invariants MUST STILL HOLD:
    //    (a) Wrong room JID targeting conf-1 -> REJECTED.
    //    (b) Spoofed <author_id>bob-uuid</author_id> editing/removing alice-uuid's message -> REJECTED.
    //    (c) Omitted <author_id> with /desktop-12345 session resource -> REJECTED (never treated as agent UUID).
    for rejected_xml in [
        r#"<message from="wrong-room@conference.ru-xmpp5.1c-connect.com/desktop-12345" type="groupchat" id="b1"><body>Hijack</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-1</message_id><author_id>alice-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#,
        r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-777" type="groupchat" id="b2"><body>Spoofed author</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-1</message_id><author_id>bob-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#,
        r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-777" type="groupchat" id="b3"><buhphone xmlns="jabber:client" type="conference" subtype="replica_remove"><message_id>cm-1</message_id><author_id>bob-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#,
        r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-12345" type="groupchat" id="b4"><body>No author</body><buhphone xmlns="jabber:client" type="conference" subtype="replica_edit"><message_id>cm-1</message_id><conference_id>conf-1</conference_id></buhphone></message>"#,
        r#"<message from="me-uuid-line-7@conference.ru-xmpp5.1c-connect.com/desktop-555" type="groupchat" id="b5"><buhphone xmlns="jabber:client" type="service" subtype="replica_remove"><message_id>lm-1</message_id><user_id>me-uuid</user_id><service_id>line-7</service_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(rejected_xml)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(ev_rx.try_recv().is_err(), "wrong-room, spoofed-author, and desktop-resource-without-author must be rejected");
    assert_eq!(svc.load_cached_messages("conf:conf-1").unwrap()[0].text, "Edited group");
    assert!(!svc.load_cached_messages("conf:conf-1").unwrap()[0].is_deleted());
    assert!(!svc.load_cached_messages("line_rec:line-7:me-uuid").unwrap()[0].is_deleted());

    // 6. Legitimate remove from /desktop-12345 with matching <author_id>alice-uuid</author_id> succeeds.
    let conf_rm_ok = r#"<message from="conf-1@conference.ru-xmpp5.1c-connect.com/desktop-12345" type="groupchat" id="s6"><buhphone xmlns="jabber:client" type="conference" subtype="replica_remove"><message_id>cm-1</message_id><author_id>alice-uuid</author_id><conference_id>conf-1</conference_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(conf_rm_ok)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::MessageRemoved { .. })));
    assert!(svc.load_cached_messages("conf:conf-1").unwrap()[0].is_deleted());
}

#[test]
fn test_r3_multishard_xmpp_domain_accepted_and_evil_domain_rejected() {
    use crate::service::xmpp::{is_trusted_xmpp_domain, trusted_cluster_base_domain};

    // Pure cluster-domain helper checks including public-suffix guards.
    assert_eq!(
        trusted_cluster_base_domain("ru-xmpp5.1c-connect.com"),
        Some("1c-connect.com")
    );
    assert_eq!(trusted_cluster_base_domain("xmpp.test"), None);
    assert_eq!(trusted_cluster_base_domain("sub.co.uk"), None);
    assert_eq!(
        trusted_cluster_base_domain("xmpp1.corp.co.uk"),
        Some("corp.co.uk")
    );

    assert!(is_trusted_xmpp_domain(
        "xmpp2.1c-connect.com",
        "ru-xmpp5.1c-connect.com",
        None
    ));
    assert!(is_trusted_xmpp_domain(
        "partner.custom.org",
        "ru-xmpp5.1c-connect.com",
        Some("partner.custom.org")
    ));
    assert!(!is_trusted_xmpp_domain(
        "evil.com",
        "ru-xmpp5.1c-connect.com",
        None
    ));
    assert!(!is_trusted_xmpp_domain(
        "evil-1c-connect.com",
        "ru-xmpp5.1c-connect.com",
        None
    ));
    assert!(!is_trusted_xmpp_domain(
        "1c-connect.com.evil.net",
        "ru-xmpp5.1c-connect.com",
        None
    ));
    assert!(!is_trusted_xmpp_domain("evil.co.uk", "sub.co.uk", None));
    assert!(!is_trusted_xmpp_domain("evil.co.uk", "xmpp1.corp.co.uk", None));
    assert!(is_trusted_xmpp_domain("xmpp2.corp.co.uk", "xmpp1.corp.co.uk", None));

    // End-to-end multi-shard dispatch tests.
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("r3_multishard.db");
    let session = SessionState {
        router_url: "https://router.1c-connect.com/".to_string(),
        rest_url: "https://rest.1c-connect.com/".to_string(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        user_display_name: "Я".to_string(),
        token: "tok-ms".to_string(),
        remember_me: true,
        session_id: "sid-ms".to_string(),
        xmpp_url: "wss://ru-xmpp5.1c-connect.com/ws".to_string(),
        xmpp_password: "pw".to_string(),
        xmpp_domain: "ru-xmpp5.1c-connect.com".to_string(),
        agent_type: 1,
        ..SessionState::default()
    };
    let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
    let cfg = XmppConfig::from_session(&session).unwrap();
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();

    // Cross-shard P2P, conference, and support-line stanzas from xmpp2.1c-connect.com -> ACCEPTED.
    for ok_xml in [
        r#"<message from="alice@xmpp2.1c-connect.com/desktop-1" to="me-1@ru-xmpp5.1c-connect.com" type="chat" id="ms1"><body>Cross-shard P2P</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000001000"><uid>m-xs</uid><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="conf-xs@conference.xmpp2.1c-connect.com/desktop-2" type="groupchat" id="ms2"><body>Cross-shard Conf</body><buhphone xmlns="jabber:client" type="replica" subtype="conference" timestamp="1730000002000"><uid>cm-xs</uid><author_id>bob</author_id><conference_id>conf-xs</conference_id></buhphone></message>"#,
        r#"<message from="me-1-l-5@conference.xmpp2.1c-connect.com/desktop-3" type="groupchat" id="ms3"><body>Cross-shard Line</body><buhphone xmlns="jabber:client" type="replica" subtype="userchat" timestamp="1730000003000"><uid>lm-xs</uid><author_id>spec-1</author_id><user_id>me-1</user_id><service_id>l-5</service_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(ok_xml)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
        assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::Message { .. })));
    }

    // Server-relayed pin from another shard + type="chat" line reaction from <claimed_agent>@<trusted_shard>.
    let shard_pin = r#"<message from="xmpp2.1c-connect.com" type="chat" id="ms4"><buhphone xmlns="jabber:client" type="pinning" subtype="pin_message"><agent_id>bob</agent_id><message_id>cm-xs</message_id><type>group</type><chat_id>conf-xs</chat_id></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(shard_pin)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::PinChanged { pinned: true, .. })));

    let chat_line_react = r#"<message from="spec-1@xmpp2.1c-connect.com/desktop-88" type="chat" id="ms5"><buhphone xmlns="jabber:client" type="reaction" subtype="add"><agent_id>spec-1</agent_id><message_id>lm-xs</message_id><type>line</type><chat_id>me-1-l-5</chat_id><value>✅</value></buhphone></message>"#;
    let XmppStanza::Message(msg) = &parse_stanza_frame(chat_line_react)[0] else {
        panic!("expected message");
    };
    crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    assert!(matches!(ev_rx.try_recv(), Ok(RealtimeEvent::ReactionChanged { .. })));

    // Evil lookalike / external domains MUST be rejected.
    for evil_xml in [
        r#"<message from="alice@evil-1c-connect.com/desktop-1" type="chat" id="ev1"><body>Evil P2P</body><buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000009000"><uid>m-evil</uid><author_id>alice</author_id><recepient_id>me-1</recepient_id></buhphone></message>"#,
        r#"<message from="conf-xs@conference.evil.com/desktop-2" type="groupchat" id="ev2"><body>Evil Conf</body><buhphone xmlns="jabber:client" type="replica" subtype="conference" timestamp="1730000009000"><uid>cm-evil</uid><author_id>bob</author_id><conference_id>conf-xs</conference_id></buhphone></message>"#,
        r#"<message from="evil-1c-connect.com" type="chat" id="ev3"><buhphone xmlns="jabber:client" type="pinning" subtype="unpin_message"><agent_id>bob</agent_id><message_id>cm-xs</message_id><type>group</type><chat_id>conf-xs</chat_id></buhphone></message>"#,
    ] {
        let XmppStanza::Message(msg) = &parse_stanza_frame(evil_xml)[0] else {
            panic!("expected message");
        };
        crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, msg);
    }
    assert!(ev_rx.try_recv().is_err(), "evil-domain stanzas must emit no events");
}

#[test]
fn test_r3_trusted_control_from_accepts_own_full_jid_and_rejects_others() {
    use crate::xmpp::dispatch::is_trusted_control_from;

    let cfg = XmppConfig {
        url: "wss://ru-xmpp5.1c-connect.com/ws".to_string(),
        domain: "ru-xmpp5.1c-connect.com".to_string(),
        username: "me-1".to_string(),
        password: "pw".to_string(),
        resource: "desktop-s1".to_string(),
        session_id: "s1".to_string(),
        agent_id: "me-1".to_string(),
        agent_type: 1,
        partner_id: None,
        organization_id: None,
        app_version: APP_VERSION.to_string(),
    };

    for trusted in [
        "",
        "ru-xmpp5.1c-connect.com",
        "me-1@ru-xmpp5.1c-connect.com",
        "me-1@ru-xmpp5.1c-connect.com/desktop-other",
        "me-1@ru-xmpp5.1c-connect.com/server",
        "ME-1@RU-XMPP5.1C-CONNECT.COM/Server",
    ] {
        assert!(
            is_trusted_control_from(&cfg, trusted),
            "expected trusted control origin: {trusted:?}"
        );
    }
    for untrusted in [
        "mallory@ru-xmpp5.1c-connect.com",
        "mallory@ru-xmpp5.1c-connect.com/desktop-1",
        "me-1@evil.com/server",
        "me-1@xmpp2.1c-connect.com/server",
        "evil.com",
    ] {
        assert!(
            !is_trusted_control_from(&cfg, untrusted),
            "expected untrusted control origin: {untrusted:?}"
        );
    }

    // Verify full-JID kill/session triggers stop in dispatch_message.
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("r3_ctrl_fulljid.db");
    let session = SessionState {
        router_url: "https://router.1c-connect.com/".to_string(),
        rest_url: "https://rest.1c-connect.com/".to_string(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        token: "tok-ctrl".to_string(),
        remember_me: true,
        xmpp_domain: "ru-xmpp5.1c-connect.com".to_string(),
        ..SessionState::default()
    };
    let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
    let XmppStanza::Message(kill_msg) = &parse_stanza_frame(
        r#"<message from="me-1@ru-xmpp5.1c-connect.com/server" type="chat"><buhphone xmlns="jabber:client" type="kill" subtype="session"/></message>"#,
    )[0] else {
        panic!("expected message");
    };
    assert!(crate::xmpp::dispatch::dispatch_message(&cfg, &svc, &ev_tx, kill_msg));
    assert!(matches!(
        ev_rx.try_recv(),
        Ok(RealtimeEvent::SessionClosed {
            reason: SessionCloseReason::NeedLogout
        })
    ));
}

#[test]
fn test_r3_safe_dns_exempts_proxy_and_same_origin_and_http_same_origin_redirects() {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    // 1. Proxy env extraction (case-insensitive, with/without scheme).
    let proxies = crate::api::extract_proxy_hosts([
        ("HTTPS_PROXY", "http://user:pass@proxy.corp.local:3128"),
        ("http_proxy", "10.10.0.5:8080"),
        ("ALL_PROXY", "socks5://[fd00::1]:1080"),
        ("UNRELATED_VAR", "http://ignored.example.com"),
    ]);
    assert!(proxies.contains("proxy.corp.local"));
    assert!(proxies.contains("10.10.0.5"));
    assert!(proxies.contains("fd00::1"));
    assert!(!proxies.contains("ignored.example.com"));

    // 2. DNS policy: private LAN allowed for proxy & same-origin, NEVER metadata/link-local, NEVER third-party RFC1918.
    let lan_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 1, 50)), 443);
    let loopback_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3128);
    let metadata_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), 80);
    let fe80_ip = SocketAddr::new(IpAddr::V6("fe80::1".parse::<Ipv6Addr>().unwrap()), 80);

    // Configured proxy host: RFC1918 + loopback allowed, metadata/fe80 strictly blocked.
    assert!(crate::api::filter_resolved_addrs_with_policy([lan_ip], false, true, true).is_ok());
    assert!(crate::api::filter_resolved_addrs_with_policy([loopback_ip], false, true, true).is_ok());
    assert!(crate::api::filter_resolved_addrs_with_policy([metadata_ip], false, true, true).is_err());
    assert!(crate::api::filter_resolved_addrs_with_policy([fe80_ip], false, true, true).is_err());

    // Configured same-origin on-prem server: RFC1918 allowed, loopback & metadata blocked.
    assert!(crate::api::filter_resolved_addrs_with_policy([lan_ip], false, true, false).is_ok());
    assert!(crate::api::filter_resolved_addrs_with_policy([loopback_ip], false, true, false).is_err());
    assert!(crate::api::filter_resolved_addrs_with_policy([metadata_ip], false, true, false).is_err());

    // Third-party host: RFC1918, loopback, and metadata all strictly blocked.
    assert!(crate::api::filter_resolved_addrs_with_policy([lan_ip], false, false, false).is_err());
    assert!(crate::api::filter_resolved_addrs_with_policy([metadata_ip], false, false, false).is_err());

    // 3. resolve_download_url allows same-origin on-prem RFC1918 server while blocking metadata & third-party RFC1918.
    let (onprem_url, onprem_auth) = ConnectApiClient::resolve_download_url(
        "https://10.0.1.50/",
        "https://10.0.1.51/",
        "https://10.0.1.50/dl/report.pdf",
    )
    .expect("same-origin on-prem RFC1918 FS host should be permitted");
    assert_eq!(onprem_url, "https://10.0.1.50/dl/report.pdf");
    assert!(onprem_auth);

    assert!(ConnectApiClient::resolve_download_url(
        "https://10.0.1.50/",
        "https://10.0.1.51/",
        "https://192.168.1.99/third-party.pdf"
    )
    .is_err());
    assert!(ConnectApiClient::resolve_download_url(
        "https://169.254.169.254/",
        "https://169.254.169.254/",
        "https://169.254.169.254/latest/meta-data/"
    )
    .is_err());

    // 4. validate_same_origin_redirect unit checks.
    let orig = url::Url::parse("https://api.1c-connect.com/v1/auth/login").unwrap();
    let same = url::Url::parse("https://api.1c-connect.com/v1/auth/login/").unwrap();
    let downgrade = url::Url::parse("http://api.1c-connect.com/v1/auth/login/").unwrap();
    let diff_host = url::Url::parse("https://evil.1c-connect.com/v1/auth/login/").unwrap();
    let diff_port = url::Url::parse("https://api.1c-connect.com:8443/v1/auth/login/").unwrap();
    let userinfo = url::Url::parse("https://u:p@api.1c-connect.com/v1/auth/login/").unwrap();

    assert!(crate::api::validate_same_origin_redirect(&same, std::slice::from_ref(&orig)).is_ok());
    assert!(crate::api::validate_same_origin_redirect(&same, &[orig.clone(), orig.clone(), orig.clone()]).is_err());
    assert!(crate::api::validate_same_origin_redirect(&downgrade, std::slice::from_ref(&orig)).is_err());
    assert!(crate::api::validate_same_origin_redirect(&diff_host, std::slice::from_ref(&orig)).is_err());
    assert!(crate::api::validate_same_origin_redirect(&diff_port, std::slice::from_ref(&orig)).is_err());
    assert!(crate::api::validate_same_origin_redirect(&userinfo, &[orig]).is_err());

    // 5. Live HTTP test: same-origin 308 redirect is followed cleanly.
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                if first.starts_with("GET /v1/auth/login/ ") {
                    let resp = "HTTP/1.1 308 Permanent Redirect\r\nLocation: /v1/auth/login/v2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                } else if first.starts_with("GET /v1/auth/login/v2 ") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        br#"[{"session_id":"s-redir","device_name":"PC","app_type":1}]"#,
                    )
                    .await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let api = ConnectApiClient::new().unwrap();
        let sessions = api.fetch_active_sessions(&base, "tok-redir").await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_id, "s-redir");
        srv.abort();
    });
}
