//! The state of a particular portion of food, and how it changes over time.
//!
//! A food object carries a [`FoodState`] valid at one instant, plus what it needs to know to evaluate
//! itself at any later instant without anything ticking: its temperature then, the temperature of where
//! it is, and how fast it approaches that (Newton cooling, faster for small portions). Between those
//! instants microbes grow or die by the cardinal temperature model and starch retrogrades. The state is
//! rebased whenever the food (or anything holding it) moves, by an observer on containment, so the
//! surroundings it assumes are always the real ones.

use crate::kind::{Aged, Ambient, Climate, Flavor, Food, Microbe, Nutrition, Storage};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::matter::{Item, Mass, Volume};
use worldsim_base::rng::Rng;
use worldsim_base::space::{In, Place};
use worldsim_base::{WorldStart, life};
use worldsim_engine::store::set_owned;
use worldsim_engine::{Ent, Sim, Time};

/// Counts below this are treated as absent, log10 CFU/g.
pub const ABSENT_LOG: f32 = -4.0;

/// A microbe population in a food.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Load {
    pub microbe: Ent,
    /// log10 CFU/g.
    pub log: f32,
    /// Toxin made so far, µg/g.
    #[serde(default)]
    pub toxin_ug_g: f32,
}

/// State of a food object, valid at `at`. Read it through [`state`], which evaluates it at the current
/// time.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct FoodState {
    pub at: Time,
    /// When it was made, bought or harvested.
    pub made: Time,
    /// Core temperature at `at`, °C.
    pub temp_c: f32,
    /// Temperature of where it has been since `at`.
    pub ambient_c: f32,
    /// Thermal time constant there, minutes.
    pub tau_min: f32,
    /// Spoilage flora, log10 CFU/g.
    pub flora_log: f32,
    pub loads: Vec<Load>,
    /// Staling (starch retrogradation, drying), 0 fresh to 1 hard and dry.
    pub stale: f32,
}

/// What a made food is: nutrients per 100 g, taste, and what it contains.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Profile {
    pub nutrition: Nutrition,
    pub flavor: Flavor,
    pub traits: Vec<String>,
    pub cuisines: Vec<String>,
    /// Satiety per kcal relative to an average food.
    #[serde(default = "one")]
    pub satiety: f32,
}

fn one() -> f32 {
    1.0
}

/// On food someone made: a dish, a part of a dish in progress, an improvised meal.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Made {
    /// The recipe followed, if any.
    pub recipe: Ent,
    pub cook: Ent,
    /// 0 (inedible) to 1 (excellent), as made.
    pub quality: f32,
    pub profile: Profile,
    pub servings: f32,
    /// Who it was made or served for; empty for anyone.
    pub for_whom: Vec<Ent>,
}

/// The food kind of an object, inherited from its kind.
pub fn food_of(world: &World, e: Ent) -> Option<Food> {
    if !world.is_alive(Entity::new(e.0)) {
        return None;
    }
    e.view(world).try_cloned::<&Food>()
}

pub fn is_food(sim: &Sim, e: Ent) -> bool {
    sim.is_alive(e) && e.view(&sim.world).has(Food::id()) && e.view(&sim.world).has(Item::id())
}

pub fn made(sim: &Sim, e: Ent) -> Option<Made> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Made>()
}

/// What `e` is like to eat: its own profile if someone made it, otherwise its kind's.
pub fn profile(sim: &Sim, e: Ent) -> Option<Profile> {
    if let Some(m) = made(sim, e) {
        return Some(m.profile);
    }
    let f = food_of(&sim.world, e)?;
    Some(Profile {
        nutrition: f.nutrition,
        flavor: f.flavor,
        traits: f.traits,
        cuisines: f.cuisines,
        satiety: f.satiety,
    })
}

pub fn mass_g(world: &World, e: Ent) -> f32 {
    e.view(world)
        .try_cloned::<&Mass>()
        .map(|m| m.mg as f32 / 1000.0)
        .unwrap_or(0.0)
}

/// Sets the mass of a food object, keeping its volume consistent with its density.
pub fn set_mass(sim: &Sim, e: Ent, mg: i64) {
    let density = food_of(&sim.world, e).map(|f| f.density).unwrap_or(1.0);
    let v = e.view(&sim.world);
    set_owned(v, Mass { mg });
    set_owned(
        v,
        Volume {
            ul: (mg as f64 / density.max(0.05) as f64).round() as i64,
        },
    );
}

