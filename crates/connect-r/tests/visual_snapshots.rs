//! Headless Slint software-renderer snapshot & geometry regression tests.
//!
//! Run normally:       `cargo test -p connect-r --test visual_snapshots`
//! Regenerate PNGs:    `UPDATE_SNAPSHOTS=1 cargo test -p connect-r --test visual_snapshots`

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use connect_r::{
    rich_text, ChatItemData, MainWindow, MessageItemData, TestBubbleWindow, TestChatListWindow,
    TestComposerWindow, TestFeedWindow, Theme, TicketFileData, TicketItemData, TicketMessageData,
    TicketOptionData,
};
use image::{ImageBuffer, Rgba};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, LogicalSize, ModelRc, PhysicalSize, SharedString, VecModel};

thread_local! {
    static LAST_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct HeadlessPlatform;

impl Platform for HeadlessPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        LAST_WINDOW.with(|slot| {
            *slot.borrow_mut() = Some(win.clone());
        });
        Ok(win)
    }

    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::from_millis(0)
    }
}

fn ensure_platform() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        slint::platform::set_platform(Box::new(HeadlessPlatform))
            .expect("set headless Slint platform");
    });
}

fn take_last_window() -> Rc<MinimalSoftwareWindow> {
    LAST_WINDOW
        .with(|slot| slot.borrow_mut().take())
        .expect("HeadlessPlatform must have created a MinimalSoftwareWindow")
}

fn render_window(win: &Rc<MinimalSoftwareWindow>, width: u32, height: u32) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    win.set_size(LogicalSize::new(width as f32, height as f32));
    // Set scale factor = 1.0 (physical pixels == logical pixels for exact geometry checks)
    win.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: 1.0,
    });
    win.set_size(PhysicalSize::new(width, height));
    win.request_redraw();

    let mut buffer = vec![PremultipliedRgbaColor::default(); (width * height) as usize];
    let mut rendered = false;
    win.draw_if_needed(|renderer| {
        renderer.render(&mut buffer, width as usize);
        rendered = true;
    });
    assert!(rendered, "MinimalSoftwareWindow did not render a frame");

    let mut img = ImageBuffer::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let p = buffer[(y * width + x) as usize];
            img.put_pixel(x, y, Rgba([p.red, p.green, p.blue, p.alpha]));
        }
    }
    img
}

fn color_close(p: &Rgba<u8>, target: [u8; 3], tol: u8) -> bool {
    p[0].abs_diff(target[0]) <= tol
        && p[1].abs_diff(target[1]) <= tol
        && p[2].abs_diff(target[2]) <= tol
}

/// Bounding box (min_x, min_y, max_x, max_y) of pixels matching `target` within `tol`.
fn bbox_of_color(
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    target: [u8; 3],
    tol: u8,
    y_range: std::ops::Range<u32>,
) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;
    for y in y_range.start.min(img.height())..y_range.end.min(img.height()) {
        for x in 0..img.width() {
            if color_close(img.get_pixel(x, y), target, tol) {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }
    found.then_some((min_x, min_y, max_x, max_y))
}

fn snapshots_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn failures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cargo-target/snapshot-failures")
}

fn check_or_update_snapshot(name: &str, actual: &ImageBuffer<Rgba<u8>, Vec<u8>>, errors: &mut Vec<String>) {
    let dir = snapshots_dir();
    let path = dir.join(format!("{name}.png"));
    let update = std::env::var("UPDATE_SNAPSHOTS").map(|v| v == "1").unwrap_or(false);
    if update {
        std::fs::create_dir_all(&dir).expect("create snapshots dir");
        actual.save(&path).expect("save snapshot png");
        return;
    }
    if !path.exists() {
        errors.push(format!("{name}: missing snapshot {}", path.display()));
        return;
    }
    let expected = image::open(&path)
        .expect("read snapshot png")
        .to_rgba8();
    if expected.dimensions() != actual.dimensions() {
        errors.push(format!(
            "{name}: dimensions mismatch expected {:?} vs actual {:?}",
            expected.dimensions(),
            actual.dimensions()
        ));
        return;
    }
    let total = (expected.width() * expected.height()) as f64;
    let mut mismatched = 0u64;
    let mut diff = ImageBuffer::new(actual.width(), actual.height());
    for y in 0..actual.height() {
        for x in 0..actual.width() {
            let e = expected.get_pixel(x, y);
            let a = actual.get_pixel(x, y);
            let ok = e[0].abs_diff(a[0]) <= 4
                && e[1].abs_diff(a[1]) <= 4
                && e[2].abs_diff(a[2]) <= 4;
            if ok {
                diff.put_pixel(x, y, Rgba([a[0] / 3, a[1] / 3, a[2] / 3, 255]));
            } else {
                mismatched += 1;
                diff.put_pixel(x, y, Rgba([255, 0, 80, 255]));
            }
        }
    }
    let match_ratio = 1.0 - (mismatched as f64 / total);
    if match_ratio < 0.995 {
        let fdir = failures_dir();
        let _ = std::fs::create_dir_all(&fdir);
        let _ = actual.save(fdir.join(format!("{name}__actual.png")));
        let _ = diff.save(fdir.join(format!("{name}__diff.png")));
        errors.push(format!(
            "{name}: pixel match {:.3}% < 99.5% ({mismatched} diff pixels)",
            match_ratio * 100.0
        ));
    }
}

fn make_msg(id: &str, text: &str, is_outgoing: bool, show_avatar: bool, time: &str) -> MessageItemData {
    let styled = rich_text::to_styled_text(text, "");
    MessageItemData {
        id: SharedString::from(id),
        is_date_separator: false,
        date_label: SharedString::default(),
        is_system: false,
        author_name: SharedString::from(if is_outgoing { "Иванов Иван Иванович" } else { "Петрова Анна Сергеевна" }),
        author_color_idx: if is_outgoing { 2 } else { 0 },
        author_letter: SharedString::from(if is_outgoing { "И" } else { "П" }),
        has_author_avatar: false,
        author_avatar: slint::Image::default(),
        show_author_name: false,
        show_avatar,
        is_outgoing,
        text: SharedString::from(text),
        styled_text: styled,
        time_label: SharedString::from(time),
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
        is_ticket_card: false,
        ticket_id: SharedString::default(),
        ticket_number: SharedString::default(),
        ticket_kind: SharedString::default(),
        ticket_author: SharedString::default(),
        ticket_title: SharedString::default(),
        ticket_deadline: SharedString::default(),
        ticket_overdue: false,
        ticket_status: SharedString::default(),
        ticket_status_kind: 0,
        ticket_executor_letter: SharedString::default(),
        ticket_executor_color: 0,
    }
}

