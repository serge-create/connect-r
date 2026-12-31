use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_model::{AppCommand, AppConfig, AppController, AppEvent};
use connect_core::{
    ActiveSessionResponse, LocalStore, MemorySecretStore, SecretStore, SessionSecrets,
    SessionState,
};

fn wait_for_event<F>(events: &Arc<Mutex<Vec<AppEvent>>>, timeout: Duration, pred: F) -> bool
where
    F: Fn(&AppEvent) -> bool,
{
    let start = Instant::now();
    while start.elapsed() < timeout {
        if events.lock().unwrap().iter().any(&pred) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

#[test]
fn demo_wave3_conference_mute_birthdays_and_clients_period() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        db_path: dir.path().join("wave3_demo.db"),
        media_dir: dir.path().join("media"),
        demo_mode: true,
        use_memory_secret_store: true,
        ..AppConfig::default()
    };

    let events: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = events.clone();
    let ctrl = AppController::start(
        cfg,
        Arc::new(move |ev| {
            ev_sink.lock().unwrap().push(ev);
        }),
    )
    .unwrap();

    ctrl.send(AppCommand::Init);
    assert!(
        wait_for_event(&events, Duration::from_secs(10), |e| {
            matches!(e, AppEvent::ChatsReplaced { chats, .. } if !chats.is_empty())
        }),
        "expected initial ChatsReplaced in demo mode"
    );

    // 1. Provided lines flag + birthdays + initial conference mute flags
    {
        let evs = events.lock().unwrap();
        let has_provided = evs.iter().any(|e| {
            matches!(
                e,
                AppEvent::ClientLinesUpdated {
                    has_provided_lines: true,
                    ..
                }
            )
        });
        assert!(has_provided, "expected has_provided_lines == true in demo");

        let chats = evs
            .iter()
            .rev()
            .find_map(|e| match e {
                AppEvent::ChatsReplaced { chats, .. } => Some(chats.clone()),
                _ => None,
            })
            .unwrap();
        let petrova = chats.iter().find(|c| c.target_id == "u-petrova").unwrap();
        assert!(petrova.birthday.is_some(), "expected Petrova birthday");
        let kozlova = chats.iter().find(|c| c.target_id == "u-kozlova").unwrap();
        assert_eq!(
            kozlova.birthday, None,
            "sentinel 0001-01-01 birthday must normalize to None"
        );
        let conf_work = chats.iter().find(|c| c.target_id == "conf-work").unwrap();
        assert!(conf_work.notifications_enabled);
        let conf_release = chats.iter().find(|c| c.target_id == "conf-release").unwrap();
        assert!(!conf_release.notifications_enabled);
    }

    // 2. Mute conf-work -> ChatUpdated + ActiveChatHeader reflect muted state
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::SetWindowFocused(false));
    ctrl.send(AppCommand::SetConferenceNotifications {
        chat_id: "conf-work".to_string(),
        enabled: false,
    });
    assert!(
        wait_for_event(&events, Duration::from_secs(5), |e| {
            matches!(
                e,
                AppEvent::ChatUpdated { chat, .. }
                if chat.chat_key == "conf:conf-work" && !chat.notifications_enabled
            )
        }),
        "expected ChatUpdated with notifications_enabled == false"
    );

    // 3. Incoming message on muted conference must NOT emit IncomingNotification
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: "conf:conf-work".to_string(),
        text: "Muted ping".to_string(),
    });
    assert!(wait_for_event(&events, Duration::from_secs(3), |e| {
        matches!(e, AppEvent::ChatUpdated { chat, .. } if chat.chat_key == "conf:conf-work")
    }));
    std::thread::sleep(Duration::from_millis(80));
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, AppEvent::IncomingNotification { .. })),
        "muted conference must suppress IncomingNotification"
    );

    // 4. Unmute conf-work -> incoming message DOES emit IncomingNotification
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::SetConferenceNotifications {
        chat_id: "conf:conf-work".to_string(),
        enabled: true,
    });
    assert!(wait_for_event(&events, Duration::from_secs(5), |e| {
        matches!(
            e,
            AppEvent::ChatUpdated { chat, .. }
            if chat.chat_key == "conf:conf-work" && chat.notifications_enabled
        )
    }));
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: "conf:conf-work".to_string(),
        text: "Unmuted ping".to_string(),
    });
    assert!(
        wait_for_event(&events, Duration::from_secs(3), |e| {
            matches!(
                e,
                AppEvent::IncomingNotification { chat_key, .. } if chat_key == "conf:conf-work"
            )
        }),
        "unmuted conference must emit IncomingNotification when unfocused"
    );

    // 5. Clients period update reloads chats cleanly
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::SetClientsPeriodDays(90));
    assert!(
        wait_for_event(&events, Duration::from_secs(5), |e| {
            matches!(e, AppEvent::ChatsReplaced { chats, .. } if !chats.is_empty())
        }),
        "SetClientsPeriodDays should trigger immediate chats/lines reload"
    );

    ctrl.shutdown();
}

