//! Saving a world and restoring it.
//!
//! A save is the whole state of a world, all of it in the data store and the scheduler: every entity
//! with its components, tags and relations; the world-wide values of [`Sim::singleton`]s; the def table;
//! the tags and relations data declared; the pending events and the clock. Restoring it builds that world
//! again without reading any mod's data and without setting anything up (see [`Sim::on_new_world`]):
//! code registers as it always does, the saved state is put back, and [`Sim::on_ready`] hooks derive
//! what is kept outside the store.
//!
//! Every entity comes back under its own id, generation included, and the entity ids flecs will hand
//! out next are the ones it would have handed out had the world gone on running, so every [`Ent`] held
//! anywhere in the state, and anything derived from one, stays true. That needs registration to leave
//! the world exactly as it did when the save was made, so a save can only be restored by the same build
//! of the same mods; restoring checks this and refuses otherwise.
//!
//! The format is a stream of JSON values: a header, then records, each an array whose first element
//! names it, some followed by a component value. Values are written and read one at a time, straight
//! between the store and the stream, so neither holds a second copy of the world.

use crate::Sim;
use crate::schedule::{Event, EventId};
use crate::store::{Ent, Input, Kind};
use crate::time::Time;
use anyhow::{Context, Result, anyhow, bail};
use flecs_ecs::prelude::*;
use flecs_ecs::sys;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

const FORMAT: &str = "worldsim-save";
const VERSION: u32 = 1;

/// What registration left in the world, before any data or state: the entities registration made,
/// which a save leaves out because registering makes them again, and a fingerprint of the entity index
/// and the names registered, which must be the same for a save to be restored.
pub(crate) struct Registered {
    fingerprint: u64,
    entities: HashSet<u64>,
    names: usize,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    version: u32,
    mods: Vec<(String, String)>,
    registration: String,
    now: Time,
    last_event: u64,
    max_id: u64,
}

/// The ids in flecs' entity index: the live ones, then the dead ones in the order they will be reused.
fn entity_index(world: &World) -> (Vec<u64>, Vec<u64>) {
    // SAFETY: the array is owned by the world and read before anything changes it.
    unsafe {
        let all = sys::ecs_get_entities(world.ptr_mut());
        let ids = std::slice::from_raw_parts(all.ids, all.count as usize);
        let (alive, dead) = ids.split_at(all.alive_count as usize);
        (alive.to_vec(), dead.to_vec())
    }
}

fn max_id(world: &World) -> u64 {
    // SAFETY: plain read on a live world.
    unsafe { sys::ecs_get_max_id(world.ptr_mut()) }
}

fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

/// Entities made by flecs itself rather than by a mod's state: component and observer entities, which
/// registration makes, including any registered on first use after it.
fn is_machinery(world: &World, id: u64) -> bool {
    let v = world.entity_from_id(id);
    // SAFETY: reading an id constant flecs initialises before any world exists.
    let component = unsafe { sys::FLECS_IDEcsComponentID_ };
    v.has(component) || v.has(flecs::Observer::ID) || v.has(flecs::Query::ID)
}

/// Observers registered by mods, which must not react to a world being put back as it was.
fn mod_observers(world: &World) -> Vec<u64> {
    let (alive, _) = entity_index(world);
    alive
        .into_iter()
        .filter(|&id| {
            // SAFETY: plain read on a live entity.
            world.entity_from_id(id).has(flecs::Observer::ID)
                && unsafe { sys::ecs_get_parent(world.ptr_mut(), id) } == 0
        })
        .collect()
}

fn enable(world: &World, ids: &[u64], on: bool) {
    for &id in ids {
        // SAFETY: `id` is a live observer entity.
        unsafe { sys::ecs_enable(world.ptr_mut(), id, on) };
    }
}

