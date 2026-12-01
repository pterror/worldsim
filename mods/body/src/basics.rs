//! The bodily basics: bladder, bowel, cleanliness, sweat and hair.
//!
//! Bladder and bowel fill as lazy [`Level`]s; an alarm is scheduled at the next threshold (urge, then
//! accident) and wakes the person. Dirt and sweat are levels whose rates follow what the person is doing.
//! Hair grows linearly from its last cut and needs no events at all.

use crate::{Condition, Soiled, getter, items_near, nearest_with, reachable};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{
    self, ActionCompleted, ActionDef, ActionFailed, ActionInterrupted, ActionRequest,
    ActionStarted, Step,
};
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::quantity::Level;
use worldsim_base::{Refusal, calendar, decide, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// A toilet.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Toilet;

/// Somewhere to wash: a sink washes hands, a shower or bath washes the body.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Washer {
    pub body: bool,
}

/// A tool that cuts or removes hair down to `min_mm` (razor 0, clippers 3, scissors 10).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Grooming {
    pub min_mm: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Hair {
    /// `scalp`, `face`, `armpits`, `legs`, `pubic`, `chest`.
    pub region: String,
    /// Length right after the last cut, in mm.
    pub cut_mm: f32,
    #[serde(with = "calendar::serde_time")]
    pub cut_at: Time,
    pub mm_per_day: f32,
    /// Terminal length: hair of this region stops getting longer.
    pub max_mm: f32,
    /// Growth starts at this age (puberty for body and facial hair).
    pub from_age: f32,
}

/// Bladder in ml, bowel in g; dirt and sweat from 0 (clean, dry) to 1.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Basics {
    pub bladder_ml: Level,
    pub bowel_g: Level,
    pub dirt: Level,
    pub sweat: Level,
    pub hair: Vec<Hair>,
    /// Hands not washed since using the toilet, sex or tending a wound.
    pub hands_dirty: bool,
    /// How much this person cares about washing: 0 to 1. Personality, invented when they appear.
    pub fastidious: f32,
    /// Energy of the meal being eaten, until it is swallowed.
    #[serde(default)]
    pub meal_kcal: f64,
    #[serde(default)]
    pub alarm: EventId,
}

getter!(pub fn basics -> Basics);

pub const BLADDER_CAPACITY_ML: f64 = 600.0;
pub const BOWEL_CAPACITY_G: f64 = 450.0;
const URINE_ML_PER_HOUR: f64 = 60.0;
const URINE_ASLEEP_FACTOR: f64 = 0.55;
const STOOL_G_PER_HOUR: f64 = 2.0;
/// Stool mass per kcal eaten (about 130 g/day on 2000 kcal, beyond the baseline).
const STOOL_G_PER_KCAL: f64 = 0.045;
const DIRT_PER_HOUR: f64 = 0.1 / 24.0;
const URGE: f64 = 0.45;
const STRONG: f64 = 0.75;
/// Fullness (of capacity) at which an urge is felt anew; the last is an accident.
const URGE_STEPS: [f64; 7] = [URGE, 0.55, 0.65, STRONG, 0.85, 0.95, 1.0];

/// Bladder capacity, reduced by late pregnancy pressing on it.
pub fn bladder_capacity(sim: &Sim, who: Ent) -> f64 {
    let age = crate::age(sim, who).unwrap_or(30.0);
    let child = (age / 12.0).clamp(0.25, 1.0);
    BLADDER_CAPACITY_ML * child * crate::repro::bladder_factor(sim, who)
}

fn bowel_capacity(sim: &Sim, who: Ent, c: &Condition) -> f64 {
    let age = crate::age(sim, who).unwrap_or(30.0);
    BOWEL_CAPACITY_G * (age / 12.0).clamp(0.3, 1.0) * (1.0 - 0.7 * c.symptom("diarrhea") as f64)
}

/// Bladder fullness as a fraction of capacity.
pub fn bladder(sim: &Sim, who: Ent) -> f64 {
    basics(sim, who)
        .map(|b| b.bladder_ml.at(sim.now()) / bladder_capacity(sim, who))
        .unwrap_or(0.0)
}

