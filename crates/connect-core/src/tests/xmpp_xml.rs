use crate::*;

#[test]
fn test_digest_md5_rfc2831_vector() {
    use crate::xmpp::{
        build_digest_md5_first_response, build_digest_md5_response, build_digest_md5_rspauth,
        build_digest_md5_sasl_payload, parse_digest_challenge, verify_digest_md5_rspauth,
        SaslChallengeAction,
    };
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;

    let resp = build_digest_md5_response(
        "chris",
        "secret",
        "elwood.innosoft.com",
        "OA6MG9tEQGm2hh",
        "OA6MHXh6VqTrRk",
        "00000001",
        "auth",
        "imap/elwood.innosoft.com",
    );
    assert_eq!(resp, "d388dad90d4bbd760a152321f2143af7");
    let rfc_rspauth = build_digest_md5_rspauth(
        "chris",
        "secret",
        "elwood.innosoft.com",
        "OA6MG9tEQGm2hh",
        "OA6MHXh6VqTrRk",
        "00000001",
        "auth",
        "imap/elwood.innosoft.com",
    );
    assert_eq!(rfc_rspauth, "ea40f60335c427b5527b84dbabcdfffd");

    let ch = r#"realm="example.com",nonce="abc123",qop="auth,auth-conf",charset=utf-8,algorithm=md5-sess"#;
    let ch_b64 = B64.encode(ch.as_bytes());
    let (encoded, pending) =
        build_digest_md5_first_response("u1", "pw", "example.com", &ch_b64, "cnonce123").unwrap();
    let decoded = String::from_utf8(B64.decode(encoded.as_bytes()).unwrap()).unwrap();
    let params = parse_digest_challenge(&decoded);
    assert_eq!(params.get("username").map(String::as_str), Some("u1"));
    assert_eq!(params.get("realm").map(String::as_str), Some("example.com"));
    assert_eq!(params.get("nonce").map(String::as_str), Some("abc123"));
    assert_eq!(params.get("cnonce").map(String::as_str), Some("cnonce123"));
    assert_eq!(params.get("qop").map(String::as_str), Some("auth"));
    assert_eq!(params.get("nc").map(String::as_str), Some("00000001"));
    assert_eq!(
        params.get("digest-uri").map(String::as_str),
        Some("xmpp/example.com")
    );
    let expected = build_digest_md5_response(
        "u1",
        "pw",
        "example.com",
        "abc123",
        "cnonce123",
        "00000001",
        "auth",
        "xmpp/example.com",
    );
    assert_eq!(
        params.get("response").map(String::as_str),
        Some(expected.as_str())
    );
    assert!(matches!(
        build_digest_md5_sasl_payload("u1", "pw", "example.com", &ch_b64, "cnonce123").unwrap(),
        SaslChallengeAction::Response(_)
    ));

    // Step 2 verifies rspauth cryptographically; step 1 rejects a challenge without nonce.
    let valid_rspauth_b64 = B64.encode(format!("rspauth={}", pending.expected_rspauth()));
    assert!(verify_digest_md5_rspauth(&valid_rspauth_b64, &pending).is_ok());
    let wrong_rspauth_b64 = B64.encode(b"rspauth=00000000000000000000000000000000");
    assert!(verify_digest_md5_rspauth(&wrong_rspauth_b64, &pending).is_err());
    assert!(
        build_digest_md5_first_response("u1", "pw", "example.com", &valid_rspauth_b64, "cnonce123")
            .is_err()
    );
    assert!(
        build_digest_md5_sasl_payload("u1", "pw", "example.com", &valid_rspauth_b64, "cnonce123")
            .is_err()
    );
}

