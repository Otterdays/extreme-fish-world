//! efw-game — hot-swappable gameplay dylib for EXTREME FISH WORLD (DESIGN §4.2, §4.11, §7).
//!
//! Owns the arcade-floaty submarine simulation, chase/cockpit camera, ocean/audio parameters
//! and HUD readouts. All persistent state lives in the host-provided fixed state buffer so the
//! module can be rebuilt and swapped in-process at any frame boundary.

use core::ffi::c_void;
use glam::{Vec2, Vec3};
use orr_game_api::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const GAME_STATE_MAGIC: u64 = 0x4546575F53544154; // "EFW_STAT"
const STATE_VERSION: u32 = 1;
const HEADER_BYTES: usize = 16;

// World layout (DESIGN §2, §7): glass cylinder radius 240 m, top +35 m, bottom −120 m, sea level y=0.
const ARENA_RADIUS: f32 = 240.0;
const ARENA_TOP: f32 = 35.0;
const ARENA_BOTTOM: f32 = -120.0;
const SUB_RADIUS: f32 = 2.2;
const SUB_HEIGHT: f32 = 3.6;

const START_POS: [f32; 3] = [0.0, -8.0, 55.0];
const START_YAW: f32 = std::f32::consts::PI;
const START_CAM_PITCH: f32 = -0.14;
const START_CAM_DIST: f32 = 22.0;

const TAU: f32 = std::f32::consts::TAU;

/// Simulation state, stored verbatim inside the host-owned state buffer (offset 16).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct SimState {
    sub_pos: [f32; 3],
    sub_yaw: f32,
    vel: [f32; 3],
    pitch_vis: f32,
    roll_vis: f32,
    throttle: f32,
    boost: f32,
    prop_angle: f32,
    headlights: f32,
    cockpit: f32,
    cam_yaw: f32,
    cam_pitch: f32,
    cam_dist: f32,
    cam_dist_target: f32,
    sonar_pulse: f32,
    ocean_time: f32,
    sim_time: f64,
    ping_id: u32,
    flags: u32, // bit0 headlights_on, bit1 cockpit_on
    prev_keys: [u32; 4],
}

const FLAG_HEADLIGHTS: u32 = 1 << 0;
const FLAG_COCKPIT: u32 = 1 << 1;

impl SimState {
    fn fresh() -> Self {
        Self {
            sub_pos: START_POS,
            sub_yaw: START_YAW,
            vel: [0.0; 3],
            pitch_vis: 0.0,
            roll_vis: 0.0,
            throttle: 0.0,
            boost: 0.0,
            prop_angle: 0.0,
            headlights: 1.0,
            cockpit: 0.0,
            cam_yaw: START_YAW,
            cam_pitch: START_CAM_PITCH,
            cam_dist: START_CAM_DIST,
            cam_dist_target: START_CAM_DIST,
            sonar_pulse: 0.0,
            ocean_time: 0.0,
            sim_time: 0.0,
            ping_id: 1,
            flags: FLAG_HEADLIGHTS,
            prev_keys: [0; 4],
        }
    }

    fn reset_pose(&mut self) {
        self.sub_pos = START_POS;
        self.sub_yaw = START_YAW;
        self.vel = [0.0; 3];
        self.pitch_vis = 0.0;
        self.roll_vis = 0.0;
        self.throttle = 0.0;
        self.boost = 0.0;
        self.cam_yaw = START_YAW;
        self.cam_pitch = START_CAM_PITCH;
        self.cam_dist = START_CAM_DIST;
        self.cam_dist_target = START_CAM_DIST;
    }