pub fn bowel(sim: &Sim, who: Ent) -> f64 {
    let c = crate::condition(sim, who).unwrap_or_default();
    basics(sim, who)
        .map(|b| b.bowel_g.at(sim.now()) / bowel_capacity(sim, who, &c))
        .unwrap_or(0.0)
}

/// Hair length of a region now, in mm (0 if the person has no hair there).
pub fn hair_length(sim: &Sim, who: Ent, region: &str) -> f32 {
    let Some(b) = basics(sim, who) else {
        return 0.0;
    };
    let born = life::born(sim, who).unwrap_or(Time(0));
    b.hair
        .iter()
        .find(|h| h.region == region)
        .map(|h| length(h, born, sim.now()))
        .unwrap_or(0.0)
}

fn length(h: &Hair, born: Time, now: Time) -> f32 {
    let onset = born + crate::from_days(h.from_age as f64 * 365.2425);
    let from = h.cut_at.max(onset);
    let grown = if now > from {
        crate::days(now - from) as f32 * h.mm_per_day
    } else {
        0.0
    };
    (h.cut_mm + grown).min(h.max_mm.max(h.cut_mm))
}

fn exertion(sim: &Sim, who: Ent) -> f64 {
    match agency::doing(sim, who).map(|d| d.request.action) {
        Some(a) if a == "base:go" => 1.0,
        Some(a) if a == "body:sex" || a == "body:engage" => 0.8,
        Some(a) if a == "needs:sleep" => 0.05,
        Some(a) if a == "body:labor" => 1.0,
        _ => 0.2,
    }
}

/// Re-bases every level at the current rates and schedules the next alarm.
pub(crate) fn update(sim: &mut Sim, who: Ent) {
    let Some(mut b) = basics(sim, who) else {
        return;
    };
    let now = sim.now();
    let c = crate::condition(sim, who).unwrap_or_default();
    let asleep = agency::doing(sim, who).is_some_and(|d| d.request.action == "needs:sleep");
    let age = crate::age(sim, who).unwrap_or(30.0);
    let size = (age / 14.0).clamp(0.3, 1.0);
    let urine = URINE_ML_PER_HOUR
        * size
        * if asleep { URINE_ASLEEP_FACTOR } else { 1.0 }
        * crate::disease::urine_factor(sim, who);
    let cap = bladder_capacity(sim, who);
    b.bladder_ml.max = cap * 1.05;
    b.bladder_ml.set_rate(now, urine);
    let diarrhea = c.symptom("diarrhea") as f64;
    b.bowel_g.max = BOWEL_CAPACITY_G * 1.05;
    b.bowel_g
        .set_rate(now, STOOL_G_PER_HOUR * size * (1.0 + 10.0 * diarrhea));
    let fever = ((c.temperature_c - 37.2).max(0.0) / 2.0).min(1.0) as f64;
    let e = exertion(sim, who);
    b.sweat.set_rate(now, e * 0.6 + fever * 0.5 - 0.25);
    b.dirt
        .set_rate(now, DIRT_PER_HOUR * (1.0 + 2.0 * b.sweat.at(now) + e));
    sim.cancel(b.alarm);
    let bowel_cap = bowel_capacity(sim, who, &c);
    // The urge gets a say again at every step it grows, so that it wins over what someone is doing well
    // before an accident.
    let next = URGE_STEPS
        .iter()
        .flat_map(|k| {
            [
                crossing(&b.bladder_ml, cap * k, now),
                crossing(&b.bowel_g, bowel_cap * k, now),
            ]
        })
        .flatten()
        .min();
    b.alarm = match next {
        Some(t) => {
            let kind = sim.res::<Kinds>().alarm;
            sim.schedule(t, kind, who.0, 0)
        }
        None => EventId::default(),
    };
    who.view(&sim.world).set(b);
}

fn crossing(l: &Level, threshold: f64, now: Time) -> Option<Time> {
    // A minute past the crossing, so that the level is past it when the alarm runs.
    (l.at(now) < threshold)
        .then(|| l.rises_to(threshold, now))
        .flatten()
        .map(|t| t + Duration::secs(60))
}

