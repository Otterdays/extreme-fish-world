# EXTREME FISH WORLD — Central Design Document

**Engine:** OttersRustyEngine (`orr`)
**Doc version:** 0.1 — Architecture Locked
**Date:** 2026-12-16
**Status:** Canonical. This file is the single source of truth. Architecture changes land here **before** code.

---

## 0. Doc Discipline

1. `DESIGN.md` is updated **before** any architectural code change. No exceptions.
2. Decisions are recorded in the Decision Log (§12) with date, choice, and consequence.
3. Milestones (§9) have acceptance criteria. A milestone is not "done" until they pass.
4. Open questions live in §13. Do not silently invent answers; add them here.
5. Code comments cite section numbers (e.g. `// DESIGN §4.6`).

---

## 1. Vision & Pillars

**EXTREME FISH WORLD** is a dreamlike, generative ocean you can pilot a yellow submarine through — a love letter to *Abzû*, *Subnautica*, *Journey*, and the Beatles' *Yellow Submarine*, running on a from-scratch Rust engine.

For now the world is **pure ocean**: no island, no land, just open water inside a **glass-walled arena** — a vast cylindrical aquarium floating in an infinite sea. Later the glass comes down and the ocean becomes truly endless.

### Pillars

| # | Pillar | What it means in practice |
|---|--------|---------------------------|
| 1 | **Water is the star** | The ocean is not a texture. It is simulated, lit, and reacted to. Every frame must earn the word "beautiful". |
| 2 | **Toy-like wonder** | The submarine is a bright yellow toy with glowing portholes. Physics is soft and forgiving. No grimdark. |
| 3 | **Generated, not authored** | Waves, clouds, foam, caustics, fish, and weather are procedural and seeded. Small download, infinite variety. |
| 4 | **Mega-engine craft** | OttersRustyEngine is a real engine: explicit Vulkan RHI, render graph, hot reload, profiler, tiers. No shortcuts hidden behind a framework. |
| 5 | **Instant feedback** | Change a shader → see it now. Change gameplay → see it now. Launch from the Desktop, always. |

---

## 2. Player Fantasy & Loop (v1)

You are the pilot of a small yellow submarine, alone in a glass-walled sea.

- Free roam inside the arena, above and below the surface.
- The waterline is a real, permeable boundary: the camera and submarine cross it, and the whole post-processing stack blends between "above" and "underwater".
- The glass wall is visible from both sides: sky-reflecting from above, deep-blue and rim-lit from below.
- Ambient life (fish, plankton, bubbles) arrives in M6; v1 ships with volumetric light shafts, marine snow, and bubbles from the propeller.

**Core verbs:** move, ascend/descend, boost, look, lights on/off, sonar ping.

---

## 3. Locked Technical Decisions

These were explicitly chosen by the project owner. Do not revisit without a Decision Log entry.

| Area | Decision | Rationale / Consequence |
|------|----------|--------------------------|
| **Shading language** | **Slang → SPIR-V**, hot-reloaded through the Slang compiler (CLI `slangc` first, compiler API next) | One shader source for Vulkan now, DX12/Metal later. Slang gives generics, modules, and first-class reflection. |
| **Graphics API** | **Raw Vulkan 1.3/1.4 via `ash` + `gpu-allocator`**, behind a thin zero-overhead custom RHI | Total control of barriers, memory, and queues. DX12/Metal backends added later **without rewriting shaders**. |
| **Rendering model** | GPU-driven: bindless descriptors / descriptor buffers, `VK_KHR_dynamic_rendering`, `VK_EXT_mesh_shader` where present, buffer device address, async compute + transfer, timeline semaphores, transient memory aliasing | Min-spec N150 has no mesh shaders → clipmap/indirect fallback is mandatory, not optional. |
| **Languages** | **Pure Rust only** — engine, tools, cooker, gameplay. No Lua, no TypeScript, no Python in the product. | Zero GC, zero FFI tax, SIMD/parallel asset builds, one toolchain. |
| **Hot reload** | **Both**: in-process gameplay cdylib hot-swap **and** instant shader/asset hot-reload. Auto-relaunch with saved state only when the host/RHI changes. | Seamless iteration. GPU state survives gameplay reloads. |
| **Gameplay isolation** | Gameplay/scene logic in a **cdylib** behind a strict `#[repr(C)]` POD API table + versioned state pointer. No Rust-ABI types across the boundary. | Reloadable at native speed; future WASM/Luau modding can attach at the same boundary. |
| **Windows DLL safety** | Copy `game.dll` to a **versioned temp filename** before `LoadLibrary`; unload the old module after the swap. | Windows never locks the build output; rebuilds never fail with "file in use". |
| **UI** | Split layers: **egui** strictly for dev/debug/profiler overlays (feature-gated out of shipping); **custom retained-mode SDF + MSDF text UI** backed by **taffy** for shipping menus and diegetic cockpit displays. | Fast iteration where it matters; total art direction where players look. |
| **Audio** | **cpal**, real-time-safe from day one: no allocation and no mutex on the audio callback, `rtrb` SPSC command ring, block-based SIMD DSP graph. Procedural synthesis (hum, sonar, cavitation), depth-driven low-pass/reverb. HRTF + occlusion later. | AAA audio-thread discipline, zero licensing. |
| **Performance** | Hardware-scalable pipeline with runtime Vulkan capability detection. **Intel N150 (24 EU Xe-LP, no HW RT, no mesh shaders) = locked 60 fps min-spec.** Scales to 4K/120+ on discrete GPUs. | See §7. |
| **Asset strategy** | Procedural-first. Meshes, textures, and noise generated at boot or cooked offline by Rust tools. No third-party art dependency for v1. | Guarantees the game always runs from source. |
| **Launch UX** | `dist/EFW.exe` + Desktop shortcut **and** `launch.bat` (dev/hot-reload mode). | "Double-click and play" is a product requirement. |

