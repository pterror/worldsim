//! Medicines and other substances (alcohol, caffeine, nicotine, cannabis, toxins in food): how they move
//! through the body, what they do, taking them on a schedule, and habits.
//!
//! A substance is data ([`Drug`] on a def): how fast it is absorbed, how it is cleared, how long what it is
//! broken down into lasts, and its effects, each with the amount in the body at which it reaches half its
//! maximum in a reference body. Amounts act in proportion to the body's water, so the same dose does more
//! in a smaller body. An item kind's [`Drug`] says how much one use holds and names the substance it
//! contains (`of`: beer, wine and spirits all contain ethanol); a kind without `of` is its own substance.
//! Foods carry [`Contains`]; whatever eats them calls [`ingest`], and anything else taken in calls
//! [`absorb`].
//!
//! Each substance in a body is a [`Pool`]: what is still being absorbed, what is in the body and what it
//! has been broken down into, as of a time. From there everything is closed form: first-order absorption,
//! then first-order elimination (most drugs) or clearance at a fixed rate once the liver is saturated
//! (alcohol), and first-order elimination of the breakdown product. Several substances with the same
//! effect add as doses (alcohol and sleeping pills together). A pool is rebased when a dose is added and at
//! steps while its effects on the body are changing, sized by how fast they change; once they have worn
//! off nothing is scheduled.
//!
//! Use builds tolerance, which raises the amount every effect needs and fades with a half-life. While it
//! is high, having too little brings withdrawal symptoms and craving.
//!
//! People keep regimens (a course of antibiotics, a daily pill, an inhaler) and habits (coffee in the
//! morning, a drink in the evening, cigarettes). Whether a due dose is taken is their decision; whether
//! they forget it is drawn from their adherence when it falls due.

use crate::{Condition, Symptom, getter, items_near, reachable};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::LN_2;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::{Form, Slot};
use worldsim_base::{Refusal, access, calendar, decide, life};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    #[default]
    Analgesic,
    Antipyretic,
    /// Kills bacteria: wound infections, and pathogens listed in `targets`.
    Antibiotic,
    /// Slows replication of the pathogens in `targets`.
    Antiviral,
    Antiemetic,
    Antidiarrheal,
    /// Suppresses ovulation while the amount stays above its half-effect level.
    Contraceptive,
    /// Delays an imminent ovulation.
    EmergencyContraceptive,
    /// Controls the chronic conditions in `targets`.
    Control,
    /// Gives immunity to the pathogens in `targets` once taken; no lasting amount.
    Vaccine,
    /// Depresses the nervous system: clumsiness, slurred speech and sedation, then unconsciousness, then
    /// breathing stops (alcohol, opioids, benzodiazepines, cannabis at high doses).
    Depressant,
    /// Alertness against sleepiness (caffeine, nicotine).
    Stimulant,
    /// Lifted mood and loosened inhibition.
    Euphoriant,
    /// Nausea, then vomiting (food toxins, alcohol at high levels).
    Emetic,
    /// Raises the symptom named in `symptom`.
    Symptom,
}

impl EffectKind {
    /// Acts on particular pathogens or conditions, without tolerance or anything felt.
    fn targeted(self) -> bool {
        use EffectKind::*;
        matches!(
            self,
            Antibiotic | Antiviral | Contraceptive | EmergencyContraceptive | Control | Vaccine
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct DrugEffect {
    pub kind: EffectKind,
    /// Amount in a reference body (mg) at which the effect is half its maximum.
    pub ec50_mg: f32,
    #[serde(default = "one")]
    pub max: f32,
    /// Steepness of the dose-response curve (Hill coefficient).
    #[serde(default = "one")]
    pub hill: f32,
    /// Pathogen or condition defs the effect acts on; empty means anything it can act on.
    #[serde(default)]
    pub targets: Vec<Ent>,
    /// The symptom a `symptom` effect raises.
    #[serde(default)]
    pub symptom: String,
    /// Acts through what the substance has been broken down into (a hangover), in mg of the substance it
    /// came from; felt only as far as the substance itself no longer sedates.
    #[serde(default)]
    pub after: bool,
}

fn one() -> f32 {
    1.0
}

/// Tolerance and dependence on a substance.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Dependence {
    /// Tolerance gained per hour at full effect. Tolerance `t` multiplies every half-effect amount by
    /// `1 + t`; dependence is `t / (1 + t)`.
    pub per_hour: f32,
    /// Days for tolerance to halve without use.
    pub half_life_days: f32,
    /// Symptoms at full dependence with nothing in the body, each 0 to 1. `craving` drives use.
    #[serde(default)]
    pub withdrawal: Vec<Symptom>,
}

/// A substance (on a substance def), or what one use of an item holds (on item kinds).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Drug {
    /// Amount in one use, mg.
    #[serde(default)]
    pub dose_mg: f32,
    /// The substance def this holds; `NONE` when the kind is the substance itself.
    #[serde(default)]
    pub of: Ent,
    #[serde(default)]
    pub half_life_h: f32,
    /// Clearance at a fixed rate, mg per hour per kg of body mass, for substances whose clearance
    /// saturates at ordinary amounts (alcohol); used instead of `half_life_h`.
    #[serde(default)]
    pub clear_mg_kg_h: f32,
    /// Half-time of absorption, hours; 0 is immediate.
    #[serde(default)]
    pub absorb_h: f32,
    /// Half-life of what the substance is broken down into, hours; 0 when no effect acts through it.
    #[serde(default)]
    pub after_half_life_h: f32,
    #[serde(default)]
    pub effects: Vec<DrugEffect>,
    #[serde(default)]
    pub dependence: Option<Dependence>,
    /// Liquid swallowed with one use (a drink), ml.
    #[serde(default)]
    pub water_ml: f32,
    /// What someone with it in their body smells of up close (`alcohol`, `cannabis smoke`), while there is
    /// at least a tenth of the amount its first effect needs.
    #[serde(default)]
    pub smell: String,
    /// How long one use takes, minutes (a pill, a beer, a cigarette).
    #[serde(default)]
    pub minutes: f32,
    /// Taken on a schedule: every so many hours.
    #[serde(default)]
    pub every_h: Option<f32>,
    /// For so many days (a course); with `every_h` and no course, taken indefinitely.
    #[serde(default)]
    pub course_days: Option<f32>,
}

/// Substances a food or other thing contains, per gram (caffeine in coffee). On kinds.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Contains {
    pub substances: Vec<Content>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Content {
    pub substance: Ent,
    pub mg_per_g: f32,
}

/// How common use of a substance is, on substance defs. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Use {
    /// Share of adults who use it.
    pub adults: f32,
    /// Share of children from 12 who use it.
    #[serde(default)]
    pub minors: f32,
    /// Mean uses per week among users; individuals spread log-normally around it.
    pub per_week: f32,
    /// Hours of the day it is used in: from `from_hour` up to `to_hour` (which may pass midnight).
    pub from_hour: u8,
    pub to_hour: u8,
    /// An item kind users keep on them (cigarettes), given when they appear.
    #[serde(default)]
    pub carried: Ent,
    /// Uses at one sitting a typical user stops at; heavier users go on longer.
    #[serde(default = "one")]
    pub sitting: f32,
}

