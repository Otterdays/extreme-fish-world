//! orr-host / efw — EXTREME FISH WORLD host binary (DESIGN §4.2, §4.11, §7).
//!
//! Owns the window, Vulkan device, renderer, UI, audio and the hot-swappable gameplay module.
//! Every frame: gather input → run gameplay cdylib → apply dev overrides → audio → egui UI →
//! record + present one frame. Shaders and the gameplay DLL can be rebuilt while running.

mod game_host;
mod input;
mod session;

use std::path::PathBuf;

use anyhow::{Context, Result};
use orr_audio::AudioEngine;
use orr_core::{FrameClock, ProjectPaths};
use orr_game_api::*;
use orr_platform::FileWatcher;
use orr_render::{Renderer, ShaderBlobs, WaterTuning};
use orr_rhi::Gpu;
use orr_ui::{DevSettings, Ui, UiStatus};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use game_host::GameHost;
use input::InputState;

// ------------------------------------------------------------------ options

#[derive(Clone, Debug)]
struct Opts {
    hot: bool,
    capture: Option<PathBuf>,
    frames: Option<u64>,
    mute: bool,
    no_audio: bool,
    dev: bool,
}

impl Opts {
    fn parse() -> Self {
        let mut o = Self {
            hot: cfg!(debug_assertions),
            capture: None,
            frames: None,
            mute: false,
            no_audio: false,
            dev: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--hot" => o.hot = true,
                "--no-hot" => o.hot = false,
                "--mute" => o.mute = true,
                "--no-audio" => o.no_audio = true,
                "--dev" => o.dev = true,
                "--capture" => o.capture = args.next().map(PathBuf::from),
                "--frames" => o.frames = args.next().and_then(|v| v.parse().ok()),
                "--help" | "-h" => {
                    println!(
                        "EXTREME FISH WORLD\n\n\
                         usage: efw [options]\n\n\
                         --hot            enable shader + gameplay hot reload (default in dev builds)\n\
                         --no-hot         disable hot reload\n\
                         --dev            open with the F1 dev overlay visible\n\
                         --capture <png>  save a rendered frame to <png> and exit\n\
                         --frames <n>     run n frames then exit (with --capture: capture the last one)\n\
                         --mute           start with audio muted\n\
                         --no-audio       disable audio entirely\n"
                    );
                    std::process::exit(0);
                }
                other => log::warn!("unknown argument: {other}"),
            }
        }
        o
    }
}

// ------------------------------------------------------------------ app

struct App {
    opts: Opts,
    paths: ProjectPaths,
    args: Vec<String>,

    // Drop order matters: renderer (Vulkan objects) → gpu (device/allocator) → window (surface owner).
    renderer: Option<Renderer>,
    gpu: Option<Gpu>,
    window: Option<Window>,

    ui: Ui,
    settings: DevSettings,
    input: InputState,
    audio: AudioEngine,
    game: GameHost,

    /// Latest gameplay output (unmodified).
    output: EfwGameOutput,
    /// Session carried across host relaunches.
    session: EfwSession,
    /// True when `session` came from disk (or a live game), so it may seed a new gameplay instance.
    session_loaded: bool,

    clock: FrameClock,
    sim_time: f32,
    frames: u64,
    capture_at: u64,
    capture_done: bool,
    ping_count: u32,

    hot: bool,
    tick: u64,
    shader_watcher: Option<FileWatcher>,
    shader_status: String,
    shader_ok: bool,
    renderer_desc: String,
    last_ui_draws: u32,
    fullscreen: bool,
    scale_factor: f64,
}

