//! Places and containment.
//!
//! There are no coordinates. Where something is, is a tree: every placed thing is [`In`] exactly one
//! container, which is a place (a room in a building in a town), an object (a fridge, a bag) or a person
//! (what they carry). Places connect to each other through [`Exits`] with walking distances.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::cell::RefCell;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

/// Marks a place: somewhere people can be.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Place;

/// Containment relation, used as the pair `(In, container)`. Exclusive: a thing is in one container.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct In;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    pub to: Ent,
    /// Walking distance in metres.
    pub distance_m: f32,
    /// Exits are two-way unless this is set.
    #[serde(default)]
    pub one_way: bool,
}

/// Ways out of a place to other places.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Exits {
    pub list: Vec<Exit>,
}

/// The direct container of `e`.
pub fn container(sim: &Sim, e: Ent) -> Option<Ent> {
    e.view(&sim.world).target(In::id(), 0).map(Ent::from)
}

/// The innermost place containing `e` (`e` itself if it is a place).
pub fn place_of(sim: &Sim, e: Ent) -> Option<Ent> {
    let mut cur = e;
    for _ in 0..64 {
        if cur.view(&sim.world).has(Place::id()) {
            return Some(cur);
        }
        cur = container(sim, cur)?;
    }
    None
}

/// Whether `inner` is (transitively) inside `outer`.
pub fn is_within(sim: &Sim, inner: Ent, outer: Ent) -> bool {
    let mut cur = inner;
    for _ in 0..64 {
        match container(sim, cur) {
            Some(c) if c == outer => return true,
            Some(c) => cur = c,
            None => return false,
        }
    }
    false
}

pub fn put_in(sim: &Sim, e: Ent, container: Ent) {
    e.view(&sim.world).add((In::id(), container.0));
}

/// Everything directly in `container`.
pub fn contents(sim: &Sim, container: Ent) -> Vec<Ent> {
    sim.res::<Rc<ContentsIndex>>().list(sim, container)
}

/// Whether anything is directly in `container`.
pub fn is_empty(sim: &Sim, container: Ent) -> bool {
    sim.res::<Rc<ContentsIndex>>().list(sim, container).is_empty()
}

/// What each container directly holds, in the order things went in. Kept by observers on `(In, *)`, so it
/// follows moves and the deletion of things. Deleting a container takes `(In, it)` off its contents without
/// an event (`In` does not fragment tables), so entries are checked against the relation when read and
/// dropped if stale. Prefabs are kinds, not things, and are not indexed.
#[derive(Default)]
struct ContentsIndex(RefCell<HashMap<Ent, Vec<Ent>>>);

impl ContentsIndex {
    fn list(&self, sim: &Sim, container: Ent) -> Vec<Ent> {
        let mut map = self.0.borrow_mut();
        let Some(list) = map.get_mut(&container) else {
            return Vec::new();
        };
        list.retain(|e| sim.is_alive(*e) && self::container(sim, *e) == Some(container));
        if list.is_empty() {
            map.remove(&container);
            return Vec::new();
        }
        list.clone()
    }
}

pub(crate) fn register(sim: &mut Sim) {
    let index = Rc::new(ContentsIndex::default());
    let add = index.clone();
    sim.world
        .observer::<flecs::OnAdd, ()>()
        .with((In::id(), flecs::Wildcard::ID))
        .each_iter(move |it, i, _| {
            let e = it.entity(i);
            if e.has(flecs::Prefab::ID) {
                return;
            }
            let c = Ent(*it.pair(0).second_id().id());
            let mut map = add.0.borrow_mut();
            let list = map.entry(c).or_default();
            let e = Ent::from(e);
            if !list.contains(&e) {
                list.push(e);
            }
        });
    let remove = index.clone();
    sim.world
        .observer::<flecs::OnRemove, ()>()
        .with((In::id(), flecs::Wildcard::ID))
        .each_iter(move |it, i, _| {
            let e = Ent::from(it.entity(i));
            let c = Ent(*it.pair(0).second_id().id());
            let mut map = remove.0.borrow_mut();
            if let Some(list) = map.get_mut(&c) {
                list.retain(|x| *x != e);
                if list.is_empty() {
                    map.remove(&c);
                }
            }
        });
    sim.insert_res(index);
}