/// One substance in a body.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pool {
    /// The substance def.
    pub drug: Ent,
    /// Still being absorbed, mg.
    pub gut_mg: f64,
    /// In the body, mg.
    pub mg: f64,
    /// Broken down, in mg of the substance it came from.
    pub after_mg: f64,
    pub tolerance: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Regimen {
    pub drug: Ent,
    pub every_h: f64,
    #[serde(default, with = "opt_time")]
    pub until: Option<Time>,
    #[serde(with = "calendar::serde_time")]
    pub next: Time,
    /// A dose is due and has not been forgotten.
    pub due: bool,
    pub taken: u32,
    pub missed: u32,
}

/// Someone's use of a substance by habit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Habit {
    pub substance: Ent,
    pub per_week: f32,
    /// Uses at one sitting they stop at.
    pub sitting: f32,
    #[serde(with = "calendar::serde_time")]
    pub last: Time,
    /// Uses in the current sitting.
    pub run: u32,
}

mod opt_time {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use worldsim_engine::Time;
    pub fn serialize<S: Serializer>(t: &Option<Time>, s: S) -> Result<S::Ok, S::Error> {
        t.map(worldsim_base::calendar::format).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Time>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| worldsim_base::calendar::parse(&s).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Medication {
    pub pools: Vec<Pool>,
    pub regimens: Vec<Regimen>,
    #[serde(default)]
    pub habits: Vec<Habit>,
    /// Chance of taking a scheduled dose when it falls due: 0 to 1.
    pub adherence: f32,
    /// Last time vomiting from what is in the body was drawn.
    #[serde(default, with = "calendar::serde_time")]
    pub stepped: Time,
    #[serde(default)]
    pub event: EventId,
}

getter!(pub fn medication -> Medication);

/// Combined depressant effect at which breathing stops.
pub const FATAL_DEPRESSION: f32 = 0.92;
/// Body water of the reference body that effect amounts are given for, litres.
const REFERENCE_WATER_L: f64 = 41.0;

pub fn drug_of(sim: &Sim, kind: Ent) -> Option<Drug> {
    if !sim.is_alive(kind) {
        return None;
    }
    kind.view(&sim.world).try_cloned::<&Drug>()
}

/// The substance a drug kind holds, and its description.
pub fn substance_of(sim: &Sim, kind: Ent) -> Option<(Ent, Drug)> {
    let d = drug_of(sim, kind)?;
    if d.of.is_none() {
        return Some((kind, d));
    }
    drug_of(sim, d.of).map(|s| (d.of, s))
}

/// The def an item is an instance of that carries [`Drug`], so doses outlive the item.
fn drug_kind(sim: &Sim, item: Ent) -> Ent {
    let mut out = item;
    item.view(&sim.world).each_target(flecs::IsA::ID, |t| {
        if t.has(Drug::id()) {
            out = Ent::from(t);
        }
    });
    out
}

// ----- kinetics -------------------------------------------------------------------------------------------

/// Rate constants of a substance in a body: per hour, and the fixed clearance in mg/h.
#[derive(Clone, Copy, Debug)]
struct Kin {
    ka: f64,
    ke: f64,
    beta: f64,
    km: f64,
}

fn kin(d: &Drug, mass_kg: f64) -> Kin {
    let rate = |half: f32| {
        if half > 0.0 {
            LN_2 / half as f64
        } else {
            f64::INFINITY
        }
    };
    let mut ka = rate(d.absorb_h);
    let ke = if d.half_life_h > 0.0 {
        LN_2 / d.half_life_h as f64
    } else {
        0.0
    };
    if (ka - ke).abs() < 1e-9 {
        ka *= 1.0001;
    }
    Kin {
        ka,
        ke,
        beta: d.clear_mg_kg_h as f64 * mass_kg,
        km: if d.after_half_life_h > 0.0 {
            LN_2 / d.after_half_life_h as f64
        } else {
            0.0
        },
    }
}

/// `∫ₐᵇ c·e^(−λs)·e^(−km(t−s)) ds`: what an input `c·e^(−λs)` over `[a, b]` leaves at `t ≥ b` in a pool
/// cleared at `km`.
fn conv(c: f64, lambda: f64, km: f64, a: f64, b: f64, t: f64) -> f64 {
    if b <= a || c == 0.0 {
        return 0.0;
    }
    let d = km - lambda;
    if d.abs() < 1e-9 {
        return c * (-km * t).exp() * (b - a);
    }
    c * ((-lambda * b - km * (t - b)).exp() - (-lambda * a - km * (t - a)).exp()) / d
}

/// When a pool cleared at a fixed rate runs dry (hours from its time), if it does. The amount
/// `b0 + g0·(1 − e^(−ka·t)) − β·t` is concave, so once it reaches zero it stays there.
fn runs_dry(b0: f64, g0: f64, k: &Kin) -> f64 {
    if k.beta <= 0.0 {
        return f64::INFINITY;
    }
    if !k.ka.is_finite() || g0 <= 0.0 {
        return b0 / k.beta;
    }
    let u = |t: f64| b0 + g0 * (1.0 - (-k.ka * t).exp()) - k.beta * t;
    if b0 <= 1e-12 && g0 * k.ka <= k.beta {
        return 0.0;
    }
    let peak = if g0 * k.ka > k.beta {
        (g0 * k.ka / k.beta).ln() / k.ka
    } else {
        0.0
    };
    let (mut lo, mut hi) = (peak, (b0 + g0) / k.beta + 1e-9);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if u(mid) > 0.0 { lo = mid } else { hi = mid }
    }
    hi
}

/// `(still to absorb, in the body, broken down)` in mg, `dt` hours after the pool's time.
fn levels(p: &Pool, k: &Kin, dt: f64) -> (f64, f64, f64) {
    let dt = dt.max(0.0);
    let (g0, b0) = (p.gut_mg, p.mg);
    let absorbing = k.ka.is_finite() && g0 > 0.0;
    let gut = if absorbing {
        g0 * (-k.ka * dt).exp()
    } else {
        0.0
    };
    let mut after = if k.km > 0.0 {
        p.after_mg * (-k.km * dt).exp()
    } else {
        0.0
    };
    let body;
    if k.beta > 0.0 {
        let absorbed = if absorbing {
            g0 * (1.0 - (-k.ka * dt).exp())
        } else {
            0.0
        };
        body = (b0 + absorbed - k.beta * dt).max(0.0);
        if k.km > 0.0 {
            // Cleared at β while any is in the body; after that, as fast as it is absorbed.
            let te = runs_dry(b0, g0, k);
            after += conv(k.beta, 0.0, k.km, 0.0, te.min(dt), dt);
            if absorbing && dt > te {
                after += conv(g0 * k.ka, k.ka, k.km, te, dt, dt);
            }
        }
    } else {
        let ke = k.ke;
        let bateman = if absorbing {
            g0 * k.ka / (k.ka - ke)
        } else {
            0.0
        };
        body = b0 * (-ke * dt).exp()
            + if absorbing {
                bateman * ((-ke * dt).exp() - (-k.ka * dt).exp())
            } else {
                0.0
            };
        if k.km > 0.0 && ke > 0.0 {
            after += conv(ke * b0, ke, k.km, 0.0, dt, dt);
            if absorbing {
                after += conv(ke * bateman, ke, k.km, 0.0, dt, dt)
                    - conv(ke * bateman, k.ka, k.km, 0.0, dt, dt);
            }
        }
    }
    (gut, body.max(0.0), after.max(0.0))
}

fn tolerance_at(p: &Pool, d: &Drug, t: Time) -> f64 {
    match &d.dependence {
        Some(dep) if p.tolerance > 0.0 && dep.half_life_days > 0.0 => {
            p.tolerance * 0.5f64.powf(crate::days(t - p.at) / dep.half_life_days as f64)
        }
        _ => p.tolerance,
    }
}

/// What the body is like for dosing: mass for clearance, and how concentrated a given amount is relative
/// to the reference body (by total body water: Watson's formulas for adults, a share of mass for children).
#[derive(Clone, Copy, Debug)]
pub struct Physique {
    pub mass_kg: f64,
    pub scale: f64,
}

pub fn physique(sim: &Sim, who: Ent) -> Physique {
    let m = crate::measure::measurements(sim, who);
    let mass_kg = m
        .map(|m| m.mass_g as f64 / 1000.0)
        .filter(|m| *m > 1.0)
        .unwrap_or(70.0);
    let height_cm = m
        .map(|m| m.height_mm as f64 / 10.0)
        .filter(|h| *h > 30.0)
        .unwrap_or(170.0);
    let age = crate::age(sim, who).unwrap_or(30.0);
    let water = if age < 16.0 {
        0.65 * mass_kg
    } else if crate::role(sim, who) == Some(crate::Reproductive::Seminal) {
        2.447 - 0.09516 * age + 0.1074 * height_cm + 0.3362 * mass_kg
    } else {
        -2.097 + 0.1069 * height_cm + 0.2466 * mass_kg
    };
    Physique {
        mass_kg,
        scale: REFERENCE_WATER_L / water.max(0.3 * mass_kg),
    }
}

fn hill(x: f64, n: f32) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let p = x.powf(n as f64);
    p / (1.0 + p)
}

