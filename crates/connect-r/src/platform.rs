use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};

use tracing::{debug, warn};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
const MAX_LOG_SESSIONS: usize = 15;
const MAX_LOG_BACKUP_INDEX: u32 = 100;

static LOGGING_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_logging_enabled(enabled: bool) {
    LOGGING_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn logs_dir_for_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

struct RotatingSessionLog {
    logs_dir: PathBuf,
    base_name: String,
    file: Option<std::fs::File>,
    written_bytes: u64,
    backup_index: u32,
}

impl RotatingSessionLog {
    fn new(logs_dir: PathBuf, base_name: String) -> Self {
        Self {
            logs_dir,
            base_name,
            file: None,
            written_bytes: 0,
            backup_index: 0,
        }
    }

    fn ensure_open(&mut self) -> Option<&mut std::fs::File> {
        if self.file.is_none() {
            let _ = std::fs::create_dir_all(&self.logs_dir);
            let path = self.logs_dir.join(&self.base_name);
            self.written_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            self.file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok();
        }
        self.file.as_mut()
    }

    fn rotate(&mut self) {
        if let Some(mut f) = self.file.take() {
            let _ = f.flush();
        }
        self.backup_index = (self.backup_index % MAX_LOG_BACKUP_INDEX) + 1;
        let src = self.logs_dir.join(&self.base_name);
        let dst = self
            .logs_dir
            .join(format!("{}.{}", self.base_name, self.backup_index));
        let _ = std::fs::remove_file(&dst);
        let _ = std::fs::rename(&src, &dst);
        self.written_bytes = 0;
    }

    fn write_bytes_with_limit(&mut self, buf: &[u8], max_bytes: u64) {
        if self.written_bytes.saturating_add(buf.len() as u64) > max_bytes
            && self.written_bytes > 0
        {
            self.rotate();
        }
        if let Some(f) = self.ensure_open() {
            if f.write_all(buf).is_ok() {
                self.written_bytes = self.written_bytes.saturating_add(buf.len() as u64);
            }
        }
    }

    fn write_bytes(&mut self, buf: &[u8]) {
        self.write_bytes_with_limit(buf, MAX_LOG_BYTES);
    }

    fn flush_file(&mut self) {
        if let Some(ref mut f) = self.file {
            let _ = f.flush();
        }
    }
}

/// Checks if a filename matches the session log pattern `YYYY-MM-DD HH-MM-SS.log`.
fn is_session_log_filename(name: &str) -> bool {
    let b = name.as_bytes();
    if b.len() != 23 || !name.ends_with(".log") {
        return false;
    }
    let digit_pos = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b'-'
        && b[16] == b'-'
        && digit_pos.iter().all(|&i| b[i].is_ascii_digit())
}

/// Keeps at most `max_sessions` newest `YYYY-MM-DD HH-MM-SS.log` session logs in `logs_dir`,
/// removing older session logs and any rolled `<name>.<N>` volumes.
pub fn prune_old_session_logs(logs_dir: &Path, max_sessions: usize) {
    let Ok(entries) = std::fs::read_dir(logs_dir) else {
        return;
    };
    let mut all_names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let mut session_files: Vec<String> = all_names
        .iter()
        .filter(|n| is_session_log_filename(n))
        .cloned()
        .collect();
    session_files.sort();
    if session_files.len() <= max_sessions {
        return;
    }
    let remove_count = session_files.len() - max_sessions;
    all_names.sort();
    for old in &session_files[..remove_count] {
        let _ = std::fs::remove_file(logs_dir.join(old));
        let prefix = format!("{old}.");
        for cand in &all_names {
            if let Some(suffix) = cand.strip_prefix(&prefix) {
                if !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()) {
                    let _ = std::fs::remove_file(logs_dir.join(cand));
                }
            }
        }
    }
}

#[derive(Clone)]
struct DualLogWriter {
    session_log: Arc<Mutex<RotatingSessionLog>>,
}

struct DualLogGuard {
    session_log: Arc<Mutex<RotatingSessionLog>>,
}

impl Write for DualLogGuard {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if LOGGING_ENABLED.load(Ordering::Relaxed) {
            if let Ok(mut guard) = self.session_log.lock() {
                guard.write_bytes(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = std::io::stderr().flush();
        if LOGGING_ENABLED.load(Ordering::Relaxed) {
            if let Ok(mut guard) = self.session_log.lock() {
                guard.flush_file();
            }
        }
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DualLogWriter {
    type Writer = DualLogGuard;

    fn make_writer(&'a self) -> Self::Writer {
        DualLogGuard {
            session_log: self.session_log.clone(),
        }
    }
}

/// Initializes live-toggleable rotating session file + stderr logging in `<data_dir>\logs\`
/// (`10 MB` rotation, keeps `15` newest session logs) and installs a panic hook writing
/// crash details to `<data_dir>\logs\crash.log` so release builds never fail silently.
pub fn init_logging_and_crash_hook(data_dir: &Path, initial_enabled: bool) {
    set_logging_enabled(initial_enabled);
    let logs_dir = logs_dir_for_data_dir(data_dir);
    let _ = std::fs::create_dir_all(&logs_dir);
    prune_old_session_logs(&logs_dir, MAX_LOG_SESSIONS.saturating_sub(1));

    let base_name = format!("{}.log", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
    let session_log = Arc::new(Mutex::new(RotatingSessionLog::new(
        logs_dir.clone(),
        base_name,
    )));

    let writer = DualLogWriter { session_log };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .with_ansi(false)
        .with_writer(writer)
        .try_init();

    let crash_dir = logs_dir;
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::create_dir_all(&crash_dir);
        let crash_path = crash_dir.join("crash.log");
        let ts = chrono::Local::now().to_rfc3339();
        let thread_name = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Box<dyn Any>".to_string()
        };
        let bt = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "=== PANIC [{ts}] thread={thread_name} at {location} ===\n{payload}\nBacktrace:\n{bt}\n\n"
        );
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
            .and_then(|mut f| f.write_all(entry.as_bytes()));
        let _ = std::io::stderr().write_all(entry.as_bytes());
    }));
}

