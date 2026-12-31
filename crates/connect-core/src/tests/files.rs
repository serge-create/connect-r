use crate::models::ServersResponse;
use crate::*;
use super::{header_value, read_http_request, write_http_response};

#[test]
fn test_fs_base_url_from_auth_session_servers() {
    let https_json = r#"{
        "fs": [
            {"domain": "fs", "host": "fs.example.com", "port": 8443, "url": "/storage/", "protocol": "HTTP", "secure": true},
            {"host": "backup.example.com", "url": "/", "protocol": "HTTP", "secure": false}
        ]
    }"#;
    let servers: ServersResponse = serde_json::from_str(https_json).unwrap();
    assert_eq!(
        fs_base_url(&servers).as_deref(),
        Some("https://fs.example.com/storage/")
    );

    let http_loopback_json =
        r#"{"fs":[{"host":"127.0.0.1:8080","url":"/files","protocol":"http","secure":false}]}"#;
    let servers: ServersResponse = serde_json::from_str(http_loopback_json).unwrap();
    assert_eq!(
        fs_base_url(&servers).as_deref(),
        Some("http://127.0.0.1:8080/files/")
    );

    // Non-loopback host with secure=false must be rejected (AUTH-03).
    let http_remote_json =
        r#"{"fs":[{"host":"fs.local:8080","url":"/files","protocol":"http","secure":false}]}"#;
    let servers: ServersResponse = serde_json::from_str(http_remote_json).unwrap();
    assert_eq!(fs_base_url(&servers), None);

    let servers: ServersResponse = serde_json::from_str(r#"{"fs":[]}"#).unwrap();
    assert_eq!(fs_base_url(&servers), None);

    let servers: ServersResponse =
        serde_json::from_str(r#"{"fs":[{"host":"h","url":"/","protocol":"TCP"}]}"#).unwrap();
    assert_eq!(fs_base_url(&servers), None);
}

#[test]
fn test_uploaded_file_deserializes_server_response() {
    let json = r#"{
        "id": "transfer-1",
        "url": "https://fs.example.com/dl/f-1",
        "size": 12345,
        "file": "f-1",
        "preview_url": "ignored"
    }"#;
    let parsed: UploadedFile = serde_json::from_str(json).unwrap();
    assert_eq!(parsed.transfer_id, "transfer-1");
    assert_eq!(parsed.file_id, "f-1");
    assert_eq!(parsed.url, "https://fs.example.com/dl/f-1");
    assert_eq!(parsed.size, 12345);
}

