use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use connect_core::{md5_hex, ChatMessage, ConnectService};
use image::imageops::FilterType;
use image::{GenericImageView, ImageFormat, Rgba, RgbaImage};
use tracing::warn;

pub const DEFAULT_MEDIA_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024; // 64 MiB RGBA
pub const AVATAR_DECODE_SIZE: u32 = 88;
pub const PREVIEW_MAX_SIDE: u32 = 360;
pub const FULL_IMAGE_MAX_SIDE: u32 = 1600;

#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<Vec<u8>>,
}

impl RgbaFrame {
    pub fn byte_len(&self) -> usize {
        self.pixels.len()
    }
}

/// Renders a crisp black-on-white QR code matrix (with a 2-module quiet zone)
/// into an `RgbaFrame` scaled cleanly by integer pixels to approximately
/// `target_size_px` (clamped to `64..=1024`). Returns `None` on empty/oversized payloads.
pub fn render_qr_rgba(payload: &str, target_size_px: u32) -> Option<RgbaFrame> {
    if payload.trim().is_empty() {
        return None;
    }
    let code = qrcode::QrCode::new(payload.as_bytes()).ok()?;
    let width_mods = code.width() as u32;
    let quiet = 2u32;
    let total_mods = width_mods.checked_add(quiet * 2)?;
    let clamped_target = target_size_px.clamp(64, 1024);
    let scale = (clamped_target / total_mods).max(2);
    let side = total_mods * scale;
    let mut pixels = vec![255u8; (side * side * 4) as usize];

    for my in 0..width_mods {
        for mx in 0..width_mods {
            if code[(mx as usize, my as usize)] == qrcode::Color::Dark {
                let x0 = (mx + quiet) * scale;
                let y0 = (my + quiet) * scale;
                for dy in 0..scale {
                    let row = (y0 + dy) * side;
                    for dx in 0..scale {
                        let idx = ((row + x0 + dx) * 4) as usize;
                        pixels[idx] = 0;
                        pixels[idx + 1] = 0;
                        pixels[idx + 2] = 0;
                        pixels[idx + 3] = 255;
                    }
                }
            }
        }
    }

    Some(RgbaFrame {
        width: side,
        height: side,
        pixels: Arc::new(pixels),
    })
}

struct LruCache {
    max_bytes: usize,
    used_bytes: usize,
    entries: HashMap<String, RgbaFrame>,
    order: VecDeque<String>,
}

impl LruCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(64 * 1024),
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<RgbaFrame> {
        let frame = self.entries.get(key)?.clone();
        self.touch(key);
        Some(frame)
    }

    fn insert(&mut self, key: String, frame: RgbaFrame) {
        if let Some(old) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(old.byte_len());
            self.order.retain(|k| k != &key);
        }
        let sz = frame.byte_len();
        while self.used_bytes + sz > self.max_bytes && !self.order.is_empty() {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(removed) = self.entries.remove(&oldest) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed.byte_len());
                }
            }
        }
        if sz <= self.max_bytes {
            self.used_bytes += sz;
            self.order.push_back(key.clone());
            self.entries.insert(key, frame);
        }
    }

    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
    }

    #[cfg(test)]
    fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[cfg(test)]
    fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }
}

#[derive(Clone)]
pub struct MediaManager {
    avatars_dir: PathBuf,
    previews_dir: PathBuf,
    cache: Arc<Mutex<LruCache>>,
    in_flight: Arc<Mutex<std::collections::HashSet<String>>>,
}

impl MediaManager {
    pub fn new(base_dir: PathBuf, max_bytes: usize) -> Self {
        Self {
            avatars_dir: base_dir.join("avatars"),
            previews_dir: base_dir.join("previews"),
            cache: Arc::new(Mutex::new(LruCache::new(max_bytes))),
            in_flight: Arc::new(Mutex::new(std::collections::HashSet::new())),
        }
    }

    pub fn clear_memory(&self) {
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }

    pub fn get_cached(&self, cache_key: &str) -> Option<RgbaFrame> {
        self.cache.lock().ok()?.get(cache_key)
    }