impl App {
    fn new(opts: Opts, paths: ProjectPaths, args: Vec<String>) -> Self {
        let session_path = paths.state_dir().join("session.toml");
        let loaded_session = session::load(&session_path);
        let session_loaded = loaded_session.is_some();
        let session = loaded_session.unwrap_or_default();
        let audio = if opts.no_audio {
            AudioEngine::silent()
        } else {
            AudioEngine::start(opts.mute).unwrap_or_else(|e| {
                log::warn!("audio unavailable: {e}");
                AudioEngine::silent()
            })
        };
        let shader_watcher = FileWatcher::new(vec![paths.shaders_dir()], &["slang"]);
        let capture_at = opts.frames.map(|n| n.saturating_sub(1)).unwrap_or(20);
        let hot = opts.hot;
        let settings = DevSettings {
            show_dev: opts.dev,
            ..DevSettings::default()
        };
        let game = GameHost::new(paths.state_dir());
        if session.sub_pos != [0.0; 3] || session.sub_yaw != 0.0 {
            log::info!(
                "restored session: sub {:?} yaw {:.2} cam dist {:.1}",
                session.sub_pos,
                session.sub_yaw,
                session.cam_dist
            );
        }
        Self {
            opts,
            paths,
            args,
            renderer: None,
            gpu: None,
            window: None,
            ui: Ui::new(),
            settings,
            input: InputState::new(),
            audio,
            game,
            output: EfwGameOutput::default(),
            session,
            session_loaded,
            clock: FrameClock::new(),
            sim_time: 0.0,
            frames: 0,
            capture_at,
            capture_done: false,
            ping_count: 0,
            hot,
            tick: 0,
            shader_watcher: Some(shader_watcher),
            shader_status: "not compiled yet".to_string(),
            shader_ok: false,
            renderer_desc: String::new(),
            last_ui_draws: 0,
            fullscreen: false,
            scale_factor: 1.0,
        }
    }

    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        // Compile shaders before the window exists: Slang takes a moment, and a blank
        // white window during compilation is not a good first impression.
        let report = orr_shader::compile_all(&self.paths.root);
        let errors = report.errors();
        self.shader_ok = errors.is_empty();
        self.shader_status = if self.shader_ok {
            format!(
                "{}/{} stages compiled",
                report.ok_count(),
                orr_shader::STAGES.len()
            )
        } else {
            errors
                .first()
                .cloned()
                .unwrap_or_else(|| "shader compilation failed".into())
        };
        let blobs = ShaderBlobs::from_report(&report).context("shader blobs")?;

