//! The headless worldsim server: loads mods into a world and serves it to clients.

pub mod creator;
pub mod http;
pub mod net;
pub mod persist;
pub mod protocol;

use anyhow::Context;
use std::path::{Path, PathBuf};
use worldsim_engine::Sim;
use worldsim_engine::modhost::{self, Manifest, Mod};

/// Code modules linked into this binary. A mod directory with `code = true` needs its module here.
pub fn code_modules() -> Vec<&'static dyn Mod> {
    vec![
        &worldsim_base::Base,
        &worldsim_needs::NeedsMod,
        &worldsim_society::SocietyMod,
        &worldsim_mind::MindMod,
        &worldsim_social::SocialMod,
        &worldsim_body::BodyMod,
        &worldsim_food::FoodMod,
        &worldsim_clothing::ClothingMod,
    ]
}

/// Builds a new world from every mod found directly under the given roots.
pub fn load_world(roots: &[PathBuf]) -> anyhow::Result<(Sim, Vec<Manifest>)> {
    let mods = modhost::discover(roots)?;
    let dirs: Vec<PathBuf> = mods.iter().map(|m| m.dir.clone()).collect();
    let mut sim = Sim::new();
    sim.insert_res(protocol::Icons::load(&dirs)?);
    let manifests = modhost::load(&mut sim, mods, &code_modules())?;
    Ok((sim, manifests))
}

/// Restores the world saved at `save`, with every mod found directly under the given roots (the mods
/// it was saved with).
pub fn restore_world(roots: &[PathBuf], save: &Path) -> anyhow::Result<(Sim, Vec<Manifest>)> {
    let mods = modhost::discover(roots)?;
    let dirs: Vec<PathBuf> = mods.iter().map(|m| m.dir.clone()).collect();
    let mut sim = Sim::new();
    sim.insert_res(protocol::Icons::load(&dirs)?);
    let file = std::fs::File::open(save).with_context(|| format!("opening {}", save.display()))?;
    let mut input = std::io::BufReader::with_capacity(1 << 16, file);
    let manifests = modhost::restore(&mut sim, mods, &code_modules(), &mut input)
        .with_context(|| format!("restoring {}", save.display()))?;
    Ok((sim, manifests))
}

/// Resident and peak memory of this process in KiB, from /proc (Linux only).
pub fn memory_kib() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
    };
    Some((field("VmRSS:")?, field("VmHWM:")?))
}