    pub async fn fetch_avatar(&self, url: &str, service: &ConnectService) -> Option<RgbaFrame> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = format!("av:{trimmed}");
        if let Some(f) = self.get_cached(&key) {
            return Some(f);
        }
        if !self.begin_flight(&key) {
            return None;
        }
        let disk_path = self.avatars_dir.join(format!("{}.img", md5_hex(trimmed)));
        let raw = match tokio::fs::read(&disk_path).await {
            Ok(b) if !b.is_empty() => Ok(b),
            _ => match service.fetch_media_bytes(trimmed).await {
                Ok(b) => {
                    write_cache_atomic(&disk_path, &b).await;
                    Ok(b)
                }
                Err(e) => Err(e.to_string()),
            },
        };
        let frame = match raw {
            Ok(bytes) => tokio::task::spawn_blocking(move || decode_circular_avatar(&bytes, AVATAR_DECODE_SIZE))
                .await
                .ok()
                .and_then(|r| r.ok()),
            Err(e) => {
                warn!(error = %e, "avatar fetch failed");
                None
            }
        };
        self.end_flight(&key);
        if let Some(ref f) = frame {
            if let Ok(mut c) = self.cache.lock() {
                c.insert(key, f.clone());
            }
        }
        frame
    }

    pub async fn fetch_preview(&self, msg: &ChatMessage, service: &ConnectService) -> Option<RgbaFrame> {
        let key = format!("pv:{}", msg.id);
        if let Some(f) = self.get_cached(&key) {
            return Some(f);
        }
        if !self.begin_flight(&key) {
            return None;
        }
        let disk_path = self.previews_dir.join(format!("{}.png", md5_hex(&msg.id)));
        let raw = load_message_image_bytes(&disk_path, msg, service, false).await;
        let frame = match raw {
            Ok(bytes) => {
                let disk_copy = disk_path.clone();
                tokio::task::spawn_blocking(move || {
                    let frame = decode_resized_rgba(&bytes, PREVIEW_MAX_SIDE)?;
                    save_thumbnail_if_missing(&disk_copy, &frame);
                    Ok::<RgbaFrame, String>(frame)
                })
                .await
                .ok()
                .and_then(|r| r.ok())
            }
            Err(e) => {
                warn!(error = %e, msg_id = %msg.id, "preview fetch failed");
                None
            }
        };
        self.end_flight(&key);
        if let Some(ref f) = frame {
            if let Ok(mut c) = self.cache.lock() {
                c.insert(key, f.clone());
            }
        }
        frame
    }

    pub async fn fetch_full_image(&self, msg: &ChatMessage, service: &ConnectService) -> Option<RgbaFrame> {
        let key = format!("full:{}", msg.id);
        if let Some(f) = self.get_cached(&key) {
            return Some(f);
        }
        if !self.begin_flight(&key) {
            return None;
        }
        let disk_path = self.previews_dir.join(format!("{}_full.img", md5_hex(&msg.id)));
        let raw = load_message_image_bytes(&disk_path, msg, service, true).await;
        let frame = match raw {
            Ok(bytes) => tokio::task::spawn_blocking(move || decode_resized_rgba(&bytes, FULL_IMAGE_MAX_SIDE))
                .await
                .ok()
                .and_then(|r| r.ok()),
            Err(_) => None,
        };
        self.end_flight(&key);
        if let Some(ref f) = frame {
            if let Ok(mut c) = self.cache.lock() {
                c.insert(key, f.clone());
            }
        }
        frame
    }

    fn begin_flight(&self, key: &str) -> bool {
        self.in_flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false)
    }

    fn end_flight(&self, key: &str) {
        if let Ok(mut s) = self.in_flight.lock() {
            s.remove(key);
        }
    }
}

async fn load_message_image_bytes(
    disk_path: &Path,
    msg: &ChatMessage,
    service: &ConnectService,
    prefer_full: bool,
) -> Result<Vec<u8>, String> {
    if let Some(ref lp) = msg.local_path {
        if let Ok(b) = tokio::fs::read(lp).await {
            if !b.is_empty() {
                return Ok(b);
            }
        }
    }
    if let Ok(b) = tokio::fs::read(disk_path).await {
        if !b.is_empty() {
            return Ok(b);
        }
    }
    if !prefer_full {
        if let Some(ref pu) = msg.preview_url {
            if !pu.trim().is_empty() {
                if let Ok(b) = service.fetch_media_bytes(pu.trim()).await {
                    return Ok(b);
                }
            }
        }
    }
    let max_bytes = if prefer_full { 16 * 1024 * 1024 } else { 5 * 1024 * 1024 };
    match service.download_attachment_bytes_limited(msg, max_bytes).await {
        Ok(b) => {
            if prefer_full {
                write_cache_atomic(disk_path, &b).await;
            }
            Ok(b)
        }
        Err(e) => {
            if let Some(ref pu) = msg.preview_url {
                if !pu.trim().is_empty() {
                    return service.fetch_media_bytes(pu.trim()).await.map_err(|e2| e2.to_string());
                }
            }
            Err(e.to_string())
        }
    }
}

fn save_thumbnail_if_missing(disk_path: &Path, frame: &RgbaFrame) {
    if disk_path.exists() {
        return;
    }
    if let Some(parent) = disk_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Some(img) = RgbaImage::from_raw(frame.width, frame.height, (*frame.pixels).clone()) {
        let mut out = Cursor::new(Vec::new());
        if img.write_to(&mut out, ImageFormat::Png).is_ok() {
            let _ = std::fs::write(disk_path, out.into_inner());
        }
    }
}

async fn write_cache_atomic(disk_path: &Path, bytes: &[u8]) {
    if let Some(parent) = disk_path.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let tmp_path = disk_path.with_extension(format!("tmp.{}", std::process::id()));
    if tokio::fs::write(&tmp_path, bytes).await.is_ok() {
        if tokio::fs::rename(&tmp_path, disk_path).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp_path).await;
        }
    } else {
        let _ = tokio::fs::remove_file(&tmp_path).await;
    }
}