        let attrs = Window::default_attributes()
            .with_title("EXTREME FISH WORLD")
            .with_inner_size(PhysicalSize::new(1600u32, 900u32))
            .with_min_inner_size(PhysicalSize::new(960u32, 540u32))
            .with_window_icon(window_icon())
            .with_visible(false);
        let window = event_loop.create_window(attrs).context("create window")?;
        self.scale_factor = window.scale_factor();
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));

        let mut gpu = Gpu::new(&window, w, h).context("Vulkan init")?;
        let caps = &gpu.caps;
        let vram = if caps.vram_mb > 0 {
            format!(" | {} MB", caps.vram_mb)
        } else {
            String::new()
        };
        self.renderer_desc = format!(
            "{} | Vulkan {}.{}.{}{} | tier {}",
            caps.device_name,
            ash::vk::api_version_major(caps.api_version),
            ash::vk::api_version_minor(caps.api_version),
            ash::vk::api_version_patch(caps.api_version),
            vram,
            caps.tier
        );
        log::info!("{}", self.renderer_desc);

        let extent = gpu.swapchain_extent;
        let renderer = Renderer::new(&mut gpu, &blobs, extent).context("renderer init")?;
        window.set_visible(true);

        self.window = Some(window);
        self.gpu = Some(gpu);
        self.renderer = Some(renderer);

        if let Some(path) = GameHost::discover(&self.paths.root) {
            let initial = if self.session_loaded {
                Some(&self.session)
            } else {
                None
            };
            if let Err(e) = self.game.load(&path, initial) {
                log::error!("gameplay load failed: {e:#}");
                self.game.status = format!("load failed: {e}");
                self.game.ok = false;
            }
        } else {
            self.game.status = game_host::missing_module_error(&self.paths.root).to_string();
            log::warn!("{}", self.game.status);
        }
        Ok(())
    }

    fn toggle_fullscreen(&mut self) {
        let Some(w) = &self.window else { return };
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            w.set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else {
            w.set_fullscreen(None);
        }
    }

    fn save_session(&mut self) {
        let s = if self.game.ready() {
            self.output.session
        } else {
            self.session
        };
        if self.game.ready() {
            self.session = s;
        }
        self.session_loaded = self.session_loaded || self.game.ready();
        let path = self.paths.state_dir().join("session.toml");
        if let Err(e) = session::save(&path, &s) {
            log::warn!("session save failed: {e}");
        }
    }

    fn shutdown(&mut self) {
        log::debug!("shutdown: save session");
        self.save_session();
        log::debug!("shutdown: destroy gameplay");
        self.game.destroy();
        log::debug!("shutdown: stop audio");
        self.audio.stop();
        if let Some(gpu) = self.gpu.as_mut() {
            log::debug!("shutdown: wait idle");
            gpu.wait_idle();
            if let Some(renderer) = self.renderer.as_mut() {
                log::debug!("shutdown: release renderer resources");
                renderer.destroy(gpu);
            }
        }
        log::debug!("shutdown: done");
    }

    // -------------------------------------------------------------- frame

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let dt = self.clock.tick();
        let sim_dt = if self.settings.paused {
            0.0
        } else {
            dt * self.settings.time_scale
        };
        self.sim_time += sim_dt;

        let (ww, wh) = match &self.window {
            Some(w) => {
                let s = w.inner_size();
                (s.width.max(1), s.height.max(1))
            }
            None => return,
        };
        let ppp = (self.scale_factor as f32).clamp(0.5, 4.0);

        let ui_kb = self.ui.wants_keyboard();
        let ui_ptr = self.ui.wants_pointer();
        let input =
            self.input
                .build_frame_input(sim_dt, self.sim_time as f64, [ww, wh], ui_kb, ui_ptr);

        if self.game.ready() {
            self.game.frame(&input, &mut self.output);
        } else {
            self.output = fallback_output(self.sim_time);
        }
        for (event, value) in self.game.take_audio_events() {
            match event {
                2 => self.audio.splash(),
                other => log::debug!("game audio event {other} ({value})"),
            }
        }

        let mut render_out = self.output;
        apply_overrides(&mut render_out, &self.settings);

        self.audio.set_muted(self.settings.muted);
        self.audio.set_volume(self.settings.volume);
        let underwater = ((0.35 - render_out.camera.pos[1]) / 0.7).clamp(0.0, 1.0);
        self.audio
            .update(&render_out.audio, underwater, render_out.hud_depth);

        let status = self.build_status(ww, wh, ppp, dt);
        let ui_frame = self
            .ui
            .run(&status, &mut self.settings, self.input.take_ui_events());
        self.last_ui_draws = ui_frame.draws.len() as u32;

        let water = WaterTuning {
            reflection: self.settings.water_reflect,
            glitter: self.settings.water_glitter,
            detail: self.settings.ocean_detail,
            wake: self.settings.wake_strength,
            turbidity: self.settings.uw_turbidity,
            shafts: self.settings.uw_shafts,
            caustic: 1.0,
            swell: self.settings.ocean_swell,
        };

        let (Some(gpu), Some(renderer)) = (self.gpu.as_mut(), self.renderer.as_mut()) else {
            return;
        };
        if let Some(path) = &self.opts.capture {
            if !self.capture_done
                && self.frames == self.capture_at
                && !renderer.has_capture_request()
            {
                renderer.request_capture(path.clone());
            }
        }

        unsafe {
            match gpu.begin_frame() {
                Ok(Some(frame)) => {
                    if let Err(e) = renderer.render_frame(
                        gpu,
                        &frame,
                        &render_out,
                        &ui_frame,
                        self.sim_time,
                        &water,
                    ) {
                        log::error!("render frame failed: {e:#}");
                    }
                    if let Err(e) = gpu.end_frame(frame) {
                        log::error!("present failed: {e:#}");
                    }
                    match renderer.take_capture(gpu) {
                        Ok(Some(path)) => {
                            self.capture_done = true;
                            log::info!("capture saved: {}", path.display());
                        }
                        Ok(None) => {}
                        Err(e) => log::error!("capture failed: {e:#}"),
                    }
                }
                Ok(None) => {}
                Err(e) => log::error!("begin_frame failed: {e:#}"),
            }
        }

        self.frames += 1;
        if self.frames % 300 == 0 {
            self.save_session();
        }

        let frames_done = match self.opts.frames {
            Some(max) => self.frames >= max,
            None => false,
        };
        let capture_done = self.opts.capture.is_none() || self.capture_done;
        if (frames_done && capture_done)
            || (self.opts.frames.is_none() && self.opts.capture.is_some() && capture_done)
        {
            event_loop.exit();
        }
    }

    fn build_status(&self, ww: u32, wh: u32, ppp: f32, dt: f32) -> UiStatus {
        let out = &self.output;
        let extent = self
            .gpu
            .as_ref()
            .map(|g| [g.swapchain_extent.width, g.swapchain_extent.height])
            .unwrap_or([ww, wh]);
        let (passes, tris) = self.renderer.as_ref().map(|r| r.stats()).unwrap_or((0, 0));
        let audio_status = if self.audio.available() {
            format!(
                "{} | {:.0}%{}",
                self.audio.device_name(),
                self.audio.volume() * 100.0,
                if self.audio.muted() { " (muted)" } else { "" }
            )
        } else {
            "disabled".to_string()
        };
        UiStatus {
            window_size: [ww, wh],
            pixels_per_point: ppp,
            time: self.clock.elapsed(),
            dt,
            fps: self.clock.fps_smoothed,
            frame_ms: dt * 1000.0,
            extent,
            renderer: self.renderer_desc.clone(),
            shader_status: self.shader_status.clone(),
            shader_ok: self.shader_ok,
            game_status: self.game.status.clone(),
            game_ok: self.game.ok,
            audio_status,
            audio_rms: self.audio.rms(),
            hot_enabled: self.hot,
            depth: out.hud_depth,
            speed: out.hud_speed,
            heading: out.hud_heading,
            sonar: out.hud_sonar,
            boost: out.sub.boost,
            throttle: out.sub.throttle,
            cockpit: out.flags & 2 != 0,
            headlights: out.flags & 1 != 0,
            camera_pos: out.camera.pos,
            sub_pos: out.sub.pos,
            ocean_time: out.ocean.time,
            draw_calls: passes + self.last_ui_draws,
            triangles: tris,
            pings: self.ping_count,
        }
    }

    // -------------------------------------------------------------- hot reload

    fn poll_hot_reload(&mut self, event_loop: &ActiveEventLoop) {
        if !self.hot {
            return;
        }
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 15 == 0 {
            let changed = self
                .shader_watcher
                .as_mut()
                .map(|w| w.changed())
                .unwrap_or(false);
            if changed {
                self.reload_shaders();
            }
        }
        if self.tick % 20 == 0 {
            self.poll_game_reload();
        }
        if self.tick % 30 == 0 {
            self.check_relaunch(event_loop);
        }
    }

    fn reload_shaders(&mut self) {
        let report = orr_shader::compile_all_strict(&self.paths.root);
        let errors = report.errors();
        if !errors.is_empty() {
            self.shader_ok = false;
            self.shader_status = errors
                .first()
                .cloned()
                .unwrap_or_else(|| "shader compilation failed".into())
                .lines()
                .next()
                .unwrap_or("shader error")
                .to_string();
            log::warn!("shader reload failed:\n{}", errors.join("\n"));
            return;
        }
        let blobs = match ShaderBlobs::from_report(&report) {
            Ok(b) => b,
            Err(e) => {
                self.shader_ok = false;
                self.shader_status = e.to_string();
                return;
            }
        };
        let (Some(gpu), Some(renderer)) = (self.gpu.as_mut(), self.renderer.as_mut()) else {
            return;
        };
        // Pipelines in flight may still be referenced by the last submission.
        gpu.wait_idle();
        match renderer.reload_shaders(gpu, &blobs) {
            Ok(()) => {
                self.shader_ok = true;
                self.shader_status = format!(
                    "{}/{} stages live",
                    report.ok_count(),
                    orr_shader::STAGES.len()
                );
                log::info!(
                    "shaders hot-reloaded ({}/{} stages)",
                    report.ok_count(),
                    orr_shader::STAGES.len()
                );
            }
            Err(e) => {
                self.shader_ok = false;
                self.shader_status = format!("pipeline rebuild failed: {e}");
                log::error!("shader reload failed: {e:#}");
            }
        }
    }

    fn poll_game_reload(&mut self) {
        let Some(path) = GameHost::discover(&self.paths.root) else {
            return;
        };
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime.is_none() || mtime == self.game.source_mtime {
            return;
        }
        log::info!("gameplay DLL changed -> hot swap ({})", path.display());
        let initial = if self.session_loaded {
            Some(self.output.session)
        } else {
            None
        };
        if let Err(e) = self.game.load(&path, initial.as_ref()) {
            log::error!("gameplay hot reload failed: {e:#}");
            self.game.ok = false;
            self.game.status = format!("reload failed: {e}");
        }
    }

    fn check_relaunch(&mut self, event_loop: &ActiveEventLoop) {
        let req = self.paths.state_dir().join("relaunch.request");
        if !req.exists() {
            return;
        }
        let _ = std::fs::remove_file(&req);
        log::info!("host rebuild requested -> saving session and relaunching");
        self.save_session();
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("efw.exe"));
        let args = self.args.get(1..).unwrap_or(&[]);
        match std::process::Command::new(&exe).args(args).spawn() {
            Ok(child) => {
                log::info!("relaunched {} (pid {})", exe.display(), child.id());
                event_loop.exit();
            }
            Err(e) => log::error!("relaunch failed: {e}"),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);
        if self.window.is_some() {
            return;
        }
        if let Err(e) = self.init(event_loop) {
            log::error!("initialization failed: {e:#}");
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                if let Some(gpu) = &mut self.gpu {
                    if gpu.swapchain_extent.width == size.width
                        && gpu.swapchain_extent.height == size.height
                    {
                        return;
                    }
                    if let Err(e) = gpu.recreate_swapchain(size.width, size.height) {
                        log::error!("swapchain resize failed: {e:#}");
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor
            }
            WindowEvent::Focused(focused) => self.input.focused(focused),
            WindowEvent::ModifiersChanged(m) => self.input.modifiers_changed(m.state()),
            WindowEvent::CursorMoved { position, .. } => {
                self.input.cursor_moved(position.x, position.y)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let pressed = state == ElementState::Pressed;
                let allow = !self.ui.wants_pointer();
                self.input.mouse_button(true, pressed, allow);
                if let Some(w) = &self.window {
                    let _ = w.set_cursor_visible(!self.input.left_down);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.input.wheel(lines);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let code = match &event.physical_key {
                    PhysicalKey::Code(c) => Some(*c),
                    _ => None,
                };
                if pressed && !event.repeat {
                    match code {
                        Some(KeyCode::F11) => self.toggle_fullscreen(),
                        Some(KeyCode::F1) => self.settings.show_dev = !self.settings.show_dev,
                        Some(KeyCode::KeyH) => self.settings.show_hud = !self.settings.show_hud,
                        Some(KeyCode::Escape) => {
                            if self.input.left_down {
                                self.input.release_all();
                                if let Some(w) = &self.window {
                                    let _ = w.set_cursor_visible(true);
                                }
                            } else {
                                event_loop.exit();
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(code) = code {
                    self.input
                        .key(code, pressed, event.repeat, event.text.as_deref());
                    if pressed && !event.repeat && code == KeyCode::KeyM {
                        self.ping_count = self.ping_count.wrapping_add(1);
                    }
                }
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta } = event {
            self.input.raw_motion(delta.0, delta.1);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            self.poll_hot_reload(event_loop);
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.shutdown();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Idempotent: `exiting` usually ran already, but this guarantees cleanup on error paths.
        self.shutdown();
    }
}

// ------------------------------------------------------------------ helpers

/// Stand-in output when no gameplay module is loaded: static camera looking at the start pose.
fn fallback_output(t: f32) -> EfwGameOutput {
    let mut o = EfwGameOutput::default();
    o.camera.pos = [0.0, 7.0, 80.0];
    o.camera.forward = [0.0, -0.12, -1.0];
    o.camera.up = [0.0, 1.0, 0.0];
    o.camera.fov_y = 62f32.to_radians();
    o.camera.exposure = 1.0;
    o.sub.pos = [0.0, 1.9, 55.0];
    o.sub.right = [1.0, 0.0, 0.0];
    o.sub.up = [0.0, 1.0, 0.0];
    o.sub.forward = [0.0, 0.0, -1.0];
    o.sub.headlights = 1.0;
    o.ocean.time = t;
    o.ocean.amplitude = 1.0;
    o.ocean.choppiness = 1.0;
    o.ocean.foam = 1.0;
    o.ocean.wave_scale = 1.0;
    o.ocean.swell = 1.0;
    o.hud_heading = 180.0;
    o
}

/// Dev-overlay tuning applied to a copy of the gameplay output before rendering.
fn apply_overrides(out: &mut EfwGameOutput, s: &DevSettings) {
    out.camera.exposure = (out.camera.exposure * s.exposure_mul).clamp(0.05, 8.0);
    out.ocean.amplitude *= s.ocean_amp;
    out.ocean.choppiness *= s.ocean_chop;
    out.ocean.foam *= s.ocean_foam;
    out.ocean.wave_scale *= s.wave_scale;
    out.ocean.wind_angle += s.wind_offset_deg.to_radians();
}

/// Tiny procedural window/taskbar icon: golden submarine over a deep-sea disc.
fn window_icon() -> Option<winit::window::Icon> {
    const N: u32 = 64;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let fx = (x as f32 + 0.5) / N as f32;
            let fy = (y as f32 + 0.5) / N as f32;
            let dx = fx - 0.5;
            let dy = fy - 0.5;
            let r = (dx * dx + dy * dy).sqrt();
            if r > 0.48 {
                continue; // rounded transparent corners
            }
            // Deep-sea disc, lighter towards the bottom.
            let t = fy.clamp(0.0, 1.0);
            let mut c = [
                (8.0 + 14.0 * t) as u8,
                (30.0 + 44.0 * t) as u8,
                (42.0 + 46.0 * t) as u8,
                255,
            ];
            if (fy - 0.34).abs() < 0.012 {
                c = [47, 163, 166, 255]; // waterline
            }
            // Hull: yellow ellipse.
            let ex = (fx - 0.47) / 0.30;
            let ey = (fy - 0.55) / 0.13;
            if ex * ex + ey * ey <= 1.0 {
                let shade = 1.0 - 0.22 * ey.max(0.0);
                c = [
                    (244.0 * shade) as u8,
                    (192.0 * shade) as u8,
                    (34.0 * shade) as u8,
                    255,
                ];
                // Cockpit dome.
                let dx2 = (fx - 0.47) / 0.10;
                let dy2 = (fy - 0.44) / 0.08;
                if dx2 * dx2 + dy2 * dy2 <= 1.0 {
                    c = [126, 224, 255, 255];
                }
            }
            // Tail fin.
            let fx2 = (fx - 0.76) / 0.055;
            let fy2 = (fy - 0.55) / 0.16;
            if fx2 * fx2 + fy2 * fy2 <= 1.0 {
                c = [244, 192, 34, 255];
            }
            let i = ((y * N + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        }
    }
    winit::window::Icon::from_rgba(rgba, N, N).ok()
}

fn main() -> Result<()> {
    orr_core::init_logging();
    let opts = Opts::parse();
    let args: Vec<String> = std::env::args().collect();
    let paths = ProjectPaths::discover();
    paths.ensure_state_dirs();
    log::info!("project root: {}", paths.root.display());

    let event_loop = EventLoop::new().context("event loop")?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(opts, paths, args);
    event_loop.run_app(&mut app).context("event loop run")?;
    Ok(())
}