pub const APP_BRAND_NAME: &str = "Коннект-Р";
#[cfg(windows)]
const APP_AUMID: &str = "ConnectR.Desktop";

const APP_ICON_32_PNG: &[u8] = include_bytes!("../ui/assets/app-icon-32.png");
#[cfg(windows)]
const APP_ICON_256_PNG: &[u8] = include_bytes!("../ui/assets/app-icon.png");
const BG_CHAT_DARK_PNG: &[u8] = include_bytes!("../ui/assets/bg-chat-dark.png");
const BG_CHAT_LIGHT_PNG: &[u8] = include_bytes!("../ui/assets/bg-chat-light.png");

/// Builds a bilinear-smoothed chat doodle tile sized to `round(920 * scale_factor)` physical
/// pixels so the software renderer can blit it 1:1 without nearest-neighbor staircasing.
/// Returns `None` when `scale_factor` is ~1.0 (zero extra RAM on 100% displays).
pub fn build_smoothed_chat_bg_tile(dark: bool, scale_factor: f32) -> Option<slint::Image> {
    if !scale_factor.is_finite() || (scale_factor - 1.0).abs() < 0.02 {
        return None;
    }
    let clamped = scale_factor.clamp(0.5, 3.0);
    let png = if dark { BG_CHAT_DARK_PNG } else { BG_CHAT_LIGHT_PNG };
    let img = image::load_from_memory(png).ok()?;
    let target_w = ((img.width() as f32) * clamped).round().max(64.0) as u32;
    let target_h = ((img.height() as f32) * clamped).round().max(64.0) as u32;
    let resized = img
        .resize_exact(target_w, target_h, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        resized.as_raw(),
        target_w,
        target_h,
    );
    Some(slint::Image::from_rgba8(buf))
}

/// Applies (or clears) the DPI-smoothed chat background tile on `Theme`, deduplicating
/// repeated calls for the same `(dark, scale_factor)`.
pub fn update_smoothed_chat_bg(ui: &crate::MainWindow, dark: bool, scale_factor: f32) {
    use slint::ComponentHandle;
    use std::sync::Mutex;

    static LAST_STATE: Mutex<Option<(bool, i32)>> = Mutex::new(None);
    let sf_milli = (scale_factor.clamp(0.5, 3.0) * 1000.0).round() as i32;
    if let Ok(mut guard) = LAST_STATE.lock() {
        if *guard == Some((dark, sf_milli)) {
            return;
        }
        *guard = Some((dark, sf_milli));
    }

    let theme = ui.global::<crate::Theme>();
    if let Some(tile) = build_smoothed_chat_bg_tile(dark, scale_factor) {
        theme.set_chat_bg_tile(tile);
        theme.set_has_chat_bg_tile(true);
    } else {
        theme.set_has_chat_bg_tile(false);
        theme.set_chat_bg_tile(slint::Image::default());
    }
}

pub struct TrayHandle {
    _tray: TrayIcon,
}

#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    Show,
    Quit,
}

/// Registers the per-user Windows AppUserModelID (`ConnectR.Desktop`) with our brand name
/// and icon so Windows Toast notifications display "Коннект-Р" instead of "Windows PowerShell",
/// and binds the current process to that AUMID.
pub fn init_windows_app_identity() {
    #[cfg(windows)]
    {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            win_identity::setup_aumid(APP_AUMID, APP_BRAND_NAME, APP_ICON_256_PNG);
        });
    }
}

pub fn init_tray<F>(on_action: F) -> Option<TrayHandle>
where
    F: Fn(TrayAction) + Send + Sync + 'static,
{
    let menu = Menu::new();
    let show_item = MenuItem::with_id("show", "Открыть Коннект-Р", true, None);
    let quit_item = MenuItem::with_id("quit", "Выход", true, None);
    let _ = menu.append(&show_item);
    let _ = menu.append(&quit_item);

    let icon = make_brand_icon();
    let tray = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(APP_BRAND_NAME)
        .with_icon(icon)
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            warn!(error = %e, "Failed to create system tray icon");
            return None;
        }
    };

    let cb = Arc::new(on_action);
    let cb_menu = cb.clone();
    std::thread::spawn(move || {
        let rx = MenuEvent::receiver();
        while let Ok(ev) = rx.recv() {
            match ev.id.0.as_str() {
                "show" => cb_menu(TrayAction::Show),
                "quit" => {
                    cb_menu(TrayAction::Quit);
                    break;
                }
                _ => {}
            }
        }
    });
    std::thread::spawn(move || {
        let rx = TrayIconEvent::receiver();
        while let Ok(ev) = rx.recv() {
            match ev {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    cb(TrayAction::Show);
                }
                _ => {}
            }
        }
    });

    Some(TrayHandle { _tray: tray })
}

