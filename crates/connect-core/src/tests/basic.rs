use crate::models::{ContactsListsResponseV2, LoginResponse, MessageResponseV2};
use crate::*;

#[test]
fn test_md5_hex_matches_standard() {
    assert_eq!(md5_hex("123456"), "e10adc3949ba59abbe56e057f20f883e");
    assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
}

#[test]
fn test_normalize_base_url() {
    assert_eq!(
        normalize_base_url("https://router.1c-connect.com").unwrap(),
        "https://router.1c-connect.com/"
    );
    assert_eq!(
        normalize_base_url("router.1c-connect.com").unwrap(),
        "https://router.1c-connect.com/"
    );
    assert_eq!(
        normalize_base_url("https://api.1c-connect.com/").unwrap(),
        "https://api.1c-connect.com/"
    );
    assert!(normalize_base_url("   ").is_err());
}

#[test]
fn test_parse_login_and_contacts_json() {
    let login_json = r#"{
        "agent_id": "a1b2c3d4",
        "created_at": "2026-12-21T10:00:00Z",
        "deleted_at": null,
        "token": "tok_secret_123"
    }"#;
    let parsed: LoginResponse = serde_json::from_str(login_json).unwrap();
    assert_eq!(parsed.agent_id, "a1b2c3d4");
    assert_eq!(parsed.token, "tok_secret_123");

    let contacts_json = r#"{
        "colleagues": [{
            "agent": {
                "id": "u-1",
                "login": "ivanov@example.com",
                "name": "Иван",
                "surname": "Иванов",
                "patronymic": "Петрович",
                "post": "Разработчик"
            },
            "last_message": {
                "id": "m-1",
                "author_id": "u-1",
                "message": "Привет!",
                "time": "2026-12-21T12:34:56Z",
                "read_time": null,
                "state": "sent",
                "type": 1
            },
            "unread_count": 3
        }],
        "business_contacts": [],
        "conferences": [{
            "id": "c-1",
            "name": "Общий чат",
            "unread_count": 0
        }]
    }"#;
    let contacts: ContactsListsResponseV2 = serde_json::from_str(contacts_json).unwrap();
    assert_eq!(contacts.colleagues.len(), 1);
    assert_eq!(contacts.colleagues[0].agent.display_name(), "Иванов Иван Петрович");
    assert_eq!(contacts.colleagues[0].unread_count, 3);
    assert_eq!(contacts.conferences.len(), 1);
    assert_eq!(contacts.conferences[0].name, "Общий чат");
}

#[test]
fn test_message_preview_fallback() {
    let json = r#"{
        "id": "m-2",
        "author_id": "u-2",
        "message": "",
        "time": "2026-12-21T12:35:00Z",
        "state": "delivered",
        "type": 2,
        "file_info": { "name": "report.pdf" }
    }"#;
    let msg: MessageResponseV2 = serde_json::from_str(json).unwrap();
    assert_eq!(msg.preview_text(), "[Файл: report.pdf]");
}

#[test]
fn test_service_smoke_validation() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("smoke.db");
    let svc = super::open_test_service(&db_path);
    assert!(svc.load_saved_session().unwrap().is_none());
    assert!(svc.load_cached_chats().unwrap().is_empty());

    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt
        .block_on(svc.login(DEFAULT_ROUTER_URL, "", "secret", false))
        .unwrap_err();
    assert!(matches!(err, ConnectError::EmptyLogin));
    assert!(err.user_message_ru().contains("логин"));
}

