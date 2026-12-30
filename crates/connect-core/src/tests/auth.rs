use crate::*;
use super::{header_value, read_http_request, write_http_response};

#[test]
fn test_end_to_end_http_auth_chats_messages_and_token_refresh() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let contacts_calls = Arc::new(AtomicUsize::new(0));
        let contacts_calls_srv = contacts_calls.clone();
        let base_url_srv = base_url.clone();

        let server = tokio::spawn(async move {
            for _ in 0..12 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");

                let (status, body) = if first_line.starts_with("POST /v1/connect/") {
                    (
                        "200 OK",
                        format!(r#"{{"rda":"{base_url_srv}","rest":"{base_url_srv}"}}"#),
                    )
                } else if first_line.starts_with("POST /v1/auth/login/") {
                    // Verify MD5 hash of "secret123"
                    assert!(
                        req.contains(&md5_hex("secret123")),
                        "Expected MD5 password hash in login body: {req}"
                    );
                    (
                        "200 OK",
                        r#"{"agent_id":"me-1","created_at":"2026-12-21T10:00:00Z","deleted_at":null,"token":"tok-fresh"}"#.to_string(),
                    )
                } else if first_line.starts_with("POST /v1/auth/session/") {
                    (
                        "200 OK",
                        r#"{"session_id":"s-1","time_gmt":"2026-12-21T10:00:00Z","white_ip":"127.0.0.1","servers":{"fs":[]},"user":{"agent":{"id":"me-1","login":"user@example.com","name":"Сергей","surname":"Иванов"}}}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /v2/list/contacts/") {
                    contacts_calls_srv.fetch_add(1, Ordering::SeqCst);
                    (
                        "200 OK",
                        r#"{"colleagues":[{"agent":{"id":"u-2","login":"petrov@example.com","name":"Пётр","surname":"Петров","post":"Инженер"},"last_message":{"id":"m-1","author_id":"u-2","message":"Привет!","time":"2026-12-21T10:01:00Z","state":"delivered","type":1},"unread_count":1}],"business_contacts":[],"conferences":[]}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /v2/list/lines/") {
                    ("200 OK", r#"{"provided":[],"received":[]}"#.to_string())
                } else if first_line.starts_with("GET /v2/chat/p2p/") {
                    (
                        "200 OK",
                        r#"[{"id":"m-1","author_id":"u-2","message":"Привет!","time":"2026-12-21T10:01:00Z","read_time":null,"state":"delivered","type":1}]"#.to_string(),
                    )
                } else if first_line.starts_with("PUT /v1/chat/p2p/send/text/")
                    || first_line.starts_with("PATCH /v1/chat/p2p/read/")
                {
                    ("200 OK", "{}".to_string())
                } else {
                    ("404 Not Found", "{}".to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("e2e.db");
        let svc = super::open_test_service(&db_path);

        // 1. Login (never stores password_md5)
        let session = svc.login(&base_url, "user@example.com", "secret123", true).await.unwrap();
        assert_eq!(session.agent_id, "me-1");
        assert_eq!(session.user_display_name, "Иванов Сергей");
        assert!(session.password_md5.is_none());

        // 2. Sync chats
        let chats = svc.sync_chats().await.unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].title, "Петров Пётр");
        assert_eq!(chats[0].unread_count, 1);

        // 3. Load history
        let msgs = svc
            .sync_chat_history(&chats[0], None, QueryDirection::Previous, 50)
            .await
            .unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "Привет!");
        assert_eq!(msgs[0].author_name, "Петров Пётр");

        // 4. Send message
        let msgs_after = svc.send_message(&chats[0], "Ответ из Rust!").await.unwrap();
        assert_eq!(msgs_after.len(), 2);
        assert_eq!(msgs_after[1].text, "Ответ из Rust!");
        assert_eq!(msgs_after[1].state, "sent");

        // 5. Mark read
        svc.mark_as_read(&chats[0], "m-1").await.unwrap();
        let cached = svc.load_cached_chats().unwrap();
        assert_eq!(cached[0].unread_count, 0);

        server.abort();
    });
}

/// Regression: only HTTP 403 means wrong password (as in the original
/// AuthRepository), 405 = session limit, 429 = limit_timeout; 401 is a
/// generic server error and must not be reported as wrong password.
#[test]
fn test_login_http_status_mapping() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_srv = calls.clone();

        let server = tokio::spawn(async move {
            let responses = [
                ("403 Forbidden", "{}".to_string()),
                ("405 Method Not Allowed", "{}".to_string()),
                ("429 Too Many Requests", r#"{"limit_timeout":42}"#.to_string()),
                ("429 Too Many Requests", "{}".to_string()),
                ("401 Unauthorized", r#"{"error":"nope"}"#.to_string()),
                (
                    "200 OK",
                    r#"{"agent_id":"a-1","token":"tok-1"}"#.to_string(),
                ),
            ];
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                assert!(req.starts_with("POST /v1/auth/login/"), "{req}");
                assert!(req.contains(&md5_hex("secret123")), "missing md5: {req}");
                let i = calls_srv.fetch_add(1, Ordering::SeqCst);
                let (status, body) = &responses[i];
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let api = ConnectApiClient::new().unwrap();
        let e = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap_err();
        assert!(matches!(e, ConnectError::WrongPassword));
        let e = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap_err();
        assert!(matches!(e, ConnectError::SessionLimit));
        let e = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap_err();
        assert!(matches!(e, ConnectError::RateLimited(42)));
        let e = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap_err();
        assert!(matches!(e, ConnectError::RateLimited(60)));
        let e = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap_err();
        assert!(matches!(e, ConnectError::ServerError { status: 401, .. }));
        assert!(!e.is_auth_failure());
        let ok = api.login(&base_url, "u@example.com", &md5_hex("secret123")).await.unwrap();
        assert_eq!(ok.token, "tok-1");
        assert_eq!(calls.load(Ordering::SeqCst), 6);
        server.abort();
    });
}

/// Regression: if the stored credentials are rejected during auto-reauth,
/// the dead session is removed so the UI returns to the login screen and
/// does not keep polling with an expired token.
#[test]
fn test_failed_reauth_clears_saved_session() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let login_calls = Arc::new(AtomicUsize::new(0));
        let login_calls_srv = login_calls.clone();
        let base_url_srv = base_url.clone();

        let server = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("POST /v1/connect/") {
                    ("200 OK", format!(r#"{{"rest":"{base_url_srv}"}}"#))
                } else if first_line.starts_with("POST /v1/auth/login/") {
                    let c = login_calls_srv.fetch_add(1, Ordering::SeqCst);
                    if c == 0 {
                        (
                            "200 OK",
                            r#"{"agent_id":"me-1","token":"tok-stale"}"#.to_string(),
                        )
                    } else {
                        ("403 Forbidden", "{}".to_string())
                    }
                } else if first_line.starts_with("POST /v1/auth/session/") {
                    (
                        "200 OK",
                        r#"{"session_id":"s-1","user":{"agent":{"id":"me-1"}}}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /v2/list/contacts/") {
                    ("401 Unauthorized", "{}".to_string())
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("reauth_fail.db");
        let secrets = Arc::new(MemorySecretStore::new());
        let svc = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();
        let session = svc
            .login(&base_url, "user@example.com", "secret123", true)
            .await
            .unwrap();
        assert_eq!(session.token, "tok-stale");
        assert!(secrets.get_session_secrets(svc.secret_account()).unwrap().is_some());

        // Revoked token on normal session (no password_md5 persisted) clears both SQLite & SecretStore
        // and returns TokenExpired cleanly so UI shows Login screen.
        let err = svc.sync_chats().await.unwrap_err();
        assert!(matches!(err, ConnectError::TokenExpired), "got: {err:?}");
        assert!(err.is_auth_failure());
        assert!(
            svc.load_saved_session().unwrap().is_none(),
            "saved session must be cleared after revoked token"
        );
        assert!(
            secrets.get_session_secrets(svc.secret_account()).unwrap().is_none(),
            "secret store must be cleared after revoked token"
        );
        assert!(
            LocalStore::open(&db_path).unwrap().load_session().unwrap().is_none(),
            "SQLite session row must be cleared after revoked token"
        );
        assert_eq!(login_calls.load(Ordering::SeqCst), 1, "must not re-login with stored password_md5");
        server.abort();
    });
}

#[test]
fn test_concurrent_401_triggers_single_reauth() {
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

        let server = tokio::spawn(async move {
            for _ in 0..30 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("").to_string();
                if first.starts_with("POST /v1/connect/") {
                    let json = format!(r#"{{"rda":"{base_srv}","rest":"{base_srv}"}}"#);
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/session/") {
                    login_calls_srv.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                    let json = r#"{"session_id":"s-refreshed","servers":{"fs":[]},"user":{"agent":{"id":"me-1","name":"Сергей","surname":"Иванов"}}}"#;
                    write_http_response(&mut sock, "200 OK", "application/json", json.as_bytes()).await;
                } else if first.starts_with("GET /v2/list/contacts/") {
                    let auth = header_value(&headers, "authorization").unwrap_or("");
                    if auth == "Bearer tok-stale" {
                        write_http_response(&mut sock, "401 Unauthorized", "application/json", b"{}").await;
                    } else {
                        assert_eq!(auth, "Bearer tok-refreshed");
                        write_http_response(
                            &mut sock,
                            "200 OK",
                            "application/json",
                            br#"{"colleagues":[],"business_contacts":[],"conferences":[]}"#,
                        )
                        .await;
                    }
                } else if first.starts_with("GET /v2/list/lines/") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        br#"{"provided":[],"received":[]}"#,
                    )
                    .await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("singleflight.db");
        let shared_settings = dir.path().join("shared.settings");
        write_encrypted_test_shared_settings(
            &shared_settings,
            &format!(
                "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
                 CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
                 INSERT INTO authData VALUES ('me-1', 'user@example.com', 'tok-refreshed', 0, 1);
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
                token: "tok-stale".to_string(),
                remember_me: true,
                is_imported: true,
                ..SessionState::default()
            },
        );
        svc.set_original_settings_override(shared_settings, None);

        let (r1, r2) = tokio::join!(svc.sync_chats(), svc.sync_chats());
        r1.unwrap();
        r2.unwrap();
        assert_eq!(
            login_calls.load(Ordering::SeqCst),
            1,
            "concurrent 401s must share a single reauth refresh"
        );
        server.abort();
    });
}

#[test]
fn test_login_with_token_route_resolve_401_and_safe_logout() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");

        let connect_calls = Arc::new(AtomicUsize::new(0));
        let logout_calls = Arc::new(AtomicUsize::new(0));
        let session_calls = Arc::new(AtomicUsize::new(0));
        let connect_c = connect_calls.clone();
        let logout_c = logout_calls.clone();
        let session_c = session_calls.clone();
        let base_c = base.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 32 * 1024];
                let n = match sock.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => continue,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
                let auth_header = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .unwrap_or("")
                    .to_string();

                let (status, body) = match (method, path) {
                    ("POST", "/v1/connect/") => {
                        connect_c.fetch_add(1, Ordering::SeqCst);
                        (
                            "200 OK",
                            serde_json::json!({ "rda": base_c, "rest": base_c }).to_string(),
                        )
                    }
                    ("POST", "/v1/auth/login/") => (
                        "200 OK",
                        serde_json::json!({
                            "agent_id": "ag-normal",
                            "created_at": "2026-12-28T00:00:00Z",
                            "token": "regular-tok-1"
                        })
                        .to_string(),
                    ),
                    ("POST", "/v1/auth/session/") => {
                        let call_n = session_c.fetch_add(1, Ordering::SeqCst);
                        if auth_header.contains("bad-expired-token")
                            || auth_header.contains("stale-imported-token")
                        {
                            ("401 Unauthorized", "{}".to_string())
                        } else {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "session_id": format!("sess-{call_n}"),
                                    "time_gmt": "2026-12-28T00:00:00Z",
                                    "white_ip": "127.0.0.1",
                                    "servers": {
                                        "fs": [{ "url": base_c }],
                                        "xmpp": {
                                            "endpoints": [{ "host": "xmpp.test", "port": 5223, "secure": true }],
                                            "password": format!("xmpp-pass-{call_n}")
                                        }
                                    },
                                    "user": {
                                        "access_to_service_desk": true,
                                        "agent": {
                                            "id": "ag-imported",
                                            "login": "imported@example.com",
                                            "surname": "Петров",
                                            "name": "Пётр",
                                            "xmpp_domain": "xmpp.test",
                                            "agent_type": 1
                                        }
                                    }
                                })
                                .to_string(),
                            )
                        }
                    }
                    ("POST", "/v1/auth/logout/") => {
                        logout_c.fetch_add(1, Ordering::SeqCst);
                        ("200 OK", "{}".to_string())
                    }
                    _ => ("200 OK", "{}".to_string()),
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("import_test.db");
        let svc = super::open_test_service(&db_path);

        // 1. Rejected 401 token must return TokenExpired and NOT persist a broken session.
        let err = svc
            .login_with_token(
                &base,
                Some(&base),
                "imported@example.com",
                "bad-expired-token",
                None,
                true,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ConnectError::TokenExpired));
        assert!(svc.load_saved_session().unwrap().is_none());

        // 2. Empty rest_url resolves via POST v1/connect/, then validates via POST v1/auth/session/.
        let sess = svc
            .login_with_token(
                &base,
                None,
                "imported@example.com",
                "valid-imported-token",
                Some("hint-id"),
                true,
            )
            .await
            .unwrap();
        assert_eq!(connect_calls.load(Ordering::SeqCst), 1);
        assert!(sess.is_imported);
        assert!(sess.password_md5.is_none());
        assert_eq!(sess.agent_id, "ag-imported");
        assert_eq!(sess.user_display_name, "Петров Пётр");
        assert!(sess.access_to_service_desk);
        let old_session_id = sess.session_id.clone();

        // Verify is_imported survived SQLite roundtrip.
        let reloaded = svc.load_saved_session().unwrap().unwrap();
        assert!(reloaded.is_imported);

        // 3. refresh_session_metadata updates session_id without needing password.
        let refreshed = svc.refresh_session_metadata().await.unwrap();
        assert_ne!(refreshed.session_id, old_session_id);
        assert!(refreshed.is_imported);

        // 4. Logout on imported session MUST NOT call POST v1/auth/logout/, but MUST clear local DB!
        svc.logout().await.unwrap();
        assert_eq!(
            logout_calls.load(Ordering::SeqCst),
            0,
            "imported session logout must NOT call server v1/auth/logout/"
        );
        assert!(svc.load_saved_session().unwrap().is_none());

        // 5. Try reauth on imported session when shared.settings gets a newer token.
        let orig_db = dir.path().join("orig_shared.settings");
        write_encrypted_test_shared_settings(
            &orig_db,
            &format!(
                "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
                 CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
                 INSERT INTO authData VALUES ('ag-imported', 'imported@example.com', 'valid-imported-token', 0, 1);
                 INSERT INTO prefsGlobalData VALUES ('{base}', '');"
            ),
            false,
        )
        .unwrap();
        svc.set_original_settings_override(orig_db.clone(), None);
        let imported = svc.login_from_original_connect(&base).await.unwrap();
        assert!(imported.is_imported);

        // Simulate original client rotating its token in shared.settings:
        write_encrypted_test_shared_settings(
            &orig_db,
            "UPDATE authData SET token = 'rotated-fresh-token';",
            true,
        )
        .unwrap();
        let rotated = svc.try_reauthenticate().await.unwrap();
        assert_eq!(rotated.token, "rotated-fresh-token");
        assert!(rotated.is_imported);

        // When shared.settings still has the same token, try_reauthenticate returns TokenExpired.
        let err_same = svc.try_reauthenticate().await.unwrap_err();
        assert!(matches!(err_same, ConnectError::TokenExpired));
        svc.logout().await.unwrap();
        assert_eq!(logout_calls.load(Ordering::SeqCst), 0);

        // 6. Regular login + logout MUST still call POST v1/auth/logout/.
        let regular = svc
            .login(&base, "user@example.com", "pass123", true)
            .await
            .unwrap();
        assert!(!regular.is_imported);
        svc.logout().await.unwrap();
        assert_eq!(
            logout_calls.load(Ordering::SeqCst),
            1,
            "regular session logout must call server v1/auth/logout/"
        );
        assert!(svc.load_saved_session().unwrap().is_none());

        server.abort();
    });
}