pub fn decode_circular_avatar(bytes: &[u8], size: u32) -> Result<RgbaFrame, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    let side = w.min(h).max(1);
    let x0 = (w - side) / 2;
    let y0 = (h - side) / 2;
    let cropped = img.crop_imm(x0, y0, side, side);
    let resized = cropped.resize_exact(size, size, FilterType::Triangle).to_rgba8();
    let mut out = resized;
    let center = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 / 2.0;
    for (x, y, px) in out.enumerate_pixels_mut() {
        let dx = x as f32 - center;
        let dy = y as f32 - center;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > radius {
            *px = Rgba([0, 0, 0, 0]);
        } else if dist > radius - 1.2 {
            let alpha = ((radius - dist) / 1.2).clamp(0.0, 1.0);
            px.0[3] = (px.0[3] as f32 * alpha) as u8;
        }
    }
    Ok(RgbaFrame {
        width: size,
        height: size,
        pixels: Arc::new(out.into_raw()),
    })
}

pub fn decode_resized_rgba(bytes: &[u8], max_side: u32) -> Result<RgbaFrame, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    let rgba = if longest > max_side {
        let scale = max_side as f32 / longest as f32;
        let nw = (w as f32 * scale).round().max(1.0) as u32;
        let nh = (h as f32 * scale).round().max(1.0) as u32;
        img.resize_exact(nw, nh, FilterType::Triangle).to_rgba8()
    } else {
        img.to_rgba8()
    };
    let (rw, rh) = rgba.dimensions();
    Ok(RgbaFrame {
        width: rw,
        height: rh,
        pixels: Arc::new(rgba.into_raw()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_png(w: u32, h: u32, color: Rgba<u8>) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, color);
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn lru_evicts_oldest_when_byte_cap_reached() {
        let mut cache = LruCache::new(64 * 1024); // 64 KiB
        let f1 = RgbaFrame {
            width: 80,
            height: 80,
            pixels: Arc::new(vec![0u8; 80 * 80 * 4]), // 25.6 KiB
        };
        let f2 = f1.clone();
        let f3 = f1.clone();
        cache.insert("k1".to_string(), f1);
        cache.insert("k2".to_string(), f2);
        assert!(cache.contains("k1"));
        assert!(cache.contains("k2"));
        // Touch k1 so k2 becomes oldest
        assert!(cache.get("k1").is_some());
        cache.insert("k3".to_string(), f3);
        assert!(cache.contains("k1"));
        assert!(!cache.contains("k2"));
        assert!(cache.contains("k3"));
        assert!(cache.used_bytes() <= 64 * 1024);
    }

    #[test]
    fn decode_avatar_and_preview_bounds() {
        let png = make_png(600, 300, Rgba([60, 140, 220, 255]));
        let av = decode_circular_avatar(&png, 72).unwrap();
        assert_eq!(av.width, 72);
        assert_eq!(av.height, 72);
        // Corner pixel should be transparent after circular mask
        assert_eq!(av.pixels[3], 0);

        let pv = decode_resized_rgba(&png, 360).unwrap();
        assert_eq!(pv.width, 360);
        assert_eq!(pv.height, 180);
    }

    #[test]
    fn fetch_full_image_populates_and_hits_lru_cache() {
        let tmp = std::env::temp_dir().join(format!("app_model_media_full_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db = tmp.join("test.db");
        let img_path = tmp.join("sample.png");
        std::fs::write(&img_path, make_png(200, 100, Rgba([40, 120, 200, 255]))).unwrap();

        let svc = connect_core::ConnectService::open_with_secret_store(
            &db,
            std::sync::Arc::new(connect_core::MemorySecretStore::new()),
        )
        .unwrap();
        let mgr = MediaManager::new(tmp.join("media"), 4 * 1024 * 1024);
        let msg = ChatMessage {
            id: "img-lru-1".into(),
            chat_key: "p2p:1".into(),
            author_id: "u1".into(),
            author_name: "Автор".into(),
            author_avatar_url: None,
            text: String::new(),
            raw_message: None,
            time: "2026-12-27T10:00:00Z".into(),
            read_time: None,
            state: "sent".into(),
            msg_type: 70,
            is_outgoing: false,
            file_id: None,
            file_name: Some("sample.png".into()),
            file_url: None,
            file_size: None,
            local_path: Some(img_path.to_string_lossy().to_string()),
            is_edited: false,
            is_pinned: false,
            reply_to_id: None,
            reply_preview: None,
            forward_from: None,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };

        let rt = tokio::runtime::Runtime::new().unwrap();
        let first = rt.block_on(mgr.fetch_full_image(&msg, &svc)).expect("first decode");
        assert_eq!((first.width, first.height), (200, 100));
        assert!(mgr.get_cached("full:img-lru-1").is_some());

        // Remove source file: second call must still hit in-memory LRU cache!
        std::fs::remove_file(&img_path).unwrap();
        let second = rt.block_on(mgr.fetch_full_image(&msg, &svc)).expect("cached hit");
        assert_eq!((second.width, second.height), (200, 100));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