#[test]
fn test_xmpp_ws_url_from_session_servers() {
    use crate::models::{EndpointResponse, ServersResponse, XmppServerResponse};

    let servers = ServersResponse {
        xmpp: Some(XmppServerResponse {
            endpoints: vec![
                EndpointResponse {
                    host: Some("tcp.example.com".to_string()),
                    port: Some(5222),
                    protocol: Some("TCP".to_string()),
                    secure: true,
                    ..Default::default()
                },
                EndpointResponse {
                    host: Some("xmpp.example.com".to_string()),
                    port: Some(5280),
                    url: Some("ws-xmpp".to_string()),
                    protocol: Some("WS".to_string()),
                    secure: true,
                    ..Default::default()
                },
            ],
            password: "secret".to_string(),
        }),
        ..Default::default()
    };
    assert_eq!(
        xmpp_ws_url(&servers).as_deref(),
        Some("wss://xmpp.example.com/ws-xmpp")
    );

    // Non-loopback host with secure=false must be rejected (AUTH-03).
    let ws_plain_remote = ServersResponse {
        xmpp: Some(XmppServerResponse {
            endpoints: vec![EndpointResponse {
                host: Some("local.test".to_string()),
                port: Some(8080),
                url: Some("/ws/".to_string()),
                protocol: Some("WS".to_string()),
                secure: false,
                ..Default::default()
            }],
            password: String::new(),
        }),
        ..Default::default()
    };
    assert_eq!(xmpp_ws_url(&ws_plain_remote), None);

    // Loopback host with secure=false is allowed for local tests/--demo.
    let ws_plain_loopback = ServersResponse {
        xmpp: Some(XmppServerResponse {
            endpoints: vec![EndpointResponse {
                host: Some("127.0.0.1:8080".to_string()),
                port: Some(8080),
                url: Some("/ws/".to_string()),
                protocol: Some("WS".to_string()),
                secure: false,
                ..Default::default()
            }],
            password: String::new(),
        }),
        ..Default::default()
    };
    assert_eq!(
        xmpp_ws_url(&ws_plain_loopback).as_deref(),
        Some("ws://127.0.0.1:8080/ws/")
    );

    let http_sec = ServersResponse {
        xmpp: Some(XmppServerResponse {
            endpoints: vec![EndpointResponse {
                host: Some("xmpp.example.com".to_string()),
                port: Some(8443),
                url: Some("/http-bind".to_string()),
                protocol: Some("HTTP".to_string()),
                secure: true,
                ..Default::default()
            }],
            password: String::new(),
        }),
        ..Default::default()
    };
    assert_eq!(
        xmpp_ws_url(&http_sec).as_deref(),
        Some("https://xmpp.example.com/http-bind")
    );

    let tcp_only = ServersResponse {
        xmpp: Some(XmppServerResponse {
            endpoints: vec![EndpointResponse {
                host: Some("tcp.example.com".to_string()),
                protocol: Some("TCP".to_string()),
                secure: true,
                ..Default::default()
            }],
            password: String::new(),
        }),
        ..Default::default()
    };
    assert!(xmpp_ws_url(&tcp_only).is_none());
    assert!(xmpp_ws_url(&ServersResponse::default()).is_none());
}

