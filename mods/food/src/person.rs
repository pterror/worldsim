//! What each person brings to food: tastes, diet, cooking skill and the recipes they know, what they have
//! eaten lately, and the kitchen they usually eat from.
//!
//! None of it is tracked by a population, so it is generated when a person appears, from a stream keyed
//! by who they are (so a person refined again from an unchanged population comes back the same), and
//! forgotten when they are coarsened.

use crate::kind::{FLAVORS, Flavor};
use crate::recipe::{Cookbook, recipe};
use crate::state::{self, Profile, stable_key, world_seed};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use worldsim_base::population::Member;
use worldsim_base::rng::Rng;
use worldsim_base::{life, space};
use worldsim_engine::{Ent, Sim, Time};
use worldsim_society::{household, property};

/// A person's tastes.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Palate {
    /// Preferred intensity of each flavor dimension, 0..1.
    pub ideal: Flavor,
    /// How much each dimension's distance from the ideal matters.
    pub weight: Flavor,
    /// Liking learned from experience, per recipe or food kind, -1..1.
    pub learned: Vec<(Ent, f32)>,
    /// Familiarity with each cuisine, 0..1.
    pub cuisines: Vec<(String, f32)>,
    /// Traits never eaten, for diet or belief (meat, pork, alcohol).
    pub avoid: Vec<String>,
    /// Traits that make them ill (peanut, shellfish, gluten, dairy).
    pub allergies: Vec<String>,
    /// How careful they are about food safety, 0..1.
    pub caution: f32,
    /// How much they enjoy the unfamiliar, 0..1.
    pub adventurous: f32,
}

impl Palate {
    pub fn learned(&self, key: Ent) -> f32 {
        self.learned
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }
    pub fn learn(&mut self, key: Ent, toward: f32, rate: f32) {
        match self.learned.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => *v += (toward - *v) * rate,
            None => self.learned.push((key, toward * rate)),
        }
    }
    pub fn familiarity(&self, cuisine: &str) -> f32 {
        self.cuisines
            .iter()
            .find(|(c, _)| c == cuisine)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }
    pub fn familiarize(&mut self, cuisine: &str, by: f32) {
        match self.cuisines.iter_mut().find(|(c, _)| c == cuisine) {
            Some((_, v)) => *v = (*v + (1.0 - *v) * by).min(1.0),
            None => self.cuisines.push((cuisine.to_string(), by)),
        }
    }

    /// How well a flavor matches these tastes, -1..1.
    pub fn flavor_fit(&self, f: &Flavor) -> f32 {
        let (x, p, w) = (f.arr(), self.ideal.arr(), self.weight.arr());
        let mut dist = 0.0;
        let mut total = 0.0;
        for i in 0..FLAVORS.len() {
            // Too little of something liked matters less than too much of anything.
            let d = x[i] - p[i];
            dist += w[i] * if d > 0.0 { d * 1.5 } else { -d * 0.7 };
            total += w[i];
        }
        (1.0 - 2.5 * dist / total.max(1e-3)).clamp(-1.0, 1.0)
    }
}

/// A person's cooking.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Cook {
    /// General kitchen competence, 0..1.
    pub skill: f32,
    /// Skill per technique, 0..1.
    pub techniques: Vec<(Ent, f32)>,
    /// Recipes they know by heart.
    pub known: Vec<Ent>,
    /// How many times they have made each recipe.
    pub made: Vec<(Ent, u32)>,
}

impl Cook {
    pub fn technique(&self, t: Ent) -> f32 {
        self.techniques
            .iter()
            .find(|(k, _)| *k == t)
            .map(|(_, v)| *v)
            .unwrap_or(self.skill * 0.8)
    }
    pub fn times_made(&self, r: Ent) -> u32 {
        self.made
            .iter()
            .find(|(k, _)| *k == r)
            .map(|(_, v)| *v)
            .unwrap_or(0)
    }
    /// Effective ability for one step of a recipe, 0..1.
    pub fn ability(&self, technique: Ent, recipe: Ent) -> f32 {
        let fam = 1.0 - 0.85f32.powi(self.times_made(recipe) as i32);
        let known = if self.known.contains(&recipe) {
            0.1
        } else {
            0.0
        };
        (self.technique(technique) * 0.55 + self.skill * 0.25 + fam * 0.2 + known).clamp(0.0, 1.0)
    }
    /// Practice: skill rises with diminishing returns, faster on harder work.
    pub fn practise(&mut self, technique: Ent, recipe: Ent, difficulty: f32) {
        let gain = 0.015 + 0.03 * difficulty;
        let cur = self.technique(technique);
        match self.techniques.iter_mut().find(|(k, _)| *k == technique) {
            Some((_, v)) => *v += (1.0 - *v) * gain,
            None => self.techniques.push((technique, cur + (1.0 - cur) * gain)),
        }
        self.skill += (1.0 - self.skill) * gain * 0.3;
        if !recipe.is_none() {
            match self.made.iter_mut().find(|(k, _)| *k == recipe) {
                Some((_, n)) => *n += 1,
                None => self.made.push((recipe, 1)),
            }
            if !self.known.contains(&recipe) && self.times_made(recipe) >= 2 {
                self.known.push(recipe);
            }
        }
    }
}