/// The kind an object is an instance of.
pub fn kind_of(world: &World, e: Ent) -> Option<Ent> {
    e.view(world).target(flecs::IsA::ID, 0).map(Ent::from)
}

/// The kind an object is an instance of and the kinds that kind is in turn (a shop's "rice" is rice).
pub fn kinds_of(world: &World, e: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut cur = e;
    for _ in 0..4 {
        let Some(k) = kind_of(world, cur) else {
            break;
        };
        out.push(k);
        cur = k;
    }
    out
}

pub fn microbe(world: &World, e: Ent) -> Option<Microbe> {
    if e.is_none() || !world.is_alive(Entity::new(e.0)) {
        return None;
    }
    e.view(world).try_cloned::<&Microbe>()
}

/// Growth rate of `m` in log10 CFU/g per hour at `t` °C in a food of water activity `aw` and pH `ph`.
/// Negative above the growth range, where it dies.
pub fn growth_rate(m: &Microbe, t: f32, aw: f32, ph: f32) -> f32 {
    if t >= m.t_max {
        let d = m.death.d_min * 10f32.powf((m.death.t_ref - t) / m.death.z.max(0.1));
        return -60.0 / d.max(1e-4);
    }
    if t <= m.t_min || m.rate <= 0.0 {
        return 0.0;
    }
    // Rosso's cardinal temperature model with inflection.
    let (tmin, topt, tmax) = (m.t_min, m.t_opt, m.t_max);
    let num = (t - tmax) * (t - tmin).powi(2);
    let den =
        (topt - tmin) * ((topt - tmin) * (t - topt) - (topt - tmax) * (topt + tmin - 2.0 * t));
    let gt = if den.abs() < 1e-6 {
        0.0
    } else {
        (num / den).clamp(0.0, 1.0)
    };
    let gaw = ((aw - m.aw_min) / (1.0 - m.aw_min).max(1e-3)).clamp(0.0, 1.0);
    let gph = ((ph - m.ph_min) / (7.0 - m.ph_min).max(1e-3)).clamp(0.0, 1.0);
    m.rate * gt * gaw * gph
}

/// Relative staling rate at `t` °C: fastest just above freezing, none frozen or hot.
pub fn staling_factor(t: f32) -> f32 {
    if !(-2.0..60.0).contains(&t) {
        return 0.0;
    }
    (-((t - 4.0) / 15.0).powi(2)).exp()
}

/// Growth of the spoilage flora of `food` at `t` °C, in log10 CFU/g per hour.
pub fn flora_rate(m: &Microbe, food: &Food, t: f32) -> f32 {
    let r = growth_rate(m, t, food.aw, food.ph);
    if r > 0.0 { r * food.intact } else { r }
}

fn grow(load: &mut Load, m: &Microbe, mut r: f32, hours: f32) {
    // What survives cooking of a spore former is spores, which hot holding does not kill.
    if r < 0.0 && m.spore_offset > 0.0 {
        r = 0.0;
    }
    let before = load.log;
    let after = (before + r * hours).min(m.max_log.max(before));
    if let Some(tx) = m.toxin
        && r > 0.0
    {
        let above = if before >= tx.from_log {
            hours
        } else if after > tx.from_log {
            hours - (tx.from_log - before) / r
        } else {
            0.0
        };
        load.toxin_ug_g += tx.ug_g_h * above.max(0.0);
    }
    load.log = after;
}

/// Temperature `hours` after the state's instant.
pub fn temp_after(s: &FoodState, hours: f64) -> f32 {
    let tau_h = (s.tau_min as f64 / 60.0).max(1e-3);
    s.ambient_c + (s.temp_c - s.ambient_c) * (-hours / tau_h).exp() as f32
}

const TRANSIENT_STEPS: usize = 24;

