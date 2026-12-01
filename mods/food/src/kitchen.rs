//! What a person can use where they are: food within reach, tools, and places to keep things.

use crate::kind::{Food, Storage, Tool};
use crate::state::{self, FoodState};
use flecs_ecs::prelude::*;
use worldsim_base::{access, life};
use worldsim_base::space::{self, Place};
use worldsim_engine::{Ent, Sim};

/// Whether `actor` can get at `item`: carried, or in the same place and not held by someone else.
pub fn reachable(sim: &Sim, actor: Ent, item: Ent) -> bool {
    if !sim.is_alive(item) {
        return false;
    }
    if space::is_within(sim, item, actor) {
        return true;
    }
    if space::place_of(sim, item) != space::place_of(sim, actor) {
        return false;
    }
    let mut c = space::container(sim, item);
    while let Some(holder) = c {
        if life::is_person(sim, holder) {
            return false;
        }
        if holder.view(&sim.world).has(Place::id()) {
            break;
        }
        c = space::container(sim, holder);
    }
    true
}

/// Everything in `place` at any depth, not inside people or nested places.
pub fn things_in(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut stack = vec![place];
    while let Some(c) = stack.pop() {
        for e in space::contents(sim, c) {
            let v = e.view(&sim.world);
            if life::is_person(sim, e) || v.has(Place::id()) {
                continue;
            }
            out.push(e);
            stack.push(e);
        }
    }
    out
}

/// What `actor` carries, at any depth.
pub fn carried(sim: &Sim, actor: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut stack = vec![actor];
    while let Some(c) = stack.pop() {
        for e in space::contents(sim, c) {
            out.push(e);
            stack.push(e);
        }
    }
    out
}

/// Food `actor` may use where they are: carried or lying about, theirs or no one else's, not part of a dish
/// in progress.
pub fn food_at_hand(sim: &Sim, actor: Ent) -> Vec<Ent> {
    let mut out = carried(sim, actor);
    if let Some(here) = space::place_of(sim, actor) {
        out.extend(things_in(sim, here));
    }
    out.retain(|e| {
        let v = e.view(&sim.world);
        state::is_food(sim, *e)
            && v.has(FoodState::id())
            && !v.has(crate::cook::Part::id())
            && access::permitted(sim, actor, *e)
    });
    out
}

/// Capabilities available to `actor` where they are, each with its best fit. Fridges and freezers
/// provide "chill" and "freeze".
pub fn capabilities(sim: &Sim, actor: Ent) -> Vec<(String, f32)> {
    let mut items = carried(sim, actor);
    if let Some(here) = space::place_of(sim, actor) {
        items.extend(things_in(sim, here));
    }
    let mut caps: Vec<(String, f32)> = Vec::new();
    let mut add = |cap: &str, fit: f32| match caps.iter_mut().find(|(c, _)| c == cap) {
        Some((_, f)) => *f = f.max(fit),
        None => caps.push((cap.to_string(), fit)),
    };
    for e in items {
        if !access::permitted(sim, actor, e) {
            continue;
        }
        let v = e.view(&sim.world);
        if let Some(t) = v.try_cloned::<&Tool>() {
            for p in t.provides {
                add(&p.cap, p.fit);
            }
        }
        if let Some(s) = v.try_cloned::<&Storage>() {
            add(&s.keeps, 1.0);
        }
    }
    caps
}

pub fn fit(caps: &[(String, f32)], cap: &str) -> Option<f32> {
    caps.iter().find(|(c, _)| c == cap).map(|(_, f)| *f)
}

/// Storage in `place` used for `keeps` ("chill", "freeze", "dry"), if any.
pub fn storage_for(sim: &Sim, place: Ent, keeps: &str) -> Option<Ent> {
    things_in(sim, place).into_iter().find(|e| {
        e.view(&sim.world)
            .try_cloned::<&Storage>()
            .is_some_and(|s| s.keeps == keeps)
    })
}

/// Where a food should be kept in `place`: the storage its kind asks for, if the place has one.
pub fn proper_storage(sim: &Sim, place: Ent, food: &Food) -> Option<Ent> {
    match food.keep.as_str() {
        "chill" | "freeze" | "dry" => storage_for(sim, place, &food.keep)
            .or_else(|| (food.keep == "freeze").then(|| storage_for(sim, place, "chill")).flatten()),
        _ => None,
    }
}

/// Whether `e` is already where its kind should be kept, or nowhere better exists in its place.
pub fn properly_kept(sim: &Sim, e: Ent) -> bool {
    let Some(food) = state::food_of(&sim.world, e) else {
        return true;
    };
    let Some(place) = space::place_of(sim, e) else {
        return true;
    };
    let Some(target) = proper_storage(sim, place, &food) else {
        return true;
    };
    space::is_within(sim, e, target)
}