/// Recent intake: nutrient totals decaying with a one-day time constant, so they read as "about a day's
/// worth" for a steady eater.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Intake {
    pub at: Time,
    pub kcal: f32,
    pub protein: f32,
    pub fat: f32,
    pub carb: f32,
    pub fiber: f32,
    pub sugar: f32,
    pub sodium_mg: f32,
    pub last_meal: Time,
}

pub const INTAKE_TAU_H: f64 = 24.0;

impl Intake {
    pub fn decayed(&self, t: Time) -> Intake {
        let f = if t > self.at {
            (-(t - self.at).as_hours_f64() / INTAKE_TAU_H).exp() as f32
        } else {
            1.0
        };
        Intake {
            at: t,
            kcal: self.kcal * f,
            protein: self.protein * f,
            fat: self.fat * f,
            carb: self.carb * f,
            fiber: self.fiber * f,
            sugar: self.sugar * f,
            sodium_mg: self.sodium_mg * f,
            last_meal: self.last_meal,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Meal {
    pub at: Time,
    /// The recipe, or the food kind if no recipe.
    pub what: Ent,
    pub grams: f32,
    /// How unfamiliar it was, 0..1.
    pub novelty: f32,
}

/// What a person ate lately, newest last.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Meals {
    pub recent: VecDeque<Meal>,
}

pub const MEALS_KEPT: usize = 16;

/// The kitchen a person usually eats from and stocks.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Regular {
    pub kitchen: Ent,
}

/// A place where food is kept and cooked for a household.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Kitchen;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Weighted {
    pub name: String,
    pub weight: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Diet {
    pub name: String,
    pub avoid: Vec<String>,
    pub prevalence: f32,
}

/// How people in this setting eat. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Foodways {
    /// Cuisines everyone here knows somewhat, with familiarity.
    pub familiar: Vec<Weighted>,
    /// The cuisines a person may have grown up with, by share of people.
    pub heritage: Vec<Weighted>,
    pub diets: Vec<Diet>,
    /// Allergies and intolerances by trait, with prevalence.
    pub allergies: Vec<Weighted>,
    /// Cuisines whose people tend to like more chilli heat.
    pub hot_cuisines: Vec<String>,
}

/// Extra liking terms from other mods (the mind's likes and associations): f(sim, person, food) -> -1..1.
#[derive(Default, Clone)]
pub struct LikingSources(pub Vec<LikingSource>);

pub type LikingSource = Rc<dyn Fn(&Sim, Ent, Ent) -> f32>;

pub fn add_liking_source(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> f32 + 'static) {
    sim.res_mut::<LikingSources>().0.push(Rc::new(f));
}

pub fn get<T: ComponentId + DataComponent + Clone + ComponentType<flecs_ecs::core::Struct>>(
    sim: &Sim,
    who: Ent,
) -> Option<T> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world).try_cloned::<&T>()
}

/// The kitchen `who` eats from and keeps stocked: in their household's home, a place of the dwelling
/// that is a kitchen or keeps food chilled; else the kitchen they have been eating from.
pub fn home_kitchen(sim: &Sim, who: Ent) -> Option<Ent> {
    if let Some(home) = household::home_of(sim, who) {
        let places = property::dwelling_places(sim, home);
        if let Some(k) = places
            .iter()
            .copied()
            .find(|p| p.view(&sim.world).has(Kitchen::id()))
            .or_else(|| {
                places
                    .iter()
                    .copied()
                    .find(|p| crate::kitchen::storage_for(sim, *p, "chill").is_some())
            })
        {
            return Some(k);
        }
    }
    get::<Regular>(sim, who)
        .map(|r| r.kitchen)
        .filter(|k| sim.is_alive(*k))
}