/// The state at `to`, assuming it stays where the state says from `s.at` on.
pub fn advance(world: &World, food: &Food, s: &FoodState, to: Time) -> FoodState {
    let mut out = s.clone();
    if to <= s.at {
        return out;
    }
    let total_h = (to - s.at).as_hours_f64();
    let tau_h = (s.tau_min as f64 / 60.0).max(1e-3);
    let transient_h = if (s.temp_c - s.ambient_c).abs() < 0.3 {
        0.0
    } else {
        (tau_h * 6.0).min(total_h)
    };
    let flora = microbe(world, food.flora);
    let microbes: Vec<Option<Microbe>> =
        s.loads.iter().map(|l| microbe(world, l.microbe)).collect();
    let mut flora_load = Load {
        microbe: food.flora,
        log: s.flora_log,
        toxin_ug_g: 0.0,
    };
    let step = |temp: f32, hours: f32, out: &mut FoodState, flora_load: &mut Load| {
        if hours <= 0.0 {
            return;
        }
        if let Some(m) = &flora {
            grow(flora_load, m, flora_rate(m, food, temp), hours);
        }
        for (l, m) in out.loads.iter_mut().zip(&microbes) {
            if let Some(m) = m {
                grow(l, m, growth_rate(m, temp, food.aw, food.ph), hours);
            }
        }
        out.stale = (out.stale + food.staling * staling_factor(temp) * hours).clamp(0.0, 1.0);
    };
    if transient_h > 0.0 {
        let dt = transient_h / TRANSIENT_STEPS as f64;
        for i in 0..TRANSIENT_STEPS {
            let mid = temp_after(s, dt * (i as f64 + 0.5));
            step(mid, dt as f32, &mut out, &mut flora_load);
        }
    }
    step(
        s.ambient_c,
        (total_h - transient_h) as f32,
        &mut out,
        &mut flora_load,
    );
    out.flora_log = flora_load.log;
    out.loads
        .retain(|l| l.log > ABSENT_LOG || l.toxin_ug_g > 0.0);
    out.temp_c = temp_after(s, total_h);
    out.at = to;
    out
}

/// Temperature and thermal time constant (for 300 g) of where `e` is.
pub fn surroundings(world: &World, e: Ent) -> (f32, f32) {
    let climate = world.try_cloned::<&Climate>().unwrap_or_default();
    let mut cur = e;
    for _ in 0..32 {
        let Some(c) = cur.view(world).target(In::id(), 0).map(Ent::from) else {
            break;
        };
        let v = c.view(world);
        // A fridge or freezer left open keeps nothing cold: what is in it takes the air of the room.
        let open = v
            .try_cloned::<&worldsim_base::closure::Closure>()
            .is_some_and(|c| c.open);
        if let Some(st) = v.try_cloned::<&Storage>()
            && !open
        {
            return (st.temp_c, st.tau_min);
        }
        if v.has(Place::id()) {
            let t = v
                .try_cloned::<&Ambient>()
                .map(|a| a.temp_c)
                .unwrap_or(climate.indoor_c);
            return (t, climate.tau_min);
        }
        cur = c;
    }
    (climate.indoor_c, climate.tau_min)
}

/// Thermal time constant of `mass_g` of food where the constant for 300 g is `tau_300`.
pub fn tau_for(tau_300: f32, mass_g: f32) -> f32 {
    (tau_300 * (mass_g.max(1.0) / 300.0).cbrt()).clamp(3.0, 2880.0)
}

/// The state of `e` now. `None` if it is not a food object with state.
pub fn state(sim: &Sim, e: Ent) -> Option<FoodState> {
    state_at(&sim.world, e, sim.now())
}

pub fn state_at(world: &World, e: Ent, t: Time) -> Option<FoodState> {
    if !world.is_alive(Entity::new(e.0)) {
        return None;
    }
    let s = e.view(world).try_cloned::<&FoodState>()?;
    with_food(world, e, |food| advance(world, food, &s, t))
}

/// Runs `f` on the kind data of food object `e` without copying it.
fn with_food<R>(world: &World, e: Ent, f: impl FnOnce(&Food) -> R) -> Option<R> {
    e.view(world)
        .try_get::<Option<&Food>>(|food| food.map(f))
        .flatten()
}

/// Evaluates `e` up to `now` under its old surroundings, then takes on its current ones.
pub fn rebase(world: &World, e: Ent, now: Time) {
    let Some(mut s) = state_at(world, e, now) else {
        return;
    };
    let (ambient, tau) = surroundings(world, e);
    s.ambient_c = ambient;
    s.tau_min = tau_for(tau, mass_g(world, e));
    e.view(world).set(s);
}

/// Writes a state evaluated at `now` back, with surroundings refreshed.
pub fn store(world: &World, e: Ent, mut s: FoodState) {
    let (ambient, tau) = surroundings(world, e);
    s.ambient_c = ambient;
    s.tau_min = tau_for(tau, mass_g(world, e));
    e.view(world).set(s);
}

