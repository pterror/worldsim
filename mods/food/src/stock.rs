//! Stocks and shopping: what a household keeps in, and where to buy it.
//!
//! Shops, prices, money and buying belong to the society area: food is bought from its shops' shelves
//! with `society:buy`, paid for by the buyer or their household. This module decides *what* a kitchen is
//! short of, ingredient by ingredient ([`Staples`]), takes in deliveries to shops (how long they have
//! been on the way), and tells the economy how much food energy a thing holds.

use crate::kind::Food;
use crate::kitchen::things_in;
use crate::state::{self, FoodState};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::rng::Rng;
use worldsim_base::space;
use worldsim_engine::{Duration, Ent, Sim, Time};
use worldsim_society::business;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Staple {
    pub kind: Ent,
    /// Below this much the household buys more...
    pub min_g: f32,
    /// ...up to this much.
    pub target_g: f32,
}

/// On a kitchen: what the household keeps in. A world-wide default is a singleton.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Staples {
    pub lines: Vec<Staple>,
}

/// On a kitchen while someone is out shopping for it, so the rest of the household doesn't go too.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Errand {
    pub by: Ent,
    pub shop: Ent,
    pub until: Time,
}

/// The errand running for `kitchen` at `now`, if any.
pub fn errand(sim: &Sim, kitchen: Ent, now: Time) -> Option<Errand> {
    if !sim.is_alive(kitchen) {
        return None;
    }
    kitchen
        .view(&sim.world)
        .try_cloned::<&Errand>()
        .filter(|e| e.until > now)
}

/// Whether `item` is food of `kind` or of a kind that is one (a shop's "rice" is rice).
pub fn is_kind(sim: &Sim, item: Ent, kind: Ent) -> bool {
    state::kinds_of(&sim.world, item).contains(&kind)
}

/// Grams of `kind` usable in `kitchen` now (not spoiled).
pub fn on_hand(sim: &Sim, kitchen: Ent, kind: Ent) -> f32 {
    things_in(sim, kitchen)
        .into_iter()
        .filter(|e| is_kind(sim, *e, kind))
        .filter(|e| !state::looks_spoiled(sim, *e))
        .map(|e| state::mass_g(&sim.world, e))
        .sum()
}

/// What a kitchen is short of: (kind, grams to buy), from one pass over what is in it.
pub fn shopping_list(sim: &Sim, kitchen: Ent) -> Vec<(Ent, f32)> {
    let staples = kitchen
        .view(&sim.world)
        .try_cloned::<&Staples>()
        .or_else(|| sim.world.try_cloned::<&Staples>())
        .unwrap_or_default();
    let mut have = vec![0.0f32; staples.lines.len()];
    for e in things_in(sim, kitchen) {
        let kinds = state::kinds_of(&sim.world, e);
        let mut usable_g = None;
        for (i, l) in staples.lines.iter().enumerate() {
            if kinds.contains(&l.kind) {
                have[i] += *usable_g.get_or_insert_with(|| {
                    if state::looks_spoiled(sim, e) {
                        0.0
                    } else {
                        state::mass_g(&sim.world, e)
                    }
                });
            }
        }
    }
    // What a coarse larder keeps is stock as much as objects are.
    for (kind, mg) in crate::larder::coarse_stock(sim, kitchen) {
        for (i, l) in staples.lines.iter().enumerate() {
            if kind == l.kind || kind.view(&sim.world).has((flecs::IsA::ID, l.kind.0)) {
                have[i] += mg as f32 / 1000.0;
            }
        }
    }
    staples
        .lines
        .iter()
        .zip(have)
        .filter(|(l, have)| *have < l.min_g)
        .map(|(l, have)| (l.kind, l.target_g - have))
        .collect()
}

/// Units on `shop`'s shelves that cover `grams` of `kind`, cheapest first.
pub fn units_on_shelf(sim: &Sim, shop: Ent, kind: Ent, grams: f32) -> Vec<Ent> {
    let mut units: Vec<(i64, Ent)> = business::stock(sim, shop)
        .into_iter()
        .flat_map(|(_, items)| items)
        .filter(|i| is_kind(sim, *i, kind))
        .filter(|i| !state::looks_spoiled(sim, *i))
        .map(|i| {
            let price = business::for_sale(sim, i)
                .map(|(_, l)| l.price_cents)
                .unwrap_or(i64::MAX);
            (price, i)
        })
        .collect();
    units.sort();
    let mut got = 0.0;
    let mut out = Vec::new();
    for (_, i) in units {
        if got >= grams {
            break;
        }
        got += state::mass_g(&sim.world, i);
        out.push(i);
    }
    out
}

/// Whether any shop is open now.
pub fn any_shop_open(sim: &Sim) -> bool {
    let mut shops = Vec::new();
    sim.world
        .each_entity::<(&business::Shop, &business::Business)>(|e, _| shops.push(Ent::from(e)));
    let now = sim.now();
    shops.into_iter().any(|s| business::is_open(sim, s, now))
}

