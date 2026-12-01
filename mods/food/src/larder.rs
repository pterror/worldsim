//! Household stocks at coarse resolution, and the transition `food:larder` between them and food objects.
//!
//! While nobody is near a kitchen its food need not exist as objects. The [`Larder`] on the kitchen place
//! keeps it as lots: so many milligrams of a kind, in a store (fridge, freezer, pantry, the place itself),
//! made at a time. While coarse, lots go off when their age passes the shelf life of their kind at their
//! store's temperature and are thrown away, evaluated lazily whenever the larder is read; nothing is
//! scheduled.
//!
//! The transition conserves the mass of every kind in every store exactly. Microbe loads and staling are
//! not tracked coarsely: on refining they are regenerated from each lot's age at its store's temperature,
//! so chicken a week old in a warm pantry comes back spoiled.
//!
//! Coarse people's eating and buying is the society area's (a population eats daily from its home and the
//! shops, and throws out what has gone off): it needs the food as objects, so a kitchen that is part of a
//! coarse population's home ([`worldsim_society::coarse::population_home`]) is never coarsened.

use crate::kind::{Food, Storage};
use crate::kitchen::things_in;
use crate::person::Kitchen;
use crate::recipe::kind_profile;
use crate::state::{self, FoodState, Made};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use worldsim_base::life::{self, Person};
use worldsim_base::matter::{self, Item};
use worldsim_base::rng::Rng;
use worldsim_base::{Problem, space};
use worldsim_engine::store::set_owned;
use worldsim_engine::{Duration, Ent, EventKind, Ledger, Plan, Sim, Time, Transition};

pub const TRANSITION: &str = "food:larder";

/// A quantity of one kind of food in one store, all made at about the same time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Lot {
    pub kind: Ent,
    pub store: Ent,
    pub mg: i64,
    pub made: Time,
    /// When it goes off where it is kept.
    pub expires: Time,
    /// Quality of made food, 1 for bought food.
    pub quality: f32,
}

/// The coarse representation of a kitchen's food: present while its food is not objects.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Larder {
    /// When `lots` were last settled.
    pub at: Time,
    pub lots: Vec<Lot>,
}

/// Food thrown away while a larder was coarse, per kind (entity id), in milligrams.
#[derive(Serialize, Clone, Debug, Default)]
pub struct Wasted {
    pub scope: Ent,
    pub mg: BTreeMap<u64, i64>,
}

pub(crate) struct PolicyKind(pub EventKind);

fn quantity(store: Ent) -> String {
    format!("food:mg/{}", store.0)
}

fn store_temp(sim: &Sim, store: Ent) -> f32 {
    if let Some(s) = store.view(&sim.world).try_cloned::<&Storage>() {
        return s.temp_c;
    }
    let probe = state::surroundings(&sim.world, store);
    if store.view(&sim.world).has(space::Place::id()) {
        return store
            .view(&sim.world)
            .try_cloned::<&crate::kind::Ambient>()
            .map(|a| a.temp_c)
            .unwrap_or(probe.0);
    }
    probe.0
}

/// Hours until food of `kind` kept at `temp_c` goes off, from fresh. Infinite if it does not.
pub fn shelf_life_h(sim: &Sim, food: &Food, temp_c: f32) -> f64 {
    let Some(m) = state::microbe(&sim.world, food.flora) else {
        return f64::INFINITY;
    };
    let r = state::flora_rate(&m, food, temp_c);
    if r <= 0.0 {
        return f64::INFINITY;
    }
    ((food.spoil_log - food.flora_log).max(0.0) / r) as f64
}

fn food(sim: &Sim, kind: Ent) -> Food {
    kind.view(&sim.world)
        .try_cloned::<&Food>()
        .unwrap_or_default()
}

/// The larder as it stands at `t`, and what was thrown away getting there.
pub fn settle(scope: Ent, l: &Larder, t: Time) -> (Larder, Wasted) {
    let mut out = l.clone();
    let mut wasted = Wasted {
        scope,
        ..Default::default()
    };
    for lot in out.lots.iter_mut() {
        if t > lot.expires {
            *wasted.mg.entry(lot.kind.0).or_default() += lot.mg;
            lot.mg = 0;
        }
    }
    out.lots.retain(|lot| lot.mg > 0);
    out.at = t.max(l.at);
    (out, wasted)
}

