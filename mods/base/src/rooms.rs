//! Buildings at variable resolution: the transition `base:rooms` between a building as one place and the
//! building as its floors and rooms.
//!
//! A building with a [`Layout`] (data: its floors and rooms, the room kinds, the ways between them and the
//! room that opens onto the outside) is coarse while nobody external is near: one place holding everything
//! in it, joined to the outside by its own exits. Refining makes its floors and rooms from the layout,
//! moves its exits to the room that opens outside, and puts everything inside where it was when the
//! building was last fine ([`WasIn`]) or else where it belongs ([`space::room_for`]). Coarsening folds it
//! back. The transition conserves exactly what is in the building: every thing and person inside before is
//! inside after, and nothing else.
//!
//! Rooms made from a layout carry nothing of their own beyond what their kind gives them; a room that has
//! come to hold state of its own (another area's coarse form of what is in it) cannot be folded, and the
//! building stays fine until that state is gone.

use crate::agency::External;
use crate::life::Name;
use crate::space::{self, Exit, Exits, Place, Storey};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use worldsim_engine::store::set_owned;
use worldsim_engine::{Ent, Ledger, Plan, Sim, Transition};

pub const TRANSITION: &str = "base:rooms";

/// How far from an external agent buildings are refined, in exits.
pub const POLICY_HOPS: usize = 1;

/// A way between two rooms of a layout, by their keys.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Way {
    pub to: String,
    /// Walking distance in metres.
    pub distance_m: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RoomPlan {
    /// Names the room within the layout; stable across refinements.
    pub key: String,
    /// The room kind (a prefab place) it is an instance of.
    pub kind: Ent,
    /// Its own name, when the kind's will not do ("the box room").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<Way>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FloorPlan {
    #[serde(default)]
    pub storey: i32,
    pub rooms: Vec<RoomPlan>,
}

/// On a building: its floors and rooms, kept at either resolution. A single floor is laid out without a
/// floor place of its own.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Layout {
    pub floors: Vec<FloorPlan>,
    /// The key of the room the building's own exits lead from.
    pub entry: String,
}

/// On a room or floor made from a layout: its key there (floors are `storey:<n>`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LayoutPart {
    pub key: String,
}

/// On a thing or person inside a coarse building: the key of the room it was in when the building was last
/// fine, so refining puts it back.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct WasIn {
    pub key: String,
}

fn layout(sim: &Sim, b: Ent) -> Option<Layout> {
    if !sim.is_alive(b) {
        return None;
    }
    b.view(&sim.world).try_cloned::<&Layout>()
}

fn part_key(sim: &Sim, e: Ent) -> Option<String> {
    e.view(&sim.world)
        .try_cloned::<&LayoutPart>()
        .map(|p| p.key)
}

/// The places made from `b`'s layout: floors and rooms.
fn parts(sim: &Sim, b: Ent) -> Vec<Ent> {
    space::places_within(sim, b)
        .into_iter()
        .filter(|p| p.view(&sim.world).has(LayoutPart::id()))
        .collect()
}

/// Everything directly in the building or in any of its parts, people included, that is not a place.
fn inside(sim: &Sim, b: Ent) -> Vec<Ent> {
    let mut holders = vec![b];
    holders.extend(parts(sim, b));
    holders
        .into_iter()
        .flat_map(|h| space::contents(sim, h))
        .filter(|e| !space::is_place(sim, *e))
        .collect()
}

fn ledger_of(things: &[Ent]) -> Ledger {
    let mut l = Ledger::new();
    for e in things {
        l.add("base:inside", e.0, 1);
    }
    l
}

/// Whether a made room carries state beyond its kind's and the place's own: then folding it would lose it.
fn has_own_state(sim: &Sim, room: Ent) -> bool {
    let kind = space::kind_of(sim, room);
    let base_own: [u64; 5] = [
        *sim.world.component_id::<Place>(),
        *sim.world.component_id::<Name>(),
        *sim.world.component_id::<Exits>(),
        *sim.world.component_id::<LayoutPart>(),
        *sim.world.component_id::<Storey>(),
    ];
    let mut own = false;
    room.view(&sim.world).each_component(|id| {
        if own || id.is_pair() {
            return;
        }
        let raw = *id.id();
        if base_own.contains(&raw) {
            return;
        }
        if !kind.is_some_and(|k| k.view(&sim.world).has(Entity::new(raw))) {
            own = true;
        }
    });
    own
}

