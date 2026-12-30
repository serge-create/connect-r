use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};

use app_model::media::RgbaFrame;
use app_model::presence::PresenceKind;
use image::{ImageFormat, RgbaImage};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Weak};

use crate::MainWindow;

static TOAST_GEN: AtomicU64 = AtomicU64::new(0);
static HIGHLIGHT_GEN: AtomicU64 = AtomicU64::new(0);

pub fn short_display_name(full: &str) -> String {
    let parts: Vec<&str> = full.split_whitespace().collect();
    match parts.as_slice() {
        [last, first, middle, ..] => {
            let fi = first.chars().next().unwrap_or_default();
            let mi = middle.chars().next().unwrap_or_default();
            format!("{last} {fi}.{mi}.")
        }
        [last, first] => {
            let fi = first.chars().next().unwrap_or_default();
            format!("{last} {fi}.")
        }
        _ => full.to_string(),
    }
}

/// Splits a full Russian name (`Фамилия Имя Отчество`) into `(surname, first_name, patronymic)`.
pub fn split_full_name(full: &str) -> (String, String, String) {
    let parts: Vec<&str> = full.split_whitespace().collect();
    match parts.as_slice() {
        [surname, first, middle, ..] => (
            (*surname).to_string(),
            (*first).to_string(),
            (*middle).to_string(),
        ),
        [surname, first] => ((*surname).to_string(), (*first).to_string(), String::new()),
        [single] => (String::new(), (*single).to_string(), String::new()),
        [] => (String::new(), String::new(), String::new()),
    }
}

pub fn presence_to_code(kind: PresenceKind) -> i32 {
    match kind {
        PresenceKind::Offline => 0,
        PresenceKind::Connecting => 1,
        PresenceKind::Cloud => 2,
        PresenceKind::Away => 3,
        PresenceKind::Reroute => 4,
        PresenceKind::Busy => 5,
        PresenceKind::Dnd => 6,
        PresenceKind::Online => 7,
        PresenceKind::Call => 8,
    }
}

pub fn code_to_presence(code: i32) -> PresenceKind {
    match code {
        1 => PresenceKind::Connecting,
        2 => PresenceKind::Cloud,
        3 => PresenceKind::Away,
        4 => PresenceKind::Reroute,
        5 => PresenceKind::Busy,
        6 => PresenceKind::Dnd,
        7 => PresenceKind::Online,
        8 => PresenceKind::Call,
        _ => PresenceKind::Offline,
    }
}

pub fn rgba_frame_to_slint_image(frame: &RgbaFrame) -> Image {
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        frame.pixels.as_slice(),
        frame.width,
        frame.height,
    );
    Image::from_rgba8(buffer)
}

pub fn fit_preview_size(orig_w: u32, orig_h: u32, max_w: f32, max_h: f32) -> (f32, f32) {
    if orig_w == 0 || orig_h == 0 {
        return (280.0_f32.min(max_w), 180.0_f32.min(max_h));
    }
    let wf = orig_w as f32;
    let hf = orig_h as f32;
    let scale = (max_w / wf).min(max_h / hf).min(1.0);
    let w = (wf * scale).round().max(48.0).min(max_w);
    let h = (hf * scale).round().max(48.0).min(max_h);
    (w, h)
}

pub fn scroll_and_highlight_message(ui: &MainWindow, row: usize, msg_id: String) {
    let gen = HIGHLIGHT_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    ui.set_highlighted_msg_id(SharedString::from(msg_id));
    let weak = ui.as_weak();
    let weak_retry = weak.clone();
    let weak_clear = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = weak.upgrade() {
            w.invoke_scroll_to_row(row as i32);
        }
    });
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(w) = weak_retry.upgrade() {
                w.invoke_scroll_to_row(row as i32);
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(1800));
        let _ = slint::invoke_from_event_loop(move || {
            if HIGHLIGHT_GEN.load(Ordering::Relaxed) == gen {
                if let Some(w) = weak_clear.upgrade() {
                    w.set_highlighted_msg_id(SharedString::default());
                }
            }
        });
    });
}

pub fn show_transient_toast(weak: Weak<MainWindow>, text: String, is_error: bool) {
    let gen = TOAST_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(w) = weak.upgrade() {
        w.set_toast_text(SharedString::from(text));
        w.set_toast_is_error(is_error);
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        let _ = slint::invoke_from_event_loop(move || {
            if TOAST_GEN.load(Ordering::Relaxed) == gen {
                if let Some(w) = weak.upgrade() {
                    w.set_toast_text(SharedString::default());
                }
            }
        });
    });
}

pub fn read_clipboard_image_png() -> Option<(String, Vec<u8>)> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    let rgba = RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())?;
    let mut buf = Cursor::new(Vec::new());
    rgba.write_to(&mut buf, ImageFormat::Png).ok()?;
    let name = format!(
        "clipboard_{}.png",
        chrono::Local::now().format("%Y%m%d_%H%M%S")
    );
    Some((name, buf.into_inner()))
}

pub fn write_clipboard_text(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_string());
    }
}

pub fn save_frame_png(frame: &RgbaFrame, dest: &std::path::Path) -> Result<(), String> {
    let img = RgbaImage::from_raw(frame.width, frame.height, (*frame.pixels).clone())
        .ok_or_else(|| "invalid RGBA buffer".to_string())?;
    img.save_with_format(dest, ImageFormat::Png)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{fit_preview_size, split_full_name};

    #[test]
    fn fit_preview_size_preserves_aspect_ratio() {
        let (lw, lh) = fit_preview_size(960, 480, 320.0, 240.0);
        assert_eq!((lw, lh), (320.0, 160.0));

        let (pw, ph) = fit_preview_size(300, 600, 320.0, 240.0);
        assert_eq!((pw, ph), (120.0, 240.0));

        let (sw, sh) = fit_preview_size(180, 120, 320.0, 240.0);
        assert_eq!((sw, sh), (180.0, 120.0));

        let (zw, zh) = fit_preview_size(0, 0, 320.0, 240.0);
        assert_eq!((zw, zh), (280.0, 180.0));
    }

    #[test]
    fn split_full_name_handles_variants() {
        assert_eq!(
            split_full_name("Иванов Иван Иванович"),
            ("Иванов".into(), "Иван".into(), "Иванович".into())
        );
        assert_eq!(
            split_full_name("Петрова Анна"),
            ("Петрова".into(), "Анна".into(), String::new())
        );
        assert_eq!(
            split_full_name("Администратор"),
            (String::new(), "Администратор".into(), String::new())
        );
    }
}