/// How strongly a pool acts at `t`, 0 to 1: its strongest felt effect of the substance itself. Drives
/// tolerance and withdrawal.
fn share(d: &Drug, p: &Pool, ph: Physique, t: Time) -> f64 {
    let (_, body, _) = levels(p, &kin(d, ph.mass_kg), crate::hours(t - p.at));
    let tol = 1.0 + tolerance_at(p, d, t);
    d.effects
        .iter()
        .filter(|e| !e.kind.targeted() && !e.after && e.ec50_mg > 0.0)
        .map(|e| hill(body * ph.scale / (e.ec50_mg as f64 * tol), e.hill))
        .fold(0.0, f64::max)
}

/// Withdrawal from a pool at `t`: dependence, as far as what is in the body falls short of it.
fn withdrawal(d: &Drug, p: &Pool, ph: Physique, t: Time) -> f64 {
    let tol = tolerance_at(p, d, t);
    if d.dependence.is_none() || tol < 0.02 {
        return 0.0;
    }
    let dependence = tol / (1.0 + tol);
    dependence * (1.0 - 2.0 * share(d, p, ph, t)).clamp(0.0, 1.0)
}

/// Combined strength (0 to 1) at `t` of every substance in `m` with this effect, optionally only those
/// acting on `target`. Substances add as doses, each in units of its own half-effect amount.
fn combined(
    sim: &Sim,
    m: &Medication,
    ph: Physique,
    kind: EffectKind,
    target: Option<Ent>,
    t: Time,
) -> (f64, Ent) {
    let (mut x, mut wmax, mut whill) = (0.0, 0.0, 0.0);
    let (mut top, mut top_x) = (Ent::NONE, 0.0);
    for p in &m.pools {
        let Some(d) = drug_of(sim, p.drug) else {
            continue;
        };
        let mut lv = None;
        for e in d
            .effects
            .iter()
            .filter(|e| e.kind == kind && e.ec50_mg > 0.0)
        {
            if let Some(tg) = target
                && !e.targets.is_empty()
                && !e.targets.contains(&tg)
            {
                continue;
            }
            let (_, body, after) =
                *lv.get_or_insert_with(|| levels(p, &kin(&d, ph.mass_kg), crate::hours(t - p.at)));
            let tol = if kind.targeted() {
                1.0
            } else {
                1.0 + tolerance_at(p, &d, t)
            };
            let a = if e.after { after } else { body };
            let xi = a * ph.scale / (e.ec50_mg as f64 * tol);
            x += xi;
            wmax += xi * e.max as f64;
            whill += xi * e.hill as f64;
            if xi > top_x {
                (top, top_x) = (p.drug, xi);
            }
        }
    }
    if x <= 0.0 {
        return (0.0, Ent::NONE);
    }
    ((wmax / x) * hill(x, (whill / x) as f32), top)
}

/// Combined strength (0 to 1) of every substance in the body with this effect, optionally only those
/// acting on `target`.
pub fn effect(sim: &Sim, who: Ent, kind: EffectKind, target: Option<Ent>) -> f64 {
    effect_at(sim, who, kind, target, sim.now())
}

pub fn effect_at(sim: &Sim, who: Ent, kind: EffectKind, target: Option<Ent>, t: Time) -> f64 {
    let Some(m) = medication(sim, who) else {
        return 0.0;
    };
    if m.pools.is_empty() {
        return 0.0;
    }
    combined(sim, &m, physique(sim, who), kind, target, t).0
}