fn alarm(sim: &mut Sim, who: Ent) {
    if crate::is_dead(sim, who) {
        return;
    }
    let c = crate::condition(sim, who).unwrap_or_default();
    if bladder(sim, who) >= 1.0 {
        accident(sim, who, "urine");
    }
    if basics(sim, who).is_some_and(|b| b.bowel_g.at(sim.now()) >= bowel_capacity(sim, who, &c)) {
        accident(sim, who, "feces");
    }
    update(sim, who);
    crate::refresh(sim, who);
    // A strong urge wakes a sleeper; a first one waits for the morning.
    let c = crate::condition(sim, who).unwrap_or_default();
    let urgent = bladder(sim, who) >= STRONG
        || basics(sim, who)
            .is_some_and(|b| b.bowel_g.at(sim.now()) >= STRONG * bowel_capacity(sim, who, &c));
    if urgent {
        agency::rouse(sim, who)
    } else {
        agency::wake(sim, who)
    }
}

/// Losing control of bladder or bowel.
fn accident(sim: &mut Sim, who: Ent, what: &str) {
    let Some(mut b) = basics(sim, who) else {
        return;
    };
    let now = sim.now();
    let amount = if what == "urine" {
        let v = b.bladder_ml.at(now);
        b.bladder_ml.add(now, -v);
        v
    } else {
        let v = b.bowel_g.at(now);
        b.bowel_g.add(now, -v);
        crate::disease::relieved(sim, who, false);
        v
    };
    b.dirt.add(now, 0.35);
    who.view(&sim.world).set(b);
    sim.emit(Soiled {
        who,
        what: what.to_string(),
        amount_ml: amount as f32,
        part: Some("pelvis".into()),
    });
}

/// Adds to cleanliness or sweat from elsewhere (sex, vomiting, a wound).
pub fn soil(sim: &mut Sim, who: Ent, dirt: f64, sweat: f64) {
    let Some(mut b) = basics(sim, who) else {
        return;
    };
    let now = sim.now();
    b.dirt.add(now, dirt);
    b.sweat.add(now, sweat);
    who.view(&sim.world).set(b);
}

pub(crate) fn mark_hands(sim: &mut Sim, who: Ent) {
    if let Some(mut b) = basics(sim, who) {
        b.hands_dirty = true;
        who.view(&sim.world).set(b);
    }
}

/// Food eaten: stool to come.
pub fn ingest(sim: &mut Sim, who: Ent, kcal: f64, water_ml: f64) {
    let Some(mut b) = basics(sim, who) else {
        return;
    };
    let now = sim.now();
    b.bowel_g.add(now, kcal * STOOL_G_PER_KCAL);
    // About half of what is drunk leaves as urine over the next hours; the rest is the baseline rate's.
    b.bladder_ml.add(now, water_ml * 0.5);
    who.view(&sim.world).set(b);
    update(sim, who);
}

/// Adds to how a person smells (0 to 1) from something other than their skin: what they wear. Installed
/// by the mods that own it; the body combines them with skin and sweat.
pub type OdorSource = std::rc::Rc<dyn Fn(&Sim, Ent) -> f32>;

#[derive(Default)]
pub struct OdorSources(Vec<OdorSource>);

pub fn add_odor_source(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> f32 + 'static) {
    sim.res_mut::<OdorSources>().0.push(std::rc::Rc::new(f));
}

pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let Some(b) = basics(sim, who) else { return };
    let now = sim.now();
    let (dirt, sweat) = (b.dirt.at(now), b.sweat.at(now));
    let skin = (dirt * 0.8 + sweat * 0.35).min(1.0) as f32;
    let fresh = sim
        .try_res::<OdorSources>()
        .map(|s| {
            s.0.iter()
                .map(|f| 1.0 - f(sim, who).clamp(0.0, 1.0))
                .product::<f32>()
        })
        .unwrap_or(1.0);
    c.odor = 1.0 - (1.0 - skin) * fresh;
    let bl = b.bladder_ml.at(now) / bladder_capacity(sim, who);
    if bl > STRONG {
        c.raise("urge_to_urinate", ((bl - URGE) / (1.0 - URGE)) as f32);
    }
}

