use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_model::{AppCommand, AppController};
use slint::{ComponentHandle, LogicalSize, ModelRc, SharedString, Timer, TimerMode};
use tracing::info;

use crate::cli_backend::{write_metrics_file, write_ready_file, FrameStats};
use crate::{MainWindow, MessageItemData, UI_STATE};

pub(crate) fn spawn_scene_driver(
    scene: Option<String>,
    controller: &Arc<AppController>,
    ui: &MainWindow,
) {
    if let Some(scene) = scene {
        let c = controller.clone();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(900));
            let select_chat = |k: &str| {
                c.send(AppCommand::SelectChat { chat_key: k.to_string() });
            };
            let run_ui = |f: Box<dyn FnOnce(&MainWindow) + Send>| {
                let wk = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = wk.upgrade() { f(&w); }
                });
            };
            match scene.as_str() {
                "layout" | "p2p_rich" => {
                    select_chat("p2p:u-petrova");
                }
                "nav_tooltip" => {
                    select_chat("p2p:u-petrova");
                    run_ui(Box::new(|w| {
                        w.set_nav_forced_tooltip(SharedString::from("Главная (Ctrl+1)"));
                        w.set_nav_forced_tooltip_y(78.0);
                    }));
                }
                "home" => {
                    c.send(AppCommand::LoadHomeTickets {
                        filter: app_model::HomeTicketsFilter::All,
                    });
                    run_ui(Box::new(|w| { w.set_active_section(0); }));
                }
                "home_connecting" => {
                    c.send(AppCommand::LoadHomeTickets {
                        filter: app_model::HomeTicketsFilter::All,
                    });
                    run_ui(Box::new(|w| {
                        w.set_active_section(0);
                        w.set_own_presence_kind(1);
                    }));
                }
                "lines" => {
                    c.send(AppCommand::SetActiveSection(1));
                    run_ui(Box::new(|w| {
                        w.set_active_section(1);
                    }));
                    c.send(AppCommand::SetSearchQuery("нет_такой_линии".to_string()));
                }
                "clients" => {
                    run_ui(Box::new(|w| { w.set_active_section(2); }));
                    select_chat("p2p:u-petrova");
                }
                "client_chat" => {
                    run_ui(Box::new(|w| { w.set_active_section(2); }));
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(450));
                    let m_c = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = m_c.upgrade() {
                            UI_STATE.with(|s| {
                                if let Some((ref m_rc, _)) = *s.borrow() {
                                    let m = m_rc.borrow();
                                    m.messages.push(MessageItemData {
                                        id: SharedString::from("client-tk-1"),
                                        is_date_separator: false,
                                        date_label: SharedString::default(),
                                        is_system: false,
                                        author_name: SharedString::from("Петрова Анна Сергеевна"),
                                        author_color_idx: 0,
                                        author_letter: SharedString::from("П"),
                                        has_author_avatar: false,
                                        author_avatar: slint::Image::default(),
                                        show_author_name: false,
                                        show_avatar: true,
                                        is_outgoing: false,
                                        text: SharedString::default(),
                                        styled_text: slint::StyledText::default(),
                                        time_label: SharedString::from("12:45"),
                                        is_read: true,
                                        is_edited: false,
                                        is_deleted: false,
                                        is_pinned: false,
                                        reply_author: SharedString::default(),
                                        reply_preview: SharedString::default(),
                                        forward_from: SharedString::default(),
                                        has_file: false,
                                        is_image: false,
                                        is_audio: false,
                                        file_name: SharedString::default(),
                                        file_size: SharedString::default(),
                                        audio_duration: SharedString::default(),
                                        is_audio_playing: false,
                                        is_audio_paused: false,
                                        has_preview: false,
                                        preview_image: slint::Image::default(),
                                        preview_width: 0.0,
                                        preview_height: 0.0,
                                        file_downloaded: false,
                                        download_progress: -1,
                                        reactions_summary: ModelRc::default(),
                                        selected: false,
                                        is_ticket_card: true,
                                        ticket_id: SharedString::from("tk-86"),
                                        ticket_number: SharedString::from("№ 86"),
                                        ticket_kind: SharedString::from("Внесение данных"),
                                        ticket_author: SharedString::from("ООО \"Ромашка\" · Петрова А.С."),
                                        ticket_title: SharedString::from("Внесение данных в справочник номенклатуры"),
                                        ticket_deadline: SharedString::from("20.12.2026"),
                                        ticket_overdue: true,
                                        ticket_status: SharedString::from("Выполняется"),
                                        ticket_status_kind: 2,
                                        ticket_executor_letter: SharedString::from("И"),
                                        ticket_executor_color: 2,
                                    });
                                }
                            });
                            w.invoke_scroll_to_bottom();
                            let w_sc = w.as_weak();
                            Timer::single_shot(Duration::from_millis(80), move || {
                                if let Some(win) = w_sc.upgrade() {
                                    win.invoke_scroll_to_bottom();
                                }
                            });
                        }
                    });
                }
                "search_results" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(4);
                        w.set_search_text(SharedString::from("Петрова"));
                        w.invoke_search_changed(SharedString::from("Петрова"));
                    }));
                }
                "search_empty" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(4);
                        w.set_search_text(SharedString::from("несуществующий_запрос"));
                        w.invoke_search_changed(SharedString::from("несуществующий_запрос"));
                    }));
                }
                "plus_menu" => {
                    select_chat("p2p:u-petrova");
                    run_ui(Box::new(|w| { w.set_plus_menu_open(true); }));
                }
                "create_group" => {
                    run_ui(Box::new(|w| { w.set_create_group_open(true); }));
                }
                "contacts_filter" => {
                    select_chat("p2p:u-petrova");
                    run_ui(Box::new(|w| { w.set_contacts_filter_open(true); }));
                }
                "chat_ctx" => {
                    select_chat("p2p:u-petrova");
                    run_ui(Box::new(|w| { w.set_chat_ctx_open(true); }));
                }
                "group" | "rich_text" => {
                    select_chat("conf:conf-work");
                }
                "p2p" | "images" => {
                    select_chat("p2p:u-sidorov");
                }
                "rich_search" | "chat_search" => {
                    select_chat("conf:conf-work");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_chat_search_open(true);
                        w.set_chat_search_text(SharedString::from("жирного"));
                        w.invoke_chat_search_changed(SharedString::from("жирного"));
                    }));
                }
                "context" | "msg_ctx_menu" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_ctx_msg_id(SharedString::from("pet-1"));
                        w.set_ctx_is_outgoing(false);
                        w.set_ctx_is_deleted(false);
                        w.set_ctx_is_pinned(false);
                        w.set_ctx_x(460.0);
                        w.set_ctx_y(160.0);
                        w.set_ctx_open(true);
                    }));
                }
                "selection" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.invoke_enter_selection_mode(SharedString::from("pet-1"));
                        w.invoke_toggle_message_select(SharedString::from("pet-2"));
                    }));
                }
                "reply" => {
                    select_chat("conf:conf-work");
                    std::thread::sleep(Duration::from_millis(350));
                    c.send(AppCommand::StartReply { message_id: "grp-4".to_string() });
                }
                "forward" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| { w.set_forward_picker_open(true); }));
                }
                "emoji" => {
                    select_chat("conf:conf-work");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| { w.set_emoji_open(true); }));
                }
                "mentions" => {
                    select_chat("conf:conf-work");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_composer_text(SharedString::from("Привет, @"));
                        w.set_mentions_open(true);
                    }));
                }
                "side_profile" | "side_panel_p2p" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_side_panel_view(0);
                        w.set_side_panel_open(true);
                    }));
                }
                "side_group" | "side_panel_group" => {
                    select_chat("conf:conf-work");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_side_panel_view(0);
                        w.set_side_panel_open(true);
                    }));
                }
                "side_files" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_side_panel_view(1);
                        w.set_side_panel_open(true);
                    }));
                }
                "side_groups" => {
                    select_chat("p2p:u-petrova");
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_side_panel_view(2);
                        w.set_side_panel_open(true);
                    }));
                }
                "tickets" => {
                    c.send(AppCommand::LoadTickets { search: String::new(), only_open: false });
                    std::thread::sleep(Duration::from_millis(400));
                    c.send(AppCommand::SelectTicket { ticket_id: "tk-86".to_string() });
                    run_ui(Box::new(|w| { w.set_active_section(3); }));
                }
                "ticket_detail" => {
                    c.send(AppCommand::LoadTickets { search: String::new(), only_open: false });
                    std::thread::sleep(Duration::from_millis(400));
                    c.send(AppCommand::SelectTicket { ticket_id: "tk-94".to_string() });
                    run_ui(Box::new(|w| {
                        w.set_active_section(3);
                        w.set_ticket_detail_tab(0);
                        w.set_ticket_detail_open(true);
                    }));
                }
                "ticket_detail_params" => {
                    c.send(AppCommand::LoadTickets { search: String::new(), only_open: false });
                    std::thread::sleep(Duration::from_millis(400));
                    c.send(AppCommand::SelectTicket { ticket_id: "tk-94".to_string() });
                    run_ui(Box::new(|w| {
                        w.set_active_section(3);
                        w.set_ticket_detail_tab(1);
                        w.set_ticket_detail_open(true);
                    }));
                }
                "ticket_detail_files" => {
                    c.send(AppCommand::LoadTickets { search: String::new(), only_open: false });
                    std::thread::sleep(Duration::from_millis(400));
                    c.send(AppCommand::SelectTicket { ticket_id: "tk-94".to_string() });
                    run_ui(Box::new(|w| {
                        w.set_active_section(3);
                        w.set_ticket_detail_tab(2);
                        w.set_ticket_detail_open(true);
                    }));
                }
                "ticket_create" => {
                    c.send(AppCommand::LoadTickets { search: String::new(), only_open: false });
                    std::thread::sleep(Duration::from_millis(350));
                    run_ui(Box::new(|w| {
                        w.set_active_section(3);
                    }));
                    c.send(AppCommand::OpenCreateTicketForm {
                        line_id: None,
                        initiator_id: None,
                        initiator_name: None,
                        description: None,
                    });
                }
                "remote" => {
                    run_ui(Box::new(|w| { w.set_active_section(5); }));
                }
                "remote_light" => {
                    run_ui(Box::new(|w| {
                        w.global::<crate::Theme>().set_dark_mode(false);
                        w.set_active_section(5);
                    }));
                }
                "settings" | "settings_general" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(1);
                    }));
                }
                "settings_profile" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(0);
                    }));
                }
                "settings_voice" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(2);
                    }));
                }
                "settings_notifications" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(3);
                    }));
                }
                "settings_devices" => {
                    c.send(AppCommand::LoadActiveSessions);
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(4);
                    }));
                }
                "settings_storage" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(5);
                        w.invoke_storage_page_opened();
                    }));
                }
                "settings_dropdown_general" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(1);
                    }));
                    std::thread::sleep(Duration::from_millis(250));
                    run_ui(Box::new(|w| {
                        w.invoke_scroll_settings_to(-320.0);
                    }));
                    std::thread::sleep(Duration::from_millis(200));
                    run_ui(Box::new(|w| {
                        w.invoke_open_settings_dropdown(3);
                    }));
                }
                "settings_dropdown_storage" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(5);
                        w.invoke_storage_page_opened();
                    }));
                    std::thread::sleep(Duration::from_millis(250));
                    run_ui(Box::new(|w| {
                        w.invoke_open_settings_dropdown(5);
                    }));
                }
                "settings_remote" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(6);
                    }));
                }
                "check_hosts" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(1);
                        w.invoke_open_check_hosts();
                    }));
                }
                "qr_code" => {
                    c.send(AppCommand::LoadActiveSessions);
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(4);
                        w.invoke_open_auth_qr_dialog();
                    }));
                }
                "qr_download" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(4);
                        w.invoke_open_download_qr_dialog();
                    }));
                }
                "status_menu" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(0);
                        w.set_status_menu_open(true);
                    }));
                }
                "ext_status" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(0);
                        w.set_ext_status_dialog_open(true);
                    }));
                }
                "logout_dialog" => {
                    run_ui(Box::new(|w| {
                        w.set_active_section(6);
                        w.set_settings_page(0);
                        w.set_logout_dialog_open(true);
                    }));
                }
                "login" => {
                    run_ui(Box::new(|w| { w.set_screen(0); }));
                }
                "login_original" => {
                    run_ui(Box::new(|w| {
                        w.set_screen(0);
                        w.set_login_original_user(SharedString::from("ivanov@example.com"));
                        w.set_login_original_running(true);
                    }));
                }
                "login_error" => {
                    run_ui(Box::new(|w| {
                        w.set_screen(0);
                        w.set_login_user(SharedString::from("user@example.com"));
                        w.set_login_password(SharedString::from("invalid"));
                        w.set_login_error(SharedString::from("Логин или пароль введен неверно"));
                    }));
                }
                "lightbox" => {
                    select_chat("p2p:u-sidorov");
                    std::thread::sleep(Duration::from_millis(450));
                    c.send(AppCommand::RequestFullImage { message_id: "sid-1".to_string() });
                }
                _ => {}
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_bench_driver(
    bench_scenario: Option<String>,
    bench_duration: u64,
    maximized: bool,
    ready_file: Option<PathBuf>,
    metrics_out: Option<PathBuf>,
    active_renderer_label: &'static str,
    controller: &Arc<AppController>,
    ui: &MainWindow,
    frame_stats: &Arc<Mutex<FrameStats>>,
    bench_timer_slot: &Rc<RefCell<Option<Timer>>>,
) {
    if let Some(scenario) = bench_scenario {
        let c = controller.clone();
        let weak = ui.as_weak();
        let stats_b = frame_stats.clone();
        let bench_dur = bench_duration;
        let renderer_lbl = active_renderer_label;
        let timer_slot_holder = bench_timer_slot.clone();

        // Leak a thread-local copy only via Rc on UI thread through invoke_from_event_loop
        thread_local! {
            static BENCH_TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
        }
        let _ = timer_slot_holder;

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200));
            match scenario.as_str() {
                "after_10_chats" => {
                    let keys = [
                        "p2p:u-petrova",
                        "p2p:u-sidorov",
                        "p2p:u-smirnov",
                        "p2p:u-kozlova",
                        "p2p:u-volkov",
                        "p2p:u-morozov",
                        "p2p:u-novikova",
                        "conf:conf-work",
                        "conf:conf-auto",
                        "conf:conf-support",
                    ];
                    for k in keys {
                        c.send(AppCommand::SelectChat {
                            chat_key: k.to_string(),
                        });
                        std::thread::sleep(Duration::from_millis(450));
                    }
                    write_ready_file(&ready_file);
                }
                "scroll_history" => {
                    c.send(AppCommand::SelectChat {
                        chat_key: "p2p:u-smirnov".to_string(),
                    });
                    std::thread::sleep(Duration::from_millis(600));
                    for _ in 0..22 {
                        c.send(AppCommand::LoadOlderMessages {
                            chat_key: "p2p:u-smirnov".to_string(),
                        });
                        std::thread::sleep(Duration::from_millis(180));
                    }
                    write_ready_file(&ready_file);
                }
                "idle" => {
                    c.send(AppCommand::SelectChat {
                        chat_key: "conf:conf-work".to_string(),
                    });
                    std::thread::sleep(Duration::from_millis(800));
                    if let Ok(mut s) = stats_b.lock() {
                        s.start();
                    }
                    write_ready_file(&ready_file);
                    std::thread::sleep(Duration::from_secs(bench_dur));
                    let json = stats_b
                        .lock()
                        .map(|mut s| s.finish_json(renderer_lbl, "idle"))
                        .unwrap_or_default();
                    info!(metrics = %json, "Benchmark finished");
                    write_metrics_file(&metrics_out, &json);
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }
                "scroll_active" => {
                    c.send(AppCommand::SelectChat {
                        chat_key: "p2p:u-smirnov".to_string(),
                    });
                    std::thread::sleep(Duration::from_millis(700));
                    for _ in 0..24 {
                        c.send(AppCommand::LoadOlderMessages {
                            chat_key: "p2p:u-smirnov".to_string(),
                        });
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    std::thread::sleep(Duration::from_millis(600));
                    if let Ok(mut s) = stats_b.lock() {
                        s.start();
                    }
                    write_ready_file(&ready_file);
                    let weak_sc = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        let dir = Rc::new(RefCell::new(-1.0f32));
                        let timer = Timer::default();
                        timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                            let Some(w) = weak_sc.upgrade() else {
                                return;
                            };
                            let min_y = w.invoke_scroll_min_y();
                            let cur = w.invoke_scroll_y();
                            let mut d = dir.borrow_mut();
                            let next = cur + (*d * 96.0);
                            if next <= min_y {
                                *d = 1.0;
                                w.invoke_set_scroll_y(min_y);
                            } else if next >= 0.0 {
                                *d = -1.0;
                                w.invoke_set_scroll_y(0.0);
                            } else {
                                w.invoke_set_scroll_y(next);
                            }
                        });
                        BENCH_TIMER.with(|t| {
                            *t.borrow_mut() = Some(timer);
                        });
                    });
                    std::thread::sleep(Duration::from_secs(bench_dur));
                    let json = stats_b
                        .lock()
                        .map(|mut s| s.finish_json(renderer_lbl, "scroll_active"))
                        .unwrap_or_default();
                    info!(metrics = %json, "Benchmark finished");
                    write_metrics_file(&metrics_out, &json);
                    let _ = slint::invoke_from_event_loop(|| {
                        BENCH_TIMER.with(|t| {
                            t.borrow_mut().take();
                        });
                        let _ = slint::quit_event_loop();
                    });
                }
                "resize_active" => {
                    c.send(AppCommand::SelectChat {
                        chat_key: "conf:conf-work".to_string(),
                    });
                    std::thread::sleep(Duration::from_millis(800));
                    if let Ok(mut s) = stats_b.lock() {
                        s.start();
                    }
                    write_ready_file(&ready_file);
                    let is_max = maximized;
                    let weak_rz = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        let step = Rc::new(RefCell::new(0u32));
                        let (max_w, max_h) = if is_max {
                            (1680.0f32, 1000.0f32)
                        } else {
                            (1280.0f32, 800.0f32)
                        };
                        let timer = Timer::default();
                        timer.start(TimerMode::Repeated, Duration::from_millis(33), move || {
                            let Some(w) = weak_rz.upgrade() else {
                                return;
                            };
                            let mut st = step.borrow_mut();
                            let phase = (*st as f32 * 0.08).sin() * 0.5 + 0.5;
                            *st = st.wrapping_add(1);
                            let nw = 1000.0 + phase * (max_w - 1000.0);
                            let nh = 700.0 + phase * (max_h - 700.0);
                            w.window().set_size(LogicalSize::new(nw, nh));
                        });
                        BENCH_TIMER.with(|t| {
                            *t.borrow_mut() = Some(timer);
                        });
                    });
                    std::thread::sleep(Duration::from_secs(bench_dur));
                    let json = stats_b
                        .lock()
                        .map(|mut s| s.finish_json(renderer_lbl, "resize_active"))
                        .unwrap_or_default();
                    info!(metrics = %json, "Benchmark finished");
                    write_metrics_file(&metrics_out, &json);
                    let _ = slint::invoke_from_event_loop(|| {
                        BENCH_TIMER.with(|t| {
                            t.borrow_mut().take();
                        });
                        let _ = slint::quit_event_loop();
                    });
                }
                "incoming_stream" => {
                    c.send(AppCommand::SelectChat {
                        chat_key: "conf:conf-work".to_string(),
                    });
                    std::thread::sleep(Duration::from_millis(800));
                    if let Ok(mut s) = stats_b.lock() {
                        s.start();
                    }
                    write_ready_file(&ready_file);
                    let ticks = bench_dur * 2;
                    for i in 0..ticks {
                        c.send(AppCommand::InjectDemoIncoming {
                            chat_key: "conf:conf-work".to_string(),
                            text: format!(
                                "Входящее сообщение потока #{i}: проверка **обновления** ленты и списка чатов https://slint.dev/docs 👍"
                            ),
                        });
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    let json = stats_b
                        .lock()
                        .map(|mut s| s.finish_json(renderer_lbl, "incoming_stream"))
                        .unwrap_or_default();
                    info!(metrics = %json, "Benchmark finished");
                    write_metrics_file(&metrics_out, &json);
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }
                _ => {}
            }
        });
    }
}