/// When food in state `s` kept in `store` goes off: now if it already has.
fn expiry(sim: &Sim, kind: Ent, store: Ent, s: &FoodState, now: Time) -> Time {
    let f = food(sim, kind);
    let Some(m) = state::microbe(&sim.world, f.flora) else {
        return Time::MAX;
    };
    let r = state::flora_rate(&m, &f, store_temp(sim, store));
    let left = (f.spoil_log - s.flora_log).max(0.0);
    if r <= 0.0 {
        return if left > 0.0 { Time::MAX } else { now };
    }
    now + Duration::from_secs_f64((left / r) as f64 * 3600.0)
}

pub fn larder(sim: &Sim, scope: Ent) -> Option<Larder> {
    if !sim.is_alive(scope) {
        return None;
    }
    scope.view(&sim.world).try_cloned::<&Larder>()
}

/// Mass per kind in a coarse larder now.
pub fn coarse_stock(sim: &Sim, scope: Ent) -> BTreeMap<Ent, i64> {
    let mut out = BTreeMap::new();
    if let Some(l) = larder(sim, scope) {
        let (l, _) = settle(scope, &l, sim.now());
        for lot in l.lots {
            *out.entry(lot.kind).or_default() += lot.mg;
        }
    }
    out
}

fn ledger_of_lots(lots: &[Lot]) -> Ledger {
    let mut led = Ledger::new();
    for lot in lots {
        led.add(&quantity(lot.store), lot.kind.0, lot.mg);
    }
    led
}

/// Food objects that belong to the scope's stock: in the place at any depth, not with people.
fn stock_items(sim: &Sim, scope: Ent) -> Vec<Ent> {
    things_in(sim, scope)
        .into_iter()
        .filter(|e| {
            let v = e.view(&sim.world);
            v.has(FoodState::id()) && v.has(Item::id()) && v.has(Food::id())
        })
        .collect()
}

fn has_batches(sim: &Sim, scope: Ent) -> bool {
    things_in(sim, scope).into_iter().any(|e| {
        let v = e.view(&sim.world);
        v.has(crate::cook::Batch::id()) || v.has(crate::cook::Part::id())
    })
}

struct LarderTransition;

struct RefinePlan {
    scope: Ent,
    items: Vec<(Lot, FoodState)>,
    /// Food objects already in the scope (put there while it was coarse), which stay as they are.
    strays: Ledger,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        let lots: Vec<Lot> = self.items.iter().map(|(l, _)| l.clone()).collect();
        let mut led = ledger_of_lots(&lots);
        for (q, s, a) in self.strays.iter() {
            led.add(q, s, a);
        }
        led
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        if let Some(l) = larder(sim, self.scope) {
            let (_, wasted) = settle(self.scope, &l, sim.now());
            if !wasted.mg.is_empty() {
                sim.emit(wasted);
            }
        }
        self.scope.view(&sim.world).remove(Larder::id());
        for (lot, s) in self.items {
            let e = matter::spawn_item(sim, lot.kind, lot.store);
            state::set_mass(sim, e, lot.mg);
            let f = food(sim, lot.kind);
            if f.category == "dish" || lot.quality < 1.0 {
                set_owned(
                    e.view(&sim.world),
                    Made {
                        quality: lot.quality,
                        profile: kind_profile(&f),
                        servings: lot.mg as f32 / 350_000.0,
                        ..Default::default()
                    },
                );
            }
            e.view(&sim.world).set(s);
            state::rebase(&sim.world, e, sim.now());
        }
    }
}

struct CoarsenPlan {
    scope: Ent,
    items: Vec<Ent>,
    lots: Vec<Lot>,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        ledger_of_lots(&self.lots)
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        for e in self.items {
            sim.delete(e);
        }
        let l = Larder {
            at: sim.now(),
            lots: self.lots,
        };
        self.scope.view(&sim.world).set(l);
    }
}