#[test]
fn test_parse_replica_p2p_read_and_edit_xml() {
    use crate::xmpp::{parse_stanza_frame, XmppStanza};

    let multi = r#"<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" id="o1"/><stream:features><mechanisms xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><mechanism>DIGEST-MD5</mechanism></mechanisms></stream:features>"#;
    let parsed = parse_stanza_frame(multi);
    assert_eq!(parsed.len(), 2);
    assert!(matches!(&parsed[0], XmppStanza::Open { id: Some(id), .. } if id == "o1"));
    assert!(matches!(
        &parsed[1],
        XmppStanza::Features { mechanisms, .. } if mechanisms == &vec!["DIGEST-MD5".to_string()]
    ));

    let unclosed_stream = r#"<stream:stream xmlns="jabber:client" id="st-42">"#;
    let stream_parsed = parse_stanza_frame(unclosed_stream);
    assert_eq!(stream_parsed.len(), 1);
    assert!(
        matches!(&stream_parsed[0], XmppStanza::StreamOpen { id: Some(id) } if id == "st-42")
    );

    let p2p_xml = r#"<message from="peer-1@xmpp.test/desktop-9" to="me@xmpp.test" type="chat" id="s1">
        <body>Привет &amp; мир!</body>
        <buhphone xmlns="jabber:client" type="replica" subtype="p2pchat" timestamp="1730000000123">
            <author_id>peer-1</author_id>
            <uid>m-100</uid>
            <recepient_id>me</recepient_id>
        </buhphone>
    </message>"#;
    let p2p = parse_stanza_frame(p2p_xml);
    assert_eq!(p2p.len(), 1);
    match &p2p[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("replica"));
            assert_eq!(m.ext_subtype.as_deref(), Some("p2pchat"));
            assert_eq!(m.body.as_deref(), Some("Привет & мир!"));
            assert_eq!(m.field("uid"), Some("m-100"));
            assert_eq!(m.field("recepient_id"), Some("me"));
        }
        other => panic!("Expected Message stanza, got {other:?}"),
    }

    let read_xml = r#"<message from="peer-1@xmpp.test/r" type="chat"><buhphone xmlns="jabber:client" type="read" subtype="p2pchat" timestamp="1730000001000"><uid>u1</uid><message_id>m-100</message_id><author_id>me</author_id><receiver_id>peer-1</receiver_id><remaining_unread>0</remaining_unread></buhphone></message>"#;
    let read_stanzas = parse_stanza_frame(read_xml);
    assert!(matches!(
        &read_stanzas[0],
        XmppStanza::Message(m)
            if m.ext_type.as_deref() == Some("read")
                && m.ext_subtype.as_deref() == Some("p2pchat")
                && m.field("message_id") == Some("m-100")
                && m.field("remaining_unread") == Some("0")
    ));

    let err_xml = r#"<stream:error><conflict xmlns="urn:ietf:params:xml:ns:xmpp-streams"/><text>Replaced by new connection</text></stream:error>"#;
    let err_stanzas = parse_stanza_frame(err_xml);
    assert!(matches!(
        &err_stanzas[0],
        XmppStanza::StreamError { condition, text: Some(t) }
            if condition == "conflict" && t == "Replaced by new connection"
    ));
}

#[test]
fn test_encode_replica_p2p_escapes_and_fields() {
    use crate::xmpp::{encode_replica_p2p, parse_stanza_frame, XmppStanza};

    let xml = encode_replica_p2p(
        "peer@example.com",
        "me@example.com/desktop-s1",
        "stanza-1",
        "msg-1",
        "me",
        "peer",
        r#"A < B & "C" 'D' > E"#,
        1_730_000_000_000,
    );
    assert!(xml.contains("<recepient_id>peer</recepient_id>"));
    assert!(xml.contains("&lt;"));
    assert!(xml.contains("&amp;"));
    assert!(xml.contains("&quot;"));
    assert!(xml.contains("&apos;"));

    let parsed = parse_stanza_frame(&xml);
    assert_eq!(parsed.len(), 1);
    match &parsed[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.body.as_deref(), Some(r#"A < B & "C" 'D' > E"#));
            assert_eq!(m.field("author_id"), Some("me"));
            assert_eq!(m.field("uid"), Some("msg-1"));
            assert_eq!(m.field("recepient_id"), Some("peer"));
            assert_eq!(m.ext_timestamp.as_deref(), Some("1730000000000"));
        }
        other => panic!("Expected Message stanza, got {other:?}"),
    }
}