#[test]
fn active_sessions_offline_cache_fallback_sets_from_cache() {
    use tokio::io::AsyncWriteExt;

    let rt = tokio::runtime::Runtime::new().unwrap();
    let base_url = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..16 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                // Immediately reject with 503 so tests do not wait for Windows TCP SYN timeouts.
                let body = r#"{"error":"offline"}"#;
                let resp = format!(
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        format!("http://{addr}/")
    });

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("offline_sessions.db");
    let secrets = Arc::new(MemorySecretStore::new());

    // Pre-populate saved session + cached active sessions in SQLite.
    let session = SessionState {
        router_url: base_url.clone(),
        rest_url: base_url.clone(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        session_id: "sid-cur".to_string(),
        user_display_name: "Иванов Иван".to_string(),
        user_email: "me@example.com".to_string(),
        token: "tok-offline".to_string(),
        remember_me: true,
        ..SessionState::default()
    };
    {
        let store = LocalStore::open(&db_path).unwrap();
        store.save_session(&session).unwrap();
        store
            .save_cached_active_sessions(&[
                ActiveSessionResponse {
                    token: "tok-cur".to_string(),
                    session_id: "sid-cur".to_string(),
                    end_at: None,
                    device_name: "Desktop-Main".to_string(),
                    location_name: "Москва".to_string(),
                    app_type: 1,
                },
                ActiveSessionResponse {
                    token: "tok-mob".to_string(),
                    session_id: "sid-mob".to_string(),
                    end_at: Some("2026-12-30T10:00:00Z".to_string()),
                    device_name: "Android-Phone".to_string(),
                    location_name: "Казань".to_string(),
                    app_type: 2,
                },
            ])
            .unwrap();
    }
    let account = connect_core::secret_account_for_db_path(&db_path);
    secrets
        .set_session_secrets(
            &account,
            &SessionSecrets {
                token: "tok-offline".to_string(),
                xmpp_password: None,
            },
        )
        .unwrap();

    let cfg = AppConfig {
        db_path,
        media_dir: dir.path().join("media"),
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url,
        ..AppConfig::default()
    };
    let events: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = events.clone();
    let ctrl = AppController::start_with_secret_store(
        cfg,
        secrets,
        Arc::new(move |ev| {
            ev_sink.lock().unwrap().push(ev);
        }),
    )
    .unwrap();

    ctrl.send(AppCommand::Init);
    assert!(wait_for_event(&events, Duration::from_secs(5), |e| {
        matches!(e, AppEvent::SessionReady { .. })
    }));

    events.lock().unwrap().clear();
    ctrl.send(AppCommand::LoadActiveSessions);
    assert!(
        wait_for_event(&events, Duration::from_secs(10), |e| {
            matches!(
                e,
                AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    from_cache: true,
                    current: Some(_),
                    others,
                    error: Some(_),
                } if others.len() == 1 && others[0].device_name == "Android-Phone" && others[0].token.is_empty()
            )
        }),
        "expected offline ActiveSessionsUpdated fallback from SQLite cache: {:?}",
        events.lock().unwrap()
    );

    ctrl.shutdown();
    drop(rt);
}