impl Transition for LarderTransition {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        match larder(sim, scope) {
            Some(l) => {
                let mut led = ledger_of_lots(&settle(scope, &l, sim.now()).0.lots);
                for (q, s, a) in self.measure_fine(sim, scope).iter() {
                    led.add(q, s, a);
                }
                led
            }
            None => Ledger::new(),
        }
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut led = Ledger::new();
        for e in stock_items(sim, scope) {
            if let (Some(kind), Some(store)) =
                (state::kind_of(&sim.world, e), space::container(sim, e))
            {
                led.add(&quantity(store), kind.0, matter::mass_mg(sim, e));
            }
        }
        led
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        let v = scope.view(&sim.world);
        v.has(Kitchen::id()) && !v.has(Larder::id())
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let l = larder(sim, scope).ok_or("no Larder")?;
        let (l, _) = settle(scope, &l, sim.now());
        let now = sim.now();
        let seed = state::world_seed(&sim.world);
        let mut items = Vec::new();
        for (i, lot) in l.lots.iter().enumerate() {
            if !sim.is_alive(lot.store) {
                return Err(format!("store #{} of a lot is gone", lot.store.0));
            }
            let f = food(sim, lot.kind);
            let unit_mg = ((if f.unit_g > 0.0 { f.unit_g } else { 500.0 }) * 1000.0) as i64;
            let mut left = lot.mg;
            let mut j = 0u64;
            while left > 0 {
                let mg = if left > unit_mg * 3 / 2 {
                    unit_mg
                } else {
                    left
                };
                left -= mg;
                let mut rng =
                    Rng::keyed(seed, &[0x1A2D, state::stable_key(sim, scope), i as u64, j]);
                j += 1;
                let temp = store_temp(sim, lot.store);
                let mut s = FoodState {
                    at: lot.made,
                    made: lot.made,
                    temp_c: temp,
                    ambient_c: temp,
                    tau_min: 60.0,
                    flora_log: f.flora_log + rng.normal() as f32 * 0.3,
                    loads: Vec::new(),
                    stale: 0.0,
                };
                for c in &f.contam {
                    if rng.unit() < c.prevalence as f64 {
                        s.loads.push(state::Load {
                            microbe: c.microbe,
                            log: c.log + rng.normal() as f32 * 0.5,
                            toxin_ug_g: 0.0,
                        });
                    }
                }
                let s = state::advance(&sim.world, &f, &s, now);
                items.push((Lot { mg, ..lot.clone() }, s));
            }
        }
        let strays = self.measure_fine(sim, scope);
        Ok(Box::new(RefinePlan {
            scope,
            items,
            strays,
        }))
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        if has_batches(sim, scope) {
            return Err("a dish is in progress".into());
        }
        let items = stock_items(sim, scope);
        let mut lots: Vec<Lot> = Vec::new();
        for &e in &items {
            let (Some(kind), Some(store)) =
                (state::kind_of(&sim.world, e), space::container(sim, e))
            else {
                return Err(format!("food #{} has no kind or store", e.0));
            };
            let now = sim.now();
            let s = state::state(sim, e);
            let made_at = s.as_ref().map(|s| s.made).unwrap_or(now);
            let expires = s
                .map(|s| expiry(sim, kind, store, &s, now))
                .unwrap_or(Time::MAX);
            let quality = state::made(sim, e).map(|m| m.quality).unwrap_or(1.0);
            let mg = matter::mass_mg(sim, e);
            match lots.iter_mut().find(|l| {
                l.kind == kind
                    && l.store == store
                    && (l.made.0 - made_at.0).abs() < Duration::days(1).0 as i64
                    // A lot goes off all at once: food already off never joins food still good.
                    && (l.expires == expires
                        || (l.expires > now && expires > now
                            && (l.expires.0.saturating_sub(expires.0)).abs() < Duration::hours(12).0 as i64))
            }) {
                Some(l) => {
                    let total = l.mg + mg;
                    if total > 0 {
                        l.made = Time(
                            ((l.made.0 as i128 * l.mg as i128 + made_at.0 as i128 * mg as i128)
                                / total as i128) as i64,
                        );
                        l.quality = (l.quality * l.mg as f32 + quality * mg as f32) / total as f32;
                    }
                    l.mg = total;
                    l.expires = l.expires.min(expires);
                }
                None => lots.push(Lot {
                    kind,
                    store,
                    mg,
                    made: made_at,
                    expires,
                    quality,
                }),
            }
        }
        lots.retain(|l| l.mg > 0);
        Ok(Box::new(CoarsenPlan { scope, items, lots }))
    }
}