/// Makes `id` alive, generation included, failing if another generation of it is.
fn make_alive(world: *mut sys::ecs_world_t, id: u64) -> Result<()> {
    // SAFETY: plain entity index operations on a live world.
    let current = unsafe { sys::ecs_get_alive(world, id & 0xFFFF_FFFF) };
    if current != 0 && current != id {
        bail!("entity {id} is taken by {current} already: the save does not fit this build");
    }
    unsafe { sys::ecs_make_alive(world, id) };
    Ok(())
}

/// Makes `dead` the ids flecs reuses next, in that order, as they were in the saved world.
fn reuse_in_order(world: *mut sys::ecs_world_t, dead: &[u64]) -> Result<()> {
    // Each is made alive one generation back, since deleting moves it on by one; all first, since making
    // an id alive reorders the ids waiting to be reused. Deleting an id makes it the next to be reused,
    // so deleting the list backwards leaves them to be reused in the saved order.
    let mut before = Vec::with_capacity(dead.len());
    for &d in dead {
        let generation = d >> 32;
        if generation == 0 {
            bail!("dead entity {d} has no earlier generation");
        }
        let b = ((generation - 1) << 32) | (d & 0xFFFF_FFFF);
        make_alive(world, b)?;
        before.push(b);
    }
    for &b in before.iter().rev() {
        // SAFETY: `b` is alive.
        unsafe { sys::ecs_delete(world, b) };
    }
    Ok(())
}

/// `entities` ordered so that every kind comes before what is an instance of it (`IsA`). Restoring them in
/// this order gives each kind all it holds before anything is made an instance of it, which flecs needs:
/// what an instance gets from a kind is worked out the first time anything becomes an instance of it.
fn kinds_first(world: &World, entities: &[u64]) -> Vec<u64> {
    let set: HashSet<u64> = entities.iter().copied().collect();
    let mut done = HashSet::with_capacity(entities.len());
    let mut out = Vec::with_capacity(entities.len());
    for &root in entities {
        let mut stack = vec![(root, false)];
        while let Some((id, expanded)) = stack.pop() {
            if done.contains(&id) {
                continue;
            }
            if expanded {
                done.insert(id);
                out.push(id);
                continue;
            }
            stack.push((id, true));
            world.entity_from_id(id).each_target(flecs::IsA::ID, |t| {
                let k = *t.id();
                if set.contains(&k) && !done.contains(&k) {
                    stack.push((k, false));
                }
            });
        }
    }
    out
}

/// A named id on an entity, as a save records it.
enum Held {
    Tag(String),
    Component(String),
    Relation(String, u64),
}

/// Writes one value of a save, on a line of its own.
fn rec<T: Serialize + ?Sized>(out: &mut dyn Write, v: &T) -> Result<()> {
    serde_json::to_writer(&mut *out, v)?;
    out.write_all(b"\n")?;
    Ok(())
}

impl Sim {
    /// Records what registration made. Called once every code module has registered and before any
    /// data loads or state is restored.
    pub(crate) fn mark_registered(&mut self) {
        let (alive, dead) = entity_index(&self.world);
        let mut h = 0xcbf2_9ce4_8422_2325;
        for id in alive.iter().chain(&dead) {
            h = fnv(h, &id.to_le_bytes());
        }
        h = fnv(h, &(alive.len() as u64).to_le_bytes());
        h = fnv(h, &max_id(&self.world).to_le_bytes());
        for info in self.names.iter() {
            h = fnv(h, info.name.as_bytes());
            h = fnv(h, &info.id.to_le_bytes());
        }
        for k in &self.kinds {
            h = fnv(h, k.name.as_bytes());
        }
        self.registered = Some(Registered {
            fingerprint: h,
            entities: alive.into_iter().collect(),
            names: self.names.len(),
        });
    }

    fn registration(&self) -> Result<&Registered> {
        self.registered
            .as_ref()
            .ok_or_else(|| anyhow!("the world was not built by the mod host"))
    }

