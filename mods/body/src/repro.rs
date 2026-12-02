//! Reproduction: menstrual cycle, fertility, conception, pregnancy, labor and birth, postpartum, lactation.
//!
//! **Cycle.** From menarche to menopause a uterine body cycles: menses, then ovulation about 14 days before
//! the next period, an egg that lives about a day. Hormonal contraception in the body suppresses ovulation;
//! emergency contraception delays it; pregnancy, recent birth and breastfeeding pause the cycle.
//!
//! **Conception** is mechanistic. Sperm deposited by intercourse ([`inseminate`]) survives in the
//! reproductive tract for up to five days, losing viability as it goes. When an egg is present (at
//! ovulation, or on insemination while one lives) the chance of fertilization is the age-dependent
//! fecundability scaled by the viable sperm. About 30% of conceptions are lost before implantation,
//! unnoticed. Timing, age, contraception and condoms all act through this one path.
//!
//! **Pregnancy** advances week by week: fetal growth (Hadlock's weight curve), amniotic fluid and placenta
//! give the uterine volume, from which the belly's girth, projection and fundal height follow, along with
//! weight gain, bust and ribcage growth; symptoms come and go by trimester; miscarriage and stillbirth are
//! weekly hazards by gestational age and maternal age. Labor starts at a sampled gestational age and runs
//! through its stages; birth creates the child as a new person; blood loss and tears are wounds.

use crate::injury::{Injury, Mechanism};
use crate::measure::{Bump, interp};
use crate::{Condition, Reproductive, Soiled, getter, items_near, role};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::population::{Member, NamePool};
use worldsim_base::{PersonSpec, Refusal, calendar, decide, life, space, spawn_person};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// Body plans that offspring of a body plan may have, with weights. On body plan defs; setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Offspring {
    pub plans: Vec<OffspringPlan>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OffspringPlan {
    pub plan: Ent,
    pub weight: f64,
}

/// Something that absorbs menstrual flow, on item kinds: how many hours one lasts once in place, and whether
/// it goes inside (a tampon, put into the vagina with `base:put`) or is worn in underwear (a pad, put on
/// through the area that dresses people: [`check_pad`], [`wear_pad`], [`remove_pad`]).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct MenstrualProduct {
    pub hours: f32,
    #[serde(default)]
    pub inside: bool,
}

/// On a menstrual product in place: whose it is and since when. A pad with it is worn (a placement); a
/// tampon is carried inside the body as anything put there is.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Absorbing {
    pub by: Ent,
    #[serde(with = "calendar::serde_time")]
    pub since: Time,
}

fn product(sim: &Sim, item: Ent) -> Option<MenstrualProduct> {
    sim.is_alive(item)
        .then(|| item.view(&sim.world).try_cloned::<&MenstrualProduct>())?
}

fn absorbing(sim: &Sim, item: Ent) -> Option<Absorbing> {
    sim.is_alive(item)
        .then(|| item.view(&sim.world).try_cloned::<&Absorbing>())?
}

/// Menstrual products in place on or in `who`, each with whether it still absorbs.
fn in_place(sim: &Sim, who: Ent) -> Vec<(Ent, bool)> {
    let now = sim.now();
    space::contents(sim, who)
        .into_iter()
        .filter_map(|e| {
            let a = absorbing(sim, e).filter(|a| a.by == who)?;
            let p = product(sim, e)?;
            Some((e, a.since + crate::from_hours(p.hours as f64) > now))
        })
        .collect()
}

/// Whether a menstrual product in place on `who` still absorbs.
pub fn protected(sim: &Sim, who: Ent) -> bool {
    in_place(sim, who).iter().any(|(_, fresh)| *fresh)
}

/// Whether `who` has a period and nothing in place that still absorbs it.
pub fn needs_protection(sim: &Sim, who: Ent) -> bool {
    menstruating(sim, who) && !protected(sim, who)
}

/// Menstrual products in place on `who` that have done their time.
pub fn spent(sim: &Sim, who: Ent) -> Vec<Ent> {
    in_place(sim, who)
        .into_iter()
        .filter(|(_, fresh)| !fresh)
        .map(|(e, _)| e)
        .collect()
}

/// Whether `item` is a pad: a menstrual product worn in underwear.
pub fn is_pad(sim: &Sim, item: Ent) -> bool {
    product(sim, item).is_some_and(|p| !p.inside)
}

/// Whom a pad is worn by.
pub fn pad_worn_by(sim: &Sim, item: Ent) -> Option<Ent> {
    absorbing(sim, item)
        .filter(|_| is_pad(sim, item))
        .map(|a| a.by)
}

/// Whether `actor` can put pad `item` in place on `who`: only on oneself, and only once. Whether there is
/// underwear to hold it is for the area that knows what someone wears.
pub fn check_pad(sim: &Sim, actor: Ent, who: Ent, item: Ent) -> Result<(), Refusal> {
    if !is_pad(sim, item) {
        return Err(Refusal::new(
            "body:not_a_pad",
            life::display_name(sim, item),
        ));
    }
    if who != actor {
        return Err(Refusal::new(
            "body:only_oneself",
            life::display_name(sim, who),
        ));
    }
    if absorbing(sim, item).is_some() {
        return Err(Refusal::new("body:used", life::display_name(sim, item)));
    }
    if !crate::reachable(sim, actor, item) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, item),
        ));
    }
    if vagina(sim, who).is_none() {
        return Err(Refusal::new("body:anatomy", "vulva"));
    }
    Ok(())
}

/// The part of `who`'s body with a vagina, if they have one.
fn vagina(sim: &Sim, who: Ent) -> Option<Ent> {
    let body = who
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()?;
    body.parts.into_iter().find(|p| {
        worldsim_base::carry::cavity_of(sim, *p).is_some_and(|(_, c)| c.feature == "vagina")
    })
}

pub fn wear_pad(sim: &mut Sim, who: Ent, item: Ent) {
    let since = sim.now();
    item.view(&sim.world).set(Absorbing { by: who, since });
    space::put_in(sim, item, who);
    crate::basics::mark_hands(sim, who);
}

