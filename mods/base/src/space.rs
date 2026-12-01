//! Places and containment.
//!
//! There are no coordinates. Where something is, is a tree: every placed thing is [`In`] exactly one
//! container, which is a place (a room in a building in a town), an object (a fridge, a bag) or a person
//! (what they carry). Places connect to each other through [`Exits`] with walking distances.
//!
//! Places nest: a town holds buildings, a building its floors ([`Storey`]), a floor its rooms. People stand
//! in the innermost places, which are the ones exits join; a place that holds other places is reached by
//! reaching any place within it, so going to a house means arriving at the first of its rooms on the way.
//! A room is an instance of a room kind (a prefab place such as `base:room/kitchen`), which gives it its
//! look and whatever the kind carries (a kitchen kind is a food kitchen). Things are kept in the rooms
//! their kinds [`Belongs`] in: [`settle`] puts what is loose in a building where it belongs.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::cmp::Reverse;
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

/// On a place that is one level of a building: 0 is the ground floor, negative below ground.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Storey {
    pub n: i32,
}

/// On a kind of thing: the kinds of room it is kept in, the likeliest first (a toilet in a bathroom or a
/// toilet, a fridge in a kitchen).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Belongs {
    pub rooms: Vec<Ent>,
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

pub fn is_place(sim: &Sim, e: Ent) -> bool {
    sim.is_alive(e) && e.view(&sim.world).has(Place::id())
}

/// Whether being at `at` is being at `to`: it is `to` or a place within it.
pub fn arrives(sim: &Sim, at: Ent, to: Ent) -> bool {
    at == to || is_within(sim, at, to)
}

/// The places directly within `place`.
pub fn sub_places(sim: &Sim, place: Ent) -> Vec<Ent> {
    contents(sim, place)
        .into_iter()
        .filter(|e| is_place(sim, *e))
        .collect()
}

/// Every place within `place` at any depth, outer ones first.
pub fn places_within(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut out = sub_places(sim, place);
    let mut i = 0;
    while i < out.len() {
        let more = sub_places(sim, out[i]);
        out.extend(more);
        i += 1;
    }
    out
}

/// The places within `place` that hold no places: the rooms and areas one stands in; `place` itself if it
/// holds none.
pub fn rooms(sim: &Sim, place: Ent) -> Vec<Ent> {
    let all = places_within(sim, place);
    if all.is_empty() {
        return vec![place];
    }
    all.into_iter()
        .filter(|p| sub_places(sim, *p).is_empty())
        .collect()
}

/// The room kind a place is an instance of: the prefab place it `is_a`.
pub fn kind_of(sim: &Sim, place: Ent) -> Option<Ent> {
    let v = place.view(&sim.world);
    let mut i = 0;
    while let Some(k) = v.target(flecs::IsA::ID, i) {
        if k.has(Place::id()) {
            return Some(Ent::from(k));
        }
        i += 1;
    }
    None
}

/// Whether a place is of room kind `kind`, directly or through the kinds its kind inherits.
pub fn is_kind(sim: &Sim, place: Ent, kind: Ent) -> bool {
    let mut cur = Some(place);
    for _ in 0..8 {
        let Some(p) = cur else {
            return false;
        };
        if p.view(&sim.world).has((flecs::IsA::ID, kind.0)) {
            return true;
        }
        cur = kind_of(sim, p);
    }
    false
}

/// The rooms of `building` that open onto places outside it, in the order they were made.
pub fn entrances(sim: &Sim, building: Ent) -> Vec<Ent> {
    rooms(sim, building)
        .into_iter()
        .filter(|r| exits(sim, *r).iter().any(|x| !arrives(sim, x.to, building)))
        .collect()
}

/// Chooses which of the candidate rooms a thing or person goes in, or says nothing.
pub type Placement = Rc<dyn Fn(&Sim, Ent, &[Ent]) -> Option<Ent>>;

#[derive(Default)]
pub struct Placements(Vec<Placement>);

/// Adds a say in which room a thing or person goes when several fit (society: someone's things go in the
/// room that is theirs). The first rule with an answer wins.
pub fn add_placement(sim: &mut Sim, f: impl Fn(&Sim, Ent, &[Ent]) -> Option<Ent> + 'static) {
    sim.res_mut::<Placements>().0.push(Rc::new(f));
}

/// The room of `building` where `thing` belongs: a room of the kinds its kind [`Belongs`] in, the likeliest
/// kind first, chosen among rooms of that kind by placement rules; else, for a person, the room placement
/// rules give them; else the first entrance. `None` when the building has no rooms.
pub fn room_for(sim: &Sim, building: Ent, thing: Ent) -> Option<Ent> {
    let rooms = rooms(sim, building);
    if rooms == [building] {
        return None;
    }
    let rules = sim.res::<Placements>().0.clone();
    let choose = |cands: &[Ent]| -> Option<Ent> {
        match cands {
            [] => None,
            [one] => Some(*one),
            _ => rules
                .iter()
                .find_map(|r| r(sim, thing, cands).filter(|c| cands.contains(c)))
                .or(Some(cands[0])),
        }
    };
    if let Some(b) = thing.view(&sim.world).try_cloned::<&Belongs>() {
        for kind in b.rooms {
            let fit: Vec<Ent> = rooms
                .iter()
                .copied()
                .filter(|r| is_kind(sim, *r, kind))
                .collect();
            if let Some(r) = choose(&fit) {
                return Some(r);
            }
        }
    }
    if crate::life::is_person(sim, thing)
        && let Some(r) = rules
            .iter()
            .find_map(|r| r(sim, thing, &rooms).filter(|c| rooms.contains(c)))
    {
        return Some(r);
    }
    entrances(sim, building)
        .first()
        .copied()
        .or(rooms.first().copied())
}