#[test]
fn set_clients_period_before_init_does_not_double_sync_and_failed_mute_rolls_back_header() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let rt = tokio::runtime::Runtime::new().unwrap();
    let contacts_hits = Arc::new(AtomicUsize::new(0));
    let lines_queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let c_hits = contacts_hits.clone();
    let l_queries = lines_queries.clone();

    let base_url = rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..16 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("").to_string();
                let (status, body) = if first.starts_with("GET /v2/list/contacts/") {
                    c_hits.fetch_add(1, Ordering::SeqCst);
                    (
                        "200 OK",
                        r#"{"colleagues":[],"business_contacts":[],"conferences":[{"id":"conf-err","name":"Группа","notifications_enabled":true}]}"#,
                    )
                } else if first.starts_with("GET /v2/list/lines/") {
                    l_queries.lock().unwrap().push(first);
                    ("200 OK", r#"{"received":[],"provided":[]}"#)
                } else if first.starts_with("PATCH /v2/conference/") {
                    ("500 Internal Server Error", r#"{"error":"boom"}"#)
                } else {
                    ("200 OK", "[]")
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        format!("http://{addr}/")
    });

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("pre_init_period.db");
    let secrets = Arc::new(MemorySecretStore::new());
    let session = SessionState {
        router_url: base_url.clone(),
        rest_url: base_url.clone(),
        login: "me@example.com".to_string(),
        agent_id: "me-1".to_string(),
        session_id: "sid-1".to_string(),
        user_display_name: "Иванов Иван".to_string(),
        user_email: "me@example.com".to_string(),
        token: "tok-1".to_string(),
        remember_me: true,
        ..SessionState::default()
    };
    {
        let store = LocalStore::open(&db_path).unwrap();
        store.save_session(&session).unwrap();
    }
    let account = connect_core::secret_account_for_db_path(&db_path);
    secrets
        .set_session_secrets(
            &account,
            &SessionSecrets {
                token: "tok-1".to_string(),
                xmpp_password: None,
            },
        )
        .unwrap();

    let cfg = AppConfig {
        db_path,
        media_dir: dir.path().join("media"),
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url,
        ..AppConfig::default()
    };
    let events: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = events.clone();
    let ctrl = AppController::start_with_secret_store(
        cfg,
        secrets,
        Arc::new(move |ev| {
            ev_sink.lock().unwrap().push(ev);
        }),
    )
    .unwrap();

    // Queue SetClientsPeriodDays BEFORE Init (just like main.rs startup).
    ctrl.send(AppCommand::SetClientsPeriodDays(90));
    ctrl.send(AppCommand::Init);

    assert!(wait_for_event(&events, Duration::from_secs(5), |e| {
        matches!(e, AppEvent::ChatsReplaced { chats, .. } if chats.iter().any(|c| c.target_id == "conf-err"))
    }));
    std::thread::sleep(Duration::from_millis(120));

    assert_eq!(
        contacts_hits.load(Ordering::SeqCst),
        1,
        "SetClientsPeriodDays before Init must not trigger a premature/double sync"
    );
    let qs = lines_queries.lock().unwrap().clone();
    assert_eq!(qs.len(), 1, "expected exactly 1 lines request, got {qs:?}");
    assert!(
        qs[0].contains("period=90"),
        "Init sync should use the pre-configured period=90, got {:?}",
        qs[0]
    );

    // Select active conference, then fail PATCH -> ActiveChatHeader must re-emit with notifications_enabled: true (rollback).
    ctrl.send(AppCommand::SelectChat {
        chat_key: "conf:conf-err".to_string(),
    });
    assert!(wait_for_event(&events, Duration::from_secs(5), |e| {
        matches!(
            e,
            AppEvent::ActiveChatHeader {
                chat_key,
                notifications_enabled: true,
                ..
            } if chat_key == "conf:conf-err"
        )
    }));

    events.lock().unwrap().clear();
    ctrl.send(AppCommand::SetConferenceNotifications {
        chat_id: "conf-err".to_string(),
        enabled: false,
    });
    assert!(
        wait_for_event(&events, Duration::from_secs(5), |e| {
            matches!(
                e,
                AppEvent::ActiveChatHeader {
                    chat_key,
                    notifications_enabled: true,
                    ..
                } if chat_key == "conf:conf-err"
            )
        }),
        "failed SetConferenceNotifications must re-emit ActiveChatHeader to roll back optimistic toggle"
    );

    ctrl.shutdown();
    drop(rt);
}