/// A key for `e` that is stable across runs: a hash of its def id if it has one.
pub fn stable_key(sim: &Sim, e: Ent) -> u64 {
    match sim.defs.name_of(e) {
        Some(name) => name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
        }),
        None => e.0,
    }
}

pub fn world_seed(world: &World) -> u64 {
    world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0)
}

/// A fresh state for a food object that has none: as bought, with spoilage flora and pathogens sampled
/// from its kind, at the temperature of where it is.
pub fn fresh(world: &World, e: Ent, food: &Food, now: Time, rng: &mut Rng) -> FoodState {
    let (ambient, tau) = surroundings(world, e);
    let mut loads = Vec::new();
    for c in &food.contam {
        if rng.unit() < c.prevalence as f64 {
            loads.push(Load {
                microbe: c.microbe,
                log: c.log + rng.normal() as f32 * 0.5,
                toxin_ug_g: 0.0,
            });
        }
    }
    FoodState {
        at: now,
        made: now,
        temp_c: ambient,
        ambient_c: ambient,
        tau_min: tau_for(tau, mass_g(world, e)),
        flora_log: food.flora_log + rng.normal() as f32 * 0.3,
        loads,
        stale: 0.0,
    }
}

/// Gives a food object a state if it has none. Called for every food object when the world is ready and
/// whenever one is put somewhere, so food created by any mod gets one.
pub fn ensure(world: &World, e: Ent, now: Time) {
    let v = e.view(world);
    if v.has(FoodState::id()) || !v.has(Item::id()) {
        return;
    }
    // Food placed while data loads, before the clock is set to the world's start, gets its state when the
    // world is ready; made now it would be as old as the gap.
    if world
        .try_cloned::<&WorldStart>()
        .is_some_and(|w| now < w.at)
    {
        return;
    }
    let Some(food) = food_of(world, e) else {
        return;
    };
    if mass_g(world, e) <= 0.0 {
        let mg = (food.unit_g * 1000.0).round() as i64;
        set_owned(v, Mass { mg });
        set_owned(
            v,
            Volume {
                ul: (mg as f64 / food.density.max(0.05) as f64).round() as i64,
            },
        );
    }
    let mut rng = Rng::keyed(world_seed(world), &[0xF00D, e.0]);
    let mut s = fresh(world, e, &food, now, &mut rng);
    if let Some(aged) = v.try_cloned::<&Aged>() {
        let back = worldsim_engine::Duration::from_secs_f64(aged.hours.max(0.0) as f64 * 3600.0);
        let start = Time(now.0 - back.0 as i64);
        s.at = start;
        s.made = start;
        if let Some(t) = aged.temp_c {
            s.temp_c = t;
        }
        v.remove(Aged::id());
    }
    v.set(s);
}

/// Rebases every food object at or inside `e` after `e` moved.
pub fn relocated(world: &World, e: Ent, now: Time) {
    let v = e.view(world);
    if v.has(Place::id()) {
        return;
    }
    if v.has(FoodState::id()) {
        rebase(world, e, now);
    } else {
        ensure(world, e, now);
    }
    let mut stack = vec![(e, 0)];
    while let Some((c, depth)) = stack.pop() {
        if depth >= 4 {
            continue;
        }
        let mut inside = Vec::new();
        world
            .query::<()>()
            .with((In::id(), c.0))
            .build()
            .each_entity(|x, _| inside.push(Ent::from(x)));
        for x in inside {
            let xv = x.view(world);
            if xv.has(Place::id()) {
                continue;
            }
            if xv.has(FoodState::id()) {
                rebase(world, x, now);
            }
            stack.push((x, depth + 1));
        }
    }
}