/// The places from which someone bears on a kitchen's resolution: every room of its home or building
/// (anyone there may walk in any moment), and one exit from it.
fn near_places(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut places = space::rooms(sim, space::unit_of(sim, place));
    if !places.contains(&place) {
        places.push(place);
    }
    for x in space::exits(sim, place) {
        if !places.contains(&x.to) {
            places.push(x.to);
        }
    }
    places
}

/// Whether an individual person is anywhere near `place` ([`near_places`]).
fn people_near(sim: &Sim, place: Ent) -> bool {
    let places = near_places(sim, place);
    places.into_iter().any(|p| {
        space::contents(sim, p)
            .into_iter()
            .any(|e| e.view(&sim.world).has(Person::id()))
    })
}

/// Kitchens whose resolution someone at any of `places` bears on ([`near_places`]).
fn kitchens_near(sim: &Sim, places: &[Option<Ent>]) -> Vec<Ent> {
    let mut out = Vec::new();
    for &place in places.iter().flatten() {
        for p in near_places(sim, place) {
            if p.view(&sim.world).has(Kitchen::id()) && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Refines a kitchen someone is near or that is part of a coarse population's home, and coarsens it
/// otherwise.
pub fn update_scope(sim: &mut Sim, scope: Ent) {
    let fine = LarderTransition.is_fine(sim, scope);
    let near =
        people_near(sim, scope) || worldsim_society::coarse::population_home(sim, scope).is_some();
    let result = match (near, fine) {
        (true, false) => sim.refine(TRANSITION, scope),
        (false, true) => sim.coarsen(TRANSITION, scope),
        _ => Ok(()),
    };
    match result {
        Ok(()) => {}
        Err(worldsim_engine::ResolutionError::Refused(_)) => {}
        Err(e) => sim.emit(Problem {
            what: format!("larder at {}: {e}", life::display_name(sim, scope)),
        }),
    }
}

/// Every kitchen to the resolution its surroundings call for.
pub fn update_all(sim: &mut Sim) {
    let mut kitchens = Vec::new();
    sim.world
        .query::<()>()
        .with(Kitchen::id())
        .build()
        .each_entity(|e, _| kitchens.push(Ent::from(e)));
    for k in kitchens {
        update_scope(sim, k);
    }
}

fn check_soon(sim: &mut Sim, kitchens: Vec<Ent>) {
    let kind = sim.res::<PolicyKind>().0;
    for k in kitchens {
        sim.schedule(sim.now(), kind, k.0, 0);
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Larder>("food:Larder")?;
    sim.observable::<Wasted>("food:Wasted")?;
    sim.transition(TRANSITION, LarderTransition)?;
    let k = sim.on_event("food:larder_policy", |sim, ev| {
        if sim.is_alive(Ent(ev.subject)) {
            update_scope(sim, Ent(ev.subject))
        }
    })?;
    sim.insert_res(PolicyKind(k));
    // Checked by event rather than inside the signal, so whoever moved or left is settled first.
    sim.subscribe::<worldsim_base::builtin::Moved>(|sim, m| {
        let ks = kitchens_near(sim, &[m.from, Some(m.to)]);
        check_soon(sim, ks);
    });
    sim.subscribe::<worldsim_base::Appeared>(|sim, a| {
        let ks = kitchens_near(sim, &[space::place_of(sim, a.who)]);
        check_soon(sim, ks);
    });
    sim.subscribe::<worldsim_base::Leaving>(|sim, a| {
        let ks = kitchens_near(sim, &[space::place_of(sim, a.who)]);
        check_soon(sim, ks);
    });
    // Whether a coarse population eats from a kitchen follows who rents its dwelling.
    sim.subscribe::<worldsim_society::household::TenancyChanged>(|sim, t| {
        let ks: Vec<Ent> = worldsim_society::property::dwelling_places(sim, t.dwelling)
            .into_iter()
            .filter(|p| p.view(&sim.world).has(Kitchen::id()))
            .collect();
        check_soon(sim, ks);
    });
    Ok(())
}
