use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tracing::warn;

pub const UI_SETTINGS_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    UI_SETTINGS_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

fn default_auto_away_minutes() -> i32 {
    -1
}

fn default_auto_download_max_mb() -> u32 {
    1
}

fn default_language() -> String {
    "Русский".to_string()
}

fn default_ticket_col_flags() -> u32 {
    0xFFFF
}

pub const AUTO_AWAY_OPTIONS: &[(i32, &str)] = &[
    (-1, "Выключено"),
    (1, "1 мин"),
    (3, "3 мин"),
    (5, "5 мин"),
    (10, "10 мин"),
    (15, "15 мин"),
    (30, "30 мин"),
    (60, "60 мин"),
];

pub fn auto_away_minutes_to_index(minutes: i32) -> i32 {
    if minutes <= 0 {
        return 0;
    }
    AUTO_AWAY_OPTIONS
        .iter()
        .position(|(m, _)| *m == minutes)
        .map(|i| i as i32)
        .unwrap_or(0)
}

pub fn auto_away_index_to_minutes(idx: i32) -> i32 {
    AUTO_AWAY_OPTIONS
        .get(idx.max(0) as usize)
        .map(|(m, _)| *m)
        .unwrap_or(-1)
}

pub const AUTO_DOWNLOAD_SIZE_OPTIONS: &[(u32, &str)] = &[
    (0, "Любой"),
    (1, "1 МБ"),
    (5, "5 МБ"),
    (10, "10 МБ"),
    (25, "25 МБ"),
    (50, "50 МБ"),
    (250, "250 МБ"),
    (500, "500 МБ"),
];

pub fn auto_download_max_mb_to_index(mb: u32) -> i32 {
    AUTO_DOWNLOAD_SIZE_OPTIONS
        .iter()
        .position(|(v, _)| *v == mb)
        .map(|i| i as i32)
        .unwrap_or(1)
}

pub fn auto_download_index_to_max_mb(idx: i32) -> u32 {
    AUTO_DOWNLOAD_SIZE_OPTIONS
        .get(idx.max(0) as usize)
        .map(|(v, _)| *v)
        .unwrap_or(1)
}

/// Starts hidden to tray ONLY when launched with `--withOsStarted` AND both
/// `autostart_with_os` and `start_minimized` are enabled. Manual launches always show the window.
pub fn should_start_minimized_to_tray(settings: &UiSettings, with_os_started: bool) -> bool {
    settings.autostart_with_os && settings.start_minimized && with_os_started
}

static TMP_SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    System,
}

impl ThemeMode {
    pub fn as_index(self) -> i32 {
        match self {
            Self::Light => 0,
            Self::Dark => 1,
            Self::System => 2,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => Self::Light,
            2 => Self::System,
            _ => Self::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LightColorScheme {
    Red,
    #[default]
    Green,
    Blue,
    Gray,
}

impl LightColorScheme {
    pub fn as_index(self) -> i32 {
        match self {
            Self::Red => 0,
            Self::Green => 1,
            Self::Blue => 2,
            Self::Gray => 3,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => Self::Red,
            2 => Self::Blue,
            3 => Self::Gray,
            _ => Self::Green,
        }
    }

    pub fn parse_label(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "red" | "красная" => Some(Self::Red),
            "green" | "зеленая" | "зелёная" => Some(Self::Green),
            "blue" | "синяя" => Some(Self::Blue),
            "gray" | "grey" | "серая" => Some(Self::Gray),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub hardware_acceleration: bool,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default)]
    pub light_scheme: LightColorScheme,
    #[serde(default)]
    pub recent_emojis: Vec<String>,
    #[serde(default, alias = "autostart")]
    pub autostart_with_os: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default = "default_auto_away_minutes")]
    pub auto_away_minutes: i32,
    #[serde(default = "default_true")]
    pub spellcheck: bool,
    #[serde(default = "default_true")]
    pub send_reports: bool,
    #[serde(default = "default_true", alias = "enable_logging")]
    pub logging_enabled: bool,
    #[serde(default)]
    pub keep_user_in_clients: bool,
    #[serde(default = "default_true")]
    pub popup_notifications: bool,
    #[serde(default = "default_true")]
    pub unread_panel: bool,
    #[serde(default)]
    pub notify_during_ra: bool,
    #[serde(default = "default_true")]
    pub notify_birthdays: bool,
    #[serde(default)]
    pub downloads_custom_mode: bool,
    #[serde(default)]
    pub downloads_dir: String,
    #[serde(default = "default_auto_download_max_mb")]
    pub auto_download_max_mb: u32,
    #[serde(default = "default_true", alias = "auto_dl_lines")]
    pub auto_download_line: bool,
    #[serde(default = "default_true", alias = "auto_dl_tickets")]
    pub auto_download_ticket: bool,
    #[serde(default = "default_true", alias = "auto_dl_p2p")]
    pub auto_download_personal: bool,
    #[serde(default = "default_true", alias = "auto_dl_groups")]
    pub auto_download_group: bool,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_ticket_col_flags")]
    pub show_ticket_col_flags: u32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            schema_version: UI_SETTINGS_SCHEMA_VERSION,
            sound_enabled: true,
            minimize_to_tray: false,
            hardware_acceleration: false,
            theme_mode: ThemeMode::Dark,
            light_scheme: LightColorScheme::Green,
            recent_emojis: Vec::new(),
            autostart_with_os: false,
            start_minimized: false,
            auto_away_minutes: -1,
            spellcheck: true,
            send_reports: true,
            logging_enabled: true,
            keep_user_in_clients: false,
            popup_notifications: true,
            unread_panel: true,
            notify_during_ra: false,
            notify_birthdays: true,
            downloads_custom_mode: false,
            downloads_dir: String::new(),
            auto_download_max_mb: 1,
            auto_download_line: true,
            auto_download_ticket: true,
            auto_download_personal: true,
            auto_download_group: true,
            language: default_language(),
            show_ticket_col_flags: default_ticket_col_flags(),
        }
    }
}

