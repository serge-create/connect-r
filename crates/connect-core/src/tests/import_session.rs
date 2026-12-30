use crate::*;

#[test]
fn test_read_encrypted_sqlite3mc_shared_settings_with_wal_and_immutability() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("shared.settings");

    // 1. Create encrypted DB with initial row and WAL mode.
    write_encrypted_test_shared_settings(
        &db_path,
        "CREATE TABLE authData (
            userId TEXT NOT NULL,
            login TEXT NOT NULL,
            token TEXT NOT NULL,
            timeDelta INTEGER NOT NULL,
            rememberMe INTEGER NOT NULL
        );
        CREATE TABLE prefsGlobalData (
            apiUrl TEXT,
            noipApiUrl TEXT
        );
        INSERT INTO authData (userId, login, token, timeDelta, rememberMe)
        VALUES ('uid-1', 'old@example.com', 'old-tok', 0, 1);
        INSERT INTO prefsGlobalData (apiUrl, noipApiUrl)
        VALUES ('https://rest.example.com/', '');",
        false,
    )
    .unwrap();

    // 2. Write an updated token that stays uncheckpointed inside shared.settings-wal!
    write_encrypted_test_shared_settings(
        &db_path,
        "UPDATE authData SET userId = 'uid-42', login = 'ivanov@example.com', token = 'secret-wal-token-999', rememberMe = 1;",
        true,
    )
    .unwrap();

    let wal_path = dir.path().join("shared.settings-wal");
    assert!(wal_path.exists(), "expected -wal file to exist for WAL read test");

    // Record original bytes + timestamps before reading to verify zero mutation.
    let orig_db_bytes = std::fs::read(&db_path).unwrap();
    let orig_wal_bytes = std::fs::read(&wal_path).unwrap();
    assert!(
        !orig_db_bytes.starts_with(b"SQLite format 3\0"),
        "database header must be encrypted, not plaintext SQLite"
    );

    let detected = detect_original_connect_session_from_path(&db_path, None)
        .unwrap()
        .expect("expected detected session");
    assert_eq!(detected.user_id, "uid-42");
    assert_eq!(detected.login, "ivanov@example.com");
    assert_eq!(detected.token, "secret-wal-token-999");
    assert_eq!(detected.api_url, "https://rest.example.com/");
    assert!(detected.remember_me);
    assert!(!detected.original_running);

    // Debug must NEVER leak the raw token!
    let dbg = format!("{detected:?}");
    assert!(dbg.contains("<redacted>"));
    assert!(!dbg.contains("secret-wal-token-999"));

    // Original files must remain byte-for-byte untouched!
    assert_eq!(std::fs::read(&db_path).unwrap(), orig_db_bytes);
    assert_eq!(std::fs::read(&wal_path).unwrap(), orig_wal_bytes);

    // Missing or empty file returns Ok(None).
    let missing = dir.path().join("does_not_exist.settings");
    assert!(detect_original_connect_session_from_path(&missing, None)
        .unwrap()
        .is_none());
    let empty = dir.path().join("empty.settings");
    std::fs::write(&empty, b"").unwrap();
    assert!(detect_original_connect_session_from_path(&empty, None)
        .unwrap()
        .is_none());
}

#[test]
fn test_read_only_live_shared_settings_if_present() {
    if let Some(live_path) = default_original_shared_settings_path() {
        if live_path.exists() {
            let res = detect_original_connect_session()
                .expect("should read live shared.settings via shared snapshot without error");
            if let Some(sess) = res {
                assert!(!sess.login.is_empty());
                assert!(!sess.token.is_empty());
                // Verify Debug never prints token even for live session
                let dbg = format!("{sess:?}");
                assert!(dbg.contains("<redacted>"));
                assert!(!dbg.contains(&sess.token));
            }
        }
    }
}