#[test]
fn test_send_file_checks_then_uploads_multipart_and_persists_attachment() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let check_bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let check_bodies_srv = check_bodies.clone();
        type RecordedRequests = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
        let upload_reqs: RecordedRequests = Arc::new(Mutex::new(Vec::new()));
        let upload_reqs_srv = upload_reqs.clone();
        let upload_count = Arc::new(AtomicUsize::new(0));
        let upload_count_srv = upload_count.clone();

        let server = tokio::spawn(async move {
            for _ in 0..20 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();

                if first.starts_with("POST /v1/connect/") {
                    let json = format!(r#"{{"rda":"{base_srv}","rest":"{base_srv}"}}"#);
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/login/") {
                    let json = r#"{"agent_id":"me-1","token":"tok-file"}"#;
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/session/") {
                    let port = addr.port();
                    let json = format!(
                        r#"{{"session_id":"s-1","servers":{{"fs":[{{"domain":"fs","host":"127.0.0.1:{port}","port":{port},"url":"/","protocol":"http","secure":false}}]}},"user":{{"agent":{{"id":"me-1","login":"user@example.com","name":"Сергей","surname":"Иванов"}}}}}}"#
                    );
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("GET /v2/list/contacts/") {
                    let json = r#"{"colleagues":[{"agent":{"id":"u-2","login":"petrov@example.com","name":"Пётр","surname":"Петров","post":"Инженер"},"last_message":{"id":"m-1","author_id":"u-2","message":"Привет!","time":"2026-12-21T10:01:00Z","state":"delivered","type":1},"unread_count":1}],"business_contacts":[],"conferences":[]}"#;
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("GET /v2/list/lines/") {
                    write_http_response(&mut sock, "200 OK", "application/json", b"{\"provided\":[],\"received\":[]}").await;
                } else if first.starts_with("POST /app/api/v1/check/") {
                    if let Some(auth) = header_value(&headers, "authorization") {
                        assert_eq!(auth, "Bearer tok-file");
                    } else {
                        panic!("missing auth header on check: {headers}");
                    }
                    check_bodies_srv.lock().unwrap().push(body);
                    // 404 -> server does not have the file yet; upload is required.
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                } else if first.starts_with("POST /app/api/v1/upload/binary/") {
                    upload_count_srv.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        header_value(&headers, "authorization"),
                        Some("Bearer tok-file")
                    );
                    upload_reqs_srv.lock().unwrap().push((headers, body));
                    let url = format!("{base_srv}direct/f-1");
                    let json = format!(
                        r#"{{"id":"ft-1","url":"{url}","size":11,"file":"f-1"}}"#
                    );
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("upload.db");
        let svc = super::open_test_service(&db_path);
        let session = svc
            .login(&base, "user@example.com", "secret123", true)
            .await
            .unwrap();
        assert_eq!(session.fs_url, base);
        let chats = svc.sync_chats().await.unwrap();
        assert_eq!(chats.len(), 1);

        let file_path = dir.path().join("report.txt");
        let content = b"hello rust!";
        tokio::fs::write(&file_path, content).await.unwrap();

        let msgs = svc
            .send_file(&chats[0], &file_path, "Комментарий к файлу")
            .await
            .unwrap();
        assert_eq!(msgs.len(), 1);
        let msg = &msgs[0];
        assert_eq!(msg.text, "Комментарий к файлу");
        assert_eq!(msg.state, "sent");
        assert_eq!(msg.msg_type, 70);
        assert!(msg.is_outgoing);
        assert_eq!(msg.file_id.as_deref(), Some("f-1"));
        assert_eq!(msg.file_name.as_deref(), Some("report.txt"));
        assert_eq!(msg.file_url.as_deref(), Some(format!("{base}direct/f-1").as_str()));
        assert_eq!(msg.file_size, Some(11));
        assert_eq!(
            msg.local_path.as_deref(),
            Some(file_path.to_string_lossy().as_ref())
        );

        // Check request JSON contract
        let check_bodies = check_bodies.lock().unwrap();
        assert_eq!(check_bodies.len(), 1);
        let check: serde_json::Value = serde_json::from_slice(&check_bodies[0]).unwrap();
        assert_eq!(check["id"], msg.id);
        assert_eq!(check["name"], "report.txt");
        assert_eq!(check["hash"], md5_hex("hello rust!"));
        assert_eq!(check["file_type"], "binary");
        assert_eq!(check["type"], "colleague");
        assert_eq!(check["to"], "u-2");
        assert!(check["line_id"].is_null());
        assert_eq!(check["comment"], "Комментарий к файлу");
        assert!(check["mentions"].as_array().unwrap().is_empty());

        // Multipart upload contract
        assert_eq!(upload_count.load(Ordering::SeqCst), 1);
        let upload_reqs = upload_reqs.lock().unwrap();
        assert_eq!(upload_reqs.len(), 1);
        let (headers, body) = &upload_reqs[0];
        let ctype = header_value(headers, "content-type").unwrap_or("");
        assert!(ctype.starts_with("multipart/form-data; boundary="), "{ctype}");
        let body_text = String::from_utf8_lossy(body);
        for needle in [
            "name=\"id\"",
            &msg.id,
            "name=\"to\"",
            "u-2",
            "name=\"md5\"",
            &md5_hex("hello rust!"),
            "name=\"name\"",
            "report.txt",
            "name=\"type\"",
            "colleague",
            "name=\"auto_done\"",
            "false",
            "name=\"mentions\"",
            "[]",
            "name=\"comment\"",
            "Комментарий к файлу",
            "name=\"data\"; filename=\"report.txt\"",
            "hello rust!",
        ] {
            assert!(body_text.contains(needle), "missing {needle:?} in multipart: {body_text}");
        }

        // Cache survives service/DB reopen and includes attachment columns
        let svc2 = super::open_test_service(&db_path);
        let cached = svc2.load_cached_messages("p2p:u-2").unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].file_id.as_deref(), Some("f-1"));
        assert_eq!(cached[0].file_name.as_deref(), Some("report.txt"));
        assert_eq!(cached[0].file_url.as_deref(), Some(format!("{base}direct/f-1").as_str()));
        assert_eq!(cached[0].file_size, Some(11));
        assert_eq!(
            cached[0].local_path.as_deref(),
            Some(file_path.to_string_lossy().as_ref())
        );
        let cached_chats = svc2.load_cached_chats().unwrap();
        assert_eq!(cached_chats[0].last_message_text, "Комментарий к файлу");
        assert_eq!(cached_chats[0].last_message_id.as_deref(), Some(msg.id.as_str()));

        server.abort();
    });
}