fn make_brand_icon() -> Icon {
    if let Ok(img) = image::load_from_memory(APP_ICON_32_PNG) {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), w, h) {
            return icon;
        }
    }
    Icon::from_rgba(vec![228, 87, 46, 255], 1, 1).expect("fallback icon")
}

type ToastActivateCallback = Arc<dyn Fn(String) + Send + Sync>;

static TOAST_ACTIVATION_HANDLER: Mutex<Option<ToastActivateCallback>> = Mutex::new(None);

/// Registers the UI callback invoked when the user clicks a Windows Toast notification.
pub fn register_toast_activation_handler<F>(handler: F)
where
    F: Fn(String) + Send + Sync + 'static,
{
    if let Ok(mut slot) = TOAST_ACTIVATION_HANDLER.lock() {
        *slot = Some(Arc::new(handler));
    }
}

/// Dispatches a toast activation for `chat_key` to the registered UI handler.
pub fn dispatch_toast_activation(chat_key: &str) -> bool {
    let trimmed = chat_key.trim();
    if trimmed.is_empty() {
        return false;
    }
    let cb = TOAST_ACTIVATION_HANDLER
        .lock()
        .ok()
        .and_then(|slot| slot.clone());
    if let Some(cb) = cb {
        cb(trimmed.to_string());
        true
    } else {
        false
    }
}

/// Maps a chat key prefix to its corresponding MainScreen nav section:
/// `1` = Линии, `2` = Клиенты, `4` = Контакты (P2P, business & group conferences).
pub fn section_for_chat_key(chat_key: &str) -> i32 {
    if chat_key.starts_with("line_prov:") {
        2
    } else if chat_key.starts_with("line_rec:")
        || chat_key.starts_with("line_recv:")
        || chat_key.starts_with("line:")
    {
        1
    } else {
        4
    }
}

/// Extracts `line_id` from a provider client chat key (`line_prov:{line_id}:{client_id}`).
pub fn client_line_id_from_chat_key(chat_key: &str) -> Option<&str> {
    let rest = chat_key.strip_prefix("line_prov:")?;
    let (line_id, _client_id) = rest.split_once(':')?;
    if line_id.is_empty() {
        None
    } else {
        Some(line_id)
    }
}

pub fn show_toast(title: &str, body: &str, chat_key: &str) {
    if !POPUP_NOTIFICATIONS.load(Ordering::Relaxed) {
        return;
    }
    let title_s = title.to_string();
    let body_s = body.chars().take(160).collect::<String>();
    let chat_key_s = chat_key.to_string();
    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            init_windows_app_identity();
            let chat_key_cb = chat_key_s.clone();
            let res = tauri_winrt_notification::Toast::new(APP_AUMID)
                .title(&title_s)
                .text1(&body_s)
                .sound(None)
                .on_activated(move |_action| {
                    dispatch_toast_activation(&chat_key_cb);
                    Ok(())
                })
                .show();
            if let Err(e) = res {
                debug!(error = %e, "toast notification skipped");
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (title_s, body_s, chat_key_s);
        }
    });
}

static SOUND_ENABLED: AtomicBool = AtomicBool::new(true);
static POPUP_NOTIFICATIONS: AtomicBool = AtomicBool::new(true);
static MINIMIZE_TO_TRAY: AtomicBool = AtomicBool::new(false);

pub fn set_sound_enabled(enabled: bool) {
    SOUND_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn set_popup_notifications_enabled(enabled: bool) {
    POPUP_NOTIFICATIONS.store(enabled, Ordering::Relaxed);
}

pub fn set_minimize_to_tray(enabled: bool) {
    MINIMIZE_TO_TRAY.store(enabled, Ordering::Relaxed);
}

pub fn minimize_to_tray_enabled() -> bool {
    MINIMIZE_TO_TRAY.load(Ordering::Relaxed)
}

pub fn play_notification_chime() {
    if !SOUND_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn MessageBeep(u_type: u32) -> i32;
        }
        std::thread::spawn(|| unsafe {
            let _ = MessageBeep(0x0000_0040);
        });
    }
}

#[cfg(windows)]
mod win_identity {
    use std::path::PathBuf;
    use std::ptr;

    use tracing::debug;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
    };
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_reg_sz(hkey: HKEY, name: &str, value: &str) {
        let name_w = to_wide_nul(name);
        let val_w = to_wide_nul(value);
        let byte_len = (val_w.len() * std::mem::size_of::<u16>()) as u32;
        unsafe {
            let _ = RegSetValueExW(
                hkey,
                name_w.as_ptr(),
                0,
                REG_SZ,
                val_w.as_ptr().cast::<u8>(),
                byte_len,
            );
        }
    }

    fn persist_toast_icon(png_bytes: &[u8]) -> Option<PathBuf> {
        let dir = connect_core::default_data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("connect-r-icon.png");
        let needs_write = match std::fs::metadata(&path) {
            Ok(meta) => meta.len() != png_bytes.len() as u64,
            Err(_) => true,
        };
        if needs_write {
            std::fs::write(&path, png_bytes).ok()?;
        }
        Some(path)
    }

    pub fn setup_aumid(aumid: &str, display_name: &str, icon_png: &[u8]) {
        let aumid_w = to_wide_nul(aumid);
        unsafe {
            let hr = SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr());
            if hr < 0 {
                debug!(hr, "SetCurrentProcessExplicitAppUserModelID failed");
            }
        }

        let icon_path = persist_toast_icon(icon_png);
        let subkey = to_wide_nul(&format!("Software\\Classes\\AppUserModelId\\{aumid}"));
        let mut hkey: HKEY = ptr::null_mut();
        let status = unsafe {
            RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut hkey)
        };
        if status == 0 && !hkey.is_null() {
            write_reg_sz(hkey, "DisplayName", display_name);
            write_reg_sz(hkey, "IconBackgroundColor", "0");
            if let Some(ref p) = icon_path {
                write_reg_sz(hkey, "IconUri", &p.to_string_lossy());
            }
            unsafe {
                let _ = RegCloseKey(hkey);
            }
        } else {
            debug!(status, "Failed to register HKCU AppUserModelId");
        }
    }
}

