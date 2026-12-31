use std::ffi::{CStr, CString};
use std::fs::OpenOptions;
use std::io;
use std::os::raw::c_char;
#[cfg(any(test, feature = "test-utils"))]
use std::os::raw::c_int;
use std::path::{Path, PathBuf};

use crate::error::ConnectError;

/// Default SQLCipher compatibility key used by legacy 1C-Connect Desktop `shared.settings`.
pub(crate) const ORIGINAL_DB_KEY: &str = "ufvNb#~7TkZQ";

#[derive(Clone, PartialEq, Eq)]
pub struct DetectedOriginalSession {
    pub user_id: String,
    pub login: String,
    pub token: String,
    pub api_url: String,
    pub remember_me: bool,
    pub original_running: bool,
}

impl std::fmt::Debug for DetectedOriginalSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DetectedOriginalSession")
            .field("user_id", &self.user_id)
            .field("login", &self.login)
            .field("token", &"<redacted>")
            .field("api_url", &self.api_url)
            .field("remember_me", &self.remember_me)
            .field("original_running", &self.original_running)
            .finish()
    }
}

#[cfg(any(test, feature = "test-utils"))]
use connect_sqlite3mc::{connect_mc_count_tables, connect_mc_exec_encrypted};
use connect_sqlite3mc::{
    connect_mc_free_shared_settings, connect_mc_read_shared_settings, ConnectMcSharedSettings,
};

/// Canonical path to original 1C-Connect Desktop's `shared.settings` on Windows:
/// `%APPDATA%\Buhphone LLC\1C-Connect\default\shared.settings`.
pub fn default_original_shared_settings_path() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let p = PathBuf::from(appdata)
            .join("Buhphone LLC")
            .join("1C-Connect")
            .join("default")
            .join("shared.settings");
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local)
            .join("Buhphone LLC")
            .join("1C-Connect")
            .join("default")
            .join("shared.settings");
        if p.exists() {
            return Some(p);
        }
    }
    std::env::var("APPDATA").ok().map(|appdata| {
        PathBuf::from(appdata)
            .join("Buhphone LLC")
            .join("1C-Connect")
            .join("default")
            .join("shared.settings")
    })
}

/// Canonical path to original 1C-Connect Desktop's `process.lock` on Windows:
/// `%LOCALAPPDATA%\Buhphone LLC\1C-Connect\default\process.lock`.
pub fn default_original_process_lock_path() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA").ok().map(|local| {
        PathBuf::from(local)
            .join("Buhphone LLC")
            .join("1C-Connect")
            .join("default")
            .join("process.lock")
    })
}

/// Checks whether original 1C-Connect Desktop is currently running by testing the
/// byte-0 exclusive lock on `%LOCALAPPDATA%\Buhphone LLC\1C-Connect\default\process.lock`
/// without creating or modifying the lock file.
pub fn is_original_connect_running() -> bool {
    default_original_process_lock_path()
        .map(|p| is_process_lock_held(&p))
        .unwrap_or(false)
}

/// Non-destructively probes whether `lock_path` has an active exclusive byte-0
/// lock held by another process (the mechanism used by `AgentProcessController`).
pub fn is_process_lock_held(lock_path: &Path) -> bool {
    if !lock_path.exists() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;

        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
        const ERROR_LOCK_VIOLATION: i32 = 33;
        const ERROR_SHARING_VIOLATION: i32 = 32;

        #[repr(C)]
        struct Overlapped {
            internal: usize,
            internal_high: usize,
            offset: u32,
            offset_high: u32,
            h_event: *mut std::ffi::c_void,
        }

        extern "system" {
            fn LockFileEx(
                h_file: *mut std::ffi::c_void,
                dw_flags: u32,
                dw_reserved: u32,
                n_number_of_bytes_to_lock_low: u32,
                n_number_of_bytes_to_lock_high: u32,
                lp_overlapped: *mut Overlapped,
            ) -> i32;
            fn UnlockFileEx(
                h_file: *mut std::ffi::c_void,
                dw_reserved: u32,
                n_number_of_bytes_to_unlock_low: u32,
                n_number_of_bytes_to_unlock_high: u32,
                lp_overlapped: *mut Overlapped,
            ) -> i32;
        }

        let file = match OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(lock_path)
        {
            Ok(f) => f,
            Err(e) => {
                return matches!(e.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION));
            }
        };

        let mut ov = Overlapped {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            h_event: std::ptr::null_mut(),
        };
        let handle = file.as_raw_handle();
        let locked = unsafe { LockFileEx(handle, LOCKFILE_FAIL_IMMEDIATELY, 0, 1, 0, &mut ov) };
        if locked != 0 {
            unsafe {
                let _ = UnlockFileEx(handle, 0, 1, 0, &mut ov);
            }
            false
        } else {
            let err = io::Error::last_os_error().raw_os_error();
            matches!(err, Some(ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = lock_path;
        false
    }
}

fn copy_file_shared(src: &Path, dst: &Path) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    let mut reader = opts.open(src)?;
    let mut writer = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(dst)?;
    io::copy(&mut reader, &mut writer)?;
    Ok(())
}