/// A shop with premises at `place` that is open and serving now.
pub fn serving_shop_at(sim: &Sim, place: Ent) -> Option<Ent> {
    let mut found = Vec::new();
    sim.world
        .each_entity::<(&business::Shop, &business::Business)>(|e, (_, b)| {
            if b.premises.contains(&place) {
                found.push(Ent::from(e));
            }
        });
    let now = sim.now();
    found.sort();
    found
        .into_iter()
        .find(|s| business::is_open(sim, *s, now) && business::staffed(sim, *s))
}

/// The nearest open, staffed shop elsewhere than `from` with any of `kinds` on its shelves: (shop, premises).
/// Staffing and stock, the dearer checks, are made nearest first and only until one passes.
pub fn nearest_shop_for(sim: &Sim, from: Ent, kinds: &[Ent]) -> Option<(Ent, Ent)> {
    let now = sim.now();
    let mut shops: Vec<(Ent, Ent, Vec<Ent>)> = Vec::new();
    sim.world
        .each_entity::<(&business::Shop, &business::Business)>(|e, (s, b)| {
            let lines: Vec<Ent> = s
                .lines
                .iter()
                .map(|l| l.kind)
                .filter(|lk| {
                    let is = state::kinds_of(&sim.world, *lk);
                    kinds.iter().any(|k| lk == k || is.contains(k))
                })
                .collect();
            if let (false, Some(&at)) = (lines.is_empty(), b.premises.first())
                && at != from
            {
                shops.push((Ent::from(e), at, lines));
            }
        });
    shops.retain(|(s, _, _)| business::is_open(sim, *s, now));
    let premises: Vec<Ent> = shops.iter().map(|(_, at, _)| *at).collect();
    let mut near: Vec<(f32, Ent, Ent, Vec<Ent>)> = shops
        .into_iter()
        .zip(space::distances(sim, from, &premises))
        .filter_map(|((s, at, lines), d)| Some((d?, s, at, lines)))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.into_iter()
        .find(|(_, s, _, lines)| {
            business::staffed(sim, *s)
                && business::stock(sim, *s)
                    .iter()
                    .any(|(k, items)| !items.is_empty() && lines.contains(k))
        })
        .map(|(_, s, at, _)| (s, at))
}

/// Food energy in one unit of a food object or kind, for the economy's idea of groceries.
pub fn kcal(sim: &Sim, e: Ent) -> Option<f64> {
    if !sim.is_alive(e) {
        return None;
    }
    let v = e.view(&sim.world);
    let food = v.try_cloned::<&Food>()?;
    let per_100 = state::profile(sim, e)
        .map(|p| p.nutrition.kcal)
        .unwrap_or(food.nutrition.kcal);
    let g = match v.try_cloned::<&worldsim_base::matter::Mass>() {
        Some(m) if m.mg > 0 => m.mg as f32 / 1000.0,
        _ if food.piece_g > 0.0 => food.piece_g,
        _ => food.unit_g,
    };
    Some((per_100 * g / 100.0) as f64)
}

/// A delivery to a shop has been on the way: it arrives some way into its life, as fresh food does.
fn delivered(sim: &mut Sim, r: &business::Restocked) {
    let now = sim.now();
    let seed = state::world_seed(&sim.world);
    for &item in &r.items {
        let Some(food) = state::food_of(&sim.world, item) else {
            continue;
        };
        state::ensure(&sim.world, item, now);
        let Some(mut s) = item.view(&sim.world).try_cloned::<&FoodState>() else {
            continue;
        };
        let mut rng = Rng::keyed(seed, &[0xDE11, item.0]);
        // Perishables arrive one to three days after packing, kept chilled on the way.
        let shelf = crate::larder::shelf_life_h(sim, &food, 4.0);
        let days = if shelf.is_finite() {
            (1.0 + rng.unit() * 2.0).min(shelf / 24.0 * 0.4)
        } else {
            rng.unit() * 30.0
        };
        let back = Duration::from_secs_f64(days * 86_400.0);
        let chilled = FoodState {
            at: Time(now.0 - back.0 as i64),
            made: Time(now.0 - back.0 as i64),
            temp_c: 4.0,
            ambient_c: 4.0,
            ..s.clone()
        };
        s = state::advance(&sim.world, &food, &chilled, now);
        item.view(&sim.world).set(s);
        state::rebase(&sim.world, item, now);
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Staples>("food:Staples")?;
    sim.component::<Errand>("food:Errand")?;
    business::set_food_value(sim, kcal);
    worldsim_society::routine::leave_groceries_to_others(sim);
    business::set_gone_off(sim, state::looks_spoiled);
    sim.subscribe::<business::Restocked>(delivered);
    Ok(())
}