#[cfg(windows)]
const OVERLAY_PNGS: [&[u8]; 9] = [
    include_bytes!("../assets/overlays/unread-1.png"),
    include_bytes!("../assets/overlays/unread-2.png"),
    include_bytes!("../assets/overlays/unread-3.png"),
    include_bytes!("../assets/overlays/unread-4.png"),
    include_bytes!("../assets/overlays/unread-5.png"),
    include_bytes!("../assets/overlays/unread-6.png"),
    include_bytes!("../assets/overlays/unread-7.png"),
    include_bytes!("../assets/overlays/unread-8.png"),
    include_bytes!("../assets/overlays/unread-9.png"),
];

#[cfg(windows)]
mod win_taskbar {
    use std::ffi::c_void;
    use std::ptr;

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, EnumWindows, GetWindow, GetWindowThreadProcessId,
        IsWindowVisible, GW_OWNER, HICON, ICONINFO,
    };

    const CLSID_TASKBAR_LIST: GUID = GUID {
        data1: 0x56FD_F344,
        data2: 0xFD6D,
        data3: 0x11d0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };

    const IID_ITASKBAR_LIST3: GUID = GUID {
        data1: 0xEA1A_FB91,
        data2: 0x9E28,
        data3: 0x4B86,
        data4: [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF],
    };

    #[repr(C)]
    struct ITaskbarList3 {
        vtbl: *const ITaskbarList3Vtbl,
    }

    #[repr(C)]
    struct ITaskbarList3Vtbl {
        // IUnknown (0..2)
        query_interface: *const c_void,
        add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut ITaskbarList3) -> u32,
        // ITaskbarList (3..7)
        hr_init: unsafe extern "system" fn(*mut ITaskbarList3) -> i32,
        add_tab: *const c_void,
        delete_tab: *const c_void,
        activate_tab: *const c_void,
        set_active_alt: *const c_void,
        // ITaskbarList2 (8)
        mark_fullscreen_window: *const c_void,
        // ITaskbarList3 (9..20)
        set_progress_value: *const c_void,
        set_progress_state: *const c_void,
        register_tab: *const c_void,
        unregister_tab: *const c_void,
        set_tab_order: *const c_void,
        set_tab_active: *const c_void,
        thumb_bar_add_buttons: *const c_void,
        thumb_bar_update_buttons: *const c_void,
        thumb_bar_set_image_list: *const c_void,
        set_overlay_icon: unsafe extern "system" fn(
            *mut ITaskbarList3,
            HWND,
            HICON,
            *const u16,
        ) -> i32,
        set_thumbnail_tooltip: *const c_void,
        set_thumbnail_clip: *const c_void,
    }

    pub fn find_own_main_hwnd() -> HWND {
        struct SearchCtx {
            pid: u32,
            found: HWND,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam as *mut SearchCtx);
            let mut win_pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut win_pid);
            if win_pid == ctx.pid
                && IsWindowVisible(hwnd) != 0
                && GetWindow(hwnd, GW_OWNER).is_null()
            {
                ctx.found = hwnd;
                return 0; // stop enumeration
            }
            1
        }
        unsafe {
            let mut ctx = SearchCtx {
                pid: GetCurrentProcessId(),
                found: ptr::null_mut(),
            };
            let _ = EnumWindows(Some(enum_proc), (&mut ctx as *mut SearchCtx) as LPARAM);
            ctx.found
        }
    }

    /// Finds this process's main top-level window even if it is currently hidden in the system tray.
    pub fn find_own_main_hwnd_including_hidden() -> HWND {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW;
        let visible = find_own_main_hwnd();
        if !visible.is_null() {
            return visible;
        }
        struct SearchCtx {
            pid: u32,
            found: HWND,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam as *mut SearchCtx);
            let mut win_pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut win_pid);
            if win_pid == ctx.pid
                && GetWindow(hwnd, GW_OWNER).is_null()
                && GetWindowTextLengthW(hwnd) > 0
            {
                ctx.found = hwnd;
                return 0;
            }
            1
        }
        unsafe {
            let mut ctx = SearchCtx {
                pid: GetCurrentProcessId(),
                found: ptr::null_mut(),
            };
            let _ = EnumWindows(Some(enum_proc), (&mut ctx as *mut SearchCtx) as LPARAM);
            ctx.found
        }
    }

    fn png_to_hicon(png_bytes: &[u8]) -> Option<HICON> {
        let img = image::load_from_memory(png_bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        // Convert RGBA to BGRA (top-down DIB via negative biHeight)
        let mut bgra = img.into_raw();
        for chunk in bgra.as_chunks_mut::<4>().0 {
            chunk.swap(0, 2);
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: bgra.len() as u32,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [unsafe { std::mem::zeroed() }],
        };

        unsafe {
            let mut bits: *mut c_void = ptr::null_mut();
            let color_bmp = windows_sys::Win32::Graphics::Gdi::CreateDIBSection(
                ptr::null_mut(),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                ptr::null_mut(),
                0,
            );
            if color_bmp.is_null() || bits.is_null() {
                return None;
            }
            ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
            let mask_bmp = CreateBitmap(w as i32, h as i32, 1, 1, ptr::null());
            let icon_info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask_bmp,
                hbmColor: color_bmp,
            };
            let hicon = CreateIconIndirect(&icon_info);
            let _ = DeleteObject(color_bmp);
            if !mask_bmp.is_null() {
                let _ = DeleteObject(mask_bmp);
            }
            if hicon.is_null() {
                None
            } else {
                Some(hicon)
            }
        }
    }

    pub fn set_overlay_unread(unread: i32) {
        unsafe {
            let hwnd = find_own_main_hwnd();
            if hwnd.is_null() {
                return;
            }
            let _ = CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut obj: *mut c_void = ptr::null_mut();
            let hr = CoCreateInstance(
                &CLSID_TASKBAR_LIST,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ITASKBAR_LIST3,
                &mut obj,
            );
            if hr < 0 || obj.is_null() {
                return;
            }
            let tb = obj as *mut ITaskbarList3;
            let vtbl = &*(*tb).vtbl;
            if (vtbl.hr_init)(tb) >= 0 {
                if unread <= 0 {
                    let _ = (vtbl.set_overlay_icon)(tb, hwnd, ptr::null_mut(), ptr::null());
                } else {
                    let idx = (unread.clamp(1, 9) - 1) as usize;
                    if let Some(hicon) = png_to_hicon(super::OVERLAY_PNGS[idx]) {
                        let desc: Vec<u16> = format!("Непрочитано: {unread}")
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect();
                        let _ = (vtbl.set_overlay_icon)(tb, hwnd, hicon, desc.as_ptr());
                        let _ = DestroyIcon(hicon);
                    }
                }
            }
            let _ = (vtbl.release)(tb);
        }
    }
}