/// The nearest kitchen to `from` within a few exits.
pub fn nearest_kitchen(sim: &Sim, from: Ent) -> Option<Ent> {
    let mut seen = HashSet::from([from]);
    let mut frontier = vec![from];
    for _ in 0..4 {
        let mut kitchens: Vec<Ent> = frontier
            .iter()
            .copied()
            .filter(|p| p.view(&sim.world).has(Kitchen::id()))
            .collect();
        if !kitchens.is_empty() {
            kitchens.sort();
            return kitchens.first().copied();
        }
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
    None
}

/// A key identifying who a person is independently of entity ids, so their tastes regenerate the same.
pub fn person_key(sim: &Sim, who: Ent) -> u64 {
    if let Some(m) = get::<Member>(sim, who) {
        let born = life::born(sim, who).map(|b| b.0 as u64).unwrap_or(0);
        let year = worldsim_base::calendar::to_civil(Time(born as i64)).year as u64;
        return stable_key(sim, m.population) ^ (year << 20) ^ (m.slot as u64).wrapping_mul(0x9E37);
    }
    stable_key(sim, who)
}

fn pick_weighted<'a>(rng: &mut Rng, items: &'a [Weighted]) -> Option<&'a Weighted> {
    let total: f32 = items.iter().map(|w| w.weight.max(0.0)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = rng.unit() as f32 * total;
    for w in items {
        x -= w.weight.max(0.0);
        if x <= 0.0 {
            return Some(w);
        }
    }
    items.last()
}

fn n(rng: &mut Rng, mean: f32, sd: f32) -> f32 {
    (mean + rng.normal() as f32 * sd).clamp(0.0, 1.0)
}

