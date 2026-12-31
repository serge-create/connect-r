use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_model::demo::{
    start_demo_server, start_demo_server_with_options, DEMO_AUTH_TOKEN, MAX_DEMO_BODY_BYTES,
};
use app_model::{AppCommand, AppConfig, AppController, AppEvent};
use connect_core::MemorySecretStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn send_raw_http(addr: &str, raw_request: &str) -> String {
    let mut sock = TcpStream::connect(addr).await.expect("connect to demo server");
    sock.write_all(raw_request.as_bytes())
        .await
        .expect("write raw HTTP request");
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), sock.read_to_end(&mut buf)).await;
    String::from_utf8_lossy(&buf).to_string()
}

fn addr_from_base_url(base_url: &str) -> String {
    let u = url::Url::parse(base_url).expect("valid demo base_url");
    format!(
        "{}:{}",
        u.host_str().expect("host"),
        u.port().expect("port")
    )
}

#[test]
fn demo_server_enforces_bearer_auth_and_content_length_limit() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let server = start_demo_server().await.unwrap();
        let addr = addr_from_base_url(&server.base_url);

        // 1. Protected routes without Authorization header -> 401 Unauthorized
        for req in [
            format!("DELETE /v1/auth/login/ HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"),
            format!("PUT /v1/ticket/ HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"),
            format!("POST /app/api/v1/upload/ticket/ HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"),
            format!("GET /v2/list/contacts/ HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
            format!("GET /demo-media/avatar_me.png HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        ] {
            let resp = send_raw_http(&addr, &req).await;
            assert!(
                resp.starts_with("HTTP/1.1 401 Unauthorized"),
                "expected 401 without Authorization header, got: {resp}"
            );
        }

        // 2. Protected route with wrong Bearer token -> 401 Unauthorized
        let bad_tok_req = format!(
            "GET /v2/list/contacts/ HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer wrong-token\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(&addr, &bad_tok_req).await;
        assert!(
            resp.starts_with("HTTP/1.1 401 Unauthorized"),
            "expected 401 with invalid Bearer token, got: {resp}"
        );

        // 3. Protected route with valid demo Bearer token -> 200 OK
        let ok_req = format!(
            "GET /v2/list/contacts/ HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {DEMO_AUTH_TOKEN}\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(&addr, &ok_req).await;
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "expected 200 with valid Bearer token, got: {resp}"
        );

        // 4. Public auth routes still work without Authorization
        let connect_req = format!(
            "POST /v1/connect/ HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        let resp = send_raw_http(&addr, &connect_req).await;
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "expected 200 on public /v1/connect/, got: {resp}"
        );

        // 5. Content-Length exceeding 16 MiB -> 413 Payload Too Large (even without sending body)
        let too_large = MAX_DEMO_BODY_BYTES + 1;
        let oversize_req = format!(
            "POST /app/api/v1/upload/ticket/ HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {DEMO_AUTH_TOKEN}\r\nContent-Length: {too_large}\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(&addr, &oversize_req).await;
        assert!(
            resp.starts_with("HTTP/1.1 413 Payload Too Large"),
            "expected 413 for Content-Length > 16 MiB, got: {resp}"
        );

        // 6. Enormous overflowing Content-Length -> 413 Payload Too Large
        let overflow_req = format!(
            "PUT /v1/ticket/ HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {DEMO_AUTH_TOKEN}\r\nContent-Length: 999999999999999999999999\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(&addr, &overflow_req).await;
        assert!(
            resp.starts_with("HTTP/1.1 413 Payload Too Large"),
            "expected 413 for overflowing Content-Length, got: {resp}"
        );
    });
}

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
fn logout_and_forced_logout_purge_media_disk_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let media_dir = tmp.path().join("media");
    let seed_cache = |media_dir: &std::path::Path| {
        for sub in ["avatars", "previews", "audio", "clipboard", "downloads"] {
            let d = media_dir.join(sub);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("cached.bin"), b"sensitive-session-media").unwrap();
        }
    };

    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start_demo_server_with_options(true)).unwrap();
    let base_url = server.base_url.clone();

    let events: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = events.clone();
    let cfg = AppConfig {
        db_path: tmp.path().join("logout_cache.db"),
        media_dir: media_dir.clone(),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start_with_secret_store(
        cfg,
        Arc::new(MemorySecretStore::new()),
        Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
    )
    .unwrap();

    // 1. Forced logout (first contacts call returns 401 -> force_logout_to_login)
    seed_cache(&media_dir);
    ctrl.send(AppCommand::Login {
        server_url: base_url.clone(),
        login: "user@example.com".to_string(),
        password: "secret".to_string(),
        remember_me: true,
    });
    assert!(
        wait_for_event(&events, Duration::from_secs(8), |e| {
            matches!(e, AppEvent::RequireLogin { message: Some(_), .. })
        }),
        "expected forced RequireLogin after 401"
    );
    for sub in ["avatars", "previews", "audio", "clipboard"] {
        assert!(
            !media_dir.join(sub).join("cached.bin").exists(),
            "forced logout must remove media/{sub}/cached.bin"
        );
    }
    assert!(
        media_dir.join("downloads").join("cached.bin").exists(),
        "downloads dir must remain untouched"
    );

    // 2. Normal login + explicit Logout
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::Login {
        server_url: base_url,
        login: "user@example.com".to_string(),
        password: "secret".to_string(),
        remember_me: true,
    });
    assert!(wait_for_event(&events, Duration::from_secs(8), |e| {
        matches!(e, AppEvent::ChatsReplaced { chats, .. } if !chats.is_empty())
    }));

    seed_cache(&media_dir);
    events.lock().unwrap().clear();
    ctrl.send(AppCommand::Logout);
    assert!(wait_for_event(&events, Duration::from_secs(5), |e| {
        matches!(e, AppEvent::RequireLogin { message: None, .. })
    }));
    for sub in ["avatars", "previews", "audio", "clipboard"] {
        assert!(
            !media_dir.join(sub).join("cached.bin").exists(),
            "explicit logout must remove media/{sub}/cached.bin"
        );
    }
    assert!(media_dir.join("downloads").join("cached.bin").exists());

    ctrl.shutdown();
}