    fn apply_session(&mut self, s: &EfwSession) {
        if s.sub_pos.iter().all(|v| v.is_finite()) && s.sub_pos.iter().any(|v| *v != 0.0) {
            self.sub_pos = s.sub_pos;
        }
        if s.sub_yaw.is_finite() {
            self.sub_yaw = s.sub_yaw;
        }
        if s.cam_yaw.is_finite() {
            self.cam_yaw = s.cam_yaw;
        }
        if s.cam_pitch.is_finite() {
            self.cam_pitch = s.cam_pitch.clamp(-1.15, 0.55);
        }
        if s.cam_dist.is_finite() && s.cam_dist > 0.0 {
            self.cam_dist = s.cam_dist.clamp(7.0, 75.0);
            self.cam_dist_target = self.cam_dist;
        }
        self.flags = (self.flags & !(FLAG_HEADLIGHTS | FLAG_COCKPIT))
            | (s.flags & (FLAG_HEADLIGHTS | FLAG_COCKPIT));
        self.headlights = if self.flags & FLAG_HEADLIGHTS != 0 {
            1.0
        } else {
            0.0
        };
        self.cockpit = if self.flags & FLAG_COCKPIT != 0 {
            1.0
        } else {
            0.0
        };
        if s.time.is_finite() && s.time >= 0.0 {
            self.sim_time = s.time;
            self.ocean_time = s.time as f32;
        }
        // Keep the submarine inside the legal flight volume after restoring.
        self.clamp_inside();
    }

    fn clamp_inside(&mut self) {
        let r_lim = ARENA_RADIUS - SUB_RADIUS - 8.0;
        let r = (self.sub_pos[0] * self.sub_pos[0] + self.sub_pos[2] * self.sub_pos[2]).sqrt();
        if r > r_lim {
            let s = r_lim / r;
            self.sub_pos[0] *= s;
            self.sub_pos[2] *= s;
        }
        self.sub_pos[1] = self.sub_pos[1].clamp(
            ARENA_BOTTOM + SUB_HEIGHT + 4.0,
            ARENA_TOP - SUB_HEIGHT - 3.0,
        );
    }
}

struct GameCtx {
    api: EfwGameApi,
    state: *mut u8,
    state_len: usize,
}

fn damp(cur: f32, target: f32, lambda: f32, dt: f32) -> f32 {
    target + (cur - target) * (-lambda * dt).exp()
}

fn wrap_pi(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= TAU;
    }
    while a < -std::f32::consts::PI {
        a += TAU;
    }
    a
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl GameCtx {
    fn log(&self, level: u32, msg: &str) {
        (self.api.log)(self.api.host, level, msg.as_ptr(), msg.len());
    }

    fn emit_audio(&self, event: u32, value: f32) {
        (self.api.emit_audio)(self.api.host, event, value);
    }
}

// ------------------------------------------------------------------ simulation

