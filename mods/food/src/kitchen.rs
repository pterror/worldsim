//! What a person can use where they are: food within reach, tools, and places to keep things.

use crate::kind::{Cookware, Food, Storage, TYPICAL_RING_W, Tool};
use crate::state::{self, FoodState};
use flecs_ecs::prelude::*;
use worldsim_base::space::{self, Place};
use worldsim_base::{access, life, matter};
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
/// Whether `place` is somewhere to cook: a kitchen, or a place with kitchen things in it (a flat that is
/// one room). For [`worldsim_base::agency::ActionDef::when`]: `(sim, actor, place)`.
pub fn equipped(sim: &Sim, _actor: Ent, place: Ent) -> bool {
    place.view(&sim.world).has(crate::person::Kitchen::id())
        || space::contents(sim, place)
            .into_iter()
            .any(|e| e.view(&sim.world).has(crate::kind::Tool::id()))
}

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

/// How worn a tool is, 0 new to 1 worn out.
fn wear(sim: &Sim, e: Ent) -> f32 {
    e.view(&sim.world)
        .try_cloned::<&matter::Wear>()
        .map(|w| w.level.clamp(0.0, 1.0))
        .unwrap_or(0.0)
}

/// The tool `actor` would reach for to provide `cap` where they are, with how well it serves: its kind's
/// fit, less what wear has taken from it (a blunt knife, a pan whose coating is gone).
pub fn tool_for(sim: &Sim, actor: Ent, cap: &str) -> Option<(Ent, f32)> {
    let mut items = carried(sim, actor);
    if let Some(here) = space::place_of(sim, actor) {
        items.extend(things_in(sim, here));
    }
    items
        .into_iter()
        .filter(|e| access::permitted(sim, actor, *e))
        .filter_map(|e| {
            let t = e.view(&sim.world).try_cloned::<&Tool>()?;
            let fit = t.provides.iter().find(|p| p.cap == cap)?.fit;
            Some((e, fit * (1.0 - 0.3 * wear(sim, e))))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// How long work on the hob takes with the ring `actor` would use, relative to a typical ring: a weak
/// ring is slower to boil and fry, a strong one quicker. 1 when the step needs no hob.
pub fn heat_pace(sim: &Sim, actor: Ent, tools: &[String]) -> f32 {
    if !tools.iter().any(|t| t == "hob") {
        return 1.0;
    }
    let power = tool_for(sim, actor, "hob")
        .and_then(|(e, _)| e.view(&sim.world).try_cloned::<&Tool>())
        .map(|t| t.power_w)
        .filter(|w| *w > 0.0)
        .unwrap_or(TYPICAL_RING_W);
    (TYPICAL_RING_W / power).sqrt().clamp(0.7, 1.5)
}

/// How readily food catches in the pan `actor` would use for a step, relative to bare steel (1): what it is
/// made of, and how worn that is.
pub fn catch_factor(sim: &Sim, actor: Ent, tools: &[String]) -> f32 {
    let pan = ["pan", "wok", "pot"]
        .iter()
        .filter(|c| tools.iter().any(|t| t == *c))
        .find_map(|c| tool_for(sim, actor, c));
    let Some((pan, _)) = pan else {
        return 1.0;
    };
    let w = wear(sim, pan);
    let v = pan.view(&sim.world);
    let mut stick: Option<f32> = None;
    let mut i = 0;
    while let Some(m) = v.target(matter::MadeOf::id(), i) {
        i += 1;
        if let Some(c) = m.try_cloned::<&Cookware>() {
            let s = c.stick + w * (c.worn_stick.unwrap_or(c.stick) - c.stick);
            stick = Some(stick.map_or(s, |x: f32| x.min(s)));
        }
    }
    0.4 + 0.6 * stick.unwrap_or(1.0)
}

/// How much more often the knife `actor` would use slips: a blunt knife needs force and skids.
pub fn knife_hazard(sim: &Sim, actor: Ent) -> f32 {
    tool_for(sim, actor, "knife")
        .map(|(e, _)| 1.0 + 2.0 * wear(sim, e))
        .unwrap_or(1.0)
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
        "chill" | "freeze" | "dry" => storage_for(sim, place, &food.keep).or_else(|| {
            (food.keep == "freeze")
                .then(|| storage_for(sim, place, "chill"))
                .flatten()
        }),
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