#[test]
fn test_send_file_check_hit_refreshes_expired_token_and_skips_upload() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let login_calls = Arc::new(AtomicUsize::new(0));
        let login_calls_srv = login_calls.clone();
        let check_calls = Arc::new(AtomicUsize::new(0));
        let check_calls_srv = check_calls.clone();
        let upload_calls = Arc::new(AtomicUsize::new(0));
        let upload_calls_srv = upload_calls.clone();

        let server = tokio::spawn(async move {
            for _ in 0..20 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                if first.starts_with("POST /v1/connect/") {
                    let json = format!(r#"{{"rda":"{base_srv}","rest":"{base_srv}"}}"#);
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/login/") {
                    let n = login_calls_srv.fetch_add(1, Ordering::SeqCst);
                    let token = if n == 0 { "tok-old" } else { "tok-new" };
                    let json = format!(r#"{{"agent_id":"me-1","token":"{token}"}}"#);
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/session/") {
                    login_calls_srv.fetch_add(1, Ordering::SeqCst);
                    let port = addr.port();
                    let json = format!(
                        r#"{{"session_id":"s-1","servers":{{"fs":[{{"host":"127.0.0.1:{port}","port":{port},"url":"/","protocol":"http","secure":false}}]}},"user":{{"agent":{{"id":"me-1"}}}}}}"#
                    );
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /app/api/v1/check/") {
                    let n = check_calls_srv.fetch_add(1, Ordering::SeqCst);
                    let auth = header_value(&headers, "authorization").unwrap_or("");
                    if n == 0 {
                        assert_eq!(auth, "Bearer tok-old");
                        write_http_response(&mut sock, "401 Unauthorized", "application/json", b"{}").await;
                    } else {
                        assert_eq!(auth, "Bearer tok-new");
                        write_http_response(
                            &mut sock,
                            "200 OK",
                            "application/json",
                            br#"{"id":"ft-existing","url":"http://x.example/file","size":5,"file":"f-existing"}"#,
                        )
                        .await;
                    }
                } else if first.starts_with("POST /app/api/v1/upload/") {
                    upload_calls_srv.fetch_add(1, Ordering::SeqCst);
                    write_http_response(&mut sock, "500 Internal Server Error", "application/json", b"{}").await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("upload_check_hit.db");
        let shared_settings = dir.path().join("shared.settings");
        write_encrypted_test_shared_settings(
            &shared_settings,
            &format!(
                "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
                 CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
                 INSERT INTO authData VALUES ('me-1', 'user@example.com', 'tok-new', 0, 1);
                 INSERT INTO prefsGlobalData VALUES ('{base}', '');"
            ),
            false,
        )
        .unwrap();
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                fs_url: base.clone(),
                login: "user@example.com".to_string(),
                password_md5: None,
                agent_id: "me-1".to_string(),
                user_display_name: "Иванов Сергей".to_string(),
                token: "tok-old".to_string(),
                remember_me: true,
                is_imported: true,
                ..SessionState::default()
            },
        );
        svc.set_original_settings_override(shared_settings, None);
        let chat = ChatSummary {
            chat_key: "p2p:u-2".to_string(),
            kind: ChatKind::P2P,
            target_id: "u-2".to_string(),
            line_id: None,
            user_id: None,
            title: "Петров Пётр".to_string(),
            subtitle: "Коллега".to_string(),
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
            xmpp_domain: None,
            notifications_enabled: true,
            birthday: None,
        };
        let file_path = dir.path().join("note.txt");
        tokio::fs::write(&file_path, b"12345").await.unwrap();

        let msgs = svc.send_file(&chat, &file_path, "").await.unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].state, "sent");
        assert_eq!(msgs[0].text, "[Файл: note.txt]");
        assert_eq!(msgs[0].file_id.as_deref(), Some("f-existing"));
        assert_eq!(msgs[0].file_url.as_deref(), Some("http://x.example/file"));
        assert_eq!(msgs[0].file_size, Some(5));
        assert_eq!(check_calls.load(Ordering::SeqCst), 2);
        assert_eq!(upload_calls.load(Ordering::SeqCst), 0, "check hit must skip multipart upload");
        assert_eq!(login_calls.load(Ordering::SeqCst), 1);
        let saved = svc.load_saved_session().unwrap().unwrap();
        assert_eq!(saved.token, "tok-new");
        server.abort();
    });
}