struct RefinePlan {
    building: Ent,
    layout: Layout,
    things: Vec<Ent>,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        ledger_of(&self.things)
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let b = self.building;
        let many_floors = self.layout.floors.len() > 1;
        let mut by_key: HashMap<String, Ent> = HashMap::new();
        for f in &self.layout.floors {
            let holder = if many_floors {
                let floor: Ent = sim.world.entity().into();
                let v = floor.view(&sim.world);
                v.add(Place::id());
                v.set(Storey { n: f.storey });
                v.set(Name {
                    text: storey_name(f.storey),
                });
                v.set(LayoutPart {
                    key: format!("storey:{}", f.storey),
                });
                space::put_in(sim, floor, b);
                floor
            } else {
                b
            };
            for r in &f.rooms {
                let room: Ent = sim.world.entity().is_a(Entity::new(r.kind.0)).into();
                let v = room.view(&sim.world);
                v.add(Place::id());
                if !r.name.is_empty() {
                    set_owned(
                        v,
                        Name {
                            text: r.name.clone(),
                        },
                    );
                }
                v.set(LayoutPart { key: r.key.clone() });
                space::put_in(sim, room, holder);
                by_key.insert(r.key.clone(), room);
            }
        }
        let mut ways: HashMap<Ent, Vec<Exit>> = HashMap::new();
        for r in self.layout.floors.iter().flat_map(|f| &f.rooms) {
            for w in &r.ways {
                let (Some(&a), Some(&z)) = (by_key.get(&r.key), by_key.get(&w.to)) else {
                    continue;
                };
                for (from, to) in [(a, z), (z, a)] {
                    let list = ways.entry(from).or_default();
                    if !list.iter().any(|x| x.to == to) {
                        list.push(Exit {
                            to,
                            distance_m: w.distance_m,
                            one_way: false,
                        });
                    }
                }
            }
        }
        for (room, list) in ways {
            room.view(&sim.world).set(Exits { list });
        }
        let entry = by_key
            .get(&self.layout.entry)
            .copied()
            .or_else(|| by_key.values().next().copied())
            .unwrap_or(b);
        let outside = space::exits(sim, b);
        b.view(&sim.world).remove(Exits::id());
        let mut x = space::exits(sim, entry);
        x.extend(outside.iter().cloned());
        entry.view(&sim.world).set(Exits { list: x });
        retarget(sim, &outside, b, entry);
        for e in &self.things {
            let remembered = e
                .view(&sim.world)
                .try_cloned::<&WasIn>()
                .and_then(|w| by_key.get(&w.key).copied());
            e.view(&sim.world).remove(WasIn::id());
            let room = remembered
                .or_else(|| space::room_for(sim, b, *e))
                .unwrap_or(entry);
            space::put_in(sim, *e, room);
        }
    }
}

fn storey_name(n: i32) -> String {
    match n {
        0 => "ground floor".into(),
        1 => "first floor".into(),
        2 => "second floor".into(),
        3 => "third floor".into(),
        -1 => "basement".into(),
        n if n < 0 => format!("basement level {}", -n),
        n => format!("floor {n}"),
    }
}

/// Points the exits of the places `outside` leads to that go to `from` at `to` instead.
fn retarget(sim: &Sim, outside: &[Exit], from: Ent, to: Ent) {
    let places: HashSet<Ent> = outside.iter().map(|x| x.to).collect();
    for p in places {
        let mut x = space::exits(sim, p);
        let mut changed = false;
        for ex in x.iter_mut().filter(|ex| ex.to == from) {
            ex.to = to;
            changed = true;
        }
        if changed {
            p.view(&sim.world).set(Exits { list: x });
        }
    }
}

