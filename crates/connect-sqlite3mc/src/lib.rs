//! Thin FFI bindings to the static `connect_sqlite3mc_bridge` C library.
//!
//! Isolated in its own zero-dependency crate so the 365k-line
//! `sqlite3mc_amalgamation.c` compiles once per profile and is shared across
//! workspaces regardless of `connect-core` edits or feature flags.

use std::os::raw::{c_char, c_int};

#[repr(C)]
pub struct ConnectMcSharedSettings {
    pub user_id: *mut c_char,
    pub login: *mut c_char,
    pub token: *mut c_char,
    pub api_url: *mut c_char,
    pub remember_me: c_int,
    pub has_auth_row: c_int,
}

extern "C" {
    pub fn connect_mc_read_shared_settings(
        db_path_utf8: *const c_char,
        key_utf8: *const c_char,
        out: *mut ConnectMcSharedSettings,
        err_buf: *mut c_char,
        err_buf_len: usize,
    ) -> c_int;

    pub fn connect_mc_free_shared_settings(out: *mut ConnectMcSharedSettings);

    #[cfg(feature = "test-utils")]
    pub fn connect_mc_count_tables(
        db_path_utf8: *const c_char,
        key_utf8: *const c_char,
        out_count: *mut c_int,
        err_buf: *mut c_char,
        err_buf_len: usize,
    ) -> c_int;

    #[cfg(feature = "test-utils")]
    #[doc(hidden)]
    pub fn connect_mc_exec_encrypted(
        db_path_utf8: *const c_char,
        key_utf8: *const c_char,
        sql_utf8: *const c_char,
        keep_wal_open_uncheckpointed: c_int,
        err_buf: *mut c_char,
        err_buf_len: usize,
    ) -> c_int;
}