fn setup_hair(rng: &mut worldsim_base::rng::Rng, uterine: bool, now: Time) -> Vec<Hair> {
    let mut v = Vec::new();
    let mut add = |region: &str, cut: f64, rate: f32, max: f32, from_age: f32| {
        v.push(Hair {
            region: region.into(),
            cut_mm: cut.max(0.0) as f32,
            cut_at: now,
            mm_per_day: rate,
            max_mm: max,
            from_age,
        })
    };
    let scalp = if uterine {
        250.0 + 150.0 * rng.normal()
    } else {
        35.0 + 25.0 * rng.normal()
    };
    add(
        "scalp",
        scalp.max(5.0),
        0.35,
        if uterine { 900.0 } else { 700.0 },
        0.0,
    );
    let shaved = |rng: &mut worldsim_base::rng::Rng, p: f64, grown: f64| {
        if rng.unit() < p {
            rng.unit() * 2.0
        } else {
            grown
        }
    };
    let pubic = shaved(rng, if uterine { 0.5 } else { 0.25 }, 30.0);
    add("pubic", pubic, 0.3, 45.0, 12.0);
    let armpits = shaved(rng, if uterine { 0.9 } else { 0.1 }, 30.0);
    add("armpits", armpits, 0.3, 45.0, 12.5);
    let legs = shaved(rng, if uterine { 0.75 } else { 0.0 }, 15.0);
    add("legs", legs, 0.2, if uterine { 12.0 } else { 22.0 }, 12.0);
    if !uterine {
        let beard = 8.0 + rng.unit() * 40.0;
        let face = shaved(rng, 0.7, beard);
        add("face", face, 0.4, 300.0, 15.0);
        add("chest", 15.0, 0.2, 30.0, 16.0);
    }
    v
}

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if basics(sim, who).is_some() {
        update(sim, who);
        return;
    }
    let now = sim.now();
    let uterine = crate::role(sim, who) != Some(crate::Reproductive::Seminal);
    let mut keyed = crate::person_rng(sim, who, 2);
    let rng = &mut keyed;
    let bl = rng.unit() * 0.4 * BLADDER_CAPACITY_ML;
    let bw = rng.unit() * 0.35 * BOWEL_CAPACITY_G;
    let dirt = rng.unit() * 0.25;
    let fastidious = (0.6 + 0.2 * rng.normal()).clamp(0.05, 1.0) as f32;
    let hair = setup_hair(rng, uterine, now);
    let b = Basics {
        bladder_ml: Level::new(bl, URINE_ML_PER_HOUR, now, 0.0, BLADDER_CAPACITY_ML * 1.05),
        bowel_g: Level::new(bw, STOOL_G_PER_HOUR, now, 0.0, BOWEL_CAPACITY_G * 1.05),
        dirt: Level::new(dirt, DIRT_PER_HOUR, now, 0.0, 1.0),
        sweat: Level::new(0.0, -0.25, now, 0.0, 1.0),
        hair,
        hands_dirty: false,
        fastidious,
        meal_kcal: 0.0,
        alarm: EventId::default(),
    };
    who.view(&sim.world).set(b);
    update(sim, who);
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(b) = basics(sim, who) {
        sim.cancel(b.alarm);
    }
}

struct Kinds {
    alarm: EventKind,
}

fn has<T: ComponentId>(sim: &Sim, e: Ent) -> bool {
    e.view(&sim.world).has(T::id())
}

fn toilet_ok(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    match req.targets.as_slice() {
        [] => Ok(()),
        [t] if has::<Toilet>(sim, *t) && reachable(sim, actor, *t) => Ok(()),
        [t] => Err(Refusal::new("body:no_toilet", life::display_name(sim, *t))),
        _ => Err(Refusal::new(
            "base:bad_request",
            "expects [toilet] or nothing",
        )),
    }
}