/// Private directory inside `default_data_dir()` used for temporary
/// `shared.settings` snapshots so decrypted/copied session databases never land
/// in a shared `%TEMP%` folder.
pub fn import_snapshots_dir() -> PathBuf {
    crate::default_data_dir().join("import_snapshots")
}

fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Removes any orphaned temporary snapshot directories left inside `snap_root`
/// (e.g. after an abnormal termination / `panic = "abort"`), refusing to
/// traverse symlinks or NTFS junctions.
pub fn cleanup_orphaned_import_snapshots_in(snap_root: &Path) {
    let Ok(root_meta) = std::fs::symlink_metadata(snap_root) else {
        return;
    };
    if is_symlink_or_reparse_point(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(snap_root) else {
        return;
    };
    for entry in entries.flatten() {
        let is_snap = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("snap-"));
        if !is_snap {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if is_symlink_or_reparse_point(&meta) {
            continue;
        }
        if meta.is_dir() {
            let _ = std::fs::remove_dir_all(&p);
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Removes orphaned temporary import snapshots under `default_data_dir()/import_snapshots`.
pub fn cleanup_orphaned_import_snapshots() {
    cleanup_orphaned_import_snapshots_in(&import_snapshots_dir());
}

fn ensure_private_snapshot_root(snap_root: &Path) -> Result<(), ConnectError> {
    std::fs::create_dir_all(snap_root)
        .map_err(|e| ConnectError::Storage(format!("create private snapshot root: {e}")))?;
    if let Err(err) = crate::apply_owner_only_dacl(snap_root) {
        tracing::warn!(
            path = %snap_root.display(),
            error = %err,
            "Failed to apply owner-only DACL to import snapshot directory"
        );
    }
    Ok(())
}

pub(crate) fn snapshot_sqlite_triad(src_db: &Path) -> Result<(tempfile::TempDir, PathBuf), ConnectError> {
    let snap_root = import_snapshots_dir();
    ensure_private_snapshot_root(&snap_root)?;
    let tmp = tempfile::Builder::new()
        .prefix("snap-")
        .tempdir_in(&snap_root)
        .map_err(|e| ConnectError::Storage(format!("create temp snapshot dir: {e}")))?;
    let file_name = src_db
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shared.settings");
    let dst_db = tmp.path().join(file_name);

    copy_file_shared(src_db, &dst_db)
        .map_err(|e| ConnectError::Storage(format!("copy shared.settings snapshot: {e}")))?;

    for suffix in ["-wal", "-shm"] {
        let mut sidecar_os = src_db.as_os_str().to_os_string();
        sidecar_os.push(suffix);
        let sidecar_src = PathBuf::from(sidecar_os);
        if sidecar_src.exists() {
            let mut dst_sidecar_os = dst_db.as_os_str().to_os_string();
            dst_sidecar_os.push(suffix);
            let sidecar_dst = PathBuf::from(dst_sidecar_os);
            // Ignore transient race if original closed and deleted -wal/-shm between exists() and open().
            let _ = copy_file_shared(&sidecar_src, &sidecar_dst);
        }
    }

    Ok((tmp, dst_db))
}

fn cstr_ptr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// Detects an active session from the default Windows installation of original
/// 1C-Connect Desktop (`%APPDATA%\Buhphone LLC\1C-Connect\default\shared.settings`).
///
/// Returns `Ok(None)` if `shared.settings` does not exist, is empty, or has an
/// empty `token` or `login`. Never modifies original files.
pub fn detect_original_connect_session() -> Result<Option<DetectedOriginalSession>, ConnectError> {
    let Some(path) = default_original_shared_settings_path() else {
        return Ok(None);
    };
    let lock_path = default_original_process_lock_path();
    detect_original_connect_session_from_path(&path, lock_path.as_deref())
}

/// Variant of [`detect_original_connect_session`] accepting explicit paths for
/// deterministic testing.
pub fn detect_original_connect_session_from_path(
    shared_settings_path: &Path,
    process_lock_path: Option<&Path>,
) -> Result<Option<DetectedOriginalSession>, ConnectError> {
    let meta = match std::fs::metadata(shared_settings_path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ConnectError::Storage(format!(
                "stat shared.settings: {e}"
            )))
        }
    };
    if meta.len() == 0 {
        return Ok(None);
    }

    let (_tmp_guard, snap_db) = snapshot_sqlite_triad(shared_settings_path)?;
    let db_path_str = snap_db
        .to_str()
        .ok_or_else(|| ConnectError::Storage("non-UTF8 snapshot path".to_string()))?;
    let c_path = CString::new(db_path_str)
        .map_err(|_| ConnectError::Storage("interior NUL in snapshot path".to_string()))?;
    let c_key = CString::new(ORIGINAL_DB_KEY)
        .map_err(|_| ConnectError::Storage("interior NUL in key".to_string()))?;

    let mut raw = ConnectMcSharedSettings {
        user_id: std::ptr::null_mut(),
        login: std::ptr::null_mut(),
        token: std::ptr::null_mut(),
        api_url: std::ptr::null_mut(),
        remember_me: 0,
        has_auth_row: 0,
    };
    let mut err_buf = [0 as c_char; 512];

    let rc = unsafe {
        connect_mc_read_shared_settings(
            c_path.as_ptr(),
            c_key.as_ptr(),
            &mut raw,
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };

    if rc != 0 {
        let msg = cstr_ptr_to_string(err_buf.as_ptr());
        unsafe { connect_mc_free_shared_settings(&mut raw) };
        return Err(ConnectError::Storage(format!(
            "decrypt shared.settings failed (rc={rc}): {msg}"
        )));
    }

    let has_row = raw.has_auth_row != 0;
    let user_id = cstr_ptr_to_string(raw.user_id).trim().to_string();
    let login = cstr_ptr_to_string(raw.login).trim().to_string();
    let token = cstr_ptr_to_string(raw.token).trim().to_string();
    let api_url = cstr_ptr_to_string(raw.api_url).trim().to_string();
    let remember_me = raw.remember_me != 0;
    unsafe { connect_mc_free_shared_settings(&mut raw) };

    if !has_row || login.is_empty() || token.is_empty() {
        return Ok(None);
    }

    let original_running = process_lock_path
        .map(is_process_lock_held)
        .unwrap_or(false);

    Ok(Some(DetectedOriginalSession {
        user_id,
        login,
        token,
        api_url,
        remember_me,
        original_running,
    }))
}

/// Opens a temporary read-only snapshot of any SQLite3MultipleCiphers-encrypted
/// 1C-Connect database (such as `*.profile` or `shared.settings`) and returns
/// the number of tables in `sqlite_master`. Useful for read-only verification.
#[cfg(any(test, feature = "test-utils"))]
pub fn count_encrypted_sqlite3mc_tables(db_path: &Path) -> Result<i32, ConnectError> {
    let (_tmp_guard, snap_db) = snapshot_sqlite_triad(db_path)?;
    let db_path_str = snap_db
        .to_str()
        .ok_or_else(|| ConnectError::Storage("non-UTF8 snapshot path".to_string()))?;
    let c_path = CString::new(db_path_str)
        .map_err(|_| ConnectError::Storage("interior NUL in snapshot path".to_string()))?;
    let c_key = CString::new(ORIGINAL_DB_KEY)
        .map_err(|_| ConnectError::Storage("interior NUL in key".to_string()))?;

    let mut count: c_int = 0;
    let mut err_buf = [0 as c_char; 512];
    let rc = unsafe {
        connect_mc_count_tables(
            c_path.as_ptr(),
            c_key.as_ptr(),
            &mut count,
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };
    if rc != 0 {
        let msg = cstr_ptr_to_string(err_buf.as_ptr());
        return Err(ConnectError::Storage(format!(
            "sqlite3mc count_tables failed (rc={rc}): {msg}"
        )));
    }
    Ok(count)
}

/// Creates or updates a SQLite3MultipleCiphers-encrypted database at `db_path`
/// using `PRAGMA cipher = 'sqlcipher'` and `ORIGINAL_DB_KEY` in WAL mode.
/// Intended for integration tests across crates (`connect-core`, `app-model`).
#[cfg(any(test, feature = "test-utils"))]
#[doc(hidden)]
pub fn write_encrypted_test_shared_settings(
    db_path: &Path,
    sql: &str,
    keep_wal_uncheckpointed: bool,
) -> Result<(), ConnectError> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ConnectError::Storage(format!("create_dir_all: {e}")))?;
    }
    let db_path_str = db_path
        .to_str()
        .ok_or_else(|| ConnectError::Storage("non-UTF8 db path".to_string()))?;
    let c_path = CString::new(db_path_str)
        .map_err(|_| ConnectError::Storage("interior NUL in db path".to_string()))?;
    let c_key = CString::new(ORIGINAL_DB_KEY)
        .map_err(|_| ConnectError::Storage("interior NUL in key".to_string()))?;
    let c_sql = CString::new(sql)
        .map_err(|_| ConnectError::Storage("interior NUL in sql".to_string()))?;

    let mut err_buf = [0 as c_char; 512];
    let rc = unsafe {
        connect_mc_exec_encrypted(
            c_path.as_ptr(),
            c_key.as_ptr(),
            c_sql.as_ptr(),
            if keep_wal_uncheckpointed { 1 } else { 0 },
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };
    if rc != 0 {
        let msg = cstr_ptr_to_string(err_buf.as_ptr());
        return Err(ConnectError::Storage(format!(
            "sqlite3mc exec_encrypted failed (rc={rc}): {msg}"
        )));
    }
    Ok(())
}