struct CoarsenPlan {
    building: Ent,
    things: Vec<(Ent, Option<String>)>,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        let ids: Vec<Ent> = self.things.iter().map(|(e, _)| *e).collect();
        ledger_of(&ids)
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let b = self.building;
        let made = parts(sim, b);
        let mut outside: Vec<Exit> = Vec::new();
        for room in &made {
            for ex in space::exits(sim, *room) {
                if !space::arrives(sim, ex.to, b) && !outside.iter().any(|o| o.to == ex.to) {
                    outside.push(ex);
                }
            }
        }
        for ex in &outside {
            let mut x = space::exits(sim, ex.to);
            x.retain(|back| !made.contains(&back.to));
            if !x.iter().any(|back| back.to == b) {
                x.push(Exit {
                    to: b,
                    distance_m: ex.distance_m,
                    one_way: false,
                });
            }
            ex.to.view(&sim.world).set(Exits { list: x });
        }
        b.view(&sim.world).set(Exits { list: outside });
        for (e, key) in self.things {
            space::put_in(sim, e, b);
            match key {
                Some(key) => e.view(&sim.world).set(WasIn { key }),
                None => e.view(&sim.world).remove(WasIn::id()),
            };
        }
        // Rooms first, then floors: each is empty of things by now.
        let mut doomed = made;
        doomed.reverse();
        for p in doomed {
            sim.delete(p);
        }
    }
}

struct RoomsTransition;

impl Transition for RoomsTransition {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        ledger_of(&space::contents(sim, scope))
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        ledger_of(&inside(sim, scope))
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        !parts(sim, scope).is_empty()
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let layout = layout(sim, scope).ok_or("no Layout")?;
        if layout.floors.iter().all(|f| f.rooms.is_empty()) {
            return Err("the layout has no rooms".into());
        }
        if space::sub_places(sim, scope)
            .iter()
            .any(|p| !p.view(&sim.world).has(LayoutPart::id()))
        {
            return Err("the building holds places not of its layout".into());
        }
        for f in &layout.floors {
            for r in &f.rooms {
                if !space::is_place(sim, r.kind) {
                    return Err(format!("room {:?} is of a kind that is not a place", r.key));
                }
            }
        }
        Ok(Box::new(RefinePlan {
            building: scope,
            layout,
            things: space::contents(sim, scope),
        }))
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        for p in parts(sim, scope) {
            if has_own_state(sim, p) {
                return Err(format!(
                    "{} holds state of its own",
                    crate::life::display_name(sim, p)
                ));
            }
        }
        let mut things = Vec::new();
        for e in inside(sim, scope) {
            let key = space::container(sim, e).and_then(|c| part_key(sim, c));
            things.push((e, key));
        }
        Ok(Box::new(CoarsenPlan {
            building: scope,
            things,
        }))
    }
}

/// Refines buildings with a layout near an external agent and coarsens the rest.
pub fn update_resolution(sim: &mut Sim) {
    let mut near: Vec<Ent> = Vec::new();
    let mut externals = Vec::new();
    sim.world
        .query::<()>()
        .with(External::id())
        .build()
        .each_entity(|e, _| externals.push(Ent::from(e)));
    for a in externals {
        let Some(here) = space::place_of(sim, a) else {
            continue;
        };
        let mut seen = HashSet::from([here]);
        let mut frontier = vec![here];
        for _ in 0..POLICY_HOPS {
            let mut next = Vec::new();
            for p in frontier {
                for ex in space::exits(sim, p) {
                    if seen.insert(ex.to) {
                        next.push(ex.to);
                    }
                }
            }
            frontier = next;
        }
        near.extend(seen);
    }
    let mut buildings = Vec::new();
    sim.world
        .each_entity::<&Layout>(|e, _| buildings.push(Ent::from(e)));
    for b in buildings {
        let wanted = near.iter().any(|p| space::arrives(sim, *p, b));
        let fine = RoomsTransition.is_fine(sim, b);
        let result = match (wanted, fine) {
            (true, false) => sim.refine(TRANSITION, b),
            (false, true) => sim.coarsen(TRANSITION, b),
            _ => Ok(()),
        };
        match result {
            Ok(()) | Err(worldsim_engine::ResolutionError::Refused(_)) => {}
            Err(e) => sim.emit(crate::Problem {
                what: format!("rooms of {}: {e}", crate::life::display_name(sim, b)),
            }),
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Layout>("base:Layout")?;
    sim.component::<LayoutPart>("base:LayoutPart")?;
    sim.component::<WasIn>("base:WasIn")?;
    sim.transition(TRANSITION, RoomsTransition)?;
    sim.subscribe::<crate::builtin::Moved>(|sim, m| {
        if m.who.view(&sim.world).has(External::id()) {
            update_resolution(sim);
        }
    });
    Ok(())
}
