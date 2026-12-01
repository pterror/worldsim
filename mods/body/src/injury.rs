//! Injury: wounds, bleeding and blood volume, pain, healing, wound infection, scarring and impairment.
//!
//! A wound is measured (length, depth, area, burn degree) on a body part, with a mechanism. From those
//! follow, by hand-modelled relations:
//! - **bleeding**: a rate that decays exponentially as blood clots, integrated in closed form; pressure
//!   and dressings shorten the clotting time; internal bleeding from deep wounds to vital parts does not
//!   respond to them;
//! - **blood volume**: loss lowers it, and it recovers towards normal; heavy loss means faintness,
//!   unconsciousness, then death;
//! - **pain**: from the wound's size and the part's sensitivity, fading as it heals, flaring with infection;
//! - **infection**: bacterial load (log10 CFU) growing logistically against an immune clearance that is
//!   overwhelmed at high loads, so that a wound either clears or takes hold depending on its contamination,
//!   cleaning, dressing and antibiotics; spreading infection gives fever and, untreated, sepsis;
//! - **healing**: progress at a rate set by mechanism, size, closure, age and infection;
//! - **scars**: left by deep or open wounds, burns and long infections;
//! - **impairment**: of the part's function (walking, using hands), which sets [`crate::Condition`]'s
//!   mobility and dexterity and from there how fast and whether people can act.

use crate::{Condition, getter, people_in, reachable};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::Moved;
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::{Refusal, body, calendar, decide, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// Blood loss (fraction of normal volume) at which a person faints, and at which they die.
pub const FAINT_BLOOD_LOSS: f32 = 0.38;
pub const FATAL_BLOOD_LOSS: f32 = 0.5;
/// Blood per kilogram of body mass, in ml.
const BLOOD_ML_PER_KG: f64 = 70.0;
/// Time constant of blood volume recovery, in hours (plasma within a day or two, cells over weeks).
const BLOOD_RECOVERY_H: f64 = 60.0;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mechanism {
    #[default]
    Cut,
    Puncture,
    Abrasion,
    Contusion,
    Burn,
    Fracture,
    Bite,
    /// Tissue torn by stretching (including perineal tears in birth).
    Tear,
    /// Bleeding from the uterus after birth.
    Obstetric,
}

/// What a body part is like to injure. On part kinds; setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Tissue {
    /// Bleeding relative to an average limb.
    pub vascularity: f32,
    /// Pain relative to an average limb.
    pub sensitivity: f32,
    /// `mobility`, `dexterity` or empty: what impairment of this part limits.
    #[serde(default)]
    pub function: String,
    /// Deep wounds here bleed internally and threaten life.
    #[serde(default)]
    pub vital: bool,
}

/// A weapon or anything used to hit with, on item kinds.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Weapon {
    pub mechanism: Mechanism,
    /// Typical wound length and depth it makes, in mm.
    pub length_mm: f32,
    pub depth_mm: f32,
}

/// First-aid supplies, on item kinds. Each use consumes one of `uses` (the item goes when none are left).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Supply {
    #[serde(default)]
    pub cleans: bool,
    #[serde(default)]
    pub dresses: bool,
    #[serde(default)]
    pub splints: bool,
    #[serde(default)]
    pub sutures: bool,
}