/// Amount of a substance in the body now, mg.
pub fn amount(sim: &Sim, who: Ent, substance: Ent) -> f64 {
    let (Some(m), Some(d)) = (medication(sim, who), drug_of(sim, substance)) else {
        return 0.0;
    };
    let ph = physique(sim, who);
    m.pools
        .iter()
        .find(|p| p.drug == substance)
        .map(|p| levels(p, &kin(&d, ph.mass_kg), crate::hours(sim.now() - p.at)).1)
        .unwrap_or(0.0)
}

/// Brings every pool to `now`, accruing tolerance over the interval.
fn rebase(sim: &Sim, m: &mut Medication, ph: Physique, now: Time) {
    for p in m.pools.iter_mut() {
        let Some(d) = drug_of(sim, p.drug) else {
            continue;
        };
        if now <= p.at {
            continue;
        }
        let k = kin(&d, ph.mass_kg);
        let (gut, body, after) = levels(p, &k, crate::hours(now - p.at));
        let mut tol = tolerance_at(p, &d, now);
        if let Some(dep) = &d.dependence {
            let before = share(&d, p, ph, p.at);
            let mut next = p.clone();
            (next.gut_mg, next.mg, next.after_mg, next.tolerance, next.at) =
                (gut, body, after, tol, now);
            let later = share(&d, &next, ph, now);
            tol += dep.per_hour as f64 * crate::hours(now - p.at) * 0.5 * (before + later);
        }
        (p.gut_mg, p.mg, p.after_mg, p.tolerance, p.at) = (gut, body, after, tol, now);
    }
}

/// Whether a pool still acts on anything or holds tolerance worth keeping.
fn active(d: &Drug, p: &Pool, ph: Physique) -> bool {
    let least = d
        .effects
        .iter()
        .filter(|e| e.ec50_mg > 0.0)
        .map(|e| e.ec50_mg as f64)
        .fold(f64::INFINITY, f64::min);
    let least = if least.is_finite() { least } else { 1.0 };
    (p.gut_mg + p.mg + p.after_mg) * ph.scale > least * 0.003 || p.tolerance > 0.01
}

/// Takes `mg` of a substance into the body at its own rate of absorption: a toxin or drug in food, a drink.
pub fn absorb(sim: &mut Sim, who: Ent, substance: Ent, mg: f64) {
    let Some(d) = drug_of(sim, substance) else {
        return;
    };
    let Some(mut m) = medication(sim, who) else {
        return;
    };
    if mg <= 0.0 || crate::is_dead(sim, who) {
        return;
    }
    let now = sim.now();
    let ph = physique(sim, who);
    for e in d.effects.iter().filter(|e| e.kind == EffectKind::Vaccine) {
        for &p in &e.targets {
            crate::disease::immunize(sim, who, p, e.max as f64);
        }
    }
    if d.effects.iter().all(|e| e.kind == EffectKind::Vaccine) {
        return;
    }
    rebase(sim, &mut m, ph, now);
    let i = match m.pools.iter().position(|p| p.drug == substance) {
        Some(i) => i,
        None => {
            m.pools.push(Pool {
                drug: substance,
                at: now,
                ..Default::default()
            });
            m.pools.len() - 1
        }
    };
    if d.absorb_h > 0.0 {
        m.pools[i].gut_mg += mg;
    } else {
        m.pools[i].mg += mg;
    }
    who.view(&sim.world).set(m);
    schedule(sim, who);
    crate::refresh(sim, who);
    crate::disease::medicated(sim, who);
}

/// `who` ate or drank `grams` of something whose kind may carry [`Contains`].
pub fn ingest(sim: &mut Sim, who: Ent, thing: Ent, grams: f64) {
    if !sim.is_alive(thing) {
        return;
    }
    let Some(c) = thing.view(&sim.world).try_cloned::<&Contains>() else {
        return;
    };
    for s in c.substances {
        absorb(sim, who, s.substance, s.mg_per_g as f64 * grams);
    }
}

/// Records a use of a drug kind (one dose of what it holds) and starts its regimen if it has one and
/// none is running.
pub fn dose(sim: &mut Sim, who: Ent, kind: Ent) {
    let Some(d) = drug_of(sim, kind) else { return };
    let Some((substance, _)) = substance_of(sim, kind) else {
        return;
    };
    if medication(sim, who).is_none() {
        return;
    }
    let now = sim.now();
    absorb(sim, who, substance, d.dose_mg as f64);
    if d.water_ml > 0.0 {
        crate::basics::ingest(sim, who, 0.0, d.water_ml as f64);
    }
    let Some(mut m) = medication(sim, who) else {
        return;
    };
    if let Some(every) = d.every_h {
        match m.regimens.iter_mut().find(|r| r.drug == kind) {
            Some(r) => {
                r.due = false;
                r.taken += 1;
                r.next = now + crate::from_hours(every as f64);
            }
            None => m.regimens.push(Regimen {
                drug: kind,
                every_h: every as f64,
                until: d.course_days.map(|c| now + crate::from_days(c as f64)),
                next: now + crate::from_hours(every as f64),
                due: false,
                taken: 1,
                missed: 0,
            }),
        }
    }
    for h in m.habits.iter_mut().filter(|h| h.substance == substance) {
        // A sitting is uses less than a few hours apart.
        h.run = if crate::hours(now - h.last) < 3.0 {
            h.run + 1
        } else {
            1
        };
        h.last = now;
    }
    who.view(&sim.world).set(m);
    schedule(sim, who);
}

/// Starts a regimen without a first dose (a prescription): the first dose is due now.
pub fn prescribe(sim: &mut Sim, who: Ent, drug: Ent, every_h: f64, days: Option<f64>) {
    let Some(mut m) = medication(sim, who) else {
        return;
    };
    let now = sim.now();
    m.regimens.retain(|r| r.drug != drug);
    m.regimens.push(Regimen {
        drug,
        every_h,
        until: days.map(|d| now + crate::from_days(d)),
        next: now,
        due: false,
        taken: 0,
        missed: 0,
    });
    who.view(&sim.world).set(m);
    schedule(sim, who);
}

/// An item kind (prefab def) with this effect on `target`.
pub fn drug_for(sim: &Sim, kind: EffectKind, target: Ent) -> Option<Ent> {
    let mut found: Vec<(&str, Ent)> = sim
        .defs
        .iter()
        .filter(|(_, e)| {
            drug_of(sim, *e).is_some_and(|d| d.dose_mg > 0.0)
                && substance_of(sim, *e).is_some_and(|(_, s)| {
                    s.effects
                        .iter()
                        .any(|x| x.kind == kind && x.targets.contains(&target))
                })
        })
        .collect();
    found.sort();
    found.first().map(|(_, e)| *e)
}