/// Mixes the microbe loads of several foods by mass: (state, grams) pairs.
pub fn mix_loads(parts: &[(&FoodState, f32)]) -> (f32, Vec<Load>) {
    let total: f32 = parts.iter().map(|(_, g)| *g).sum::<f32>().max(1e-6);
    let mean_log = |cfu: f64| {
        if cfu <= 0.0 {
            ABSENT_LOG - 1.0
        } else {
            (cfu / total as f64).log10() as f32
        }
    };
    let flora: f64 = parts
        .iter()
        .map(|(s, g)| 10f64.powf(s.flora_log as f64) * *g as f64)
        .sum();
    let mut ids: Vec<Ent> = Vec::new();
    for (s, _) in parts {
        for l in &s.loads {
            if !ids.contains(&l.microbe) {
                ids.push(l.microbe);
            }
        }
    }
    let loads = ids
        .into_iter()
        .map(|id| {
            let mut cfu = 0.0f64;
            let mut toxin = 0.0f32;
            for (s, g) in parts {
                for l in s.loads.iter().filter(|l| l.microbe == id) {
                    cfu += 10f64.powf(l.log as f64) * *g as f64;
                    toxin += l.toxin_ug_g * g;
                }
            }
            Load {
                microbe: id,
                log: mean_log(cfu),
                toxin_ug_g: toxin / total,
            }
        })
        .filter(|l| l.log > ABSENT_LOG || l.toxin_ug_g > 0.0)
        .collect();
    (mean_log(flora), loads)
}

/// Holds food at `core_c` for `minutes`: kills what cannot survive it (down to the spore floor of spore
/// formers) and destroys heat-labile toxins.
pub fn heat(world: &World, food: &Food, s: &mut FoodState, core_c: f32, minutes: f32) {
    let kill = |m: &Microbe, log: f32| -> f32 {
        let r = growth_rate(m, core_c, 1.0, 7.0);
        if r >= 0.0 {
            return log;
        }
        let after = log + r * minutes / 60.0;
        if m.spore_offset > 0.0 {
            after.max(log - m.spore_offset)
        } else {
            after
        }
    };
    if let Some(m) = microbe(world, food.flora) {
        s.flora_log = kill(&m, s.flora_log);
    }
    for l in &mut s.loads {
        if let Some(m) = microbe(world, l.microbe) {
            l.log = kill(&m, l.log);
            if core_c >= 80.0 && !m.toxin.is_some_and(|t| t.heat_stable) {
                l.toxin_ug_g = 0.0;
            }
        }
    }
    s.loads.retain(|l| l.log > ABSENT_LOG || l.toxin_ug_g > 0.0);
    s.temp_c = s.temp_c.max(core_c);
}

/// How far gone `e` is: 0 fresh, 1 at the point of being spoiled (it smells off), above 1 spoiled.
pub fn spoilage(world: &World, food: &Food, s: &FoodState) -> f32 {
    if food.flora.is_none()
        || !world.is_alive(Entity::new(food.flora.0))
        || !food.flora.view(world).has(Microbe::id())
    {
        return 0.0;
    }
    ((s.flora_log - food.flora_log) / (food.spoil_log - food.flora_log).max(0.5)).max(0.0)
}

/// Whether a person handling it would notice it has gone off.
pub fn looks_spoiled(sim: &Sim, e: Ent) -> bool {
    if !sim.is_alive(e) {
        return false;
    }
    let Some(s) = e.view(&sim.world).try_cloned::<&FoodState>() else {
        return false;
    };
    let now = sim.now();
    with_food(&sim.world, e, |food| {
        spoilage(&sim.world, food, &advance(&sim.world, food, &s, now)) >= 1.0
    })
    .unwrap_or(false)
}

/// Freshness as it bears on taste: 1 fresh, falling as spoilage nears and passes the point of spoiling.
pub fn freshness(world: &World, food: &Food, s: &FoodState) -> f32 {
    let sp = spoilage(world, food, s);
    (1.0 - (sp - 0.5).max(0.0) * 1.4).clamp(0.0, 1.0)
}

/// Display description of a food object's condition, for clients.
pub fn describe(sim: &Sim, e: Ent) -> String {
    let name = life::display_name(sim, e);
    let (Some(food), Some(s)) = (food_of(&sim.world, e), state(sim, e)) else {
        return name;
    };
    let mut words = Vec::new();
    if spoilage(&sim.world, &food, &s) >= 1.0 {
        words.push("spoiled");
    }
    if s.temp_c <= -2.0 {
        words.push("frozen");
    } else if s.temp_c >= 50.0 {
        words.push("hot");
    } else if s.temp_c >= 30.0 {
        words.push("warm");
    }
    if food.staling > 0.0 && s.stale >= 0.5 {
        words.push("day-old");
    }
    if words.is_empty() {
        name
    } else {
        format!("{} {name}", words.join(", "))
    }
}