fn step(ctx: &mut GameCtx, st: &mut SimState, inp: &EfwFrameInput, out: &mut EfwGameOutput) {
    let dt = if inp.dt.is_finite() {
        inp.dt.clamp(0.0, 0.05)
    } else {
        0.0
    };

    let pressed = |idx: u32| key_pressed(&inp.keys, idx);
    let just =
        |st: &SimState, idx: u32| key_pressed(&inp.keys, idx) && !key_pressed(&st.prev_keys, idx);

    // ---- discrete toggles -------------------------------------------------
    if just(st, EFW_KEY_C) {
        st.flags ^= FLAG_COCKPIT;
    }
    if just(st, EFW_KEY_F) {
        st.flags ^= FLAG_HEADLIGHTS;
    }
    if just(st, EFW_KEY_M) {
        st.ping_id = st.ping_id.wrapping_add(1);
        if st.ping_id == 0 {
            st.ping_id = 1;
        }
        st.sonar_pulse = 1.0;
        ctx.emit_audio(1, 1.0);
    }
    if just(st, EFW_KEY_R) {
        st.reset_pose();
    }

    // ---- inputs -----------------------------------------------------------
    let throttle_in = ((pressed(EFW_KEY_W) || pressed(EFW_KEY_UP)) as i32
        - (pressed(EFW_KEY_S) || pressed(EFW_KEY_DOWN)) as i32) as f32;
    let steer_in = ((pressed(EFW_KEY_D) || pressed(EFW_KEY_RIGHT)) as i32
        - (pressed(EFW_KEY_A) || pressed(EFW_KEY_LEFT)) as i32) as f32;
    let lift_in = ((pressed(EFW_KEY_SPACE) || pressed(EFW_KEY_E)) as i32
        - (pressed(EFW_KEY_CTRL) || pressed(EFW_KEY_Q)) as i32) as f32;
    let boost_in = (pressed(EFW_KEY_SHIFT) && throttle_in > 0.0) as i32 as f32;

    st.throttle = damp(st.throttle, throttle_in, 2.8, dt);
    st.boost = damp(st.boost, boost_in, 3.5, dt);

    // ---- submarine kinematics ---------------------------------------------
    let mut pos = Vec3::from_array(st.sub_pos);
    let mut vel = Vec3::from_array(st.vel);

    // forward = (sin yaw, 0, cos yaw): increasing yaw swings the nose to the pilot's LEFT,
    // so a positive steer input (D / Right) must decrease yaw.
    st.sub_yaw -= steer_in * (1.15 + 0.22 * st.boost) * dt;
    st.sub_yaw = wrap_pi(st.sub_yaw);

    let (sy, cy) = st.sub_yaw.sin_cos();
    let (sp, cp) = st.pitch_vis.sin_cos();
    let fwd_base = Vec3::new(sy * cp, sp, cy * cp);

    let submerged = ((2.9 - pos.y) / 2.2).clamp(0.0, 1.0);

    let accel_fwd = 16.0 * (1.0 + 0.85 * st.boost);
    let thrust = fwd_base * (st.throttle * accel_fwd);

    let mut acc = thrust;
    acc.y += -9.8; // gravity
                   // A submarine trims: fully submerged it is neutrally buoyant (no bobbing up like a boat),
                   // the surface transition adds positive buoyancy, and in air gravity wins.
    acc.y += submerged * (9.8 + 6.0 * (1.0 - submerged));
    acc.y += lift_in * 20.0;

    vel += acc * dt;
    // Water drag: heavier above the surface so the sub settles rather than flies.
    let k = 1.45 + (0.85 - 1.45) * submerged + 0.35 * st.boost * submerged;
    vel *= (-k * dt).exp();

    // Speed clamps keep handling tight and arcade-floaty.
    let hv = Vec2::new(vel.x, vel.z);
    let h_max = 19.0 + 16.0 * st.boost;
    if hv.length() > h_max {
        let s = h_max / hv.length();
        vel.x *= s;
        vel.z *= s;
    }
    vel.y = vel.y.clamp(-15.0, 12.5 + 4.0 * st.boost);

    let prev_y = pos.y;
    pos += vel * dt;

    // ---- arena bounds -----------------------------------------------------
    let r_lim = ARENA_RADIUS - SUB_RADIUS - 8.0;
    let r = (pos.x * pos.x + pos.z * pos.z).sqrt();
    if r > r_lim {
        let s = r_lim / r;
        pos.x *= s;
        pos.z *= s;
        let nx = pos.x / r_lim;
        let nz = pos.z / r_lim;
        let vn = vel.x * nx + vel.z * nz;
        if vn > 0.0 {
            vel.x -= nx * vn * 1.05;
            vel.z -= nz * vn * 1.05;
        }
    }
    if pos.y > ARENA_TOP - SUB_HEIGHT - 3.0 {
        pos.y = ARENA_TOP - SUB_HEIGHT - 3.0;
        if vel.y > 0.0 {
            vel.y = 0.0;
        }
    }
    if pos.y < ARENA_BOTTOM + SUB_HEIGHT + 4.0 {
        pos.y = ARENA_BOTTOM + SUB_HEIGHT + 4.0;
        if vel.y < 0.0 {
            vel.y = 0.0;
        }
    }

    // Waterline crossing: splash feedback to the audio host (event 2, +1 in / -1 out).
    let was_above = prev_y > 0.0;
    let is_above = pos.y > 0.0;
    if was_above != is_above {
        ctx.emit_audio(2, if is_above { -1.0 } else { 1.0 });
    }

    let speed = vel.length();
    st.sub_pos = pos.to_array();
    st.vel = vel.to_array();

    // Visual attitude: nose follows vertical velocity, banking into turns.
    let target_pitch = ((vel.y * 0.032 + st.throttle * 0.035) as f32).clamp(-0.42, 0.42);
    // Bank into the turn. The model basis is (Ry·X, Y, Ry·Z) and Ry·X is the pilot's LEFT,
    // so tilting the up vector toward the turn's inside needs a negative roll for a right turn.
    let target_roll = -steer_in * (0.30 + 0.12 * st.boost) + 0.02 * st.boost;
    st.pitch_vis = damp(st.pitch_vis, target_pitch, 3.6, dt);
    st.roll_vis = damp(st.roll_vis, target_roll, 4.0, dt);

    // Submarine basis with pitch + visual roll.
    let (spv, cpv) = st.pitch_vis.sin_cos();
    let (sr, cr) = st.roll_vis.sin_cos();
    let fwd_s = Vec3::new(sy * cpv, spv, cy * cpv);
    let right0 = Vec3::new(cy, 0.0, -sy);
    let up0 = fwd_s.cross(right0);
    let right_s = right0 * cr - up0 * sr;
    let up_s2 = up0 * cr + right0 * sr;

    st.prop_angle = (st.prop_angle + dt * (2.5 + 30.0 * st.throttle.abs() + 18.0 * st.boost)) % TAU;
    let hl_target = if st.flags & FLAG_HEADLIGHTS != 0 {
        1.0
    } else {
        0.0
    };
    st.headlights = damp(st.headlights, hl_target, 6.0, dt);
    let ck_target = if st.flags & FLAG_COCKPIT != 0 {
        1.0
    } else {
        0.0
    };
    st.cockpit = damp(st.cockpit, ck_target, 5.0, dt);
    st.sonar_pulse *= (-2.3 * dt).exp();
    if st.sonar_pulse < 0.002 {
        st.sonar_pulse = 0.0;
    }
    st.ocean_time += dt;
    st.sim_time += dt as f64;

    // ---- camera -----------------------------------------------------------
    let dragging = inp.mouse_dx != 0.0 || inp.mouse_dy != 0.0;
    if inp.mouse_dx.is_finite() && inp.mouse_dy.is_finite() {
        st.cam_yaw += -inp.mouse_dx * 0.0042;
        st.cam_pitch -= inp.mouse_dy * 0.0036;
        st.cam_pitch = st.cam_pitch.clamp(-1.15, 0.55);
    }
    if !dragging && (st.throttle.abs() > 0.08 || speed > 1.5) {
        let rate = 1.7 * st.throttle.abs().max(0.35);
        let diff = wrap_pi(st.sub_yaw - st.cam_yaw);
        st.cam_yaw += diff * (1.0 - (-rate * dt).exp());
        if st.throttle > 0.05 {
            st.cam_pitch = damp(st.cam_pitch, -0.14, 0.6 * st.throttle, dt);
        }
    }
    st.cam_yaw = wrap_pi(st.cam_yaw);
    if inp.mouse_wheel.is_finite() && inp.mouse_wheel != 0.0 && st.cockpit < 0.5 {
        st.cam_dist_target =
            (st.cam_dist_target * (-inp.mouse_wheel * 0.11).exp()).clamp(7.0, 75.0);
    }
    st.cam_dist = damp(st.cam_dist, st.cam_dist_target, 8.0, dt);

    // Third-person chase camera.
    let (csy, ccy) = st.cam_yaw.sin_cos();
    let (csp, ccp) = st.cam_pitch.sin_cos();
    let look = Vec3::new(csy * ccp, csp, ccy * ccp);
    let target = pos + Vec3::new(0.0, 2.35, 0.0);
    let mut tp_pos = target - look * st.cam_dist;
    let cr2 = (tp_pos.x * tp_pos.x + tp_pos.z * tp_pos.z).sqrt();
    let rmax = ARENA_RADIUS - 3.0;
    if cr2 > rmax {
        let s = rmax / cr2;
        tp_pos.x *= s;
        tp_pos.z *= s;
    }
    tp_pos.y = tp_pos.y.clamp(ARENA_BOTTOM + 4.0, ARENA_TOP + 40.0);
    let mut tp_fwd = target - tp_pos;
    if tp_fwd.length_squared() < 1e-4 {
        tp_fwd = look;
    }
    let tp_fwd = tp_fwd.normalize();
    let tp_up = Vec3::Y;
    let tp_fov = 62f32.to_radians() + st.boost * 7.0f32.to_radians();

    // Cockpit camera: pilot seat under the bow glass dome.
    let cp_pos = pos + up_s2 * 0.86 + fwd_s * 0.95;
    let cp_fwd = (fwd_s - up_s2 * 0.035).normalize();
    let cp_up = up_s2;
    let cp_fov = 80f32.to_radians() + st.boost * 6.0f32.to_radians();

    let c = smoothstep(0.0, 1.0, st.cockpit);
    let cam_pos = tp_pos.lerp(cp_pos, c);
    let mut cam_fwd = tp_fwd.lerp(cp_fwd, c);
    if cam_fwd.length_squared() < 1e-5 {
        cam_fwd = cp_fwd;
    }
    let cam_fwd = cam_fwd.normalize();
    let mut cam_up = tp_up.lerp(cp_up, c);
    if cam_up.length_squared() < 1e-5 {
        cam_up = Vec3::Y;
    }
    let cam_up = cam_up.normalize();
    let fov = tp_fov + (cp_fov - tp_fov) * c;

    let cam_under = ((0.35 - cam_pos.y) / 0.7).clamp(0.0, 1.0);
    let exposure = 1.0 + 0.12 * cam_under + 0.03 * c;

    // ---- output -----------------------------------------------------------
    out.camera = EfwCamera {
        pos: cam_pos.to_array(),
        forward: cam_fwd.to_array(),
        up: cam_up.to_array(),
        fov_y: fov,
        exposure,
    };
    out.sub = EfwSub {
        pos: pos.to_array(),
        right: right_s.to_array(),
        up: up_s2.to_array(),
        forward: fwd_s.to_array(),
        prop_angle: st.prop_angle,
        throttle: st.throttle,
        speed,
        headlights: st.headlights,
        boost: st.boost,
    };
    out.ocean = EfwOcean {
        time: st.ocean_time,
        amplitude: 1.0,
        choppiness: 1.0,
        foam: 1.0,
        wind_angle: 0.10 * (st.ocean_time * 0.05).sin(),
        wave_scale: 1.0,
        swell: 1.0,
        _pad: 0.0,
    };
    out.audio = EfwAudio {
        throttle: st.throttle.abs(),
        speed: speed.min(40.0),
        depth: -pos.y,
        boost: st.boost,
        ping_id: st.ping_id,
        sonar_pulse: st.sonar_pulse,
    };
    let heading = {
        // Compass degrees: north = -Z, east = +X. forward = (sin yaw, 0, cos yaw) gives
        // heading = atan2(east, north) = atan2(sin yaw, -cos yaw) = PI - yaw.
        let deg = (std::f32::consts::PI - st.sub_yaw).to_degrees();
        deg.rem_euclid(360.0)
    };
    out.session = EfwSession {
        sub_pos: pos.to_array(),
        sub_yaw: st.sub_yaw,
        cam_yaw: st.cam_yaw,
        cam_pitch: st.cam_pitch,
        cam_dist: st.cam_dist_target,
        flags: st.flags & (FLAG_HEADLIGHTS | FLAG_COCKPIT),
        seed: 0,
        time: st.sim_time,
    };
    out.hud_depth = -pos.y;
    out.hud_speed = speed;
    out.hud_heading = heading;
    out.hud_sonar = st.sonar_pulse;
    out.flags = (st.flags & 3) | ((st.boost > 0.35) as u32) << 2 | ((cam_pos.y < 0.0) as u32) << 3;

    st.prev_keys = inp.keys;
}

