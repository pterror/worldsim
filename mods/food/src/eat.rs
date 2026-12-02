//! Eating: portions, satiety, nutrition, taste, and what comes in with the food.
//!
//! `food:eat` takes a portion of a food object (the whole of it, a served portion, or as much as the
//! eater's hunger asks for). Its energy and satiety go to the needs mod's hunger; its nutrients go to
//! the eater's recent intake. The eater tastes it, which teaches them to like or dislike it. Whatever
//! pathogens, toxins and allergens it carried are reported in [`Ingested`]. Pathogens go to the body
//! area's infections (`disease::expose`), toxins and substances the food contains (`body:Contains`) to
//! its substances (`pharma::absorb`, `pharma::ingest`).

use crate::kitchen;
use crate::person::{self, Intake, MEALS_KEPT, Meal, Meals, Palate, get};
use crate::state::{self, Made};
use flecs_ecs::prelude::*;
use serde::Serialize;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::{CONSUME, USE};
use worldsim_base::{Refusal, life, matter, space};
use worldsim_body::disease::{self, Via};
use worldsim_engine::store::set_owned;
use worldsim_engine::{Duration, Ent, Sim, Time};
use worldsim_mind::{Emotion, Experience, Feel};

/// Grams eaten per minute.
pub const EATING_G_PER_MIN: f32 = 30.0;

/// The most anyone eats at one sitting, g.
pub const MEAL_MAX_G: f32 = 700.0;
/// The most of an ingredient eaten on its own at one sitting, g.
pub const SNACK_MAX_G: f32 = 250.0;
/// The most pieces of an ingredient (apples, slices) eaten on their own at one sitting.
pub const SNACK_MAX_PIECES: f32 = 3.0;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Dose {
    pub microbe: Ent,
    /// Colony-forming units swallowed.
    pub cfu: f64,
    /// Preformed toxin swallowed, µg.
    pub toxin_ug: f32,
}

/// What harmful came into a body with a meal, for anyone who notices or remembers it.
#[derive(Serialize, Clone, Debug)]
pub struct Ingested {
    pub who: Ent,
    pub food: Ent,
    pub kind: Option<Ent>,
    pub grams: f32,
    pub doses: Vec<Dose>,
    /// Traits the eater is allergic or intolerant to that the food contains.
    pub allergens: Vec<String>,
    pub at: Time,
}

/// A meal eaten.
#[derive(Serialize, Clone, Debug)]
pub struct Ate {
    pub who: Ent,
    pub food: Ent,
    /// The recipe, or the food kind.
    pub what: Ent,
    pub cook: Option<Ent>,
    pub grams: f32,
    pub kcal: f32,
    /// How much they liked it, -1..1.
    pub liking: f32,
    pub at: Time,
}

/// Grams of a food that sates as much as `sating_100` kcal per 100 g (its kcal times its satiety) that
/// `who`'s hunger asks for now, before any limit on a sitting.
pub fn appetite_g(sim: &Sim, who: Ent, sating_100: f32) -> f32 {
    let want_kcal = worldsim_needs::kcal_to_sate(sim, who)
        .map(|k| (k as f32 * 0.9).clamp(120.0, 1100.0))
        .unwrap_or(500.0);
    want_kcal / sating_100.max(5.0) * 100.0
}

/// What a food with profile `p` sates per 100 g, as kcal of an average food.
pub fn sating_100(p: &state::Profile) -> f32 {
    p.nutrition.kcal * p.satiety
}

/// Grams `who` would eat of `food` now: a served portion whole, else what their hunger asks for.
pub fn portion(sim: &Sim, who: Ent, food: Ent) -> f32 {
    let have = state::mass_g(&sim.world, food);
    if let Some(m) = state::made(sim, food)
        && m.for_whom == [who]
    {
        return have;
    }
    let sating = state::profile(sim, food)
        .map(|p| sating_100(&p))
        .unwrap_or(150.0);
    let g = appetite_g(sim, who, sating);
    // Food not made into a dish is eaten as a snack: a piece or two, a modest helping.
    let g = match state::food_of(&sim.world, food) {
        Some(f) if state::made(sim, food).is_none() && f.piece_g > 0.0 => {
            (g / f.piece_g).ceil().clamp(1.0, SNACK_MAX_PIECES) * f.piece_g
        }
        Some(_) if state::made(sim, food).is_none() => g.min(SNACK_MAX_G),
        _ => g,
    };
    g.min(MEAL_MAX_G).min(have).max(have.min(5.0))
}