/// Sets up a person's tastes, cooking and kitchen if they have none.
pub fn setup(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) || get::<Palate>(sim, who).is_some() {
        return;
    }
    if !sim.try_res::<Cookbook>().is_some_and(|b| b.ready) {
        return;
    }
    let mut rng = Rng::keyed(world_seed(&sim.world), &[0xC00C, person_key(sim, who)]);
    let age = life::age_years(sim, who).unwrap_or(30) as f32;
    let ways = sim.world.try_cloned::<&Foodways>().unwrap_or_default();
    let child = age < 13.0;

    let mut cuisines: Vec<(String, f32)> = ways
        .familiar
        .iter()
        .map(|w| (w.name.clone(), w.weight.clamp(0.0, 1.0)))
        .collect();
    let mut heritage = Vec::new();
    for _ in 0..if rng.unit() < 0.3 { 2 } else { 1 } {
        if let Some(h) = pick_weighted(&mut rng, &ways.heritage) {
            heritage.push(h.name.clone());
        }
    }
    for h in &heritage {
        match cuisines.iter_mut().find(|(c, _)| c == h) {
            Some((_, v)) => *v = v.max(0.9),
            None => cuisines.push((h.clone(), 0.9)),
        }
    }
    let hot = heritage.iter().any(|h| ways.hot_cuisines.contains(h));
    let ideal = Flavor {
        sweet: n(&mut rng, if child { 0.6 } else { 0.42 }, 0.12),
        salty: n(&mut rng, 0.42, 0.1),
        sour: n(&mut rng, if child { 0.15 } else { 0.28 }, 0.1),
        bitter: n(&mut rng, if child { 0.05 } else { 0.18 }, 0.08),
        umami: n(&mut rng, 0.48, 0.12),
        spicy: n(
            &mut rng,
            match (child, hot) {
                (true, _) => 0.08,
                (false, true) => 0.55,
                (false, false) => 0.22,
            },
            0.15,
        ),
        rich: n(&mut rng, 0.5, 0.12),
    };
    let weight = Flavor::from_arr(std::array::from_fn(|_| 0.6 + rng.unit() as f32 * 0.8));
    let mut avoid = Vec::new();
    for d in &ways.diets {
        if avoid.is_empty() && rng.unit() < d.prevalence as f64 {
            avoid = d.avoid.clone();
        }
    }
    let allergies = ways
        .allergies
        .iter()
        .filter(|a| rng.unit() < a.weight as f64)
        .map(|a| a.name.clone())
        .collect();
    let palate = Palate {
        ideal,
        weight,
        learned: Vec::new(),
        cuisines,
        avoid,
        allergies,
        caution: n(&mut rng, if child { 0.3 } else { 0.55 }, 0.2),
        adventurous: n(&mut rng, if child { 0.25 } else { 0.45 }, 0.2),
    };

    let skill = match age {
        a if a < 6.0 => 0.02,
        a if a < 10.0 => 0.08,
        a if a < 14.0 => 0.18,
        a if a < 18.0 => n(&mut rng, 0.3, 0.1),
        a if a < 65.0 => n(&mut rng, 0.45, 0.18).max(0.05),
        _ => n(&mut rng, 0.55, 0.18).max(0.05),
    };
    let book = sim.res::<Cookbook>();
    let difficulty = book.difficulty.clone();
    let recipes = book.recipes.clone();
    let mut candidates: Vec<(f32, Ent)> = recipes
        .iter()
        .filter_map(|&r| {
            let rec = recipe(sim, r)?;
            let d = difficulty.get(&r).copied().unwrap_or(0.5);
            if d > skill + 0.3 {
                return None;
            }
            let fam = palate.familiarity(&rec.cuisine);
            let score = fam + rng.unit() as f32 * 0.6;
            Some((score, r))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let count = (2.0 + skill * 28.0) as usize;
    let known: Vec<Ent> = candidates
        .into_iter()
        .take(count)
        .map(|(_, r)| r)
        .collect();
    let made = known
        .iter()
        .map(|&r| (r, (skill * 20.0 * rng.unit() as f32) as u32 + 1))
        .collect();
    let cook = Cook {
        skill,
        techniques: Vec::new(),
        known,
        made,
    };
    let kitchen = space::place_of(sim, who)
        .and_then(|p| nearest_kitchen(sim, p))
        .unwrap_or(Ent::NONE);
    let v = who.view(&sim.world);
    v.set(palate);
    v.set(cook);
    v.set(Intake {
        at: sim.now(),
        kcal: 1600.0 + rng.unit() as f32 * 500.0,
        ..Default::default()
    });
    v.set(Meals::default());
    if !kitchen.is_none() {
        v.set(Regular { kitchen });
    }
}

/// Weight of learned liking in [`liking_of`].
pub const LEARNED_WEIGHT: f32 = 0.5;

/// Everything about how much `who` would like to eat `food` now, -1..1 (and far below for food they
/// never eat).
pub fn liking(sim: &Sim, who: Ent, food: Ent) -> f32 {
    let Some(p) = state::profile(sim, food) else {
        return 0.0;
    };
    let Some(palate) = get::<Palate>(sim, who) else {
        return 0.0;
    };
    liking_of(sim, who, &palate, food, &p)
}

pub fn liking_of(sim: &Sim, who: Ent, palate: &Palate, food: Ent, p: &Profile) -> f32 {
    if p.traits.iter().any(|t| palate.avoid.contains(t)) {
        return -3.0;
    }
    let mut l = palate.flavor_fit(&p.flavor) * 0.6;
    let made = state::made(sim, food);
    let key = made
        .as_ref()
        .map(|m| m.recipe)
        .filter(|r| !r.is_none())
        .or_else(|| state::kind_of(&sim.world, food))
        .unwrap_or(Ent::NONE);
    l += palate.learned(key) * LEARNED_WEIGHT;
    if let Some(c) = p.cuisines.first() {
        let fam = palate.familiarity(c);
        l += (fam - 0.4) * 0.3 * (1.0 - palate.adventurous) + (1.0 - fam) * 0.1 * palate.adventurous;
    }
    if let Some(m) = &made {
        l += (m.quality - 0.6) * 1.2;
    }
    if let (Some(f), Some(s)) = (state::food_of(&sim.world, food), state::state(sim, food)) {
        l += (state::freshness(&sim.world, &f, &s) - 1.0) * 1.5;
        if f.serve_hot && s.temp_c < 35.0 {
            l -= 0.12;
        }
        if f.staling > 0.0 && made.is_none() {
            l -= s.stale * 0.3;
        }
        if !f.raw_ok && made.is_none() {
            l -= 1.2;
        }
    }
    for src in sim.res::<LikingSources>().0.clone() {
        l += src(sim, who, food);
    }
    l.clamp(-1.5, 1.5)
}

/// Attributes an illness that began at `onset` to recent meals and learns an aversion to the likeliest
/// cause, as people do after food poisoning (most strongly to the least familiar food eaten 1 to 72
/// hours before). The body area calls this when it diagnoses a food-borne illness.
pub fn attribute_illness(sim: &mut Sim, who: Ent, onset: Time) {
    let Some(meals) = get::<Meals>(sim, who) else {
        return;
    };
    let Some(mut palate) = get::<Palate>(sim, who) else {
        return;
    };
    let suspect = meals
        .recent
        .iter()
        .filter(|m| m.at < onset && (onset - m.at).as_hours_f64() <= 72.0)
        .filter(|m| (onset - m.at).as_hours_f64() >= 0.5)
        .max_by(|a, b| {
            let score = |m: &Meal| m.novelty + 0.2 / (1.0 + (onset - m.at).as_hours_f64() as f32);
            score(a).total_cmp(&score(b))
        })
        .map(|m| m.what);
    if let Some(what) = suspect {
        palate.learn(what, -1.0, 0.8);
        who.view(&sim.world).set(palate);
    }
}
