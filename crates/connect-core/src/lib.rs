use std::path::{Path, PathBuf};

pub mod api;
pub mod diagnostics;
pub mod error;
pub mod import_session;
pub mod models;
pub mod secrets;
pub mod service;
pub mod storage;
pub mod tickets;
pub mod xmpp;

pub const DEFAULT_ROUTER_URL: &str = "https://router.1c-connect.com/";
pub const APP_VERSION: &str = "5.5.6.2489";
pub const CLIENT_MODE: &str = "Work";
pub const APP_TYPE_WINDOWS: i32 = 1;
pub const USER_AGENT: &str = "Connect V (WINDOWS amd64) 5.5.6.2489 Windows";
#[deprecated(note = "use default_db_path() instead")]
pub const DEFAULT_DB_PATH: &str = "connect.db";

#[cfg(windows)]
pub(crate) fn windows_local_appdata_known_folder() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

    struct CoTaskMemGuard(*mut u16);
    impl Drop for CoTaskMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CoTaskMemFree(self.0.cast());
                }
            }
        }
    }

    let mut raw: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw) };
    // MSDN SHGetKnownFolderPath contract: caller must always free non-null `raw` via CoTaskMemFree,
    // even when `hr < 0`.
    let _guard = CoTaskMemGuard(raw);
    if hr < 0 || raw.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *raw.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw, len);
        let os = OsString::from_wide(slice);
        if os.is_empty() {
            None
        } else {
            Some(PathBuf::from(os))
        }
    }
}

#[cfg(windows)]
pub(crate) fn alloc_token_user_buf(needed_bytes: usize) -> Vec<usize> {
    let word = std::mem::size_of::<usize>();
    let words = needed_bytes.div_ceil(word).max(1);
    vec![0usize; words]
}

#[cfg(windows)]
pub(crate) fn validate_token_user_ptr(
    ptr: *const u8,
    buf_bytes: usize,
    needed_bytes: usize,
) -> std::io::Result<*const windows_sys::Win32::Security::TOKEN_USER> {
    use windows_sys::Win32::Security::TOKEN_USER;

    let min_size = std::mem::size_of::<TOKEN_USER>();
    let align = std::mem::align_of::<TOKEN_USER>();
    if needed_bytes < min_size || buf_bytes < needed_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "TokenUser buffer too small: needed={needed_bytes}, cap={buf_bytes}, min={min_size}"
            ),
        ));
    }
    if ptr.is_null() || ptr.align_offset(align) != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("TokenUser buffer misaligned for alignment {align}"),
        ));
    }
    Ok(ptr.cast::<TOKEN_USER>())
}