/// Uses left in a consumable item (a box of plasters, a pack of pills).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Uses {
    pub left: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Wound {
    pub id: u32,
    pub part: Ent,
    pub part_key: String,
    #[serde(default)]
    pub feature: Option<String>,
    pub mechanism: Mechanism,
    pub length_mm: f32,
    pub depth_mm: f32,
    pub area_mm2: f32,
    /// Burn degree 1–3; 0 for other wounds.
    #[serde(default)]
    pub degree: u8,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    /// Bleeding rate at `bleed_at`, in ml/min, decaying with time constant `clot_min`.
    pub bleed_ml_min: f64,
    #[serde(with = "calendar::serde_time")]
    pub bleed_at: Time,
    pub clot_min: f64,
    pub internal: bool,
    /// Pain when fresh, before healing: 0 to 1.
    pub pain: f64,
    /// Healing progress, 0 to 1, at `heal_per_day` (before infection slows it).
    pub healed: f64,
    pub heal_per_day: f64,
    /// Bacterial load, log10 colony-forming units.
    pub bacteria: f64,
    /// Days the wound has been infected (bacteria above 5), for adaptive immunity and scarring.
    pub infected_days: f64,
    pub cleaned: bool,
    pub dressed: bool,
    pub closed: bool,
    pub splinted: bool,
    /// Loss of function of the part when fresh: 0 to 1.
    pub impairment: f64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Wounds {
    pub list: Vec<Wound>,
    pub next_id: u32,
    #[serde(with = "calendar::serde_time")]
    pub reviewed: Time,
    /// Damage from sepsis, 0 to 1 (fatal).
    pub sepsis: f64,
    #[serde(default)]
    pub event: EventId,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Blood {
    pub volume_ml: f64,
    pub normal_ml: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Scar {
    pub part_key: String,
    #[serde(default)]
    pub feature: Option<String>,
    pub mechanism: Mechanism,
    pub length_mm: f32,
    pub width_mm: f32,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Scars {
    pub list: Vec<Scar>,
}

/// Has at least one unhealed wound.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Wounded;

getter!(pub fn wounds -> Wounds);
getter!(pub fn blood -> Blood);
getter!(pub fn scars -> Scars);

/// Someone was hurt.
#[derive(Serialize, Clone, Debug)]
pub struct Injured {
    pub who: Ent,
    pub wound: u32,
    pub part: String,
    pub mechanism: Mechanism,
    /// 0 to 1: how bad, judged by pain, bleeding and loss of function.
    pub severity: f32,
    /// Who did it, if anyone.
    pub by: Option<Ent>,
}

/// A wound healed (possibly leaving a scar).
#[derive(Serialize, Clone, Debug)]
pub struct Healed {
    pub who: Ent,
    pub wound: u32,
    pub scarred: bool,
}

/// What happened to the body, for [`injure`].
#[derive(Clone, Debug, Default)]
pub struct Injury {
    pub part_key: String,
    pub feature: Option<String>,
    pub mechanism: Mechanism,
    pub length_mm: f32,
    pub depth_mm: f32,
    pub area_mm2: f32,
    pub degree: u8,
    /// Extra contamination, log10 CFU, beyond what the mechanism brings (a dirty knife, soil).
    pub contamination: f64,
    /// Bleeding forced by the caller (ml/min), for injuries whose bleeding is not a function of size.
    pub bleed_ml_min: Option<f64>,
    pub by: Option<Ent>,
}

fn tissue(sim: &Sim, part: Ent) -> Tissue {
    part.view(&sim.world)
        .try_cloned::<&Tissue>()
        .unwrap_or(Tissue {
            vascularity: 1.0,
            sensitivity: 1.0,
            function: String::new(),
            vital: false,
        })
}

/// Adds a wound. Returns its id, or `None` if the person or part does not exist.
pub fn injure(sim: &mut Sim, who: Ent, inj: Injury) -> Option<u32> {
    if !sim.is_alive(who) || crate::is_dead(sim, who) {
        return None;
    }
    let part = body::part(sim, who, &inj.part_key)?;
    let t = tissue(sim, part);
    let now = sim.now();
    let age = crate::age(sim, who).unwrap_or(30.0);
    let dirt = crate::basics::basics(sim, who)
        .map(|b| b.dirt.at(now))
        .unwrap_or(0.0);
    let (len, depth, area) = (
        inj.length_mm as f64,
        inj.depth_mm as f64,
        inj.area_mm2 as f64,
    );
    let v = t.vascularity as f64;
    use Mechanism::*;
    let internal = t.vital && depth > 40.0 && matches!(inj.mechanism, Cut | Puncture | Bite);
    let (mut bleed, mut clot) = match inj.mechanism {
        Cut | Tear => (
            v * (len / 10.0) * (depth / 5.0).powf(1.2),
            4.0 + depth * 1.5,
        ),
        Puncture | Bite => (
            v * (len / 10.0).max(0.5) * (depth / 8.0).powf(1.3),
            5.0 + depth,
        ),
        Abrasion => (v * area / 2500.0, 4.0),
        Burn | Contusion | Fracture => (0.0, 1.0),
        Obstetric => (0.0, 20.0),
    };
    if internal {
        bleed = bleed.max(20.0) * 1.5;
        clot = clot.max(90.0);
    }
    if let Some(b) = inj.bleed_ml_min {
        bleed = b;
    }
    let s = t.sensitivity as f64;
    let pain = s * match inj.mechanism {
        Cut | Tear => 0.15 + 0.004 * len + 0.02 * depth,
        Puncture => 0.25 + 0.015 * depth,
        Bite => 0.35 + 0.01 * depth,
        Abrasion => 0.15 + area / 20000.0,
        Contusion => 0.15 + depth * 0.02 + area / 40000.0,
        Burn => [0.0, 0.3, 0.6, 0.45][inj.degree.min(3) as usize] * (0.6 + area / 10000.0),
        Fracture => 0.65,
        Obstetric => 0.3,
    };
    let heal_days = match inj.mechanism {
        Cut => 7.0 + depth * 1.5,
        Tear => 12.0 + depth,
        Puncture => 10.0 + depth * 0.5,
        Bite => 12.0 + depth * 0.5,
        Abrasion => 6.0 + area / 400.0,
        Contusion => 5.0 + depth * 1.5 + area / 2000.0,
        Burn => [5.0, 6.0, 18.0, 60.0][inj.degree.min(3) as usize] + area / 1000.0,
        Fracture => 45.0,
        Obstetric => 28.0,
    } * if age < 16.0 {
        0.75
    } else {
        1.0 + (age - 25.0).max(0.0) * 0.012
    };
    let bacteria0 = match inj.mechanism {
        Cut => 2.5,
        Puncture => 3.2,
        Abrasion => 3.5,
        Bite => 5.0,
        Burn if inj.degree >= 2 => 3.0 + area / 20000.0,
        Burn => 1.0,
        Tear | Obstetric => 3.0,
        Contusion | Fracture => 0.0,
    };
    let impairment = match inj.mechanism {
        Fracture => 0.9,
        Cut | Tear | Puncture | Bite => (depth / 25.0).min(0.8),
        Burn => (area / 15000.0 * inj.degree as f64).min(0.7),
        Contusion => (0.1 + depth / 30.0).min(0.4),
        Abrasion => (area / 30000.0).min(0.2),
        Obstetric => 0.0,
    };
    let noise = crate::rng(sim).normal() * 0.6;
    let mut ws = wounds(sim, who).unwrap_or_default();
    let id = ws.next_id;
    ws.next_id += 1;
    let w = Wound {
        id,
        part,
        part_key: inj.part_key.clone(),
        feature: inj.feature.clone(),
        mechanism: inj.mechanism,
        length_mm: inj.length_mm,
        depth_mm: inj.depth_mm,
        area_mm2: inj.area_mm2,
        degree: inj.degree,
        at: now,
        bleed_ml_min: bleed,
        bleed_at: now,
        clot_min: clot,
        internal,
        pain: pain.min(0.95),
        healed: 0.0,
        heal_per_day: 1.0 / heal_days.max(1.0),
        bacteria: if bacteria0 > 0.0 {
            (bacteria0 + inj.contamination + dirt * 0.8 + noise).max(0.0)
        } else {
            0.0
        },
        infected_days: 0.0,
        cleaned: false,
        dressed: false,
        closed: false,
        splinted: false,
        impairment,
    };
    let severity = (w.pain.max(w.bleed_ml_min / 40.0).max(w.impairment)).min(1.0) as f32;
    ws.list.push(w);
    who.view(&sim.world).set(ws);
    sim.emit(Injured {
        who,
        wound: id,
        part: inj.part_key,
        mechanism: inj.mechanism,
        severity,
        by: inj.by,
    });
    review(sim, who);
    agency::rouse(sim, who);
    Some(id)
}

/// Bleeding rate of a wound at `t`, in ml/min.
pub fn bleed_rate(w: &Wound, t: Time) -> f64 {
    if w.bleed_ml_min <= 0.0 {
        return 0.0;
    }
    let mins = (t - w.bleed_at).as_secs_f64() / 60.0;
    w.bleed_ml_min * (-mins / w.clot_min).exp()
}

/// Blood lost by a wound between `from` and `to`, in ml.
fn bled(w: &Wound, from: Time, to: Time) -> f64 {
    if w.bleed_ml_min <= 0.0 || to <= from {
        return 0.0;
    }
    let (a, b) = (
        (from.max(w.bleed_at) - w.bleed_at).as_secs_f64() / 60.0,
        (to - w.bleed_at).as_secs_f64() / 60.0,
    );
    w.bleed_ml_min * w.clot_min * ((-a / w.clot_min).exp() - (-b / w.clot_min).exp())
}

/// Re-bases a wound's bleeding at `t` with a new rate factor and clotting time.
fn rebase_bleed(w: &mut Wound, t: Time, factor: f64, clot_min: f64) {
    w.bleed_ml_min = bleed_rate(w, t) * factor;
    w.bleed_at = t;
    w.clot_min = clot_min;
}

/// Blood volume at `t`, recovering exponentially towards normal from the last update.
pub fn volume_at(b: &Blood, t: Time) -> f64 {
    let h = crate::hours(t - b.at);
    b.normal_ml - (b.normal_ml - b.volume_ml) * (-h / BLOOD_RECOVERY_H).exp()
}

fn wound_pain(w: &Wound, now: Time) -> f64 {
    let h = crate::hours(now - w.at);
    let acute = 0.65 + 0.35 * (-h / 6.0).exp();
    let fracture_moving = if w.mechanism == Mechanism::Fracture && !w.splinted {
        1.25
    } else {
        1.0
    };
    let inflamed = ((w.bacteria - 4.5) / 3.0).clamp(0.0, 1.0) * 0.4;
    (w.pain * (1.0 - w.healed).powf(1.3) * acute * fracture_moving + inflamed).min(0.98)
}

/// Whether `who` cannot hold anything in the hand on `side`: a broken hand, wrist, forearm or upper arm on
/// that side that has not knitted (splinted or not), or a wound there that takes most of its use.
pub fn hand_unusable(sim: &Sim, who: Ent, side: worldsim_base::carry::Side) -> bool {
    let prefix = match side {
        worldsim_base::carry::Side::Left => "left_",
        worldsim_base::carry::Side::Right => "right_",
    };
    let Some(ws) = wounds(sim, who) else {
        return false;
    };
    ws.list.iter().any(|w| {
        let arm = w
            .part_key
            .strip_prefix(prefix)
            .is_some_and(|k| matches!(k, "hand" | "forearm" | "upper_arm"));
        arm && ((w.mechanism == Mechanism::Fracture && w.healed < 0.85)
            || wound_impairment(w) > 0.6)
    })
}

fn wound_impairment(w: &Wound) -> f64 {
    let remaining = (1.0 - w.healed).powf(0.6);
    let splint = if w.splinted { 0.85 } else { 1.0 };
    w.impairment * remaining * splint
}

/// Steps every wound to now: bleeding into blood volume, infection, healing; then schedules the next
/// review at a step sized by what is happening.
fn review(sim: &mut Sim, who: Ent) {
    let Some(mut ws) = wounds(sim, who) else {
        return;
    };
    let Some(mut bl) = blood(sim, who) else {
        return;
    };
    let now = sim.now();
    let from = ws.reviewed.min(now);
    let dt_days = crate::days(now - from);
    let antibiotic = crate::pharma::effect(sim, who, crate::pharma::EffectKind::Antibiotic, None);
    let immune = crate::disease::immune_competence(sim, who);
    let mut lost = 0.0;
    let mut healed = Vec::new();
    let mut sepsis_drive: f64 = 0.0;
    for w in ws.list.iter_mut() {
        lost += bled(w, from, now);
        // Infection: logistic growth, clearance that saturates at high loads and strengthens with time.
        if w.bacteria > 0.0 && dt_days > 0.0 {
            let n = ((dt_days / 0.1).ceil() as usize).clamp(1, 200);
            let h = dt_days / n as f64;
            for _ in 0..n {
                let g = 1.6 * (1.0 - w.bacteria / 9.0) * if w.dressed { 0.75 } else { 1.0 };
                let barrier = 1.0 + 3.0 * (w.healed - 0.6).max(0.0);
                // Innate clearance is overwhelmed by a large load; the adaptive response builds over the
                // days an infection lasts and eventually wins unless sepsis kills first.
                let innate = 1.2 * barrier / (1.0 + 10f64.powf(w.bacteria - 4.5));
                let adaptive = (0.35 * w.infected_days).min(3.0);
                let k = (innate + adaptive) * immune;
                let kill = 3.0 * antibiotic;
                w.bacteria = (w.bacteria + h * (g - k - kill)).clamp(0.0, 9.0);
                if w.bacteria > 5.0 {
                    w.infected_days += h;
                }
            }
            if w.bacteria < 0.5 {
                w.bacteria = 0.0;
            }
        }
        sepsis_drive = sepsis_drive.max(w.bacteria - 8.0);
        let slow = if w.bacteria > 3.5 {
            (1.0 - 0.18 * (w.bacteria - 3.5)).max(0.15)
        } else {
            1.0
        };
        let closed = if w.closed { 1.6 } else { 1.0 };
        let set = if w.mechanism == Mechanism::Fracture && !w.splinted {
            0.7
        } else {
            1.0
        };
        w.healed = (w.healed + dt_days * w.heal_per_day * slow * closed * set).min(1.0);
        if w.healed >= 1.0 && bleed_rate(w, now) < 0.05 {
            healed.push(w.id);
        }
    }
    ws.sepsis = if sepsis_drive > 0.0 {
        (ws.sepsis + dt_days * 0.12 * sepsis_drive).min(1.0)
    } else {
        (ws.sepsis - dt_days * 0.05).max(0.0)
    };
    let mut new_scars = Vec::new();
    for id in &healed {
        if let Some(i) = ws.list.iter().position(|w| w.id == *id) {
            let w = ws.list.remove(i);
            let scar_width = match w.mechanism {
                Mechanism::Cut | Mechanism::Tear | Mechanism::Bite | Mechanism::Puncture
                    if w.depth_mm > 2.0 =>
                {
                    Some(if w.closed {
                        1.0
                    } else {
                        2.0 + w.depth_mm as f64 * 0.3
                    })
                }
                Mechanism::Burn if w.degree >= 2 => Some((w.area_mm2 as f64).sqrt()),
                Mechanism::Abrasion if w.infected_days > 3.0 => {
                    Some((w.area_mm2 as f64).sqrt() * 0.5)
                }
                _ if w.infected_days > 5.0 => Some(3.0),
                _ => None,
            };
            if let Some(width) = scar_width {
                new_scars.push(Scar {
                    part_key: w.part_key.clone(),
                    feature: w.feature.clone(),
                    mechanism: w.mechanism,
                    length_mm: w.length_mm.max((w.area_mm2).sqrt()),
                    width_mm: width as f32,
                    at: now,
                });
            }
            sim.emit(Healed {
                who,
                wound: w.id,
                scarred: scar_width.is_some(),
            });
        }
    }
    if !new_scars.is_empty() {
        let mut s = scars(sim, who).unwrap_or_default();
        s.list.extend(new_scars);
        who.view(&sim.world).set(s);
    }
    bl.volume_ml = (volume_at(&bl, now) - lost).max(0.0);
    bl.at = now;
    who.view(&sim.world).set(bl);
    ws.reviewed = now;
    sim.cancel(ws.event);
    let bleeding = ws.list.iter().map(|w| bleed_rate(w, now)).sum::<f64>();
    let min_clot = ws
        .list
        .iter()
        .filter(|w| bleed_rate(w, now) > 0.05)
        .map(|w| w.clot_min)
        .fold(f64::INFINITY, f64::min);
    let infected = ws.list.iter().any(|w| w.bacteria > 3.5);
    let deficit = 1.0 - volume_at(&bl, now) / bl.normal_ml;
    let step = if bleeding > 0.05 {
        Some(Duration::from_secs_f64(
            (min_clot * 60.0 * 0.5).clamp(60.0, 600.0),
        ))
    } else if infected {
        Some(Duration::hours(4))
    } else if !ws.list.is_empty() {
        Some(Duration::hours(12))
    } else if deficit > 0.02 {
        Some(Duration::hours(6))
    } else {
        None
    };
    ws.event = match step {
        Some(d) => {
            let kind = sim.res::<Kinds>().review;
            sim.schedule_in(d, kind, who.0, 0)
        }
        None => EventId::default(),
    };
    if ws.list.is_empty() {
        who.view(&sim.world).remove(Wounded::id());
    } else {
        who.view(&sim.world).add(Wounded::id());
    }
    who.view(&sim.world).set(ws);
    crate::refresh(sim, who);
}

pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let now = sim.now();
    if let Some(b) = blood(sim, who) {
        let ws = wounds(sim, who).unwrap_or_default();
        let since = ws
            .list
            .iter()
            .map(|w| bled(w, ws.reviewed, now))
            .sum::<f64>();
        let vol = volume_at(&b, now) - since;
        c.blood_loss = (1.0 - vol / b.normal_ml).max(0.0) as f32;
    }
    let loss = c.blood_loss as f64;
    if loss > 0.15 {
        let dizzy = ((loss - 0.15) / 0.2).min(1.0) as f32;
        c.raise("dizziness", dizzy);
        c.malaise += dizzy * 0.8;
        c.mobility *= 1.0 - dizzy * 0.6;
    }
    let Some(ws) = wounds(sim, who) else { return };
    // Impairment per part: (part, function, combined impairment).
    let mut by_part: Vec<(Ent, String, f64)> = Vec::new();
    for w in &ws.list {
        c.add_pain(wound_pain(w, now) as f32);
        let t = tissue(sim, w.part);
        if !t.function.is_empty() {
            let imp = wound_impairment(w);
            match by_part.iter_mut().find(|(p, _, _)| *p == w.part) {
                Some((_, _, acc)) => *acc = 1.0 - (1.0 - *acc) * (1.0 - imp),
                None => by_part.push((w.part, t.function.clone(), imp)),
            }
        }
        if w.bacteria > 5.0 {
            c.raise("wound_infection", ((w.bacteria - 5.0) / 3.0) as f32);
        }
        if w.bacteria > 6.5 {
            c.temperature_c = c
                .temperature_c
                .max(37.0 + ((w.bacteria - 6.5) * 1.0) as f32);
            c.malaise += 0.2;
        }
        if bleed_rate(w, now) > 0.5 {
            c.raise("bleeding", (bleed_rate(w, now) / 30.0).min(1.0) as f32);
        }
    }
    // The worst part limits most: one broken leg leaves a person barely walking, one injured hand still
    // leaves the other.
    for (function, weights) in [("mobility", (0.85, 0.15)), ("dexterity", (0.6, 0.4))] {
        let mut imps: Vec<f64> = by_part
            .iter()
            .filter(|(_, f, _)| f == function)
            .map(|x| x.2)
            .collect();
        imps.sort_by(|a, b| b.total_cmp(a));
        let loss = weights.0 * imps.first().copied().unwrap_or(0.0)
            + weights.1 * imps.get(1).copied().unwrap_or(0.0);
        let keep = (1.0 - loss).max(0.0) as f32;
        match function {
            "mobility" => c.mobility *= keep,
            _ => c.dexterity *= keep,
        }
    }
    if ws.sepsis > 0.0 {
        c.raise("sepsis", ws.sepsis as f32);
        c.malaise += ws.sepsis as f32;
        c.temperature_c = c.temperature_c.max(38.8);
        if ws.sepsis > 0.6 {
            c.raise("coma", ((ws.sepsis - 0.6) / 0.3) as f32);
        }
    }
}

/// Sepsis is fatal at 1.
pub(crate) fn sepsis(sim: &Sim, who: Ent) -> f64 {
    wounds(sim, who).map(|w| w.sepsis).unwrap_or(0.0)
}

/// Showering rinses wounds a little.
pub(crate) fn rinse(sim: &mut Sim, who: Ent) {
    let Some(mut ws) = wounds(sim, who) else {
        return;
    };
    for w in ws
        .list
        .iter_mut()
        .filter(|w| w.bacteria > 0.0 && w.healed < 0.8)
    {
        w.bacteria = (w.bacteria - 0.7).max(0.0);
    }
    who.view(&sim.world).set(ws);
}

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if wounds(sim, who).is_none() {
        let now = sim.now();
        who.view(&sim.world).set(Wounds {
            reviewed: now,
            ..Default::default()
        });
    }
    if blood(sim, who).is_none() {
        let m = crate::measure::measurements(sim, who)
            .map(|m| m.mass_g)
            .unwrap_or(70_000);
        let normal = m as f64 / 1000.0 * BLOOD_ML_PER_KG;
        let now = sim.now();
        who.view(&sim.world).set(Blood {
            volume_ml: normal,
            normal_ml: normal,
            at: now,
        });
    }
    review(sim, who);
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(w) = wounds(sim, who) {
        sim.cancel(w.event);
    }
}

struct Kinds {
    review: EventKind,
}

fn supply(sim: &Sim, e: Ent) -> Option<Supply> {
    e.view(&sim.world).try_cloned::<&Supply>()
}

/// Uses one of an item's uses, deleting it when none are left.
pub fn use_up(sim: &mut Sim, item: Ent) {
    match item.view(&sim.world).try_cloned::<&Uses>() {
        Some(u) if u.left > 1 => {
            worldsim_engine::store::set_owned(item.view(&sim.world), Uses { left: u.left - 1 });
        }
        _ => sim.delete(item),
    }
}

/// Tending a wound: `params.how` is `pressure`, `clean`, `dress`, `splint` or `suture`; `params.wound`
/// is the wound id (default: the worst one that needs it). Targets: [patient] or [patient, supply].
fn tend_validate(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let (patient, sup) = match req.targets.as_slice() {
        [p] => (*p, None),
        [p, s] => (*p, Some(*s)),
        _ => {
            return Err(Refusal::new(
                "base:bad_request",
                "expects [patient] or [patient, supply]",
            ));
        }
    };
    if patient != actor && space::place_of(sim, patient) != space::place_of(sim, actor) {
        return Err(Refusal::new(
            "base:not_present",
            life::display_name(sim, patient),
        ));
    }
    let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
    let need = |f: fn(&Supply) -> bool| -> Result<(), Refusal> {
        match sup {
            Some(s) if reachable(sim, actor, s) && supply(sim, s).is_some_and(|x| f(&x)) => Ok(()),
            _ => Err(Refusal::new("body:no_supplies", how.to_string())),
        }
    };
    match how {
        "pressure" => {}
        "clean" => need(|s| s.cleans)?,
        "dress" => need(|s| s.dresses)?,
        "splint" => need(|s| s.splints)?,
        "suture" => need(|s| s.sutures)?,
        _ => {
            return Err(Refusal::new(
                "base:bad_request",
                "how: pressure, clean, dress, splint or suture",
            ));
        }
    }
    if pick_wound(sim, patient, req).is_none() {
        return Err(Refusal::new(
            "body:nothing_to_tend",
            life::display_name(sim, patient),
        ));
    }
    Ok(())
}

fn pick_wound(sim: &Sim, patient: Ent, req: &ActionRequest) -> Option<u32> {
    let ws = wounds(sim, patient)?;
    let now = sim.now();
    let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(id) = req.params.get("wound").and_then(|v| v.as_u64()) {
        return ws.list.iter().find(|w| w.id as u64 == id).map(|w| w.id);
    }
    let fits = |w: &Wound| match how {
        "pressure" => !w.internal && bleed_rate(w, now) > 0.3,
        "clean" => !w.cleaned && w.bacteria > 0.0,
        "dress" => {
            !w.dressed && w.mechanism != Mechanism::Fracture && w.mechanism != Mechanism::Contusion
        }
        "splint" => !w.splinted && w.mechanism == Mechanism::Fracture,
        "suture" => {
            !w.closed
                && matches!(w.mechanism, Mechanism::Cut | Mechanism::Tear)
                && w.depth_mm > 3.0
                && now - w.at < Duration::hours(12)
        }
        _ => false,
    };
    ws.list
        .iter()
        .filter(|w| fits(w))
        .max_by(|a, b| (bleed_rate(a, now) + a.pain).total_cmp(&(bleed_rate(b, now) + b.pain)))
        .map(|w| w.id)
}

fn tend_effect(sim: &mut Sim, actor: Ent, req: &ActionRequest, step: u32) -> Step {
    let patient = req.targets[0];
    let how = req
        .params
        .get("how")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let Some(id) = pick_wound(sim, patient, req) else {
        return Step::Done;
    };
    // Settle bleeding up to now under the old rates before changing them.
    review(sim, patient);
    let Some(mut ws) = wounds(sim, patient) else {
        return Step::Done;
    };
    let now = sim.now();
    let Some(w) = ws.list.iter_mut().find(|w| w.id == id) else {
        return Step::Done;
    };
    let mut more = false;
    match how.as_str() {
        "pressure" => {
            let clot = w.clot_min.min(4.0);
            rebase_bleed(w, now, 0.35, clot);
            more = step < 5 && bleed_rate(w, now) > 0.5;
        }
        "clean" => {
            w.bacteria = (w.bacteria - 2.0).max(0.0);
            w.cleaned = true;
        }
        "dress" => {
            w.dressed = true;
            if !w.internal {
                let clot = w.clot_min.min(6.0);
                rebase_bleed(w, now, 0.5, clot);
            }
        }
        "splint" => w.splinted = true,
        "suture" => {
            w.closed = true;
            let clot = w.clot_min.min(3.0);
            rebase_bleed(w, now, 0.2, clot);
        }
        _ => {}
    }
    let bloody = bleed_rate(w, now) > 0.1;
    patient.view(&sim.world).set(ws);
    if let Some(&s) = req.targets.get(1)
        && how != "pressure"
    {
        use_up(sim, s);
    }
    if actor != patient {
        crate::basics::mark_hands(sim, actor);
        if bloody {
            crate::disease::contact(sim, actor, patient, crate::disease::ContactKind::Blood, 2.0);
        }
    }
    review(sim, patient);
    if more { Step::Continue } else { Step::Done }
}

/// Hitting someone: targets [victim] or [victim, weapon]. `params.part` aims at a part key.
fn strike_effect(sim: &mut Sim, actor: Ent, req: &ActionRequest, _: u32) -> Step {
    let victim = req.targets[0];
    let weapon = req
        .targets
        .get(1)
        .and_then(|w| w.view(&sim.world).try_cloned::<&Weapon>());
    let parts = [
        "head",
        "torso",
        "abdomen",
        "left_upper_arm",
        "right_upper_arm",
        "left_thigh",
        "right_thigh",
        "left_hand",
        "right_hand",
    ];
    let rng = crate::rng(sim);
    let aimed = req
        .params
        .get("part")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let part = aimed.unwrap_or_else(|| parts[rng.below(parts.len() as u64) as usize].to_string());
    let force = (0.6 + 0.4 * rng.normal()).clamp(0.1, 1.6) as f32;
    let hit = rng.unit() < 0.75;
    if !hit {
        agency::rouse(sim, victim);
        return Step::Done;
    }
    let inj = match weapon {
        Some(w) => Injury {
            part_key: part,
            mechanism: w.mechanism,
            length_mm: w.length_mm * force,
            depth_mm: w.depth_mm * force,
            area_mm2: w.length_mm * 4.0 * force,
            contamination: 0.5,
            by: Some(actor),
            ..Default::default()
        },
        None => {
            let fracture = part.ends_with("hand") && force > 1.3;
            Injury {
                part_key: part,
                mechanism: if fracture {
                    Mechanism::Fracture
                } else {
                    Mechanism::Contusion
                },
                depth_mm: 6.0 * force,
                area_mm2: 1500.0 * force,
                by: Some(actor),
                ..Default::default()
            }
        }
    };
    injure(sim, victim, inj);
    Step::Done
}

/// Falls from walking while dizzy, weak or injured.
fn maybe_fall(sim: &mut Sim, who: Ent) {
    let Some(c) = crate::condition(sim, who) else {
        return;
    };
    let age = crate::age(sim, who).unwrap_or(30.0);
    let frail = if age > 70.0 { (age - 70.0) / 20.0 } else { 0.0 };
    let p = 0.03 * (1.0 - c.mobility as f64)
        + 0.04 * c.symptom("dizziness") as f64
        + 0.0005 * frail
        + 0.01 * c.malaise as f64;
    let rng = crate::rng(sim);
    if rng.unit() >= p {
        return;
    }
    let limbs = [
        "left_hand",
        "right_hand",
        "left_lower_leg",
        "right_lower_leg",
        "left_forearm",
        "right_forearm",
        "head",
    ];
    let part = limbs[rng.below(limbs.len() as u64) as usize].to_string();
    let fracture = rng.unit() < 0.02 + 0.15 * frail;
    let area = 300.0 + rng.unit() * 1500.0;
    let inj = if fracture {
        Injury {
            part_key: part,
            mechanism: Mechanism::Fracture,
            ..Default::default()
        }
    } else if rng.unit() < 0.5 {
        Injury {
            part_key: part,
            mechanism: Mechanism::Abrasion,
            area_mm2: area as f32,
            contamination: 0.5,
            ..Default::default()
        }
    } else {
        Injury {
            part_key: part,
            mechanism: Mechanism::Contusion,
            depth_mm: 5.0,
            area_mm2: area as f32,
            ..Default::default()
        }
    };
    injure(sim, who, inj);
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Tissue>("body:Tissue")?;
    sim.component::<Weapon>("body:Weapon")?;
    sim.component::<Supply>("body:Supply")?;
    sim.component::<Uses>("body:Uses")?;
    sim.component::<Wounds>("body:Wounds")?;
    sim.component::<Blood>("body:Blood")?;
    sim.component::<Scars>("body:Scars")?;
    sim.tag::<Wounded>("body:Wounded")?;
    for id in [
        sim.world.component::<Tissue>().id(),
        sim.world.component::<Weapon>().id(),
        sim.world.component::<Supply>().id(),
        sim.world.component::<Uses>().id(),
    ] {
        sim.world
            .entity_from_id(id)
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    }
    sim.observable::<Injured>("body:Injured")?;
    sim.observable::<Healed>("body:Healed")?;
    worldsim_base::carry::add_unusable_hand(sim, hand_unusable);
    let review_kind = sim.on_event("body:wounds", |sim, ev| {
        let who = Ent(ev.subject);
        if wounds(sim, who).is_some_and(|w| w.event == ev.id) && !crate::is_dead(sim, who) {
            review(sim, who);
        }
    })?;
    sim.insert_res(Kinds {
        review: review_kind,
    });

    agency::define(
        sim,
        ActionDef::new("body:tend")
            .form(
                Form::new()
                    .object("patient", &["base:Person"])
                    .slot(Slot::new("with", &["body:Supply"]).optional())
                    .param(
                        "how",
                        ParamKind::Choice {
                            options: ["pressure", "clean", "dress", "splint", "suture"]
                                .map(String::from)
                                .to_vec(),
                        },
                        false,
                    )
                    .param(
                        "wound",
                        ParamKind::Number {
                            unit: String::new(),
                            min: Some(0.0),
                            max: None,
                            default: None,
                        },
                        true,
                    ),
            )
            .validate(tend_validate)
            .duration(
                |_, _, req, _| match req.params.get("how").and_then(|v| v.as_str()) {
                    Some("pressure") => Duration::mins(2),
                    Some("suture") => Duration::mins(20),
                    Some("splint") => Duration::mins(10),
                    _ => Duration::mins(3),
                },
            )
            .effect(tend_effect),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:strike")
            .form(
                Form::new()
                    .object("victim", &["base:Person"])
                    .slot(Slot::new("with", &["body:Weapon"]).optional())
                    .param("part", ParamKind::Text, true),
            )
            .validate(|sim, actor, req| {
                let victim = match req.targets.as_slice() {
                    [v] | [v, _] => *v,
                    _ => {
                        return Err(Refusal::new(
                            "base:bad_request",
                            "expects [victim] or [victim, weapon]",
                        ));
                    }
                };
                if victim == actor || !life::is_person(sim, victim) {
                    return Err(Refusal::new("base:bad_request", "strike someone else"));
                }
                if space::place_of(sim, victim) != space::place_of(sim, actor) {
                    return Err(Refusal::new(
                        "base:not_present",
                        life::display_name(sim, victim),
                    ));
                }
                if let Some(&w) = req.targets.get(1)
                    && !reachable(sim, actor, w)
                {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, w),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::secs(2))
            .effect(strike_effect),
    )?;
    sim.subscribe::<Moved>(|sim, m| maybe_fall(sim, m.who));

    // People bleeding nearby get help: pressure first, then dressing, from anyone with the means.
    decide::add_proposer(sim, |sim, who, out| {
        let Some(here) = space::place_of(sim, who) else {
            return;
        };
        let wounded: Vec<Ent> = people_in(sim, here)
            .into_iter()
            .filter(|p| p.view(&sim.world).has(Wounded::id()))
            .collect();
        if wounded.is_empty() {
            return;
        }
        let supplies = crate::items_near(sim, who, |e| supply(sim, e).is_some());
        for p in wounded {
            let Some(ws) = wounds(sim, p) else { continue };
            if ws.list.is_empty() {
                continue;
            }
            let now = sim.now();
            if ws
                .list
                .iter()
                .any(|w| !w.internal && bleed_rate(w, now) > 0.3)
            {
                out.push(
                    ActionRequest::new("body:tend")
                        .target(p)
                        .param("how", "pressure"),
                );
            }
            for how in ["clean", "dress", "splint", "suture"] {
                for s in &supplies {
                    let req = ActionRequest::new("body:tend")
                        .target(p)
                        .target(*s)
                        .param("how", how);
                    if tend_validate(sim, who, &req).is_ok() {
                        out.push(req);
                        break;
                    }
                }
            }
        }
    });
    decide::add_appraiser(sim, |sim, who, req| {
        if req.action != "body:tend" {
            return 0.0;
        }
        let Some(&patient) = req.targets.first() else {
            return 0.0;
        };
        let Some(ws) = wounds(sim, patient) else {
            return 0.0;
        };
        let now = sim.now();
        let bleeding: f64 = ws.list.iter().map(|w| bleed_rate(w, now)).sum();
        let self_care = if patient == who { 0.2 } else { 0.0 };
        match req.params.get("how").and_then(|v| v.as_str()) {
            Some("pressure") => (bleeding / 3.0).min(2.5) + self_care,
            Some("clean") | Some("dress") => 0.5 + self_care,
            Some("splint") => 1.0,
            Some("suture") => 0.3,
            _ => 0.0,
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bleeding_integrates_to_rate_times_clotting_time() {
        let w = Wound {
            bleed_ml_min: 10.0,
            clot_min: 5.0,
            bleed_at: Time(0),
            ..Default::default()
        };
        let total = bled(&w, Time(0), Time(0) + Duration::hours(10));
        assert!((total - 50.0).abs() < 1e-6, "{total}");
        let half = bled(
            &w,
            Time(0),
            Time(0) + Duration::from_secs_f64(5.0 * 60.0 * 2f64.ln()),
        );
        assert!((half - 25.0).abs() < 1e-3, "{half}");
    }
}