#[test]
fn test_sync_chats_and_history_maps_meta_members_avatars_and_raw_xml() {
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let bu = base.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (headers, _body) = read_http_request(&mut sock).await;
                let first = headers.lines().next().unwrap_or("");
                if first.starts_with("POST /v1/connect/") {
                    let b = serde_json::json!({"rda": bu, "rest": bu}).to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/login/") {
                    let b = serde_json::json!({
                        "agent_id": "me-1",
                        "created_at": "2026-12-26T10:00:00Z",
                        "token": "tok-p02"
                    })
                    .to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("POST /v1/auth/session/") {
                    let b = serde_json::json!({
                        "session_id": "s-1",
                        "time_gmt": "2026-12-26T10:00:00Z",
                        "white_ip": "127.0.0.1",
                        "servers": {},
                        "user": {
                            "agent": {
                                "id": "me-1",
                                "login": "me@example.com",
                                "surname": "Иванов",
                                "name": "Сергей",
                                "avatar_small_url": "https://fs.test/ava-me.png"
                            }
                        }
                    })
                    .to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("GET /v2/list/contacts/") {
                    let b = serde_json::json!({
                        "colleagues": [
                            {
                                "agent": {
                                    "id": "u-2",
                                    "login": "petrova@example.com",
                                    "surname": "Петрова",
                                    "name": "Анна",
                                    "post": "Руководитель",
                                    "avatar_small_url": "https://fs.test/ava-u2.png"
                                },
                                "last_read_message_id": "m-p2p-1",
                                "unread_count": 0,
                                "last_message": {
                                    "id": "m-p2p-1",
                                    "author_id": "me-1",
                                    "message": "Отправил отчёт",
                                    "time": "2026-12-26T10:05:00Z",
                                    "read_time": "2026-12-26T10:06:00Z",
                                    "state": "read",
                                    "type": 1
                                }
                            }
                        ],
                        "business_contacts": [],
                        "conferences": [
                            {
                                "id": "conf-1",
                                "name": "Команда",
                                "last_read_message_id": "m-conf-0",
                                "unread_count": 2,
                                "members": [
                                    { "agent_id": "me-1", "join_time": "2026-01-01T00:00:00Z", "leave_time": null, "permission_level": 2 },
                                    { "agent_id": "u-2", "join_time": "2026-01-01T00:00:00Z", "leave_time": "", "permission_level": 1 },
                                    { "agent_id": "u-3", "join_time": "2026-01-01T00:00:00Z", "leave_time": null, "permission_level": 1 },
                                    { "agent_id": "u-left", "join_time": "2026-01-01T00:00:00Z", "leave_time": "2026-06-01T00:00:00Z", "permission_level": 1 }
                                ],
                                "last_message": {
                                    "id": "m-conf-1",
                                    "author_id": "u-2",
                                    "message": "<buhphone><name>u-2</name><conferencename>Команда</conferencename></buhphone>",
                                    "time": "2026-12-26T10:08:00Z",
                                    "state": "sent",
                                    "type": 111
                                }
                            }
                        ]
                    })
                    .to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("GET /v2/list/lines/") {
                    let b = serde_json::json!({
                        "received": [
                            {
                                "line": {
                                    "id": "line-rec-1",
                                    "name": "Линия ИТС",
                                    "avatar_small_url": "https://fs.test/line-its.png"
                                },
                                "unread_count": 0
                            }
                        ],
                        "provided": [
                            {
                                "line": {
                                    "id": "line-prov-1",
                                    "name": "Портал",
                                    "avatar_small_url": "https://fs.test/line-portal.png"
                                },
                                "users": []
                            }
                        ]
                    })
                    .to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else if first.starts_with("GET /v2/chat/conference/") {
                    let b = serde_json::json!([
                        {
                            "id": "m-conf-1",
                            "author_id": "u-2",
                            "message": "<buhphone><name>u-2</name><conferencename>Команда</conferencename></buhphone>",
                            "time": "2026-12-26T10:08:00Z",
                            "state": "sent",
                            "type": 111
                        },
                        {
                            "id": "m-conf-2",
                            "author_id": "me-1",
                            "message": "Обычный текст",
                            "time": "2026-12-26T10:09:00Z",
                            "state": "sent",
                            "type": 1
                        }
                    ])
                    .to_string();
                    write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                } else {
                    write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("p02_e2e.db");
        let svc = super::open_test_service(&db_path);
        svc.login(&base, "me@example.com", "secret", true).await.unwrap();

        let chats = svc.sync_chats().await.unwrap();
        let p2p = chats.iter().find(|c| c.chat_key == "p2p:u-2").unwrap();
        assert_eq!(p2p.last_message_author_id.as_deref(), Some("me-1"));
        assert_eq!(p2p.last_message_author_name.as_deref(), Some("Иванов Сергей"));
        assert!(p2p.last_message_is_outgoing);
        assert_eq!(p2p.last_message_read_time.as_deref(), Some("2026-12-26T10:06:00Z"));
        assert_eq!(p2p.last_read_message_id.as_deref(), Some("m-p2p-1"));
        assert_eq!(p2p.last_message_type, Some(1));
        assert_eq!(p2p.last_message_raw, None);

        let conf = chats.iter().find(|c| c.chat_key == "conf:conf-1").unwrap();
        assert_eq!(conf.member_count, Some(3), "left member must be excluded");
        assert_eq!(conf.last_message_author_id.as_deref(), Some("u-2"));
        assert_eq!(conf.last_message_author_name.as_deref(), Some("Петрова Анна"));
        assert!(!conf.last_message_is_outgoing);
        assert_eq!(conf.last_read_message_id.as_deref(), Some("m-conf-0"));
        assert_eq!(conf.last_message_type, Some(111));
        assert!(
            conf.last_message_raw
                .as_deref()
                .unwrap_or("")
                .contains("<conferencename>Команда</conferencename>")
        );

        // Support lines (including provided lines with 0 users) are persisted in connect.db
        let lines = svc.load_cached_support_lines().unwrap();
        assert_eq!(lines.len(), 2);
        let prov = lines.iter().find(|l| l.id == "line-prov-1").unwrap();
        assert!(prov.is_provided);
        assert_eq!(prov.avatar_url.as_deref(), Some("https://fs.test/line-portal.png"));

        // History messages carry author_avatar_url and raw_message
        let msgs = svc
            .sync_chat_history(conf, None, QueryDirection::Previous, 50)
            .await
            .unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].author_avatar_url.as_deref(), Some("https://fs.test/ava-u2.png"));
        assert!(msgs[0]
            .raw_message
            .as_deref()
            .unwrap_or("")
            .contains("<conferencename>Команда</conferencename>"));
        assert_eq!(msgs[1].author_avatar_url.as_deref(), Some("https://fs.test/ava-me.png"));
        assert_eq!(msgs[1].raw_message, None);

        // Reopen from disk to confirm persistence
        drop(svc);
        let svc2 = super::open_test_service(&db_path);
        let reloaded_conf = svc2
            .load_cached_chats()
            .unwrap()
            .into_iter()
            .find(|c| c.chat_key == "conf:conf-1")
            .unwrap();
        assert_eq!(reloaded_conf.member_count, Some(3));
        assert_eq!(reloaded_conf.last_message_author_id.as_deref(), Some("me-1"));
        assert!(reloaded_conf.last_message_is_outgoing);
        let reloaded_msgs = svc2.load_cached_messages("conf:conf-1").unwrap();
        assert_eq!(reloaded_msgs[0].author_avatar_url.as_deref(), Some("https://fs.test/ava-u2.png"));
        assert!(reloaded_msgs[0].raw_message.is_some());

        server.abort();
    });
}

#[test]
fn test_remember_me_false_keeps_session_volatile_and_does_not_persist() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let base_url_srv = base_url.clone();

        let server = tokio::spawn(async move {
            for _ in 0..12 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");

                let (status, body) = if first_line.starts_with("POST /v1/connect/") {
                    ("200 OK", format!(r#"{{"rest":"{base_url_srv}"}}"#))
                } else if first_line.starts_with("POST /v1/auth/login/") {
                    (
                        "200 OK",
                        r#"{"agent_id":"me-1","token":"volatile-secret-tok"}"#.to_string(),
                    )
                } else if first_line.starts_with("POST /v1/auth/session/") {
                    (
                        "200 OK",
                        r#"{"session_id":"s-1","servers":{"fs":[],"xmpp":{"endpoints":[],"password":"volatile-xmpp-pass"}},"user":{"agent":{"id":"me-1","login":"u@example.com","name":"Анна","surname":"Иванова"}}}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /v2/list/contacts/") {
                    (
                        "200 OK",
                        r#"{"colleagues":[],"business_contacts":[],"conferences":[]}"#.to_string(),
                    )
                } else if first_line.starts_with("GET /v2/list/lines/") {
                    ("200 OK", r#"{"provided":[],"received":[]}"#.to_string())
                } else {
                    ("404 Not Found", "{}".to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("remember_false.db");
        let secrets = std::sync::Arc::new(MemorySecretStore::new());
        let svc = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();

        // First login with remember_me=true to verify a subsequent remember_me=false clears SQLite AND SecretStore.
        let s1 = svc
            .login(&base_url, "u@example.com", "secret123", true)
            .await
            .unwrap();
        assert!(s1.remember_me);
        assert!(LocalStore::open(&db_path).unwrap().load_session().unwrap().is_some());
        assert!(secrets.get_session_secrets(svc.secret_account()).unwrap().is_some());

        // Login with remember_me=false: active in memory, NOT persisted in SQLite or SecretStore.
        let s2 = svc
            .login(&base_url, "u@example.com", "secret123", false)
            .await
            .unwrap();
        assert!(!s2.remember_me);
        assert!(s2.password_md5.is_none());

        // Active process can still read session and call authenticated endpoints.
        let live = svc.load_saved_session().unwrap().expect("volatile session active");
        assert_eq!(live.token, "volatile-secret-tok");
        let chats = svc.sync_chats().await.unwrap();
        assert!(chats.is_empty());

        // SQLite session table and SecretStore must both be empty.
        let raw_store = LocalStore::open(&db_path).unwrap();
        assert!(
            raw_store.load_session().unwrap().is_none(),
            "remember_me=false must never persist session/token to SQLite"
        );
        drop(raw_store);
        assert!(
            secrets.get_session_secrets(svc.secret_account()).unwrap().is_none(),
            "remember_me=false must never persist secrets in SecretStore"
        );

        // Fresh ConnectService instance (simulated restart) must NOT auto-restore.
        drop(svc);
        let reopened = ConnectService::open_with_secret_store(&db_path, secrets).unwrap();
        assert!(
            reopened.load_saved_session().unwrap().is_none(),
            "reopened service must not auto-login after remember_me=false"
        );

        server.abort();
    });
}

#[test]
fn test_auth_deserialization_redacts_body_and_login_does_not_retry_500() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let login_calls = Arc::new(AtomicUsize::new(0));
        let login_calls_srv = login_calls.clone();

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("POST /v1/auth/login/") {
                    let call = login_calls_srv.fetch_add(1, Ordering::SeqCst);
                    if call == 0 {
                        ("500 Internal Server Error", "{}".to_string())
                    } else {
                        // Malformed JSON containing sensitive token text
                        (
                            "200 OK",
                            r#"{"agent_id":123,"token":"TOP-SECRET-TOKEN-999""#.to_string(),
                        )
                    }
                } else if first_line.starts_with("POST /v1/auth/session/") {
                    (
                        "200 OK",
                        r#"{"session_id":123,"servers":{"xmpp":{"password":"XMPP-SECRET-888""#.to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let api = ConnectApiClient::new().unwrap();

        // 1. Login HTTP 500 must NOT retry (exactly 1 request sent).
        let err_500 = api
            .login(&base_url, "u@example.com", &md5_hex("pass"))
            .await
            .unwrap_err();
        assert!(matches!(err_500, ConnectError::ServerError { status: 500, .. }));
        assert_eq!(login_calls.load(Ordering::SeqCst), 1);

        // 2. Login malformed JSON must NOT leak token in error Display/Debug/user_message_ru.
        let err_login_parse = api
            .login(&base_url, "u@example.com", &md5_hex("pass"))
            .await
            .unwrap_err();
        assert!(matches!(err_login_parse, ConnectError::Deserialization(_)));
        assert!(!err_login_parse.to_string().contains("TOP-SECRET-TOKEN-999"));
        assert!(!err_login_parse.user_message_ru().contains("TOP-SECRET-TOKEN-999"));

        // 3. Auth session malformed JSON must NOT leak XMPP password.
        let err_sess_parse = api
            .fetch_auth_session(&base_url, "tok-1")
            .await
            .unwrap_err();
        assert!(matches!(err_sess_parse, ConnectError::Deserialization(_)));
        assert!(!err_sess_parse.to_string().contains("XMPP-SECRET-888"));
        assert!(!err_sess_parse.user_message_ru().contains("XMPP-SECRET-888"));

        server.abort();
    });
}

#[test]
fn test_secret_store_persists_secrets_scrubs_sqlite_and_logout_deletes() {
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let base_url_srv = base_url.clone();

        let server = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("POST /v1/connect/") {
                    ("200 OK", format!(r#"{{"rest":"{base_url_srv}"}}"#))
                } else if first_line.starts_with("POST /v1/auth/login/") {
                    ("200 OK", r#"{"agent_id":"me-1","token":"kr-tok-123"}"#.to_string())
                } else if first_line.starts_with("POST /v1/auth/session/") {
                    (
                        "200 OK",
                        r#"{"session_id":"s-kr","servers":{"fs":[],"xmpp":{"endpoints":[],"password":"kr-xmpp-456"}},"user":{"agent":{"id":"me-1","login":"u@example.com","name":"Анна","surname":"Иванова"}}}"#.to_string(),
                    )
                } else if first_line.starts_with("POST /v1/auth/logout/") {
                    ("200 OK", "{}".to_string())
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("keyring_store.db");
        let secrets = Arc::new(MemorySecretStore::new());
        let svc = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();

        let logged = svc
            .login(&base_url, "u@example.com", "secret123", true)
            .await
            .unwrap();
        assert!(logged.password_md5.is_none());

        // Secrets are in SecretStore (and Debug redacts both fields).
        let stored_sec = secrets
            .get_session_secrets(svc.secret_account())
            .unwrap()
            .expect("secrets must be stored in SecretStore");
        assert_eq!(stored_sec.token, "kr-tok-123");
        assert_eq!(stored_sec.xmpp_password.as_deref(), Some("kr-xmpp-456"));
        let dbg = format!("{stored_sec:?}");
        assert!(!dbg.contains("kr-tok-123"));
        assert!(!dbg.contains("kr-xmpp-456"));
        assert!(dbg.contains("<redacted>"));

        // Raw SQLite row has empty token, xmpp_password, and password_md5!
        let raw_row = LocalStore::open(&db_path)
            .unwrap()
            .load_session()
            .unwrap()
            .expect("metadata row must exist");
        assert_eq!(raw_row.login, "u@example.com");
        assert_eq!(raw_row.token, "");
        assert_eq!(raw_row.xmpp_password, "");
        assert_eq!(raw_row.password_md5.as_deref().unwrap_or(""), "");

        // Reopening service with same SecretStore hydrates full live session.
        let svc2 = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();
        let restored = svc2.load_saved_session().unwrap().expect("session restored");
        assert_eq!(restored.token, "kr-tok-123");
        assert_eq!(restored.xmpp_password, "kr-xmpp-456");
        assert!(restored.password_md5.is_none());

        // Logout deletes entry from SecretStore AND clears SQLite.
        svc2.logout().await.unwrap();
        assert!(secrets.get_session_secrets(svc2.secret_account()).unwrap().is_none());
        assert!(LocalStore::open(&db_path).unwrap().load_session().unwrap().is_none());
        assert!(svc2.load_saved_session().unwrap().is_none());

        server.abort();
    });
}

#[test]
fn test_transparent_migration_from_legacy_plaintext_sqlite() {
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy_plaintext.db");

    // Create schema via LocalStore, then inject legacy plaintext secrets directly via rusqlite.
    {
        let _store = LocalStore::open(&db_path).unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO session (
                id, router_url, rest_url, login, password_md5, agent_id,
                user_display_name, token, remember_me, fs_url,
                session_id, xmpp_url, xmpp_password, xmpp_domain,
                agent_type, partner_id, organization_id, access_to_service_desk, is_imported
             ) VALUES (
                1, 'https://router.test/', 'https://rest.test/', 'legacy@example.com',
                'deadbeefmd5', 'ag-legacy', 'Легаси Юзер', 'legacy-tok-777', 1,
                'https://fs.test/', 's-old', 'wss://xmpp.test/ws', 'legacy-xmpp-888',
                'xmpp.test', 1, NULL, NULL, 1, 0
             )",
            [],
        )
        .unwrap();
    }

    let secrets = Arc::new(MemorySecretStore::new());
    let svc = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();

    // Transparent migration moves token + xmpp_password to SecretStore and scrubs all 3 columns.
    let loaded = svc
        .load_saved_session()
        .unwrap()
        .expect("legacy session must stay logged in after migration");
    assert_eq!(loaded.login, "legacy@example.com");
    assert_eq!(loaded.token, "legacy-tok-777");
    assert_eq!(loaded.xmpp_password, "legacy-xmpp-888");
    assert!(loaded.password_md5.is_none());

    let migrated = secrets
        .get_session_secrets(svc.secret_account())
        .unwrap()
        .expect("migrated secrets in SecretStore");
    assert_eq!(migrated.token, "legacy-tok-777");
    assert_eq!(migrated.xmpp_password.as_deref(), Some("legacy-xmpp-888"));

    // Verify raw SQLite row is completely scrubbed of all 3 secret columns.
    let raw = LocalStore::open(&db_path)
        .unwrap()
        .load_session()
        .unwrap()
        .unwrap();
    assert_eq!(raw.token, "");
    assert_eq!(raw.xmpp_password, "");
    assert_eq!(raw.password_md5.as_deref().unwrap_or(""), "");
    assert_eq!(raw.login, "legacy@example.com");
}

#[test]
fn test_diagnostics_endpoint_dedup_sentry_exclusion_tcp_probe_and_log_redaction() {
    use crate::models::{EndpointResponse, MediaServerResponse, ServersResponse, VcsServerResponse};
    use tokio::net::TcpListener;

    let servers = ServersResponse {
        fs: vec![
            EndpointResponse {
                host: Some("fs.1c-connect.com".to_string()),
                port: Some(443),
                secure: true,
                ..Default::default()
            },
            EndpointResponse {
                host: Some("FS.1C-CONNECT.COM".to_string()), // duplicate case-insensitive
                port: Some(443),
                secure: true,
                ..Default::default()
            },
        ],
        rda: vec![EndpointResponse {
            host: Some("rda.1c-connect.com".to_string()),
            port: Some(4433), // non-443 secure -> downgraded to TCP
            secure: true,
            ..Default::default()
        }],
        log: vec![EndpointResponse {
            host: Some("sentry.1c-connect.com".to_string()), // excluded!
            port: Some(443),
            secure: true,
            ..Default::default()
        }],
        media: Some(MediaServerResponse {
            endpoints: vec![EndpointResponse {
                host: Some("media.1c-connect.com".to_string()),
                port: Some(3478),
                secure: false,
                ..Default::default()
            }],
        }),
        vcs: vec![VcsServerResponse {
            host: Some("vcs.1c-connect.com".to_string()),
            port: Some(443),
            secure: true,
            ..Default::default()
        }],
        ..Default::default()
    };

    let extra = extract_targets_from_servers(&servers);
    assert!(
        !extra.iter().any(|t| t.host.to_ascii_lowercase().contains("sentry")),
        "sentry hosts must be excluded"
    );
    assert_eq!(
        extra
            .iter()
            .filter(|t| t.host.eq_ignore_ascii_case("fs.1c-connect.com"))
            .count(),
        1,
        "duplicate (host, port) must be deduplicated"
    );
    let rda = extra.iter().find(|t| t.host == "rda.1c-connect.com").unwrap();
    assert_eq!(rda.port, 4433);
    assert_eq!(rda.protocol, HostCheckProtocol::Tcp);

    let session = SessionState {
        router_url: "https://router.1c-connect.com/".to_string(),
        rest_url: "https://api.1c-connect.com/".to_string(),
        fs_url: "https://fs.1c-connect.com/".to_string(),
        xmpp_url: "wss://xmpp.1c-connect.com:5280/ws".to_string(),
        ..SessionState::default()
    };
    let all = collect_host_check_targets(Some(&session), &extra, None);
    assert!(all.iter().any(|t| t.host == "updates.1c-connect.com" && t.port == 443 && t.protocol == HostCheckProtocol::Https));
    assert!(all.iter().any(|t| t.host == "router.1c-connect.com" && t.port == 443));
    assert!(all.iter().any(|t| t.host == "1c-connect.com" && t.port == 443));
    assert!(all.iter().any(|t| t.host == "xmpp.1c-connect.com" && t.port == 5280 && t.protocol == HostCheckProtocol::Tcp));
    assert_eq!(
        all.iter()
            .filter(|t| t.host.eq_ignore_ascii_case("fs.1c-connect.com") && t.port == 443)
            .count(),
        1
    );

    // Real parallel TCP probe against a local open socket + a closed port.
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let open_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open_port = open_listener.local_addr().unwrap().port();
        let accept_task = tokio::spawn(async move {
            let _ = open_listener.accept().await;
        });

        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let targets = vec![
            HostCheckTarget {
                label: "Open Local".to_string(),
                host: "127.0.0.1".to_string(),
                port: open_port,
                protocol: HostCheckProtocol::Tcp,
            },
            HostCheckTarget {
                label: "Closed Local".to_string(),
                host: "127.0.0.1".to_string(),
                port: closed_port,
                protocol: HostCheckProtocol::Tcp,
            },
        ];
        let results = probe_hosts_parallel(targets).await;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].status, HostCheckStatus::Available);
        assert!(results[0].latency_ms.is_some());
        assert_eq!(results[0].remote_addr.as_deref(), Some("127.0.0.1"));
        assert_eq!(results[1].status, HostCheckStatus::Unavailable);

        // Log formatting and secret redaction (including multi-URL reqwest target + proxy errors)
        let mut with_secret = results.clone();
        with_secret[1].detail =
            "error sending request for url (https://api.1c-connect.com/v1/ping): proxy http://alice:supersecret@proxy.local:8080/ and https://bob:pw2@p2.local:3128/ Bearer top_secret_tok password=12345 token=abc"
                .to_string();
        let log = format_diagnostics_log(&with_secret);
        assert!(log.starts_with("Proxy: mode=WITHOUT_PROXY"));
        assert!(log.contains("[OK]"));
        assert!(log.contains("[FAIL]"));
        assert!(log.contains("https://api.1c-connect.com/v1/ping"), "non-secret target URL must remain readable: {log}");
        assert!(!log.contains("supersecret"), "first proxy URL password must be redacted: {log}");
        assert!(!log.contains("pw2"), "second proxy URL password must be redacted: {log}");
        assert!(!log.contains("top_secret_tok"), "Bearer token must be redacted: {log}");
        assert!(!log.contains("12345"), "password= must be redacted: {log}");
        assert!(!log.contains("token=abc"), "token= must be redacted: {log}");

        accept_task.abort();
    });
}

#[test]
fn test_active_sessions_null_deser_delete_single_all_and_qr_token() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    // 1. Explicit JSON nulls deserialize cleanly and Debug redacts tokens.
    let raw_sessions = serde_json::json!([
        {
            "token": null,
            "session_id": null,
            "end_at": null,
            "device_name": null,
            "location_name": null,
            "app_type": null
        },
        {
            "token": "tok-secret-999",
            "session_id": "sess-2",
            "end_at": "2026-12-29T10:00:00Z",
            "device_name": "Pixel 9",
            "location_name": "Москва",
            "app_type": 3
        }
    ]);
    let parsed_sessions: Vec<ActiveSessionResponse> = serde_json::from_value(raw_sessions).unwrap();
    assert_eq!(parsed_sessions.len(), 2);
    assert_eq!(parsed_sessions[0].device_name, "");
    assert!(!format!("{:?}", parsed_sessions[1]).contains("tok-secret-999"));

    let raw_qr = serde_json::json!({ "token": null, "expired_at": null });
    let parsed_qr: AuthorizationQrCodeResponse = serde_json::from_value(raw_qr).unwrap();
    assert_eq!(parsed_qr.token, "");
    assert_eq!(parsed_qr.expired_at, "");

    // 2. End-to-end HTTP GET/DELETE v1/auth/login/ and GET v1/auth/login/token/
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let delete_bodies = Arc::new(Mutex::new(Vec::<String>::new()));
        let delete_bodies_srv = delete_bodies.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let del_log = delete_bodies_srv.clone();
                tokio::spawn(async move {
                    let (req, body) = read_http_request(&mut sock).await;
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("GET /v1/auth/login/token/") {
                        let resp = serde_json::json!({
                            "token": "qr-abc-123",
                            "expired_at": "2026-12-30T15:00:00+03:00"
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
                    } else if first.starts_with("GET /v1/auth/login/") {
                        let resp = serde_json::json!([
                            {
                                "token": "live-tok",
                                "session_id": "s-cur",
                                "end_at": null,
                                "device_name": "Windows 11",
                                "location_name": "Москва",
                                "app_type": 1
                            },
                            {
                                "token": "tok-other",
                                "session_id": "s-other",
                                "end_at": null,
                                "device_name": "iPhone",
                                "location_name": "Казань",
                                "app_type": 4
                            }
                        ])
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", resp.as_bytes()).await;
                    } else if first.starts_with("DELETE /v1/auth/login/") {
                        del_log
                            .lock()
                            .unwrap()
                            .push(String::from_utf8_lossy(&body).to_string());
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    } else {
                        write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("devices_qr.db");
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                login: "u@example.com".to_string(),
                agent_id: "me-1".to_string(),
                token: "live-tok".to_string(),
                remember_me: true,
                session_id: "s-cur".to_string(),
                ..SessionState::default()
            },
        );

        let list = svc.fetch_active_sessions().await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].token, "tok-other");

        svc.terminate_active_session(Some("tok-other")).await.unwrap();
        svc.terminate_active_session(None).await.unwrap();

        let recorded = delete_bodies.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        let b0: serde_json::Value = serde_json::from_str(&recorded[0]).unwrap();
        assert_eq!(b0["token"], serde_json::json!("tok-other"));
        let b1: serde_json::Value = serde_json::from_str(&recorded[1]).unwrap();
        assert!(b1.as_object().unwrap().contains_key("token"));
        assert!(b1["token"].is_null(), "all-other terminate must send {{\"token\":null}}, got {}", recorded[1]);

        let qr = svc.fetch_login_qr_token().await.unwrap();
        assert_eq!(qr.token, "qr-abc-123");
        assert_eq!(qr.expired_at, "2026-12-30T15:00:00+03:00");
        assert!(!format!("{qr:?}").contains("qr-abc-123"));

        server.abort();
    });
}