#[test]
fn test_download_attachment_by_file_id_and_direct_url_updates_cache() {
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        type RecordedRequests = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
        let requests: RecordedRequests = Arc::new(Mutex::new(Vec::new()));
        let requests_srv = requests.clone();

        let server = tokio::spawn(async move {
            for _ in 0..10 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                assert_eq!(
                    header_value(&headers, "authorization"),
                    Some("Bearer tok-att"),
                    "missing bearer token on: {headers}"
                );
                requests_srv.lock().await.push((first.clone(), body));
                if first.starts_with("POST /files.php") {
                    let ctype = header_value(&headers, "content-type").unwrap_or("");
                    assert!(ctype.starts_with("application/x-www-form-urlencoded"), "{ctype}");
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "application/octet-stream",
                        b"file-content-bytes",
                    )
                    .await;
                } else if first.starts_with("GET /direct/f-2") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "application/octet-stream",
                        b"direct-bytes",
                    )
                    .await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("download.db");
        let session = SessionState {
            router_url: base.clone(),
            rest_url: base.clone(),
            fs_url: base.clone(),
            login: "user@example.com".to_string(),
            password_md5: None,
            agent_id: "me-1".to_string(),
            user_display_name: "Иванов Сергей".to_string(),
            token: "tok-att".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            let chat = ChatSummary {
                chat_key: "p2p:u-2".to_string(),
                kind: ChatKind::P2P,
                target_id: "u-2".to_string(),
                line_id: None,
                user_id: None,
                title: "Петров Пётр".to_string(),
                subtitle: "Коллега".to_string(),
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
                xmpp_domain: None,
                notifications_enabled: true,
                birthday: None,
            };
            store.upsert_chats(&[chat]).unwrap();
            store
                .upsert_messages(&[
                    ChatMessage {
                        id: "m-file-id".to_string(),
                        chat_key: "p2p:u-2".to_string(),
                        author_id: "u-2".to_string(),
                        author_name: "Петров Пётр".to_string(),
                        author_avatar_url: None,
                        text: "[Файл: report.bin]".to_string(),
                        raw_message: None,
                        time: "2026-12-21T11:00:00Z".to_string(),
                        read_time: None,
                        state: "delivered".to_string(),
                        msg_type: 2,
                        is_outgoing: false,
                        file_id: Some("f-1".to_string()),
                        file_name: Some("report.bin".to_string()),
                        file_url: None,
                        file_size: Some(18),
                        local_path: None,
                        is_edited: false,
                        is_pinned: false,
                        reply_to_id: None,
                        reply_preview: None,
                        forward_from: None,
                        reactions: Vec::new(),
                        preview_url: None,
                        audio_duration: None,
                    },
                    ChatMessage {
                        id: "m-url".to_string(),
                        chat_key: "p2p:u-2".to_string(),
                        author_id: "u-2".to_string(),
                        author_name: "Петров Пётр".to_string(),
                        author_avatar_url: None,
                        text: "[Файл: direct.bin]".to_string(),
                        raw_message: None,
                        time: "2026-12-21T11:01:00Z".to_string(),
                        read_time: None,
                        state: "delivered".to_string(),
                        msg_type: 2,
                        is_outgoing: false,
                        file_id: None,
                        file_name: Some("direct.bin".to_string()),
                        file_url: Some(format!("{base}direct/f-2")),
                        file_size: Some(12),
                        local_path: None,
                        is_edited: false,
                        is_pinned: false,
                        reply_to_id: None,
                        reply_preview: None,
                        forward_from: None,
                        reactions: Vec::new(),
                        preview_url: None,
                        audio_duration: None,
                    },
                ])
                .unwrap();
        }

        let cached = svc.load_cached_messages("p2p:u-2").unwrap();
        let by_id = cached.iter().find(|m| m.id == "m-file-id").unwrap();
        let by_url = cached.iter().find(|m| m.id == "m-url").unwrap();

        // Download by file_id -> POST files.php with form envelope
        let dest1 = dir.path().join("nested").join("saved.bin");
        let saved1 = svc.download_attachment_to(by_id, &dest1).await.unwrap();
        assert_eq!(saved1, dest1);
        assert_eq!(tokio::fs::read(&dest1).await.unwrap(), b"file-content-bytes");
        {
            let reqs = requests.lock().await;
            assert_eq!(reqs.len(), 1);
            assert!(reqs[0].0.starts_with("POST /files.php"));
            let form = String::from_utf8_lossy(&reqs[0].1);
            let decoded: Vec<(String, String)> =
                url::form_urlencoded::parse(form.as_bytes())
                    .into_owned()
                    .collect();
            let request_field = decoded
                .iter()
                .find(|(k, _)| k == "request")
                .map(|(_, v)| v.as_str())
                .expect("missing request form field");
            assert_eq!(
                request_field,
                r#"{"Type":"DownloadFile","Data":{"File":"f-1"}}"#
            );
        }

        // Download by direct URL -> GET with bearer token
        let dest2 = dir.path().join("direct.bin");
        let saved2 = svc.download_attachment_to(by_url, &dest2).await.unwrap();
        assert_eq!(saved2, dest2);
        assert_eq!(tokio::fs::read(&dest2).await.unwrap(), b"direct-bytes");

        // local_path persisted for both messages (read back via a fresh DB handle)
        let store2 = LocalStore::open(&db_path).unwrap();
        let after = store2.load_messages("p2p:u-2").unwrap();
        let a1 = after.iter().find(|m| m.id == "m-file-id").unwrap();
        let a2 = after.iter().find(|m| m.id == "m-url").unwrap();
        assert_eq!(a1.local_path.as_deref(), Some(dest1.to_string_lossy().as_ref()));
        assert_eq!(a2.local_path.as_deref(), Some(dest2.to_string_lossy().as_ref()));

        // Message without file info -> NoAttachment
        let mut no_att = a1.clone();
        no_att.file_id = None;
        no_att.file_url = None;
        let err = svc
            .download_attachment_to(&no_att, &dir.path().join("never.bin"))
            .await
            .unwrap_err();
        assert!(matches!(err, ConnectError::NoAttachment));
        assert!(err.user_message_ru().contains("вложения"));

        let reqs = requests.lock().await;
        assert_eq!(reqs.len(), 2);
        assert!(reqs[1].0.starts_with("GET /direct/f-2"));
        server.abort();
    });
}

