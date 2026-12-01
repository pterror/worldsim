//! Data files: setting content as data.
//!
//! A mod's data is a directory of TOML files, read in path order. Each file may contain:
//!
//! ```toml
//! [declare]                       # vocabulary with no code behind it
//! tags = ["town:Haunted"]
//! relations = ["town:Overlooks"]
//!
//! [[def]]                         # a new entity with a stable id
//! id = "place/park"               # relative ids are prefixed with the mod id: "town:place/park"
//! prefab = false                  # prefabs are templates (item kinds, materials), not things in the world
//! is_a = "base:place/outdoor"     # inherit components from one or more prefabs
//! tags = ["town:Haunted"]
//! relations = [["base:In", "place/town"]]
//! components."base:Name" = { text = "the park" }
//!
//! [[patch]]                       # change a def from a mod this one depends on
//! id = "base:material/cotton"
//! components."base:Material" = { density_kg_m3 = 1500.0 }
//! remove = ["base:Fragile"]
//!
//! [singleton."base:WorldStart"]   # a world-wide component value
//! at = "2026-06-01T07:00"
//! ```
//!
//! Component values are the component's serde form. Entity references inside them may be def id strings.
//! All defs of a mod exist before any of its components are set, so references within a mod may point
//! forwards; references to other mods must point to dependencies.