impl UiSettings {
    pub fn to_auto_download_settings(&self, resolved_dir: PathBuf) -> app_model::AutoDownloadSettings {
        app_model::AutoDownloadSettings {
            enabled_line: self.auto_download_line,
            enabled_ticket: self.auto_download_ticket,
            enabled_personal: self.auto_download_personal,
            enabled_group: self.auto_download_group,
            max_size_mb: self.auto_download_max_mb,
            downloads_dir: Some(resolved_dir),
        }
    }
}

impl UiSettings {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut parsed: Self = serde_json::from_str(&raw).unwrap_or_else(|e| {
            warn!(path = %path.display(), error = %e, "Failed to parse ui_settings.json; using defaults");
            Self::default()
        });
        if parsed.schema_version == 0 {
            parsed.schema_version = UI_SETTINGS_SCHEMA_VERSION;
        }
        parsed
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    warn!(path = %parent.display(), error = %e, "Failed to create settings directory");
                    return;
                }
            }
        }
        let mut to_write = self.clone();
        if to_write.schema_version == 0 {
            to_write.schema_version = UI_SETTINGS_SCHEMA_VERSION;
        }
        let json = match serde_json::to_string_pretty(&to_write) {
            Ok(j) => j,
            Err(e) => {
                warn!(error = %e, "Failed to serialize ui_settings.json");
                return;
            }
        };

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("ui_settings.json");
        let seq = TMP_SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.{}.{seq}.tmp", std::process::id());
        let tmp_path = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.join(tmp_name),
            _ => PathBuf::from(tmp_name),
        };

        let write_res = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp_path)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&tmp_path);
            warn!(path = %path.display(), error = %e, "Failed to write temporary ui_settings.json");
            return;
        }

        if let Err(e) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            warn!(path = %path.display(), error = %e, "Failed to atomically replace ui_settings.json");
        }
    }
}

pub fn default_settings_path() -> PathBuf {
    connect_core::default_data_dir().join("ui_settings.json")
}

/// Resolves effective `(dark_mode, light_scheme_index)` from CLI override, saved settings, and OS theme.
pub fn resolve_theme(
    cli_theme: Option<&str>,
    cli_scheme: Option<&str>,
    settings: &UiSettings,
    system_prefers_light: bool,
) -> (bool, i32) {
    let scheme = cli_scheme
        .and_then(LightColorScheme::parse_label)
        .unwrap_or(settings.light_scheme)
        .as_index();

    if let Some(raw) = cli_theme {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" | "l" => return (false, scheme),
            "dark" | "d" => return (true, scheme),
            "system" | "auto" => return (!system_prefers_light, scheme),
            _ => {
                warn!(value = raw, "Unknown --theme value; using saved setting");
            }
        }
    }

    let dark_mode = match settings.theme_mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => !system_prefers_light,
    };
    (dark_mode, scheme)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestedRenderer {
    Software,
    Gpu,
    RespectSlintEnv,
}