#[test]
fn test_upload_file_413_maps_to_file_too_large() {
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (_headers, _body) = read_http_request(&mut sock).await;
                write_http_response(
                    &mut sock,
                    "413 Payload Too Large",
                    "application/json",
                    b"{\"error\":\"file too large\"}",
                )
                .await;
            }
        });

        let api = ConnectApiClient::new().unwrap();
        let err = api
            .upload_file(
                &base,
                "tok-file",
                "binary",
                "colleague",
                "msg-413",
                "u-2",
                None,
                &md5_hex("payload"),
                "big.bin",
                None,
                bytes::Bytes::from_static(b"payload"),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ConnectError::FileTooLarge), "{err:?}");
        assert!(err.user_message_ru().contains("большой"));
        server.abort();
    });
}

#[test]
fn test_should_attach_auth_origin_check() {
    let bases = ["https://fs.1c-connect.com/", "https://api.1c-connect.com/"];
    assert!(should_attach_auth(
        "https://fs.1c-connect.com/files/abc",
        &bases
    ));
    assert!(should_attach_auth(
        "https://API.1C-CONNECT.COM:443/v1/x",
        &bases
    ));
    // Foreign host, different scheme, or different port must NOT get Bearer token.
    assert!(!should_attach_auth("https://evil.example.com/file", &bases));
    assert!(!should_attach_auth("http://fs.1c-connect.com/files/abc", &bases));
    assert!(!should_attach_auth(
        "https://fs.1c-connect.com:8443/files/abc",
        &bases
    ));
    assert!(!should_attach_auth("not-a-url", &bases));
}