/// Someone with a chronic condition that medication controls: on the regimen, with a supply carried.
pub fn prescribe_control(sim: &mut Sim, who: Ent, condition: Ent) {
    let Some(kind) = drug_for(sim, EffectKind::Control, condition) else {
        return;
    };
    let Some(d) = drug_of(sim, kind) else { return };
    worldsim_base::matter::spawn_item(sim, kind, who);
    if let Some(every) = d.every_h {
        prescribe(sim, who, kind, every as f64, None);
    }
}

/// Whether someone is on a regimen of a drug with this effect.
pub fn on_regimen(sim: &Sim, who: Ent, kind: EffectKind) -> bool {
    medication(sim, who).is_some_and(|m| {
        m.regimens.iter().any(|r| {
            substance_of(sim, r.drug).is_some_and(|(_, d)| d.effects.iter().any(|e| e.kind == kind))
        })
    })
}

/// How long until the felt effects of what is in the body have changed enough to matter, hours; `None`
/// once nothing is changing.
fn step_h(sim: &Sim, m: &Medication, ph: Physique, now: Time) -> Option<f64> {
    let probe = 0.25;
    let later = now + crate::from_hours(probe);
    let mut step: Option<f64> = None;
    for p in &m.pools {
        let Some(d) = drug_of(sim, p.drug) else {
            continue;
        };
        let felt = d
            .effects
            .iter()
            .any(|e| !e.kind.targeted() && e.ec50_mg > 0.0);
        if !felt {
            continue;
        }
        let k = kin(&d, ph.mass_kg);
        let x = |t: Time| {
            let (_, body, after) = levels(p, &k, crate::hours(t - p.at));
            let tol = 1.0 + tolerance_at(p, &d, t);
            d.effects
                .iter()
                .filter(|e| !e.kind.targeted() && e.ec50_mg > 0.0)
                .map(|e| {
                    hill(
                        (if e.after { after } else { body }) * ph.scale / (e.ec50_mg as f64 * tol),
                        e.hill,
                    )
                })
                .fold(0.0, f64::max)
        };
        let (a, b) = (x(now), x(later));
        let w = withdrawal(&d, p, ph, now);
        let s = if a < 0.01 && b < 0.01 && p.gut_mg * ph.scale < 1e-6 {
            // Worn off: only withdrawal changes, over days.
            if w > 0.02 { Some(12.0) } else { None }
        } else {
            let rate = (b - a).abs() / probe;
            Some((0.04 / rate.max(1e-9)).clamp(1.0 / 12.0, 3.0))
        };
        if let Some(s) = s {
            step = Some(step.map_or(s, |x: f64| x.min(s)));
        }
    }
    step
}

fn schedule(sim: &mut Sim, who: Ent) {
    let Some(mut m) = medication(sim, who) else {
        return;
    };
    let now = sim.now();
    sim.cancel(m.event);
    m.regimens.retain(|r| r.until.is_none_or(|u| u > now));
    let ph = physique(sim, who);
    m.pools
        .retain(|p| drug_of(sim, p.drug).is_some_and(|d| active(&d, p, ph)));
    let mut next: Option<Time> = m.regimens.iter().filter(|r| !r.due).map(|r| r.next).min();
    if let Some(h) = step_h(sim, &m, ph, now) {
        let t = now + crate::from_hours(h);
        next = Some(next.map_or(t, |n| n.min(t)));
    }
    m.event = match next {
        Some(t) => {
            let kind = sim.res::<Kinds>().event;
            sim.schedule(t, kind, who.0, 0)
        }
        None => EventId::default(),
    };
    who.view(&sim.world).set(m);
}

fn on_event(sim: &mut Sim, who: Ent) {
    let Some(mut m) = medication(sim, who) else {
        return;
    };
    let now = sim.now();
    let ph = physique(sim, who);
    let mut woke = false;
    for i in 0..m.regimens.len() {
        let r = &m.regimens[i];
        if r.due || r.next > now {
            continue;
        }
        let forgot = crate::rng(sim).unit() >= m.adherence as f64;
        let r = &mut m.regimens[i];
        if forgot {
            r.missed += 1;
            r.next = now + crate::from_hours(r.every_h);
        } else {
            r.due = true;
            woke = true;
        }
    }
    // Vomiting while what is in the body makes them sick, which brings up what is not yet absorbed.
    let hours = crate::hours(now - m.stepped).min(3.0);
    m.stepped = now;
    let emetic = combined(sim, &m, ph, EffectKind::Emetic, None, now).0;
    let episodes = if emetic > 0.5 {
        crate::poisson(crate::rng(sim), hours * 2.0 * (emetic - 0.5) * 2.0)
    } else {
        0
    };
    rebase(sim, &mut m, ph, now);
    if episodes > 0 {
        for p in m.pools.iter_mut() {
            p.gut_mg *= 0.4f64.powi(episodes as i32);
        }
    }
    who.view(&sim.world).set(m);
    for _ in 0..episodes {
        crate::disease::vomit(sim, who);
    }
    schedule(sim, who);
    crate::refresh(sim, who);
    if episodes > 0 {
        agency::rouse(sim, who);
    } else if woke {
        agency::wake(sim, who);
    }
}

/// Raises a symptom and what follows from it in the summary.
fn feel(c: &mut Condition, name: &str, v: f32) {
    if v <= 0.005 {
        return;
    }
    c.raise(name, v);
    match name {
        "headache" | "abdominal_cramps" | "muscle_aches" => c.add_pain(v * 0.45),
        "fatigue" => c.malaise += v * 0.8,
        "nausea" => c.nausea = c.nausea.max(v),
        "vomiting" => c.nausea = c.nausea.max(v.max(0.6)),
        "tremor" => c.dexterity *= 1.0 - 0.4 * v,
        _ => {}
    }
}

pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let Some(m) = medication(sim, who) else {
        return;
    };
    if m.pools.is_empty() {
        return;
    }
    let now = sim.now();
    let ph = physique(sim, who);
    let e = |kind| combined(sim, &m, ph, kind, None, now).0 as f32;

    let depressed = e(EffectKind::Depressant);
    c.intoxication = depressed;
    c.mobility *= 1.0 - 0.9 * depressed;
    c.dexterity *= 1.0 - 0.9 * depressed;
    c.malaise += 0.5 * depressed;
    c.raise("slurred_speech", (depressed - 0.12) * 2.0);
    c.raise("coma", (depressed - 0.7) / 0.2);
    let stim = e(EffectKind::Stimulant);
    c.stimulation = stim;
    c.malaise *= 1.0 - 0.5 * stim;
    c.raise("jittery", (stim - 0.45) * 2.0);
    c.euphoria = e(EffectKind::Euphoriant);
    let emetic = e(EffectKind::Emetic);
    c.nausea = c.nausea.max(emetic);
    c.raise("vomiting", (emetic - 0.5) * 2.0);

    for p in &m.pools {
        let Some(d) = drug_of(sim, p.drug) else {
            continue;
        };
        let (_, body, after) = levels(p, &kin(&d, ph.mass_kg), crate::hours(now - p.at));
        let tol = 1.0 + tolerance_at(p, &d, now);
        for x in d
            .effects
            .iter()
            .filter(|x| x.kind == EffectKind::Symptom && x.ec50_mg > 0.0)
        {
            let a = if x.after { after } else { body };
            let mut v = x.max as f64 * hill(a * ph.scale / (x.ec50_mg as f64 * tol), x.hill);
            if x.after {
                v *= 1.0 - depressed as f64;
            }
            feel(c, &x.symptom, v as f32);
        }
        if let Some(dep) = &d.dependence {
            let w = withdrawal(&d, p, ph, now) as f32;
            for s in &dep.withdrawal {
                feel(c, &s.name, s.intensity * w);
            }
        }
    }

    let pain = e(EffectKind::Analgesic);
    c.pain *= 1.0 - pain;
    let fever = e(EffectKind::Antipyretic);
    if c.temperature_c > 37.0 {
        c.temperature_c = 37.0 + (c.temperature_c - 37.0) * (1.0 - fever);
    }
    let emesis = e(EffectKind::Antiemetic);
    c.nausea *= 1.0 - emesis;
    let stool = e(EffectKind::Antidiarrheal);
    for s in c.symptoms.iter_mut() {
        match s.name.as_str() {
            "headache" | "sore_throat" | "cramps" | "abdominal_cramps" | "muscle_aches" => {
                s.intensity *= 1.0 - pain
            }
            "vomiting" => s.intensity *= 1.0 - emesis,
            "diarrhea" => s.intensity *= 1.0 - stool,
            _ => {}
        }
    }
}

/// What `who` smells of from what is in their body, up close.
pub fn smells(sim: &Sim, who: Ent) -> Vec<String> {
    let Some(m) = medication(sim, who) else {
        return Vec::new();
    };
    let ph = physique(sim, who);
    let now = sim.now();
    m.pools
        .iter()
        .filter_map(|p| {
            let d = drug_of(sim, p.drug)?;
            let first = d.effects.iter().find(|e| e.ec50_mg > 0.0)?;
            let (_, body, _) = levels(p, &kin(&d, ph.mass_kg), crate::hours(now - p.at));
            (!d.smell.is_empty() && body * ph.scale > 0.1 * first.ec50_mg as f64)
                .then(|| d.smell.clone())
        })
        .collect()
}

/// The substance that stopped `who`'s breathing, as a def id.
pub(crate) fn overdose_cause(sim: &Sim, who: Ent) -> String {
    let top = medication(sim, who)
        .map(|m| {
            combined(
                sim,
                &m,
                physique(sim, who),
                EffectKind::Depressant,
                None,
                sim.now(),
            )
            .1
        })
        .unwrap_or(Ent::NONE);
    sim.defs.name_of(top).unwrap_or("body:overdose").to_string()
}

/// Habits invented when someone appears: who uses what, how often, and what they keep on them.
fn setup_habits(sim: &mut Sim, who: Ent, m: &mut Medication) {
    let Some(age) = crate::age(sim, who) else {
        return;
    };
    let mut uses: Vec<(String, Ent, Use)> = sim
        .defs
        .iter()
        .filter_map(|(n, e)| {
            e.view(&sim.world)
                .try_cloned::<&Use>()
                .map(|u| (n.to_string(), e, u))
        })
        .collect();
    uses.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rng = crate::person_rng(sim, who, 9);
    let now = sim.now();
    let ph = physique(sim, who);
    for (_, substance, u) in uses {
        let share = if age >= worldsim_base::life::ADULT_AGE_YEARS as f64 {
            u.adults
        } else if age >= 12.0 {
            u.minors
        } else {
            0.0
        };
        let draw = rng.unit();
        let spread = rng.normal();
        let since = rng.unit();
        if draw >= share as f64 {
            continue;
        }
        let per_week = (u.per_week as f64 * (0.7 * spread - 0.245).exp()).max(0.2);
        let interval_h = 168.0 / per_week;
        m.habits.push(Habit {
            substance,
            per_week: per_week as f32,
            sitting: (u.sitting as f64 * (per_week / u.per_week as f64).sqrt()).max(1.0) as f32,
            last: crate::before(now, crate::from_hours(interval_h * since)),
            run: 0,
        });
        // Regular users start with the tolerance their use keeps up: gain per day against decay.
        if let Some(d) = drug_of(sim, substance)
            && let Some(dep) = &d.dependence
        {
            let effect_hours_per_day = per_week / 7.0 * 1.5;
            let t = dep.per_hour as f64 * effect_hours_per_day * dep.half_life_days as f64 / LN_2;
            m.pools.push(Pool {
                drug: substance,
                tolerance: t,
                at: now,
                ..Default::default()
            });
        }
        if !u.carried.is_none() {
            worldsim_base::matter::spawn_item(sim, u.carried, who);
        }
    }
    m.pools
        .retain(|p| drug_of(sim, p.drug).is_some_and(|d| active(&d, p, ph)));
}

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if medication(sim, who).is_none() {
        let adherence = (0.9 + 0.08 * crate::rng(sim).normal()).clamp(0.5, 0.995) as f32;
        let mut m = Medication {
            adherence,
            stepped: sim.now(),
            ..Default::default()
        };
        setup_habits(sim, who, &mut m);
        who.view(&sim.world).set(m);
    }
    schedule(sim, who);
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(m) = medication(sim, who) {
        sim.cancel(m.event);
    }
}

struct Kinds {
    event: EventKind,
}

/// How much a medicine taken now would relieve.
fn helps(drug: &Drug, c: &Condition) -> f64 {
    drug.effects
        .iter()
        .map(|e| match e.kind {
            EffectKind::Analgesic => c.pain as f64,
            EffectKind::Antipyretic => ((c.temperature_c - 37.5) / 2.0).clamp(0.0, 1.0) as f64,
            EffectKind::Antiemetic => c.nausea as f64,
            EffectKind::Antidiarrheal => c.symptom("diarrhea") as f64,
            EffectKind::Depressant => c.symptom("anxiety") as f64,
            _ => 0.0,
        })
        .fold(0.0, f64::max)
}

