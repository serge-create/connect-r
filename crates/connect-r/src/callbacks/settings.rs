use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use app_model::AppCommand;
use slint::{ComponentHandle, SharedString};

use crate::bridge;
use crate::bridge::models::PendingDeviceTerminate;
use crate::platform;
use crate::settings::{self, UiSettings};
use crate::Theme;

use super::CallbackContext;

const MOBILE_DOWNLOAD_QR_URL: &str = "https://1c-connect.com/download/mobile/";
const MOBILE_DOWNLOAD_LINK_URL: &str = "https://1c-connect.com/download/";

thread_local! {
    static SETTINGS_SLOT: RefCell<Option<(Rc<RefCell<UiSettings>>, PathBuf)>> = const { RefCell::new(None) };
}

fn push_auto_download_settings(s: &UiSettings, ctrl: &app_model::AppController) {
    let dir = platform::resolve_downloads_dir(s.downloads_custom_mode, &s.downloads_dir);
    ctrl.send(AppCommand::UpdateAutoDownloadSettings(
        s.to_auto_download_settings(dir),
    ));
}

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    let models = ctx.models;
    let ui_settings_rc = ctx.ui_settings_rc;
    let settings_path = ctx.settings_path;

    SETTINGS_SLOT.with(|slot| {
        *slot.borrow_mut() = Some((ui_settings_rc.clone(), settings_path.clone()));
    });

    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_theme_mode_changed(move |idx| {
            let mode = settings::ThemeMode::from_index(idx);
            let dark = match mode {
                settings::ThemeMode::Light => false,
                settings::ThemeMode::Dark => true,
                settings::ThemeMode::System => !platform::system_prefers_light_theme(),
            };
            {
                let mut s = s_rc.borrow_mut();
                s.theme_mode = mode;
                s.save(&sp);
            }
            if let Some(w) = weak.upgrade() {
                w.global::<Theme>().set_dark_mode(dark);
                w.set_theme_mode_idx(idx);
                platform::update_smoothed_chat_bg(&w, dark, w.window().scale_factor());
                let title = w.get_window_title().to_string();
                platform::apply_window_dark_titlebar_by_title(&title, dark);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_light_scheme_changed(move |idx| {
            let scheme = settings::LightColorScheme::from_index(idx);
            {
                let mut s = s_rc.borrow_mut();
                s.light_scheme = scheme;
                s.save(&sp);
            }
            if let Some(w) = weak.upgrade() {
                w.global::<Theme>().set_light_scheme(idx);
                w.set_light_scheme_idx(idx);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_sound(move |enabled| {
            platform::set_sound_enabled(enabled);
            s_rc.borrow_mut().sound_enabled = enabled;
            s_rc.borrow().save(&sp);
            if let Some(w) = weak.upgrade() {
                w.set_sound_enabled(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_popup_notifications(move |enabled| {
            platform::set_popup_notifications_enabled(enabled);
            s_rc.borrow_mut().popup_notifications = enabled;
            s_rc.borrow().save(&sp);
            if let Some(w) = weak.upgrade() {
                w.set_popup_notifications(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_minimize_to_tray(move |enabled| {
            platform::set_minimize_to_tray(enabled);
            s_rc.borrow_mut().minimize_to_tray = enabled;
            s_rc.borrow().save(&sp);
            if let Some(w) = weak.upgrade() {
                w.set_minimize_to_tray(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_hardware_accel(move |enabled| {
            s_rc.borrow_mut().hardware_acceleration = enabled;
            s_rc.borrow().save(&sp);
            if let Some(w) = weak.upgrade() {
                w.set_hardware_accel(enabled);
            }
            bridge::show_transient_toast(
                weak.clone(),
                "Режим рендера сохранён. Перезапустите приложение для применения.".to_string(),
                false,
            );
        });
    }

    // === P1.7: Windows Autostart, Start Minimized, Auto-Away, Logging, Downloads ===
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_autostart(move |enabled| match platform::set_windows_autostart(enabled) {
            Ok(()) => {
                {
                    let mut s = s_rc.borrow_mut();
                    s.autostart_with_os = enabled;
                    s.save(&sp);
                }
                if let Some(w) = weak.upgrade() {
                    w.set_autostart_with_os(enabled);
                }
            }
            Err(err) => {
                if let Some(w) = weak.upgrade() {
                    w.set_autostart_with_os(!enabled);
                }
                bridge::show_transient_toast(weak.clone(), err, true);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_start_minimized(move |enabled| {
            {
                let mut s = s_rc.borrow_mut();
                s.start_minimized = enabled;
                s.save(&sp);
            }
            if let Some(w) = weak.upgrade() {
                w.set_start_minimized(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_auto_away_changed(move |idx| {
            let mins = settings::auto_away_index_to_minutes(idx);
            {
                let mut s = s_rc.borrow_mut();
                s.auto_away_minutes = mins;
                s.save(&sp);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_away_idx(settings::auto_away_minutes_to_index(mins));
            }
            if mins <= 0 {
                c.send(AppCommand::SetAutoAway { away: false });
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let weak = ui.as_weak();
        ui.on_toggle_logging(move |enabled| {
            platform::set_logging_enabled(enabled);
            {
                let mut s = s_rc.borrow_mut();
                s.logging_enabled = enabled;
                s.save(&sp);
            }
            if let Some(w) = weak.upgrade() {
                w.set_logging_enabled(enabled);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_open_logs_folder(move || {
            let logs_dir = platform::logs_dir_for_data_dir(&connect_core::default_data_dir());
            if let Err(err) = platform::open_folder_in_explorer(&logs_dir) {
                bridge::show_transient_toast(weak.clone(), err, true);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_pick_downloads_dir(move || {
            let current = {
                let s = s_rc.borrow();
                platform::resolve_downloads_dir(s.downloads_custom_mode, &s.downloads_dir)
            };
            let cc = c.clone();
            let wk = weak.clone();
            std::thread::spawn(move || {
                let mut dlg =
                    rfd::FileDialog::new().set_title("Выберите папку для сохранения файлов");
                if current.exists() {
                    dlg = dlg.set_directory(&current);
                }
                let Some(picked) = dlg.pick_folder() else {
                    // Cancel-safe: do nothing when user cancels picker
                    return;
                };
                let picked_str = picked.to_string_lossy().to_string();
                let _ = slint::invoke_from_event_loop(move || {
                    SETTINGS_SLOT.with(|slot| {
                        if let Some((ref settings_rc, ref sp)) = *slot.borrow() {
                            let mut s = settings_rc.borrow_mut();
                            s.downloads_custom_mode = true;
                            s.downloads_dir = picked_str.clone();
                            s.save(sp);
                            push_auto_download_settings(&s, &cc);
                        }
                    });
                    if let Some(w) = wk.upgrade() {
                        w.set_downloads_custom_mode(true);
                        w.set_downloads_dir_display(SharedString::from(picked_str));
                    }
                });
            });
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_reset_downloads_dir(move || {
            let resolved = {
                let mut s = s_rc.borrow_mut();
                s.downloads_custom_mode = false;
                s.downloads_dir.clear();
                s.save(&sp);
                push_auto_download_settings(&s, &c);
                platform::resolve_downloads_dir(false, "")
            };
            if let Some(w) = weak.upgrade() {
                w.set_downloads_custom_mode(false);
                w.set_downloads_dir_display(SharedString::from(
                    resolved.to_string_lossy().to_string(),
                ));
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let weak = ui.as_weak();
        ui.on_open_downloads_dir(move || {
            let dir = {
                let s = s_rc.borrow();
                platform::resolve_downloads_dir(s.downloads_custom_mode, &s.downloads_dir)
            };
            if let Err(err) = platform::open_folder_in_explorer(&dir) {
                bridge::show_transient_toast(weak.clone(), err, true);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_auto_download_size_changed(move |idx| {
            let mb = settings::auto_download_index_to_max_mb(idx);
            {
                let mut s = s_rc.borrow_mut();
                s.auto_download_max_mb = mb;
                s.save(&sp);
                push_auto_download_settings(&s, &c);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_download_size_idx(settings::auto_download_max_mb_to_index(mb));
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_toggle_auto_download_line(move |enabled| {
            {
                let mut s = s_rc.borrow_mut();
                s.auto_download_line = enabled;
                s.save(&sp);
                push_auto_download_settings(&s, &c);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_download_line(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_toggle_auto_download_ticket(move |enabled| {
            {
                let mut s = s_rc.borrow_mut();
                s.auto_download_ticket = enabled;
                s.save(&sp);
                push_auto_download_settings(&s, &c);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_download_ticket(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_toggle_auto_download_personal(move |enabled| {
            {
                let mut s = s_rc.borrow_mut();
                s.auto_download_personal = enabled;
                s.save(&sp);
                push_auto_download_settings(&s, &c);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_download_personal(enabled);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_toggle_auto_download_group(move |enabled| {
            {
                let mut s = s_rc.borrow_mut();
                s.auto_download_group = enabled;
                s.save(&sp);
                push_auto_download_settings(&s, &c);
            }
            if let Some(w) = weak.upgrade() {
                w.set_auto_download_group(enabled);
            }
        });
    }

    // === P1.4: Real Host Diagnostics ===
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_open_check_hosts(move || {
            if let Some(w) = weak.upgrade() {
                w.set_check_hosts_open(true);
            }
            c.send(AppCommand::RunHostDiagnostics);
        });
    }
    {
        let c = controller.clone();
        ui.on_retry_host_diagnostics(move || {
            c.send(AppCommand::RunHostDiagnostics);
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_download_diagnostics_log(move || {
            let log_text = m_rc.borrow().last_diagnostics_log.clone();
            if log_text.trim().is_empty() {
                return;
            }
            let default_name = format!(
                "net_diagnostic_{}.log",
                chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
            );
            let wk = weak.clone();
            std::thread::spawn(move || {
                let Some(dest) = rfd::FileDialog::new()
                    .set_title("Сохранить лог диагностики")
                    .set_file_name(&default_name)
                    .add_filter("Лог файлы (*.log)", &["log"])
                    .add_filter("Все файлы (*.*)", &["*"])
                    .save_file()
                else {
                    return;
                };
                match std::fs::write(&dest, log_text.as_bytes()) {
                    Ok(()) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            bridge::show_transient_toast(
                                wk,
                                "Лог диагностики сохранён".to_string(),
                                false,
                            );
                        });
                    }
                    Err(e) => {
                        let msg = format!("Не удалось сохранить лог диагностики: {e}");
                        let _ = slint::invoke_from_event_loop(move || {
                            bridge::show_transient_toast(wk, msg, true);
                        });
                    }
                }
            });
        });
    }

    // === P1.5: Active Devices & Real QR Auth ===
    {
        let c = controller.clone();
        ui.on_load_active_sessions(move || {
            c.send(AppCommand::LoadActiveSessions);
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_request_terminate_device(move |token, name| {
            let tok = token.to_string();
            if tok.trim().is_empty() {
                return;
            }
            m_rc.borrow_mut().pending_terminate_device = Some(PendingDeviceTerminate::Single(tok));
            if let Some(w) = weak.upgrade() {
                w.set_device_confirm_title(SharedString::from("Завершение сессии на устройстве"));
                let name_s = name.trim();
                let msg = if name_s.is_empty() {
                    "Вы действительно хотите завершить сессию на этом устройстве?".to_string()
                } else {
                    format!("Вы действительно хотите завершить сессию на устройстве «{name_s}»?")
                };
                w.set_device_confirm_message(SharedString::from(msg));
                w.set_device_confirm_open(true);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_request_terminate_all_devices(move || {
            m_rc.borrow_mut().pending_terminate_device = Some(PendingDeviceTerminate::AllOthers);
            if let Some(w) = weak.upgrade() {
                w.set_device_confirm_title(SharedString::from(
                    "Завершение сессий на других устройствах",
                ));
                w.set_device_confirm_message(SharedString::from(
                    "Вы действительно хотите завершить все сессии на других устройствах?",
                ));
                w.set_device_confirm_open(true);
            }
        });
    }
    {
        let m_rc = models.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_confirm_terminate_devices(move || {
            if let Some(w) = weak.upgrade() {
                w.set_device_confirm_open(false);
            }
            let pending = m_rc.borrow_mut().pending_terminate_device.take();
            match pending {
                Some(PendingDeviceTerminate::Single(token)) => {
                    c.send(AppCommand::TerminateSession { token });
                }
                Some(PendingDeviceTerminate::AllOthers) => {
                    c.send(AppCommand::TerminateAllOtherSessions);
                }
                None => {}
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_cancel_terminate_devices(move || {
            m_rc.borrow_mut().pending_terminate_device = None;
            if let Some(w) = weak.upgrade() {
                w.set_device_confirm_open(false);
            }
        });
    }
    {
        let m_rc = models.clone();
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_open_auth_qr_dialog(move || {
            m_rc.borrow_mut().qr_expired_at_ms = None;
            if let Some(w) = weak.upgrade() {
                w.set_qr_is_download_mode(false);
                w.set_qr_loading(true);
                w.set_qr_has_image(false);
                w.set_qr_error(SharedString::default());
                w.set_qr_ttl_label(SharedString::default());
                w.set_qr_dialog_open(true);
            }
            c.send(AppCommand::RequestLoginQr);
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_open_download_qr_dialog(move || {
            m_rc.borrow_mut().qr_expired_at_ms = None;
            if let Some(w) = weak.upgrade() {
                w.set_qr_is_download_mode(true);
                w.set_qr_loading(false);
                w.set_qr_ttl_label(SharedString::default());
                if let Some(frame) = app_model::render_qr_rgba(MOBILE_DOWNLOAD_QR_URL, 220) {
                    w.set_qr_image(bridge::helpers::rgba_frame_to_slint_image(&frame));
                    w.set_qr_has_image(true);
                    w.set_qr_error(SharedString::default());
                } else {
                    w.set_qr_has_image(false);
                    w.set_qr_error(SharedString::from("Не удалось сформировать QR-код"));
                }
                w.set_qr_dialog_open(true);
            }
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_refresh_qr_dialog(move || {
            if let Some(w) = weak.upgrade() {
                if w.get_qr_is_download_mode() || w.get_qr_loading() {
                    return;
                }
                w.set_qr_loading(true);
                w.set_qr_error(SharedString::default());
            }
            c.send(AppCommand::RequestLoginQr);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_open_mobile_download_link(move || {
            if let Err(e) = open::that(MOBILE_DOWNLOAD_LINK_URL) {
                bridge::show_transient_toast(
                    weak.clone(),
                    format!("Не удалось открыть ссылку: {e}"),
                    true,
                );
            }
        });
    }
}