### Engine naming

- Product: **EXTREME FISH WORLD** (`efw`)
- Engine: **OttersRustyEngine** (`orr`)
- Crates use the `orr-` prefix; game crates use `efw-`.

---

## 4. System Architecture

### 4.1 Process & crate graph

```
┌──────────────────────────────────────────────────────────────────────┐
│  EFW.exe  (host process)                                            │
│  owns: window, Vulkan instance/device/swapchain, arenas, audio dev  │
│  ┌────────────────┐  ┌────────────────┐  ┌───────────────────────┐ │
│  │ orr-platform   │  │ orr-rhi        │  │ orr-render            │ │
│  │ winit + input  │→ │ ash + gpu-alloc│→ │ render graph, passes  │ │
│  └────────────────┘  └────────────────┘  └───────────────────────┘ │
│         │                    ▲                     ▲               │
│         ▼                    │                     │               │
│  ┌────────────────┐  ┌───────┴────────┐  ┌─────────┴─────────────┐ │
│  │ orr-audio      │  │ orr-shader     │  │ orr-ui (egui dev)     │ │
│  │ cpal + rtrb    │  │ Slang compile  │  │ SDF/MSDF (shipping)   │ │
│  └────────────────┘  └────────────────┘  └───────────────────────┘ │
│         ▲                                                          │
│         │  POD ABI (orr-game-api)                                  │
│  ┌──────┴───────────────────────────────────────────────────────┐  │
│  │ efw_game.dll  (hot-swappable)                                │  │
│  │ gameplay, camera, submarine, ocean params, audio events      │  │
│  └──────────────────────────────────────────────────────────────┘  │
│  ┌────────────────┐                                                │
│  │ orr-dev        │  file watcher + rebuild/relaunch supervisor    │
│  └────────────────┘                                                │
└──────────────────────────────────────────────────────────────────────┘
```

```
EXTREME-FISH-WORLD/                    # game repo (this one)
├─ Cargo.toml                 # workspace: host, supervisor, gameplay
├─ DESIGN.md                  # this file (canonical)
├─ README.md                  # pitch + 3 SVG diagrams
├─ launch.bat                 # dev launch: build + hot-reload supervisor
├─ .cargo/config.toml         # LOCAL ONLY (gitignored): path-overrides the engine checkout
├─ dist/                      # EFW.exe, efw_game.dll, shaders/ (shipping)
├─ crates/
│  ├─ orr-dev/                # dev supervisor binary
│  └─ orr-host/               # main host binary (EFW.exe)
├─ game/
│  └─ efw-game/               # cdylib: gameplay + scene
├─ shaders/
│  ├─ common.slang            # shared structs, noise, BRDF helpers
│  ├─ sky.slang
│  ├─ ocean.slang
│  ├─ glass.slang
│  ├─ submarine.slang
│  ├─ particles.slang
│  ├─ post.slang
│  └─ ui.slang
├─ assets/                    # generated/cooked; empty in v1
├─ tools/slang/               # pinned Slang toolchain
└─ docs/
   ├─ adr/                    # one ADR per irreversible decision
   └─ media/                  # README SVGs
```