#[test]
fn test_file_info_best_url_ignores_preview_link() {
    let info = crate::models::FileInfoResponse {
        id: Some("f-1".to_string()),
        file_id: Some("f-1".to_string()),
        name: Some("photo.jpg".to_string()),
        size: Some(2048),
        url: None,
        hash: None,
        preview_link: Some("https://fs.1c-connect.com/preview/thumb.jpg".to_string()),
        preview_sizes: None,
        audio_message: None,
    };
    assert_eq!(info.best_url(), None);

    let info_with_url = crate::models::FileInfoResponse {
        url: Some("https://fs.1c-connect.com/files/original.jpg".to_string()),
        ..info
    };
    assert_eq!(
        info_with_url.best_url().as_deref(),
        Some("https://fs.1c-connect.com/files/original.jpg")
    );
}

#[test]
fn test_download_by_url_omits_bearer_for_foreign_origin() {
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let foreign_url = format!("http://{addr}/external.bin");
        let seen_auth: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let seen_auth_srv = seen_auth.clone();

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let (headers, _body) = read_http_request(&mut sock).await;
                let auth = header_value(&headers, "authorization").map(str::to_string);
                *seen_auth_srv.lock().await = auth;
                write_http_response(
                    &mut sock,
                    "200 OK",
                    "application/octet-stream",
                    b"public-bytes",
                )
                .await;
            }
        });

        let api = ConnectApiClient::new().unwrap();
        // Public fs_url/rest_url must reject loopback http:// downloads (AUTH-06).
        let err = api
            .download_by_url(
                "https://fs.1c-connect.com/",
                "https://api.1c-connect.com/",
                "secret-bearer-token",
                &foreign_url,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ConnectError::InvalidServerUrl(_)), "got {err:?}");

        // Loopback fs_url/rest_url on a different port (foreign origin) is allowed
        // in local/demo mode, and MUST still omit the Authorization header.
        let bytes = api
            .download_by_url(
                "http://127.0.0.1:9/",
                "http://127.0.0.1:10/",
                "secret-bearer-token",
                &foreign_url,
            )
            .await
            .unwrap();
        assert_eq!(bytes, b"public-bytes");
        assert_eq!(*seen_auth.lock().await, None);
        server.abort();
    });
}

#[test]
fn test_upload_and_download_progress_callbacks() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let payload: Vec<u8> = (0..(140 * 1024)).map(|i| (i % 251) as u8).collect();
        let payload_srv = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();

        let server = tokio::spawn(async move {
            for _ in 0..10 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                if first.starts_with("POST /app/api/v1/check/") {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                } else if first.starts_with("POST /app/api/v1/upload/binary/") {
                    let json = format!(
                        r#"{{"id":"ft-p","url":"{base_srv}dl/big.bin","size":{},"file":"f-big"}}"#,
                        payload_srv.len()
                    );
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /files.php") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "application/octet-stream",
                        &payload_srv,
                    )
                    .await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("progress.db");
        let session = SessionState {
            router_url: base.clone(),
            rest_url: base.clone(),
            fs_url: base.clone(),
            login: "u@example.com".to_string(),
            agent_id: "me-1".to_string(),
            user_display_name: "Я".to_string(),
            token: "tok-p".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &session);
        {
            let mut store = LocalStore::open(&db_path).unwrap();
            store
                .upsert_chats(&[ChatSummary {
                    chat_key: "p2p:u-2".to_string(),
                    kind: ChatKind::P2P,
                    target_id: "u-2".to_string(),
                    line_id: None,
                    user_id: None,
                    title: "Петров".to_string(),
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
                    xmpp_domain: None,
                    notifications_enabled: true,
                    birthday: None,
                }])
                .unwrap();
        }

        let src_path = dir.path().join("big.bin");
        tokio::fs::write(&src_path, &payload).await.unwrap();

        let chat = svc.load_cached_chats().unwrap().remove(0);

        type ProgressLog = Arc<Mutex<Vec<(u64, Option<u64>)>>>;
        let up_events: ProgressLog = Arc::new(Mutex::new(Vec::new()));
        let up_cb_ref = up_events.clone();
        let up_cb: ProgressCallback = Arc::new(move |sent, total| {
            up_cb_ref.lock().unwrap().push((sent, total));
        });

        let msgs = svc
            .send_file_with_progress(&chat, &src_path, "", Some(up_cb))
            .await
            .unwrap();
        let msg = &msgs[0];
        assert_eq!(msg.msg_type, 70);
        {
            let evs = up_events.lock().unwrap();
            assert!(evs.len() >= 2, "expected multiple upload progress callbacks, got {}", evs.len());
            for w in evs.windows(2) {
                assert!(w[1].0 >= w[0].0, "upload progress must be monotonic");
            }
            let last = evs.last().unwrap();
            assert_eq!(Some(last.0), last.1, "final upload sent must equal total");
        }

        let dl_events: ProgressLog = Arc::new(Mutex::new(Vec::new()));
        let dl_cb_ref = dl_events.clone();
        let dl_cb: ProgressCallback = Arc::new(move |sent, total| {
            dl_cb_ref.lock().unwrap().push((sent, total));
        });
        let dest_path = dir.path().join("downloaded.bin");
        svc.download_attachment_to_with_progress(msg, &dest_path, Some(dl_cb))
            .await
            .unwrap();
        assert_eq!(tokio::fs::read(&dest_path).await.unwrap(), payload);
        {
            let evs = dl_events.lock().unwrap();
            assert!(!evs.is_empty(), "expected download progress callbacks");
            for w in evs.windows(2) {
                assert!(w[1].0 >= w[0].0, "download progress must be monotonic");
            }
            let last = evs.last().unwrap();
            assert_eq!(last.0, payload.len() as u64);
            assert_eq!(last.1, Some(payload.len() as u64));
        }
        server.abort();
    });
}