fn relieve(sim: &mut Sim, who: Ent, bladder: bool, toilet: bool) {
    let Some(mut b) = basics(sim, who) else {
        return;
    };
    let now = sim.now();
    if bladder {
        let v = b.bladder_ml.at(now);
        b.bladder_ml.add(now, -v);
    } else {
        let v = b.bowel_g.at(now);
        b.bowel_g.add(now, -v);
    }
    b.hands_dirty = true;
    who.view(&sim.world).set(b);
    if !bladder {
        crate::disease::relieved(sim, who, toilet);
    }
    update(sim, who);
    crate::refresh(sim, who);
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.tag::<Toilet>("body:Toilet")?;
    sim.component::<Washer>("body:Washer")?;
    sim.component::<Grooming>("body:Grooming")?;
    sim.component::<Basics>("body:Basics")?;
    sim.insert_res(OdorSources::default());
    for c in [
        sim.world.component::<Washer>().id(),
        sim.world.component::<Grooming>().id(),
    ] {
        sim.world
            .entity_from_id(c)
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    }
    sim.world
        .component::<Toilet>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    let alarm_kind = sim.on_event("body:basics", |sim, ev| {
        let who = Ent(ev.subject);
        if basics(sim, who).is_some_and(|b| b.alarm == ev.id) {
            alarm(sim, who);
        }
    })?;
    sim.insert_res(Kinds { alarm: alarm_kind });

    // Activity changes how fast people sweat and get dirty, and sleep slows the kidneys.
    sim.subscribe::<ActionStarted>(|sim, s| {
        // The food is deleted when eating completes, so what it holds is read now.
        if s.request.action == "needs:eat"
            && let Some(&food) = s.request.targets.first()
            && let Some(mut b) = basics(sim, s.actor)
        {
            b.meal_kcal = food
                .view(&sim.world)
                .try_cloned::<&worldsim_needs::Food>()
                .map(|f| f.kcal as f64)
                .unwrap_or(0.0);
            s.actor.view(&sim.world).set(b);
        }
        update(sim, s.actor)
    });
    sim.subscribe::<ActionCompleted>(|sim, s| {
        if s.request.action == "needs:eat"
            && let Some(mut b) = basics(sim, s.actor)
        {
            let kcal = std::mem::take(&mut b.meal_kcal);
            s.actor.view(&sim.world).set(b);
            ingest(sim, s.actor, kcal, 150.0);
        }
        update(sim, s.actor)
    });
    sim.subscribe::<ActionInterrupted>(|sim, s| update(sim, s.actor));
    sim.subscribe::<ActionFailed>(|sim, s| update(sim, s.actor));

    agency::define(
        sim,
        ActionDef::new("body:urinate")
            .form(Form::new().slot(Slot::new("toilet", &["body:Toilet"]).optional()))
            .validate(toilet_ok)
            .duration(|sim, actor, _, _| {
                let ml = basics(sim, actor)
                    .map(|b| b.bladder_ml.at(sim.now()))
                    .unwrap_or(200.0);
                Duration::from_secs_f64(30.0 + ml / 20.0)
            })
            .effect(|sim, actor, req, _| {
                relieve(sim, actor, true, !req.targets.is_empty());
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:defecate")
            .form(Form::new().slot(Slot::new("toilet", &["body:Toilet"]).optional()))
            .validate(toilet_ok)
            .duration(|_, _, _, _| Duration::mins(6))
            .effect(|sim, actor, req, _| {
                relieve(sim, actor, false, !req.targets.is_empty());
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:wash")
            .form(Form::new().target("at", &["body:Washer"]).param(
                "what",
                ParamKind::Choice {
                    options: vec!["hands".into(), "body".into()],
                },
                true,
            ))
            .validate(|sim, actor, req| {
                let [w] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [washer]"));
                };
                let washer = w.view(&sim.world).try_cloned::<&Washer>();
                let body = req.params.get("what").and_then(|v| v.as_str()) == Some("body");
                match washer {
                    Some(x) if reachable(sim, actor, *w) && (x.body || !body) => Ok(()),
                    _ => Err(Refusal::new(
                        "body:cannot_wash_here",
                        life::display_name(sim, *w),
                    )),
                }
            })
            .duration(|_, _, req, _| {
                if req.params.get("what").and_then(|v| v.as_str()) == Some("body") {
                    Duration::mins(12)
                } else {
                    Duration::secs(45)
                }
            })
            .effect(|sim, actor, req, _| {
                let body = req.params.get("what").and_then(|v| v.as_str()) == Some("body");
                if let Some(mut b) = basics(sim, actor) {
                    let now = sim.now();
                    if body {
                        let d = b.dirt.at(now);
                        b.dirt.add(now, -(d - 0.02).max(0.0));
                        let s = b.sweat.at(now);
                        b.sweat.add(now, -s);
                        crate::injury::rinse(sim, actor);
                    } else {
                        let d = b.dirt.at(now);
                        b.dirt.add(now, -(d * 0.05));
                    }
                    b.hands_dirty = false;
                    actor.view(&sim.world).set(b);
                }
                crate::disease::wash_hands(sim, actor);
                update(sim, actor);
                crate::refresh(sim, actor);
                Step::Done
            }),
    )?;
    // Grooming oneself or someone else: targets [tool] or [tool, person].
    agency::define(
        sim,
        ActionDef::new("body:groom")
            .form(
                Form::new()
                    .target("tool", &["body:Grooming"])
                    .slot(Slot::new("whom", &["base:Person"]).optional())
                    .param(
                        "region",
                        ParamKind::Choice {
                            options: ["scalp", "face", "armpits", "legs", "pubic", "chest"]
                                .map(String::from)
                                .to_vec(),
                        },
                        false,
                    )
                    .param(
                        "to_mm",
                        ParamKind::Number {
                            unit: "mm".into(),
                            min: Some(0.0),
                            max: None,
                            default: Some(0.0),
                        },
                        true,
                    ),
            )
            .validate(|sim, actor, req| {
                let (tool, whom) = match req.targets.as_slice() {
                    [t] => (*t, actor),
                    [t, p] => (*t, *p),
                    _ => {
                        return Err(Refusal::new(
                            "base:bad_request",
                            "expects [tool] or [tool, person]",
                        ));
                    }
                };
                if tool.view(&sim.world).try_cloned::<&Grooming>().is_none()
                    || !reachable(sim, actor, tool)
                {
                    return Err(Refusal::new("body:no_tool", life::display_name(sim, tool)));
                }
                if whom != actor && space::place_of(sim, whom) != space::place_of(sim, actor) {
                    return Err(Refusal::new(
                        "base:not_present",
                        life::display_name(sim, whom),
                    ));
                }
                let region = req
                    .params
                    .get("region")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !basics(sim, whom).is_some_and(|b| b.hair.iter().any(|h| h.region == region)) {
                    return Err(Refusal::new("body:no_such_hair", region.to_string()));
                }
                Ok(())
            })
            .duration(
                |_, _, req, _| match req.params.get("region").and_then(|v| v.as_str()) {
                    Some("scalp") => Duration::mins(25),
                    Some("legs") => Duration::mins(10),
                    _ => Duration::mins(5),
                },
            )
            .effect(|sim, actor, req, _| {
                let whom = req.targets.get(1).copied().unwrap_or(actor);
                let tool = req.targets[0];
                let min = tool
                    .view(&sim.world)
                    .try_cloned::<&Grooming>()
                    .map(|g| g.min_mm)
                    .unwrap_or(0.0);
                let to = req
                    .params
                    .get("to_mm")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as f32;
                let region = req
                    .params
                    .get("region")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let born = life::born(sim, whom).unwrap_or(Time(0));
                let now = sim.now();
                if let Some(mut b) = basics(sim, whom) {
                    for h in b.hair.iter_mut().filter(|h| h.region == region) {
                        let cur = length(h, born, now);
                        h.cut_mm = to.max(min).min(cur);
                        h.cut_at = now;
                    }
                    whom.view(&sim.world).set(b);
                }
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, |sim, who, out| {
        let Some(b) = basics(sim, who) else { return };
        let Some(here) = space::place_of(sim, who) else {
            return;
        };
        let now = sim.now();
        let need_bladder = b.bladder_ml.at(now) / bladder_capacity(sim, who) >= URGE * 0.8;
        let c = crate::condition(sim, who).unwrap_or_default();
        let need_bowel = b.bowel_g.at(now) / bowel_capacity(sim, who, &c) >= URGE * 0.8;
        let toilets = if need_bladder || need_bowel {
            items_near(sim, who, |e| has::<Toilet>(sim, e))
        } else {
            Vec::new()
        };
        for (need, action) in [
            (need_bladder, "body:urinate"),
            (need_bowel, "body:defecate"),
        ] {
            if !need {
                continue;
            }
            match toilets.first() {
                Some(t) => out.push(ActionRequest::new(action).target(*t)),
                None => {
                    out.push(ActionRequest::new(action));
                    if let Some(p) = nearest_with(sim, here, 6, |e| has::<Toilet>(sim, e)) {
                        out.push(
                            ActionRequest::new("base:go")
                                .target(p)
                                .param("purpose", "body:toilet"),
                        );
                    }
                }
            }
        }
        let wants_shower =
            b.dirt.at(now) + b.sweat.at(now) * 0.4 > 0.55 - 0.35 * b.fastidious as f64;
        if !b.hands_dirty && !wants_shower {
            return;
        }
        let washers = items_near(sim, who, |e| e.view(&sim.world).has(Washer::id()));
        if b.hands_dirty
            && let Some(w) = washers.first()
        {
            out.push(
                ActionRequest::new("body:wash")
                    .target(*w)
                    .param("what", "hands"),
            );
        }
        if wants_shower {
            match washers.iter().find(|w| {
                w.view(&sim.world)
                    .try_cloned::<&Washer>()
                    .is_some_and(|x| x.body)
            }) {
                Some(w) => out.push(
                    ActionRequest::new("body:wash")
                        .target(*w)
                        .param("what", "body"),
                ),
                None => {
                    if let Some(p) = nearest_with(sim, here, 4, |e| {
                        e.view(&sim.world)
                            .try_cloned::<&Washer>()
                            .is_some_and(|x| x.body)
                    }) {
                        out.push(
                            ActionRequest::new("base:go")
                                .target(p)
                                .param("purpose", "body:wash"),
                        );
                    }
                }
            }
        }
    });
    decide::add_appraiser(sim, |sim, who, req| {
        if !matches!(
            req.action.as_str(),
            "body:urinate" | "body:defecate" | "body:wash" | "base:go" | "needs:sleep"
        ) {
            return 0.0;
        }
        let Some(b) = basics(sim, who) else {
            return 0.0;
        };
        let now = sim.now();
        let bl = b.bladder_ml.at(now) / bladder_capacity(sim, who);
        let c = crate::condition(sim, who).unwrap_or_default();
        let bw = b.bowel_g.at(now) / bowel_capacity(sim, who, &c);
        // Relieving oneself anywhere but a toilet is something people do only when desperate.
        let nowhere = |x: f64| if x > 0.92 { 0.0 } else { -1.4 };
        // Past a strong urge, nothing else matters much.
        let desperate = |x: f64| 4.0 * ((x - STRONG) / (1.0 - STRONG)).max(0.0);
        // People use the toilet before they go off somewhere or to sleep, when there is one at hand.
        let first = || {
            let x = bl.max(bw);
            if x > 0.25 && !items_near(sim, who, |e| has::<Toilet>(sim, e)).is_empty() {
                -(x - 0.2) * 3.0
            } else {
                0.0
            }
        };
        match req.action.as_str() {
            "body:urinate" => {
                (bl - 0.3) * 4.0
                    + desperate(bl)
                    + if req.targets.is_empty() {
                        nowhere(bl)
                    } else {
                        0.0
                    }
            }
            "body:defecate" => {
                (bw - 0.3) * 4.0
                    + desperate(bw)
                    + if req.targets.is_empty() {
                        nowhere(bw)
                    } else {
                        0.0
                    }
            }
            "body:wash" => {
                let body = req.params.get("what").and_then(|v| v.as_str()) == Some("body");
                if body {
                    (b.dirt.at(now) + b.sweat.at(now) * 0.4) * 1.5 + b.fastidious as f64 * 0.4 - 0.5
                } else if b.hands_dirty {
                    b.fastidious as f64 * 1.2 - 0.2
                } else {
                    -0.5
                }
            }
            "base:go" => match req.params.get("purpose").and_then(|p| p.as_str()) {
                Some("body:toilet") => (bl.max(bw) - 0.35) * 3.6 + desperate(bl.max(bw)),
                Some("body:wash") => (b.dirt.at(now) - 0.45) * 1.5 + b.fastidious as f64 * 0.2,
                _ => first(),
            },
            "needs:sleep" => first(),
            _ => 0.0,
        }
    });
    Ok(())
}