The engine itself lives in its own public repository,
[`Otterdays/otters-rusty-engine`](https://github.com/Otterdays/otters-rusty-engine):
`orr-core`, `orr-game-api`, `orr-shader`, `orr-platform`, `orr-rhi`, `orr-render`,
`orr-audio` and `orr-ui`. The game consumes them as git dependencies; a local,
gitignored `.cargo/config.toml` patches them to a sibling checkout for instant edits.

### 4.2 Host ↔ game boundary (the contract)

The host owns everything GPU. The game never touches Vulkan. Each frame:

```
host: gather InputSnapshot ──► efw_game_frame(ctx, input, out)
game: simulate ──► writes GameOutput (POD: camera, sub, ocean, lights, flags)
host: validates + renders GameOutput
```

**Rules**

- All boundary types are `#[repr(C)]`, fixed-size, explicitly padded; no `String`, `Vec`, `Option`, or Rust enums.
- `EFW_ABI_VERSION` is checked on load; mismatch → refuse load, keep last good dll, surface a clear error.
- State memory is allocated **by the host** (fixed 1 MiB, zeroed once) and passed to the game. Reloads reuse the same memory → seamless continuity.
- `efw_game_frame` is wrapped in `catch_unwind` at the boundary; a panic disables the dll and shows a diagnostic overlay instead of killing the window.
- Audio and logging are callbacks in the API table, not shared globals.

Sketch (authoritative header lives in `orr-game-api`):

```rust
#[repr(C)]
pub struct EfwGameApi {
    pub abi_version: u32,
    pub struct_size: u32,
    pub host: *mut core::ffi::c_void,
    pub log: extern "C" fn(*mut c_void, u32, *const u8, usize),
    pub emit_audio: extern "C" fn(*mut c_void, *const EfwAudioEvent),
}

#[repr(C)]
pub struct EfwFrameInput {
    pub dt: f32,
    pub time: f64,
    pub keys: [u32; 4],       // bitset
    pub mouse_dx: f32,
    pub mouse_dy: f32,
    pub mouse_wheel: f32,
    pub viewport: [u32; 2],
}

#[repr(C)]
pub struct EfwGameOutput {
    pub camera: EfwCamera,
    pub sub: EfwSubmarine,
    pub ocean: EfwOceanParams,
    pub flags: u32,
}
```

### 4.3 Frame lifecycle

1. `winit` pumps events → `InputSnapshot`.
2. Game dll simulates → `GameOutput` (double-buffered POD).
3. Renderer builds a render graph from `GameOutput` + viewport.
4. Acquire swapchain image (timeline semaphore value = frame index).
5. Execute graph:
   - async compute queue: ocean spectrum/FFT (tier ≥ 1), particle update.
   - graphics queue: sky → opaque → transparent → post → UI.
6. Present; GPU timestamp queries feed the dynamic-resolution controller.
7. Audio callback (separate thread) drains commands queued by gameplay.

**CPU/GPU pacing:** 2 frames in flight, one timeline semaphore per frame, no `vkDeviceWaitIdle` in the loop. All per-frame data lives in a persistently mapped ring buffer indexed by frame slot.

### 4.4 RHI design

The RHI is intentionally small and Vulkan-shaped, but not leaky: DX12 maps 1:1 later.

| Concept | Backing |
|---|---|
| `Device` | instance, physical device selection (score by caps), logical device, 3 queues (graphics, compute, transfer), timeline semaphores |
| `Swapchain` | FIFO mailbox-capable, sRGB B8G8R8A8, HDR-ready (R16G16B16A16 optional later) |
| `Buffer` / `Image` | `gpu-allocator`, explicit usage, persistent mapping for uploads |
| `DescriptorHeap` | bindless: one global set, `VK_EXT_descriptor_indexing`, `PARTIALLY_BOUND` + `UPDATE_AFTER_BIND`; descriptor buffers when available |
| `Pipeline` | `VK_KHR_dynamic_rendering` (core 1.3), pipeline cache on disk, reflection-driven layouts from Slang |
| `CommandList` | pre-recorded per frame slot, reused; barriers via `VK_KHR_synchronization2` |
| `TransientAllocator` | per-frame linear allocator + image alias pool (depth, bloom chain, volumetrics) |
| `UploadRing` | 32 MiB mapped ring, fences per frame |

**Feature detection:** the device is created with a `Caps` struct. Every optional feature (mesh shader, descriptor buffer, timeline, float16, shader object, memory budget) is queried and logged once at startup. The renderer selects a tier from `Caps` (§7), never from hard-coded assumptions.

### 4.5 Render graph & passes

```
┌─ sky (fullscreen) ────────────────────────────────► HDR color
├─ opaque: ocean, submarine, glass (depth) ─────────► HDR color + depth
├─ transparent: bubbles, marine snow, glass rim ────► HDR color
├─ volumetrics: froxel light shafts, caustics ──────► half/quarter res
├─ post: underwater fog + absorption + god rays ────► HDR
├─ bloom chain (5 mips) ────────────────────────────► HDR
├─ tonemap (ACES-ish) + dither ─────────────────────► LDR
├─ upscale / TAAU (tier ≥ 1) ───────────────────────► swapchain
└─ UI (egui dev overlay, SDF/MSDF later) ───────────► swapchain
```

Passes are declared with explicit read/write resource sets; the graph inserts barriers, aliases transient memory, and records GPU timings per pass.

### 4.6 Ocean system

**Surface mesh:** camera-centered radial clipmap, 6 LOD rings, ~180k triangles on Tier 0, scaled up per tier. Skirt-free; normals from the wave function, not the mesh.

**Tier 0 (N150): analytic Gerstner**

- 8 directional Gerstner waves, wavelengths 8–90 m, amplitudes up to 1.2 m, steepness 0.7.
- Two octaves of procedural detail normals (value-noise derivative), animated.
- Foam: Jacobian fold test + crest noise, whitecaps only where steepness exceeds threshold.
- Shading: sky reflection via analytic environment, sun specular (GGX), Fresnel (Schlick), depth-based absorption color, subsurface scattering approximation on backlit crests.
- **No FFT, no mesh shaders, no SSR** on this tier.

**Tier 1+ (discrete GPU): GPU FFT cascades**

- JONSWAP spectrum, 3 cascades (small/medium/large), 256² each, complex spectrum precomputed at boot.
- Radix-2 inverse FFT in compute (horizontal + vertical passes), displacement + slope outputs in FP16.
- Async compute queue, double-buffered cascade textures.
- Foam accumulation from displacement Jacobian + persistence buffer.
- Mesh-shader ocean path when `VK_EXT_mesh_shader` exists; otherwise indirect clipmap.

**Waterline:** a screen-space test against `y = 0` drives the underwater post stack. Camera near the surface gets an animated meniscus band and refraction wobble.

**Live tuning:** the F1 overlay drives amplitude, swell, choppiness, ripple detail, foam, wave scale, wind, reflection, sun glitter, hull wake, underwater turbidity and sun shafts (`FrameData.water` / `water2`), so the ocean can be dialed in while the game runs.

**Arena boundary:** the glass wall (§4.8). Beyond it the ocean continues to the horizon — no island, ever.

### 4.7 Sky & atmosphere

Procedural analytic sky in one fullscreen pass:

- Rayleigh/Mie-style gradient tuned for a warm late-afternoon key (sun azimuth 35°, elevation 18°).
- Sun disk + limb glow; horizon haze band.
- Two layers of animated fBm clouds, wind-advected, soft-edged; no textures.
- Seamless environment approximation for water reflections (same function, cheap version).
- Underwater: sky is replaced by Snell's-window-style bright patch overhead plus depth falloff; god rays handled by volumetrics.

### 4.8 Glass wall

Cylinder, radius **240 m**, height from **−120 m** to **+35 m**, 192 segments, double-sided thin-glass shading:

- Fresnel-driven reflection/refraction mix; tint shifts from sky-blue above water to deep teal below.
- Rim glow at the top lip; subtle vertical caustic streaks from the water.
- No collision mesh yet; gameplay clamps to an inner radius of 232 m.
- Rendered as transparent geometry after opaques, depth-tested, depth-write off.

### 4.9 Submarine

**"The Beetle"** — sleek modern silhouette (owner choice): 8 m streamlined teardrop hull, 1.6 m beam radius, bright yellow (`#FFC93C`), low swept sail, bow dome.

- Procedural mesh: teardrop hull, swept low sail/conning tower, 4 rear control fins, ducted propeller, bow dome window, 4 side portholes with emissive warm glass, twin headlight pods, ventral skids.
- PBR-lite shading: GGX sun, sky ambient, emissive portholes, headlight spotlight (shadowless on Tier 0).
- Soft-body feel: gentle bob, roll into turns, pitch with vertical velocity, propeller spin proportional to throttle.
- Bubbles + cavitation particles at the propeller (M3).
- Headlight: warm cone, volumetric cone when volumetrics are on.

**Handling:** arcade-floaty (owner choice) — responsive thrust, soft inertia, auto-level, gentle bob, forgiving stops.

**Controls**

| Input | Action |
|---|---|
| W / S | forward / reverse thrust |
| A / D | yaw left / right |
| Space / Ctrl | ascend / descend |
| Shift | boost |
| Mouse (hold RMB or always) | orbit camera |
| Wheel | camera distance |
| F | headlights |
| M | sonar ping |
| H | toggle HUD |
| F1 | dev overlay |

### 4.10 Camera

Third-person spring-arm camera with soft lag, plus a **first-person cockpit toggle (`C`)** (owner choice):

- Orbit yaw/pitch around the submarine, distance 6–18 m, collision-free (open water).
- Cockpit mode: camera at the bow dome, mouse offsets the view, sub interior hidden.
- Crosses the waterline smoothly; underwater post blend follows camera depth with a 0.35 m hysteresis band.
- FOV 60° default, +8° at boost.
- Deterministic smoothing (exponential, frame-rate independent).
- Session state (camera + sub transform) persisted to `state/session.toml` for auto-relaunch continuity.

### 4.11 Audio

**Threading:** cpal output stream owns the callback. Game → audio via `rtrb` SPSC. No allocation, no locks, no logging inside the callback.

**Graph:** block-based (256 frames), SIMD-friendly, per-voice envelopes, master bus → depth filter → reverb → limiter.

**Voices (v1)**

| Voice | Synthesis |
|---|---|
| Submarine hum | detuned saw + sine sub, pitch tracks speed, low-pass tracks depth |
| Propeller cavitation | filtered noise bursts, rate tracks throttle |
| Sonar ping | FM sine ping + long reverb tail, 1.2 s decay |
| Underwater ambience | brown noise + slow LFO, stereo-decorrelated |
| Waterline splash | short noise swell on surface crossing |

**Depth model:** low-pass cutoff 8 kHz at surface → 700 Hz at 120 m; reverb wetness increases with depth. HRTF/occlusion hooks reserved.

### 4.12 UI

- **Dev overlay (egui):** F1. FPS/frame graph, GPU pass timings, DRS scale, ocean params (wind, amplitude, foam), camera readout, reload status. Feature-gated (`dev-ui`) and excluded from shipping builds.
- **Shipping UI (M5+):** retained-mode, GPU-driven SDF/MSDF text + shapes, taffy layout, batched draw calls. Targets both flat menus and world-space diegetic cockpit panels.
- **v1 HUD (provisional):** minimal diegetic strip — depth, speed, heading, sonar — drawn through the egui text batcher inside the `orr-ui` crate. It is a placeholder for the M5 SDF/MSDF renderer and is isolated behind `orr-ui` so the swap touches no gameplay or renderer code.

### 4.13 Hot reload

| Change | Behavior |
|---|---|
| Slang shader | Watcher → compile → validate → swap pipeline atomically. **Compile error keeps last good pipeline** and shows the error in the dev overlay. |
| Gameplay Rust | `cargo build -p efw-game` → copy dll to `efw_game_<n>.dll` → load → swap → unload old. GPU state untouched. |
| Host/RHI Rust | Save `state/session.toml` → rebuild → relaunch → restore state. |
| Assets | Watcher → re-cook → GPU upload; no restart. |

**Supervisor (`orr-dev`):** watches `crates/`, `game/`, `shaders/`, `assets/`; debounces 250 ms; serializes rebuilds; prints a single-line status. `launch.bat` starts the supervisor + host. Release builds use no supervisor and statically link the game logic as a fallback path.

### 4.14 Assets & shaders

- Procedural-first: all v1 meshes/textures generated in Rust at boot; no binary assets required.
- Slang sources compiled to SPIR-V at build time (offline cache) and at runtime (hot reload). Slang toolchain pinned in `tools/slang/`.
- Pipeline cache persisted to `state/pipeline.cache`.
- Cooker (`orr-cook`, M5+) packs cooked data into `.efwpak` for shipping.

### 4.15 Input

- `winit` keyboard/mouse → edge-detected + level bitsets.
- Gamepad (gilrs) in M4.
- Input is sampled once per frame and passed to the game as a POD snapshot; no callbacks into gameplay.
- Window focus loss clears held keys; mouse capture toggles with RMB.

### 4.16 Telemetry & debug

- GPU timestamps per pass; CPU scopes via a small instrumentation ring.
- Frame budget controller drives DRS from the 95th-percentile GPU time.
- `--validate` enables `VK_LAYER_KHRONOS_validation` when installed.
- Crash path: minidump + last 120 log lines to `state/crash/`.

---

## 5. World Specification

| Property | Value |
|---|---|
| Units | 1 unit = 1 meter |
| Up axis | +Y (Vulkan clip-space flip handled in projection) |
| Water surface | `y = 0`, infinite plane |
| Arena | glass cylinder, radius 240 m, top +35 m, bottom −120 m |
| Playable clamp | radius 232 m, depth −115 m … +30 m |
| Submarine | 8 m long, 1.6 m radius, neutral buoyancy |
| Camera | third person, 6–18 m spring arm, 60° FOV |
| Sky | late afternoon, sun azimuth 35°, elevation 18° |
| Seed | world seed persisted in `state/session.toml`; default `0xEF15H` |
| Time | fixed 1× for v1; day/night cycle later |

**"Generative" contract:** given a seed, wave set, cloud field, foam pattern, and (later) fish schools are reproducible. No `rand::thread_rng()` in world generation; only seeded `SplitMix64`/PCG streams.

---

## 6. Art Direction

**Mood:** sunlit awe above the water, bioluminescent hush below. A toy submarine in an impossible aquarium.

| Role | Color |
|---|---|
| Deep water | `#06202B` |
| Mid water | `#0A4A5E` |
| Surface teal | `#2FA3A6` |
| Sun / key | `#FFD9A0` |
| Sky zenith | `#2E6FA8` |
| Sky horizon | `#BFE3EA` |
| Submarine yellow | `#FFC93C` |
| Porthole emissive | `#FFB65C` |
| Glass rim | `#9FE8FF` |

**Rules**

- No black shadows; shadow tint is deep blue-green.
- Foam is warm white, never pure `#FFFFFF`.
- Above water: high-key, long sun path, soft clouds.
- Below water: absorption gradient with depth, light shafts, marine snow.
- The submarine is the only saturated yellow in the frame — it must always read instantly.
- Post: subtle chromatic aberration at edges, vignette, film grain at 2%, ACES-ish tonemap.

---

## 7. Performance Model & Tiers

**Min spec:** Intel N150 (4C, 24 EU Xe-LP, no HW RT, no mesh shaders), 1080p, **locked 60 fps**, DRS 50–100%.

| Feature | Tier 0 (N150) | Tier 1 (mid dGPU) | Tier 2 (high-end) |
|---|---|---|---|
| Ocean waves | Gerstner ×8 + detail normals | FFT ×3 cascades (256²) | FFT ×3, 512² + foam persistence |
| Ocean mesh | clipmap 6 rings, ~180k tris | indirect clipmap / mesh shader | mesh shader, GPU culling |
| Volumetrics | quarter-res froxels, 32 steps | half-res, 64 steps | full-res, 96 steps |
| Reflections | analytic sky only | SSR + sky | HW RT reflections |
| Shadows | analytic sun + contact darkening | 1 CSM cascade | 2–3 CSM + RT |
| AA / upscale | FXAA-lite + DRS | TAAU | TAAU + sharpening |
| Post | bloom, tonemap, caustics | + god rays, DoF | + RT god rays, motion blur |
| Target | 1080p60 | 1440p90 | 4K120 |

**DRS controller:** target 16.6 ms; measure GPU frame time via timestamp queries; scale in 5% steps with hysteresis; clamp 50–100%; react within 3 frames; never oscillate faster than 10 Hz.

**Tier selection:** at startup, score the device (type, VRAM, queue families, optional features) and allow manual override in `state/settings.toml`. Log the decision with reasons.

---

## 8. Build, Launch, Dev Loop

### Commands

```
cargo build -p orr-host --release        # host exe
cargo build -p efw-game --release        # gameplay dll
launch.bat                               # dev: supervisor + hot reload
dist/EFW.exe                             # shipping-style launch
```

### Launch UX

- `launch.bat` builds if needed, then starts `orr-dev` (watch + rebuild) and the host.
- `dist/EFW.exe` runs the shipping path: static game, no watchers.
- A Desktop shortcut **"EXTREME FISH WORLD"** points at `dist/EFW.exe` (packaged build); `launch.bat` remains the dev entry point.
- All paths are resolved relative to the executable/repo root; no hard-coded absolute paths in code.

### Profiles

```toml
[profile.release]
lto = "thin"
codegen-units = 1
panic = "unwind"        # the gameplay cdylib catches panics at the ABI boundary
strip = "symbols"

[profile.dev]
opt-level = 1          # fast enough for 60 fps while editing
```

---

## 9. Milestones

### M0 — Design locked *(this document)*
**Accept:** `DESIGN.md` reviewed and approved.

### M1 — First Light
Window opens; Vulkan 1.3 device created; dynamic-rendering clear; swapchain + resize; procedural sky; free camera.
**Accept:** 60 fps, no validation errors, survives resize/minimize.

### M2 — Water & Wall
Ocean clipmap with Gerstner shading; sun + sky reflections; waterline post blend; glass cylinder; caustics + light shafts (quarter-res).
**Accept:** Looks beautiful above and below water; 60 fps at 1080p on N150.

### M3 — The Beetle
Procedural yellow submarine; spring-arm camera; full control set; headlight; propeller + bubbles.
**Accept:** Piloting feels soft and responsive; crossing the waterline is seamless.

### M4 — Live Engine
Slang shader hot reload; gameplay cdylib hot swap; `orr-dev` supervisor; cpal audio graph; diegetic HUD; `launch.bat` + Desktop shortcut.
**Accept:** Edit a shader → visible in < 1 s. Edit gameplay → reload in < 3 s with no window restart. Audio has no dropouts.

**Vertical slice status (2026-12-17):** M1–M4 are implemented and runnable via `launch.bat` (dev, hot reload) and `dist/EFW.exe` (packaged). Pass list: sky, ocean clipmap, submarine, glass wall, particles, post, egui UI (HUD + F1 overlay). `orr-dev` rebuilds the gameplay DLL in place and asks a running host to relaunch after host rebuilds through `state/relaunch.request`; the host restores `state/session.toml`.

### M5 — Mega Ocean
GPU FFT cascades; TAAU; DRS; full froxel volumetrics; egui dev overlay; SDF/MSDF UI foundation.
**Accept:** Tier 1 path beats Tier 0 visually; DRS holds 60 fps on N150; dev overlay shows per-pass timings.

### M6 — EXTREME FISH
Fish schools, bioluminescence, ecosystem behaviors, weather, day/night, glass wall removal (endless ocean).
**Accept:** The world feels alive; "EXTREME FISH" is not a lie.

---

## 10. Risks & Mitigations

| Risk | Likelihood | Mitigation |
|---|---|---|
| Intel driver quirks (sync2, dynamic rendering) | Medium | Minimal feature set per tier; validation on; fallbacks; test resize/minimize early |
| No mesh shaders on min spec | Certain | Clipmap path is the default; mesh path is optional and feature-gated |
| Slang toolchain size/version drift | Low | Pin release in `tools/slang/`, cache SPIR-V, fail loudly with version check |
| DLL hot-swap crashes | Medium | POD ABI, versioned copies, `catch_unwind`, host owns GPU; reload is opt-in |
| Windows file locking during rebuild | Certain if naive | Copy to versioned temp name before load; never load from `target/` |
| N150 thermal throttling | Medium | DRS + frame budget; avoid full-res volumetrics on Tier 0 |
| Scope creep (FFT, RT, UI all at once) | High | Milestones with acceptance criteria; ship M1–M4 before M5 |
| Validation layers not installed | Low | `--validate` optional; use debug utils when present |
| Audio glitches | Medium | Realtime-safe callback; no alloc/locks; preallocated voices |

---

## 11. Coding Standards

- **Unsafe** only in `orr-rhi`, the ABI boundary, and SIMD kernels — each block documented with a safety comment.
- No `unwrap()` in shipping paths; errors via `thiserror` + `anyhow` at the top level.
- Deterministic math: `glam` (f32) with explicit conventions documented in `orr-core`.
- All GPU resources go through the RHI; no raw `ash` calls outside `orr-rhi`.
- Shaders live in `shaders/`; no shader strings in Rust (except the dev fallback).
- Logging: `tracing` + `tracing-subscriber`, one line per significant event, no spam in the loop.
- Formatting: `cargo fmt`; lints: `cargo clippy -D warnings` on CI-equivalent local check.
- Commit-sized changes; design doc updated first when architecture moves.

---

## 12. Decision Log

| Date | Decision | Notes |
|---|---|---|
| 2026-12-16 | Slang → SPIR-V on raw Vulkan 1.3/1.4 (`ash` + `gpu-allocator`), custom RHI | Owner choice; DX12/Metal later without shader rewrite |
| 2026-12-16 | Pure Rust only; gameplay in hot-swappable cdylib behind POD ABI | Owner choice; future WASM/Luau at the same boundary |
| 2026-12-16 | egui for dev overlays only; custom SDF/MSDF + taffy for shipping UI | Owner choice |
| 2026-12-16 | Both hot-reload strategies: cdylib swap + shader/asset reload; auto-relaunch on host changes | Owner choice |
| 2026-12-16 | cpal audio, realtime-safe, procedural synthesis | Owner choice |
| 2026-12-16 | Tiered pipeline; N150 locked 60 fps floor; DRS + TAAU + FFT on capable GPUs | Owner choice |
| 2026-12-16 | Design doc precedes all work | Owner directive |
| 2026-12-16 | Launch look: **golden hour**; arena stays **240 m** | Owner answers §13 follow-up |
| 2026-12-16 | Submarine: **sleek modern** silhouette; handling **arcade floaty**; camera **third-person + cockpit toggle (C)** | Owner answers |
| 2026-12-16 | Glass wall: **crystal clear**; audio: **dreamy ambient**; v1 HUD: **minimal diegetic** | Owner answers |
| 2026-12-16 | v1 sea life: **plankton + bubbles only** (fish arrive M6) | Owner answers |
| 2026-12-16 | Build order: **vertical slice M1–M4 first**, then M5 FFT/TAAU/DRS | Owner answers |
| 2026-12-16 | Slang: **`slangc` CLI now (build + hot reload), compiler API in M5** | Owner answers |
| 2026-12-16 | Version control: **git repo initialized**, commit per milestone | Owner answers |

---

## 13. Open Questions

1. ~~**Slang integration depth:**~~ Resolved: `slangc` CLI now, compiler API in M5.
2. **HDR output:** ship SDR sRGB in v1, add `VK_EXT_hdr_metadata` later? *Default: SDR first.*
3. **Gamepad:** gilrs in M4 or M6? *Default: M6 unless time allows in M4.*
4. ~~**Shipping UI scope:**~~ Resolved: minimal diegetic HUD in v1 (egui batcher provisional), full SDF/MSDF UI in M5.
5. **Packaging:** single-folder `dist/` + Desktop launcher for now (owner requires launchable exe/shortcut). Installer deferred.
6. **Glass wall collision:** clamp for v1, soft repulsion later.
7. **Window default:** windowed 1600×900, `F11` borderless fullscreen (default until owner says otherwise).

---

## 14. Glossary

| Term | Meaning |
|---|---|
| **RHI** | Render Hardware Interface — our thin Vulkan abstraction |
| **Bindless** | Textures/samplers addressed by index in a global descriptor heap |
| **Dynamic rendering** | Vulkan 1.3 core rendering without `VkRenderPass`/`VkFramebuffer` objects |
| **BDA** | Buffer Device Address — GPU pointers in buffers/shaders |
| **TAAU** | Temporal Anti-Aliasing Upscaling |
| **DRS** | Dynamic Resolution Scaling |
| **Froxel** | 3D frustum-aligned voxel grid for volumetrics |
| **Clipmap** | Camera-centered LOD ring mesh |
| **Gerstner wave** | Analytic directional wave with horizontal displacement |
| **JONSWAP** | Ocean wave energy spectrum used to seed FFT cascades |
| **POD** | Plain Old Data — C-compatible, no Rust runtime types |
| **MSDF** | Multi-channel Signed Distance Field (text rendering) |
| **cdylib** | Rust dynamic library (`.dll`) |

---

*This document is the contract. When in doubt, the doc wins; when the doc is wrong, fix the doc first.*
