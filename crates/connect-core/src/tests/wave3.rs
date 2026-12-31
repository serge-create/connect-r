use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use tokio::net::TcpListener;

use crate::models::{ConferenceOptionsPayload, ConferenceResponseV2, SessionState};
use crate::xmpp::{
    encode_conference_set_options, encode_conference_set_options_full, encode_presence,
    encode_presence_with_auto, parse_stanza_frame, XmppStanza,
};
use crate::{
    is_birthday_within_days, normalize_birthday_opt, normalize_clients_period_days, ConnectService,
    LocalStore, MemorySecretStore, SecretStore, SessionSecrets, DEFAULT_CLIENTS_PERIOD_DAYS,
};

use super::{open_test_service, open_test_service_with_session, read_http_request, write_http_response};

#[test]
fn test_birthday_normalization_and_window_matching() {
    assert_eq!(normalize_birthday_opt(""), None);
    assert_eq!(normalize_birthday_opt("   "), None);
    assert_eq!(normalize_birthday_opt("0001-01-01"), None);
    assert_eq!(normalize_birthday_opt("0001-01-01T00:00:00Z"), None);
    assert_eq!(normalize_birthday_opt("0000-00-00"), None);
    assert_eq!(
        normalize_birthday_opt(" 1990-05-15 "),
        Some("1990-05-15".to_string())
    );

    let may15 = NaiveDate::from_ymd_opt(2026, 5, 15).unwrap();
    // Exact day = 0 days away -> true for window >= 1, false for 0 (disabled)
    assert!(is_birthday_within_days("1990-05-15", may15, 1));
    assert!(is_birthday_within_days("1990-05-15", may15, 7));
    assert!(!is_birthday_within_days("1990-05-15", may15, 0));

    // Boundary inclusivity [0..=N]
    assert!(is_birthday_within_days("1985-05-22", may15, 7));
    assert!(!is_birthday_within_days("1985-05-23", may15, 7));
    // Yesterday is ~364 days away, not within 7
    assert!(!is_birthday_within_days("1985-05-14", may15, 7));

    // Dec -> Jan year rollover
    let dec29 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    assert!(is_birthday_within_days("1993-01-03", dec29, 7));
    assert!(!is_birthday_within_days("1993-01-03", dec29, 4));
    assert!(is_birthday_within_days("1993-01-05", dec29, 7));
    assert!(!is_birthday_within_days("1993-01-06", dec29, 7));

    // Leap day Feb 29 handled safely on both non-leap and leap years
    let feb27_non_leap = NaiveDate::from_ymd_opt(2026, 2, 27).unwrap();
    assert!(is_birthday_within_days("1992-02-29", feb27_non_leap, 1));
    assert!(!is_birthday_within_days("1992-02-29", feb27_non_leap, 0));
    let mar01_non_leap = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
    assert!(!is_birthday_within_days("1992-02-29", mar01_non_leap, 7));

    let feb28_leap = NaiveDate::from_ymd_opt(2028, 2, 28).unwrap();
    assert!(is_birthday_within_days("1992-02-29", feb28_leap, 1));

    // Sentinel and malformed dates never match
    assert!(!is_birthday_within_days("0001-01-01", may15, 365));
    assert!(!is_birthday_within_days("not-a-date", may15, 365));
}