impl RequestedRenderer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Gpu => "gpu",
            Self::RespectSlintEnv => "env",
        }
    }

    pub fn parse_label(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "software" | "sw" | "cpu" => Some(Self::Software),
            "gpu" | "femtovg" | "gl" | "opengl" | "hw" => Some(Self::Gpu),
            _ => None,
        }
    }
}

/// Priority:
/// 1. CLI `--renderer software|gpu`
/// 2. Env `CONNECT_RENDERER`
/// 3. Env `SLINT_BACKEND` (respect user choice as-is)
/// 4. Persisted `ui_settings.json` (`hardware_acceleration`)
/// 5. Default: `Software`
pub fn resolve_renderer(
    cli_renderer: Option<&str>,
    settings: &UiSettings,
) -> (RequestedRenderer, &'static str) {
    if let Some(raw) = cli_renderer {
        if let Some(r) = RequestedRenderer::parse_label(raw) {
            return (r, "cli --renderer");
        }
        warn!(value = raw, "Unknown --renderer value; defaulting to software");
        return (RequestedRenderer::Software, "default");
    }

    if let Ok(env_val) = std::env::var("CONNECT_RENDERER") {
        if let Some(r) = RequestedRenderer::parse_label(&env_val) {
            return (r, "env CONNECT_RENDERER");
        }
        if !env_val.trim().is_empty() {
            warn!(value = %env_val, "Unknown CONNECT_RENDERER value; ignoring");
        }
    }

    if let Ok(sb) = std::env::var("SLINT_BACKEND") {
        if !sb.trim().is_empty() {
            return (RequestedRenderer::RespectSlintEnv, "env SLINT_BACKEND");
        }
    }

    if settings.hardware_acceleration {
        (RequestedRenderer::Gpu, "ui_settings.json")
    } else {
        (RequestedRenderer::Software, "default/ui_settings.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_renderer_labels() {
        assert_eq!(
            RequestedRenderer::parse_label("software"),
            Some(RequestedRenderer::Software)
        );
        assert_eq!(
            RequestedRenderer::parse_label("SW"),
            Some(RequestedRenderer::Software)
        );
        assert_eq!(
            RequestedRenderer::parse_label("gpu"),
            Some(RequestedRenderer::Gpu)
        );
        assert_eq!(
            RequestedRenderer::parse_label("femtovg"),
            Some(RequestedRenderer::Gpu)
        );
        assert_eq!(RequestedRenderer::parse_label("unknown"), None);
    }

    #[test]
    fn default_renderer_is_software() {
        let s = UiSettings::default();
        assert!(!s.hardware_acceleration);
        if std::env::var("CONNECT_RENDERER").is_err() && std::env::var("SLINT_BACKEND").is_err() {
            let (r, _) = resolve_renderer(None, &s);
            assert_eq!(r, RequestedRenderer::Software);
        }
    }

    #[test]
    fn resolve_theme_modes_and_cli_override() {
        let mut s = UiSettings {
            theme_mode: ThemeMode::Dark,
            light_scheme: LightColorScheme::Green,
            ..Default::default()
        };
        assert_eq!(resolve_theme(None, None, &s, true), (true, 1));
        assert_eq!(resolve_theme(Some("light"), None, &s, false), (false, 1));
        assert_eq!(resolve_theme(Some("light"), Some("blue"), &s, false), (false, 2));
        s.theme_mode = ThemeMode::System;
        assert_eq!(resolve_theme(None, None, &s, true), (false, 1));
        assert_eq!(resolve_theme(None, None, &s, false), (true, 1));
        assert_eq!(resolve_theme(Some("dark"), Some("red"), &s, true), (true, 0));
    }

    #[test]
    fn settings_json_roundtrip_preserves_theme() {
        let s = UiSettings {
            theme_mode: ThemeMode::Light,
            light_scheme: LightColorScheme::Blue,
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let parsed: UiSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.schema_version, UI_SETTINGS_SCHEMA_VERSION);
        assert_eq!(parsed.theme_mode, ThemeMode::Light);
        assert_eq!(parsed.light_scheme, LightColorScheme::Blue);
    }

    #[test]
    fn atomic_save_roundtrip_writes_schema_version_and_cleans_tmp() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("connect_r_settings_atomic_{uniq}"));
        let path = dir.join("ui_settings.json");

        let mut s = UiSettings {
            sound_enabled: false,
            popup_notifications: false,
            minimize_to_tray: true,
            hardware_acceleration: true,
            theme_mode: ThemeMode::Light,
            light_scheme: LightColorScheme::Red,
            ..Default::default()
        };
        s.save(&path);

        // Overwrite existing file atomically as well
        s.light_scheme = LightColorScheme::Blue;
        s.save(&path);

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"schema_version\": 1"), "raw={raw}");

        let loaded = UiSettings::load(&path);
        assert_eq!(loaded.schema_version, UI_SETTINGS_SCHEMA_VERSION);
        assert!(!loaded.sound_enabled);
        assert!(!loaded.popup_notifications);
        assert!(loaded.minimize_to_tray);
        assert!(loaded.hardware_acceleration);
        assert_eq!(loaded.theme_mode, ThemeMode::Light);
        assert_eq!(loaded.light_scheme, LightColorScheme::Blue);

        let leftover_tmp: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmp.is_empty(), "leftover .tmp files found: {leftover_tmp:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_legacy_json_without_schema_version_defaults_to_v1() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("connect_r_settings_legacy_{uniq}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ui_settings.json");

        let legacy_json = r#"{
            "sound_enabled": false,
            "minimize_to_tray": true,
            "theme_mode": "light",
            "light_scheme": "gray"
        }"#;
        std::fs::write(&path, legacy_json).unwrap();

        let loaded = UiSettings::load(&path);
        assert_eq!(loaded.schema_version, UI_SETTINGS_SCHEMA_VERSION);
        assert!(!loaded.sound_enabled);
        assert!(loaded.minimize_to_tray);
        assert_eq!(loaded.theme_mode, ThemeMode::Light);
        assert_eq!(loaded.light_scheme, LightColorScheme::Gray);
        assert!(loaded.popup_notifications);
        assert!(!loaded.autostart_with_os);
        assert!(!loaded.start_minimized);
        assert_eq!(loaded.auto_away_minutes, -1);
        assert!(loaded.logging_enabled);
        assert!(!loaded.downloads_custom_mode);
        assert_eq!(loaded.downloads_dir, "");
        assert_eq!(loaded.auto_download_max_mb, 1);
        assert!(loaded.auto_download_line);
        assert!(loaded.auto_download_ticket);
        assert!(loaded.auto_download_personal);
        assert!(loaded.auto_download_group);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave2_settings_roundtrip_legacy_aliases_and_helpers() {
        let legacy_aliases = r#"{
            "autostart": true,
            "start_minimized": true,
            "enable_logging": false,
            "auto_dl_lines": false,
            "auto_dl_tickets": false,
            "auto_dl_p2p": false,
            "auto_dl_groups": false
        }"#;
        let parsed: UiSettings = serde_json::from_str(legacy_aliases).unwrap();
        assert!(parsed.autostart_with_os);
        assert!(parsed.start_minimized);
        assert!(!parsed.logging_enabled);
        assert!(!parsed.auto_download_line);
        assert!(!parsed.auto_download_ticket);
        assert!(!parsed.auto_download_personal);
        assert!(!parsed.auto_download_group);

        // Start-minimized decision matrix: hidden ONLY when autostart && start_minimized && --withOsStarted
        assert!(should_start_minimized_to_tray(&parsed, true));
        assert!(!should_start_minimized_to_tray(&parsed, false));
        let mut no_auto = parsed.clone();
        no_auto.autostart_with_os = false;
        assert!(!should_start_minimized_to_tray(&no_auto, true));

        // Auto-away and auto-download dropdown index roundtrips
        for (idx, (mins, _)) in AUTO_AWAY_OPTIONS.iter().enumerate() {
            assert_eq!(auto_away_minutes_to_index(*mins), idx as i32);
            assert_eq!(auto_away_index_to_minutes(idx as i32), *mins);
        }
        assert_eq!(auto_away_minutes_to_index(999), 0);

        for (idx, (mb, _)) in AUTO_DOWNLOAD_SIZE_OPTIONS.iter().enumerate() {
            assert_eq!(auto_download_max_mb_to_index(*mb), idx as i32);
            assert_eq!(auto_download_index_to_max_mb(idx as i32), *mb);
        }
        assert_eq!(auto_download_max_mb_to_index(999), 1);
    }
}