/// Applies a protected NTFS DACL granting `FILE_ALL_ACCESS` ONLY to the current
/// user, `NT AUTHORITY\SYSTEM`, and `BUILTIN\Administrators` (inheritance
/// stripped, blocking `Users`, `Authenticated Users`, and `Everyone`) via an
/// open handle (`CreateFileW` + `FILE_FLAG_OPEN_REPARSE_POINT` +
/// `SetSecurityInfo`), refusing symlinks and NTFS junctions and setting
/// `OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE` only on directories (`0` for
/// files). No-op on non-Windows platforms.
#[cfg(windows)]
pub fn apply_owner_only_dacl(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SET_ACCESS,
        SE_FILE_OBJECT, TRUSTEE_IS_ALIAS, TRUSTEE_IS_SID, TRUSTEE_IS_USER,
        TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        CreateWellKnownSid, GetTokenInformation, TokenUser, WinBuiltinAdministratorsSid,
        WinLocalSystemSid, ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        OBJECT_INHERIT_ACE, PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_MAX_SID_SIZE,
        TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ALL_ACCESS,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalAclGuard(*mut ACL);
    impl Drop for LocalAclGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0.cast());
                }
            }
        }
    }

    // 1. Open target without following symlinks/junctions so we inspect and apply DACL on the
    //    same handle (eliminating symlink/junction traversal and TOCTOU).
    let mut wide_path: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide_path.push(0);
    let file_handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            WRITE_DAC | READ_CONTROL | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if file_handle == INVALID_HANDLE_VALUE || file_handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let _file_guard = HandleGuard(file_handle);

    let mut file_info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file_handle, &mut file_info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if (file_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to apply owner-only DACL to symlink/reparse point: {}",
                path.display()
            ),
        ));
    }
    let is_dir = (file_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;

    // 2. Query current process user SID into a properly aligned Vec<usize>.
    let mut token: HANDLE = std::ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 || token.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let _token_guard = HandleGuard(token);

    let mut needed: u32 = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        let last = std::io::Error::last_os_error();
        return Err(std::io::Error::new(
            last.kind(),
            format!("GetTokenInformation size query failed (needed={needed}): {last}"),
        ));
    }
    let mut buf = alloc_token_user_buf(needed as usize);
    let buf_bytes = std::mem::size_of_val(buf.as_slice());
    let buf_bytes_u32 = u32::try_from(buf_bytes).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "TokenUser buffer size overflow",
        )
    })?;
    let mut returned: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            buf_bytes_u32,
            &mut returned,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let token_user_ptr =
        validate_token_user_ptr(buf.as_ptr().cast::<u8>(), buf_bytes, returned as usize)?;
    let user_sid = unsafe { (*token_user_ptr).User.Sid };
    if user_sid.is_null() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "TokenUser returned null SID",
        ));
    }

    // 3. Build protected DACL granting full access only to the current user,
    //    NT AUTHORITY\SYSTEM, and BUILTIN\Administrators (stripping Users,
    //    Authenticated Users, and Everyone; inheritance flags ONLY on dirs).
    let inheritance = if is_dir {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        0
    };

    let mut system_sid_buf = [0u64; 10]; // 80 bytes >= SECURITY_MAX_SID_SIZE (68)
    let mut system_sid_len: u32 = SECURITY_MAX_SID_SIZE;
    if unsafe {
        CreateWellKnownSid(
            WinLocalSystemSid,
            std::ptr::null_mut(),
            system_sid_buf.as_mut_ptr().cast(),
            &mut system_sid_len,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }

    let mut admins_sid_buf = [0u64; 10];
    let mut admins_sid_len: u32 = SECURITY_MAX_SID_SIZE;
    if unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            admins_sid_buf.as_mut_ptr().cast(),
            &mut admins_sid_len,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }

    let eas = [
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: std::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_USER,
                ptstrName: user_sid.cast::<u16>(),
            },
        },
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: std::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: system_sid_buf.as_mut_ptr().cast::<u16>(),
            },
        },
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: std::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_ALIAS,
                ptstrName: admins_sid_buf.as_mut_ptr().cast::<u16>(),
            },
        },
    ];

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let rc = unsafe {
        SetEntriesInAclW(
            eas.len() as u32,
            eas.as_ptr(),
            std::ptr::null_mut(),
            &mut new_dacl,
        )
    };
    if rc != ERROR_SUCCESS || new_dacl.is_null() {
        return Err(std::io::Error::from_raw_os_error(rc as i32));
    }
    let _acl_guard = LocalAclGuard(new_dacl);

    // 4. Apply protected DACL directly on the verified handle.
    let set_rc = unsafe {
        SetSecurityInfo(
            file_handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_dacl,
            std::ptr::null_mut(),
        )
    };
    if set_rc != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(set_rc as i32));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn apply_owner_only_dacl(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Resolves the per-user application data directory:
/// `CONNECT_DATA_DIR` -> `%LOCALAPPDATA%\ConnectR` -> `SHGetKnownFolderPath(FOLDERID_LocalAppData)\ConnectR`.
pub fn default_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CONNECT_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let trimmed = local.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("ConnectR");
        }
    }
    #[cfg(windows)]
    if let Some(known) = windows_local_appdata_known_folder() {
        return known.join("ConnectR");
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".local").join("share").join("ConnectR");
        }
    }
    std::env::temp_dir().join("ConnectR")
}

