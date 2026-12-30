use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use slint::ComponentHandle;
use tracing::warn;

use crate::settings::RequestedRenderer;
use crate::MainWindow;

pub(crate) struct CliArgs {
    pub(crate) demo: bool,
    pub(crate) smoke_check: bool,
    pub(crate) with_os_started: bool,
    pub(crate) db_path: Option<PathBuf>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) maximized: bool,
    pub(crate) renderer: Option<String>,
    pub(crate) theme: Option<String>,
    pub(crate) scheme: Option<String>,
    pub(crate) simulate_gpu_fail: bool,
    pub(crate) scene: Option<String>,
    pub(crate) bench_scenario: Option<String>,
    pub(crate) bench_duration: u64,
    pub(crate) ready_file: Option<PathBuf>,
    pub(crate) metrics_out: Option<PathBuf>,
}

pub(crate) fn parse_args() -> CliArgs {
    let mut out = CliArgs {
        demo: false,
        smoke_check: false,
        with_os_started: false,
        db_path: None,
        width: 1280,
        height: 800,
        maximized: false,
        renderer: None,
        theme: None,
        scheme: None,
        simulate_gpu_fail: false,
        scene: None,
        bench_scenario: None,
        bench_duration: 36,
        ready_file: None,
        metrics_out: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--demo" => out.demo = true,
            "--smoke-check" => out.smoke_check = true,
            "--withOsStarted" | "--with-os-started" => out.with_os_started = true,
            "--maximized" => out.maximized = true,
            "--simulate-gpu-fail" => out.simulate_gpu_fail = true,
            "--renderer" => {
                if let Some(v) = it.next() {
                    out.renderer = Some(v);
                }
            }
            "--theme" => {
                if let Some(v) = it.next() {
                    out.theme = Some(v);
                }
            }
            "--scheme" => {
                if let Some(v) = it.next() {
                    out.scheme = Some(v);
                }
            }
            "--db" => {
                if let Some(p) = it.next() {
                    out.db_path = Some(PathBuf::from(p));
                }
            }
            "--scene" => {
                if let Some(s) = it.next() {
                    out.scene = Some(s);
                }
            }
            "--bench-scenario" => {
                if let Some(s) = it.next() {
                    out.bench_scenario = Some(s);
                }
            }
            "--bench-duration" => {
                if let Some(v) = it.next().and_then(|s| s.parse::<u64>().ok()) {
                    out.bench_duration = v.max(5);
                }
            }
            "--ready-file" => {
                if let Some(p) = it.next() {
                    out.ready_file = Some(PathBuf::from(p));
                }
            }
            "--metrics-out" => {
                if let Some(p) = it.next() {
                    out.metrics_out = Some(PathBuf::from(p));
                }
            }
            "--width" => {
                if let Some(v) = it.next().and_then(|s| s.parse::<u32>().ok()) {
                    out.width = v.max(741);
                }
            }
            "--height" => {
                if let Some(v) = it.next().and_then(|s| s.parse::<u32>().ok()) {
                    out.height = v.max(644);
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Default)]
pub(crate) struct FrameStats {
    active: bool,
    started_at: Option<Instant>,
    redraw_start: Option<Instant>,
    frame_times_ms: Vec<f64>,
    ended_at: Option<Instant>,
}

impl FrameStats {
    pub(crate) fn start(&mut self) {
        self.active = true;
        self.started_at = Some(Instant::now());
        self.redraw_start = None;
        self.frame_times_ms.clear();
        self.ended_at = None;
    }

    pub(crate) fn on_redraw_begin(&mut self) {
        if self.active {
            self.redraw_start = Some(Instant::now());
        }
    }

    fn on_about_to_wait(&mut self) {
        if self.active {
            if let Some(t0) = self.redraw_start.take() {
                self.frame_times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }

    pub(crate) fn finish_json(&mut self, renderer_label: &str, scenario: &str) -> String {
        self.active = false;
        let end = Instant::now();
        self.ended_at = Some(end);
        let elapsed_s = self
            .started_at
            .map(|t| (end - t).as_secs_f64().max(0.001))
            .unwrap_or(1.0);
        let count = self.frame_times_ms.len();
        let fps = count as f64 / elapsed_s;
        let (avg_ms, p95_ms) = if count == 0 {
            (0.0, 0.0)
        } else {
            let sum: f64 = self.frame_times_ms.iter().sum();
            let avg = sum / count as f64;
            let mut sorted = self.frame_times_ms.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let idx = (((count as f64) * 0.95).ceil() as usize)
                .saturating_sub(1)
                .min(count - 1);
            (avg, sorted[idx])
        };
        serde_json::json!({
            "renderer": renderer_label,
            "scenario": scenario,
            "elapsed_s": (elapsed_s * 100.0).round() / 100.0,
            "frames": count,
            "fps": (fps * 100.0).round() / 100.0,
            "frame_avg_ms": (avg_ms * 100.0).round() / 100.0,
            "frame_p95_ms": (p95_ms * 100.0).round() / 100.0
        })
        .to_string()
    }
}

struct FrameTimingHandler {
    stats: Arc<Mutex<FrameStats>>,
}

impl slint::winit_030::CustomApplicationHandler for FrameTimingHandler {
    fn about_to_wait(
        &mut self,
        _event_loop: &slint::winit_030::winit::event_loop::ActiveEventLoop,
    ) -> slint::winit_030::EventResult {
        if let Ok(mut s) = self.stats.lock() {
            s.on_about_to_wait();
        }
        slint::winit_030::EventResult::Propagate
    }
}

#[cfg(windows)]
fn probe_opengl_dll() -> Result<(), String> {
    extern "system" {
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut core::ffi::c_void;
        fn FreeLibrary(h_lib_module: *mut core::ffi::c_void) -> i32;
    }
    let name: Vec<u16> = "opengl32.dll\0".encode_utf16().collect();
    let h = unsafe { LoadLibraryW(name.as_ptr()) };
    if h.is_null() {
        Err("opengl32.dll failed to load".to_string())
    } else {
        unsafe {
            FreeLibrary(h);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
fn probe_opengl_dll() -> Result<(), String> {
    Ok(())
}

pub(crate) fn select_backend_with_fallback(
    requested: RequestedRenderer,
    simulate_gpu_fail: bool,
    maximized: bool,
    frame_stats: Arc<Mutex<FrameStats>>,
) -> Result<&'static str, Box<dyn std::error::Error>> {
    let mut effective = requested;
    let sim_env = std::env::var("CONNECT_SIMULATE_GPU_FAIL")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if effective == RequestedRenderer::Gpu {
        if simulate_gpu_fail || sim_env {
            warn!("GPU (femtovg) renderer unavailable: simulated failure; falling back to software renderer");
            effective = RequestedRenderer::Software;
        } else if let Err(reason) = probe_opengl_dll() {
            warn!(reason = %reason, "GPU (femtovg) renderer unavailable; falling back to software renderer");
            effective = RequestedRenderer::Software;
        }
    }

    let mut selector = slint::BackendSelector::new()
        .with_winit_custom_application_handler(FrameTimingHandler { stats: frame_stats });

    if maximized {
        selector = selector.with_winit_window_attributes_hook(|attrs| attrs.with_maximized(true));
    }

    let hint = match effective {
        RequestedRenderer::Software => {
            selector = selector
                .backend_name("winit".to_string())
                .renderer_name("software".to_string());
            "software"
        }
        RequestedRenderer::Gpu => {
            // Do NOT call require_opengl() so i-slint-backend-winit can fall back to
            // WinitSoftwareRenderer automatically if GlutinFemtoVGRenderer::new_suspended fails.
            selector = selector
                .backend_name("winit".to_string())
                .renderer_name("femtovg".to_string());
            "gpu (femtovg)"
        }
        RequestedRenderer::RespectSlintEnv => "env",
    };

    if let Err(e) = selector.select() {
        if effective == RequestedRenderer::Gpu {
            warn!(error = %e, "Failed to select GPU backend; falling back to software");
            slint::BackendSelector::new()
                .backend_name("winit".to_string())
                .renderer_name("software".to_string())
                .select()?;
            return Ok("software (fallback)");
        }
        return Err(e.into());
    }
    Ok(hint)
}

pub(crate) fn detect_active_renderer(ui: &MainWindow, requested: RequestedRenderer) -> &'static str {
    // set_rendering_notifier returns Ok(()) on GPU backends (femtovg/skia) and Unsupported on software.
    let gpu_active = ui.window().set_rendering_notifier(|_, _| {}).is_ok();
    if gpu_active {
        "gpu (femtovg)"
    } else if requested == RequestedRenderer::Gpu {
        warn!("Requested GPU (femtovg) renderer fell back to software renderer at window creation");
        "software (fallback)"
    } else {
        "software"
    }
}

pub(crate) fn reexec_with_software_fallback() -> bool {
    if std::env::var("CONNECT_FALLBACK_REEXEC").is_ok() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut new_args: Vec<String> = Vec::new();
    let mut skip_next = false;
    for arg in std::env::args().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--renderer" {
            skip_next = true;
            continue;
        }
        new_args.push(arg);
    }
    new_args.push("--renderer".to_string());
    new_args.push("software".to_string());
    std::process::Command::new(exe)
        .args(new_args)
        .env("CONNECT_FALLBACK_REEXEC", "1")
        .spawn()
        .is_ok()
}

pub(crate) fn write_ready_file(path: &Option<PathBuf>) {
    if let Some(ref p) = path {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(p, "ready");
    }
}

pub(crate) fn write_metrics_file(path: &Option<PathBuf>, json: &str) {
    if let Some(ref p) = path {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(p, json);
    }
}