use crate::Sim;
use crate::store::{Ent, Kind, qualify};
use anyhow::{Context, Result, anyhow, bail};
use flecs_ecs::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    declare: Declare,
    #[serde(default)]
    def: Vec<Entry>,
    #[serde(default)]
    patch: Vec<Entry>,
    #[serde(default)]
    singleton: BTreeMap<String, Value>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Declare {
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    relations: Vec<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(untagged)]
enum OneOrMany {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn list(&self) -> Vec<String> {
        match self {
            OneOrMany::None => vec![],
            OneOrMany::One(s) => vec![s.clone()],
            OneOrMany::Many(v) => v.clone(),
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    #[serde(default)]
    prefab: bool,
    #[serde(default)]
    is_a: OneOrMany,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    relations: Vec<(String, String)>,
    #[serde(default)]
    components: BTreeMap<String, Value>,
    #[serde(default)]
    remove: Vec<String>,
}

fn files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "toml") {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Loads every data file under `dir` into the world, as mod `ns`.
pub fn load_dir(sim: &mut Sim, ns: &str, dir: &Path) -> Result<()> {
    let mut sources = Vec::new();
    for path in files_in(dir)? {
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        sources.push((path.display().to_string(), text));
    }
    load_sources(sim, ns, &sources)
}

/// Loads data given as (label, TOML text) pairs, as mod `ns`. Used for embedded data and tests.
pub fn load_sources(sim: &mut Sim, ns: &str, sources: &[(String, String)]) -> Result<()> {
    let mut files = Vec::new();
    for (label, text) in sources {
        let f: File = toml::from_str(text).with_context(|| format!("parsing {label}"))?;
        files.push((label.clone(), f));
    }

    let prev_ns = sim.namespace().to_string();
    sim.set_namespace(ns);
    let result = load_files(sim, ns, &files);
    sim.set_namespace(&prev_ns);
    result
}

fn load_files(sim: &mut Sim, ns: &str, files: &[(String, File)]) -> Result<()> {
    for (label, f) in files {
        for t in &f.declare.tags {
            sim.runtime_id(t, Kind::Tag)
                .with_context(|| label.clone())?;
        }
        for r in &f.declare.relations {
            sim.runtime_id(r, Kind::Relation)
                .with_context(|| label.clone())?;
        }
    }

    // Pass 1: every def exists, so references can resolve regardless of order.
    let mut new_defs: Vec<(String, Ent, &Entry)> = Vec::new();
    for (label, f) in files {
        for e in &f.def {
            let full = qualify(ns, &e.id);
            if !full.starts_with(&format!("{ns}:")) {
                bail!(
                    "{label}: def {full:?} is outside namespace {ns:?}; use [[patch]] to change another mod's def"
                );
            }
            if sim.defs.get(&full).is_some() {
                bail!("{label}: def {full:?} defined twice");
            }
            let ent: Ent = if e.prefab {
                sim.world.prefab().into()
            } else {
                sim.world.entity().into()
            };
            sim.defs.insert(full.clone(), ent);
            new_defs.push((label.clone(), ent, e));
        }
    }
    let mut patches: Vec<(String, Ent, &Entry)> = Vec::new();
    for (label, f) in files {
        for e in &f.patch {
            let full = qualify(ns, &e.id);
            let ent = sim
                .defs
                .get(&full)
                .ok_or_else(|| anyhow!("{label}: patch target {full:?} does not exist"))?;
            patches.push((label.clone(), ent, e));
        }
    }

    // Pass 2: inheritance and own values, parents first, so that a prefab is complete before anything
    // instantiates it, and an entity's own values override what it inherits.
    let mut entries: HashMap<Ent, Vec<(&str, &Entry)>> = HashMap::new();
    let mut order = Vec::new();
    for (label, ent, e) in new_defs.iter().chain(patches.iter()) {
        if !entries.contains_key(ent) {
            order.push(*ent);
        }
        entries.entry(*ent).or_default().push((label.as_str(), *e));
    }
    struct Walk<'a> {
        ns: &'a str,
        entries: &'a HashMap<Ent, Vec<(&'a str, &'a Entry)>>,
        done: HashSet<Ent>,
        visiting: HashSet<Ent>,
    }
    fn visit(sim: &mut Sim, w: &mut Walk, e: Ent) -> Result<()> {
        if w.done.contains(&e) || !w.entries.contains_key(&e) {
            return Ok(());
        }
        if !w.visiting.insert(e) {
            bail!("is_a cycle through {:?}", sim.defs.name_of(e));
        }
        for &(label, entry) in &w.entries[&e] {
            for p in entry.is_a.list() {
                let full = qualify(w.ns, &p);
                let pe = sim
                    .defs
                    .get(&full)
                    .ok_or_else(|| anyhow!("{label}: is_a {full:?} does not exist"))?;
                visit(sim, w, pe)?;
                e.view(&sim.world).is_a(Entity::new(pe.0));
            }
        }
        for &(label, entry) in &w.entries[&e] {
            apply_entry(sim, w.ns, e, entry)
                .with_context(|| format!("{label}: {}", qualify(w.ns, &entry.id)))?;
        }
        w.visiting.remove(&e);
        w.done.insert(e);
        Ok(())
    }
    let mut walk = Walk {
        ns,
        entries: &entries,
        done: HashSet::new(),
        visiting: HashSet::new(),
    };
    for e in order {
        visit(sim, &mut walk, e)?;
    }

    for (label, f) in files {
        for (name, v) in &f.singleton {
            let id = sim
                .names
                .id(name)
                .ok_or_else(|| anyhow!("{label}: unknown singleton component {name:?}"))?;
            let defs = &sim.defs;
            defs.resolving(ns, || {
                sim.names
                    .set_json(&sim.world, Entity::new(id), name, v.clone())
            })
            .map_err(anyhow::Error::msg)
            .with_context(|| label.clone())?;
        }
    }
    Ok(())
}

fn apply_entry(sim: &mut Sim, ns: &str, ent: Ent, e: &Entry) -> Result<()> {
    let view = ent.view(&sim.world);
    for t in &e.tags {
        let info = sim
            .names
            .by_name(t)
            .ok_or_else(|| anyhow!("unknown tag {t:?}"))?;
        if info.kind != Kind::Tag {
            bail!("{t:?} is not a tag");
        }
        view.add(info.id);
    }
    for (rel, target) in &e.relations {
        let info = sim
            .names
            .by_name(rel)
            .ok_or_else(|| anyhow!("unknown relation {rel:?}"))?;
        if info.kind != Kind::Relation {
            bail!("{rel:?} is not a relation");
        }
        let full = qualify(ns, target);
        let t = sim
            .defs
            .get(&full)
            .ok_or_else(|| anyhow!("relation target {full:?} does not exist"))?;
        view.add((Entity::new(info.id), Entity::new(t.0)));
    }
    for (name, v) in &e.components {
        let defs = &sim.defs;
        defs.resolving(ns, || {
            sim.names
                .set_json(&sim.world, Entity::new(ent.0), name, v.clone())
        })
        .map_err(anyhow::Error::msg)?;
    }
    for name in &e.remove {
        let id = sim
            .names
            .id(name)
            .ok_or_else(|| anyhow!("unknown component {name:?}"))?;
        view.remove(Entity::new(id));
    }
    Ok(())
}