/// Reads Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`.
/// Returns `true` for Light theme, `false` for Dark (or when unavailable).
pub fn system_prefers_light_theme() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };
        let subkey: Vec<u16> =
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
                .encode_utf16()
                .collect();
        let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let mut data: u32 = 0;
        let mut data_size: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut data_size,
            )
        };
        status == 0 && data != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Formats the Windows `HKCU\...\Run\ConnectR` command line with `--withOsStarted`.
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --withOsStarted", exe_path.display())
}

/// Writes or removes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\ConnectR`.
pub fn set_windows_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
            .encode_utf16()
            .collect();
        let value_name: Vec<u16> = "ConnectR\0".encode_utf16().collect();

        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Не удалось определить путь к приложению: {e}"))?;
            let cmd = format_autostart_command(&exe);
            let cmd_w: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let mut hkey: HKEY = std::ptr::null_mut();
            let st = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                )
            };
            if st != ERROR_SUCCESS {
                return Err(format!("Ошибка открытия ключа автозапуска (код {st})"));
            }
            let set_st = unsafe {
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd_w.as_ptr().cast(),
                    (cmd_w.len() * std::mem::size_of::<u16>()) as u32,
                )
            };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if set_st != ERROR_SUCCESS {
                return Err(format!("Ошибка записи автозапуска (код {set_st})"));
            }
            Ok(())
        } else {
            let mut hkey: HKEY = std::ptr::null_mut();
            let st = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if st == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if st != ERROR_SUCCESS {
                return Err(format!("Ошибка открытия ключа автозапуска (код {st})"));
            }
            let del_st = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if del_st == ERROR_SUCCESS || del_st == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("Ошибка удаления автозапуска (код {del_st})"))
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(())
    }
}

/// Returns seconds elapsed since the last keyboard/mouse input on Windows (`GetLastInputInfo`).
pub fn system_idle_seconds() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let ok = unsafe { GetLastInputInfo(&mut lii) };
        if ok == 0 {
            return 0;
        }
        let now_tick = unsafe { GetTickCount() };
        u64::from(now_tick.wrapping_sub(lii.dwTime)) / 1000
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Detects whether Windows screensaver is running or the workstation session is locked.
pub fn is_workstation_locked_or_screensaver() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED};
        use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETSCREENSAVERRUNNING,
        };

        const DESKTOP_READOBJECTS: u32 = 0x0001;

        let mut ss_running: i32 = 0;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETSCREENSAVERRUNNING,
                0,
                (&mut ss_running as *mut i32).cast(),
                0,
            )
        };
        if ok != 0 && ss_running != 0 {
            return true;
        }

        let hdesk = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
        if !hdesk.is_null() {
            unsafe {
                let _ = CloseDesktop(hdesk);
            }
            false
        } else {
            unsafe { GetLastError() == ERROR_ACCESS_DENIED }
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Pure decision helper for Auto-Away polling timer.
pub fn should_be_auto_away(auto_away_minutes: i32, idle_secs: u64, locked: bool) -> bool {
    if auto_away_minutes <= 0 {
        return false;
    }
    locked || idle_secs >= (auto_away_minutes as u64).saturating_mul(60)
}

/// Resolves default downloads directory: `SHGetKnownFolderPath(FOLDERID_Downloads)` + `\1C-Connect`
/// (fallback `%USERPROFILE%\Downloads\1C-Connect`, then `<data_dir>\downloads`).
pub fn default_downloads_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

        let mut raw_ptr: *mut u16 = std::ptr::null_mut();
        let hr = unsafe {
            SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut raw_ptr)
        };
        let resolved = if hr >= 0 && !raw_ptr.is_null() {
            let mut len = 0usize;
            unsafe {
                while *raw_ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(raw_ptr, len);
                Some(String::from_utf16_lossy(slice))
            }
        } else {
            None
        };
        if !raw_ptr.is_null() {
            unsafe {
                CoTaskMemFree(raw_ptr.cast());
            }
        }
        if let Some(path_str) = resolved {
            if !path_str.trim().is_empty() {
                return PathBuf::from(path_str).join("1C-Connect");
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile).join("Downloads").join("1C-Connect");
        }
    }
    connect_core::default_data_dir().join("downloads")
}