#[test]
fn test_conference_notifications_serde_and_v7_to_v8_migration() {
    let omitted: ConferenceResponseV2 =
        serde_json::from_str(r#"{"id":"c1","name":"Group"}"#).unwrap();
    assert!(omitted.notifications_enabled);

    let explicit_null: ConferenceResponseV2 =
        serde_json::from_str(r#"{"id":"c2","name":"Group","notifications_enabled":null}"#).unwrap();
    assert!(explicit_null.notifications_enabled);

    let explicit_false: ConferenceResponseV2 =
        serde_json::from_str(r#"{"id":"c3","name":"Group","notifications_enabled":false}"#)
            .unwrap();
    assert!(!explicit_false.notifications_enabled);

    // Simulate an existing v7 database and verify clean migration to v8.
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("migrate_v7_to_v8.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                router_url TEXT NOT NULL,
                rest_url TEXT NOT NULL,
                login TEXT NOT NULL,
                password_md5 TEXT,
                agent_id TEXT NOT NULL,
                user_display_name TEXT NOT NULL,
                token TEXT NOT NULL,
                remember_me INTEGER NOT NULL DEFAULT 1
            );
            CREATE TABLE agents (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                avatar_url TEXT
            );
            CREATE TABLE chats (
                chat_key TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                target_id TEXT NOT NULL,
                line_id TEXT,
                user_id TEXT,
                title TEXT NOT NULL,
                subtitle TEXT NOT NULL,
                avatar_url TEXT,
                last_message_id TEXT,
                last_message_text TEXT NOT NULL,
                last_message_time TEXT,
                unread_count INTEGER NOT NULL DEFAULT 0,
                pinned_position INTEGER
            );
            INSERT INTO chats (chat_key, kind, target_id, title, subtitle, last_message_text)
            VALUES ('conf:legacy', 'conference', 'legacy', 'Legacy', 'Конференция', '');
            PRAGMA user_version = 7;",
        )
        .unwrap();
    }

    let store = LocalStore::open(&db_path).unwrap();
    let chats = store.load_chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert!(chats[0].notifications_enabled);
    assert_eq!(chats[0].birthday, None);
    assert!(store.load_session_endpoints().unwrap().is_empty());
    assert!(store.load_cached_active_sessions().unwrap().is_empty());
    drop(store);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let ver: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(ver, 8);
}

#[test]
fn test_presence_encode_and_parse_auto_attribute() {
    let manual = encode_presence("st-1", 1, "5.5.6.2489");
    assert!(manual.contains(r#"auto="false""#));
    assert!(manual.contains(r#"can_accept_call="0""#));
    assert!(manual.contains(r#"can_accept_rda="0""#));

    let auto_away = encode_presence_with_auto("st-2", 2, "5.5.6.2489", true);
    assert!(auto_away.contains(r#"value="2""#));
    assert!(auto_away.contains(r#"auto="true""#));
    assert!(auto_away.contains(r#"can_accept_call="0""#));
    assert!(auto_away.contains(r#"can_accept_rda="0""#));

    let parsed_true = parse_stanza_frame(&auto_away);
    assert!(matches!(
        parsed_true.as_slice(),
        [XmppStanza::Presence(p)] if p.status_value == Some(2) && p.is_auto
    ));

    let parsed_one = parse_stanza_frame(
        r#"<presence from="u-1@xmpp.test/desk" type="available"><x xmlns="jabber:client" value="2" auto="1"/></presence>"#,
    );
    assert!(matches!(
        parsed_one.as_slice(),
        [XmppStanza::Presence(p)] if p.is_auto
    ));

    let parsed_false = parse_stanza_frame(&manual);
    assert!(matches!(
        parsed_false.as_slice(),
        [XmppStanza::Presence(p)] if !p.is_auto
    ));
}

#[test]
fn test_conference_set_options_patch_and_xmpp_own_agent_guard() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let captured = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let captured_srv = captured.clone();

        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, body) = read_http_request(&mut sock).await;
                let first_line = headers.lines().next().unwrap_or("").to_string();
                let body_str = String::from_utf8_lossy(&body).to_string();
                captured_srv
                    .lock()
                    .unwrap()
                    .push((first_line, body_str.clone()));
                let enabled = !body_str.contains("\r\n\r\nfalse")
                    && !body_str.contains("\n\nfalse");
                let resp = format!(r#"{{"id":"conf-42","notifications_enabled":{enabled}}}"#);
                write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("conf_notif.db");
        let session = SessionState {
            router_url: base_url.clone(),
            rest_url: base_url.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok-conf".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, _secrets) = open_test_service_with_session(&db_path, &session);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            store
                .upsert_chats(&[crate::ChatSummary {
                    chat_key: "conf:conf-42".to_string(),
                    kind: crate::ChatKind::Conference,
                    target_id: "conf-42".to_string(),
                    line_id: None,
                    user_id: None,
                    title: "Тест".to_string(),
                    subtitle: "Конференция".to_string(),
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
                    member_count: Some(3),
                    unread_count: 0,
                    pinned_position: None,
                    xmpp_domain: Some("xmpp.test".to_string()),
                    notifications_enabled: true,
                    birthday: None,
                }])
                .unwrap();
        }

        let effective = svc
            .set_conference_notifications("conf:conf-42", false)
            .await
            .unwrap();
        assert!(!effective);
        let chats = svc.load_cached_chats().unwrap();
        assert!(!chats[0].notifications_enabled);

        let reqs = captured.lock().unwrap().clone();
        assert!(reqs[0].0.starts_with("PATCH /v2/conference/?id=conf-42"));
        assert!(reqs[0].1.contains("is_notifications_enabled"));
        assert!(reqs[0].1.contains("false"));

        // Verify XMPP encoder shape and incoming own-agent guard.
        let xml_foreign = encode_conference_set_options(
            "conf-42@conference.xmpp.test",
            "s-1",
            "other-agent",
            "conf-42",
            true,
        );
        assert!(xml_foreign.contains(r#"type="groupchat""#));
        assert!(xml_foreign.contains(r#"subtype="set_options""#));
        assert!(xml_foreign.contains("<notifications_enabled>true</notifications_enabled>"));

        let stanzas_foreign = parse_stanza_frame(&xml_foreign);
        let XmppStanza::Message(msg_foreign) = &stanzas_foreign[0] else {
            panic!("expected message stanza");
        };
        assert_eq!(
            svc.handle_incoming_conference_set_options("me-1", "xmpp.test", msg_foreign)
                .unwrap(),
            None
        );
        // Must remain false because sender was another agent!
        assert!(!svc.load_cached_chats().unwrap()[0].notifications_enabled);

        let xml_own = encode_conference_set_options(
            "conf-42@conference.xmpp.test",
            "s-2",
            "me-1",
            "conf-42",
            true,
        );
        let xml_full = encode_conference_set_options_full(
            "conf-42@conference.xmpp.test",
            "s-full",
            "me-1",
            "conf-42",
            &ConferenceOptionsPayload {
                notifications_enabled: false,
                allow_view_full_history: Some(true),
                allow_add_members_by_members: Some(false),
                access_by_public_link: Some(true),
                public_conference_id: Some("pub-123".to_string()),
                public_link: Some("https://connect.test/join?a=1&b=2".to_string()),
            },
        );
        assert!(xml_full.contains("<allow_view_full_history>1</allow_view_full_history>"));
        assert!(xml_full.contains("<allow_add_members_by_members>0</allow_add_members_by_members>"));
        assert!(xml_full.contains("<access_by_public_link>1</access_by_public_link>"));
        assert!(xml_full.contains("<public_conference_id>pub-123</public_conference_id>"));
        assert!(xml_full.contains("<public_link>https://connect.test/join?a=1&amp;b=2</public_link>"));
        assert!(xml_full.contains("<notifications_enabled>false</notifications_enabled>"));

        let stanzas_own = parse_stanza_frame(&xml_own);
        let XmppStanza::Message(msg_own) = &stanzas_own[0] else {
            panic!("expected message stanza");
        };
        assert_eq!(
            svc.handle_incoming_conference_set_options("me-1", "xmpp.test", msg_own)
                .unwrap(),
            Some(("conf:conf-42".to_string(), true))
        );
        assert!(svc.load_cached_chats().unwrap()[0].notifications_enabled);
    });
}

#[test]
fn test_session_endpoints_persisted_across_restart_and_prelogin_route() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let base_srv = base_url.clone();

        tokio::spawn(async move {
            for _ in 0..5 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                let resp = if first.contains("/v1/connect/") {
                    format!(
                        r#"{{"rest":"{base_srv}","rda":"https://rda-prelogin.example.com:443/"}}"#
                    )
                } else if first.contains("/v1/auth/login/") {
                    r#"{"agent_id":"me-1","token":"tok-ep"}"#.to_string()
                } else {
                    r#"{
                        "session_id": "sid-ep",
                        "servers": {
                            "fs": [{"host": "fs.example.com", "protocol": "http", "secure": true}],
                            "xmpp": {"endpoints": [{"host": "xmpp.example.com", "port": 5222, "protocol": "ws", "secure": true}], "password": "xp"},
                            "media": {"endpoints": [{"host": "media.example.com", "port": 8443, "secure": true}]},
                            "rda": [{"host": "rda.example.com", "port": 443, "secure": true}],
                            "vcs": [{"host": "vcs.example.com", "port": 443, "secure": true}],
                            "noip": [{"host": "noip.example.com", "port": 9000, "secure": false}],
                            "tunnel": [{"host": "tunnel.example.com", "port": 443, "secure": true}],
                            "log": [{"host": "log.example.com", "port": 443, "secure": true}]
                        },
                        "user": {"agent": {"id": "me-1", "login": "me@example.com"}}
                    }"#.to_string()
                };
                write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("endpoints_persist.db");

        // Pre-login route resolution includes returned rest & rda hosts.
        let prelogin_svc = open_test_service(&db_path);
        let prelogin_targets = prelogin_svc
            .collect_diagnostic_targets_with_login(Some(&base_url), Some("me@example.com"))
            .await;
        assert!(
            prelogin_targets
                .iter()
                .any(|t| t.host == "rda-prelogin.example.com"),
            "pre-login route discovery should include RDA host: {prelogin_targets:?}"
        );

        // Login persists full servers.* endpoints in SQLite.
        let secrets = Arc::new(MemorySecretStore::new());
        let svc1 = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();
        svc1.login(&base_url, "me@example.com", "pw", true)
            .await
            .unwrap();
        drop(svc1);

        // Reopen fresh ConnectService (simulating app restart with empty in-memory cache).
        let svc2 = ConnectService::open_with_secret_store(&db_path, secrets).unwrap();
        let restored = svc2.collect_diagnostic_targets(Some(&base_url));
        for expected in [
            "media.example.com",
            "rda.example.com",
            "vcs.example.com",
            "noip.example.com",
            "tunnel.example.com",
            "log.example.com",
        ] {
            assert!(
                restored.iter().any(|t| t.host == expected),
                "expected persisted endpoint {expected} after restart, got: {restored:?}"
            );
        }
    });
}

#[test]
fn test_clients_period_days_and_birthday_persistence_on_sync() {
    assert_eq!(DEFAULT_CLIENTS_PERIOD_DAYS, 60);
    assert_eq!(normalize_clients_period_days(7), 7);
    assert_eq!(normalize_clients_period_days(30), 30);
    assert_eq!(normalize_clients_period_days(60), 60);
    assert_eq!(normalize_clients_period_days(90), 90);
    assert_eq!(normalize_clients_period_days(15), 60);
    assert_eq!(normalize_clients_period_days(0), 60);

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let lines_queries = Arc::new(Mutex::new(Vec::<String>::new()));
        let lines_queries_srv = lines_queries.clone();

        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                let resp = if first.contains("/v2/list/contacts/") {
                    r#"{
                        "colleagues": [
                            {"agent": {"id": "u-bday", "name": "Анна", "surname": "Петрова", "birthday": "1991-07-20"}},
                            {"agent": {"id": "u-sentinel", "name": "Иван", "surname": "Сидоров", "birthday": "0001-01-01"}}
                        ],
                        "business_contacts": [],
                        "conferences": [
                            {"id": "c-muted", "name": "Тихая", "notifications_enabled": false}
                        ]
                    }"#
                } else {
                    lines_queries_srv.lock().unwrap().push(first);
                    r#"{"received": [], "provided": []}"#
                };
                write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("period_bday.db");
        let session = SessionState {
            router_url: base_url.clone(),
            rest_url: base_url.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok-pb".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, _secrets) = open_test_service_with_session(&db_path, &session);
        assert_eq!(svc.clients_period_days(), 60);

        let chats = svc.sync_chats().await.unwrap();
        let bday_chat = chats.iter().find(|c| c.target_id == "u-bday").unwrap();
        assert_eq!(bday_chat.birthday.as_deref(), Some("1991-07-20"));
        let sentinel_chat = chats.iter().find(|c| c.target_id == "u-sentinel").unwrap();
        assert_eq!(sentinel_chat.birthday, None);
        let muted_conf = chats.iter().find(|c| c.target_id == "c-muted").unwrap();
        assert!(!muted_conf.notifications_enabled);

        assert_eq!(svc.set_clients_period_days(90), 90);
        svc.sync_chats().await.unwrap();

        let queries = lines_queries.lock().unwrap().clone();
        assert!(queries[0].contains("period=60"), "first query: {:?}", queries[0]);
        assert!(queries[1].contains("period=90"), "second query: {:?}", queries[1]);
    });
}

#[test]
fn test_active_sessions_cache_redacts_tokens_and_loads_offline() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");

        tokio::spawn(async move {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let _ = read_http_request(&mut sock).await;
            let resp = r#"[
                {"token":"secret-tok-1","session_id":"sid-1","device_name":"PC-Office","location_name":"Москва","app_type":1},
                {"token":"secret-tok-2","session_id":"sid-2","device_name":"iPhone","location_name":"Москва","app_type":4}
            ]"#;
            write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("sessions_cache.db");
        let session = SessionState {
            router_url: base_url.clone(),
            rest_url: base_url.clone(),
            login: "me@example.com".to_string(),
            agent_id: "me-1".to_string(),
            session_id: "sid-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "secret-tok-1".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, secrets) = open_test_service_with_session(&db_path, &session);
        let live = svc.fetch_active_sessions().await.unwrap();
        assert_eq!(live.len(), 2);
        assert_eq!(live[1].token, "secret-tok-2");

        // Verify SQLite never persists live session tokens in plaintext.
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let raw_json: String = conn
            .query_row(
                "SELECT active_sessions_json FROM session WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!raw_json.contains("secret-tok-1"));
        assert!(!raw_json.contains("secret-tok-2"));
        assert!(raw_json.contains("PC-Office"));
        assert!(raw_json.contains("iPhone"));
        drop(conn);

        // Fresh service loads cached sessions offline with scrubbed tokens.
        secrets
            .set_session_secrets(
                svc.secret_account(),
                &SessionSecrets {
                    token: "secret-tok-1".to_string(),
                    xmpp_password: None,
                },
            )
            .unwrap();
        let svc2 = ConnectService::open_with_secret_store(&db_path, secrets).unwrap();
        let cached = svc2.load_cached_active_sessions().unwrap();
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().all(|s| s.token.is_empty()));
        assert_eq!(cached[1].device_name, "iPhone");

        // Single-device prune removes only the terminated session_id from SQLite cache.
        svc2.prune_cached_active_session("sid-2").await.unwrap();
        let after_prune = svc2.load_cached_active_sessions().unwrap();
        assert_eq!(after_prune.len(), 1);
        assert_eq!(after_prune[0].session_id, "sid-1");
    });
}
