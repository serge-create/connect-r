#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod callbacks;
mod cli_backend;
mod emoji_data;
mod platform;
mod qa_bench;

pub use connect_r::*;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_model::{AppCommand, AppConfig, AppController};
use slint::{ComponentHandle, LogicalSize, ModelRc, SharedString, Timer, Weak};
use tracing::{info, warn};

use cli_backend::{
    detect_active_renderer, parse_args, reexec_with_software_fallback,
    select_backend_with_fallback, FrameStats,
};
use settings::{RequestedRenderer, UiSettings};

pub(crate) type UiStatePair = (
    Rc<RefCell<bridge::UiModels>>,
    Rc<RefCell<Option<Arc<AppController>>>>,
);

thread_local! {
    pub(crate) static UI_STATE: RefCell<Option<UiStatePair>> = const { RefCell::new(None) };
    static TRAY_SLOT: RefCell<Option<platform::TrayHandle>> = const { RefCell::new(None) };
}

pub(crate) fn sync_tray_notifications_label(popup: bool, sound: bool) {
    TRAY_SLOT.with(|slot| {
        if let Some(ref tray) = *slot.borrow() {
            tray.update_notifications_label(popup, sound);
        }
    });
}

fn hide_window_to_tray(w: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor;
    let hidden = w
        .window()
        .with_winit_window(|ww| {
            ww.set_visible(false);
        })
        .is_some();
    if !hidden {
        let _ = w.hide();
    }
}