/// Whether the hour is within `[from, to)`, which may pass midnight.
fn in_hours(hour: u32, from: u8, to: u8) -> bool {
    let (from, to) = (from as u32, to as u32);
    if from <= to {
        (from..to).contains(&hour)
    } else {
        hour >= from || hour < to
    }
}

/// How much `who` wants to use a substance by habit now: above 0 when due. `None` outside its hours, or
/// when they have had as much as they stop at.
fn urge(sim: &Sim, h: &Habit, c: &Condition) -> Option<f64> {
    let u = h.substance.view(&sim.world).try_cloned::<&Use>()?;
    let now = sim.now();
    let craving = c.symptom("craving") as f64;
    let in_sitting = crate::hours(now - h.last) < 3.0;
    if !in_hours(calendar::to_civil(now).hour, u.from_hour, u.to_hour) && craving < 0.5 {
        return None;
    }
    if in_sitting && h.run as f32 >= h.sitting && craving < 0.6 {
        return None;
    }
    // Nobody keeps drinking towards unconsciousness on purpose.
    if c.intoxication > 0.35 || !c.conscious {
        return None;
    }
    let interval_h = 168.0 / h.per_week.max(0.1) as f64;
    let since = crate::hours(now - h.last);
    let gap = if in_sitting {
        (since / 0.5).min(1.0)
    } else {
        since / interval_h
    };
    Some((gap - 1.0).clamp(-1.0, 1.5) + 2.0 * craving)
}

/// Items in reach `who` may use that hold `substance`.
fn supply(sim: &Sim, who: Ent, substance: Ent) -> Vec<Ent> {
    items_near(sim, who, |e| {
        e.view(&sim.world).has(Drug::id())
            && substance_of(sim, drug_kind(sim, e)).is_some_and(|(s, _)| s == substance)
            && access::permitted(sim, who, e)
    })
}

/// Whether `who` holds a current prescription for a drug kind: a regimen of it that has not run out.
pub fn prescribed(sim: &Sim, who: Ent, kind: Ent) -> bool {
    let now = sim.now();
    medication(sim, who).is_some_and(|m| {
        m.regimens
            .iter()
            .any(|r| r.drug == kind && r.until.is_none_or(|u| u > now))
    })
}

/// Doses of a drug kind `who` has at hand: uses left in what they carry or can reach.
fn doses_at_hand(sim: &Sim, who: Ent, kind: Ent) -> u32 {
    items_near(sim, who, |e| {
        drug_kind(sim, e) == kind && e != kind && access::permitted(sim, who, e)
    })
    .into_iter()
    .map(|i| {
        i.view(&sim.world)
            .try_cloned::<&crate::injury::Uses>()
            .map(|u| u.left)
            .unwrap_or(1)
    })
    .sum()
}

/// Days of a regimen people keep at hand: with less, they get more.
pub const REFILL_DAYS: f64 = 4.0;