fn demo_chats() -> Vec<ChatItemData> {
    vec![
        ChatItemData {
            chat_key: SharedString::from("p2p:1"),
            title: SharedString::from("Петрова Анна Сергеевна"),
            subtitle: SharedString::from("Руководитель проектов"),
            avatar_letter: SharedString::from("П"),
            avatar_color_idx: 5,
            has_avatar: false,
            avatar: slint::Image::default(),
            is_group: false,
            is_mobile: false,
            has_birthday: false,
            presence_kind: 7,
            show_presence: true,
            last_prefix: SharedString::from("Вы:"),
            last_prefix_own: true,
            last_preview: SharedString::from("Привет! Отправил отчёт по проекту."),
            last_time: SharedString::from("17:41"),
            last_is_outgoing: true,
            last_is_read: true,
            unread_count: 0,
            is_pinned: false,
            is_selected: true,
            section_header: SharedString::default(),
        },
        ChatItemData {
            chat_key: SharedString::from("p2p:2"),
            title: SharedString::from("Сидоров Алексей Викторович"),
            subtitle: SharedString::from("Специалист ИТС"),
            avatar_letter: SharedString::from("С"),
            avatar_color_idx: 6,
            has_avatar: false,
            avatar: slint::Image::default(),
            is_group: false,
            is_mobile: true,
            has_birthday: false,
            presence_kind: 0,
            show_presence: true,
            last_prefix: SharedString::default(),
            last_prefix_own: false,
            last_preview: SharedString::from("client-update.exe"),
            last_time: SharedString::from("14:10"),
            last_is_outgoing: false,
            last_is_read: true,
            unread_count: 2,
            is_pinned: false,
            is_selected: false,
            section_header: SharedString::default(),
        },
    ]
}

