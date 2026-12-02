//! Household supplies: the things other than food a home keeps in and buys again as they are used up
//! (drinks, coffee, cigarettes, painkillers), bought from the shops like groceries.
//!
//! A dwelling's [`Supplies`] lists what its household keeps: so many units of a kind, where they are kept,
//! and how few call for a trip to the shops. Data may set it; otherwise it is taken when the world starts
//! from what the home holds of anything a shop sells that is not food. Whoever uses them up (the body area
//! drinking a beer) needs to know nothing of this.

use crate::{business, household, property};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use worldsim_base::{life, space};
use worldsim_engine::{Ent, Sim};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SupplyLine {
    pub kind: Ent,
    /// Fewer than this calls for buying more...
    pub min: u32,
    /// ...up to this many.
    pub target: u32,
    /// Where they are kept (a drinks cupboard); none for anywhere in the home.
    #[serde(default)]
    pub store: Ent,
}

/// On a dwelling: what its household keeps in, other than food.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Supplies {
    pub lines: Vec<SupplyLine>,
}

/// Things in a dwelling at any depth, not on people and not in other places.
fn in_home(sim: &Sim, dwelling: Ent) -> Vec<Ent> {
    let mut stack: Vec<Ent> = property::dwelling_places(sim, dwelling)
        .into_iter()
        .flat_map(|p| space::contents(sim, p))
        .collect();
    let mut out = Vec::new();
    while let Some(e) = stack.pop() {
        if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
            continue;
        }
        out.push(e);
        stack.extend(space::contents(sim, e));
    }
    out
}

pub fn supplies(sim: &Sim, dwelling: Ent) -> Option<Supplies> {
    if !sim.is_alive(dwelling) {
        return None;
    }
    dwelling.view(&sim.world).try_cloned::<&Supplies>()
}

fn theirs(sim: &Sim, h: Ent, e: Ent) -> bool {
    match property::explicit_owner(sim, e) {
        None => true,
        Some(o) => o == h || household::household_of(sim, o) == Some(h),
    }
}

/// What household `h` is short of: (kind, units to buy).
pub fn shortfalls(sim: &Sim, h: Ent) -> Vec<(Ent, u32)> {
    let Some(home) = household::home(sim, h) else {
        return Vec::new();
    };
    let Some(s) = supplies(sim, home) else {
        return Vec::new();
    };
    let mut have: BTreeMap<Ent, u32> = BTreeMap::new();
    let carried = household::members(sim, h)
        .into_iter()
        .flat_map(|m| space::contents(sim, m));
    for e in in_home(sim, home).into_iter().chain(carried) {
        if let Some(k) = business::kind_of(sim, e)
            && s.lines.iter().any(|l| l.kind == k)
            && theirs(sim, h, e)
        {
            *have.entry(k).or_default() += 1;
        }
    }
    s.lines
        .iter()
        .filter_map(|l| {
            let n = have.get(&l.kind).copied().unwrap_or(0);
            (n < l.min).then_some((l.kind, l.target - n))
        })
        .collect()
}

/// Supplies `actor` carries that belong to their household's home, each with where it is kept.
pub fn carried(sim: &Sim, actor: Ent) -> Vec<(Ent, Ent)> {
    let Some(h) = household::household_of(sim, actor) else {
        return Vec::new();
    };
    let Some(s) = household::home(sim, h).and_then(|d| supplies(sim, d)) else {
        return Vec::new();
    };
    worldsim_base::carry::at_hand(sim, actor)
        .into_iter()
        .filter(|e| property::explicit_owner(sim, *e) == Some(h))
        .filter_map(|e| {
            let k = business::kind_of(sim, e)?;
            s.lines.iter().find(|l| l.kind == k).map(|l| (e, l.store))
        })
        .collect()
}

/// Every dwelling without [`Supplies`] in data keeps what it holds at the start of whatever a shop sells
/// that is not food: as many as it has, buying more when down to a third.
pub(crate) fn ready(sim: &mut Sim) {
    let mut sold = BTreeSet::new();
    sim.world.each_entity::<&business::Shop>(|_, s| {
        sold.extend(s.lines.iter().map(|l| l.kind));
    });
    let mut dwellings = Vec::new();
    sim.world
        .each_entity::<&property::Dwelling>(|e, _| dwellings.push(Ent::from(e)));
    dwellings.sort();
    for d in dwellings {
        if d.view(&sim.world).has(Supplies::id()) {
            continue;
        }
        let mut lines: Vec<SupplyLine> = Vec::new();
        for e in in_home(sim, d) {
            let Some(k) = business::kind_of(sim, e) else {
                continue;
            };
            if !sold.contains(&k) || business::kcal(sim, k).is_some() {
                continue;
            }
            let store =
                space::container(sim, e).filter(|c| !c.view(&sim.world).has(space::Place::id()));
            match lines.iter_mut().find(|l| l.kind == k) {
                Some(l) => l.target += 1,
                None => lines.push(SupplyLine {
                    kind: k,
                    min: 0,
                    target: 1,
                    store: store.unwrap_or(Ent::NONE),
                }),
            }
        }
        for l in lines.iter_mut() {
            l.min = l.target.div_ceil(3);
        }
        if !lines.is_empty() {
            d.view(&sim.world).set(Supplies { lines });
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Supplies>("society:Supplies")?;
    Ok(())
}