    /// The named ids `id` holds, or an error naming what it holds that no mod registered (and so could
    /// not be saved). Ids flecs keeps on everything (`IsA`, `Prefab`) are left to the caller.
    fn held(&self, id: u64, strict: bool) -> Result<Vec<Held>> {
        let view = self.world.entity_from_id(id);
        let mut out = Vec::new();
        let mut unnamed = Vec::new();
        view.each_component(|c| {
            if c.is_pair() {
                let (rel, target) = (*c.first_id().id(), *c.second_id().id());
                if rel == flecs::IsA::ID {
                    return;
                }
                match self.names.by_id(rel) {
                    Some(info) if info.kind == Kind::Relation => {
                        out.push(Held::Relation(info.name.clone(), target))
                    }
                    _ => unnamed.push(format!("({rel}, {target})")),
                }
            } else {
                let cid = *c.entity_view().id();
                if cid == flecs::Prefab::ID {
                    return;
                }
                match self.names.by_id(cid) {
                    Some(info) if info.kind == Kind::Component => {
                        out.push(Held::Component(info.name.clone()))
                    }
                    Some(info) if info.kind == Kind::Tag => out.push(Held::Tag(info.name.clone())),
                    _ => unnamed.push(cid.to_string()),
                }
            }
        });
        // Relations that do not fragment tables are not in the entity's type.
        for info in self.names.iter().filter(|i| i.kind == Kind::Relation) {
            if !self
                .world
                .entity_from_id(info.id)
                .has(flecs::DontFragment::ID)
            {
                continue;
            }
            let mut i = 0;
            while let Some(t) = view.target(info.id, i) {
                out.push(Held::Relation(info.name.clone(), *t.id()));
                i += 1;
            }
        }
        if strict && !unnamed.is_empty() {
            bail!(
                "entity {id} holds ids no mod registered by name, which cannot be saved: {}",
                unnamed.join(", ")
            );
        }
        Ok(out)
    }

    /// Writes what `id` holds by name: a record of its tags and relations, then one per component.
    /// `strict` is as for [`Sim::held`].
    fn save_held(&self, out: &mut dyn Write, id: u64, strict: bool) -> Result<()> {
        let held = self.held(id, strict)?;
        let mut tags = Vec::new();
        let mut rels = Vec::new();
        for h in &held {
            match h {
                Held::Tag(n) => tags.push(n.as_str()),
                Held::Relation(n, t) => rels.push((n.as_str(), *t)),
                Held::Component(_) => {}
            }
        }
        if !tags.is_empty() || !rels.is_empty() {
            rec(out, &("d", id, tags, rels))?;
        }
        for h in &held {
            if let Held::Component(name) = h {
                rec(out, &("c", id, name))?;
                let info = self.names.by_name(name).expect("named");
                info.write(&self.world, Entity::new(id), out)
                    .map_err(|e| anyhow!("{name} on entity {id}: {e}"))?;
                out.write_all(b"\n")?;
            }
        }
        Ok(())
    }

    /// Writes the whole state of the world to `out`. See the [module docs](self).
    pub fn save(&self, out: &mut dyn Write) -> Result<()> {
        let reg = self.registration()?;
        let (alive, dead) = entity_index(&self.world);
        rec(
            out,
            &Header {
                format: FORMAT.into(),
                version: VERSION,
                mods: self.mods.clone(),
                registration: format!("{:016x}", reg.fingerprint),
                now: self.now(),
                last_event: self.sched.last_id(),
                max_id: max_id(&self.world),
            },
        )?;

        let declared: Vec<(&str, Kind, u64)> = self
            .names
            .iter()
            .skip(reg.names)
            .map(|i| (i.name.as_str(), i.kind, i.id))
            .collect();
        rec(out, &("names", declared))?;

        let world_entities: Vec<u64> = alive
            .iter()
            .copied()
            .filter(|id| !reg.entities.contains(id) && !is_machinery(&self.world, *id))
            .collect();
        for &id in &world_entities {
            let prefab = self.world.entity_from_id(id).has(flecs::Prefab::ID);
            rec(out, &("e", id, prefab))?;
        }
        for part in dead.chunks(4096) {
            rec(out, &("dead", part))?;
        }

        for id in kinds_first(&self.world, &world_entities) {
            let mut kinds = Vec::new();
            self.world
                .entity_from_id(id)
                .each_target(flecs::IsA::ID, |t| kinds.push(*t.id()));
            if !kinds.is_empty() {
                rec(out, &("isa", id, kinds))?;
            }
            self.save_held(out, id, true)?;
        }
        for id in alive.iter().copied().filter(|id| reg.entities.contains(id)) {
            self.save_held(out, id, false)?;
        }

        for (name, e) in self.defs.iter() {
            rec(out, &("def", name, e))?;
        }
        for ev in self.sched.pending_list() {
            rec(
                out,
                &(
                    "ev",
                    ev.id.0,
                    ev.at,
                    self.event_kind_name(ev.kind),
                    ev.subject,
                    ev.arg,
                ),
            )?;
        }
        rec(out, &("end",))?;
        out.flush()?;
        Ok(())
    }

