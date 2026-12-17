<p align="center"><img src="docs/media/hero.svg" alt="EXTREME FISH WORLD: a toy submarine in an impossible aquarium" width="100%"></p>

<p align="center">
  <strong>a toy submarine in an impossible aquarium</strong><br/>
  pure Rust · raw Vulkan · Slang shaders · hot-swappable gameplay
</p>

---

**EXTREME FISH WORLD** is a generative golden-hour ocean sealed inside a 240 m glass
cylinder. You pilot **The Beetle**, a sleek yellow submarine, through sunlit swell,
crystal-clear walls and the bioluminescent hush below the waterline.

It runs on **OttersRustyEngine** (`orr`) — a from-scratch engine: raw Vulkan 1.3/1.4
through `ash` + `gpu-allocator` behind a small custom RHI, Slang shaders compiled to
SPIR-V, procedural everything (no binary assets), and gameplay living in a
hot-swappable cdylib behind a `#[repr(C)]` POD ABI. The engine has its own home:
[Otterdays/otters-rusty-engine](https://github.com/Otterdays/otters-rusty-engine).

## Quick start

**Requirements:** Windows 10/11, Rust 1.97+, a Vulkan 1.3+ driver.
The Slang toolchain lives in `tools/slang/` for the dev build; packaged builds run
cached SPIR-V.

```powershell
cargo run -p orr-host       # dev build (hot reload on in debug builds)
launch.bat                 # supervisor + host: rebuilds while you edit
dist\EFW.exe               # packaged build (no watchers)
```

Useful host flags:

| Flag | Effect |
|---|---|
| `--hot` / `--no-hot` | enable / disable shader + gameplay hot reload |
| `--dev` | start with the F1 dev overlay open |
| `--capture <png>` | render a frame to a PNG and exit |
| `--frames <n>` | run n frames then exit (with `--capture`: capture the last one) |
| `--mute` / `--no-audio` | start muted / disable audio |

## Controls

| Input | Action |
|---|---|
| `W` / `S` (or `Up` / `Down`) | forward / reverse thrust |
| `A` / `D` (or `Left` / `Right`) | yaw left / right |
| `Space` / `E` | ascend |
| `Ctrl` / `Q` | descend |
| `Shift` | boost |
| Mouse drag | orbit the chase camera |
| Wheel | camera distance |
| `C` | cockpit / chase camera toggle |
| `F` | headlights |
| `M` | sonar ping |
| `R` | reset the submarine pose |
| `H` | toggle the HUD |
| `F1` | dev overlay |
| `F11` | borderless fullscreen |
| `Esc` | release the mouse / quit |

## The world

- **Arena** — crystal-clear glass cylinder, radius 240 m, from +35 m to −120 m;
  water surface at `y = 0`. Beyond it the ocean continues to the horizon.
- **Ocean** — camera-centered radial clipmap, analytic Gerstner swell, two octaves of
  detail normals, crest foam, sky reflection, subsurface scattering, and a Snell's-window
  underside when you dive. Tier 0 targets 60 fps on an Intel N150 iGPU.
- **The Beetle** — procedural yellow submarine with a glass bow dome, spinning propeller,
  propeller bubbles and hull wake; arcade-floaty handling with neutral trim underwater.
- **Marine snow** drifts through the arena; fish arrive in M6.

## Architecture

<p align="center"><img src="docs/media/architecture.svg" alt="Architecture: host owns the GPU, gameplay is a hot-swappable cdylib" width="100%"></p>

The host owns every GPU object. Gameplay never touches Vulkan: each frame it receives a
POD input snapshot and writes a POD output (camera, sub, ocean, audio, HUD) into
host-owned memory, with `catch_unwind` and an ABI version check at the boundary.

| Crate | Role |
|---|---|
| `orr-core` | logging, project paths, frame clock, math |
| `orr-rhi` | Vulkan device, swapchain, frames, buffers/images |
| `orr-render` | frame graph, pipelines, meshes, UI batching, capture |
| `orr-shader` | Slang → SPIR-V compile + reload |
| `orr-platform` | file watcher, platform helpers |
| `orr-audio` | cpal output, realtime-safe procedural synth |
| `orr-ui` | egui dev overlay + diegetic HUD |
| `orr-game-api` | the POD host ↔ gameplay contract |
| `orr-host` | `efw` binary: window, loop, input, hot reload |
| `orr-dev` | rebuild supervisor |
| `game/efw-game` | gameplay cdylib (`efw_game.dll`) |

## Live engine

<p align="center"><img src="docs/media/live-reload.svg" alt="Live reload: shaders, gameplay and host rebuild paths" width="100%"></p>

- **Shaders:** edit `shaders/*.slang` → recompiled → all seven pipelines rebuilt and
  swapped atomically. A compile error keeps the last good pipeline and shows the error
  in the dev overlay.
- **Gameplay:** edit `game/efw-game` → `cargo build` → the DLL is copied to a versioned
  filename (Windows locks loaded DLLs) → the new instance is created on the same state
  buffer → the old instance is destroyed. No window restart, no GPU state touched.
- **Host/engine:** `orr-dev` rebuilds `orr-host`, drops `state/relaunch.request`, and the
  running host saves `state/session.toml`, spawns the new binary and exits.

## Tuning the water

Press `F1` while running (or launch with `--dev`) for live sliders over the whole ocean:
amplitude, swell, choppiness, ripple detail, foam, wave scale, wind, reflection,
sun glitter, hull wake, underwater turbidity and light shafts, plus
**Calm / Golden / Storm** presets. Everything updates at frame rate.

## Development

```powershell
cargo check --workspace            # everything
cargo test -p efw-game             # simulation tests (steering, trim, heading)
cargo build --release -p orr-host -p efw-game
.\target\debug\efw.exe --capture state\frame.png --frames 60 --no-audio
```

The packaged layout is `dist/EFW.exe` + `efw_game.dll` + `shaders/` + `spv/`.

## Design

[`DESIGN.md`](DESIGN.md) is the contract: vision, architecture, world spec, milestones
and the decision log. When in doubt, the doc wins; when the doc is wrong, fix the doc first.

## License

MIT OR Apache-2.0.