/// Resolves active downloads directory from `UiSettings` (`custom_mode` + `custom_dir`),
/// falling back to `default_downloads_dir()` when custom mode is off or empty.
pub fn resolve_downloads_dir(custom_mode: bool, custom_dir: &str) -> PathBuf {
    if custom_mode {
        let trimmed = custom_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_downloads_dir()
}

/// Ensures `dir` exists and opens it in Windows Explorer / OS file manager.
pub fn open_folder_in_explorer(dir: &Path) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Err(format!("Не удалось создать папку {}: {e}", dir.display()));
    }
    open::that(dir).map_err(|e| format!("Не удалось открыть папку {}: {e}", dir.display()))
}

/// Sets Win32 DWM immersive dark/light titlebar attribute (`DWMWA_USE_IMMERSIVE_DARK_MODE = 20`)
/// so Light theme uses a light window frame and Dark theme uses a dark window frame.
pub fn apply_window_dark_titlebar_for_hwnd(hwnd: isize, dark: bool) {
    #[cfg(windows)]
    {
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: isize,
                dw_attribute: u32,
                pv_attribute: *const i32,
                cb_attribute: u32,
            ) -> i32;
        }
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        let val: i32 = if dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &val,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, dark);
    }
}

/// Applies dark/light titlebar attribute to the current process's main window.
pub fn apply_window_dark_titlebar_by_title(title: &str, dark: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        let mut hwnd = win_taskbar::find_own_main_hwnd();
        if hwnd.is_null() {
            let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            hwnd = unsafe { FindWindowW(std::ptr::null(), title_w.as_ptr()) };
        }
        if !hwnd.is_null() {
            apply_window_dark_titlebar_for_hwnd(hwnd as isize, dark);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (title, dark);
    }
}

/// Restores (if hidden in tray or minimized) and brings the current process's main window to the foreground.
pub fn bring_own_window_to_foreground() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BringWindowToTop, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        let hwnd = win_taskbar::find_own_main_hwnd_including_hidden();
        if !hwnd.is_null() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                if IsIconic(hwnd) != 0 {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

/// Ensures at most one running instance per database path.
///
/// When a second process launches for the same DB, `acquire` signals the running
/// instance to unhide/restore from tray and focus its window, then returns `None`
/// so the duplicate process exits immediately.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    inner: win_single_instance::Guard,
}

impl SingleInstanceGuard {
    pub fn acquire(db_path: &std::path::Path) -> Option<Self> {
        #[cfg(windows)]
        {
            win_single_instance::Guard::acquire(db_path).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = db_path;
            Some(Self {})
        }
    }

    pub fn start_activation_listener<F>(&mut self, on_activate: F)
    where
        F: Fn() + Send + 'static,
    {
        #[cfg(windows)]
        self.inner.start_activation_listener(on_activate);
        #[cfg(not(windows))]
        let _ = on_activate;
    }
}

#[cfg(windows)]
mod win_single_instance {
    use std::path::Path;
    use std::ptr;
    use std::thread::JoinHandle;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForMultipleObjects,
        EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn scope_hash(db_path: &Path) -> u64 {
        let abs = if db_path.is_absolute() {
            db_path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(db_path))
                .unwrap_or_else(|_| db_path.to_path_buf())
        };
        let raw = abs.to_string_lossy().replace('/', "\\");
        let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let mut parts: Vec<&str> = Vec::new();
        for seg in stripped.split('\\') {
            match seg {
                "" | "." => {}
                ".." => {
                    let _ = parts.pop();
                }
                other => parts.push(other),
            }
        }
        let normalized = parts.join("\\").to_lowercase();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in normalized.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    pub struct Guard {
        mutex: HANDLE,
        activate_event: HANDLE,
        shutdown_event: HANDLE,
        listener: Option<JoinHandle<()>>,
    }

    impl Guard {
        pub fn acquire(db_path: &Path) -> Option<Self> {
            let hash = scope_hash(db_path);
            let mutex_name = to_wide_nul(&format!("Local\\ConnectR_Instance_{hash:016x}"));
            let event_name = to_wide_nul(&format!("Local\\ConnectR_Activate_{hash:016x}"));

            unsafe {
                let mutex = CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());
                if mutex.is_null() {
                    // Fail open if OS refuses mutex creation (should never happen in normal session)
                    return Some(Self {
                        mutex: ptr::null_mut(),
                        activate_event: ptr::null_mut(),
                        shutdown_event: ptr::null_mut(),
                        listener: None,
                    });
                }

                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(mutex);
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    for _ in 0..10 {
                        let ev = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
                        if !ev.is_null() {
                            let _ = SetEvent(ev);
                            let _ = CloseHandle(ev);
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    return None;
                }

                // Auto-reset activation event (stays signaled until primary instance handles it)
                let activate_event = CreateEventW(ptr::null(), 0, 0, event_name.as_ptr());
                // Manual-reset unnamed shutdown event for clean thread exit on Drop
                let shutdown_event = CreateEventW(ptr::null(), 1, 0, ptr::null());

                Some(Self {
                    mutex,
                    activate_event,
                    shutdown_event,
                    listener: None,
                })
            }
        }