/// Takes off a pad. A pad that has been worn is thrown away.
pub fn remove_pad(sim: &mut Sim, item: Ent) {
    if pad_worn_by(sim, item).is_some() {
        sim.delete(item);
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    None,
    /// Combined pill: works through the drug in the body, so missed pills matter.
    Pill,
    CopperIud,
    HormonalIud,
    Implant,
    Sterilized,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Contraception {
    pub method: Method,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Cycle {
    #[serde(with = "calendar::serde_time")]
    pub menarche: Time,
    #[serde(with = "calendar::serde_time")]
    pub menopause: Time,
    /// This person's typical cycle length.
    pub mean_days: f64,
    #[serde(with = "calendar::serde_time")]
    pub start: Time,
    #[serde(with = "calendar::serde_time")]
    pub menses_end: Time,
    #[serde(with = "calendar::serde_time")]
    pub ovulation: Time,
    pub ovulated: bool,
    /// The egg can be fertilized until then.
    #[serde(with = "calendar::serde_time")]
    pub egg_until: Time,
    #[serde(with = "calendar::serde_time")]
    pub next_start: Time,
    /// Cycling is paused until then (after birth, while breastfeeding).
    #[serde(with = "calendar::serde_time")]
    pub paused_until: Time,

    #[serde(with = "calendar::serde_time")]
    pub soil_at: Time,
    /// How bad this person's period cramps are: 0 to 1.
    pub cramps: f32,
    #[serde(default)]
    pub event: EventId,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Deposit {
    pub from: Ent,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    /// Motile sperm, millions.
    pub millions: f64,
}

/// Sperm in the reproductive tract. Sexual state: guarded by the minor/adult invariant.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sperm {
    pub deposits: Vec<Deposit>,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Seminal {
    #[serde(with = "calendar::serde_time")]
    pub last_ejaculation: Time,
    /// Typical motile count after a few days' abstinence, millions.
    pub capacity: f64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Fetus {
    pub plan: Ent,
    /// Growth relative to the median.
    pub growth: f64,
    pub alive: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Labor {
    /// 1 latent, 2 active, 3 pushing, 4 placenta.
    pub stage: u8,
    #[serde(with = "calendar::serde_time")]
    pub started: Time,
    #[serde(with = "calendar::serde_time")]
    pub stage_ends: Time,
    pub born: u8,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pregnancy {
    #[serde(with = "calendar::serde_time")]
    pub conceived: Time,
    /// Ent::NONE when not known (invented from a coarse population).
    pub father: Ent,
    pub fetuses: Vec<Fetus>,
    pub implanted: bool,
    /// The pregnant person knows.
    pub known: bool,
    #[serde(with = "calendar::serde_time")]
    pub labor_at: Time,
    #[serde(default)]
    pub labor: Option<Labor>,
    /// How badly this pregnancy brings nausea: 0 to 1.
    pub nausea: f32,
    #[serde(default)]
    pub event: EventId,
}

/// After a birth: what the body is still carrying of the pregnancy, and breastfeeding.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Postpartum {
    #[serde(with = "calendar::serde_time")]
    pub birth: Time,
    pub abdomen_mm: f64,
    pub waist_mm: f64,
    pub projection_mm: f64,
    pub hips_mm: f64,
    pub mass_g: f64,
    #[serde(with = "calendar::serde_time")]
    pub breastfeeding_until: Time,
    #[serde(with = "calendar::serde_time")]
    pub lochia_until: Time,
    #[serde(default)]
    pub event: EventId,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Obstetric {
    pub pregnancies: u32,
    pub births: u32,
    pub losses: u32,
}

getter!(pub fn cycle -> Cycle);
getter!(pub fn pregnancy -> Pregnancy);
getter!(pub fn postpartum -> Postpartum);
getter!(pub fn obstetric -> Obstetric);
getter!(pub fn contraception -> Contraception);
getter!(pub fn sperm -> Sperm);
getter!(pub fn seminal -> Seminal);

#[derive(Serialize, Clone, Debug)]
pub struct Conceived {
    pub who: Ent,
    pub father: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct PregnancyNoticed {
    pub who: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct PregnancyLost {
    pub who: Ent,
    pub weeks: f32,
}

#[derive(Serialize, Clone, Debug)]
pub struct LaborStarted {
    pub who: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct PeriodStarted {
    pub who: Ent,
}

// ----- tables -------------------------------------------------------------------------------------------

/// Chance a cycle with ample, well-timed sperm leads to fertilization, by age.
const FECUNDABILITY: [(f64, f64); 9] = [
    (18.0, 0.5),
    (30.0, 0.5),
    (35.0, 0.42),
    (38.0, 0.3),
    (40.0, 0.2),
    (43.0, 0.08),
    (45.0, 0.03),
    (48.0, 0.005),
    (52.0, 0.0),
];
/// Chance a recognised pregnancy ends in miscarriage, by maternal age (Magnus et al., BMJ 2019).
const MISCARRIAGE: [(f64, f64); 7] = [
    (18.0, 0.11),
    (25.0, 0.10),
    (30.0, 0.11),
    (35.0, 0.17),
    (40.0, 0.33),
    (45.0, 0.55),
    (50.0, 0.7),
];
/// Share of all miscarriages falling in each gestational week, weeks 5–20.
const LOSS_WEEKS: [(u32, f64); 16] = [
    (5, 0.12),
    (6, 0.12),
    (7, 0.12),
    (8, 0.12),
    (9, 0.08),
    (10, 0.08),
    (11, 0.08),
    (12, 0.08),
    (13, 0.03),
    (14, 0.03),
    (15, 0.03),
    (16, 0.03),
    (17, 0.02),
    (18, 0.02),
    (19, 0.02),
    (20, 0.02),
];
const STILLBIRTH_PER_WEEK: f64 = 0.0002;
pub const PREIMPLANTATION_LOSS: f64 = 0.3;

pub fn fecundability(age: f64) -> f64 {
    interp(&FECUNDABILITY, age)
}

pub fn miscarriage_risk(age: f64) -> f64 {
    interp(&MISCARRIAGE, age)
}

/// Weekly hazard of pregnancy loss at gestational week `ga`.
pub fn loss_hazard(age: f64, ga: u32) -> f64 {
    let total = miscarriage_risk(age);
    match LOSS_WEEKS.iter().find(|(w, _)| *w == ga) {
        Some((_, share)) => {
            // Convert a share of the total risk into a conditional weekly hazard.
            let before: f64 = LOSS_WEEKS
                .iter()
                .filter(|(w, _)| *w < ga)
                .map(|(_, s)| s)
                .sum();
            (total * share / (1.0 - total * before).max(1e-6)).min(1.0)
        }
        None if ga > 20 => STILLBIRTH_PER_WEEK,
        None => 0.0,
    }
}

/// Gestational age (weeks from the last period, as obstetrics counts) of a pregnancy at `t`.
pub fn gestational_weeks(p: &Pregnancy, t: Time) -> f64 {
    crate::days(t - p.conceived) / 7.0 + 2.0
}

/// Estimated fetal weight in grams at gestational age `ga` weeks (Hadlock 1991).
pub fn fetal_weight_g(ga: f64) -> f64 {
    if ga < 8.0 {
        return 0.0;
    }
    let w = (0.578 + 0.332 * ga - 0.00354 * ga * ga).exp();
    if ga < 12.0 { w * (ga - 8.0) / 4.0 } else { w }
}

const AMNIOTIC_ML: [(f64, f64); 8] = [
    (8.0, 0.0),
    (10.0, 30.0),
    (16.0, 200.0),
    (20.0, 400.0),
    (28.0, 800.0),
    (34.0, 900.0),
    (40.0, 700.0),
    (42.0, 500.0),
];
/// Volume of a non-pregnant uterus, ml.
const UTERUS_ML: f64 = 80.0;

/// The pregnancy's contribution to measurements at `t`.
pub fn pregnancy_bump(p: &Pregnancy, t: Time) -> Bump {
    if !p.implanted {
        return Bump::default();
    }
    let ga = gestational_weeks(p, t).min(43.0);
    let n = p.fetuses.len().max(1) as f64;
    let fetal: f64 = p
        .fetuses
        .iter()
        .map(|f| fetal_weight_g(ga) * f.growth)
        .sum();
    let fluid = interp(&AMNIOTIC_ML, ga) * (1.0 + 0.5 * (n - 1.0));
    let placenta = fetal * 0.17;
    let volume = UTERUS_ML + fetal + fluid + placenta;
    let c = volume.cbrt() - UTERUS_ML.cbrt();
    let progress = ((ga - 8.0) / 32.0).clamp(0.0, 1.0);
    let fundal = if ga < 12.0 {
        0.0
    } else if ga < 20.0 {
        (ga - 12.0) * 25.0
    } else {
        ga * 10.0 - if ga > 38.0 { 15.0 } else { 0.0 }
    } * (1.0 + 0.15 * (n - 1.0));
    Bump {
        abdomen_mm: 24.0 * c,
        waist_mm: 18.0 * c,
        hips_mm: 30.0 * progress,
        chest_mm: 30.0 * ((ga - 4.0) / 8.0).clamp(0.0, 1.0) + 25.0 * progress,
        underbust_mm: 45.0 * ((ga - 16.0) / 20.0).clamp(0.0, 1.0),
        thigh_mm: 20.0 * progress,
        projection_mm: 11.5 * c,
        fundal_mm: fundal,
        mass_g: fetal + fluid + placenta + 7000.0 * progress * (0.8 + 0.2 * n),
    }
}

/// What reproduction adds to measurements at `t`: pregnancy, what remains after a birth, lactation.
pub fn bump(sim: &Sim, who: Ent, t: Time) -> Bump {
    let mut b = pregnancy(sim, who)
        .map(|p| pregnancy_bump(&p, t))
        .unwrap_or_default();
    if let Some(pp) = postpartum(sim, who) {
        let days = crate::days(t - pp.birth);
        // Most of the belly goes within weeks as the uterus shrinks; some stays for months.
        let r = 0.85 * (-days / 12.0).exp() + 0.15 * (-days / 150.0).exp();
        b.abdomen_mm += pp.abdomen_mm * r;
        b.waist_mm += pp.waist_mm * r;
        b.projection_mm += pp.projection_mm * (-days / 10.0).exp();
        b.hips_mm += pp.hips_mm * (-days / 200.0).exp();
        b.mass_g += pp.mass_g * (0.6 * (-days / 10.0).exp() + 0.4 * (-days / 180.0).exp());
        if t < pp.breastfeeding_until {
            b.chest_mm += 60.0;
            b.mass_g += 500.0;
        }
    }
    b
}

/// Bladder capacity factor: the growing uterus presses on the bladder early and late in pregnancy.
pub fn bladder_factor(sim: &Sim, who: Ent) -> f64 {
    let Some(p) = pregnancy(sim, who) else {
        return 1.0;
    };
    if !p.implanted {
        return 1.0;
    }
    let ga = gestational_weeks(&p, sim.now());
    if ga < 14.0 {
        0.85
    } else if ga < 28.0 {
        0.95
    } else {
        0.95 - 0.4 * ((ga - 28.0) / 12.0).min(1.0)
    }
}

// ----- cycle -----------------------------------------------------------------------------------------

fn new_cycle(sim: &mut Sim, c: &mut Cycle, start: Time, age: f64) {
    let rng = crate::rng(sim);
    // Cycles are irregular in the first years after menarche and before menopause.
    let irregular = if age < 16.0 || age > 45.0 { 4.0 } else { 1.8 };
    let len = (c.mean_days + irregular * rng.normal()).clamp(21.0, 45.0);
    let menses = (5.0 + rng.normal()).clamp(3.0, 8.0);
    let luteal = (14.0 + rng.normal()).clamp(10.0, 17.0);
    c.start = start;
    c.menses_end = start + crate::from_days(menses);
    c.ovulation = start + crate::from_days((len - luteal).max(menses + 1.0));
    c.ovulated = false;
    c.egg_until = c.ovulation;
    c.next_start = start + crate::from_days(len);
    c.soil_at = start;
}

/// Ovulation suppressed by hormonal contraception now in the body, or a hormonal device.
fn suppressed(sim: &mut Sim, who: Ent) -> bool {
    match contraception(sim, who).map(|c| c.method) {
        Some(Method::Implant) => true,
        // A levonorgestrel IUD stops ovulation in about half of cycles; it works mainly locally.
        Some(Method::HormonalIud) => crate::rng(sim).unit() < 0.5,
        _ => crate::pharma::effect(sim, who, crate::pharma::EffectKind::Contraceptive, None) > 0.5,
    }
}

/// Ovulation (or its suppression or postponement); writes the cycle, then tries fertilization.
fn ovulate(sim: &mut Sim, who: Ent, mut c: Cycle) {
    c.ovulated = true;
    if suppressed(sim, who) {
        c.egg_until = c.ovulation;
    } else if crate::pharma::effect(
        sim,
        who,
        crate::pharma::EffectKind::EmergencyContraceptive,
        None,
    ) > 0.3
    {
        // Postponed past the life of the sperm already there.
        c.ovulated = false;
        c.ovulation = sim.now() + Duration::days(5);
        c.next_start = c.next_start.max(c.ovulation + Duration::days(12));
    } else {
        c.egg_until = sim.now() + Duration::hours(24);
    }
    let released = c.egg_until > c.ovulation;
    who.view(&sim.world).set(c);
    if released {
        try_fertilize(sim, who);
    }
}

/// Viable sperm (millions) at `t`, by donor.
fn viable(s: &Sperm, t: Time) -> Vec<(Ent, f64)> {
    let mut out: Vec<(Ent, f64)> = Vec::new();
    for d in &s.deposits {
        let h = crate::hours(t - d.at);
        if !(0.0..120.0).contains(&h) {
            continue;
        }
        let v = d.millions * (-h / 36.0).exp();
        match out.iter_mut().find(|(e, _)| *e == d.from) {
            Some((_, m)) => *m += v,
            None => out.push((d.from, v)),
        }
    }
    out
}

fn try_fertilize(sim: &mut Sim, who: Ent) {
    let Some(c) = cycle(sim, who) else { return };
    let now = sim.now();
    if pregnancy(sim, who).is_some()
        || now > c.egg_until
        || c.egg_until <= c.ovulation
        || !c.ovulated
    {
        return;
    }
    let Some(s) = sperm(sim, who) else { return };
    let v = viable(&s, now);
    let total: f64 = v.iter().map(|(_, m)| m).sum();
    if total <= 0.0 {
        return;
    }
    let age = crate::age(sim, who).unwrap_or(30.0);
    let device = match contraception(sim, who).map(|c| c.method) {
        Some(Method::CopperIud) => 0.008,
        Some(Method::HormonalIud) => 0.01,
        Some(Method::Sterilized) => 0.0,
        _ => 1.0,
    };
    let p = fecundability(age) * (1.0 - (-total / 30.0).exp()) * device;
    let rng = crate::rng(sim);
    if rng.unit() >= p {
        return;
    }
    // The father is drawn by share of viable sperm.
    let mut pick = rng.unit() * total;
    let mut father = v[0].0;
    for (f, m) in &v {
        if pick < *m {
            father = *f;
            break;
        }
        pick -= m;
    }
    conceive(sim, who, father, now);
    let mut c = c;
    c.egg_until = now;
    who.view(&sim.world).set(c);
}

/// Starts a pregnancy (before implantation).
pub fn conceive(sim: &mut Sim, who: Ent, father: Ent, at: Time) {
    let plan = who
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()
        .map(|b| b.plan)
        .unwrap_or_default();
    let offspring = plan
        .view(&sim.world)
        .try_cloned::<&Offspring>()
        .unwrap_or_default();
    let age = crate::age(sim, who).unwrap_or(30.0);
    let rng = crate::rng(sim);
    let twins = rng.unit() < 0.004 + 0.01 * if age > 35.0 { 1.6 } else { 1.0 };
    let pick_plan = |rng: &mut worldsim_base::rng::Rng| {
        let total: f64 = offspring.plans.iter().map(|p| p.weight).sum();
        let mut x = rng.unit() * total;
        for p in &offspring.plans {
            if x < p.weight {
                return p.plan;
            }
            x -= p.weight;
        }
        plan
    };
    let first = pick_plan(rng);
    let mut fetuses = vec![Fetus {
        plan: first,
        growth: (1.0 + 0.11 * rng.normal()).clamp(0.6, 1.4),
        alive: true,
    }];
    if twins {
        let identical = rng.unit() < 0.3;
        fetuses.push(Fetus {
            plan: if identical { first } else { pick_plan(rng) },
            growth: (0.95 + 0.11 * rng.normal()).clamp(0.6, 1.3),
            alive: true,
        });
    }
    // Labor onset from conception: term around 38 weeks (266 days), earlier for twins, with a
    // preterm tail.
    let days = if rng.unit() < 0.09 {
        (238.0 + 18.0 * rng.normal()).clamp(150.0, 255.0)
    } else {
        (268.0 + 8.5 * rng.normal()).clamp(240.0, 296.0)
    } - if twins { 20.0 } else { 0.0 };
    let nausea = (0.45 + 0.3 * rng.normal()).clamp(0.0, 1.0) as f32;
    let p = Pregnancy {
        conceived: at,
        father,
        fetuses,
        implanted: false,
        known: false,
        labor_at: at + crate::from_days(days),
        labor: None,
        nausea,
        event: EventId::default(),
    };
    who.view(&sim.world).set(p);
    let mut ob = obstetric(sim, who).unwrap_or_default();
    ob.pregnancies += 1;
    who.view(&sim.world).set(ob);
    sim.emit(Conceived { who, father });
    let kind = sim.res::<Kinds>().pregnancy;
    let ev = sim.schedule(at + Duration::days(9), kind, who, 0);
    if let Some(mut p) = pregnancy(sim, who) {
        p.event = ev;
        who.view(&sim.world).set(p);
    }
}

/// Sperm deposited in `who` by `from` (called by vaginal intercourse without an intact condom).
pub fn inseminate(sim: &mut Sim, who: Ent, from: Ent) {
    if role(sim, who) != Some(Reproductive::Uterine) {
        return;
    }
    let millions = ejaculate(sim, from);
    if millions <= 0.0 {
        return;
    }
    let now = sim.now();
    let mut s = sperm(sim, who).unwrap_or_default();
    s.deposits.retain(|d| crate::hours(now - d.at) < 120.0);
    s.deposits.push(Deposit {
        from,
        at: now,
        millions,
    });
    who.view(&sim.world).set(s);
    try_fertilize(sim, who);
}

/// An ejaculation by `who`; returns motile sperm in millions (0 after vasectomy).
pub fn ejaculate(sim: &mut Sim, who: Ent) -> f64 {
    let Some(mut s) = seminal(sim, who) else {
        return 0.0;
    };
    let now = sim.now();
    let days = crate::days(now - s.last_ejaculation);
    s.last_ejaculation = now;
    who.view(&sim.world).set(s);
    if contraception(sim, who).is_some_and(|c| c.method == Method::Sterilized) {
        return 0.0;
    }
    let age = crate::age(sim, who).unwrap_or(30.0);
    let age_f = (1.0 - (age - 35.0).max(0.0) * 0.015).max(0.3);
    let fever = crate::condition(sim, who)
        .map(|c| c.temperature_c > 38.3)
        .unwrap_or(false);
    s.capacity * (1.0 - (-days / 1.5).exp()) * age_f * if fever { 0.5 } else { 1.0 }
}

fn cycle_tick(sim: &mut Sim, who: Ent) {
    let Some(mut c) = cycle(sim, who) else { return };
    let now = sim.now();
    let age = crate::age(sim, who).unwrap_or(30.0);
    let pregnant = pregnancy(sim, who).is_some_and(|p| p.implanted);
    let mut started = false;
    if now >= c.menarche && now < c.menopause && !pregnant && now >= c.paused_until {
        if now >= c.next_start || c.next_start <= c.menarche {
            let start = if c.next_start > c.menarche && now - c.next_start < Duration::days(2) {
                c.next_start
            } else {
                now
            };
            new_cycle(sim, &mut c, start, age);
            started = true;
        }
        if !c.ovulated && now >= c.ovulation {
            ovulate(sim, who, c);
            let Some(after) = cycle(sim, who) else { return };
            c = after;
        }
        if now < c.menses_end && now >= c.soil_at {
            if !protected(sim, who) {
                sim.emit(Soiled {
                    who,
                    what: "menstrual_blood".into(),
                    amount_ml: 8.0,
                    part: Some("genitals".into()),
                });
                crate::basics::soil(sim, who, 0.05, 0.0);
            }
            c.soil_at = now + Duration::hours(6);
        }
    }
    sim.cancel(c.event);
    let candidates = [
        c.menarche,
        c.menopause,
        c.paused_until,
        c.menses_end,
        if c.ovulated { Time::MAX } else { c.ovulation },
        c.next_start,
        if now < c.menses_end {
            c.soil_at
        } else {
            Time::MAX
        },
    ];
    let next = candidates.into_iter().filter(|t| *t > now).min();
    c.event = match next {
        Some(t) if !pregnant => {
            let kind = sim.res::<Kinds>().cycle;
            sim.schedule(t, kind, who, 0)
        }
        _ => EventId::default(),
    };
    who.view(&sim.world).set(c);
    if started {
        sim.emit(PeriodStarted { who });
    }
    crate::refresh(sim, who);
}

pub fn menstruating(sim: &Sim, who: Ent) -> bool {
    let now = sim.now();
    cycle(sim, who).is_some_and(|c| {
        now >= c.start
            && now < c.menses_end
            && now >= c.menarche
            && now < c.menopause
            && now >= c.paused_until
    }) && pregnancy(sim, who).is_none_or(|p| !p.implanted)
}

// ----- pregnancy events ---------------------------------------------------------------------------------

fn pregnancy_tick(sim: &mut Sim, who: Ent) {
    let Some(mut p) = pregnancy(sim, who) else {
        return;
    };
    let now = sim.now();
    let age = crate::age(sim, who).unwrap_or(30.0);
    if !p.implanted {
        if crate::rng(sim).unit() < PREIMPLANTATION_LOSS {
            who.view(&sim.world).remove(Pregnancy::id());
            let mut ob = obstetric(sim, who).unwrap_or_default();
            ob.pregnancies = ob.pregnancies.saturating_sub(1);
            who.view(&sim.world).set(ob);
            return;
        }
        p.implanted = true;
        if let Some(c) = cycle(sim, who) {
            sim.cancel(c.event);
        }
    } else if p.labor.is_none() && now >= p.labor_at {
        return start_labor(sim, who, p);
    } else if p.labor.is_none() {
        let ga = gestational_weeks(&p, now).floor() as u32;
        if crate::rng(sim).unit() < loss_hazard(age, ga) {
            return lose(sim, who, p);
        }
        if !p.known && ga >= 5 && crate::rng(sim).unit() < 0.35 + 0.1 * (ga as f64 - 5.0) {
            p.known = true;
            sim.emit(PregnancyNoticed { who });
        }
    }
    let next = (now + Duration::days(7)).min(p.labor_at.max(now + Duration::mins(1)));
    let kind = sim.res::<Kinds>().pregnancy;
    p.event = sim.schedule(next, kind, who, 0);
    who.view(&sim.world).set(p);
    crate::measure::update(sim, who);
    crate::basics::update(sim, who);
    crate::refresh(sim, who);
}

fn lose(sim: &mut Sim, who: Ent, p: Pregnancy) {
    let now = sim.now();
    let weeks = gestational_weeks(&p, now) as f32;
    who.view(&sim.world).remove(Pregnancy::id());
    let mut ob = obstetric(sim, who).unwrap_or_default();
    ob.losses += 1;
    who.view(&sim.world).set(ob);
    crate::injury::injure(
        sim,
        who,
        Injury {
            part_key: "pelvis".into(),
            mechanism: Mechanism::Obstetric,
            bleed_ml_min: Some(1.0 + weeks as f64 * 0.15),
            ..Default::default()
        },
    );
    sim.emit(Soiled {
        who,
        what: "blood".into(),
        amount_ml: 50.0 + weeks * 10.0,
        part: Some("genitals".into()),
    });
    if weeks > 14.0 {
        after_birth(sim, who, &p, false);
    } else if let Some(mut c) = cycle(sim, who) {
        c.paused_until = now + crate::from_days(28.0 + 7.0 * crate::rng(sim).unit());
        who.view(&sim.world).set(c);
        cycle_tick(sim, who);
    }
    sim.emit(PregnancyLost { who, weeks });
    crate::measure::update(sim, who);
    crate::refresh(sim, who);
}

fn start_labor(sim: &mut Sim, who: Ent, mut p: Pregnancy) {
    let now = sim.now();
    let first = obstetric(sim, who).is_none_or(|o| o.births == 0);
    let latent = if first { 8.0 } else { 5.0 } * (0.3 * crate::rng(sim).normal()).exp();
    p.labor = Some(Labor {
        stage: 1,
        started: now,
        stage_ends: now + crate::from_hours(latent),
        born: 0,
    });
    who.view(&sim.world).set(p);
    sim.emit(LaborStarted { who });
    labor_schedule(sim, who);
    agency::interrupt(sim, who);
    crate::refresh(sim, who);
    agency::rouse(sim, who);
}

fn labor_schedule(sim: &mut Sim, who: Ent) {
    let Some(mut p) = pregnancy(sim, who) else {
        return;
    };
    let Some(l) = p.labor else { return };
    sim.cancel(p.event);
    let kind = sim.res::<Kinds>().pregnancy;
    p.event = sim.schedule(l.stage_ends, kind, who, 1);
    who.view(&sim.world).set(p);
}

fn labor_tick(sim: &mut Sim, who: Ent) {
    let Some(mut p) = pregnancy(sim, who) else {
        return;
    };
    let Some(mut l) = p.labor else { return };
    let now = sim.now();
    let first = obstetric(sim, who).is_none_or(|o| o.births == 0);
    let rng = crate::rng(sim);
    match l.stage {
        1 => {
            l.stage = 2;
            l.stage_ends =
                now + crate::from_hours(if first { 5.0 } else { 3.0 } * (0.3 * rng.normal()).exp());
        }
        2 => {
            l.stage = 3;
            l.stage_ends = now
                + crate::from_hours(if first { 1.0 } else { 0.35 } * (0.4 * rng.normal()).exp());
        }
        3 => {
            let i = l.born as usize;
            if let Some(f) = p.fetuses.get(i).copied() {
                let ga = gestational_weeks(&p, now);
                if f.alive {
                    deliver(sim, who, &p, f, ga);
                } else {
                    sim.emit(PregnancyLost {
                        who,
                        weeks: ga as f32,
                    });
                }
                l.born += 1;
            }
            if (l.born as usize) < p.fetuses.len() {
                l.stage_ends = now + Duration::mins(15);
            } else {
                l.stage = 4;
                l.stage_ends = now + Duration::mins(15);
                tear_and_bleed(sim, who, first);
            }
        }
        _ => {
            who.view(&sim.world).remove(Pregnancy::id());
            after_birth(sim, who, &p, true);
            crate::measure::update(sim, who);
            crate::basics::update(sim, who);
            crate::refresh(sim, who);
            agency::rouse(sim, who);
            return;
        }
    }
    p.labor = Some(l);
    who.view(&sim.world).set(p);
    labor_schedule(sim, who);
    crate::refresh(sim, who);
}

fn tear_and_bleed(sim: &mut Sim, who: Ent, first: bool) {
    let rng = crate::rng(sim);
    let tear = rng.unit() < if first { 0.85 } else { 0.6 };
    let depth = (6.0 + 6.0 * rng.normal()).clamp(2.0, 30.0) as f32;
    let hemorrhage = rng.unit() < 0.04;
    let rate = if hemorrhage {
        45.0 + 25.0 * rng.unit()
    } else {
        12.0 + 6.0 * rng.normal().abs()
    };
    if tear {
        crate::injury::injure(
            sim,
            who,
            Injury {
                part_key: "genitals".into(),
                feature: Some("vaginal_opening".into()),
                mechanism: Mechanism::Tear,
                length_mm: depth * 2.0,
                depth_mm: depth,
                ..Default::default()
            },
        );
    }
    crate::injury::injure(
        sim,
        who,
        Injury {
            part_key: "pelvis".into(),
            mechanism: Mechanism::Obstetric,
            bleed_ml_min: Some(rate),
            ..Default::default()
        },
    );
}

fn deliver(sim: &mut Sim, mother: Ent, p: &Pregnancy, f: Fetus, ga: f64) {
    let Some(place) = space::place_of(sim, mother) else {
        return;
    };
    let now = sim.now();
    let pool = sim.world.try_cloned::<&NamePool>().unwrap_or_default();
    let rng = crate::rng(sim);
    let given = pool
        .given
        .iter()
        .find(|g| g.plan == f.plan)
        .and_then(|g| rng.pick(&g.names).cloned())
        .unwrap_or_default();
    let family = mother
        .view(&sim.world)
        .try_cloned::<&life::PersonName>()
        .map(|n| n.family)
        .unwrap_or_default();
    let birth_mass = (fetal_weight_g(ga) * f.growth).max(400.0);
    let child = spawn_person(
        sim,
        PersonSpec {
            name: life::PersonName { given, family },
            born: now,
            plan: f.plan,
            place,
        },
    );
    if let Some(mut fr) = crate::measure::frame(sim, child) {
        fr.birth_mass_g = Some(birth_mass as u32);
        child.view(&sim.world).set(fr);
        crate::measure::update(sim, child);
    }
    if let Some(m) = mother.view(&sim.world).try_cloned::<&Member>() {
        let year = calendar::to_civil(now).year as i32;
        let mut slot = 0;
        sim.world
            .each_entity::<(&Member, &worldsim_base::body::Body, &life::Born)>(
                |_, (mm, b, born)| {
                    if mm.population == m.population
                        && b.plan == f.plan
                        && calendar::to_civil(born.at).year as i32 == year
                    {
                        slot += 1;
                    }
                },
            );
        child.view(&sim.world).set(Member {
            population: m.population,
            slot: slot.max(1) - 1,
        });
    }
    // Very preterm babies die more often in their first weeks.
    let neonatal = if ga < 26.0 {
        0.4
    } else if ga < 30.0 {
        0.1
    } else if ga < 34.0 {
        0.02
    } else {
        0.001
    };
    if crate::rng(sim).unit() < neonatal
        && let Some(mut m) = crate::mortality(sim, child)
    {
        sim.cancel(m.event);
        let due = now + crate::from_days(crate::rng(sim).unit() * 21.0);
        let kind = sim.res::<crate::Kinds>().mortality;
        m.event = sim.schedule(due, kind, child, 0);
        m.due = due;
        child.view(&sim.world).set(m);
    }
    crate::disease::vertical(sim, mother, child);
    let mut ob = obstetric(sim, mother).unwrap_or_default();
    ob.births += 1;
    mother.view(&sim.world).set(ob);
    sim.emit(life::Birth {
        child,
        mother,
        father: Some(p.father).filter(|f| !f.is_none()),
    });
}

fn after_birth(sim: &mut Sim, who: Ent, p: &Pregnancy, live: bool) {
    let now = sim.now();
    let b = pregnancy_bump(p, now);
    let fetal: f64 = p
        .fetuses
        .iter()
        .map(|f| fetal_weight_g(gestational_weeks(p, now)) * f.growth)
        .sum();
    let rng = crate::rng(sim);
    let breastfeeds = live && rng.unit() < 0.8;
    let months = if breastfeeds {
        (-6.0 * rng.unit().max(1e-9).ln()).min(30.0)
    } else {
        0.0
    };
    let pp = Postpartum {
        birth: now,
        abdomen_mm: b.abdomen_mm * 0.75,
        waist_mm: b.waist_mm * 0.75,
        projection_mm: b.projection_mm * 0.6,
        hips_mm: b.hips_mm,
        mass_g: (b.mass_g - fetal * 1.4 - 800.0).max(0.0),
        breastfeeding_until: now + crate::from_days(months * 30.4),
        lochia_until: now + crate::from_days(35.0 + 7.0 * rng.normal()),
        event: EventId::default(),
    };
    // Breastfeeding delays the return of cycles (lactational amenorrhoea).
    let resume = if breastfeeds {
        (months * 30.4).min(150.0 + 60.0 * rng.normal()).max(40.0)
    } else {
        45.0 + 15.0 * rng.unit()
    };
    who.view(&sim.world).set(pp);
    if let Some(mut c) = cycle(sim, who) {
        c.paused_until = now + crate::from_days(resume);
        c.next_start = c.paused_until;
        who.view(&sim.world).set(c);
    }
    postpartum_tick(sim, who);
    cycle_tick(sim, who);
}

fn postpartum_tick(sim: &mut Sim, who: Ent) {
    let Some(mut pp) = postpartum(sim, who) else {
        return;
    };
    let now = sim.now();
    sim.cancel(pp.event);
    if now < pp.lochia_until {
        sim.emit(Soiled {
            who,
            what: "blood".into(),
            amount_ml: 15.0,
            part: Some("genitals".into()),
        });
    }
    crate::measure::update(sim, who);
    let days = crate::days(now - pp.birth);
    if days > 400.0 && now >= pp.breastfeeding_until {
        who.view(&sim.world).remove(Postpartum::id());
        crate::measure::update(sim, who);
        return;
    }
    let step = if days < 42.0 {
        Duration::days(1)
    } else {
        Duration::days(14)
    };
    let kind = sim.res::<Kinds>().postpartum;
    pp.event = sim.schedule_in(step, kind, who, 0);
    who.view(&sim.world).set(pp);
}

/// Actions allowed during labor: by stage, fewer and fewer.
pub(crate) fn allowed_in_labor(sim: &Sim, who: Ent, req: &ActionRequest) -> bool {
    let stage = pregnancy(sim, who)
        .and_then(|p| p.labor)
        .map(|l| l.stage)
        .unwrap_or(0);
    match req.kind() {
        "base:wait" | "base:speak" => true,
        "base:go" | "body:pee" | "body:poop" | "body:consume" | "body:wash" => stage <= 1,
        _ => stage == 0,
    }
}

pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let now = sim.now();
    if let Some(p) = pregnancy(sim, who).filter(|p| p.implanted) {
        let ga = gestational_weeks(&p, now);
        c.pregnant_weeks = Some(ga as f32);
        // Nausea peaks around week 9 and is mostly gone by 16.
        let nausea = p.nausea * (-((ga - 9.0) / 3.0).powi(2)).exp() as f32;
        c.raise("nausea", nausea);
        c.nausea = c.nausea.max(nausea);
        let tired = if ga < 14.0 {
            0.35
        } else if ga > 32.0 {
            0.3
        } else {
            0.1
        };
        c.raise("fatigue", tired);
        c.malaise += tired * 0.6;
        if ga < 12.0 {
            c.raise("breast_tenderness", 0.4);
        }
        if ga > 18.0 {
            c.raise("fetal_movement", ((ga - 18.0) / 10.0).min(1.0) as f32);
        }
        if ga > 28.0 {
            let late = ((ga - 28.0) / 12.0).min(1.0) as f32;
            c.raise("back_pain", late * 0.5);
            c.add_pain(late * 0.15);
            c.mobility *= 1.0 - late * 0.25;
        }
        if let Some(l) = p.labor {
            c.in_labor = true;
            let (pain, name) = match l.stage {
                1 => (0.4, "contractions"),
                2 => (0.8, "contractions"),
                3 => (0.92, "pushing"),
                _ => (0.3, "contractions"),
            };
            c.raise(name, pain);
            c.add_pain(pain);
            c.mobility *= if l.stage == 1 { 0.7 } else { 0.1 };
        }
    }
    if menstruating(sim, who)
        && let Some(cy) = cycle(sim, who)
    {
        c.menstruating = true;
        let day = crate::days(now - cy.start);
        let cramps = cy.cramps * (1.0 - day / 3.0).max(0.0) as f32;
        c.raise("cramps", cramps);
        c.add_pain(cramps * 0.6);
    }
    if let Some(pp) = postpartum(sim, who) {
        let days = crate::days(now - pp.birth);
        if days < 42.0 {
            c.malaise += (0.4 * (1.0 - days / 42.0)) as f32;
        }
        if now < pp.breastfeeding_until {
            c.raise("lactating", 1.0);
        }
    }
}

// ----- setup -------------------------------------------------------------------------------------------

/// Samples this person's reproductive life. Sexual state (drive, arousal) is not here: see [`crate::sex`].
pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    let Some(born) = life::born(sim, who) else {
        return;
    };
    match role(sim, who) {
        Some(Reproductive::Uterine) if cycle(sim, who).is_none() => {
            let mut keyed = crate::person_rng(sim, who, 3);
            let rng = &mut keyed;
            let menarche_age = (12.5 + 1.2 * rng.normal()).clamp(9.0, 16.5);
            let menopause_age = (51.0 + 3.8 * rng.normal()).clamp(40.0, 58.0);
            let mean_days = (28.0 + 2.5 * rng.normal()).clamp(23.0, 36.0);
            let cramps = (0.35 + 0.25 * rng.normal()).clamp(0.0, 1.0) as f32;
            let phase = crate::rng(sim).unit();
            let year = |y: f64| born + crate::from_days(y * 365.2425);
            let mut c = Cycle {
                menarche: year(menarche_age),
                menopause: year(menopause_age),
                mean_days,
                cramps,
                ..Default::default()
            };
            let now = sim.now();
            if now > c.menarche && now < c.menopause {
                // Somewhere in a cycle that began before now.
                let age = crate::age(sim, who).unwrap_or(30.0);
                let start = crate::before(now, crate::from_days(phase * mean_days));
                new_cycle(sim, &mut c, start, age);
                c.ovulated = c.ovulation <= now;
                c.egg_until = c.ovulation;
            }
            who.view(&sim.world).set(c);
            cycle_tick(sim, who);
        }
        Some(Reproductive::Seminal) if seminal(sim, who).is_none() => {
            let mut keyed = crate::person_rng(sim, who, 4);
            let rng = &mut keyed;
            let capacity = (140.0 + 60.0 * rng.normal()).clamp(5.0, 400.0);
            let days = rng.unit() * 5.0;
            let now = sim.now();
            who.view(&sim.world).set(Seminal {
                last_ejaculation: crate::before(now, crate::from_days(days)),
                capacity,
            });
        }
        _ => {}
    }
    if obstetric(sim, who).is_none() {
        who.view(&sim.world).set(Obstetric::default());
    }
    if contraception(sim, who).is_none() {
        who.view(&sim.world).set(Contraception::default());
    }
    // A pregnancy or postpartum state already present (from data or a coarse population) needs its events.
    if let Some(p) = pregnancy(sim, who)
        && p.event == EventId::default()
    {
        resume_pregnancy(sim, who);
    }
    if postpartum(sim, who).is_some_and(|p| p.event == EventId::default()) {
        postpartum_tick(sim, who);
    }
    schedule_adulthood(sim, who);
}

fn resume_pregnancy(sim: &mut Sim, who: Ent) {
    let Some(mut p) = pregnancy(sim, who) else {
        return;
    };
    let kind = sim.res::<Kinds>().pregnancy;
    let now = sim.now();
    p.event = match p.labor {
        Some(l) => sim.schedule(l.stage_ends, kind, who, 1),
        None => sim.schedule(
            now.max(p.conceived + Duration::days(9))
                .min(p.labor_at.max(now)),
            kind,
            who,
            0,
        ),
    };
    let implanted = p.implanted;
    who.view(&sim.world).set(p);
    if let Some(c) = cycle(sim, who)
        && implanted
    {
        sim.cancel(c.event);
    }
}

/// Puts an implanted pregnancy of `weeks` since conception on a person (from a coarse population).
pub(crate) fn place_pregnancy(sim: &mut Sim, who: Ent, weeks_since_conception: f64) {
    let now = sim.now();
    let at = crate::before(now, crate::from_days(weeks_since_conception * 7.0));
    conceive(sim, who, Ent::NONE, at);
    if let Some(mut p) = pregnancy(sim, who) {
        sim.cancel(p.event);
        p.implanted = true;
        p.known = weeks_since_conception > 6.0;
        if p.labor_at <= now {
            p.labor_at = now + crate::from_days(1.0 + crate::rng(sim).unit() * 6.0);
        }
        p.event = EventId::default();
        who.view(&sim.world).set(p);
    }
    resume_pregnancy(sim, who);
    crate::measure::update(sim, who);
}

/// Puts a recent birth on a person (from a coarse population): within the last six months, breastfeeding,
/// cycles paused.
pub(crate) fn place_postpartum(sim: &mut Sim, who: Ent) {
    let now = sim.now();
    let rng = crate::rng(sim);
    let birth = crate::before(now, crate::from_days(rng.unit() * 180.0));
    let until = birth + crate::from_days(150.0 + 120.0 * rng.unit());
    who.view(&sim.world).set(Postpartum {
        birth,
        breastfeeding_until: until,
        lochia_until: birth + Duration::days(35),
        ..Default::default()
    });
    if let Some(mut c) = cycle(sim, who) {
        sim.cancel(c.event);
        c.paused_until = until.max(now);
        c.next_start = c.paused_until;
        c.event = EventId::default();
        who.view(&sim.world).set(c);
        cycle_tick(sim, who);
    }
    postpartum_tick(sim, who);
}

/// Removes pregnancy and postpartum state (folded into a coarse representation).
pub(crate) fn clear(sim: &mut Sim, who: Ent) {
    if let Some(p) = pregnancy(sim, who) {
        sim.cancel(p.event);
        who.view(&sim.world).remove(Pregnancy::id());
    }
    if let Some(p) = postpartum(sim, who) {
        sim.cancel(p.event);
        who.view(&sim.world).remove(Postpartum::id());
    }
}

/// Contraception chosen at adulthood, and a pregnancy for people present at the start.
pub(crate) fn seed_individual(sim: &mut Sim, who: Ent) {
    if !life::is_adult(sim, who) || role(sim, who) != Some(Reproductive::Uterine) {
        return;
    }
    let age = crate::age(sim, who).unwrap_or(30.0);
    let rate = crate::coarse::demography(sim).birth_rate(age);
    if age < 46.0 && crate::rng(sim).unit() < rate * 0.73 {
        let weeks = crate::rng(sim).unit() * 37.0;
        place_pregnancy(sim, who, weeks);
    }
}

struct AdultKind(EventKind);

/// Adulthood is when sexual state may exist at all; it is set up by an event at the 18th birthday.
fn schedule_adulthood(sim: &mut Sim, who: Ent) {
    if life::is_adult(sim, who) {
        adult(sim, who);
        return;
    }
    let Some(born) = life::born(sim, who) else {
        return;
    };
    let at = calendar::birthday(born, life::ADULT_AGE_YEARS);
    let kind = sim.res::<AdultKind>().0;
    sim.schedule(at, kind, who, 0);
}

fn adult(sim: &mut Sim, who: Ent) {
    if !life::is_adult(sim, who) || crate::is_dead(sim, who) {
        return;
    }
    crate::sex::setup(sim, who);
    if contraception(sim, who).is_some_and(|c| c.method != Method::None) {
        return;
    }
    let age = crate::age(sim, who).unwrap_or(18.0);
    let rng = crate::rng(sim);
    let x = rng.unit();
    let method = match role(sim, who) {
        Some(Reproductive::Uterine) => {
            let sterile = if age > 32.0 { 0.12 } else { 0.0 };
            if x < 0.15 {
                Method::Pill
            } else if x < 0.21 {
                Method::HormonalIud
            } else if x < 0.24 {
                Method::CopperIud
            } else if x < 0.27 {
                Method::Implant
            } else if x < 0.27 + sterile {
                Method::Sterilized
            } else {
                Method::None
            }
        }
        Some(Reproductive::Seminal) if age > 35.0 && x < 0.08 => Method::Sterilized,
        _ => Method::None,
    };
    who.view(&sim.world).set(Contraception { method });
    if method == Method::Pill
        && let Some(pill) = sim.def("body:item/contraceptive_pill")
    {
        let pack = worldsim_base::matter::spawn_item(sim, pill, who);
        worldsim_engine::store::set_owned(pack.view(&sim.world), crate::injury::Uses { left: 84 });
        crate::pharma::dose(sim, who, pill);
    }
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(c) = cycle(sim, who) {
        sim.cancel(c.event);
    }
    if let Some(p) = pregnancy(sim, who) {
        sim.cancel(p.event);
    }
    if let Some(p) = postpartum(sim, who) {
        sim.cancel(p.event);
    }
}

pub(crate) struct Kinds {
    pub cycle: EventKind,
    pub pregnancy: EventKind,
    pub postpartum: EventKind,
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Offspring>("body:Offspring")?;
    sim.component::<MenstrualProduct>("body:MenstrualProduct")?;
    sim.component::<Absorbing>("body:Absorbing")?;
    sim.world
        .component::<Offspring>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.world
        .component::<MenstrualProduct>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.component::<Contraception>("body:Contraception")?;
    sim.component::<Cycle>("body:Cycle")?;
    let sperm_id = sim.component::<Sperm>("body:Sperm")?;
    worldsim_base::invariant::guard_component(sim, sperm_id);
    sim.component::<Seminal>("body:Seminal")?;
    sim.component::<Pregnancy>("body:Pregnancy")?;
    sim.component::<Postpartum>("body:Postpartum")?;
    sim.component::<Obstetric>("body:Obstetric")?;
    sim.observable::<Conceived>("body:Conceived")?;
    sim.observable::<PregnancyNoticed>("body:PregnancyNoticed")?;
    sim.observable::<PregnancyLost>("body:PregnancyLost")?;
    sim.observable::<LaborStarted>("body:LaborStarted")?;
    sim.observable::<PeriodStarted>("body:PeriodStarted")?;
    let cycle_kind = sim.on_event("body:cycle", |sim, ev| {
        let who = ev.subject;
        if cycle(sim, who).is_some_and(|c| c.event == ev.id) && !crate::is_dead(sim, who) {
            cycle_tick(sim, who);
        }
    })?;
    let preg_kind = sim.on_event("body:pregnancy", |sim, ev| {
        let who = ev.subject;
        if pregnancy(sim, who).is_some_and(|p| p.event == ev.id) && !crate::is_dead(sim, who) {
            if ev.arg == 1 {
                labor_tick(sim, who);
            } else {
                pregnancy_tick(sim, who);
            }
        }
    })?;
    let pp_kind = sim.on_event("body:postpartum", |sim, ev| {
        let who = ev.subject;
        if postpartum(sim, who).is_some_and(|p| p.event == ev.id) && !crate::is_dead(sim, who) {
            postpartum_tick(sim, who);
        }
    })?;
    sim.insert_res(Kinds {
        cycle: cycle_kind,
        pregnancy: preg_kind,
        postpartum: pp_kind,
    });
    let adult_kind = sim.on_event("body:adulthood", |sim, ev| adult(sim, ev.subject))?;
    sim.insert_res(AdultKind(adult_kind));

    // A tampon put into a vagina is in place from then; one taken out is thrown away.
    sim.subscribe::<agency::ActionCompleted>(|sim, s| {
        let Some(&item) = s.request.targets.first() else {
            return;
        };
        if !product(sim, item).is_some_and(|p| p.inside) {
            return;
        }
        match s.request.kind() {
            "base:put" => {
                if let Some((owner, _)) = s
                    .request
                    .targets
                    .get(1)
                    .and_then(|e| worldsim_base::carry::cavity_of(sim, *e))
                {
                    let since = sim.now();
                    item.view(&sim.world).set(Absorbing { by: owner, since });
                    crate::basics::mark_hands(sim, s.actor);
                }
            }
            "base:take" if absorbing(sim, item).is_some() => sim.delete(item),
            _ => {}
        }
    });
    worldsim_base::carry::add_placement(sim, |sim, e| pad_worn_by(sim, e).is_some());
    // Changing a tampon: the spent one out, a fresh one in. Pads are worn through the area that dresses
    // people, which reads `needs_protection` and `spent`.
    decide::add_proposer(sim, |sim, who, out| {
        if !menstruating(sim, who) {
            return;
        }
        for e in spent(sim, who) {
            if product(sim, e).is_some_and(|p| p.inside) {
                out.push(
                    ActionRequest::new("base:take")
                        .target(e)
                        .param("purpose", PERIOD),
                );
            }
        }
        if !needs_protection(sim, who) {
            return;
        }
        let Some(vulva) = vagina(sim, who) else {
            return;
        };
        let fresh = items_near(sim, who, |e| {
            product(sim, e).is_some_and(|p| p.inside) && absorbing(sim, e).is_none()
        });
        if let Some(t) = fresh.first() {
            out.push(
                ActionRequest::new("base:put")
                    .target(*t)
                    .target(vulva)
                    .param("purpose", PERIOD),
            );
        }
    });
    decide::add_appraiser(sim, |_, _, req| {
        if req.params.get("purpose").and_then(|p| p.as_str()) == Some(PERIOD) {
            1.0
        } else {
            0.0
        }
    });
    Ok(())
}

/// The purpose of what someone does about their period, for its appraisal.
pub const PERIOD: &str = "body:period";