// ------------------------------------------------------------------ exported ABI

fn write_header(state: *mut u8, version: u32) {
    unsafe {
        std::ptr::write_bytes(state, 0, HEADER_BYTES);
        (state as *mut u64).write(GAME_STATE_MAGIC);
        (state.add(8) as *mut u32).write(version);
    }
}

unsafe fn game_create_inner(
    api_ptr: *const EfwGameApi,
    state: *mut u8,
    state_len: usize,
    initial: *const EfwSession,
) -> Result<*mut c_void, String> {
    if api_ptr.is_null() {
        return Err("efw_game_create: null EfwGameApi".into());
    }
    let api = std::ptr::read(api_ptr);
    if api.abi_version != EFW_ABI_VERSION {
        let msg = format!(
            "efw_game_create: ABI mismatch (host {}, game {})",
            api.abi_version, EFW_ABI_VERSION
        );
        log_raw(&api, 3, &msg);
        return Err(msg);
    }
    let need = HEADER_BYTES + std::mem::size_of::<SimState>();
    if state.is_null() || state_len < need {
        let msg = format!("efw_game_create: state buffer too small ({state_len} < {need})");
        log_raw(&api, 3, &msg);
        return Err(msg);
    }
    if (state as usize) % 8 != 0 {
        let msg = "efw_game_create: state buffer not 8-byte aligned".to_string();
        log_raw(&api, 3, &msg);
        return Err(msg);
    }

    let magic = (state as *const u64).read();
    let version = (state.add(8) as *const u32).read();
    let (st, restored) = if magic == GAME_STATE_MAGIC && version == STATE_VERSION {
        (
            std::ptr::read(state.add(HEADER_BYTES) as *const SimState),
            true,
        )
    } else {
        let mut st = SimState::fresh();
        if !initial.is_null() {
            let init = &*initial;
            st.apply_session(init);
        }
        write_header(state, STATE_VERSION);
        (st, false)
    };
    std::ptr::write(state.add(HEADER_BYTES) as *mut SimState, st);

    let ctx = Box::new(GameCtx {
        api,
        state,
        state_len,
    });
    ctx.log(
        2,
        &format!(
            "efw-game alive: abi v{}, state {} ({} bytes), mode {}",
            EFW_ABI_VERSION,
            if restored { "hot-resumed" } else { "fresh" },
            state_len,
            if restored {
                "in-process reload"
            } else {
                "host launch"
            }
        ),
    );
    Ok(Box::into_raw(ctx) as *mut c_void)
}

