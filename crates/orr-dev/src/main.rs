//! orr-dev — development supervisor (DESIGN §4.14).
//!
//! Watches sources and serializes rebuilds while the host keeps running:
//! - gameplay (`game/efw-game`): `cargo build -p efw-game`; the host hot-swaps the DLL.
//! - host/engine (`crates/`): `cargo build -p orr-host`; then `state/relaunch.request` makes the
//!   running host save its session, spawn the rebuilt binary and exit.
//! - shaders (`shaders/`): nothing to do here; the host watches and recompiles them itself.
//!
//! Debounced (250 ms of quiet) and single-flight: a build never overlaps another.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use orr_core::ProjectPaths;
use orr_platform::FileWatcher;

const DEBOUNCE: Duration = Duration::from_millis(250);
const POLL: Duration = Duration::from_millis(200);

fn build(root: &PathBuf, package: &str) -> bool {
    log::info!("building {package} ...");
    let start = Instant::now();
    let status = Command::new("cargo")
        .args(["build", "-p", package])
        .current_dir(root)
        .status();
    match status {
        Ok(s) if s.success() => {
            log::info!("{package} built in {:.1}s", start.elapsed().as_secs_f32());
            true
        }
        Ok(s) => {
            log::error!("{package} build failed ({s})");
            false
        }
        Err(e) => {
            log::error!("failed to run cargo: {e}");
            false
        }
    }
}

fn main() {
    orr_core::init_logging();
    let paths = ProjectPaths::discover();
    let root = paths.root.clone();
    paths.ensure_state_dirs();
    log::info!("orr-dev watching {}", root.display());

    let mut host_watch = FileWatcher::new(vec![root.join("crates")], &[".rs"]);
    let mut game_watch = FileWatcher::new(vec![root.join("game")], &[".rs"]);
    let mut shader_watch = FileWatcher::new(vec![root.join("shaders")], &[".slang"]);

    let mut host_dirty = false;
    let mut game_dirty = false;
    let mut last_change: Option<Instant> = None;

    loop {
        std::thread::sleep(POLL);
        let mut changed = false;
        if host_watch.changed() {
            host_dirty = true;
            changed = true;
        }
        if game_watch.changed() {
            game_dirty = true;
            changed = true;
        }
        if shader_watch.changed() {
            log::info!("shaders changed -> host will recompile and hot-swap pipelines");
        }
        if changed {
            last_change = Some(Instant::now());
        }

        let quiet = last_change
            .map(|t| t.elapsed() >= DEBOUNCE)
            .unwrap_or(false);
        if quiet && (host_dirty || game_dirty) {
            // Serialize: gameplay first (ABI may have changed), then the host.
            if game_dirty {
                game_dirty = false;
                let _ = build(&root, "efw-game");
            }
            if host_dirty {
                host_dirty = false;
                if build(&root, "orr-host") {
                    let req = paths.state_dir().join("relaunch.request");
                    if let Err(e) = std::fs::write(&req, b"1") {
                        log::error!("failed to write {}: {e}", req.display());
                    } else {
                        log::info!("host rebuilt -> asked the running host to relaunch");
                    }
                }
            }
            last_change = None;
        }
    }
}