        pub fn start_activation_listener<F>(&mut self, on_activate: F)
        where
            F: Fn() + Send + 'static,
        {
            if self.activate_event.is_null() || self.shutdown_event.is_null() {
                return;
            }
            let act_raw = self.activate_event as usize;
            let stop_raw = self.shutdown_event as usize;
            let handle = std::thread::spawn(move || {
                let handles = [act_raw as HANDLE, stop_raw as HANDLE];
                loop {
                    let res = unsafe {
                        WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE)
                    };
                    if res == WAIT_OBJECT_0 {
                        on_activate();
                    } else {
                        break;
                    }
                }
            });
            self.listener = Some(handle);
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                if !self.shutdown_event.is_null() {
                    let _ = SetEvent(self.shutdown_event);
                }
            }
            if let Some(h) = self.listener.take() {
                let _ = h.join();
            }
            unsafe {
                if !self.shutdown_event.is_null() {
                    let _ = CloseHandle(self.shutdown_event);
                }
                if !self.activate_event.is_null() {
                    let _ = CloseHandle(self.activate_event);
                }
                if !self.mutex.is_null() {
                    let _ = CloseHandle(self.mutex);
                }
            }
        }
    }
}

/// Updates Windows taskbar overlay badge using embedded `unread-1..9.png` icons (0 clears).
pub fn update_taskbar_unread_badge(unread: i32) {
    use std::sync::atomic::AtomicI32;
    static LAST_BADGE: AtomicI32 = AtomicI32::new(-1);
    let clamped = unread.clamp(0, 9);
    if LAST_BADGE.swap(clamped, Ordering::Relaxed) == clamped {
        return;
    }
    #[cfg(windows)]
    {
        win_taskbar::set_overlay_unread(clamped);
    }
    #[cfg(not(windows))]
    {
        let _ = clamped;
    }
}

/// Formats the raw command-line argument for `explorer.exe` so paths containing
/// spaces or commas are quoted cleanly: `/select,"<path>"`.
fn format_explorer_select_arg(path: &Path) -> String {
    let clean = path.display().to_string().replace('"', "");
    format!("/select,\"{clean}\"")
}

/// Reveals `path` in Windows Explorer (with the file selected), using `raw_arg`
/// so paths containing commas or spaces do not break `/select,`.
pub fn reveal_in_explorer(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format_explorer_select_arg(path))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = open::that(path.parent().unwrap_or(path));
    }
}