#[test]
fn test_streaming_download_to_file_atomic_overwrite_and_cleanup_on_limit_or_error() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let (headers, _body) = read_http_request(&mut sock).await;
                    let first = headers.lines().next().unwrap_or("");
                    if first.starts_with("GET /ok1") {
                        write_http_response(&mut sock, "200 OK", "application/octet-stream", b"first-version")
                            .await;
                    } else if first.starts_with("GET /ok2") {
                        write_http_response(&mut sock, "200 OK", "application/octet-stream", b"second-version-overwritten")
                            .await;
                    } else if first.starts_with("GET /too-big-cl") {
                        let big = vec![b'A'; 4096];
                        write_http_response(&mut sock, "200 OK", "application/octet-stream", &big).await;
                    } else if first.starts_with("GET /too-big-chunked") {
                        let resp = concat!(
                            "HTTP/1.1 200 OK\r\n",
                            "Transfer-Encoding: chunked\r\n",
                            "Connection: close\r\n\r\n",
                            "10\r\n0123456789abcdef\r\n",
                            "10\r\n0123456789abcdef\r\n",
                            "0\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.shutdown().await;
                    } else {
                        write_http_response(&mut sock, "404 Not Found", "text/plain", b"missing").await;
                    }
                });
            }
        });

        let api = ConnectApiClient::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out_dir = dir.path().join("dl");
        let dest = out_dir.join("target.bin");

        let count_parts = |p: &std::path::Path| -> usize {
            std::fs::read_dir(p)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
                        .count()
                })
                .unwrap_or(0)
        };

        // 1. Streaming download writes final file and leaves zero .part files.
        let n1 = api
            .download_by_url_to_file(&base, &base, "tok", &format!("{base}ok1"), &dest, Some(1024), None)
            .await
            .unwrap();
        assert_eq!(n1, 13);
        assert_eq!(std::fs::read(&dest).unwrap(), b"first-version");
        assert_eq!(count_parts(&out_dir), 0);

        // 2. Atomic overwrite of existing file succeeds cleanly on Windows.
        let n2 = api
            .download_by_url_to_file(&base, &base, "tok", &format!("{base}ok2"), &dest, Some(1024), None)
            .await
            .unwrap();
        assert_eq!(n2, 26);
        assert_eq!(std::fs::read(&dest).unwrap(), b"second-version-overwritten");
        assert_eq!(count_parts(&out_dir), 0);

        // 3. Content-Length exceeding max_bytes fails with FileTooLarge, preserves existing file, leaves no .part.
        let err_cl = api
            .download_by_url_to_file(&base, &base, "tok", &format!("{base}too-big-cl"), &dest, Some(512), None)
            .await
            .unwrap_err();
        assert!(matches!(err_cl, ConnectError::FileTooLarge));
        assert_eq!(std::fs::read(&dest).unwrap(), b"second-version-overwritten");
        assert_eq!(count_parts(&out_dir), 0);

        // 4. Chunked body exceeding max_bytes mid-stream aborts, removes .part, preserves existing target.
        let err_ch = api
            .download_by_url_to_file(&base, &base, "tok", &format!("{base}too-big-chunked"), &dest, Some(20), None)
            .await
            .unwrap_err();
        assert!(matches!(err_ch, ConnectError::FileTooLarge));
        assert_eq!(std::fs::read(&dest).unwrap(), b"second-version-overwritten");
        assert_eq!(count_parts(&out_dir), 0);

        // 5. HTTP 404 error leaves zero .part files.
        let err_404 = api
            .download_by_url_to_file(&base, &base, "tok", &format!("{base}missing"), &out_dir.join("nope.bin"), Some(1024), None)
            .await
            .unwrap_err();
        assert!(matches!(err_404, ConnectError::ServerError { status: 404, .. }));
        assert!(!out_dir.join("nope.bin").exists());
        assert_eq!(count_parts(&out_dir), 0);

        server.abort();
    });
}