fn requested(sim: &Sim, who: Ent, req: &ActionRequest) -> f32 {
    let food = req.targets[0];
    let have = state::mass_g(&sim.world, food);
    req.params
        .get("grams")
        .and_then(|g| g.as_f64())
        .map(|g| (g as f32).min(have))
        .unwrap_or_else(|| portion(sim, who, food))
}

fn validate(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let [food] = req.targets.as_slice() else {
        return Err(Refusal::new("base:bad_request", "expects [food]"));
    };
    if !state::is_food(sim, *food) {
        return Err(Refusal::new(
            "food:not_food",
            life::display_name(sim, *food),
        ));
    }
    if food.view(&sim.world).has(crate::cook::Batch::id()) {
        return Err(Refusal::new("food:not_food", "a dish in progress"));
    }
    if !kitchen::reachable(sim, actor, *food) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, *food),
        ));
    }
    if let Some(eater) = eater_besides(sim, actor, *food) {
        return Err(Refusal::new(
            "food:being_eaten",
            life::display_name(sim, eater),
        ));
    }
    if let Some(g) = req.params.get("grams")
        && !g.as_f64().is_some_and(|g| g > 0.0)
    {
        return Err(Refusal::new("base:bad_request", "grams must be positive"));
    }
    Ok(())
}

/// Someone other than `actor` eating `food` now. Whoever eats something can reach it, so they are where it is.
pub(crate) fn eater_besides(sim: &Sim, actor: Ent, food: Ent) -> Option<Ent> {
    let place = space::place_of(sim, food)?;
    space::contents(sim, place).into_iter().find(|p| {
        *p != actor
            && life::is_person(sim, *p)
            && agency::doing(sim, *p).is_some_and(|d| {
                d.request.kind() == "food:eat" && d.request.targets.first() == Some(&food)
            })
    })
}

fn eat(sim: &mut Sim, who: Ent, req: &ActionRequest) {
    let food = req.targets[0];
    let grams = requested(sim, who, req);
    let Some(profile) = state::profile(sim, food) else {
        return;
    };
    let s = state::state(sim, food);
    let kind = state::kind_of(&sim.world, food);
    let made = state::made(sim, food);
    let palate = get::<Palate>(sim, who);
    let liking = palate
        .as_ref()
        .map(|p| person::liking_of(sim, who, p, food, &profile))
        .unwrap_or(0.0);
    let what = made
        .as_ref()
        .map(|m| m.recipe)
        .filter(|r| !r.is_none())
        .or(kind)
        .unwrap_or(Ent::NONE);
    let now = sim.now();

    let have_mg = matter::mass_mg(sim, food);
    let eat_mg = ((grams * 1000.0).round() as i64).clamp(0, have_mg);
    let g = eat_mg as f32 / 1000.0;
    let share = if have_mg > 0 {
        eat_mg as f64 / have_mg as f64
    } else {
        1.0
    };
    let on_food = take_contamination(sim, food, share);
    if eat_mg >= have_mg - 200 {
        sim.delete(food);
    } else {
        state::set_mass(sim, food, have_mg - eat_mg);
        state::rebase(&sim.world, food, now);
        if let Some(mut m) = made.clone()
            && m.servings > 0.0
        {
            m.servings *= (have_mg - eat_mg) as f32 / have_mg as f32;
            set_owned(food.view(&sim.world), m);
        }
    }

    let n = profile.nutrition.scaled(g / 100.0);
    worldsim_needs::satiate(sim, who, (n.kcal * profile.satiety) as f64);
    let solids = (n.protein + n.fat + n.carb + n.fiber).min(g);
    worldsim_body::basics::ingest(sim, who, n.kcal as f64, (g - solids).max(0.0) as f64);
    worldsim_body::pharma::ingest(sim, who, food, g as f64);
    for (p, units) in on_food {
        disease::expose(sim, who, p, units, Via::FecalOral);
    }
    let mut intake = get::<Intake>(sim, who).unwrap_or_default().decayed(now);
    intake.kcal += n.kcal;
    intake.protein += n.protein;
    intake.fat += n.fat;
    intake.carb += n.carb;
    intake.fiber += n.fiber;
    intake.sugar += n.sugar;
    intake.sodium_mg += n.sodium_mg;
    intake.last_meal = now;
    who.view(&sim.world).set(intake);

    let mut novelty = 1.0;
    if let Some(mut p) = palate {
        novelty = if p.learned.iter().any(|(k, _)| *k == what) {
            0.2
        } else {
            1.0
        };
        // Experience teaches from how it tasted, not from how much it was already liked.
        let experienced = liking - p.learned(what) * person::LEARNED_WEIGHT;
        p.learn(what, experienced.clamp(-1.0, 1.0), 0.15);
        if let Some(c) = profile.cuisines.first() {
            p.familiarize(c, 0.02);
        }
        let allergens: Vec<String> = profile
            .traits
            .iter()
            .filter(|t| p.allergies.contains(t))
            .cloned()
            .collect();
        who.view(&sim.world).set(p);
        let doses: Vec<Dose> = s
            .as_ref()
            .map(|s| {
                s.loads
                    .iter()
                    .map(|l| Dose {
                        microbe: l.microbe,
                        cfu: 10f64.powf(l.log as f64) * g as f64,
                        toxin_ug: l.toxin_ug_g * g,
                    })
                    .filter(|d| d.cfu >= 1.0 || d.toxin_ug > 0.0)
                    .collect()
            })
            .unwrap_or_default();
        for d in &doses {
            let Some(m) = state::microbe(&sim.world, d.microbe) else {
                continue;
            };
            if !m.illness.is_none() && d.cfu > 0.0 {
                disease::expose(
                    sim,
                    who,
                    m.illness,
                    d.cfu * std::f64::consts::LN_2 / m.id50.max(1.0),
                    Via::FecalOral,
                );
            }
            if let Some(tx) = m.toxin
                && !tx.substance.is_none()
                && d.toxin_ug > 0.0
            {
                worldsim_body::pharma::absorb(sim, who, tx.substance, d.toxin_ug as f64 / 1000.0);
            }
        }
        if !doses.is_empty() || !allergens.is_empty() {
            sim.emit(Ingested {
                who,
                food,
                kind,
                grams: g,
                doses,
                allergens,
                at: now,
            });
        }
    }
    let mut meals = get::<Meals>(sim, who).unwrap_or_default();
    meals.recent.push_back(Meal {
        at: now,
        what,
        grams: g,
        novelty,
    });
    while meals.recent.len() > MEALS_KEPT {
        meals.recent.pop_front();
    }
    who.view(&sim.world).set(meals);
    sim.emit(Ate {
        who,
        food,
        what,
        cook: made.map(|m| m.cook).filter(|c| !c.is_none()),
        grams: g,
        kcal: n.kcal,
        liking,
        at: now,
    });
}