/// The unit a place is part of for keeping things: the nearest place from it outwards that is not a floor
/// (a house for its floors' rooms, a flat for its own rooms).
/// The outermost place (the town) is no one's unit: a place directly in it is its own.
pub fn unit_of(sim: &Sim, place: Ent) -> Ent {
    let is_floor = |p: Ent| p.view(&sim.world).has(Storey::id());
    if !is_floor(place) && !sub_places(sim, place).is_empty() {
        return place;
    }
    let mut cur = place;
    for _ in 0..16 {
        let Some(c) = container(sim, cur).filter(|c| is_place(sim, *c)) else {
            break;
        };
        if container(sim, c).filter(|o| is_place(sim, *o)).is_none() {
            break;
        }
        cur = c;
        if !is_floor(c) {
            return c;
        }
    }
    cur
}

/// Puts what is loose in `building` where it belongs: things and people directly in a place within it that
/// holds places (the building, a floor, a flat) go to rooms of their unit ([`unit_of`]). What is already in
/// a room stays there.
pub fn settle(sim: &Sim, building: Ent) {
    if sub_places(sim, building).is_empty() {
        return;
    }
    let mut groupings = vec![building];
    groupings.extend(
        places_within(sim, building)
            .into_iter()
            .filter(|p| !sub_places(sim, *p).is_empty()),
    );
    let mut moves = Vec::new();
    for g in &groupings {
        let unit = unit_of(sim, *g);
        for e in contents(sim, *g) {
            if is_place(sim, e) {
                continue;
            }
            if let Some(r) = room_for(sim, unit, e) {
                moves.push((e, r));
            }
        }
    }
    for (e, r) in moves {
        put_in(sim, e, r);
    }
}

/// Settles every building: each place holding places that is itself in a place (the outermost place, the
/// town, holds buildings rather than rooms to settle into).
pub fn settle_all(sim: &Sim) {
    let mut places = Vec::new();
    sim.world
        .query::<()>()
        .with(Place::id())
        .build()
        .each_entity(|e, _| places.push(Ent::from(e)));
    for p in places {
        if container(sim, p).is_some_and(|c| container(sim, c).is_none() || !is_place(sim, c))
            && !sub_places(sim, p).is_empty()
        {
            settle(sim, p);
        }
    }
}

/// Everything directly in `container`.
pub fn contents(sim: &Sim, container: Ent) -> Vec<Ent> {
    sim.res::<Rc<ContentsIndex>>().list(sim, container)
}

/// Whether anything is directly in `container`.
pub fn is_empty(sim: &Sim, container: Ent) -> bool {
    sim.res::<Rc<ContentsIndex>>()
        .list(sim, container)
        .is_empty()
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
    sim.insert_res(Placements::default());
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
/// one search that stops once every target is reached. A target holding places is reached at the first
/// place within it.
pub fn distances(sim: &Sim, from: Ent, targets: &[Ent]) -> Vec<Option<f32>> {
    let mut dist: HashMap<Ent, f32> = HashMap::from([(from, 0.0)]);
    let mut settled: HashSet<Ent> = HashSet::new();
    let mut reached: HashMap<Ent, f32> = HashMap::new();
    let mut left: HashSet<Ent> = targets.iter().copied().collect();
    let mut heap = BinaryHeap::from([Reverse((0u64, from))]);
    while let Some(Reverse((d_mm, at))) = heap.pop() {
        if left.is_empty() {
            break;
        }
        if !settled.insert(at) {
            continue;
        }
        let d = d_mm as f32 / 1000.0;
        let mut cur = Some(at);
        for _ in 0..16 {
            let Some(c) = cur else { break };
            if left.remove(&c) {
                reached.insert(c, d);
            }
            cur = container(sim, c);
        }
        for ex in exits(sim, at) {
            let nd = d + ex.distance_m.max(0.0);
            if nd < dist.get(&ex.to).copied().unwrap_or(f32::INFINITY) {
                dist.insert(ex.to, nd);
                heap.push(Reverse(((nd * 1000.0) as u64, ex.to)));
            }
        }
    }
    targets.iter().map(|t| reached.get(t).copied()).collect()
}

/// Shortest walking route from `from` to `to`: the places passed through after `from`, each with the
/// distance of that leg, ending at `to` or, if it holds places, at the first place within it. `None` if
/// unreachable.
pub fn route(sim: &Sim, from: Ent, to: Ent) -> Option<Vec<(Ent, f32)>> {
    if arrives(sim, from, to) {
        return Some(Vec::new());
    }
    let mut dist: HashMap<Ent, f32> = HashMap::from([(from, 0.0)]);
    let mut prev: HashMap<Ent, (Ent, f32)> = HashMap::new();
    let mut heap = BinaryHeap::from([Reverse((0u64, from))]);
    let mut end = None;
    while let Some(Reverse((d_mm, at))) = heap.pop() {
        let d = d_mm as f32 / 1000.0;
        if arrives(sim, at, to) {
            end = Some(at);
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
    let mut cur = end?;
    while cur != from {
        let (p, d) = *prev.get(&cur)?;
        legs.push((cur, d));
        cur = p;
    }
    legs.reverse();
    Some(legs)
}
