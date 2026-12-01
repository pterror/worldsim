//! Disease, quantitatively: pathogens, exposure, within-host dynamics, immunity, symptoms, transmission,
//! chronic conditions.
//!
//! **Within a host** each infection is a pathogen load `L` (log10 units) against an adaptive immune
//! response `I` (0 to 1):
//!
//! - `dL/dt = growth·(1 − (L/peak)³)·(1 − antiviral) − clearance·I − 3·antibiotic`
//! - `dI/dt = competence·(1 − I)/onset` while the pathogen is detectable, decaying otherwise.
//!
//! Incubation, the course of symptoms, infectiousness and recovery all follow from these: a large dose or
//! a fast-growing pathogen reaches symptomatic loads sooner, prior immunity starts `I` high and can abort
//! an infection, a persistent pathogen holds a set point the immune response cannot push it below, and a
//! latent one goes quiet instead of clearing and reactivates later. Symptoms are functions of load (and,
//! for fever, of the immune response). Tissue damage accumulates at high loads and kills at 1.
//!
//! **Between hosts** pathogens move through real contact and proximity, each route with a strength at peak
//! load, scaled by `10^(L − peak)` of the source:
//!
//! - **airborne**: infectious people emit quanta into their place's air, which ventilation removes; everyone
//!   in the place inhales it (Wells–Riley). Concentration and cumulative exposure are closed-form between
//!   changes, settled when someone moves or an emitter's load is updated;
//! - **droplet**: speaking to someone, kissing;
//! - **contact**: pathogens on hands, passed to objects people handle and from them to whoever handles or
//!   eats them, and from hands to one's own face;
//! - **fecal–oral**: hands after the toilet, contaminated food;
//! - **sexual**: per act, by act type, reduced by condoms (see [`crate::sex`]);
//! - **blood**: tending bleeding wounds; **vertical**: at birth.
//!
//! A dose `d` (in infectious units) infects with probability `1 − e^(−d·(1 − protection))`, where
//! protection comes from immune memory.