#[test]
fn test_parse_limit_timeout_and_auth_failure_classification() {
    assert_eq!(api::parse_limit_timeout(r#"{"limit_timeout":42}"#), 42);
    assert_eq!(api::parse_limit_timeout(r#"{"limit_timeout":"15"}"#), 15);
    assert_eq!(api::parse_limit_timeout(r#"{"limit_timeout":0}"#), 60);
    assert_eq!(api::parse_limit_timeout(r#"{"limit_timeout":-5}"#), 60);
    assert_eq!(api::parse_limit_timeout(r#"{"retry_after":99}"#), 60);
    assert_eq!(api::parse_limit_timeout("not json"), 60);

    assert!(ConnectError::WrongPassword.is_auth_failure());
    assert!(ConnectError::TokenExpired.is_auth_failure());
    assert!(ConnectError::RateLimited(10).is_auth_failure());
    assert!(!ConnectError::Network("timeout".to_string()).is_auth_failure());
    assert!(!ConnectError::Storage("disk".to_string()).is_auth_failure());
}

#[test]
fn test_parse_json_error_with_cyrillic_does_not_panic() {
    // Regression: the old implementation sliced the string by byte index,
    // which panicked when byte 200 fell inside a multibyte Cyrillic char.
    let mut bad = String::from("{\"error\":\"");
    bad.push_str(&"Ошибка сервера ".repeat(30));
    assert!(bad.len() > 200);
    let err = ConnectApiClient::parse_json::<LoginResponse>(&bad).unwrap_err();
    assert!(matches!(err, ConnectError::Deserialization(_)));
    assert!(err.user_message_ru().contains("формат ответа"));
}

#[test]
fn test_is_audio_attachment_blocks_dangerous_extensions() {
    let base = ChatMessage {
        id: "m-audio".to_string(),
        chat_key: "p2p:u-1".to_string(),
        author_id: "u-1".to_string(),
        author_name: "User".to_string(),
        author_avatar_url: None,
        text: String::new(),
        raw_message: None,
        time: "2026-12-22T09:00:00Z".to_string(),
        read_time: None,
        state: "delivered".to_string(),
        msg_type: 70,
        is_outgoing: false,
        file_id: Some("f-1".to_string()),
        file_name: Some("payload.exe".to_string()),
        file_url: None,
        file_size: Some(1024),
        local_path: None,
        is_edited: false,
        is_pinned: false,
        reply_to_id: None,
        reply_preview: None,
        forward_from: None,
        reactions: Vec::new(),
        preview_url: None,
        audio_duration: Some(10),
    };
    assert!(!base.is_audio_attachment(), "dangerous extension must never be treated as audio");

    let voice = ChatMessage {
        file_name: Some("voice.ogg".to_string()),
        audio_duration: None,
        ..base
    };
    assert!(voice.is_audio_attachment());
}

#[test]
fn test_forward_legacy_quote_format_and_no_duplication() {
    let formatted = format_legacy_forward_text(
        "Иванов Иван",
        "2026-12-22T09:10:00Z",
        "нужно настроить доступ",
        "",
    );
    assert!(formatted.starts_with("====================\nПереслано от Иванов Иван ["));
    assert!(formatted.contains("\nнужно настроить доступ\n===================="));
    assert_eq!(strip_legacy_forward_comment(&formatted), "");
    assert_eq!(
        extract_legacy_forward_body(&formatted).as_deref(),
        Some("нужно настроить доступ")
    );

    let with_comment = format_legacy_forward_text(
        "Иванов Иван",
        "2026-12-22T09:10:00Z",
        "нужно настроить доступ",
        "Посмотри, пожалуйста",
    );
    assert_eq!(
        strip_legacy_forward_comment(&with_comment),
        "Посмотри, пожалуйста"
    );
    assert_eq!(
        extract_legacy_forward_body(&with_comment).as_deref(),
        Some("нужно настроить доступ")
    );

    // Forwarding an already-forwarded legacy body must not nest separators.
    let re_forwarded = format_legacy_forward_text(
        "Петров Пётр",
        "2026-12-22T10:00:00Z",
        &with_comment,
        "",
    );
    assert_eq!(
        extract_legacy_forward_body(&re_forwarded).as_deref(),
        Some("нужно настроить доступ")
    );
    assert_eq!(strip_legacy_forward_comment(&re_forwarded), "");
}

#[test]
fn test_buhphone_xml_parsing_and_deleted_message_state() {
    let raw_file_xml = "<buhphone><from>00000000-0000-0000-0000-000000000042</from><filename>Screenshot_20261222_141030_mobile_app.jpg</filename><filesize>648463</filesize></buhphone>";
    let parsed = parse_buhphone_message_xml(raw_file_xml).expect("should parse buhphone xml");
    assert_eq!(
        parsed.filename.as_deref(),
        Some("Screenshot_20261222_141030_mobile_app.jpg")
    );
    assert_eq!(parsed.filesize, Some(648463));
    assert_eq!(parsed.comment, None);
    assert_eq!(
        sanitize_buhphone_preview(raw_file_xml, None),
        "[Файл: Screenshot_20261222_141030_mobile_app.jpg]"
    );

    let with_comment = "<buhphone><filename>doc.pdf</filename><filesize>1234</filesize><comment>Смотри скрин</comment></buhphone>";
    assert_eq!(
        sanitize_buhphone_preview(with_comment, None),
        "Смотри скрин"
    );
    assert!(parse_buhphone_message_xml("<buhphone>broken").is_none());

    // Self-healing of already-cached raw XML + soft-delete in SQLite
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("buhphone_soft_delete.db");
    let mut store = LocalStore::open(&db_path).unwrap();
    let chat = ChatSummary {
        chat_key: "p2p:u-2".to_string(),
        kind: ChatKind::P2P,
        target_id: "u-2".to_string(),
        line_id: None,
        user_id: None,
        title: "Peer".to_string(),
        subtitle: String::new(),
        avatar_url: None,
        last_message_id: Some("m-1".to_string()),
        last_message_text: raw_file_xml.to_string(),
        last_message_time: Some("2026-12-22T10:00:00Z".to_string()),
        last_message_author_id: Some("u-2".to_string()),
        last_message_author_name: Some("Peer".to_string()),
        last_message_is_outgoing: false,
        last_message_read_time: None,
        last_read_message_id: None,
        last_message_type: Some(70),
        last_message_raw: Some(raw_file_xml.to_string()),
        member_count: None,
        unread_count: 0,
        pinned_position: None,
        xmpp_domain: None,
        notifications_enabled: true,
        birthday: None,
    };
    store.upsert_chats(&[chat]).unwrap();
    store
        .upsert_messages(&[ChatMessage {
            id: "m-1".to_string(),
            chat_key: "p2p:u-2".to_string(),
            author_id: "u-2".to_string(),
            author_name: "Peer".to_string(),
            author_avatar_url: None,
            text: raw_file_xml.to_string(),
            raw_message: Some(raw_file_xml.to_string()),
            time: "2026-12-22T10:00:00Z".to_string(),
            read_time: None,
            state: "delivered".to_string(),
            msg_type: 70,
            is_outgoing: false,
            file_id: Some("f-1".to_string()),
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

    let loaded_chats = store.load_chats().unwrap();
    assert_eq!(
        loaded_chats[0].last_message_text,
        "[Файл: Screenshot_20261222_141030_mobile_app.jpg]"
    );
    let loaded_msgs = store.load_messages("p2p:u-2").unwrap();
    assert_eq!(loaded_msgs[0].text, "");
    assert_eq!(
        loaded_msgs[0].file_name.as_deref(),
        Some("Screenshot_20261222_141030_mobile_app.jpg")
    );
    assert_eq!(loaded_msgs[0].file_size, Some(648463));

    // Soft-delete preserves row with state = "D" and updates chat preview.
    store.delete_message("p2p:u-2", "m-1").unwrap();
    let after_del = store.load_messages("p2p:u-2").unwrap();
    assert_eq!(after_del.len(), 1);
    assert!(after_del[0].is_deleted());
    assert_eq!(after_del[0].text, "");
    assert!(after_del[0].file_id.is_none());
    let after_chats = store.load_chats().unwrap();
    assert_eq!(after_chats[0].last_message_text, "Сообщение удалено");
}

#[test]
fn test_is_dangerous_extension_trailing_dots_and_windows_vectors() {
    for bad in [
        "evil.exe. .",
        "payload.exe ",
        "payload.exe.",
        "backdoor.msc",
        "phish.url",
        "mount.iso",
        "shortcut.lnk",
        "installer.msix",
        "script.ps2",
        "helper.pyw",
        "shell.sh",
        "invoice.exe\u{202E}",
        "invoice.e\u{202E}xe",
        "doc\u{2066}.bat",
        "run.ps1\u{200F}",
        "evil.cmd\u{0000}",
    ] {
        assert!(
            is_dangerous_extension(std::path::Path::new(bad)),
            "expected {bad:?} to be blocked"
        );
    }
    assert!(!is_dangerous_extension(std::path::Path::new("voice.ogg")));
    assert!(!is_dangerous_extension(std::path::Path::new("document.pdf.")));

    // expected_ticket_file_path must strip BiDi control chars so RLO-spoofed names are neutralized
    let spoofed = TicketFile {
        id: "f-1".to_string(),
        ticket_id: "tk-1".to_string(),
        name: "invoice.e\u{202E}xe".to_string(),
        ..Default::default()
    };
    let sanitized_path = expected_ticket_file_path(std::path::Path::new("dl"), &spoofed);
    let sanitized_name = sanitized_path.file_name().unwrap().to_str().unwrap();
    assert!(!sanitized_name.contains('\u{202E}'));
    assert!(is_dangerous_extension(&sanitized_path));
}

#[test]
#[ignore = "Requires direct internet connectivity to router.1c-connect.com:443"]
fn test_live_router_endpoint_reachable() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let api = ConnectApiClient::new().unwrap();
    let res = rt.block_on(api.resolve_route(
        DEFAULT_ROUTER_URL,
        "nonexistent_rustconnect_probe_99999@example.invalid",
    ));
    match res {
        Err(ConnectError::WrongLogin) => {}
        other => panic!("Expected WrongLogin (HTTP 404) from live router, got: {other:?}"),
    }
}