/// Attaches to the parent console (if any) for short CLI modes such as `--smoke-check`
/// in a `windows_subsystem = "windows"` executable so interactive terminals display
/// stdout/stderr while piped/redirected runs continue to work.
pub fn attach_parent_console_if_available() {
    #[cfg(windows)]
    {
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn single_instance_blocks_second_acquire_and_fires_activation_callback() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_root = std::env::temp_dir().join("connect_r_single_inst_tests");
        let db1 = tmp_root.join(format!("test-single-inst-{uniq}-a.db"));
        let db2 = tmp_root.join(format!("test-single-inst-{uniq}-b.db"));

        let mut g1 = SingleInstanceGuard::acquire(&db1).expect("first acquire must succeed");
        let (tx, rx) = mpsc::channel();
        g1.start_activation_listener(move || {
            let _ = tx.send(());
        });

        // Create db1 on disk after first acquire (mirrors real first-run DB creation)
        // and also verify slash/case-variant paths hash identically
        let _ = std::fs::create_dir_all(db1.parent().unwrap());
        let _ = std::fs::write(&db1, b"");
        let db1_variant = std::path::PathBuf::from(
            db1.to_string_lossy().replace('\\', "/").to_uppercase(),
        );

        // Second acquire for the SAME db (even with different case/slashes & file now existing)
        assert!(SingleInstanceGuard::acquire(&db1_variant).is_none());
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "first instance must receive activation signal from second launch"
        );
        let _ = std::fs::remove_file(&db1);

        // Separate db path must NOT conflict
        let g2 = SingleInstanceGuard::acquire(&db2)
            .expect("different db path must acquire independently");
        drop(g2);

        // After primary guard drops, re-acquiring same db succeeds again
        drop(g1);
        let g3 = SingleInstanceGuard::acquire(&db1)
            .expect("acquire after primary exit must succeed");
        drop(g3);
    }

    #[test]
    fn build_smoothed_chat_bg_tile_scales_to_dpi_and_skips_1x() {
        assert!(build_smoothed_chat_bg_tile(true, 1.0).is_none());
        assert!(build_smoothed_chat_bg_tile(false, 1.005).is_none());

        let img_150 = build_smoothed_chat_bg_tile(true, 1.5).expect("150% DPI tile");
        assert_eq!((img_150.size().width, img_150.size().height), (1380, 1380));

        let img_125 = build_smoothed_chat_bg_tile(false, 1.25).expect("125% DPI tile");
        assert_eq!((img_125.size().width, img_125.size().height), (1150, 1150));
    }

    #[test]
    fn explorer_select_arg_quotes_spaces_and_commas() {
        let p = Path::new(r"C:\Users\Test User\Documents\a, b\report, final (1).pdf");
        assert_eq!(
            format_explorer_select_arg(p),
            r#"/select,"C:\Users\Test User\Documents\a, b\report, final (1).pdf""#
        );

        // Stray double quotes are stripped so they cannot break out of quoting
        let injected = Path::new(r#"C:\tmp\bad"name,1.txt"#);
        assert_eq!(
            format_explorer_select_arg(injected),
            r#"/select,"C:\tmp\badname,1.txt""#
        );
    }

    #[test]
    fn toast_activation_dispatches_chat_key_and_maps_sections() {
        assert_eq!(section_for_chat_key("line_prov:l1:c1"), 2);
        assert_eq!(section_for_chat_key("line_rec:l1:me"), 1);
        assert_eq!(section_for_chat_key("line_recv:l1"), 1);
        assert_eq!(section_for_chat_key("line:l1"), 1);
        assert_eq!(section_for_chat_key("p2p:u-petrova"), 4);
        assert_eq!(section_for_chat_key("business:u1"), 4);
        assert_eq!(section_for_chat_key("conf:conf-work"), 4);

        assert_eq!(client_line_id_from_chat_key("line_prov:l1:c1"), Some("l1"));
        assert_eq!(client_line_id_from_chat_key("line_prov::c1"), None);
        assert_eq!(client_line_id_from_chat_key("line_rec:l1:me"), None);
        assert_eq!(client_line_id_from_chat_key("p2p:u-petrova"), None);

        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let rec_c = received.clone();
        register_toast_activation_handler(move |ck| {
            rec_c.lock().unwrap().push(ck);
        });

        assert!(!dispatch_toast_activation("   "));
        assert!(dispatch_toast_activation("p2p:u-petrova"));
        assert!(dispatch_toast_activation("line_prov:l1:c1"));

        let got = received.lock().unwrap().clone();
        assert_eq!(got, vec!["p2p:u-petrova".to_string(), "line_prov:l1:c1".to_string()]);

        if let Ok(mut slot) = TOAST_ACTIVATION_HANDLER.lock() {
            *slot = None;
        }
    }

    #[test]
    fn autostart_command_quotes_exe_and_passes_with_os_started() {
        let p = Path::new(r"C:\Program Files\ConnectR\connect-r.exe");
        assert_eq!(
            format_autostart_command(p),
            r#""C:\Program Files\ConnectR\connect-r.exe" --withOsStarted"#
        );
    }

    #[test]
    fn auto_away_threshold_and_lock_rules() {
        assert!(!should_be_auto_away(-1, 9999, true));
        assert!(!should_be_auto_away(0, 9999, true));
        assert!(!should_be_auto_away(5, 299, false));
        assert!(should_be_auto_away(5, 300, false));
        assert!(should_be_auto_away(5, 0, true));
    }

    #[test]
    fn prune_old_session_logs_keeps_newest_and_cleans_rolled_volumes() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("connect_r_logs_prune_{uniq}"));
        std::fs::create_dir_all(&dir).unwrap();

        for i in 1..=18u32 {
            let name = format!("2026-12-{i:02} 10-00-00.log");
            std::fs::write(dir.join(&name), b"log").unwrap();
            if i <= 3 {
                std::fs::write(dir.join(format!("{name}.1")), b"rolled").unwrap();
            }
        }
        // Unrelated file must be untouched
        std::fs::write(dir.join("crash.log"), b"keep").unwrap();

        prune_old_session_logs(&dir, 15);

        assert!(!dir.join("2026-12-01 10-00-00.log").exists());
        assert!(!dir.join("2026-12-01 10-00-00.log.1").exists());
        assert!(!dir.join("2026-12-03 10-00-00.log").exists());
        assert!(!dir.join("2026-12-03 10-00-00.log.1").exists());
        assert!(dir.join("2026-12-04 10-00-00.log").exists());
        assert!(dir.join("2026-12-18 10-00-00.log").exists());
        assert!(dir.join("crash.log").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_downloads_dir_uses_default_or_custom() {
        let def = default_downloads_dir();
        assert!(
            def.ends_with("1C-Connect") || def.ends_with("downloads"),
            "unexpected default downloads dir: {}",
            def.display()
        );
        assert_eq!(resolve_downloads_dir(false, r"C:\CustomDir"), def);
        assert_eq!(resolve_downloads_dir(true, "   "), def);
        assert_eq!(
            resolve_downloads_dir(true, r"C:\CustomDir"),
            PathBuf::from(r"C:\CustomDir")
        );
    }

    #[test]
    fn rotating_session_log_rotates_when_limit_exceeded() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("connect_r_log_rot_{uniq}"));
        let mut log = RotatingSessionLog::new(dir.clone(), "2026-12-30 13-00-00.log".to_string());
        log.write_bytes_with_limit(b"1234567890", 12);
        log.write_bytes_with_limit(b"abcde", 12);
        log.flush_file();

        assert_eq!(
            std::fs::read_to_string(dir.join("2026-12-30 13-00-00.log.1")).unwrap(),
            "1234567890"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("2026-12-30 13-00-00.log")).unwrap(),
            "abcde"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