    /// Saves the world to `path`, replacing what is there only once the new save is complete and on disk.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("tmp");
        let file =
            std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let mut w = BufWriter::with_capacity(1 << 16, file);
        self.save(&mut w)?;
        let file = w.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
            && let Ok(d) = std::fs::File::open(dir)
        {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// Puts a saved world back into this one, which code has registered into and nothing else. See the
    /// [module docs](self).
    pub(crate) fn restore(&mut self, input: &mut dyn Read) -> Result<()> {
        let mut de: Input = serde_json::Deserializer::from_reader(input);
        let header = Header::deserialize(&mut de).context("reading the save's header")?;
        if header.format != FORMAT || header.version != VERSION {
            bail!(
                "not a save this build reads ({} version {})",
                header.format,
                header.version
            );
        }
        if header.mods != self.mods {
            bail!(
                "the save was made with mods {:?}, and these are {:?}",
                header.mods,
                self.mods
            );
        }
        let fingerprint = format!("{:016x}", self.registration()?.fingerprint);
        if header.registration != fingerprint {
            bail!(
                "the save was made by another build of these mods (registration {}, here {fingerprint})",
                header.registration
            );
        }

        let observers = mod_observers(&self.world);
        enable(&self.world, &observers, false);
        let result = self.restore_records(&mut de, &header);
        enable(&self.world, &observers, true);
        result?;
        de.end().context("after the end of the save")?;
        Ok(())
    }

    fn restore_records(&mut self, de: &mut Input, header: &Header) -> Result<()> {
        let world = self.world.ptr_mut();
        let make_alive = |id: u64| make_alive(world, id);
        let mut events = Vec::new();
        let mut dead = Vec::new();
        let mut world_entities = HashSet::new();
        // The world entity being restored, and what of it has been restored: anything else it holds came
        // from its kinds when it became an instance of them, and is taken off again once it is complete.
        let mut current: Option<(u64, HashSet<(u64, u64)>)> = None;
        let low = |id: u64| id & 0xFFFF_FFFF;
        loop {
            let rec = Value::deserialize(&mut *de).context("reading a record")?;
            let tag = rec.get(0).and_then(Value::as_str).unwrap_or_default();
            if tag != "dead" && !dead.is_empty() {
                reuse_in_order(world, &std::mem::take(&mut dead))?;
            }
            let field = |i: usize| rec.get(i).cloned().unwrap_or(Value::Null);
            let id = || field(1).as_u64().ok_or_else(|| anyhow!("bad record {rec}"));
            if matches!(tag, "isa" | "d" | "c") {
                let e = id()?;
                if current.as_ref().is_none_or(|(c, _)| *c != e) {
                    if let Some((c, kept)) = current.take() {
                        self.finish_entity(c, &kept);
                    }
                    if world_entities.contains(&e) {
                        current = Some((e, HashSet::new()));
                    }
                }
            } else if let Some((c, kept)) = current.take() {
                self.finish_entity(c, &kept);
            }
            let mut keep = |k: (u64, u64)| {
                if let Some((_, kept)) = current.as_mut() {
                    kept.insert(k);
                }
            };
            match tag {
                "names" => {
                    let list: Vec<(String, Kind, u64)> = serde_json::from_value(field(1))?;
                    for (name, kind, id) in list {
                        make_alive(id)?;
                        self.names
                            .restore_runtime(&name, kind, id)
                            .map_err(anyhow::Error::msg)?;
                    }
                }
                "e" => {
                    let e = id()?;
                    make_alive(e)?;
                    world_entities.insert(e);
                    if field(2).as_bool() == Some(true) {
                        self.world.entity_from_id(e).add(flecs::Prefab::ID);
                    }
                }
                "dead" => {
                    let part: Vec<u64> = serde_json::from_value(field(1))?;
                    dead.extend(part);
                }
                "isa" => {
                    let view = self.world.entity_from_id(id()?);
                    let kinds: Vec<u64> = serde_json::from_value(field(2))?;
                    for k in kinds {
                        view.add((flecs::IsA::ID, k));
                    }
                }
                "d" => {
                    let view = self.world.entity_from_id(id()?);
                    let tags: Vec<String> = serde_json::from_value(field(2))?;
                    for t in tags {
                        let t = self
                            .names
                            .id(&t)
                            .ok_or_else(|| anyhow!("unknown tag {t:?}"))?;
                        view.add(t);
                        keep((t, 0));
                    }
                    let rels: Vec<(String, u64)> = serde_json::from_value(field(3))?;
                    for (r, t) in rels {
                        let rel = self
                            .names
                            .id(&r)
                            .ok_or_else(|| anyhow!("unknown relation {r:?}"))?;
                        view.add((rel, t));
                        keep((rel, low(t)));
                    }
                }
                "c" => {
                    let e = id()?;
                    let name = field(2);
                    let name = name.as_str().unwrap_or_default();
                    let info = self
                        .names
                        .by_name(name)
                        .ok_or_else(|| anyhow!("unknown component {name:?}"))?;
                    info.read(&self.world, Entity::new(e), de)
                        .map_err(|err| anyhow!("{name} on entity {e}: {err}"))?;
                    keep((info.id, 0));
                }
                "def" => {
                    let name = field(1);
                    let e: Ent = serde_json::from_value(field(2))?;
                    self.defs
                        .insert(name.as_str().unwrap_or_default().to_string(), e);
                }
                "ev" => {
                    let kind_name = field(3);
                    let kind_name = kind_name.as_str().unwrap_or_default();
                    let kind = self
                        .event_kind(kind_name)
                        .ok_or_else(|| anyhow!("unknown event kind {kind_name:?}"))?;
                    events.push(Event {
                        id: EventId(id()?),
                        at: serde_json::from_value(field(2))?,
                        kind,
                        subject: serde_json::from_value(field(4))?,
                        arg: field(5).as_u64().unwrap_or_default(),
                    });
                }
                "end" => break,
                _ => bail!("unknown record {rec}"),
            }
        }
        if max_id(&self.world) != header.max_id {
            bail!(
                "restored entity ids end at {}, and the save's at {}",
                max_id(&self.world),
                header.max_id
            );
        }
        self.sched.restore(header.now, events, header.last_event);
        Ok(())
    }

    /// Takes off a restored entity what it was not saved with: what becoming an instance of its kinds
    /// gave it that it had given up. `kept` holds what was restored, as `(id, 0)` or `(relation, target)`
    /// with the target's generation left out, as flecs keeps pairs.
    fn finish_entity(&self, e: u64, kept: &HashSet<(u64, u64)>) {
        let view = self.world.entity_from_id(e);
        let mut extra = Vec::new();
        view.each_component(|c| {
            let id = *c.id();
            if c.is_pair() {
                let (rel, target) = (*c.first_id().id(), *c.second_id().id());
                if rel != flecs::IsA::ID && !kept.contains(&(rel, target & 0xFFFF_FFFF)) {
                    extra.push(id);
                }
            } else if id != flecs::Prefab::ID && !kept.contains(&(id, 0)) {
                extra.push(id);
            }
        });
        for id in extra {
            view.remove(id);
        }
    }
}
