//! The mod host.
//!
//! A mod is a directory holding `mod.toml` and, optionally, a `data/` directory of data files:
//!
//! ```toml
//! id = "needs"            # namespace of everything the mod registers or defines
//! version = "0.1.0"
//! depends = ["base"]      # loaded first; the only mods whose names this one may use
//! code = true             # a code module with this id must be present
//! ```
//!
//! Code modules are [`Mod`] implementations. They are linked Rust crates for now; the interface is kept
//! to what a WASM module could implement: a registration entry point that calls [`Sim`], and handlers
//! that receive `&mut Sim`. A data-only mod has `code = false`.
//!
//! Load order: mods are sorted so that dependencies come first (ties by id, so the order is
//! deterministic). For each mod in order, its code registers, then its data loads. When every mod is
//! loaded, ready hooks run in the same order.

use crate::{Sim, data};
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub trait Mod {
    fn id(&self) -> &str;
    /// Registers components, event handlers, signals, resources, transitions and ready hooks.
    fn register(&self, sim: &mut Sim) -> Result<()>;
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub depends: Vec<String>,
    #[serde(default)]
    pub code: bool,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct ModSource {
    pub manifest: Manifest,
    pub dir: PathBuf,
}

impl ModSource {
    pub fn read(dir: &Path) -> Result<Self> {
        let path = dir.join("mod.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let manifest: Manifest =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        if manifest.id.is_empty() || manifest.id.contains([':', '/', ' ']) {
            bail!("{}: invalid mod id {:?}", path.display(), manifest.id);
        }
        Ok(ModSource {
            manifest,
            dir: dir.to_path_buf(),
        })
    }
}

/// Finds every mod directory (one containing `mod.toml`) directly under each root.
pub fn discover(roots: &[PathBuf]) -> Result<Vec<ModSource>> {
    let mut out = Vec::new();
    for root in roots {
        let mut dirs: Vec<_> = std::fs::read_dir(root)
            .with_context(|| format!("reading mod root {}", root.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.join("mod.toml").is_file())
            .collect();
        dirs.sort();
        for d in dirs {
            out.push(ModSource::read(&d)?);
        }
    }
    Ok(out)
}

/// Orders mods so that each comes after its dependencies.
pub fn order(mods: Vec<ModSource>) -> Result<Vec<ModSource>> {
    let mut by_id: BTreeMap<String, ModSource> = BTreeMap::new();
    for m in mods {
        let id = m.manifest.id.clone();
        if by_id.insert(id.clone(), m).is_some() {
            bail!("mod {id:?} found twice");
        }
    }
    let mut out = Vec::new();
    let mut state: HashMap<String, u8> = HashMap::new(); // 1 = visiting, 2 = done
    fn visit(
        id: &str,
        by_id: &BTreeMap<String, ModSource>,
        state: &mut HashMap<String, u8>,
        out: &mut Vec<ModSource>,
    ) -> Result<()> {
        match state.get(id) {
            Some(2) => return Ok(()),
            Some(1) => bail!("dependency cycle through mod {id:?}"),
            _ => {}
        }
        let m = by_id.get(id).ok_or_else(|| anyhow!("missing mod {id:?}"))?;
        state.insert(id.to_string(), 1);
        for d in &m.manifest.depends {
            visit(d, by_id, state, out).with_context(|| format!("required by {id:?}"))?;
        }
        state.insert(id.to_string(), 2);
        out.push(m.clone());
        Ok(())
    }
    for id in by_id.keys() {
        visit(id, &by_id, &mut state, &mut out)?;
    }
    Ok(out)
}

/// Loads the given mods into `sim` and runs ready hooks. `code` supplies the code modules by id.
pub fn load(sim: &mut Sim, mods: Vec<ModSource>, code: &[&dyn Mod]) -> Result<Vec<Manifest>> {
    let ordered = order(mods)?;
    let code: HashMap<&str, &dyn Mod> = code.iter().map(|m| (m.id(), *m)).collect();
    for m in &ordered {
        let id = m.manifest.id.as_str();
        sim.set_namespace(id);
        if m.manifest.code {
            let module = code
                .get(id)
                .ok_or_else(|| anyhow!("mod {id:?} needs a code module, and none is linked"))?;
            module
                .register(sim)
                .with_context(|| format!("registering mod {id:?}"))?;
        }
        sim.set_namespace("");
        let data_dir = m.dir.join("data");
        if data_dir.is_dir() {
            data::load_dir(sim, id, &data_dir)
                .with_context(|| format!("loading data of mod {id:?}"))?;
        }
    }
    sim.run_ready()?;
    Ok(ordered.into_iter().map(|m| m.manifest).collect())
}