/// Pathogens the body area has put on a food object by handling (units), the eaten share of them taken
/// off it.
pub(crate) fn take_contamination(sim: &Sim, food: Ent, share: f64) -> Vec<(Ent, f64)> {
    if !sim.is_alive(food) {
        return Vec::new();
    }
    let v = food.view(&sim.world);
    let Some(mut c) = v.try_cloned::<&disease::Contamination>() else {
        return Vec::new();
    };
    let eaten = c
        .list
        .iter()
        .map(|u| (u.pathogen, u.amount * share))
        .collect();
    for u in c.list.iter_mut() {
        u.amount *= 1.0 - share;
    }
    c.list.retain(|u| u.amount > 1e-4);
    set_owned(v, c);
    eaten
}

/// `food:serve` splits a dish into equal portions, one for each person in targets after it.
fn validate_serve(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let Some((&dish, people)) = req.targets.split_first() else {
        return Err(Refusal::new(
            "base:bad_request",
            "expects [dish, person, ...]",
        ));
    };
    if !state::is_food(sim, dish) {
        return Err(Refusal::new("food:not_food", life::display_name(sim, dish)));
    }
    if !kitchen::reachable(sim, actor, dish) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, dish),
        ));
    }
    if people.is_empty() || people.iter().any(|p| !life::is_person(sim, *p)) {
        return Err(Refusal::new("base:bad_request", "serve to people"));
    }
    Ok(())
}

fn serve(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let (dish, people) = (req.targets[0], &req.targets[1..]);
    if !sim.is_alive(dish) {
        return;
    }
    let Some(place) = worldsim_base::space::place_of(sim, actor) else {
        return;
    };
    let total = matter::mass_mg(sim, dish);
    let each = total / people.len() as i64;
    let kind = state::kind_of(&sim.world, dish).unwrap_or(dish);
    let made = state::made(sim, dish).unwrap_or_default();
    let s = state::state(sim, dish).unwrap_or_default();
    let mut left = total;
    for (i, &p) in people.iter().enumerate() {
        let mg = if i + 1 == people.len() { left } else { each };
        left -= mg;
        let portion = if i + 1 == people.len() {
            dish
        } else {
            let e = matter::spawn_item(sim, kind, place);
            if let Some(n) = dish
                .view(&sim.world)
                .try_cloned::<&worldsim_base::life::Name>()
            {
                set_owned(e.view(&sim.world), n);
            }
            if let Some(o) = dish.view(&sim.world).try_cloned::<&matter::Origin>() {
                set_owned(e.view(&sim.world), o);
            }
            e.view(&sim.world).set(s.clone());
            e
        };
        if portion == dish {
            worldsim_base::space::put_in(sim, dish, place);
        }
        state::set_mass(sim, portion, mg);
        set_owned(
            portion.view(&sim.world),
            Made {
                servings: 1.0,
                for_whom: vec![p],
                ..made.clone()
            },
        );
        state::rebase(&sim.world, portion, sim.now());
        sim.emit(Served {
            by: actor,
            to: p,
            portion,
        });
        if p != actor {
            agency::wake(sim, p);
        }
    }
}