/// Exits of `place`. Data declares each two-way connection once; [`mirror_exits`] adds the other side at
/// load.
pub fn exits(sim: &Sim, place: Ent) -> Vec<Exit> {
    place
        .view(&sim.world)
        .try_cloned::<&Exits>()
        .map(|x| x.list)
        .unwrap_or_default()
}

/// Adds the reverse of every two-way exit that lacks one.
pub fn mirror_exits(sim: &Sim) {
    let mut all: BTreeMap<Ent, Vec<Exit>> = BTreeMap::new();
    sim.world.each_entity::<&Exits>(|e, x| {
        all.insert(Ent::from(e), x.list.clone());
    });
    let mut add: BTreeMap<Ent, Vec<Exit>> = BTreeMap::new();
    for (from, list) in &all {
        for ex in list.iter().filter(|ex| !ex.one_way) {
            let has_back = all
                .get(&ex.to)
                .is_some_and(|back| back.iter().any(|b| b.to == *from));
            if !has_back {
                add.entry(ex.to).or_default().push(Exit {
                    to: *from,
                    distance_m: ex.distance_m,
                    one_way: false,
                });
            }
        }
    }
    for (place, extra) in add {
        let mut x = exits(sim, place);
        x.extend(extra);
        place.view(&sim.world).set(Exits { list: x });
    }
}

/// Shortest walking distance in metres from `from` to each of `targets` (`None` where unreachable), from
/// one search that stops once every target is settled.
pub fn distances(sim: &Sim, from: Ent, targets: &[Ent]) -> Vec<Option<f32>> {
    let mut dist: HashMap<Ent, f32> = HashMap::from([(from, 0.0)]);
    let mut settled: HashSet<Ent> = HashSet::new();
    let mut left: HashSet<Ent> = targets.iter().copied().collect();
    let mut heap = BinaryHeap::from([Reverse((0u64, from))]);
    while let Some(Reverse((d_mm, at))) = heap.pop() {
        if left.is_empty() {
            break;
        }
        if !settled.insert(at) {
            continue;
        }
        left.remove(&at);
        let d = d_mm as f32 / 1000.0;
        for ex in exits(sim, at) {
            let nd = d + ex.distance_m.max(0.0);
            if nd < dist.get(&ex.to).copied().unwrap_or(f32::INFINITY) {
                dist.insert(ex.to, nd);
                heap.push(Reverse(((nd * 1000.0) as u64, ex.to)));
            }
        }
    }
    targets
        .iter()
        .map(|t| settled.contains(t).then(|| dist[t]))
        .collect()
}

/// Shortest walking route from `from` to `to`: the places passed through after `from`, each with the
/// distance of that leg. `None` if unreachable.
pub fn route(sim: &Sim, from: Ent, to: Ent) -> Option<Vec<(Ent, f32)>> {
    if from == to {
        return Some(Vec::new());
    }
    let mut dist: HashMap<Ent, f32> = HashMap::from([(from, 0.0)]);
    let mut prev: HashMap<Ent, (Ent, f32)> = HashMap::new();
    let mut heap = BinaryHeap::from([Reverse((0u64, from))]);
    while let Some(Reverse((d_mm, at))) = heap.pop() {
        let d = d_mm as f32 / 1000.0;
        if at == to {
            break;
        }
        if d > dist.get(&at).copied().unwrap_or(f32::INFINITY) {
            continue;
        }
        for ex in exits(sim, at) {
            let nd = d + ex.distance_m.max(0.0);
            if nd < dist.get(&ex.to).copied().unwrap_or(f32::INFINITY) {
                dist.insert(ex.to, nd);
                prev.insert(ex.to, (at, ex.distance_m));
                heap.push(Reverse(((nd * 1000.0) as u64, ex.to)));
            }
        }
    }
    let mut legs = Vec::new();
    let mut cur = to;
    while cur != from {
        let (p, d) = *prev.get(&cur)?;
        legs.push((cur, d));
        cur = p;
    }
    legs.reverse();
    Some(legs)
}