#[test]
fn headless_snapshots_and_geometry() {
    ensure_platform();
    let mut errors: Vec<String> = Vec::new();
    let update = std::env::var("UPDATE_SNAPSHOTS").map(|v| v == "1").unwrap_or(false);

    // Theme colors for pixel bounding-box checks (exact TOKENS.md Dark palette)
    let bubble_out_dark = [0x39, 0x53, 0xA7];
    let bubble_in_dark = [0x3E, 0x42, 0x60];
    let search_input_bg_dark = [0x15, 0x19, 0x25];

    // 1. Short MessageBubble ("Привет")
    {
        let w = TestBubbleWindow::new().expect("create TestBubbleWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_max_bubble_width(480.0);
        w.set_msg(make_msg("s1", "Привет", true, true, "12:00"));
        let img = render_window(&win, 640, 140);
        match bbox_of_color(&img, bubble_out_dark, 6, 0..140) {
            Some((x0, y0, x1, y1)) => {
                let bw = x1 - x0 + 1;
                let bh = y1 - y0 + 1;
                if !(60..560).contains(&bw) {
                    errors.push(format!("bubble_short_dark: width {bw}px out of expected range [60, 560)"));
                }
                if bh >= 100 {
                    errors.push(format!("bubble_short_dark: height {bh}px >= 100px (unexpected vertical wrap/collapse)"));
                }
            }
            None => errors.push("bubble_short_dark: outgoing bubble color #3953A7 not found in render".into()),
        }
        check_or_update_snapshot("bubble_short_dark", &img, &mut errors);
    }

    // 2. Long multiline MessageBubble (max-bubble-width = 480px)
    {
        let w = TestBubbleWindow::new().expect("create TestBubbleWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_max_bubble_width(480.0);
        let long_text = "Здравствуйте! Проверяю автоматическую раскладку длинного многострочного сообщения в ленте чата: ширина пузыря должна составлять не менее половины лимита 480 пикселей, а текст должен переноситься аккуратно без схлопывания в один столбец.";
        w.set_msg(make_msg("l1", long_text, true, true, "12:05"));
        let img = render_window(&win, 640, 280);
        match bbox_of_color(&img, bubble_out_dark, 6, 0..280) {
            Some((x0, y0, x1, y1)) => {
                let bw = x1 - x0 + 1;
                let bh = y1 - y0 + 1;
                if bw < 240 {
                    errors.push(format!("bubble_long_dark: width {bw}px < 240px (50% of 480px limit)"));
                }
                if bh > 220 {
                    errors.push(format!("bubble_long_dark: height {bh}px > 220px (vertical collapse suspected)"));
                }
            }
            None => errors.push("bubble_long_dark: outgoing bubble color #3953A7 not found in render".into()),
        }
        check_or_update_snapshot("bubble_long_dark", &img, &mut errors);
    }

    // 3. Stacked feed (incoming + outgoing, verifying zero vertical overlap)
    {
        let w = TestFeedWindow::new().expect("create TestFeedWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_max_bubble_width(480.0);
        let msgs = Rc::new(VecModel::from(vec![
            make_msg("f1", "Короткое входящее сообщение для проверки высоты.", false, true, "12:10"),
            make_msg("f2", "Ответное сообщение сразу под первым, без наложения по вертикали.", true, true, "12:11"),
        ]));
        w.set_messages(ModelRc::from(msgs));
        let img = render_window(&win, 640, 260);
        let b1 = bbox_of_color(&img, bubble_in_dark, 6, 0..260);
        let b2 = bbox_of_color(&img, bubble_out_dark, 6, 0..260);
        match (b1, b2) {
            (Some((_, _, _, b1_max_y)), Some((_, b2_min_y, _, _))) => {
                if b2_min_y <= b1_max_y {
                    errors.push(format!(
                        "bubble_feed_dark: bubbles overlap vertically (first bottom {b1_max_y} >= second top {b2_min_y})"
                    ));
                }
            }
            _ => errors.push(format!("bubble_feed_dark: missing bubble bboxes (in={b1:?}, out={b2:?})")),
        }
        check_or_update_snapshot("bubble_feed_dark", &img, &mut errors);
    }

    // 4. ChatListPanel (search bar stretch >= 60% of 320px header width)
    {
        let w = TestChatListWindow::new().expect("create TestChatListWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_list_mode(4);
        w.set_chats(ModelRc::from(Rc::new(VecModel::from(demo_chats()))));
        let img = render_window(&win, 320, 480);
        match bbox_of_color(&img, search_input_bg_dark, 5, 10..50) {
            Some((x0, _y0, x1, _y1)) => {
                let sw = x1 - x0 + 1;
                if sw < 192 {
                    errors.push(format!(
                        "chat_list_dark: search input width {sw}px < 192px (60% of 320px header)"
                    ));
                }
            }
            None => errors.push("chat_list_dark: search input #151925 not found in header band".into()),
        }
        check_or_update_snapshot("chat_list_dark", &img, &mut errors);
    }

    // 5. Composer
    {
        let w = TestComposerWindow::new().expect("create TestComposerWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        let img = render_window(&win, 640, 96);
        check_or_update_snapshot("composer_dark", &img, &mut errors);
    }

    // 6. MainWindow (1280x800 Dark & Light)
    for (name, dark) in [("main_window_dark", true), ("main_window_light", false)] {
        let w = MainWindow::new().expect("create MainWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(dark);
        w.global::<Theme>().set_light_scheme(1); // Green
        w.set_screen(1);
        w.set_active_section(4);
        w.set_active_chat_key(SharedString::from("p2p:1"));
        w.set_chat_title(SharedString::from("Петрова Анна Сергеевна"));
        w.set_chat_subtitle(SharedString::from("Руководитель проектов • в сети"));
        w.set_chat_avatar_letter(SharedString::from("П"));
        w.set_chat_avatar_color_idx(5);
        w.set_chat_presence_kind(7);
        w.set_chats(ModelRc::from(Rc::new(VecModel::from(demo_chats()))));
        w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![
            make_msg("m1", "Привет", false, true, "17:07"),
            make_msg("m2", "Привет! Проверяю отображение главного окна в headless software-тесте.", true, true, "17:08"),
        ]))));
        let img = render_window(&win, 1280, 800);
        check_or_update_snapshot(name, &img, &mut errors);
    }

    // 7. System pill + full embedded ticket card + minimal ticket card + file bubble (Dark & Light)
    for (name, dark) in [
        ("ticket_card_and_system_pills_dark", true),
        ("ticket_card_and_system_pills_light", false),
    ] {
        let w = TestFeedWindow::new().expect("create TestFeedWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(dark);
        w.global::<Theme>().set_light_scheme(1); // Green
        w.set_max_bubble_width(480.0);

        let mut sys_msg = make_msg("sys1", "Назначен специалист Петрова Анна Сергеевна", false, false, "");
        sys_msg.is_system = true;

        let mut tk_full = make_msg("tk1", "", false, true, "11:20");
        tk_full.is_ticket_card = true;
        tk_full.ticket_id = SharedString::from("t-86");
        tk_full.ticket_number = SharedString::from("№ 86");
        tk_full.ticket_kind = SharedString::from("Внесение данных");
        tk_full.ticket_author = SharedString::from("Сидоров А.В.");
        tk_full.ticket_title = SharedString::from("Обновление справочника контрагентов");
        tk_full.ticket_deadline = SharedString::from("25.12.2026");
        tk_full.ticket_status = SharedString::from("Выполняется");
        tk_full.ticket_status_kind = 1;
        tk_full.ticket_executor_letter = SharedString::from("П");
        tk_full.ticket_executor_color = 5;

        let mut tk_min = make_msg("tk2", "", false, true, "11:22");
        tk_min.is_ticket_card = true;
        tk_min.ticket_id = SharedString::from("t-87");
        tk_min.ticket_number = SharedString::from("№ 87");
        tk_min.ticket_kind = SharedString::from("Консультация");
        tk_min.ticket_status = SharedString::from("Новая");
        tk_min.ticket_status_kind = 0;

        let mut file_msg = make_msg("file1", "", false, true, "11:25");
        file_msg.has_file = true;
        file_msg.file_name = SharedString::from("Отчет_декабрь.xlsx");
        file_msg.file_size = SharedString::from("148 КБ");

        w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![
            sys_msg, tk_full, tk_min, file_msg,
        ]))));
        let img = render_window(&win, 640, 520);
        check_or_update_snapshot(name, &img, &mut errors);
    }

    // 8. Media bubbles: landscape + portrait images (aspect-ratio preserved) + file card
    {
        let w = TestFeedWindow::new().expect("create TestFeedWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_max_bubble_width(480.0);

        let make_img = |rw: u32, rh: u32, c1: [u8; 3], c2: [u8; 3]| -> slint::Image {
            let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(rw, rh);
            let slice = buf.make_mut_slice();
            for y in 0..rh {
                for x in 0..rw {
                    let stripe = ((x / 20) + (y / 20)) % 2 == 0;
                    let c = if stripe { c1 } else { c2 };
                    slice[(y * rw + x) as usize] = slint::Rgba8Pixel { r: c[0], g: c[1], b: c[2], a: 255 };
                }
            }
            slint::Image::from_rgba8(buf)
        };

        let mut img_land = make_msg("im1", "Горизонтальный скриншот", false, false, "14:01");
        img_land.is_image = true;
        img_land.has_preview = true;
        img_land.preview_image = make_img(320, 160, [48, 92, 168], [86, 174, 84]);
        img_land.preview_width = 320.0;
        img_land.preview_height = 160.0;

        let mut img_port = make_msg("im2", "", true, true, "14:02");
        img_port.is_image = true;
        img_port.has_preview = true;
        img_port.preview_image = make_img(120, 220, [168, 92, 48], [67, 167, 239]);
        img_port.preview_width = 120.0;
        img_port.preview_height = 220.0;

        w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![
            img_land, img_port,
        ]))));
        let img = render_window(&win, 640, 520);
        check_or_update_snapshot("media_bubbles_dark", &img, &mut errors);
    }

    if !update && !errors.is_empty() {
        panic!("Visual snapshot / geometry regression(s):\n- {}", errors.join("\n- "));
    }

    if std::env::var("RENDER_PARITY").map(|v| v == "1").unwrap_or(false) {
        let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/parity");
        let _ = std::fs::create_dir_all(&out_dir);
        let make_checker = |rw: u32, rh: u32, c1: [u8; 3], c2: [u8; 3]| -> slint::Image {
            let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(rw, rh);
            let slice = buf.make_mut_slice();
            for y in 0..rh {
                for x in 0..rw {
                    let stripe = ((x / 20) + (y / 20)) % 2 == 0;
                    let c = if stripe { c1 } else { c2 };
                    slice[(y * rw + x) as usize] = slint::Rgba8Pixel { r: c[0], g: c[1], b: c[2], a: 255 };
                }
            }
            slint::Image::from_rgba8(buf)
        };
        let demo_tickets = vec![
            TicketItemData {
                id: SharedString::from("tk-86"),
                number: SharedString::from("№86"),
                title: SharedString::from("Внесение данных в справочник номенклатуры"),
                kind_label: SharedString::from("Внесение данных"),
                client_name: SharedString::from("ООО \"Ромашка\""),
                client_company: SharedString::default(),
                client_letter: SharedString::from("Р"),
                client_color_idx: 2,
                executor_name: SharedString::from("Иванов Иван"),
                executor_company: SharedString::default(),
                executor_letter: SharedString::from("И"),
                executor_color_idx: 5,
                status_label: SharedString::from("Выполняется"),
                status_color_kind: 2,
                priority_label: SharedString::from("Высокий"),
                priority_kind: 2,
                created_label: SharedString::from("15.12.2026"),
                deadline_label: SharedString::from("20.12.2026 18:00"),
                deadline_date: SharedString::from("20.12.2026"),
                deadline_time: SharedString::from("18:00"),
                deadline_overdue: true,
                updated_label: SharedString::from("26.12"),
                unread_count: 1,
                is_watched: true,
                is_selected: true,
            },
            TicketItemData {
                id: SharedString::from("tk-94"),
                number: SharedString::from("№94"),
                title: SharedString::from("Настройка обмена с порталом"),
                kind_label: SharedString::from("Настройка"),
                client_name: SharedString::from("ООО \"Вектор\""),
                client_company: SharedString::default(),
                client_letter: SharedString::from("В"),
                client_color_idx: 1,
                executor_name: SharedString::from("Петрова Анна"),
                executor_company: SharedString::default(),
                executor_letter: SharedString::from("П"),
                executor_color_idx: 0,
                status_label: SharedString::from("Завершена"),
                status_color_kind: 4,
                priority_label: SharedString::from("Низкий"),
                priority_kind: 0,
                created_label: SharedString::from("16.12.2026"),
                deadline_label: SharedString::from("22.12.2026 12:00"),
                deadline_date: SharedString::from("22.12.2026"),
                deadline_time: SharedString::from("12:00"),
                deadline_overdue: false,
                updated_label: SharedString::from("21.12"),
                unread_count: 0,
                is_watched: false,
                is_selected: false,
            },
        ];

        for (theme, dark) in [("dark", true), ("light", false)] {
            // 14_images
            let w = MainWindow::new().expect("MainWindow images");
            let win = take_last_window();
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_screen(1);
            w.set_active_section(4);
            w.set_active_chat_key(SharedString::from("p2p:2"));
            w.set_chat_title(SharedString::from("Сидоров Алексей Викторович"));
            w.set_chat_subtitle(SharedString::from("Специалист ИТС • в сети"));
            w.set_chat_avatar_letter(SharedString::from("С"));
            w.set_chat_avatar_color_idx(6);
            w.set_chat_presence_kind(7);
            w.set_chats(ModelRc::from(Rc::new(VecModel::from(demo_chats()))));
            let mut im1 = make_msg("im1", "Вот скриншот проблемы на тестовом стенде.", false, true, "12:10");
            im1.is_image = true;
            im1.has_preview = true;
            im1.preview_image = make_checker(320, 160, [29, 57, 108], [67, 167, 239]);
            im1.preview_width = 320.0;
            im1.preview_height = 160.0;
            let mut im2 = make_msg("im2", "", true, true, "12:18");
            im2.is_image = true;
            im2.has_preview = true;
            im2.preview_image = make_checker(146, 240, [48, 86, 62], [239, 181, 95]);
            im2.preview_width = 146.0;
            im2.preview_height = 240.0;
            let mut aud = make_msg("aud1", "", false, true, "12:20");
            aud.is_audio = true;
            aud.audio_duration = SharedString::from("0:27");
            aud.is_audio_playing = true;
            w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![im1, im2, aud]))));
            let img = render_window(&win, 1280, 800);
            img.save(out_dir.join(format!("14_images__{theme}__slint.png"))).unwrap();

            // 20_tickets
            let w = MainWindow::new().expect("MainWindow tickets");
            let win = take_last_window();
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_screen(1);
            w.set_active_section(3);
            w.set_tickets(ModelRc::from(Rc::new(VecModel::from(demo_tickets.clone()))));
            let img = render_window(&win, 1280, 800);
            img.save(out_dir.join(format!("20_tickets__{theme}__slint.png"))).unwrap();

            // 21_ticket_detail
            let w = MainWindow::new().expect("MainWindow ticket detail");
            let win = take_last_window();
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_screen(1);
            w.set_active_section(3);
            w.set_tickets(ModelRc::from(Rc::new(VecModel::from(demo_tickets.clone()))));
            w.set_ticket_statuses(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketOptionData { id: "st-new".into(), label: "Новая".into() },
                TicketOptionData { id: "st-work".into(), label: "Выполняется".into() },
            ]))));
            w.set_ticket_executors(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketOptionData { id: "me-1".into(), label: "Иванов Иван".into() },
            ]))));
            w.set_ticket_files(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketFileData { id: "tf-1".into(), name: "Перечень_номенклатуры.xlsx".into(), size_label: "47,1 КБ".into() },
            ]))));
            w.set_ticket_number(SharedString::from("№86"));
            w.set_ticket_title(SharedString::from("Внесение данных в справочник номенклатуры"));
            w.set_ticket_description(SharedString::from("Требуется загрузить обновлённый перечень позиций из таблицы заказчика и проверить реквизиты."));
            w.set_ticket_result(SharedString::from(""));
            w.set_ticket_status(SharedString::from("Выполняется"));
            w.set_ticket_status_kind(2);
            w.set_ticket_priority(SharedString::from("Высокий"));
            w.set_ticket_client(SharedString::from("ООО \"Ромашка\""));
            w.set_ticket_line(SharedString::from("Линия поддержки ИТС"));
            w.set_ticket_author(SharedString::from("Петрова Анна Сергеевна"));
            w.set_ticket_executor(SharedString::from("Иванов Иван"));
            w.set_ticket_channel(SharedString::from("Чат"));
            w.set_ticket_type(SharedString::from("Ошибка"));
            w.set_ticket_kind(SharedString::from("Внесение данных"));
            w.set_ticket_duration_hhmm(SharedString::from("01:30"));
            w.set_ticket_deadline(SharedString::from("2026-12-20T18:00:00Z"));
            w.set_ticket_is_subscribed(true);
            w.set_ticket_subscription_label(SharedString::from("Отслеживаю все"));
            w.set_ticket_messages(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketMessageData {
                    id: "d-1".into(),
                    message_id: "".into(),
                    is_date_separator: true,
                    date_label: "16 декабря 2026".into(),
                    author_name: "".into(),
                    author_letter: "".into(),
                    author_color_idx: 0,
                    text: "".into(),
                    time_label: "".into(),
                    is_system: false,
                    is_outgoing: false,
                    is_edited: false,
                    is_deleted: false,
                    can_edit: false,
                },
                TicketMessageData {
                    id: "tm-1".into(),
                    message_id: "tm-1".into(),
                    is_date_separator: false,
                    date_label: "".into(),
                    author_name: "Смирнов Дмитрий".into(),
                    author_letter: "С".into(),
                    author_color_idx: 2,
                    text: "Добрый день! Прикладываем перечень позиций для загрузки.".into(),
                    time_label: "09:05".into(),
                    is_system: false,
                    is_outgoing: false,
                    is_edited: false,
                    is_deleted: false,
                    can_edit: false,
                },
                TicketMessageData {
                    id: "st-1".into(),
                    message_id: "".into(),
                    is_date_separator: false,
                    date_label: "".into(),
                    author_name: "".into(),
                    author_letter: "".into(),
                    author_color_idx: 0,
                    text: "Статус заявки «Новая» изменён на «Выполняется»".into(),
                    time_label: "09:30".into(),
                    is_system: true,
                    is_outgoing: false,
                    is_edited: false,
                    is_deleted: false,
                    can_edit: false,
                },
                TicketMessageData {
                    id: "tm-2".into(),
                    message_id: "tm-2".into(),
                    is_date_separator: false,
                    date_label: "".into(),
                    author_name: "Иванов Иван".into(),
                    author_letter: "И".into(),
                    author_color_idx: 5,
                    text: "Проверил структуру файла, начинаю загрузку в тестовую базу.".into(),
                    time_label: "10:15".into(),
                    is_system: false,
                    is_outgoing: true,
                    is_edited: true,
                    is_deleted: false,
                    can_edit: true,
                },
            ]))));
            w.set_ticket_detail_open(true);
            w.set_ticket_detail_tab(0);
            let img = render_window(&win, 1280, 800);
            img.save(out_dir.join(format!("21_ticket_detail__{theme}__slint.png"))).unwrap();
        }
    }

    run_bugfix_snapshots_and_regressions();
}