/// A portion served to someone.
#[derive(Serialize, Clone, Debug)]
pub struct Served {
    pub by: Ent,
    pub to: Ent,
    pub portion: Ent,
}

/// Food thrown away.
#[derive(Serialize, Clone, Debug)]
pub struct Discarded {
    pub who: Ent,
    pub kind: Option<Ent>,
    pub grams: f32,
    pub spoiled: bool,
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.observable::<Ingested>("food:Ingested")?;
    sim.observable::<Ate>("food:Ate")?;
    sim.observable::<Served>("food:Served")?;
    sim.observable::<Discarded>("food:Discarded")?;
    agency::define(
        sim,
        ActionDef::new("food:eat")
            .of(CONSUME)
            .by(&["food:Food"])
            .form(crate::forms::eat())
            .validate(validate)
            .duration(|sim, actor, req, _| {
                if req.targets.is_empty() || !sim.is_alive(req.targets[0]) {
                    return Duration::mins(1);
                }
                let g = requested(sim, actor, req);
                Duration::from_secs_f64((g / EATING_G_PER_MIN).clamp(1.0, 45.0) as f64 * 60.0)
            })
            .effect(|sim, actor, req, _| {
                eat(sim, actor, req);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("food:serve")
            .of(USE)
            .by(&["food:Food"])
            .when(|sim, _, dish| state::made(sim, dish).is_some())
            .form(crate::forms::serve())
            .validate(validate_serve)
            .duration(|_, _, req, _| Duration::secs(20 + 25 * req.targets.len() as u64))
            .effect(|sim, actor, req, _| {
                serve(sim, actor, req);
                Step::Done
            }),
    )?;
    // Food put in a bin is thrown away.
    sim.subscribe::<agency::ActionCompleted>(|sim, s| {
        if s.request.kind() != "base:put" {
            return;
        }
        let (Some(&food), Some(&into)) = (s.request.targets.first(), s.request.targets.get(1))
        else {
            return;
        };
        let bin = sim
            .names
            .id(BIN)
            .is_some_and(|id| sim.is_alive(into) && into.view(&sim.world).has(Entity::new(id)));
        if !bin || !sim.is_alive(food) || !state::is_food(sim, food) {
            return;
        }
        let grams = state::mass_g(&sim.world, food);
        let spoiled = state::looks_spoiled(sim, food);
        let kind = state::kind_of(&sim.world, food);
        sim.delete(food);
        sim.emit(Discarded {
            who: s.actor,
            kind,
            grams,
            spoiled,
        });
    });
    Ok(())
}

/// What rubbish goes into: base's vocabulary.
pub(crate) const BIN: &str = "base:Bin";

/// Whether `who` would refuse `food` outright: diet, belief, allergy, or visibly off.
pub fn refuses(sim: &Sim, who: Ent, food: Ent) -> bool {
    if let Some(p) = get::<Palate>(sim, who) {
        let traits = state::profile(sim, food)
            .map(|p| p.traits)
            .unwrap_or_default();
        if traits
            .iter()
            .any(|t| p.avoid.contains(t) || p.allergies.contains(t))
        {
            return true;
        }
    }
    state::looks_spoiled(sim, food)
}

/// A meal is an experience: how much the eater liked it (joy or disgust) conditions how they feel about
/// the dish and whoever cooked it, and it smells of food.
pub(crate) fn remember(sim: &mut Sim, a: &Ate) {
    let l = a.liking.clamp(-1.0, 1.0);
    let feel = if l >= 0.0 {
        Feel::new(Emotion::Joy, 0.5 * l)
    } else {
        Feel::new(Emotion::Disgust, -0.5 * l)
    };
    let mut e = Experience::new("food:eat")
        .about(a.what)
        .cue("mind:smell/food")
        .feel(feel);
    if let Some(c) = a.cook.filter(|c| *c != a.who) {
        e = e.about(c);
    }
    worldsim_mind::experience(sim, a.who, &e);
}