fn log_raw(api: &EfwGameApi, level: u32, msg: &str) {
    (api.log)(api.host, level, msg.as_ptr(), msg.len());
}

/// ABI version probe so the host can reject incompatible DLLs before creating an instance.
#[no_mangle]
pub extern "C" fn efw_game_abi_version() -> u32 {
    EFW_ABI_VERSION
}

#[no_mangle]
pub unsafe extern "C" fn efw_game_create(
    api: *const EfwGameApi,
    state: *mut u8,
    state_len: usize,
    initial: *const EfwSession,
) -> *mut c_void {
    match catch_unwind(AssertUnwindSafe(|| {
        game_create_inner(api, state, state_len, initial)
    })) {
        Ok(Ok(ctx)) => ctx,
        Ok(Err(_)) => std::ptr::null_mut(),
        Err(_) => {
            if !api.is_null() {
                let msg = "efw_game_create panicked";
                let a = &*api;
                (a.log)(a.host, 4, msg.as_ptr(), msg.len());
            }
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn efw_game_frame(
    ctx: *mut c_void,
    input: *const EfwFrameInput,
    out: *mut EfwGameOutput,
) {
    if ctx.is_null() || input.is_null() || out.is_null() {
        return;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let g = &mut *(ctx as *mut GameCtx);
        if g.state_len < HEADER_BYTES + std::mem::size_of::<SimState>() {
            return;
        }
        let st = &mut *(g.state.add(HEADER_BYTES) as *mut SimState);
        step(g, st, &*input, &mut *out);
    }));
    if res.is_err() {
        // Leave the previous output untouched on panic; host logs the panic via the hook.
        let msg = "efw_game_frame panicked (frame skipped)";
        let g = &*(ctx as *const GameCtx);
        g.log(4, msg);
    }
}

#[no_mangle]
pub unsafe extern "C" fn efw_game_destroy(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let g = Box::from_raw(ctx as *mut GameCtx);
        g.log(2, "efw-game instance destroyed");
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn test_log(_: *mut c_void, _: u32, _: *const u8, _: usize) {}
    extern "C" fn test_audio(_: *mut c_void, _: u32, _: f32) {}

    /// Drive the simulation deterministically for `frames` with a held key set.
    fn simulate_from(mut st: SimState, keys: &[u32], frames: usize) -> (SimState, EfwGameOutput) {
        let api = EfwGameApi {
            abi_version: EFW_ABI_VERSION,
            struct_size: std::mem::size_of::<EfwGameApi>() as u32,
            host: std::ptr::null_mut(),
            log: test_log,
            emit_audio: test_audio,
        };
        let mut state = vec![0u64; EFW_STATE_BYTES / 8];
        let mut ctx = GameCtx {
            api,
            state: state.as_mut_ptr() as *mut u8,
            state_len: EFW_STATE_BYTES,
        };
        let mut out = EfwGameOutput::default();
        for _ in 0..frames {
            let mut inp = EfwFrameInput::default();
            inp.dt = 1.0 / 60.0;
            for &k in keys {
                key_set(&mut inp.keys, k, true);
            }
            step(&mut ctx, &mut st, &inp, &mut out);
        }
        (st, out)
    }

    fn simulate(keys: &[u32], frames: usize) -> (SimState, EfwGameOutput) {
        simulate_from(SimState::fresh(), keys, frames)
    }

    #[test]
    fn d_key_turns_right_and_banks_right() {
        let (st, _) = simulate(&[EFW_KEY_D], 30);
        // Spawn faces -Z (yaw = PI); right is +X. forward = (sin yaw, 0, cos yaw).
        let fx = st.sub_yaw.sin();
        assert!(
            fx > 0.1,
            "D should turn toward +X while facing -Z, forward.x = {fx}"
        );
        // Bank right = canopy tilts toward +X = negative visual roll in this model basis.
        assert!(
            st.roll_vis < -0.05,
            "D should bank right, roll = {}",
            st.roll_vis
        );
    }

    #[test]
    fn a_key_turns_left_and_banks_left() {
        let (st, _) = simulate(&[EFW_KEY_A], 30);
        let fx = st.sub_yaw.sin();
        assert!(
            fx < -0.1,
            "A should turn toward -X while facing -Z, forward.x = {fx}"
        );
        assert!(
            st.roll_vis > 0.05,
            "A should bank left, roll = {}",
            st.roll_vis
        );
    }

    #[test]
    fn heading_is_compass_degrees() {
        let (_, out) = simulate(&[], 1);
        assert!(
            out.hud_heading.abs() < 1.0,
            "spawn faces north, heading = {}",
            out.hud_heading
        );
        let (_, out) = simulate(&[EFW_KEY_D], 90);
        // ~1.15 rad/s for 1.5 s ≈ 99°: due east-ish, definitely in the eastern quadrant.
        assert!(
            out.hud_heading > 60.0 && out.hud_heading < 150.0,
            "a right turn should raise the compass heading toward east, got {}",
            out.hud_heading
        );
    }

    #[test]
    fn stays_submerged_when_trimmed() {
        // Neutral buoyancy: the sub must not bob up to the surface on its own.
        let (st, _) = simulate(&[], 300);
        assert!(
            st.sub_pos[1] < -7.0,
            "sub rose out of the water, y = {}",
            st.sub_pos[1]
        );
        assert!(
            st.sub_pos[1] > -10.0,
            "sub sank without input, y = {}",
            st.sub_pos[1]
        );
    }

    #[test]
    fn surface_start_sinks_back_into_water() {
        let mut st = SimState::fresh();
        st.sub_pos[1] = 1.5; // old "floating above the waterline" pose
        let (st, _) = simulate_from(st, &[], 240);
        assert!(
            st.sub_pos[1] < 0.5,
            "sub should settle into the water, y = {}",
            st.sub_pos[1]
        );
    }
}