/// Drug kinds `who` is running low on for their regimens, and how many to get (packs): whoever does the
/// shopping buys them where they are sold (and for prescription-only kinds, where [`prescribed`] allows).
pub fn running_low(sim: &Sim, who: Ent) -> Vec<(Ent, u32)> {
    let Some(m) = medication(sim, who) else {
        return Vec::new();
    };
    let now = sim.now();
    m.regimens
        .iter()
        .filter(|r| {
            let per_day = 24.0 / r.every_h.max(1.0);
            let left = doses_at_hand(sim, who, r.drug) as f64 / per_day;
            let needed = r.until.map_or(f64::INFINITY, |u| crate::days(u - now));
            left < REFILL_DAYS.min(needed)
        })
        .map(|r| (r.drug, 1))
        .collect()
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Drug>("body:Drug")?;
    sim.component::<Contains>("body:Contains")?;
    sim.component::<Use>("body:Use")?;
    for c in [
        sim.world.component::<Drug>().id(),
        sim.world.component::<Contains>().id(),
        sim.world.component::<Use>().id(),
    ] {
        sim.world
            .entity_from_id(c)
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    }
    sim.component::<Medication>("body:Medication")?;
    let event = sim.on_event("body:medication", |sim, ev| {
        let who = Ent(ev.subject);
        if medication(sim, who).is_some_and(|m| m.event == ev.id) && !crate::is_dead(sim, who) {
            on_event(sim, who);
        }
    })?;
    sim.insert_res(Kinds { event });

    // Taking something: one use of an item holding a substance (a pill, a drink, a cigarette), held or
    // within reach.
    agency::define(
        sim,
        ActionDef::new("body:consume")
            .form(Form::new().slot(Slot::object("what", &["body:Drug"])))
            .validate(|sim, actor, req| {
                let [item] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [substance]"));
                };
                if drug_of(sim, *item).is_none_or(|d| d.dose_mg <= 0.0) {
                    return Err(Refusal::new(
                        "body:not_consumable",
                        life::display_name(sim, *item),
                    ));
                }
                if !reachable(sim, actor, *item) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, *item),
                    ));
                }
                if medication(sim, actor).is_none() {
                    return Err(Refusal::new("body:no_body", life::display_name(sim, actor)));
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                let minutes = req
                    .targets
                    .first()
                    .and_then(|i| drug_of(sim, *i))
                    .map(|d| d.minutes)
                    .unwrap_or(1.0);
                Duration::from_secs_f64(minutes.max(0.5) as f64 * 60.0)
            })
            .effect(|sim, actor, req, _| {
                let item = req.targets[0];
                let kind = drug_kind(sim, item);
                crate::injury::use_up(sim, item);
                dose(sim, actor, kind);
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, |sim, who, out| {
        let Some(m) = medication(sim, who) else {
            return;
        };
        let c = crate::condition(sim, who).unwrap_or_default();
        let wants_relief = c.pain > 0.25
            || c.nausea > 0.25
            || c.temperature_c > 37.8
            || c.symptom("diarrhea") > 0.25
            || c.symptom("anxiety") > 0.25;
        let due = m.regimens.iter().any(|r| r.due);
        if due || wants_relief {
            let drugs = items_near(sim, who, |e| e.view(&sim.world).has(Drug::id()));
            for r in m.regimens.iter().filter(|r| r.due) {
                if let Some(item) = drugs
                    .iter()
                    .find(|i| drug_kind(sim, **i) == r.drug && access::permitted(sim, who, **i))
                {
                    out.push(
                        ActionRequest::new("body:consume")
                            .target(*item)
                            .param("purpose", "body:regimen"),
                    );
                }
            }
            for item in &drugs {
                let Some((_, d)) = substance_of(sim, drug_kind(sim, *item)) else {
                    continue;
                };
                if drug_of(sim, *item).is_some_and(|i| i.every_h.is_some())
                    || d.dependence.is_some()
                {
                    continue;
                }
                if helps(&d, &c) > 0.3 && access::permitted(sim, who, *item) {
                    out.push(
                        ActionRequest::new("body:consume")
                            .target(*item)
                            .param("purpose", "body:relief"),
                    );
                }
            }
        }
        for h in &m.habits {
            if urge(sim, h, &c).is_none_or(|u| u <= 0.0) {
                continue;
            }
            if let Some(item) = supply(sim, who, h.substance).first() {
                out.push(
                    ActionRequest::new("body:consume")
                        .target(*item)
                        .param("purpose", "body:habit"),
                );
            }
        }
    });
    decide::add_appraiser(sim, |sim, who, req| {
        if req.action != "body:consume" {
            return 0.0;
        }
        match req.params.get("purpose").and_then(|p| p.as_str()) {
            Some("body:regimen") => 1.2,
            Some("body:relief") => {
                let c = crate::condition(sim, who).unwrap_or_default();
                let Some((_, d)) = req
                    .targets
                    .first()
                    .and_then(|i| substance_of(sim, drug_kind(sim, *i)))
                else {
                    return 0.0;
                };
                // Already dosed: another one does little and people know not to stack painkillers.
                let already = d
                    .effects
                    .iter()
                    .map(|e| effect(sim, who, e.kind, None))
                    .fold(0.0, f64::max);
                helps(&d, &c) * 1.6 - 0.3 - already * 2.0
            }
            Some("body:habit") => {
                let (Some(m), Some(item)) = (medication(sim, who), req.targets.first()) else {
                    return 0.0;
                };
                let Some((s, _)) = substance_of(sim, drug_kind(sim, *item)) else {
                    return 0.0;
                };
                let c = crate::condition(sim, who).unwrap_or_default();
                m.habits
                    .iter()
                    .find(|h| h.substance == s)
                    .and_then(|h| urge(sim, h, &c))
                    .map(|u| 0.1 + 0.35 * u)
                    .unwrap_or(0.0)
            }
            _ => 0.0,
        }
    });
    // A stimulant keeps people up; a depressant sends them to sleep.
    decide::add_appraiser(sim, |sim, who, req| {
        if req.action != "needs:sleep" {
            return 0.0;
        }
        let Some(c) = crate::condition(sim, who) else {
            return 0.0;
        };
        (0.8 * c.intoxication - 0.9 * c.stimulation) as f64
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(gut: f64, mg: f64) -> Pool {
        Pool {
            drug: Ent(5),
            gut_mg: gut,
            mg,
            at: Time(0),
            ..Default::default()
        }
    }

    #[test]
    fn first_order_amounts_decay_by_half_lives() {
        let d = Drug {
            half_life_h: 2.0,
            ..Default::default()
        };
        let (_, b, _) = levels(&pool(0.0, 400.0), &kin(&d, 70.0), 4.0);
        assert!((b - 100.0).abs() < 1e-9);
    }

    #[test]
    fn absorption_peaks_then_falls() {
        let d = Drug {
            half_life_h: 4.0,
            absorb_h: 0.5,
            ..Default::default()
        };
        let k = kin(&d, 70.0);
        let p = pool(100.0, 0.0);
        let at = |h| levels(&p, &k, h).1;
        assert!(
            at(0.0) == 0.0 && at(1.0) > at(0.25) && at(2.0) > at(12.0),
            "{} {} {}",
            at(0.25),
            at(1.0),
            at(12.0)
        );
        // Mass balance with nothing broken down tracked: never more than was taken.
        assert!(at(1.5) < 100.0);
    }

    #[test]
    fn alcohol_is_cleared_at_a_fixed_rate_and_leaves_a_breakdown_product() {
        let d = Drug {
            clear_mg_kg_h: 100.0,
            absorb_h: 0.2,
            after_half_life_h: 5.0,
            ..Default::default()
        };
        let k = kin(&d, 70.0);
        // Four drinks at once: 52 g. Absorbed within the hour, then 7 g an hour.
        let p = pool(52_000.0, 0.0);
        let (_, b2, _) = levels(&p, &k, 2.0);
        let (_, b3, _) = levels(&p, &k, 3.0);
        assert!((b2 - b3 - 7000.0).abs() < 50.0, "{b2} {b3}");
        let dry = runs_dry(0.0, 52_000.0, &k);
        assert!((dry - 52.0 / 7.0).abs() < 0.2, "{dry}");
        let (_, b, after) = levels(&p, &k, dry + 1.0);
        assert_eq!(b, 0.0);
        assert!(after > 10_000.0 && after < 52_000.0, "{after}");
        // Rebasing part way gives the same as evaluating straight through.
        let (g1, b1, a1) = levels(&p, &k, 2.0);
        let mid = Pool {
            gut_mg: g1,
            mg: b1,
            after_mg: a1,
            ..pool(0.0, 0.0)
        };
        let (_, bx, ax) = levels(&mid, &k, 4.0);
        let (_, by, ay) = levels(&p, &k, 6.0);
        assert!(
            (bx - by).abs() < 1.0 && (ax - ay).abs() < 5.0,
            "{bx} {by} {ax} {ay}"
        );
    }

    #[test]
    fn a_small_amount_never_builds_up_against_fixed_clearance() {
        let d = Drug {
            clear_mg_kg_h: 100.0,
            absorb_h: 1.0,
            after_half_life_h: 5.0,
            ..Default::default()
        };
        let k = kin(&d, 70.0);
        let p = pool(500.0, 0.0);
        assert_eq!(runs_dry(0.0, 500.0, &k), 0.0);
        assert_eq!(levels(&p, &k, 0.5).1, 0.0);
        assert!(levels(&p, &k, 3.0).2 > 0.0);
    }

    #[test]
    fn first_order_breakdown_matches_rebasing() {
        let d = Drug {
            half_life_h: 3.0,
            absorb_h: 0.4,
            after_half_life_h: 6.0,
            ..Default::default()
        };
        let k = kin(&d, 70.0);
        let p = pool(1000.0, 200.0);
        let (g1, b1, a1) = levels(&p, &k, 1.5);
        let mid = Pool {
            gut_mg: g1,
            mg: b1,
            after_mg: a1,
            ..pool(0.0, 0.0)
        };
        let (gx, bx, ax) = levels(&mid, &k, 2.5);
        let (gy, by, ay) = levels(&p, &k, 4.0);
        assert!((gx - gy).abs() < 1e-6 && (bx - by).abs() < 1e-6 && (ax - ay).abs() < 1e-6);
        // Everything is somewhere: absorbing, in the body, or broken down and partly cleared since.
        assert!(gy + by + ay < 1200.0 && gy + by + ay > 600.0);
    }
}
