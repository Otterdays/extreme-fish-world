//! Session persistence (`state/session.toml`): the sub/camera state survives host restarts
//! and automatic relaunches after host-code rebuilds (DESIGN §4.11).

use std::path::Path;

use orr_game_api::EfwSession;

pub fn load(path: &Path) -> Option<EfwSession> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut s = EfwSession::default();
    let mut any = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let Ok(v) = value.trim().parse::<f64>() else {
            continue;
        };
        let v = v as f32;
        match key {
            "sub_x" => s.sub_pos[0] = v,
            "sub_y" => s.sub_pos[1] = v,
            "sub_z" => s.sub_pos[2] = v,
            "sub_yaw" => s.sub_yaw = v,
            "cam_yaw" => s.cam_yaw = v,
            "cam_pitch" => s.cam_pitch = v,
            "cam_dist" => s.cam_dist = v,
            "flags" => s.flags = v as u32,
            "seed" => s.seed = v as u32,
            "time" => s.time = v as f64,
            _ => continue,
        }
        any = true;
    }
    if any {
        Some(s)
    } else {
        None
    }
}

pub fn save(path: &Path, s: &EfwSession) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = format!(
        "# EXTREME FISH WORLD session (auto-saved)\n\
         sub_x = {}\nsub_y = {}\nsub_z = {}\n\
         sub_yaw = {}\ncam_yaw = {}\ncam_pitch = {}\ncam_dist = {}\n\
         flags = {}\nseed = {}\ntime = {}\n",
        s.sub_pos[0],
        s.sub_pos[1],
        s.sub_pos[2],
        s.sub_yaw,
        s.cam_yaw,
        s.cam_pitch,
        s.cam_dist,
        s.flags,
        s.seed,
        s.time,
    );
    std::fs::write(path, text)
}
