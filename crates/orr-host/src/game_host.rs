//! Gameplay cdylib host: versioned DLL copies, in-process hot swap, ABI checks (DESIGN §4.2, §4.11).
//!
//! The host owns the fixed state buffer and the `EfwGameApi`; the gameplay module is reloaded by
//! copying the freshly built DLL to a versioned filename (Windows keeps loaded files locked) and
//! calling `efw_game_create` on the new library while the old instance is destroyed afterwards.
//! Old libraries are kept loaded for the process lifetime: unloading a DLL whose code may still
//! be referenced is not worth the risk in a dev slice.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{anyhow, bail, Context, Result};
use libloading::Library;
use orr_game_api::*;

static AUDIO_EVENTS: Mutex<Vec<(u32, f32)>> = Mutex::new(Vec::new());

extern "C" fn host_log(_host: *mut c_void, level: u32, msg: *const u8, len: usize) {
    if msg.is_null() || len == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(msg, len) };
    let text = String::from_utf8_lossy(bytes);
    match level {
        4 => log::error!("[game] {text}"),
        3 => log::warn!("[game] {text}"),
        2 => log::info!("[game] {text}"),
        _ => log::debug!("[game] {text}"),
    }
}

extern "C" fn host_emit_audio(_host: *mut c_void, event: u32, value: f32) {
    if let Ok(mut q) = AUDIO_EVENTS.lock() {
        if q.len() < 64 {
            q.push((event, value));
        }
    }
}

struct LoadedModule {
    frame: GameFrameFn,
    destroy: GameDestroyFn,
    _lib: Library,
}

pub struct GameHost {
    state: Vec<u64>,
    module: Option<LoadedModule>,
    ctx: *mut c_void,
    kept: Vec<Library>,
    version: u32,
    state_dir: PathBuf,
    pub source: Option<PathBuf>,
    pub source_mtime: Option<SystemTime>,
    pub status: String,
    pub ok: bool,
}

impl GameHost {
    pub fn new(state_dir: PathBuf) -> Self {
        Self {
            state: vec![0u64; EFW_STATE_BYTES / 8],
            module: None,
            ctx: std::ptr::null_mut(),
            kept: Vec::new(),
            version: 0,
            state_dir,
            source: None,
            source_mtime: None,
            status: "no gameplay module".to_string(),
            ok: false,
        }
    }

    pub fn ready(&self) -> bool {
        self.module.is_some() && !self.ctx.is_null()
    }

    /// Locate the newest built gameplay DLL (release/debug target, dist, next to the exe).
    pub fn discover(root: &Path) -> Option<PathBuf> {
        let candidates = [
            root.join("target").join("release").join("efw_game.dll"),
            root.join("target").join("debug").join("efw_game.dll"),
            root.join("dist").join("efw_game.dll"),
            root.join("efw_game.dll"),
        ];
        candidates
            .into_iter()
            .filter_map(|p| {
                let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
                Some((m, p))
            })
            .max_by_key(|(m, _)| *m)
            .map(|(_, p)| p)
    }

    fn api() -> EfwGameApi {
        EfwGameApi {
            abi_version: EFW_ABI_VERSION,
            struct_size: std::mem::size_of::<EfwGameApi>() as u32,
            host: std::ptr::null_mut(),
            log: host_log,
            emit_audio: host_emit_audio,
        }
    }

    /// Load (or hot swap to) the gameplay DLL at `path`, restoring the state buffer contents.
    /// `initial` is only passed when a saved session exists: a default-valued session would
    /// override the gameplay's own start pose (yaw 0, headlights off, ...).
    pub fn load(&mut self, path: &Path, initial: Option<&EfwSession>) -> Result<()> {
        self.version += 1;
        let game_dir = self.state_dir.join("game");
        std::fs::create_dir_all(&game_dir)
            .with_context(|| format!("create {}", game_dir.display()))?;
        let copy = game_dir.join(format!("efw_game_{}.dll", self.version));
        std::fs::copy(path, &copy)
            .with_context(|| format!("copy {} -> {}", path.display(), copy.display()))?;

        let lib =
            unsafe { Library::new(&copy) }.with_context(|| format!("load {}", copy.display()))?;
        let abi_version = {
            let sym: libloading::Symbol<extern "C" fn() -> u32> =
                unsafe { lib.get(b"efw_game_abi_version") }?;
            sym()
        };
        if abi_version != EFW_ABI_VERSION {
            bail!("gameplay ABI v{abi_version} does not match host v{EFW_ABI_VERSION}");
        }
        let (create, frame, destroy) = unsafe {
            let create: libloading::Symbol<GameCreateFn> = lib.get(b"efw_game_create")?;
            let frame: libloading::Symbol<GameFrameFn> = lib.get(b"efw_game_frame")?;
            let destroy: libloading::Symbol<GameDestroyFn> = lib.get(b"efw_game_destroy")?;
            (*create, *frame, *destroy)
        };

        let api = Self::api();
        let init_ptr = initial
            .map(|s| s as *const EfwSession)
            .unwrap_or(std::ptr::null());
        let new_ctx = unsafe {
            create(
                &api as *const EfwGameApi,
                self.state.as_mut_ptr() as *mut u8,
                EFW_STATE_BYTES,
                init_ptr,
            )
        };
        if new_ctx.is_null() {
            bail!("efw_game_create returned null (see log for the ABI/state error)");
        }

        let old = self.module.replace(LoadedModule {
            frame,
            destroy,
            _lib: lib,
        });
        if let Some(old) = old {
            if !self.ctx.is_null() {
                unsafe { (old.destroy)(self.ctx) };
            }
            // Keep the previous DLL mapped: old code pointers may linger in caches/threads.
            self.kept.push(old._lib);
        }
        self.ctx = new_ctx;
        self.source = Some(path.to_path_buf());
        self.source_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        self.status = format!(
            "{} (v{})",
            path.file_name().unwrap_or_default().to_string_lossy(),
            self.version
        );
        self.ok = true;
        log::info!(
            "gameplay module loaded: {} (instance {})",
            path.display(),
            self.version
        );
        Ok(())
    }

    /// Run one gameplay frame. Output is left untouched when no module is loaded.
    pub fn frame(&mut self, input: &EfwFrameInput, out: &mut EfwGameOutput) {
        let Some(m) = &self.module else { return };
        if self.ctx.is_null() {
            return;
        }
        unsafe { (m.frame)(self.ctx, input, out) };
    }

    /// Drain audio events emitted by gameplay (`EmitAudioFn`); currently informational.
    pub fn take_audio_events(&self) -> Vec<(u32, f32)> {
        match AUDIO_EVENTS.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => Vec::new(),
        }
    }

    pub fn destroy(&mut self) {
        if let (Some(m), ctx) = (&self.module, self.ctx) {
            if !ctx.is_null() {
                unsafe { (m.destroy)(ctx) };
            }
        }
        self.ctx = std::ptr::null_mut();
        self.ok = false;
    }
}

impl Drop for GameHost {
    fn drop(&mut self) {
        self.destroy();
        // `module` (and `kept`) drop here: process is exiting, no further calls into the DLL.
        self.module = None;
    }
}

/// Convenience for the relaunch path: describe why no gameplay module could be found.
pub fn missing_module_error(root: &Path) -> anyhow::Error {
    anyhow!(
        "no efw_game.dll found under {} (build with `cargo build -p efw-game`)",
        root.display()
    )
}