/// Resolves the default SQLite cache/session DB path:
/// `CONNECT_DB_PATH` -> `<default_data_dir()>\connect.db`.
pub fn default_db_path() -> PathBuf {
    if let Ok(path) = std::env::var("CONNECT_DB_PATH") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_data_dir().join("connect.db")
}

pub use api::{
    fs_base_url, md5_bytes_hex, md5_hex, normalize_base_url, should_attach_auth, xmpp_ws_url,
    ConnectApiClient, ProgressCallback, DEFAULT_MAX_DOWNLOAD_BYTES,
};
pub use diagnostics::{
    collect_host_check_targets, extract_targets_from_servers, format_diagnostics_log,
    probe_hosts_parallel, probe_single_host, sanitize_log_detail, target_from_url,
    HostCheckProtocol, HostCheckResult, HostCheckStatus, HostCheckTarget, DEFAULT_DOWNLOAD_URL,
    DEFAULT_UPDATES_URL,
};
pub use error::ConnectError;
pub use secrets::{
    secret_account_for_db_path, KeyringSecretStore, MemorySecretStore, SecretStore, SessionSecrets,
    KEYRING_SERVICE_NAME,
};
#[cfg(any(test, feature = "test-utils"))]
pub use import_session::count_encrypted_sqlite3mc_tables;
#[cfg(any(test, feature = "test-utils"))]
#[doc(hidden)]
pub use import_session::write_encrypted_test_shared_settings;
pub use import_session::{
    cleanup_orphaned_import_snapshots, cleanup_orphaned_import_snapshots_in,
    default_original_process_lock_path, default_original_shared_settings_path,
    detect_original_connect_session, detect_original_connect_session_from_path,
    import_snapshots_dir, is_original_connect_running, is_process_lock_held,
    DetectedOriginalSession,
};
pub use models::{
    extract_raw_message, is_allowed_audio_extension, is_bidi_control, is_birthday_within_days,
    is_dangerous_extension, normalize_birthday_opt, parse_buhphone_message_xml,
    sanitize_buhphone_preview, ActiveSessionResponse, AgentShortRef, AuthorizationQrCodeResponse,
    BuhphoneMessageXml, ChatKind, ChatMessage, ChatSummary, ConferenceMemberResponse,
    DeleteActiveSessionRequest, DepartmentRef, ForwardSource, MessageForward, MessageReaction,
    MessageReply, QueryDirection, SendMessageOptions, SessionState, SupportLineSummary,
    UploadedFile,
};
pub use service::{
    expected_ticket_file_path, extract_legacy_forward_body, format_legacy_forward_text,
    normalize_clients_period_days, strip_legacy_forward_comment, ConnectService,
    DEFAULT_CLIENTS_PERIOD_DAYS, MAX_UPLOAD_FILE_BYTES,
};
pub use storage::LocalStore;
pub use tickets::{
    format_duration_hhmm, format_ticket_history_event_ru, parse_duration_hhmm,
    parse_ticket_error_body, priority_label_ru, status_is_closed, subscription_label_ru,
    translate_ticket_error_code_ru, AgentShortResponse, CounterpartShortResponse,
    CreateTicketRequest, CreateTicketResponse, EditTicketRequest, EditTicketResponse,
    LineClientCandidate, TicketAdditionalFieldDef, TicketAdditionalFieldValue, TicketChannel,
    TicketDataResponse, TicketDetail, TicketErrorDataResponse, TicketFile, TicketFileResponse,
    TicketFullResponse, TicketHistoryItem, TicketHistoryItemResponse, TicketKind,
    TicketListFilter, TicketResponse, TicketStatus, TicketSummary, TicketSystemData, TicketType,
    TicketsSort, UploadTicketFileResponse,
};
pub use xmpp::{RealtimeEvent, SessionCloseReason, XmppCommand, XmppConfig, XmppTimings};

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod r2_ffi_tests {
    use super::*;

    fn read_dacl_state(path: &Path) -> (u16, u32) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
        use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows_sys::Win32::Security::{
            AclSizeInformation, GetAclInformation, GetSecurityDescriptorControl, ACL,
            ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        };

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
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
        assert_eq!(rc, ERROR_SUCCESS, "GetNamedSecurityInfoW failed for {}", path.display());
        let mut control: u16 = 0;
        let mut rev: u32 = 0;
        assert_ne!(
            unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) },
            0
        );
        let mut acl_info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        if !dacl.is_null() {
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
        }
        unsafe {
            LocalFree(sd);
        }
        (control, acl_info.AceCount)
    }

    #[test]
    fn test_r2_ffi01_token_user_buffer_alignment_and_size_validation() {
        use windows_sys::Win32::Security::TOKEN_USER;

        let min_size = std::mem::size_of::<TOKEN_USER>();
        let align = std::mem::align_of::<TOKEN_USER>();

        let aligned = alloc_token_user_buf(min_size);
        let ptr = aligned.as_ptr().cast::<u8>();
        let byte_cap = std::mem::size_of_val(aligned.as_slice());
        assert_eq!(
            ptr.align_offset(align),
            0,
            "Vec<usize> TokenUser buffer must satisfy TOKEN_USER alignment ({align})"
        );
        assert!(validate_token_user_ptr(ptr, byte_cap, min_size).is_ok());

        // Reject buffers shorter than size_of::<TOKEN_USER>()
        assert!(validate_token_user_ptr(ptr, byte_cap, 0).is_err());
        assert!(validate_token_user_ptr(ptr, byte_cap, min_size - 1).is_err());
        // Reject when capacity < needed
        assert!(validate_token_user_ptr(ptr, min_size, min_size + 8).is_err());
        // Reject null pointer
        assert!(validate_token_user_ptr(std::ptr::null(), byte_cap, min_size).is_err());
        // Reject misaligned pointer when align > 1
        if align > 1 {
            let bigger = alloc_token_user_buf(min_size + align);
            let unaligned_ptr = unsafe { bigger.as_ptr().cast::<u8>().add(1) };
            assert_ne!(unaligned_ptr.align_offset(align), 0);
            assert!(validate_token_user_ptr(unaligned_ptr, min_size, min_size).is_err());
        }
    }

    #[test]
    fn test_r2_ffi02_apply_owner_only_dacl_rejects_ntfs_junction_without_modifying_target() {
        use windows_sys::Win32::Security::SE_DACL_PROTECTED;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target_dir");
        std::fs::create_dir(&target).unwrap();
        let junction = dir.path().join("junction_dir");

        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                target.to_str().unwrap(),
            ])
            .status()
            .expect("spawn cmd /c mklink /J");
        assert!(status.success(), "mklink /J must succeed on NTFS tempdir");

        let (before_control, before_aces) = read_dacl_state(&target);
        assert_eq!(
            before_control & SE_DACL_PROTECTED,
            0,
            "fresh tempdir target should start with inherited DACL"
        );

        let err = apply_owner_only_dacl(&junction)
            .expect_err("apply_owner_only_dacl must reject NTFS junction");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

        let (after_control, after_aces) = read_dacl_state(&target);
        assert_eq!(
            after_control & SE_DACL_PROTECTED,
            before_control & SE_DACL_PROTECTED,
            "target DACL protection bit must not change via junction"
        );
        assert_eq!(
            after_aces, before_aces,
            "target ACE count must not change via junction"
        );

        let _ = std::fs::remove_dir(&junction);
    }
}