fn restore_and_focus_window(w: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor;
    let _ = w.show();
    w.window().set_minimized(false);
    let _ = w.window().with_winit_window(|ww| {
        ww.set_visible(true);
        ww.set_minimized(false);
        ww.focus_window();
    });
    platform::bring_own_window_to_foreground();
    let dark = w.global::<Theme>().get_dark_mode();
    let title = w.get_window_title().to_string();
    platform::apply_window_dark_titlebar_by_title(&title, dark);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli_backend::harden_dll_search_path();
    let args = parse_args();
    let mut config = AppConfig::default();
    if args.demo {
        config.demo_mode = true;
        config.db_path = args
            .db_path
            .unwrap_or_else(|| connect_core::default_data_dir().join("demo.db"));
    } else if let Some(p) = args.db_path {
        config.db_path = p;
    }

    if args.smoke_check {
        use std::io::Write;
        platform::attach_parent_console_if_available();
        let res: Result<(), Box<dyn std::error::Error>> = (|| {
            if let Some(parent) = config.db_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let _service = connect_core::ConnectService::open_with_secret_store(
                &config.db_path,
                Arc::new(connect_core::MemorySecretStore::new()),
            )?;
            let _rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                println!(
                    "Smoke check passed: db={}",
                    config.db_path.display()
                );
                let _ = std::io::stdout().flush();
                return Ok(());
            }
            Err(e) => {
                eprintln!("Smoke check failed: {e}");
                let _ = std::io::stderr().flush();
                return Err(e);
            }
        }
    }

    platform::init_windows_app_identity();
    let settings_path = settings::default_settings_path();
    let ui_settings = UiSettings::load(&settings_path);
    let data_dir = connect_core::default_data_dir();
    platform::init_logging_and_crash_hook(&data_dir, ui_settings.logging_enabled);

    // Enforce single instance per DB path (bypassed for scripted QA scenes / benchmarks)
    let mut single_instance = if args.scene.is_none() && args.bench_scenario.is_none() {
        match platform::SingleInstanceGuard::acquire(&config.db_path) {
            Some(guard) => Some(guard),
            None => {
                info!(
                    db = %config.db_path.display(),
                    "Another Коннект-Р instance is already running; activated existing window"
                );
                return Ok(());
            }
        }
    } else {
        None
    };

    let (requested_renderer, renderer_source) =
        settings::resolve_renderer(args.renderer.as_deref(), &ui_settings);

    let frame_stats = Arc::new(Mutex::new(FrameStats::default()));
    let selected_hint = select_backend_with_fallback(
        requested_renderer,
        args.simulate_gpu_fail,
        args.maximized,
        frame_stats.clone(),
    )?;

    info!(
        demo = config.demo_mode,
        db = %config.db_path.display(),
        requested_renderer = requested_renderer.as_str(),
        renderer_source,
        selected_hint,
        maximized = args.maximized,
        "Starting Коннект-Р"
    );

    let ui = match MainWindow::new() {
        Ok(w) => w,
        Err(e) if requested_renderer == RequestedRenderer::Gpu => {
            warn!(error = %e, "MainWindow creation failed with GPU renderer; relaunching with software fallback");
            drop(single_instance.take());
            if reexec_with_software_fallback() {
                return Ok(());
            }
            return Err(e.into());
        }
        Err(e) => return Err(e.into()),
    };

    if let Some(ref mut guard) = single_instance {
        let weak = ui.as_weak();
        guard.start_activation_listener(move || {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    restore_and_focus_window(&w);
                }
                UI_STATE.with(|s| {
                    if let Some((_, ref c_rc)) = *s.borrow() {
                        if let Some(ref ctrl) = *c_rc.borrow() {
                            ctrl.send(AppCommand::SetWindowFocused(true));
                        }
                    }
                });
            });
        });
    }

    let active_renderer_label = detect_active_renderer(&ui, requested_renderer);
    info!(active_renderer = active_renderer_label, "Renderer initialized");

    if !args.maximized {
        ui.window()
            .set_size(LogicalSize::new(args.width as f32, args.height as f32));
    }

    let resolved_downloads_dir =
        platform::resolve_downloads_dir(ui_settings.downloads_custom_mode, &ui_settings.downloads_dir);
    let initial_auto_dl = ui_settings.to_auto_download_settings(resolved_downloads_dir.clone());
    let initial_clients_period_days = ui_settings.clients_period_days;
    let start_hidden = args.scene.is_none()
        && args.bench_scenario.is_none()
        && settings::should_start_minimized_to_tray(&ui_settings, args.with_os_started);

    ui.set_demo_mode(args.demo);
    ui.set_app_version(SharedString::from(env!("CARGO_PKG_VERSION")));
    ui.set_sound_enabled(ui_settings.sound_enabled);
    ui.set_popup_notifications(ui_settings.popup_notifications);
    ui.set_minimize_to_tray(ui_settings.minimize_to_tray);
    ui.set_hardware_accel(ui_settings.hardware_acceleration);
    ui.set_active_renderer_label(SharedString::from(active_renderer_label));
    ui.set_autostart_with_os(ui_settings.autostart_with_os);
    ui.set_start_minimized(ui_settings.start_minimized);
    ui.set_auto_away_idx(settings::auto_away_minutes_to_index(
        ui_settings.auto_away_minutes,
    ));
    ui.set_away_on_screen_lock(ui_settings.away_on_screen_lock);
    ui.set_logging_enabled(ui_settings.logging_enabled);
    ui.set_logs_dir_display(SharedString::from(
        platform::logs_dir_for_data_dir(&data_dir)
            .to_string_lossy()
            .to_string(),
    ));
    ui.set_clients_period_idx(settings::clients_period_to_index(
        ui_settings.clients_period_days,
    ));
    ui.set_birthday_notify_idx(settings::birthday_notify_to_index(
        ui_settings.birthday_notify_days,
    ));
    ui.set_downloads_custom_mode(ui_settings.downloads_custom_mode);
    ui.set_downloads_dir_display(SharedString::from(
        resolved_downloads_dir.to_string_lossy().to_string(),
    ));
    ui.set_auto_download_size_idx(settings::auto_download_max_mb_to_index(
        ui_settings.auto_download_max_mb,
    ));
    ui.set_auto_download_line(ui_settings.auto_download_line);
    ui.set_auto_download_ticket(ui_settings.auto_download_ticket);
    ui.set_auto_download_personal(ui_settings.auto_download_personal);
    ui.set_auto_download_group(ui_settings.auto_download_group);
    platform::set_sound_enabled(ui_settings.sound_enabled);
    platform::set_popup_notifications_enabled(ui_settings.popup_notifications);
    platform::set_minimize_to_tray(ui_settings.minimize_to_tray);
    platform::set_logging_enabled(ui_settings.logging_enabled);

    let sys_light = platform::system_prefers_light_theme();
    let (dark_mode, light_scheme_idx) = settings::resolve_theme(
        args.theme.as_deref(),
        args.scheme.as_deref(),
        &ui_settings,
        sys_light,
    );
    ui.global::<Theme>().set_dark_mode(dark_mode);
    ui.global::<Theme>().set_light_scheme(light_scheme_idx);
    platform::update_smoothed_chat_bg(&ui, dark_mode, ui.window().scale_factor());
    let effective_mode_idx = if args.theme.is_some() {
        if dark_mode { 1 } else { 0 }
    } else {
        ui_settings.theme_mode.as_index()
    };
    ui.set_theme_mode_idx(effective_mode_idx);
    ui.set_light_scheme_idx(light_scheme_idx);

    let models = Rc::new(RefCell::new(bridge::UiModels {
        demo_mode: args.demo,
        birthday_notify_days: ui_settings.birthday_notify_days,
        ..Default::default()
    }));
    {
        let m = models.borrow();
        ui.set_chats(ModelRc::from(m.chats.clone()));
        ui.set_messages(ModelRc::from(m.messages.clone()));
        ui.set_tickets(ModelRc::from(m.tickets.clone()));
        ui.set_home_tickets(ModelRc::from(m.home_tickets.clone()));
        ui.set_ticket_statuses(ModelRc::from(m.ticket_statuses.clone()));
        ui.set_ticket_kinds(ModelRc::from(m.ticket_kinds.clone()));
        ui.set_ticket_types(ModelRc::from(m.ticket_types.clone()));
        ui.set_ticket_channels(ModelRc::from(m.ticket_channels.clone()));
        ui.set_ticket_executors(ModelRc::from(m.ticket_executors.clone()));
        ui.set_ticket_create_lines(ModelRc::from(m.ticket_create_lines.clone()));
        ui.set_ticket_create_clients(ModelRc::from(m.ticket_create_clients.clone()));
        ui.set_ticket_create_kinds(ModelRc::from(m.ticket_create_kinds.clone()));
        ui.set_ticket_create_types(ModelRc::from(m.ticket_create_types.clone()));
        ui.set_ticket_files(ModelRc::from(m.ticket_files.clone()));
        ui.set_ticket_messages(ModelRc::from(m.ticket_messages.clone()));
        ui.set_emoji_items(ModelRc::from(m.emoji_items.clone()));
        ui.set_chat_search_results(ModelRc::from(m.chat_search_results.clone()));
        ui.set_picker_items(ModelRc::from(m.picker_items.clone()));
        ui.set_group_picker_items(ModelRc::from(m.group_picker_items.clone()));
        ui.set_side_members(ModelRc::from(m.side_members.clone()));
        ui.set_side_files(ModelRc::from(m.side_files.clone()));
        ui.set_side_common_groups(ModelRc::from(m.side_common_groups.clone()));
        ui.set_mentions(ModelRc::from(m.mentions.clone()));
        ui.set_client_lines(ModelRc::from(m.client_lines.clone()));
        ui.set_devices(ModelRc::from(m.devices.clone()));
        ui.set_host_check_items(ModelRc::from(m.host_checks.clone()));
        bridge::set_emoji_category(&ui, &m, 0, &ui_settings.recent_emojis);
    }

    let ui_weak_events: Weak<MainWindow> = ui.as_weak();
    let ctrl_slot: Rc<RefCell<Option<Arc<AppController>>>> = Rc::new(RefCell::new(None));
    let models_events = models.clone();
    let ctrl_slot_events = ctrl_slot.clone();

    UI_STATE.with(|s| {
        *s.borrow_mut() = Some((models_events, ctrl_slot_events));
    });

    let sink = Arc::new(move |ev: app_model::AppEvent| {
        let weak = ui_weak_events.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            UI_STATE.with(|s| {
                if let Some((ref m_rc, ref c_rc)) = *s.borrow() {
                    if let Some(ref ctrl) = *c_rc.borrow() {
                        bridge::apply_event(&window, &mut m_rc.borrow_mut(), ctrl, ev);
                    }
                }
            });
        });
    });

    let controller = Arc::new(AppController::start(config, sink)?);
    *ctrl_slot.borrow_mut() = Some(controller.clone());
    controller.send(AppCommand::UpdateAutoDownloadSettings(initial_auto_dl));
    controller.send(AppCommand::SetClientsPeriodDays(initial_clients_period_days));

    // Toast notification click activation -> restore window & open target chat
    {
        let weak = ui.as_weak();
        let ctrl = controller.clone();
        platform::register_toast_activation_handler(move |chat_key| {
            let weak = weak.clone();
            let ctrl = ctrl.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(w) = weak.upgrade() else {
                    return;
                };
                restore_and_focus_window(&w);
                ctrl.send(AppCommand::SetWindowFocused(true));
                if w.get_screen() != 1 {
                    return;
                }
                let sec = platform::section_for_chat_key(&chat_key);
                w.set_active_section(sec);
                ctrl.send(AppCommand::SetActiveSection(sec));
                if let Some(line_id) = platform::client_line_id_from_chat_key(&chat_key) {
                    ctrl.send(AppCommand::SelectClientLine {
                        line_id: line_id.to_string(),
                    });
                }
                ctrl.send(AppCommand::SelectChat { chat_key });
            });
        });
    }

    let ui_settings_rc = Rc::new(RefCell::new(ui_settings));

    // Apply initial Windows titlebar dark/light mode
    {
        let title_init = ui.get_window_title().to_string();
        let weak_tb = ui.as_weak();
        Timer::single_shot(Duration::from_millis(60), move || {
            let cur_title = weak_tb
                .upgrade()
                .map(|w| w.get_window_title().to_string())
                .unwrap_or(title_init);
            platform::apply_window_dark_titlebar_by_title(&cur_title, dark_mode);
        });
    }

    // Defer system tray initialization slightly so Shell_NotifyIconW does not delay first window paint
    {
        let ui_weak_tray = ui.as_weak();
        let ctrl_tray = controller.clone();
        let s_rc_tray = ui_settings_rc.clone();
        Timer::single_shot(Duration::from_millis(150), move || {
            if let Some(w) = ui_weak_tray.upgrade() {
                let dark = w.global::<Theme>().get_dark_mode();
                platform::update_smoothed_chat_bg(&w, dark, w.window().scale_factor());
            }
            let (cur_popup, cur_sound) = {
                let s = s_rc_tray.borrow();
                (s.popup_notifications, s.sound_enabled)
            };
            let tray = platform::init_tray(cur_popup, cur_sound, move |action| {
                let weak = ui_weak_tray.clone();
                let ctrl = ctrl_tray.clone();
                let _ = slint::invoke_from_event_loop(move || match action {
                    platform::TrayAction::Show => {
                        if let Some(w) = weak.upgrade() {
                            restore_and_focus_window(&w);
                        }
                        ctrl.send(AppCommand::SetWindowFocused(true));
                    }
                    platform::TrayAction::ToggleNotifications => {
                        let enable = if let Some(w) = weak.upgrade() {
                            !w.get_popup_notifications() && !w.get_sound_enabled()
                        } else {
                            true
                        };
                        platform::set_popup_notifications_enabled(enable);
                        platform::set_sound_enabled(enable);
                        if let Some(w) = weak.upgrade() {
                            w.set_popup_notifications(enable);
                            w.set_sound_enabled(enable);
                        }
                        callbacks::settings::apply_tray_notifications_toggle(enable);
                        sync_tray_notifications_label(enable, enable);
                    }
                    platform::TrayAction::Quit => {
                        ctrl.shutdown();
                        let _ = slint::quit_event_loop();
                    }
                });
            });
            TRAY_SLOT.with(|slot| {
                *slot.borrow_mut() = tray;
            });
        });
    }

    callbacks::wire_all(&callbacks::CallbackContext {
        ui: &ui,
        controller: &controller,
        models: &models,
        ui_settings_rc: &ui_settings_rc,
        settings_path: &settings_path,
        demo_mode: args.demo,
    });

    // Close-to-tray behavior when enabled in Settings
    {
        let weak = ui.as_weak();
        let ctrl = controller.clone();
        ui.window().on_close_requested(move || {
            if platform::minimize_to_tray_enabled() {
                if let Some(w) = weak.upgrade() {
                    hide_window_to_tray(&w);
                }
                ctrl.send(AppCommand::SetWindowFocused(false));
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                let _ = slint::quit_event_loop();
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    // Native OS file drag-and-drop + right-click over selectable message text + window focus tracking + frame-time start hook via Slint winit backend
    {
        use slint::winit_030::{winit, WinitWindowAccessor};
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        let stats_ev = frame_stats.clone();
        let last_cursor_logical = Rc::new(std::cell::Cell::new((0.0f32, 0.0f32)));
        ui.window().on_winit_window_event(move |win, event| {
            match event {
                winit::event::WindowEvent::Focused(focused) => {
                    c.send(AppCommand::SetWindowFocused(*focused));
                }
                winit::event::WindowEvent::CursorMoved { position, .. } => {
                    let sf = f64::from(win.scale_factor()).max(0.5);
                    last_cursor_logical.set(((position.x / sf) as f32, (position.y / sf) as f32));
                }
                winit::event::WindowEvent::MouseInput {
                    state: winit::event::ElementState::Pressed,
                    button: winit::event::MouseButton::Right,
                    ..
                } => {
                    let (lx, ly) = last_cursor_logical.get();
                    if let Some(u) = weak.upgrade() {
                        if u.invoke_try_open_hovered_msg_ctx_menu(lx, ly) {
                            return slint::winit_030::EventResult::PreventDefault;
                        }
                    }
                }
                winit::event::WindowEvent::DroppedFile(path) => {
                    let has_chat = !m_rc.borrow().active_chat_key.is_empty();
                    if has_chat {
                        c.send(AppCommand::SendFile {
                            path: path.clone(),
                            comment: None,
                        });
                    } else {
                        bridge::show_transient_toast(
                            weak.clone(),
                            "Выберите чат, чтобы отправить перетащенный файл".to_string(),
                            false,
                        );
                    }
                    return slint::winit_030::EventResult::PreventDefault;
                }
                winit::event::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                    let sf = *scale_factor as f32;
                    if let Some(u) = weak.upgrade() {
                        let dark = u.global::<Theme>().get_dark_mode();
                        platform::update_smoothed_chat_bg(&u, dark, sf);
                    }
                }
                winit::event::WindowEvent::RedrawRequested => {
                    if let Ok(mut s) = stats_ev.lock() {
                        s.on_redraw_begin();
                    }
                }
                _ => {}
            }
            slint::winit_030::EventResult::Propagate
        });
    }

    // Repeating 1.5s timer for Auth QR TTL countdown & automatic expiry refresh
    let qr_refresh_timer = Timer::default();
    {
        let weak = ui.as_weak();
        let m_rc = models.clone();
        let ctrl = controller.clone();
        qr_refresh_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(1500),
            move || {
                let Some(w) = weak.upgrade() else {
                    return;
                };
                if w.get_screen() != 1 || !w.get_qr_dialog_open() || w.get_qr_is_download_mode() {
                    return;
                }
                let exp_ms = m_rc.borrow().qr_expired_at_ms;
                let Some(exp) = exp_ms else {
                    return;
                };
                let now_ms = chrono::Utc::now().timestamp_millis();
                if now_ms >= exp {
                    if !w.get_qr_loading() {
                        m_rc.borrow_mut().qr_expired_at_ms = None;
                        w.set_qr_loading(true);
                        w.set_qr_ttl_label(SharedString::default());
                        ctrl.send(AppCommand::RequestLoginQr);
                    }
                } else {
                    w.set_qr_ttl_label(SharedString::from(bridge::events::format_qr_ttl_label(
                        Some(exp),
                    )));
                }
            },
        );
    }

    // Repeating 1.5s timer for Windows Idle + Screen Lock Auto-Away detection
    let auto_away_timer = Timer::default();
    {
        let weak = ui.as_weak();
        let s_rc = ui_settings_rc.clone();
        let ctrl = controller.clone();
        let last_auto_away = Rc::new(std::cell::Cell::new(false));
        auto_away_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(1500),
            move || {
                let Some(w) = weak.upgrade() else {
                    return;
                };
                if w.get_screen() != 1 {
                    last_auto_away.set(false);
                    return;
                }
                let (mins, on_lock) = {
                    let s = s_rc.borrow();
                    (s.auto_away_minutes, s.away_on_screen_lock)
                };
                if mins <= 0 && !on_lock {
                    if last_auto_away.replace(false) {
                        ctrl.send(AppCommand::SetAutoAway { away: false });
                    }
                    return;
                }
                let idle_secs = if mins > 0 {
                    platform::system_idle_seconds()
                } else {
                    0
                };
                let locked = if on_lock {
                    platform::is_workstation_locked_or_screensaver()
                } else {
                    false
                };
                let should_away = platform::should_be_auto_away(mins, on_lock, idle_secs, locked);
                if last_auto_away.replace(should_away) != should_away {
                    ctrl.send(AppCommand::SetAutoAway { away: should_away });
                }
            },
        );
    }

    controller.send(AppCommand::Init);

    qa_bench::spawn_scene_driver(args.scene, &controller, &ui);

    // Keep timers alive on the UI thread for active benchmark scenarios
    let bench_timer_slot: Rc<RefCell<Option<Timer>>> = Rc::new(RefCell::new(None));
    qa_bench::spawn_bench_driver(
        args.bench_scenario,
        args.bench_duration,
        args.maximized,
        args.ready_file,
        args.metrics_out,
        active_renderer_label,
        &controller,
        &ui,
        &frame_stats,
        &bench_timer_slot,
    );

    let run_res = if start_hidden {
        info!("Started hidden to system tray (--withOsStarted + start_minimized)");
        controller.send(AppCommand::SetWindowFocused(false));
        slint::run_event_loop_until_quit()
    } else {
        ui.run()
    };
    drop(qr_refresh_timer);
    drop(auto_away_timer);
    controller.shutdown();
    drop(single_instance.take());
    if let Err(e) = run_res {
        if requested_renderer == RequestedRenderer::Gpu {
            warn!(error = %e, "Event loop failed under GPU renderer; relaunching with software fallback");
            if reexec_with_software_fallback() {
                return Ok(());
            }
        }
        return Err(e.into());
    }
    Ok(())
}