#[test]
fn test_r2_io01_expected_ticket_file_path_overlong_ext_and_post_truncation_reserved() {
    let base = std::path::Path::new("dl");

    // 1. Overlong extension (>16 chars) after an inner `.exe` must NOT drop the final extension
    //    and expose `.exe` at the end.
    let exe_hidden = TicketFile {
        id: "f-r2-1".to_string(),
        ticket_id: "tk-r2".to_string(),
        name: format!("{}.exe.{}", "a".repeat(116), "x".repeat(17)),
        ..Default::default()
    };
    let p_exe = expected_ticket_file_path(base, &exe_hidden);
    let n_exe = p_exe.file_name().unwrap().to_str().unwrap();
    assert!(
        !n_exe.to_ascii_lowercase().ends_with(".exe"),
        "overlong extension truncation must never expose .exe: got {n_exe}"
    );
    assert!(n_exe.ends_with(&format!(".{}", "x".repeat(16))), "got {n_exe}");
    assert!(n_exe.chars().count() <= 120, "length {} > 120", n_exe.chars().count());

    // 2. Overlong extension (>16 chars) after an inner `.html`
    let html_hidden = TicketFile {
        id: "f-r2-2".to_string(),
        ticket_id: "tk-r2".to_string(),
        name: format!("{}.html.{}", "a".repeat(95), "x".repeat(17)),
        ..Default::default()
    };
    let p_html = expected_ticket_file_path(base, &html_hidden);
    let n_html = p_html.file_name().unwrap().to_str().unwrap();
    assert!(
        !n_html.to_ascii_lowercase().ends_with(".html"),
        "overlong extension truncation must never expose .html: got {n_html}"
    );
    assert!(n_html.chars().count() <= 120, "length {} > 120", n_html.chars().count());

    // 3. Overlong extension padded with spaces must not trim down into `.exe`
    let ws_ext = TicketFile {
        id: "f-r2-3".to_string(),
        ticket_id: "tk-r2".to_string(),
        name: format!("{}.exe{}z", "a".repeat(116), " ".repeat(17)),
        ..Default::default()
    };
    let p_ws = expected_ticket_file_path(base, &ws_ext);
    let n_ws = p_ws.file_name().unwrap().to_str().unwrap();
    assert!(
        !n_ws.to_ascii_lowercase().ends_with(".exe"),
        "space-padded overlong extension must not collapse to .exe: got {n_ws}"
    );

    // 4. Reserved DOS device name emerging ONLY after truncation + trim_end_matches
    let con_padded = TicketFile {
        id: "f-r2-4".to_string(),
        ticket_id: "tk-r2".to_string(),
        name: format!("CON{}x.pdf", " ".repeat(117)),
        ..Default::default()
    };
    let p_con = expected_ticket_file_path(base, &con_padded);
    let n_con = p_con.file_name().unwrap().to_str().unwrap();
    assert_ne!(
        n_con.to_ascii_uppercase(),
        "CON.PDF",
        "must not truncate into reserved device CON.pdf: got {n_con}"
    );
    assert!(n_con.starts_with("_CON"), "got {n_con}");
    assert!(n_con.ends_with(".pdf"), "got {n_con}");

    let nul_padded = TicketFile {
        id: "f-r2-5".to_string(),
        ticket_id: "tk-r2".to_string(),
        name: format!("NUL{}x", " ".repeat(120)),
        ..Default::default()
    };
    let p_nul = expected_ticket_file_path(base, &nul_padded);
    let n_nul = p_nul.file_name().unwrap().to_str().unwrap();
    assert_ne!(
        n_nul.to_ascii_uppercase(),
        "NUL",
        "must not truncate into reserved device NUL: got {n_nul}"
    );
    assert_eq!(n_nul, "_NUL");
}