fn run_bugfix_snapshots_and_regressions() {
    ensure_platform();
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cargo-target/bugfix_snaps");
    std::fs::create_dir_all(&out_dir).unwrap();

    // 1. 3-state file download icons + lighter deleted messages (dark & light)
    for (dark, theme) in [(true, "dark"), (false, "light")] {
        let w = TestFeedWindow::new().expect("TestFeedWindow");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(dark);
        w.global::<Theme>().set_light_scheme(1);

        let mut f_ready_in = make_msg("f1", "", false, false, "10:01");
        f_ready_in.has_file = true;
        f_ready_in.file_name = SharedString::from("Договор_поставки.pdf");
        f_ready_in.file_size = SharedString::from("1,4 МБ");
        f_ready_in.file_downloaded = false;
        f_ready_in.download_progress = -1;

        let mut f_ready_out = make_msg("f2", "", true, false, "10:02");
        f_ready_out.has_file = true;
        f_ready_out.file_name = SharedString::from("Акт_сверки.xlsx");
        f_ready_out.file_size = SharedString::from("420 КБ");
        f_ready_out.file_downloaded = false;
        f_ready_out.download_progress = -1;

        let mut f_loading = make_msg("f3", "", false, false, "10:03");
        f_loading.has_file = true;
        f_loading.file_name = SharedString::from("Выгрузка_1С.zip");
        f_loading.file_size = SharedString::from("12,8 МБ");
        f_loading.file_downloaded = false;
        f_loading.download_progress = 45;

        let mut f_done = make_msg("f4", "", false, true, "10:04");
        f_done.has_file = true;
        f_done.file_name = SharedString::from("Счёт_оплата.pdf");
        f_done.file_size = SharedString::from("240 КБ");
        f_done.file_downloaded = true;
        f_done.download_progress = -1;

        let mut d_in = make_msg("d1", "Сообщение удалено", false, true, "10:05");
        d_in.is_deleted = true;

        let mut d_out = make_msg("d2", "Сообщение удалено", true, true, "10:06");
        d_out.is_deleted = true;

        w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![
            f_ready_in, f_ready_out, f_loading, f_done, d_in, d_out,
        ]))));
        let img = render_window(&win, 820, 560);
        img.save(out_dir.join(format!("file_states_and_deleted_{theme}.png"))).unwrap();
    }

    // 2. Tickets sort popup height regression (must stay compact, NOT full window height)
    {
        let w = MainWindow::new().expect("MainWindow sort popup");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_screen(1);
        w.set_active_section(3);
        w.set_ticket_sort_open(true);
        let img = render_window(&win, 1280, 800);
        img.save(out_dir.join("tickets_sort_dropdown_dark.png")).unwrap();

        // Sample region well below compact 2-item dropdown (~72px tall starting around y=92)
        // Window background in dark mode is #151925 = [21, 25, 37]; popup bg is #212532 = [33, 37, 50].
        let p = img.get_pixel(280, 500);
        assert!(
            p[0] < 28 && p[1] < 32,
            "sort popup stretched down to y=500! got pixel {:?}",
            p
        );
    }

    // 3. Tickets delayed 0 -> N VecModel update regression after switching sections
    {
        let w = MainWindow::new().expect("MainWindow delayed tickets");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_screen(1);
        let tickets_model = Rc::new(VecModel::<TicketItemData>::default());
        w.set_tickets(ModelRc::from(tickets_model.clone()));
        w.set_active_section(4);
        let _ = render_window(&win, 1280, 800);

        w.set_active_section(3);
        let empty_img = render_window(&win, 1280, 800);

        tickets_model.set_vec(vec![TicketItemData {
            id: "tk-reg-1".into(),
            number: "№101".into(),
            title: "Проверка отображения заявок после переключения".into(),
            kind_label: "Консультация".into(),
            client_name: "ООО Тест".into(),
            client_company: "".into(),
            client_letter: "Т".into(),
            client_color_idx: 2,
            executor_name: "Иванов И.".into(),
            executor_company: "".into(),
            executor_letter: "И".into(),
            executor_color_idx: 1,
            status_label: "Выполняется".into(),
            status_color_kind: 2,
            priority_label: "Стандартный".into(),
            priority_kind: 1,
            created_label: "27.12.2026".into(),
            deadline_label: "29.12.2026 14:00".into(),
            deadline_date: "29.12.2026".into(),
            deadline_time: "14:00".into(),
            deadline_overdue: false,
            updated_label: "27.12".into(),
            unread_count: 0,
            is_watched: true,
            is_selected: false,
        }]);
        let filled_img = render_window(&win, 1280, 800);
        filled_img.save(out_dir.join("tickets_after_delayed_load_dark.png")).unwrap();

        let mut diff_px = 0usize;
        for y in 140..220 {
            for x in 60..1200 {
                if empty_img.get_pixel(x, y) != filled_img.get_pixel(x, y) {
                    diff_px += 1;
                }
            }
        }
        assert!(
            diff_px > 500,
            "tickets list stayed blank after 0->N set_vec (diff_px={diff_px})"
        );
    }

    // 4. HomeScreen multi-ticket wrapping grid regression (no horizontal overflow outside 820px card)
    {
        let w = MainWindow::new().expect("MainWindow home tickets grid");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_screen(1);
        w.set_active_section(0);
        let sample_tickets: Vec<TicketItemData> = (1..=6)
            .map(|i| TicketItemData {
                id: format!("tk-home-{i}").into(),
                number: format!("№ {}", 90 + i).into(),
                title: format!("Настройка маркировки ООО Альфа #{i}").into(),
                kind_label: "Внесение данных".into(),
                client_name: "Клиент Демо".into(),
                client_company: "Альфа Консалт".into(),
                client_letter: "К".into(),
                client_color_idx: 0,
                executor_name: "Иванов И.".into(),
                executor_company: "".into(),
                executor_letter: "И".into(),
                executor_color_idx: i % 6,
                status_label: if i % 2 == 0 { "Новая" } else { "Выполняется" }.into(),
                status_color_kind: if i % 2 == 0 { 0 } else { 2 },
                priority_label: "Стандартный".into(),
                priority_kind: 1,
                created_label: "20.11.2026".into(),
                deadline_label: "30.10.2027 12:00".into(),
                deadline_date: "30.10.2027".into(),
                deadline_time: "12:00".into(),
                deadline_overdue: i == 2,
                updated_label: "20.11.2026".into(),
                unread_count: 0,
                is_watched: true,
                is_selected: false,
            })
            .collect();
        w.set_home_tickets(ModelRc::from(Rc::new(VecModel::from(sample_tickets))));
        let img = render_window(&win, 1280, 800);
        img.save(out_dir.join("home_tickets_grid_dark.png")).unwrap();

        // Centered 820px column inside (1280 - 56 = 1224px) workspace ends around x = 56 + 202 + 820 = 1078.
        // Pixels at x = 1140..1240 across y = 300..700 must stay pure bg-home-page (#151925 = [21, 25, 37]).
        for y in (320..680).step_by(20) {
            let p = img.get_pixel(1160, y);
            assert!(
                p[0] <= 26 && p[1] <= 30 && p[2] <= 44,
                "HomeScreen tickets overflowed right at (1160, {y})! pixel={:?}",
                p
            );
        }

        // Opening a ticket from Home must keep active_section == 0 and render overlay on top of Home
        w.set_ticket_number("№ 91".into());
        w.set_ticket_title("Настройка маркировки ООО Альфа #1".into());
        w.set_ticket_status("Выполняется".into());
        w.set_ticket_detail_open(true);
        assert_eq!(w.get_active_section(), 0);
        let overlay_img = render_window(&win, 1280, 800);
        overlay_img.save(out_dir.join("home_ticket_overlay_dark.png")).unwrap();
    }

    // 5. Tickets table column alignment regression with varying text lengths + editor tabs
    {
        let varied_tickets = vec![
            TicketItemData {
                id: "t-94".into(),
                number: "№ 94".into(),
                title: "ООО Альфа — установить принтер".into(),
                kind_label: "Замена оборудования".into(),
                client_name: "Клиент Демо".into(),
                client_company: "Альфа Консалт".into(),
                client_letter: "К".into(),
                client_color_idx: 4,
                executor_name: "Иванов Иван Иванович".into(),
                executor_company: "".into(),
                executor_letter: "И".into(),
                executor_color_idx: 5,
                status_label: "Завершена".into(),
                status_color_kind: 4,
                priority_label: "Стандартный".into(),
                priority_kind: 1,
                created_label: "16.12.2026".into(),
                deadline_label: "17.12.2026 14:00".into(),
                deadline_date: "17.12.2026".into(),
                deadline_time: "14:00".into(),
                deadline_overdue: false,
                updated_label: "21.12.2026".into(),
                unread_count: 0,
                is_watched: false,
                is_selected: false,
            },
            TicketItemData {
                id: "t-93".into(),
                number: "№ 93".into(),
                title: "ООО Вектор — перенести базы 1С на локальный сервер".into(),
                kind_label: "Установка программ".into(),
                client_name: "Клиент Демо".into(),
                client_company: "Альфа Консалт".into(),
                client_letter: "К".into(),
                client_color_idx: 4,
                executor_name: "Морозов Павел Игоревич".into(),
                executor_company: "".into(),
                executor_letter: "М".into(),
                executor_color_idx: 2,
                status_label: "Новая".into(),
                status_color_kind: 0,
                priority_label: "Высокий".into(),
                priority_kind: 2,
                created_label: "16.12.2026".into(),
                deadline_label: "17.12.2026 12:00".into(),
                deadline_date: "17.12.2026".into(),
                deadline_time: "12:00".into(),
                deadline_overdue: true,
                updated_label: "15:56".into(),
                unread_count: 2,
                is_watched: true,
                is_selected: false,
            },
            TicketItemData {
                id: "t-91".into(),
                number: "№ 91".into(),
                title: "Обновить зуп".into(),
                kind_label: "Поддержка типовых конфигураций".into(),
                client_name: "Козлова Мария Дмитриевна".into(),
                client_company: "ООО Ромашка".into(),
                client_letter: "К".into(),
                client_color_idx: 2,
                executor_name: "Сидоров Алексей Викторович".into(),
                executor_company: "".into(),
                executor_letter: "С".into(),
                executor_color_idx: 0,
                status_label: "Выполняется".into(),
                status_color_kind: 2,
                priority_label: "Низкий".into(),
                priority_kind: 0,
                created_label: "18.11.2026".into(),
                deadline_label: "".into(),
                deadline_date: "".into(),
                deadline_time: "".into(),
                deadline_overdue: false,
                updated_label: "18.11.2026".into(),
                unread_count: 0,
                is_watched: true,
                is_selected: true,
            },
            TicketItemData {
                id: "t-89".into(),
                number: "№ 89".into(),
                title: "ООО Орион: не пробивается чек, просит сдачу при безналичной оплате".into(),
                kind_label: "Администрирование".into(),
                client_name: "Орлов Андрей".into(),
                client_company: "ООО Орион".into(),
                client_letter: "О".into(),
                client_color_idx: 1,
                executor_name: "Смирнов Дмитрий".into(),
                executor_company: "".into(),
                executor_letter: "С".into(),
                executor_color_idx: 6,
                status_label: "Завершена".into(),
                status_color_kind: 4,
                priority_label: "Стандартный".into(),
                priority_kind: 1,
                created_label: "05.11.2026".into(),
                deadline_label: "05.11.2026 12:00".into(),
                deadline_date: "05.11.2026".into(),
                deadline_time: "12:00".into(),
                deadline_overdue: false,
                updated_label: "05.11.2026".into(),
                unread_count: 0,
                is_watched: false,
                is_selected: false,
            },
        ];

        for (dark, suffix, width) in [(true, "dark", 1560), (false, "light", 1400)] {
            let w = MainWindow::new().expect("MainWindow tickets table alignment");
            let win = take_last_window();
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_screen(1);
            w.set_active_section(3);
            w.set_tickets(ModelRc::from(Rc::new(VecModel::from(varied_tickets.clone()))));
            let img = render_window(&win, width, 760);
            img.save(out_dir.join(format!("tickets_table_alignment_{suffix}.png"))).unwrap();
        }

        // Ticket editor modal: Tab 0 (Описание) and Tab 1 (Параметры)
        let w = MainWindow::new().expect("MainWindow ticket editor");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        w.set_screen(1);
        w.set_active_section(3);
        w.set_tickets(ModelRc::from(Rc::new(VecModel::from(varied_tickets))));
        w.set_ticket_number("№ 94".into());
        w.set_ticket_created("16.12.2026".into());
        w.set_ticket_title("ООО Альфа — установить принтер".into());
        w.set_ticket_description("Требуется подключить сетевой принтер на рабочем месте бухгалтера и проверить печать из 1С.".into());
        w.set_ticket_result("Принтер установлен, драйверы настроены, тестовая страница напечатана.".into());
        w.set_ticket_status("Выполняется".into());
        w.set_ticket_status_kind(2);
        w.set_ticket_priority_code("HIGH".into());
        w.set_ticket_priority("Высокий".into());
        w.set_ticket_client("Клиент Демо".into());
        w.set_ticket_line("Линия поддержки Альфа Консалт".into());
        w.set_ticket_author("Смирнов Дмитрий Олегович".into());
        w.set_ticket_executor("Иванов Иван Иванович".into());
        w.set_ticket_channel("Чат 1С-Коннект".into());
        w.set_ticket_type("Сопровождение ИТС".into());
        w.set_ticket_kind("Замена оборудования".into());
        w.set_ticket_duration_hhmm("01:30".into());
        w.set_ticket_deadline("17.12.2026 14:00".into());
        w.set_ticket_is_subscribed(true);
        w.set_ticket_subscription_label("Отслеживаю все".into());
        w.set_ticket_files(ModelRc::from(Rc::new(VecModel::from(vec![
            TicketFileData { id: "f1".into(), name: "Акт_установки_принтера.pdf".into(), size_label: "215 КБ".into() },
        ]))));
        w.set_ticket_messages(ModelRc::from(Rc::new(VecModel::from(vec![
            TicketMessageData {
                id: "d1".into(),
                message_id: "".into(),
                is_date_separator: true,
                date_label: "16 декабря 2026".into(),
                author_name: "".into(),
                author_letter: "".into(),
                author_color_idx: 0,
                text: "".into(),
                time_label: "".into(),
                is_system: false,
                is_outgoing: false,
                is_edited: false,
                is_deleted: false,
                can_edit: false,
            },
            TicketMessageData {
                id: "m1".into(),
                message_id: "".into(),
                is_date_separator: false,
                date_label: "".into(),
                author_name: "Смирнов Дмитрий Олегович".into(),
                author_letter: "С".into(),
                author_color_idx: 2,
                text: "Заявка создана".into(),
                time_label: "16:22".into(),
                is_system: true,
                is_outgoing: false,
                is_edited: false,
                is_deleted: false,
                can_edit: false,
            },
            TicketMessageData {
                id: "d2".into(),
                message_id: "".into(),
                is_date_separator: true,
                date_label: "17 декабря 2026".into(),
                author_name: "".into(),
                author_letter: "".into(),
                author_color_idx: 0,
                text: "".into(),
                time_label: "".into(),
                is_system: false,
                is_outgoing: false,
                is_edited: false,
                is_deleted: false,
                can_edit: false,
            },
            TicketMessageData {
                id: "m2".into(),
                message_id: "".into(),
                is_date_separator: false,
                date_label: "".into(),
                author_name: "Иванов Иван Иванович".into(),
                author_letter: "И".into(),
                author_color_idx: 5,
                text: "Статус заявки «Новая» изменён на «Выполняется»".into(),
                time_label: "11:02".into(),
                is_system: true,
                is_outgoing: true,
                is_edited: false,
                is_deleted: false,
                can_edit: false,
            },
            TicketMessageData {
                id: "m3".into(),
                message_id: "cm-3".into(),
                is_date_separator: false,
                date_label: "".into(),
                author_name: "Иванов Иван Иванович".into(),
                author_letter: "И".into(),
                author_color_idx: 5,
                text: "Подключился удалённо, установил драйвер KX v8.4, печать из 1С проверена.".into(),
                time_label: "11:25".into(),
                is_system: false,
                is_outgoing: true,
                is_edited: false,
                is_deleted: false,
                can_edit: true,
            },
        ]))));
        w.set_ticket_detail_open(true);
        w.set_ticket_detail_tab(0);
        let img_desc = render_window(&win, 1280, 800);
        img_desc.save(out_dir.join("ticket_editor_desc_dark.png")).unwrap();

        w.set_ticket_detail_tab(1);
        let img_params = render_window(&win, 1280, 800);
        img_params.save(out_dir.join("ticket_editor_params_dark.png")).unwrap();

        // Ticket Files tab (Tab 2) in Dark and Light themes with attached file + progress bar
        for (dark, suffix) in [(true, "dark"), (false, "light")] {
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_ticket_detail_tab(2);
            w.set_ticket_upload_progress(64);
            w.set_ticket_upload_label("Загрузка: Отчёт_ИТС.pdf (64%)".into());
            let img_files = render_window(&win, 1280, 800);
            img_files
                .save(out_dir.join(format!("ticket_files_tab_{suffix}.png")))
                .unwrap();
        }
        w.set_ticket_upload_progress(-1);
        w.set_ticket_detail_open(false);

        // Ticket Create 2-column modal in Dark and Light themes (cascading state + defaults)
        for (dark, suffix) in [(true, "dark"), (false, "light")] {
            let wc = MainWindow::new().expect("MainWindow ticket create modal");
            let winc = take_last_window();
            wc.global::<Theme>().set_dark_mode(dark);
            wc.global::<Theme>().set_light_scheme(1);
            wc.set_screen(1);
            wc.set_active_section(3);
            wc.set_ticket_create_open(true);
            wc.set_ticket_create_kinds(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketOptionData { id: "k-its".into(), label: "Сопровождение ИТС".into() },
            ]))));
            wc.set_ticket_create_types(ModelRc::from(Rc::new(VecModel::from(vec![
                TicketOptionData { id: "t-upd".into(), label: "Обновление".into() },
            ]))));
            wc.set_ticket_create_line_id("line-portal".into());
            wc.set_ticket_create_line_name("Портал".into());
            wc.set_ticket_create_initiator_id("u-client-portal-2".into());
            wc.set_ticket_create_initiator_name("Соколова Ольга Ивановна — ООО \"Альфа\"".into());
            wc.set_ticket_create_executor_id("me-1".into());
            wc.set_ticket_create_executor_name("Иванов Иван Иванович".into());
            wc.set_ticket_create_kind_id("k-its".into());
            wc.set_ticket_create_kind_name("Сопровождение ИТС".into());
            wc.set_ticket_create_type_id("".into());
            wc.set_ticket_create_type_name("".into());
            wc.set_ticket_create_channel_id("ch-chat".into());
            wc.set_ticket_create_channel_name("1С-Коннект".into());
            wc.set_ticket_create_status_id("st-new".into());
            wc.set_ticket_create_status_name("Новая".into());
            wc.set_ticket_create_priority_code("STANDARD".into());
            wc.set_ticket_create_priority_label("Стандартный".into());
            wc.set_ticket_create_summary("Обновление конфигурации 1С:Бухгалтерия".into());
            wc.set_ticket_create_description("Здравствуйте! Просим запланировать обновление базы на пятницу после 18:00.".into());
            wc.set_ticket_create_deadline("31.12.2026 18:00".into());
            wc.set_ticket_create_duration_hhmm("00:30".into());
            let img_create = render_window(&winc, 1280, 800);
            img_create
                .save(out_dir.join(format!("ticket_create_modal_{suffix}.png")))
                .unwrap();
        }
    }

    // 6. Long unbroken URL wrapping regression (bubble must stay <= max-bubble-width and not clip lines)
    {
        let w = TestFeedWindow::new().expect("TestFeedWindow long URL");
        let win = take_last_window();
        w.global::<Theme>().set_dark_mode(true);
        let m1 = make_msg(
            "url-1",
            "https://example.com/proxy?server=proxy.example.com&port=443&secret=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
            true,
            true,
            "17:43",
        );
        let m2 = make_msg(
            "url-2",
            "Иван, проверь пожалуйста ссылку на стенд",
            false,
            true,
            "17:44",
        );
        let m3 = make_msg(
            "url-3",
            "Токен: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            true,
            true,
            "17:45",
        );
        w.set_messages(ModelRc::from(Rc::new(VecModel::from(vec![m1, m2, m3]))));
        let img = render_window(&win, 920, 420);
        img.save(out_dir.join("long_url_wrap_dark.png")).unwrap();

        // max-bubble-width = 520px, avatar+padding ~ 52px => bubble right edge must stay <= 600px.
        // At x = 700 across y = 20..140 must remain dark window background (#151925 = [21, 25, 37]),
        // NOT outgoing bubble blue (#3953A7 = [57, 83, 167]).
        for y in (20..140).step_by(10) {
            let p = img.get_pixel(700, y);
            assert!(
                p[2] < 80,
                "long URL bubble stretched past max-bubble-width at (700, {y})! pixel={:?}",
                p
            );
        }
    }

    // 7. Narrow ChatListPanel scrollable tabs with smooth edge fade gradients
    {
        for (dark, suffix) in [(true, "dark"), (false, "light")] {
            let w = TestChatListWindow::new().expect("TestChatListWindow narrow tabs");
            let win = take_last_window();
            w.global::<Theme>().set_dark_mode(dark);
            w.global::<Theme>().set_light_scheme(1);
            w.set_list_mode(4);
            w.set_chats(ModelRc::from(Rc::new(VecModel::from(demo_chats()))));
            let narrow_img = render_window(&win, 235, 220);
            narrow_img
                .save(out_dir.join(format!("chat_list_narrow_tabs_{suffix}.png")))
                .unwrap();

            // Simulate mouse wheel over the tab strip (y = 74) to scroll right and reveal "Другие" with left fade
            win.dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(120.0, 74.0),
                delta_x: 0.0,
                delta_y: -120.0,
            });
            let scrolled_img = render_window(&win, 235, 220);
            scrolled_img
                .save(out_dir.join(format!("chat_list_narrow_tabs_scrolled_{suffix}.png")))
                .unwrap();
        }
    }
}