#[test]
fn test_xml_encoders_edit_remove_pin_reaction() {
    use crate::xmpp::{
        encode_pin_message, encode_reaction_add, encode_reaction_remove,
        encode_replica_conference_edit, encode_replica_conference_remove,
        encode_replica_line_edit, encode_replica_line_remove, encode_replica_p2p_edit,
        encode_replica_p2p_ext, encode_replica_p2p_remove, encode_unpin_message,
        parse_stanza_frame, XmppStanza,
    };

    // 1. P2P replica with reply
    let reply_xml = encode_replica_p2p_ext(
        "peer@xmpp.test",
        "me@xmpp.test/desktop-1",
        "st-r1",
        "msg-r1",
        "me",
        "peer",
        r#"Ответ & <проверка> "1" '2'"#,
        1_730_000_000_123,
        Some("orig-1"),
        None,
    );
    assert!(reply_xml.contains("<recepient_id>peer</recepient_id>"));
    match &parse_stanza_frame(&reply_xml)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("replica"));
            assert_eq!(m.ext_subtype.as_deref(), Some("p2pchat"));
            assert_eq!(m.ext_timestamp.as_deref(), Some("1730000000123"));
            assert_eq!(m.body.as_deref(), Some(r#"Ответ & <проверка> "1" '2'"#));
            assert_eq!(m.field("reply_to"), Some("orig-1"));
            assert_eq!(m.field("forward_message_id"), None);
        }
        other => panic!("expected message, got {other:?}"),
    }

    // 2. P2P replica with forward
    let fwd_xml = encode_replica_p2p_ext(
        "peer@xmpp.test",
        "me@xmpp.test/desktop-1",
        "st-f1",
        "msg-f1",
        "me",
        "peer",
        "Переслано",
        1_730_000_000_456,
        None,
        Some(("src-chat", "group", "orig-f")),
    );
    match &parse_stanza_frame(&fwd_xml)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.field("forward_from_id"), Some("src-chat"));
            assert_eq!(m.field("forward_from_type"), Some("group"));
            assert_eq!(m.field("forward_message_id"), Some("orig-f"));
        }
        other => panic!("expected message, got {other:?}"),
    }

    // 3. Edit / Remove use timestamp in SECONDS (~10 digits)
    let now_s = chrono::Utc::now().timestamp();
    let assert_ts_seconds = |ts: Option<&str>| {
        let v: i64 = ts.expect("missing timestamp").parse().unwrap();
        assert!(
            (v - now_s).abs() < 60,
            "expected timestamp in seconds near {now_s}, got {v}"
        );
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let assert_ts_millis = |ts: Option<&str>| {
        let v: i64 = ts.expect("missing timestamp").parse().unwrap();
        assert!(
            (v - now_ms).abs() < 60_000,
            "expected timestamp in ms near {now_ms}, got {v}"
        );
    };

    let p2p_edit = encode_replica_p2p_edit(
        "peer@xmpp.test",
        "st-pe",
        "msg-1",
        "me",
        "peer",
        "A < B & \"C\"",
    );
    match &parse_stanza_frame(&p2p_edit)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("p2pchat"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_edit"));
            assert_eq!(m.field("message_id"), Some("msg-1"));
            assert_eq!(m.field("recepient_id"), Some("peer"));
            assert_eq!(m.body.as_deref(), Some("A < B & \"C\""));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected p2p edit, got {other:?}"),
    }

    let p2p_rm = encode_replica_p2p_remove("peer@xmpp.test", "st-pr", "msg-1", "me", "peer");
    match &parse_stanza_frame(&p2p_rm)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("p2pchat"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_remove"));
            assert_eq!(m.field("message_id"), Some("msg-1"));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected p2p remove, got {other:?}"),
    }

    let conf_edit = encode_replica_conference_edit(
        "c1@conference.xmpp.test",
        "st-ce",
        "msg-c1",
        "me",
        "c1",
        "Conf edited",
    );
    match &parse_stanza_frame(&conf_edit)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.msg_type, "groupchat");
            assert_eq!(m.ext_type.as_deref(), Some("conference"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_edit"));
            assert_eq!(m.field("conference_id"), Some("c1"));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected conf edit, got {other:?}"),
    }

    let conf_rm =
        encode_replica_conference_remove("c1@conference.xmpp.test", "st-cr", "msg-c1", "me", "c1");
    match &parse_stanza_frame(&conf_rm)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("conference"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_remove"));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected conf remove, got {other:?}"),
    }

    let line_edit = encode_replica_line_edit(
        "u1-l1@conference.xmpp.test",
        "st-le",
        "msg-l1",
        "me",
        "u1",
        "l1",
        "Line edited",
    );
    match &parse_stanza_frame(&line_edit)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("service"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_edit"));
            assert_eq!(m.field("user_id"), Some("u1"));
            assert_eq!(m.field("service_id"), Some("l1"));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected line edit, got {other:?}"),
    }

    let line_rm = encode_replica_line_remove(
        "u1-l1@conference.xmpp.test",
        "st-lr",
        "msg-l1",
        "me",
        "u1",
        "l1",
    );
    match &parse_stanza_frame(&line_rm)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("service"));
            assert_eq!(m.ext_subtype.as_deref(), Some("replica_remove"));
            assert_ts_seconds(m.ext_timestamp.as_deref());
        }
        other => panic!("expected line remove, got {other:?}"),
    }

    // 4. Pin / Unpin / Reactions use timestamp in MILLISECONDS and lowercase <type>
    let pin = encode_pin_message(
        "peer@xmpp.test",
        false,
        "st-pin",
        "msg-1",
        "me",
        "p2p",
        "peer",
        Some(true),
    );
    match &parse_stanza_frame(&pin)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("pinning"));
            assert_eq!(m.ext_subtype.as_deref(), Some("pin_message"));
            assert_eq!(m.field("type"), Some("p2p"));
            assert_eq!(m.field("chat_id"), Some("peer"));
            assert_eq!(m.field("visible_for_user"), Some("true"));
            assert_ts_millis(m.ext_timestamp.as_deref());
        }
        other => panic!("expected pin, got {other:?}"),
    }

    let unpin = encode_unpin_message(
        "c1@conference.xmpp.test",
        true,
        "st-unpin",
        "00000000-0000-0000-0000-000000000000",
        "me",
        "group",
        "c1",
    );
    match &parse_stanza_frame(&unpin)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.msg_type, "groupchat");
            assert_eq!(m.ext_type.as_deref(), Some("pinning"));
            assert_eq!(m.ext_subtype.as_deref(), Some("unpin_message"));
            assert_eq!(m.field("type"), Some("group"));
            assert_eq!(
                m.field("message_id"),
                Some("00000000-0000-0000-0000-000000000000")
            );
            assert_ts_millis(m.ext_timestamp.as_deref());
        }
        other => panic!("expected unpin, got {other:?}"),
    }

    let react_add = encode_reaction_add(
        "u1-l1@conference.xmpp.test",
        true,
        "st-ra",
        "msg-l1",
        "me",
        "line",
        "u1-l1",
        "👍",
    );
    match &parse_stanza_frame(&react_add)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("reaction"));
            assert_eq!(m.ext_subtype.as_deref(), Some("add"));
            assert_eq!(m.field("type"), Some("line"));
            assert_eq!(m.field("value"), Some("👍"));
            assert_ts_millis(m.ext_timestamp.as_deref());
        }
        other => panic!("expected reaction add, got {other:?}"),
    }

    let react_rm = encode_reaction_remove(
        "peer@xmpp.test",
        false,
        "st-rr",
        "msg-1",
        "me",
        "p2p",
        "peer",
    );
    match &parse_stanza_frame(&react_rm)[0] {
        XmppStanza::Message(m) => {
            assert_eq!(m.ext_type.as_deref(), Some("reaction"));
            assert_eq!(m.ext_subtype.as_deref(), Some("remove"));
            assert_eq!(m.field("type"), Some("p2p"));
            assert_ts_millis(m.ext_timestamp.as_deref());
        }
        other => panic!("expected reaction remove, got {other:?}"),
    }
}

#[test]
fn test_encode_presence_disables_call_and_rda() {
    use crate::xmpp::encode_presence;

    let xml = encode_presence("p-1", 1, "5.5.6.0");
    assert!(
        xml.contains(r#"can_accept_call="0""#),
        "expected can_accept_call=\"0\" in presence stanza: {xml}"
    );
    assert!(
        xml.contains(r#"can_accept_rda="0""#),
        "expected can_accept_rda=\"0\" in presence stanza: {xml}"
    );
    assert!(!xml.contains(r#"can_accept_call="1""#));
    assert!(!xml.contains(r#"can_accept_rda="1""#));
}