use crate::pharma::{self, EffectKind};
use crate::{Condition, Reproductive, Soiled, getter, people_in};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use worldsim_base::agency::{ActionCompleted, ActionStarted};
use worldsim_base::builtin::{Moved, Uttered};
use worldsim_base::rng::Rng;
use worldsim_base::{calendar, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    #[default]
    Airborne,
    Droplet,
    Contact,
    FecalOral,
    Sexual,
    Blood,
    Vertical,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Route {
    pub via: Via,
    /// At peak load. Airborne: quanta emitted per hour. Droplet: quanta per hour of face-to-face talk.
    /// Contact: units put on hands per hour. Fecal–oral: units on hands per toilet use. Sexual, blood and
    /// vertical: probability of transmission per act or exposure.
    pub strength: f64,
    /// Fraction a condom blocks (sexual routes).
    #[serde(default = "barrier")]
    pub barrier: f64,
}

fn barrier() -> f64 {
    0.9
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SymptomSpec {
    pub name: String,
    /// Load (log10) where the symptom starts, and where it is at its maximum.
    pub from: f64,
    pub full: f64,
    #[serde(default = "one32")]
    pub max: f32,
    /// How much of the symptom is the immune response rather than the pathogen (fever, aches): 0 to 1.
    #[serde(default)]
    pub immune: f32,
    /// Fraction of hosts who get this symptom at all.
    #[serde(default = "one32")]
    pub chance: f32,
    /// Only hosts with this anatomy.
    #[serde(default)]
    pub only: Option<Reproductive>,
}

fn one32() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct AgeBand {
    pub from: f32,
    pub to: f32,
    /// A fraction of people (prevalence) or a rate per year (incidence), depending on use.
    pub value: f64,
    #[serde(default)]
    pub only: Option<Reproductive>,
}

pub(crate) fn band_value(bands: &[AgeBand], age: f64, role: Option<Reproductive>) -> f64 {
    bands
        .iter()
        .filter(|b| {
            (b.from as f64..b.to as f64).contains(&age) && (b.only.is_none() || b.only == role)
        })
        .map(|b| b.value)
        .sum()
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Latency {
    pub reactivations_per_year: f64,
    /// Load a reactivation starts from.
    pub flare: f64,
}

/// A pathogen, on its def. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pathogen {
    pub routes: Vec<Route>,
    /// Log10 growth per day at low load.
    pub growth: f64,
    /// Load the pathogen grows towards (log10).
    pub peak: f64,
    /// Load above which the host sheds.
    pub shed_from: f64,
    /// Days from detection until the adaptive response is half built.
    pub onset_days: f64,
    /// Log10 per day removed at full response. Must exceed `growth` for the host to clear the pathogen.
    pub clearance: f64,
    /// Half-life of immune memory after recovery, in days.
    pub memory_days: f64,
    /// Protection at full memory: 0 to 1.
    pub protection: f64,
    /// A set point the immune response cannot push the load below (HIV).
    #[serde(default)]
    pub persistent: Option<f64>,
    #[serde(default)]
    pub latent: Option<Latency>,
    #[serde(default)]
    pub bacterial: bool,
    pub symptoms: Vec<SymptomSpec>,
    /// Tissue damage per day at peak load (1 is fatal), before age frailty.
    #[serde(default)]
    pub damage_per_day: f64,
    /// Half-life on surfaces and hands, in hours.
    #[serde(default = "surface")]
    pub surface_half_life_h: f64,
    /// Fraction of people infected (or carriers) by age, when a world starts.
    #[serde(default)]
    pub prevalence: Vec<AgeBand>,
    /// Reproduction number in a well-mixed community (coarse populations).
    #[serde(default)]
    pub r0: f64,
    /// Infections per year per person imported into a coarse population from outside it.
    #[serde(default)]
    pub importation_per_year: f64,
}

fn surface() -> f64 {
    4.0
}

impl Pathogen {
    pub fn route(&self, via: Via) -> Option<&Route> {
        self.routes.iter().find(|r| r.via == via)
    }
    /// Spread only by sex (or from mother to child): such infections are only ever given to adults by
    /// coarse representations, since sexual contact never involves minors.
    pub fn sexual_only(&self) -> bool {
        self.routes
            .iter()
            .all(|r| matches!(r.via, Via::Sexual | Via::Vertical | Via::Blood))
            && self.routes.iter().any(|r| r.via == Via::Sexual)
    }
    pub fn carrier(&self) -> bool {
        self.persistent.is_some() || self.latent.is_some()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Infection {
    pub pathogen: Ent,
    pub load: f64,
    pub immune: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    #[serde(with = "calendar::serde_time")]
    pub since: Time,
    /// Dormant (latent pathogens between reactivations).
    pub latent: bool,
    pub damage: f64,
    /// Decides per host which of the pathogen's symptoms they get.
    pub seed: u64,
    /// The host has felt ill from it.
    pub felt: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Units {
    pub pathogen: Ent,
    pub amount: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Infections {
    pub list: Vec<Infection>,
    /// Pathogens on the hands.
    pub hands: Vec<Units>,
    #[serde(default)]
    pub event: EventId,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Memory {
    pub pathogen: Ent,
    pub level: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Immunity {
    pub list: Vec<Memory>,
}

/// Pathogens on an object.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Contamination {
    pub list: Vec<Units>,
}

/// How a place's air is renewed. Default: an ordinary room.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Ventilation {
    pub volume_m3: f64,
    pub air_changes_per_hour: f64,
}

impl Default for Ventilation {
    fn default() -> Self {
        Ventilation {
            volume_m3: 40.0,
            air_changes_per_hour: 2.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct AirEntry {
    pub pathogen: Ent,
    /// Quanta per m³ at `at`.
    pub conc: f64,
    /// Quanta per hour being emitted.
    pub emission: f64,
    /// Cumulative concentration-hours since the entry began.
    pub cum: f64,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

/// Infectious aerosol in a place.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Air {
    pub list: Vec<AirEntry>,
}

/// Where a person last settled what they breathed, and the place's cumulative exposure then.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Breathing {
    pub place: Ent,
    pub marks: Vec<(Ent, f64)>,
}

/// A chronic condition, on its def. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ChronicDef {
    pub prevalence: Vec<AgeBand>,
    /// New cases per person-year, by age.
    pub incidence: Vec<AgeBand>,
    /// Flares (attacks, episodes) per year when uncontrolled; 0 for conditions without flares.
    #[serde(default)]
    pub flares_per_year: f64,
    #[serde(default)]
    pub flare_hours: f64,
    #[serde(default)]
    pub flare: Vec<SymptomLevel>,
    /// Symptoms present all the time while uncontrolled.
    #[serde(default)]
    pub baseline: Vec<SymptomLevel>,
    /// Flare rate multiplier while the person has a respiratory infection, and while exerting.
    #[serde(default = "one64")]
    pub infection_trigger: f64,
    #[serde(default = "one64")]
    pub exertion_trigger: f64,
    /// Fraction of flares and baseline symptoms removed at full control by medication.
    #[serde(default)]
    pub control: f64,
    /// Background mortality multiplier while uncontrolled.
    #[serde(default = "one64")]
    pub mortality: f64,
    /// Urine output multiplier while uncontrolled.
    #[serde(default = "one64")]
    pub urine: f64,
    /// Chance an uncontrolled flare is fatal.
    #[serde(default)]
    pub flare_fatality: f64,
}

fn one64() -> f64 {
    1.0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SymptomLevel {
    pub name: String,
    pub intensity: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ChronicState {
    pub condition: Ent,
    #[serde(with = "calendar::serde_time")]
    pub since: Time,
    #[serde(default, with = "opt_time")]
    pub flare_until: Option<Time>,
    #[serde(default, with = "opt_time")]
    pub next_flare: Option<Time>,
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
pub struct Chronic {
    pub list: Vec<ChronicState>,
    /// When onset of new conditions was last drawn.
    #[serde(with = "calendar::serde_time")]
    pub onset_checked: Time,
    #[serde(default)]
    pub event: EventId,
}

getter!(pub fn infections -> Infections);
getter!(pub fn immunity -> Immunity);
getter!(pub fn chronic -> Chronic);
getter!(fn breathing -> Breathing);
getter!(fn air -> Air);

pub fn pathogen(sim: &Sim, p: Ent) -> Option<Pathogen> {
    p.view(&sim.world).try_cloned::<&Pathogen>()
}

pub fn chronic_def(sim: &Sim, c: Ent) -> Option<ChronicDef> {
    c.view(&sim.world).try_cloned::<&ChronicDef>()
}

/// Every pathogen and chronic condition defined, in a stable order.
#[derive(Default, Clone)]
pub struct Catalog {
    pub pathogens: Vec<(Ent, Pathogen)>,
    pub conditions: Vec<(Ent, ChronicDef)>,
    /// Typical course of an infection in a naive adult: days from infection to shedding, days shedding.
    pub courses: BTreeMap<Ent, (f64, f64)>,
    /// Reproductive anatomy of every body plan.
    pub roles: BTreeMap<Ent, Option<Reproductive>>,
    /// Offspring plans and weights of every body plan.
    pub offspring: BTreeMap<Ent, Vec<(Ent, f64)>>,
}

pub fn catalog(sim: &Sim) -> &Catalog {
    sim.res::<Catalog>()
}

/// Someone started feeling ill from an infection, or stopped.
#[derive(Serialize, Clone, Debug)]
pub struct FellIll {
    pub who: Ent,
    pub pathogen: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct Recovered {
    pub who: Ent,
    pub pathogen: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct Infected {
    pub who: Ent,
    pub pathogen: Ent,
    pub via: Via,
}

#[derive(Serialize, Clone, Debug)]
pub struct Flare {
    pub who: Ent,
    pub condition: Ent,
}

// ----- within host --------------------------------------------------------------------------------------

/// How well a person's immune system responds: 0 to about 1.
pub fn immune_competence(sim: &Sim, who: Ent) -> f64 {
    let age = crate::age(sim, who).unwrap_or(30.0);
    let age_f = if age < 2.0 {
        0.7 + 0.15 * age
    } else if age > 60.0 {
        (1.0 - (age - 60.0) * 0.012).max(0.45)
    } else {
        1.0
    };
    let damage = infections(sim, who)
        .map(|i| i.list.iter().map(|x| x.damage).fold(0.0, f64::max))
        .unwrap_or(0.0);
    let pregnant = if crate::repro::pregnancy(sim, who).is_some() {
        0.9
    } else {
        1.0
    };
    age_f * (1.0 - 0.6 * damage) * pregnant
}

/// Spread (σ of the log) of how hard infections hit different hosts of the same age.
pub const HOST_SIGMA: f64 = 0.8;

/// This host's lognormal susceptibility to infection damage, fixed per infection.
fn host_factor(seed: u64) -> f64 {
    (HOST_SIGMA * Rng::keyed(seed, &[0xDA]).normal()).exp()
}

/// How hard infection damage hits at an age, relative to a young adult.
pub fn frailty_at(age: f64) -> f64 {
    if age < 1.0 {
        2.0
    } else if age < 50.0 {
        0.6 + age / 100.0
    } else {
        1.1 * (0.045 * (age - 50.0)).exp()
    }
}

/// Memory level now, after waning.
pub fn memory(sim: &Sim, who: Ent, p: Ent) -> f64 {
    let Some(im) = immunity(sim, who) else {
        return 0.0;
    };
    let Some(m) = im.list.iter().find(|m| m.pathogen == p) else {
        return 0.0;
    };
    let hl = pathogen(sim, p)
        .map(|x| x.memory_days)
        .unwrap_or(365.0)
        .max(1.0);
    m.level * 0.5f64.powf(crate::days(sim.now() - m.at) / hl)
}

fn set_memory(sim: &mut Sim, who: Ent, p: Ent, level: f64) {
    let mut im = immunity(sim, who).unwrap_or_default();
    let now = sim.now();
    let cur = memory(sim, who, p);
    im.list.retain(|m| m.pathogen != p);
    im.list.push(Memory {
        pathogen: p,
        level: level.max(cur).min(1.0),
        at: now,
    });
    who.view(&sim.world).set(im);
}

/// Gives immunity (a vaccine).
pub fn immunize(sim: &mut Sim, who: Ent, p: Ent, level: f64) {
    set_memory(sim, who, p, level);
}

/// Derivatives of load and immune response.
fn rates(
    p: &Pathogen,
    inf: &Infection,
    competence: f64,
    antiviral: f64,
    antibiotic: f64,
) -> (f64, f64) {
    let mut clear = p.clearance * inf.immune;
    if let Some(set) = p.persistent {
        // The response holds the load near its set point but cannot clear it; treatment can.
        clear *= 1.0 / (1.0 + (-(inf.load - set) / 0.3).exp());
    }
    let kill = if p.bacterial { 3.0 * antibiotic } else { 0.0 };
    // Suppressive treatment of a persistent infection drives the load down past the set point.
    let suppress = if p.persistent.is_some() {
        1.5 * antiviral
    } else {
        0.0
    };
    // Near-exponential growth until close to the peak, as replication runs out of target cells.
    let room = 1.0 - (inf.load.max(0.0) / p.peak).powi(3);
    let dl = p.growth * room * (1.0 - antiviral) - clear - kill - suppress;
    // Clonal expansion: the response grows on itself from a small seed, reaching half strength
    // `onset_days` after the pathogen is detected (ln 99 ≈ 4.6 doublings of the odds).
    let di = if inf.load > 0.5 {
        competence * 4.6 / p.onset_days.max(0.1) * inf.immune.max(0.01) * (1.0 - inf.immune)
    } else {
        -inf.immune / (p.onset_days.max(0.1) * 4.0)
    };
    (dl, di)
}

/// Load in shedding units: 10^(L − peak) once past the shedding threshold, else 0.
pub fn shedding(p: &Pathogen, inf: &Infection) -> f64 {
    if inf.latent || inf.load < p.shed_from {
        0.0
    } else {
        10f64.powf(inf.load - p.peak)
    }
}

fn symptom_intensity(p: &Pathogen, inf: &Infection, idx: usize, role: Option<Reproductive>) -> f32 {
    let s = &p.symptoms[idx];
    if inf.latent || (s.only.is_some() && s.only != role) {
        return 0.0;
    }
    let roll = Rng::keyed(inf.seed, &[idx as u64]).unit() as f32;
    if roll >= s.chance {
        return 0.0;
    }
    let x = ((inf.load - s.from) / (s.full - s.from).max(0.01)).clamp(0.0, 1.0) as f32;
    s.max * x * (1.0 - s.immune + s.immune * inf.immune as f32)
}

/// Starts an infection, if the person does not already have one with this pathogen.
pub fn infect(sim: &mut Sim, who: Ent, p: Ent, via: Via) -> bool {
    if !sim.is_alive(who) || crate::is_dead(sim, who) || pathogen(sim, p).is_none() {
        return false;
    }
    let mut infs = infections(sim, who).unwrap_or_default();
    if infs.list.iter().any(|i| i.pathogen == p) {
        return false;
    }
    let now = sim.now();
    let seed = crate::rng(sim).next_u64();
    let prior = memory(sim, who, p);
    infs.list.push(Infection {
        pathogen: p,
        load: 0.0,
        immune: prior * 0.8,
        at: now,
        since: now,
        latent: false,
        damage: 0.0,
        seed,
        felt: false,
    });
    who.view(&sim.world).set(infs);
    sim.emit(Infected {
        who,
        pathogen: p,
        via,
    });
    review(sim, who);
    true
}

/// A dose of a pathogen reaches someone by some route.
pub fn expose(sim: &mut Sim, who: Ent, p: Ent, dose: f64, via: Via) {
    if dose <= 0.0 || !sim.is_alive(who) || crate::is_dead(sim, who) || crate::coarse::quiet(sim) {
        return;
    }
    let Some(path) = pathogen(sim, p) else { return };
    if infections(sim, who).is_some_and(|i| i.list.iter().any(|x| x.pathogen == p)) {
        return;
    }
    if via == Via::Sexual && !life::is_adult(sim, who) {
        return;
    }
    let protect = path.protection * memory(sim, who, p);
    let prob = 1.0 - (-dose * (1.0 - protect)).exp();
    if crate::rng(sim).unit() < prob {
        infect(sim, who, p, via);
    }
}

/// Steps every infection of `who` to now and schedules the next step.
fn review(sim: &mut Sim, who: Ent) {
    let Some(mut infs) = infections(sim, who) else {
        return;
    };
    let now = sim.now();
    let competence = immune_competence(sim, who);
    let age = crate::age(sim, who).unwrap_or(30.0);
    let role = crate::role(sim, who);
    let antibiotic = pharma::effect(sim, who, EffectKind::Antibiotic, None);
    let mut recovered = Vec::new();
    let mut felt = Vec::new();
    let mut vomits = 0.0;
    let mut hands_add: Vec<(Ent, f64)> = Vec::new();
    let mut emission_changed = false;
    let mut next_step = f64::INFINITY;
    for inf in infs.list.iter_mut() {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        let antiviral = pharma::effect(sim, who, EffectKind::Antiviral, Some(inf.pathogen));
        let dt_total = crate::days(now - inf.at);
        let shed_before = shedding(&p, inf);
        if inf.latent {
            inf.at = now;
            continue;
        }
        let mut t = 0.0;
        while t < dt_total {
            let (dl, di) = rates(&p, inf, competence, antiviral, antibiotic);
            let step = (0.15 / (dl.abs() + di.abs() + 1e-6))
                .clamp(1.0 / 96.0, 1.0)
                .min(dt_total - t);
            let shed = shedding(&p, inf);
            if let Some(r) = p.route(Via::Contact) {
                hands_add.push((inf.pathogen, r.strength * shed * step * 24.0));
            }
            for (i, s) in p.symptoms.iter().enumerate() {
                if s.name == "vomiting" {
                    vomits += symptom_intensity(&p, inf, i, role) as f64 * 1.5 * step * 24.0 / 6.0;
                }
            }
            inf.load = (inf.load + dl * step).min(p.peak);
            inf.immune = (inf.immune + di * step).clamp(0.0, 1.0);
            let dmg = p.damage_per_day
                * 10f64.powf(inf.load - p.peak)
                * frailty_at(age)
                * host_factor(inf.seed);
            inf.damage = if inf.load > p.shed_from {
                (inf.damage + dmg * step).min(1.0)
            } else {
                (inf.damage - 0.05 * step).max(0.0)
            };
            t += step;
            if inf.load < 0.0 {
                break;
            }
        }
        inf.at = now;
        if inf.load < 0.0 {
            inf.load = 0.0;
            if p.latent.is_some() {
                inf.latent = true;
                inf.felt = false;
            } else {
                recovered.push(inf.pathogen);
            }
        }
        let feels = (0..p.symptoms.len()).any(|i| symptom_intensity(&p, inf, i, role) > 0.2);
        if feels && !inf.felt {
            inf.felt = true;
            felt.push(inf.pathogen);
        }
        if (shedding(&p, inf) - shed_before).abs() > shed_before * 0.2 + 1e-9 {
            emission_changed = true;
        }
        let (dl, di) = rates(&p, inf, competence, antiviral, antibiotic);
        next_step = next_step.min((0.25 / (dl.abs() + di.abs() + 1e-6)).clamp(1.0 / 48.0, 7.0));
    }
    for p in &recovered {
        let level = infs
            .list
            .iter()
            .find(|i| i.pathogen == *p)
            .map(|i| i.immune)
            .unwrap_or(0.0);
        infs.list.retain(|i| i.pathogen != *p);
        set_memory(sim, who, *p, level);
    }
    for (p, amount) in hands_add {
        add_units(&mut infs.hands, p, amount, now);
    }
    // Latent infections reactivate at random; the next reactivation check is drawn here.
    for inf in infs.list.iter_mut().filter(|i| i.latent) {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        let Some(lat) = p.latent else { continue };
        let suppress = 1.0 - pharma::effect(sim, who, EffectKind::Antiviral, Some(inf.pathogen));
        let rate_per_day = lat.reactivations_per_year / 365.0 * suppress / competence.max(0.3);
        let wait = -crate::rng(sim).unit().max(1e-12).ln() / rate_per_day.max(1e-9);
        if wait <= next_step.min(30.0) {
            inf.latent = false;
            inf.load = lat.flare;
            inf.immune = 0.3;
            emission_changed = true;
            next_step = next_step.min(0.25);
        } else {
            next_step = next_step.min(30.0);
        }
    }
    sim.cancel(infs.event);
    infs.event = if infs.list.is_empty() && infs.hands.is_empty() {
        EventId::default()
    } else {
        let step = if infs.list.is_empty() { 1.0 } else { next_step };
        let kind = sim.res::<Kinds>().review;
        sim.schedule_in(crate::from_days(step), kind, who.0, 0)
    };
    decay_units(sim, &mut infs.hands, now, 0.25);
    who.view(&sim.world).set(infs);
    for p in felt {
        sim.emit(FellIll { who, pathogen: p });
    }
    for p in recovered {
        sim.emit(Recovered { who, pathogen: p });
    }
    let episodes = crate::poisson(crate::rng(sim), vomits);
    for _ in 0..episodes {
        vomit(sim, who);
    }
    if emission_changed && let Some(place) = space::place_of(sim, who) {
        update_place(sim, place);
    }
    self_inoculate(sim, who);
    crate::refresh(sim, who);
    crate::basics::update(sim, who);
}

pub(crate) fn vomit(sim: &mut Sim, who: Ent) {
    crate::basics::soil(sim, who, 0.2, 0.1);
    sim.emit(Soiled {
        who,
        what: "vomit".into(),
        amount_ml: 250.0,
        part: Some("torso".into()),
    });
    // Vomiting aerosolises gut pathogens into the room.
    let Some(infs) = infections(sim, who) else {
        return;
    };
    let Some(place) = space::place_of(sim, who) else {
        return;
    };
    let mut bursts = Vec::new();
    for inf in &infs.list {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        if let Some(r) = p.route(Via::FecalOral) {
            bursts.push((inf.pathogen, r.strength * 0.05 * shedding(&p, inf)));
        }
    }
    for (p, q) in bursts {
        puff(sim, place, p, q);
    }
}

pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let role = crate::role(sim, who);
    if let Some(infs) = infections(sim, who) {
        for inf in &infs.list {
            let Some(p) = pathogen(sim, inf.pathogen) else {
                continue;
            };
            for i in 0..p.symptoms.len() {
                let v = symptom_intensity(&p, inf, i, role);
                if v <= 0.0 {
                    continue;
                }
                let name = p.symptoms[i].name.as_str();
                c.raise(name, v);
                match name {
                    "fever" => c.temperature_c = c.temperature_c.max(37.0 + 3.0 * v),
                    "fatigue" => c.malaise += v * 0.8,
                    "nausea" => c.nausea = c.nausea.max(v),
                    "vomiting" => c.nausea = c.nausea.max(v.max(0.6)),
                    "headache" | "sore_throat" | "muscle_aches" | "abdominal_pain"
                    | "pelvic_pain" | "genital_sores" | "painful_urination" => c.add_pain(v * 0.45),
                    "shortness_of_breath" => {
                        c.mobility *= 1.0 - v * 0.5;
                        c.malaise += v * 0.4;
                    }
                    _ => {}
                }
            }
            if inf.damage > 0.7 {
                c.raise("coma", ((inf.damage - 0.7) / 0.25) as f32);
            }
        }
    }
    if let Some(ch) = chronic(sim, who) {
        let now = sim.now();
        for st in &ch.list {
            let Some(d) = chronic_def(sim, st.condition) else {
                continue;
            };
            let control =
                1.0 - d.control * pharma::effect(sim, who, EffectKind::Control, Some(st.condition));
            for s in &d.baseline {
                c.raise(&s.name, s.intensity * control as f32);
            }
            if st.flare_until.is_some_and(|u| u > now) {
                for s in &d.flare {
                    c.raise(&s.name, s.intensity);
                    match s.name.as_str() {
                        "shortness_of_breath" | "wheezing" => {
                            c.mobility *= 1.0 - s.intensity * 0.6;
                            c.malaise += s.intensity * 0.5;
                        }
                        "headache" | "chest_pain" => c.add_pain(s.intensity * 0.6),
                        "nausea" => c.nausea = c.nausea.max(s.intensity),
                        "fatigue" => c.malaise += s.intensity * 0.7,
                        _ => {}
                    }
                }
            }
        }
    }
}

/// The cause of death, if infection damage or sepsis has become fatal.
pub(crate) fn fatal(sim: &Sim, who: Ent) -> Option<String> {
    if let Some(infs) = infections(sim, who)
        && let Some(i) = infs.list.iter().find(|i| i.damage >= 1.0)
    {
        return Some(
            sim.defs
                .name_of(i.pathogen)
                .unwrap_or("body:infection")
                .to_string(),
        );
    }
    (crate::injury::sepsis(sim, who) >= 1.0).then(|| "body:sepsis".to_string())
}

/// Multiplier on background mortality from uncontrolled chronic conditions.
pub fn mortality_multiplier(sim: &Sim, who: Ent) -> f64 {
    let Some(ch) = chronic(sim, who) else {
        return 1.0;
    };
    ch.list
        .iter()
        .filter_map(|s| chronic_def(sim, s.condition).map(|d| (s.condition, d)))
        .map(|(c, d)| {
            let control = d.control * pharma::effect(sim, who, EffectKind::Control, Some(c));
            1.0 + (d.mortality - 1.0) * (1.0 - control)
        })
        .product()
}

/// Multiplier on urine output (uncontrolled diabetes).
pub fn urine_factor(sim: &Sim, who: Ent) -> f64 {
    let Some(ch) = chronic(sim, who) else {
        return 1.0;
    };
    ch.list
        .iter()
        .filter_map(|s| chronic_def(sim, s.condition).map(|d| (s.condition, d)))
        .map(|(c, d)| {
            let control = d.control * pharma::effect(sim, who, EffectKind::Control, Some(c));
            1.0 + (d.urine - 1.0) * (1.0 - control)
        })
        .product()
}

/// Medication changed: infections and flare rates respond.
pub(crate) fn medicated(sim: &mut Sim, who: Ent) {
    if infections(sim, who).is_some_and(|i| !i.list.is_empty()) {
        review(sim, who);
    }
    schedule_chronic(sim, who);
}

// ----- surfaces and hands -------------------------------------------------------------------------------

fn add_units(list: &mut Vec<Units>, p: Ent, amount: f64, now: Time) {
    if amount <= 0.0 {
        return;
    }
    match list.iter_mut().find(|u| u.pathogen == p) {
        Some(u) => u.amount += amount,
        None => list.push(Units {
            pathogen: p,
            amount,
            at: now,
        }),
    }
}

/// Decays amounts to now (half-life scaled by `scale`; skin is harsher than a surface) and drops the
/// negligible.
fn decay_units(sim: &Sim, list: &mut Vec<Units>, now: Time, scale: f64) {
    for u in list.iter_mut() {
        let hl = pathogen(sim, u.pathogen)
            .map(|p| p.surface_half_life_h)
            .unwrap_or(4.0)
            * scale;
        u.amount *= 0.5f64.powf(crate::hours(now - u.at) / hl.max(0.01));
        u.at = now;
    }
    list.retain(|u| u.amount > 1e-4);
}

fn contamination(sim: &Sim, item: Ent) -> Vec<Units> {
    if !sim.is_alive(item) || !item.view(&sim.world).has(Contamination::id()) {
        return Vec::new();
    }
    let mut v = item
        .view(&sim.world)
        .try_cloned::<&Contamination>()
        .map(|c| c.list)
        .unwrap_or_default();
    decay_units(sim, &mut v, sim.now(), 1.0);
    v
}

fn set_contamination(sim: &Sim, item: Ent, list: Vec<Units>) {
    let v = item.view(&sim.world);
    if list.is_empty() {
        if v.has(Contamination::id()) {
            v.remove(Contamination::id());
        }
    } else {
        worldsim_engine::store::set_owned(v, Contamination { list });
    }
}

/// Contaminates an object (food mods use this for spoiled or undercooked food).
pub fn contaminate(sim: &Sim, item: Ent, p: Ent, amount: f64) {
    let mut c = contamination(sim, item);
    add_units(&mut c, p, amount, sim.now());
    set_contamination(sim, item, c);
}

/// Handling an object exchanges a share of what is on the hands and on the object.
fn handle(sim: &mut Sim, who: Ent, item: Ent) {
    let Some(mut infs) = infections(sim, who) else {
        return;
    };
    let now = sim.now();
    decay_units(sim, &mut infs.hands, now, 0.25);
    let mut on_item = contamination(sim, item);
    let from_hands: Vec<(Ent, f64)> = infs
        .hands
        .iter()
        .map(|u| (u.pathogen, u.amount * 0.3))
        .collect();
    let from_item: Vec<(Ent, f64)> = on_item
        .iter()
        .map(|u| (u.pathogen, u.amount * 0.3))
        .collect();
    for (p, a) in &from_hands {
        if let Some(u) = infs.hands.iter_mut().find(|u| u.pathogen == *p) {
            u.amount -= a;
        }
        add_units(&mut on_item, *p, *a, now);
    }
    for (p, a) in &from_item {
        if let Some(u) = on_item.iter_mut().find(|u| u.pathogen == *p) {
            u.amount -= a;
        }
        add_units(&mut infs.hands, *p, *a, now);
    }
    on_item.retain(|u| u.amount > 1e-4);
    set_contamination(sim, item, on_item);
    let had = !infs.hands.is_empty();
    who.view(&sim.world).set(infs);
    if had {
        ensure_review(sim, who);
    }
}

/// Touching one's face moves a little of what is on the hands to mouth, nose and eyes.
fn self_inoculate(sim: &mut Sim, who: Ent) {
    let Some(infs) = infections(sim, who) else {
        return;
    };
    let doses: Vec<(Ent, f64)> = infs
        .hands
        .iter()
        .map(|u| (u.pathogen, u.amount * 0.05))
        .collect();
    for (p, d) in doses {
        let Some(path) = pathogen(sim, p) else {
            continue;
        };
        if path.route(Via::Contact).is_some() || path.route(Via::FecalOral).is_some() {
            expose(sim, who, p, d, Via::Contact);
        }
    }
}

fn ensure_review(sim: &mut Sim, who: Ent) {
    if infections(sim, who).is_some_and(|i| i.event == EventId::default()) {
        review(sim, who);
    }
}

/// Eating an object: what is on it and some of what is on the hands is swallowed.
fn ingest(sim: &mut Sim, who: Ent, item: Ent) {
    let mut doses: Vec<(Ent, f64)> = contamination(sim, item)
        .iter()
        .map(|u| (u.pathogen, u.amount))
        .collect();
    if let Some(infs) = infections(sim, who) {
        doses.extend(infs.hands.iter().map(|u| (u.pathogen, u.amount * 0.1)));
    }
    for (p, d) in doses {
        expose(sim, who, p, d, Via::FecalOral);
    }
}

/// After the toilet: gut pathogens reach the hands.
pub(crate) fn relieved(sim: &mut Sim, who: Ent, toilet: bool) {
    let Some(mut infs) = infections(sim, who) else {
        return;
    };
    let now = sim.now();
    let mut add = Vec::new();
    for inf in &infs.list {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        if let Some(r) = p.route(Via::FecalOral) {
            add.push((
                inf.pathogen,
                r.strength * shedding(&p, inf) * if toilet { 1.0 } else { 2.0 },
            ));
        }
    }
    for (p, a) in add {
        add_units(&mut infs.hands, p, a, now);
    }
    who.view(&sim.world).set(infs);
    ensure_review(sim, who);
}

pub(crate) fn wash_hands(sim: &mut Sim, who: Ent) {
    if let Some(mut infs) = infections(sim, who) {
        for u in infs.hands.iter_mut() {
            u.amount *= 0.01;
        }
        infs.hands.retain(|u| u.amount > 1e-4);
        who.view(&sim.world).set(infs);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactKind {
    /// Skin to skin: a handshake, a hug.
    Skin,
    /// Mouth to mouth.
    Kiss,
    /// Blood to broken skin or mucosa.
    Blood,
}

/// Bodily contact between two people for `minutes`, in both directions.
pub fn contact(sim: &mut Sim, a: Ent, b: Ent, kind: ContactKind, minutes: f64) {
    for (from, to) in [(a, b), (b, a)] {
        let Some(infs) = infections(sim, from) else {
            continue;
        };
        let mut doses: Vec<(Ent, f64, Via)> = Vec::new();
        for inf in &infs.list {
            let Some(p) = pathogen(sim, inf.pathogen) else {
                continue;
            };
            let shed = shedding(&p, inf);
            match kind {
                ContactKind::Kiss => {
                    if let Some(r) = p.route(Via::Droplet) {
                        doses.push((
                            inf.pathogen,
                            r.strength * shed * minutes / 60.0 * 4.0,
                            Via::Droplet,
                        ));
                    }
                }
                ContactKind::Blood => {
                    if let Some(r) = p.route(Via::Blood) {
                        let per = -(1.0 - r.strength.min(0.999)).ln();
                        doses.push((
                            inf.pathogen,
                            per * shed * (minutes / 10.0).min(1.0),
                            Via::Blood,
                        ));
                    }
                }
                ContactKind::Skin => {}
            }
        }
        if kind == ContactKind::Skin {
            let share: Vec<Units> = infs
                .hands
                .iter()
                .map(|u| Units {
                    amount: u.amount * 0.2,
                    ..*u
                })
                .collect();
            if let Some(mut other) = infections(sim, to) {
                let now = sim.now();
                for u in share {
                    add_units(&mut other.hands, u.pathogen, u.amount, now);
                }
                to.view(&sim.world).set(other);
                ensure_review(sim, to);
            }
        }
        for (p, d, via) in doses {
            expose(sim, to, p, d, via);
        }
    }
}

/// Sexual contact from `from` to `to`: `act_factor` scales by act (1 for receptive vaginal intercourse),
/// `fraction` is the share of a typical act this covers.
pub fn sexual_exposure(
    sim: &mut Sim,
    from: Ent,
    to: Ent,
    act_factor: f64,
    fraction: f64,
    condom: bool,
) {
    let Some(infs) = infections(sim, from) else {
        return;
    };
    let mut doses = Vec::new();
    for inf in &infs.list {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        let Some(r) = p.route(Via::Sexual) else {
            continue;
        };
        let per = -(1.0 - r.strength.min(0.999)).ln();
        let block = if condom { 1.0 - r.barrier } else { 1.0 };
        // Treatment that suppresses the load to undetectable makes transmission negligible.
        let shed = shedding(&p, inf);
        doses.push((inf.pathogen, per * shed * act_factor * fraction * block));
    }
    for (p, d) in doses {
        expose(sim, to, p, d, Via::Sexual);
    }
}

/// Mother to child at birth.
pub fn vertical(sim: &mut Sim, mother: Ent, child: Ent) {
    let Some(infs) = infections(sim, mother) else {
        return;
    };
    let mut doses = Vec::new();
    for inf in &infs.list {
        let Some(p) = pathogen(sim, inf.pathogen) else {
            continue;
        };
        if let Some(r) = p.route(Via::Vertical) {
            let per = -(1.0 - r.strength.min(0.999)).ln();
            let load = if inf.latent {
                0.05
            } else {
                10f64.powf(inf.load - p.peak)
            };
            doses.push((inf.pathogen, per * load));
        }
    }
    for (p, d) in doses {
        expose(sim, child, p, d, Via::Vertical);
    }
}

// ----- air -----------------------------------------------------------------------------------------------

fn ventilation(sim: &Sim, place: Ent) -> Ventilation {
    place
        .view(&sim.world)
        .try_cloned::<&Ventilation>()
        .unwrap_or_default()
}

/// Brings an air entry to `t` in closed form.
fn advance(e: &mut AirEntry, t: Time, v: Ventilation) {
    let dt = crate::hours(t - e.at);
    if dt <= 0.0 {
        return;
    }
    let lambda = v.air_changes_per_hour.max(0.01);
    let eq = e.emission / (lambda * v.volume_m3.max(1.0));
    let decay = (-lambda * dt).exp();
    e.cum += eq * dt + (e.conc - eq) * (1.0 - decay) / lambda;
    e.conc = eq + (e.conc - eq) * decay;
    e.at = t;
}

/// Breathing rate in m³/h.
fn breath(sim: &Sim, who: Ent) -> f64 {
    let age = crate::age(sim, who).unwrap_or(30.0);
    let size = (age / 14.0).clamp(0.3, 1.0);
    let exert =
        if worldsim_base::agency::doing(sim, who).is_some_and(|d| d.request.action == "base:go") {
            2.0
        } else {
            1.0
        };
    0.5 * size * exert
}

/// Emission into a place's air from the people in it, per pathogen, in quanta per hour.
fn emissions(sim: &Sim, place: Ent) -> Vec<(Ent, f64)> {
    let mut out: Vec<(Ent, f64)> = Vec::new();
    for who in people_in(sim, place) {
        let Some(infs) = infections(sim, who) else {
            continue;
        };
        let cough = crate::condition(sim, who)
            .map(|c| 1.0 + 3.0 * (c.symptom("cough") + c.symptom("sneezing")) as f64)
            .unwrap_or(1.0);
        for inf in &infs.list {
            let Some(p) = pathogen(sim, inf.pathogen) else {
                continue;
            };
            if let Some(r) = p.route(Via::Airborne) {
                let q = r.strength * shedding(&p, inf) * cough;
                if q > 0.0 {
                    match out.iter_mut().find(|(x, _)| *x == inf.pathogen) {
                        Some((_, acc)) => *acc += q,
                        None => out.push((inf.pathogen, q)),
                    }
                }
            }
        }
    }
    for (p, q) in crate::coarse::emissions(sim, place) {
        match out.iter_mut().find(|(x, _)| *x == p) {
            Some((_, acc)) => *acc += q,
            None => out.push((p, q)),
        }
    }
    out
}

/// Settles what a person inhaled in `place` since their marks, and resets them.
fn settle(sim: &mut Sim, who: Ent, place: Ent, air: &Air) {
    let b = breathing(sim, who).unwrap_or_default();
    let arrived = b.place != place;
    let rate = breath(sim, who);
    let mut marks = Vec::new();
    let mut doses = Vec::new();
    for e in &air.list {
        let mark = if arrived {
            e.cum
        } else {
            b.marks
                .iter()
                .find(|(p, _)| *p == e.pathogen)
                .map(|(_, m)| *m)
                .unwrap_or(0.0)
        };
        let d = (e.cum - mark).max(0.0) * rate;
        if d > 0.0 {
            doses.push((e.pathogen, d));
        }
        marks.push((e.pathogen, e.cum));
    }
    who.view(&sim.world).set(Breathing { place, marks });
    for (p, d) in doses {
        expose(sim, who, p, d, Via::Airborne);
    }
}

/// Brings a place's air to now, settles everyone in it, and recomputes emission.
pub fn update_place(sim: &mut Sim, place: Ent) {
    let now = sim.now();
    let v = ventilation(sim, place);
    let mut a = air(sim, place).unwrap_or_default();
    for e in a.list.iter_mut() {
        advance(e, now, v);
    }
    let people = people_in(sim, place);
    for &who in &people {
        settle(sim, who, place, &a);
    }
    let em = emissions(sim, place);
    for e in a.list.iter_mut() {
        e.emission = em
            .iter()
            .find(|(p, _)| *p == e.pathogen)
            .map(|(_, q)| *q)
            .unwrap_or(0.0);
    }
    for (p, q) in em {
        if !a.list.iter().any(|e| e.pathogen == p) {
            a.list.push(AirEntry {
                pathogen: p,
                conc: 0.0,
                emission: q,
                cum: 0.0,
                at: now,
            });
        }
    }
    a.list
        .retain(|e| e.emission > 0.0 || e.conc * v.volume_m3 > 1e-3);
    if a.list.is_empty() {
        if place.view(&sim.world).has(Air::id()) {
            place.view(&sim.world).remove(Air::id());
        }
    } else {
        // Air with nobody emitting still needs a final settling once it has cleared.
        let clear = a.list.iter().all(|e| e.emission == 0.0);
        place.view(&sim.world).set(a);
        if clear {
            let kind = sim.res::<Kinds>().air;
            let hours = 3.0 / v.air_changes_per_hour.max(0.01);
            sim.schedule_in(crate::from_hours(hours), kind, place.0, 0);
        }
    }
    // Newcomers' marks start at the current cumulative exposure.
    let a = air(sim, place).unwrap_or_default();
    for who in people {
        if breathing(sim, who).is_none_or(|b| b.place != place) {
            settle(sim, who, place, &a);
        }
    }
}

/// A burst of aerosol (vomiting, a sneeze), in quanta.
fn puff(sim: &mut Sim, place: Ent, p: Ent, quanta: f64) {
    update_place(sim, place);
    let v = ventilation(sim, place);
    let mut a = air(sim, place).unwrap_or_default();
    let now = sim.now();
    match a.list.iter_mut().find(|e| e.pathogen == p) {
        Some(e) => e.conc += quanta / v.volume_m3.max(1.0),
        None => a.list.push(AirEntry {
            pathogen: p,
            conc: quanta / v.volume_m3.max(1.0),
            emission: 0.0,
            cum: 0.0,
            at: now,
        }),
    }
    place.view(&sim.world).set(a);
    let kind = sim.res::<Kinds>().air;
    sim.schedule_in(
        crate::from_hours(1.0 / v.air_changes_per_hour.max(0.01)),
        kind,
        place.0,
        0,
    );
}

/// Concentration-hours accumulated in a place's air for a pathogen, up to now (for coarse populations).
pub fn cumulative_exposure(sim: &Sim, place: Ent, p: Ent) -> f64 {
    let v = ventilation(sim, place);
    air(sim, place)
        .and_then(|a| a.list.into_iter().find(|e| e.pathogen == p))
        .map(|mut e| {
            advance(&mut e, sim.now(), v);
            e.cum
        })
        .unwrap_or(0.0)
}

/// Someone leaves the world: settle their breathing so nothing is owed.
pub(crate) fn leaving(sim: &mut Sim, who: Ent) {
    if let Some(place) = space::place_of(sim, who)
        && air(sim, place).is_some()
    {
        update_place(sim, place);
    }
}

// ----- chronic conditions --------------------------------------------------------------------------------

fn flare_rate_per_day(sim: &Sim, who: Ent, st: &ChronicState, d: &ChronicDef) -> f64 {
    if d.flares_per_year <= 0.0 {
        return 0.0;
    }
    let respiratory = infections(sim, who).is_some_and(|i| {
        i.list.iter().any(|x| {
            !x.latent
                && pathogen(sim, x.pathogen)
                    .is_some_and(|p| p.route(Via::Airborne).is_some() && x.load > p.shed_from)
        })
    });
    let exertion = worldsim_base::agency::doing(sim, who)
        .is_some_and(|x| matches!(x.request.action.as_str(), "base:go" | "body:sex"));
    let control = d.control * pharma::effect(sim, who, EffectKind::Control, Some(st.condition));
    d.flares_per_year / 365.0
        * if respiratory {
            d.infection_trigger
        } else {
            1.0
        }
        * if exertion { d.exertion_trigger } else { 1.0 }
        * (1.0 - control)
}

/// Draws the next flare of every condition and schedules the earliest check.
fn schedule_chronic(sim: &mut Sim, who: Ent) {
    let Some(mut ch) = chronic(sim, who) else {
        return;
    };
    let now = sim.now();
    sim.cancel(ch.event);
    let mut next = now + Duration::days(365);
    for i in 0..ch.list.len() {
        let st = ch.list[i].clone();
        let Some(d) = chronic_def(sim, st.condition) else {
            continue;
        };
        if let Some(u) = st.flare_until
            && u > now
        {
            next = next.min(u);
            continue;
        }
        let rate = flare_rate_per_day(sim, who, &st, &d);
        let draw = if rate > 0.0 {
            let wait = -crate::rng(sim).unit().max(1e-12).ln() / rate;
            Some(now + crate::from_days(wait.min(3650.0)))
        } else {
            None
        };
        ch.list[i].next_flare = draw;
        if let Some(t) = draw {
            // Rates change with circumstances; re-drawing daily keeps them current (the process is
            // memoryless, so this does not bias it).
            next = next.min(t.min(now + Duration::days(1)));
        }
    }
    let kind = sim.res::<Kinds>().chronic;
    ch.event = sim.schedule(next, kind, who.0, 0);
    who.view(&sim.world).set(ch);
}

fn chronic_event(sim: &mut Sim, who: Ent) {
    let Some(mut ch) = chronic(sim, who) else {
        return;
    };
    let now = sim.now();
    let mut flares = Vec::new();
    let mut deaths = None;
    for st in ch.list.iter_mut() {
        if st.flare_until.is_some_and(|u| u <= now) {
            st.flare_until = None;
        }
        if st.next_flare.is_some_and(|t| t <= now) && st.flare_until.is_none() {
            let Some(d) = chronic_def(sim, st.condition) else {
                continue;
            };
            st.flare_until = Some(now + crate::from_hours(d.flare_hours));
            st.next_flare = None;
            flares.push(st.condition);
            if d.flare_fatality > 0.0 && crate::rng(sim).unit() < d.flare_fatality {
                deaths = Some(st.condition);
            }
        }
    }
    who.view(&sim.world).set(ch);
    // Onset of new conditions: the yearly check falls on this event too.
    onset(sim, who);
    for c in &flares {
        sim.emit(Flare { who, condition: *c });
    }
    schedule_chronic(sim, who);
    crate::refresh(sim, who);
    if !flares.is_empty() {
        worldsim_base::agency::rouse(sim, who);
    }
    if let Some(c) = deaths {
        let cause = sim.defs.name_of(c).unwrap_or("body:chronic").to_string();
        crate::die(sim, who, &cause);
    }
}

/// Possible onset of conditions since the last check (incidence by age, over the elapsed time).
fn onset(sim: &mut Sim, who: Ent) {
    let Some(mut ch) = chronic(sim, who) else {
        return;
    };
    let now = sim.now();
    let age = crate::age(sim, who).unwrap_or(30.0);
    let role = crate::role(sim, who);
    let conditions = catalog(sim).conditions.clone();
    let years = crate::days(
        now - ch
            .onset_checked
            .max(crate::before(now, Duration::days(366))),
    ) / 365.2425;
    ch.onset_checked = now;
    let mut added = false;
    for (c, d) in conditions {
        if ch.list.iter().any(|s| s.condition == c) {
            continue;
        }
        let per_year = band_value(&d.incidence, age, role);
        let p = 1.0 - (-per_year * years).exp();
        if per_year > 0.0 && crate::rng(sim).unit() < p {
            ch.list.push(ChronicState {
                condition: c,
                since: now,
                flare_until: None,
                next_flare: None,
            });
            added = true;
        }
    }
    who.view(&sim.world).set(ch);
    if added {
        crate::schedule_mortality(sim, who);
    }
}

pub fn add_chronic(sim: &mut Sim, who: Ent, c: Ent, since: Time) {
    let mut ch = chronic(sim, who).unwrap_or_default();
    if ch.list.iter().any(|s| s.condition == c) {
        return;
    }
    ch.list.push(ChronicState {
        condition: c,
        since,
        flare_until: None,
        next_flare: None,
    });
    who.view(&sim.world).set(ch);
    schedule_chronic(sim, who);
    crate::schedule_mortality(sim, who);
}

// ----- setup ---------------------------------------------------------------------------------------------

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if infections(sim, who).is_none() {
        who.view(&sim.world).set(Infections::default());
    }
    if immunity(sim, who).is_none() {
        who.view(&sim.world).set(Immunity::default());
    }
    if chronic(sim, who).is_none() {
        let now = sim.now();
        who.view(&sim.world).set(Chronic {
            onset_checked: now,
            ..Default::default()
        });
    }
    if let Some(place) = space::place_of(sim, who) {
        let a = air(sim, place).unwrap_or_default();
        settle(sim, who, place, &a);
    }
    schedule_chronic(sim, who);
    schedule_community(sim, who);
    review(sim, who);
}

/// Puts an infection into the state a coarse compartment describes.
pub(crate) fn place_infection(sim: &mut Sim, who: Ent, p: Ent, state: Compartment) {
    let Some(path) = pathogen(sim, p) else { return };
    let mut infs = infections(sim, who).unwrap_or_default();
    infs.list.retain(|i| i.pathogen != p);
    let now = sim.now();
    let seed = crate::rng(sim).next_u64();
    let years = crate::rng(sim).unit() * 10.0;
    let (load, immune, latent, since) = match state {
        Compartment::Exposed => (
            path.shed_from * 0.5,
            0.05,
            false,
            crate::before(now, crate::from_days(1.0)),
        ),
        Compartment::Infectious => (
            path.shed_from + 0.6 * (path.peak - path.shed_from),
            0.3,
            false,
            crate::before(now, crate::from_days(3.0)),
        ),
        Compartment::Carrier => match (path.persistent, path.latent) {
            (Some(set), _) => (
                set,
                1.0,
                false,
                crate::before(now, crate::from_days(years * 365.0)),
            ),
            (None, Some(_)) => (
                0.0,
                0.8,
                true,
                crate::before(now, crate::from_days(years * 365.0)),
            ),
            (None, None) => (path.shed_from + 0.5, 0.3, false, now),
        },
        Compartment::Immune => {
            who.view(&sim.world).set(infs);
            set_memory(sim, who, p, 0.85);
            return;
        }
    };
    infs.list.push(Infection {
        pathogen: p,
        load,
        immune,
        at: now,
        since,
        latent,
        damage: 0.0,
        seed,
        felt: false,
    });
    who.view(&sim.world).set(infs);
    review(sim, who);
}

/// The compartment a person's state with a pathogen falls in, for coarse populations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Compartment {
    Exposed,
    Infectious,
    Carrier,
    Immune,
}

impl Compartment {
    pub const ALL: [Compartment; 4] = [
        Compartment::Exposed,
        Compartment::Infectious,
        Compartment::Carrier,
        Compartment::Immune,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Compartment::Exposed => "exposed",
            Compartment::Infectious => "infectious",
            Compartment::Carrier => "carrier",
            Compartment::Immune => "immune",
        }
    }
}

pub(crate) fn compartment(sim: &Sim, who: Ent, p: Ent, path: &Pathogen) -> Option<Compartment> {
    if let Some(inf) =
        infections(sim, who).and_then(|i| i.list.into_iter().find(|x| x.pathogen == p))
    {
        return Some(if path.carrier() {
            Compartment::Carrier
        } else if inf.load < path.shed_from {
            Compartment::Exposed
        } else {
            Compartment::Infectious
        });
    }
    (memory(sim, who, p) >= 0.5).then_some(Compartment::Immune)
}

/// Removes every tracked disease state (folded into a coarse representation).
pub(crate) fn clear(sim: &mut Sim, who: Ent) {
    if let Some(i) = infections(sim, who) {
        sim.cancel(i.event);
    }
    if let Some(c) = chronic(sim, who) {
        sim.cancel(c.event);
    }
    let v = who.view(&sim.world);
    v.set(Infections::default());
    v.set(Immunity::default());
    v.set(Chronic {
        onset_checked: sim.now(),
        ..Default::default()
    });
}

/// Gives a person from data what a world starting with prevalence would have given them.
pub(crate) fn seed_individual(sim: &mut Sim, who: Ent) {
    let Some(age) = crate::age(sim, who) else {
        return;
    };
    let role = crate::role(sim, who);
    let adult = life::is_adult(sim, who);
    let cat = catalog(sim).clone();
    for (p, path) in &cat.pathogens {
        if path.sexual_only() && !adult {
            continue;
        }
        let prev = band_value(&path.prevalence, age, role);
        if crate::rng(sim).unit() < prev {
            let state = if path.carrier() {
                Compartment::Carrier
            } else if crate::rng(sim).unit() < 0.4 {
                Compartment::Exposed
            } else {
                Compartment::Infectious
            };
            place_infection(sim, who, *p, state);
        }
    }
    let now = sim.now();
    for (c, d) in &cat.conditions {
        let prev = band_value(&d.prevalence, age, role);
        if crate::rng(sim).unit() < prev {
            let years = crate::rng(sim).unit() * (age - 1.0).max(0.0);
            add_chronic(
                sim,
                who,
                *c,
                crate::before(now, crate::from_days(years * 365.0)),
            );
            // People who know they have a controllable condition carry its medicine.
            if d.control > 0.0 {
                crate::pharma::prescribe_control(sim, who, *c);
            }
        }
    }
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(i) = infections(sim, who) {
        sim.cancel(i.event);
    }
    if let Some(c) = who.view(&sim.world).try_cloned::<&Community>() {
        sim.cancel(c.event);
    }
    if let Some(c) = chronic(sim, who) {
        sim.cancel(c.event);
    }
}

/// When an individual next catches something from the world beyond those simulated as individuals
/// (strangers in shops and on buses, the coarse population, other towns). That world is taken to be at the
/// endemic level the pathogens' `prevalence` describes, so its incidence is prevalence over the length of
/// an infection. Without it, a town of individuals would be rid of every infection for good once its first
/// cases recovered.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Community {
    pub event: EventId,
}

/// Infections per year `who` catches from outside, by pathogen, with its main route.
fn community_rates(sim: &Sim, who: Ent) -> Vec<(Ent, f64, Via)> {
    let age = crate::age(sim, who).unwrap_or(30.0);
    let role = crate::role(sim, who);
    let cat = catalog(sim);
    cat.pathogens
        .iter()
        .filter(|(_, p)| !p.sexual_only())
        .filter_map(|(e, p)| {
            let shedding = cat.courses.get(e).map(|c| c.1).unwrap_or(7.0).max(1.0);
            let rate = band_value(&p.prevalence, age, role) * 365.2425 / shedding;
            let via = p
                .routes
                .iter()
                .find(|r| !matches!(r.via, Via::Sexual | Via::Vertical | Via::Blood))?
                .via;
            (rate > 0.0).then_some((*e, rate, via))
        })
        .collect()
}

/// Schedules `who`'s next encounter with an infection from outside.
pub(crate) fn schedule_community(sim: &mut Sim, who: Ent) {
    let rate: f64 = community_rates(sim, who).iter().map(|c| c.1).sum();
    if let Some(c) = who.view(&sim.world).try_cloned::<&Community>() {
        sim.cancel(c.event);
    }
    if rate <= 0.0 {
        return;
    }
    let years = -crate::rng(sim).unit().max(1e-12).ln() / rate;
    let kind = sim.res::<Kinds>().community;
    let event = sim.schedule_in(crate::from_days(years * 365.2425), kind, who.0, 0);
    who.view(&sim.world).set(Community { event });
}

/// An encounter with an infection from outside: which one by its share of importation, by its main route,
/// with a dose that infects whoever is not immune.
fn community_encounter(sim: &mut Sim, who: Ent) {
    let cands = community_rates(sim, who);
    let total: f64 = cands.iter().map(|c| c.1).sum();
    let mut x = crate::rng(sim).unit() * total;
    if let Some((p, _, via)) = cands.into_iter().find(|c| {
        x -= c.1;
        x < 0.0
    }) {
        expose(sim, who, p, 3.0, via);
    }
    schedule_community(sim, who);
}

/// Simulates a naive adult's course: days from infection to shedding, then days shedding.
fn course(p: &Pathogen) -> (f64, f64) {
    let mut inf = Infection::default();
    let (mut t, mut start, mut end) = (0.0, None, None);
    let h = 1.0 / 96.0;
    while t < 365.0 {
        let (dl, di) = rates(p, &inf, 1.0, 0.0, 0.0);
        inf.load = (inf.load + dl * h).min(p.peak);
        inf.immune = (inf.immune + di * h).clamp(0.0, 1.0);
        t += h;
        if start.is_none() && inf.load >= p.shed_from {
            start = Some(t);
        }
        if start.is_some() && end.is_none() && inf.load < p.shed_from {
            end = Some(t);
            break;
        }
        if inf.load < 0.0 {
            break;
        }
    }
    let s = start.unwrap_or(t);
    (s, end.unwrap_or(365.0) - s)
}

struct Kinds {
    review: EventKind,
    chronic: EventKind,
    air: EventKind,
    community: EventKind,
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Pathogen>("body:Pathogen")?;
    sim.component::<ChronicDef>("body:ChronicDef")?;
    sim.component::<Infections>("body:Infections")?;
    sim.component::<Immunity>("body:Immunity")?;
    sim.component::<Chronic>("body:Chronic")?;
    sim.component::<Contamination>("body:Contamination")?;
    sim.component::<Ventilation>("body:Ventilation")?;
    sim.component::<Air>("body:Air")?;
    sim.component::<Breathing>("body:Breathing")?;
    sim.component::<Community>("body:Community")?;
    sim.world
        .component::<Ventilation>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.observable::<Infected>("body:Infected")?;
    sim.observable::<FellIll>("body:FellIll")?;
    sim.observable::<Recovered>("body:Recovered")?;
    sim.observable::<Flare>("body:Flare")?;
    let review_kind = sim.on_event("body:infections", |sim, ev| {
        let who = Ent(ev.subject);
        if infections(sim, who).is_some_and(|i| i.event == ev.id) && !crate::is_dead(sim, who) {
            review(sim, who);
        }
    })?;
    let chronic_kind = sim.on_event("body:chronic", |sim, ev| {
        let who = Ent(ev.subject);
        if chronic(sim, who).is_some_and(|c| c.event == ev.id) && !crate::is_dead(sim, who) {
            chronic_event(sim, who);
        }
    })?;
    let air_kind = sim.on_event("body:air", |sim, ev| {
        let place = Ent(ev.subject);
        if sim.is_alive(place) && air(sim, place).is_some() {
            update_place(sim, place);
        }
    })?;
    let community_kind = sim.on_event("body:community", |sim, ev| {
        let who = Ent(ev.subject);
        if who
            .view(&sim.world)
            .try_cloned::<&Community>()
            .is_some_and(|c| c.event == ev.id)
            && !crate::is_dead(sim, who)
        {
            community_encounter(sim, who);
        }
    })?;
    sim.insert_res(Kinds {
        review: review_kind,
        chronic: chronic_kind,
        air: air_kind,
        community: community_kind,
    });
    sim.insert_res(Catalog::default());
    sim.on_ready(|sim| {
        let mut cat = Catalog::default();
        // By def id, so that seeded draws do not depend on entity ids.
        let mut defs: Vec<(String, Ent)> =
            sim.defs.iter().map(|(n, e)| (n.to_string(), e)).collect();
        defs.sort();
        let (mut ps, mut cs) = (Vec::new(), Vec::new());
        for (_, e) in &defs {
            let v = e.view(&sim.world);
            if let Some(p) = v.try_cloned::<&Pathogen>() {
                ps.push((*e, p));
            }
            if let Some(c) = v.try_cloned::<&ChronicDef>() {
                cs.push((*e, c));
            }
            if v.has(worldsim_base::body::BodyPlan::id()) {
                cat.roles.insert(*e, crate::plan_role(sim, *e));
                let o = v
                    .try_cloned::<&crate::repro::Offspring>()
                    .unwrap_or_default();
                cat.offspring
                    .insert(*e, o.plans.iter().map(|x| (x.plan, x.weight)).collect());
            }
        }
        for (e, p) in &ps {
            cat.courses.insert(*e, course(p));
        }
        cat.pathogens = ps;
        cat.conditions = cs;
        sim.insert_res(cat);
        Ok(())
    });

    sim.subscribe::<Moved>(|sim, m| {
        if let Some(from) = m.from
            && let Some(b) = breathing(sim, m.who)
            && b.place == from
        {
            let v = ventilation(sim, from);
            let mut a = air(sim, from).unwrap_or_default();
            for e in a.list.iter_mut() {
                advance(e, sim.now(), v);
            }
            // The mover inhaled the old place's air until now; settle against it, not the new one.
            let rate = breath(sim, m.who);
            let mut doses = Vec::new();
            for e in &a.list {
                let mark = b
                    .marks
                    .iter()
                    .find(|(p, _)| *p == e.pathogen)
                    .map(|(_, x)| *x)
                    .unwrap_or(0.0);
                doses.push((e.pathogen, (e.cum - mark).max(0.0) * rate));
            }
            m.who.view(&sim.world).set(Breathing {
                place: Ent::NONE,
                marks: Vec::new(),
            });
            for (p, d) in doses {
                expose(sim, m.who, p, d, Via::Airborne);
            }
            if a.list.iter().any(|e| e.emission > 0.0) || is_emitter(sim, m.who) {
                update_place(sim, from);
            }
        }
        if air(sim, m.to).is_some() || is_emitter(sim, m.who) {
            update_place(sim, m.to);
        } else {
            m.who.view(&sim.world).set(Breathing {
                place: m.to,
                marks: Vec::new(),
            });
        }
    });
    sim.subscribe::<Uttered>(|sim, u| {
        let Some(infs) = infections(sim, u.speaker) else {
            return;
        };
        let seconds = sim
            .def(&u.act)
            .and_then(|a| {
                a.view(&sim.world)
                    .try_cloned::<&worldsim_base::builtin::SpeechAct>()
            })
            .map(|a| a.seconds as f64)
            .unwrap_or(3.0);
        let mut doses = Vec::new();
        for inf in &infs.list {
            let Some(p) = pathogen(sim, inf.pathogen) else {
                continue;
            };
            if let Some(r) = p.route(Via::Droplet) {
                doses.push((
                    inf.pathogen,
                    r.strength * shedding(&p, inf) * seconds / 3600.0,
                ));
            }
        }
        for to in u.to.clone() {
            for (p, d) in &doses {
                expose(sim, to, *p, *d, Via::Droplet);
            }
        }
    });
    sim.subscribe::<ActionStarted>(|sim, s| {
        if s.request.action == "needs:eat"
            && let Some(&food) = s.request.targets.first()
        {
            ingest(sim, s.actor, food);
        }
    });
    sim.subscribe::<ActionCompleted>(|sim, s| {
        if matches!(
            s.request.action.as_str(),
            "base:take" | "base:put" | "base:drop"
        ) && let Some(&item) = s.request.targets.first()
            && sim.is_alive(item)
        {
            handle(sim, s.actor, item);
        }
    });
    Ok(())
}

fn is_emitter(sim: &Sim, who: Ent) -> bool {
    infections(sim, who).is_some_and(|i| {
        i.list.iter().any(|x| {
            pathogen(sim, x.pathogen)
                .is_some_and(|p| p.route(Via::Airborne).is_some() && shedding(&p, x) > 0.0)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flu() -> Pathogen {
        Pathogen {
            routes: vec![Route {
                via: Via::Airborne,
                strength: 30.0,
                barrier: 0.9,
            }],
            growth: 5.0,
            peak: 7.0,
            shed_from: 4.0,
            onset_days: 4.0,
            clearance: 6.5,
            memory_days: 700.0,
            protection: 0.9,
            symptoms: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn courses_have_incubation_and_recovery() {
        let (inc, shed) = course(&flu());
        assert!((0.5..3.0).contains(&inc), "{inc}");
        assert!((2.0..10.0).contains(&shed), "{shed}");
    }

    #[test]
    fn air_reaches_equilibrium_and_accumulates() {
        let v = Ventilation {
            volume_m3: 50.0,
            air_changes_per_hour: 2.0,
        };
        let mut e = AirEntry {
            emission: 100.0,
            ..Default::default()
        };
        advance(&mut e, Time(0) + Duration::hours(10), v);
        assert!((e.conc - 1.0).abs() < 1e-6, "{}", e.conc);
        // cum ≈ c_eq·t − c_eq/λ for long t
        assert!((e.cum - (10.0 - 0.5)).abs() < 1e-3, "{}", e.cum);
    }
}
