//! The body: injury, disease, reproduction, sex, hygiene, the bodily basics and body measurements.
//!
//! Every process here is event-driven. Continuous quantities are lazy [`Level`]s or closed-form curves
//! with an event scheduled where something happens (a bladder reaches urgency, a wound stops bleeding,
//! labor starts). Nonlinear processes with no closed form (pathogen load against an immune response,
//! wound infection) are integrated in steps sized by their own rates, and only while they are active.
//!
//! Modules:
//! - [`measure`]: body measurements in millimetres and grams, which clothing reads for fit;
//! - [`basics`]: bladder, bowel, cleanliness, sweat and hair;
//! - [`injury`]: wounds, bleeding and blood volume, pain, healing, wound infection, scars, impairment;
//! - [`disease`]: pathogens, within-host dynamics, immunity, symptoms, transmission, chronic conditions;
//! - [`pharma`]: medicines and other substances (alcohol, caffeine, nicotine, cannabis, food toxins): their
//!   kinetics, effects, intoxication, tolerance and withdrawal, regimens and habits;
//! - [`repro`]: menstrual cycle, fertility, conception, pregnancy, labor, birth, postpartum, lactation;
//! - [`sex`]: arousal, drive, invitations and consent as participation, sexual acts, contraception and
//!   their consequences (the physical side only: what is said about sex is the social area's);
//! - [`sleep`]: whether someone is asleep or aware; [`ingest`]: whether someone is eating;
//! - [`appear`]: what an observer perceives of a body from where they are, past what covers it;
//! - [`carry`]: hands an injury leaves unable to hold, and what fits in the mouth, vagina and anus;
//! - [`chosen`]: what a character creator chose about a body, which its generation keeps;
//! - [`looks`]: skin, eyes, hair (colour, greying, loss, cut, style, dye), freckles, moles, birthmarks,
//!   tattoos, teeth and gums, the scalp; [`styling`]: shaving, haircuts, dyeing, doing hair, brushing
//!   teeth, tattooing, and the upkeep people do;
//! - [`coarse`]: the population-level forms (incidence, prevalence, pregnancies, births, deaths), as a
//!   stage of `base:population`.
//!
//! [`Condition`] is the summary other areas read: pain, temperature, symptoms, mobility, consciousness.
//! Being asleep, conscious and eating are the body's state, and other areas read them here
//! ([`sleep::asleep`], [`sleep::aware`], [`ingest::ingesting`]) rather than by anyone's action ids. What
//! people go through in their bodies (dying, injury, illness, losing a pregnancy, a child born) the body
//! tells the mind.

pub mod appear;
pub mod basics;
pub mod carry;
pub mod chosen;
pub mod coarse;
pub mod disease;
mod felt;
pub mod ingest;
pub mod injury;
pub mod looks;
pub mod measure;
pub mod pharma;
pub mod repro;
pub mod sex;
pub mod sleep;
pub mod styling;

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::form::{Form, Slot};
use worldsim_base::rng::Rng;
use worldsim_base::{Appeared, Leaving, Refusal, WorldRng, decide, life, population, space};
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Duration, Ent, EventKind, Sim, Time};

/// Reads a component of an entity that may have been deleted.
macro_rules! getter {
    ($(#[$m:meta])* $vis:vis fn $name:ident -> $t:ty) => {
        $(#[$m])*
        $vis fn $name(sim: &worldsim_engine::Sim, e: worldsim_engine::Ent) -> Option<$t> {
            if !sim.is_alive(e) {
                return None;
            }
            e.view(&sim.world).try_cloned::<&$t>()
        }
    };
}
pub(crate) use getter;

/// Reproductive anatomy, on part kinds (`base:part/vulva`, `base:part/penis`). Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Reproductive {
    /// Ovaries, uterus, vagina: menstruates, ovulates, can gestate.
    #[default]
    Uterine,
    /// Testes, penis: produces sperm.
    Seminal,
}

/// The reproductive anatomy of `who`'s body. Differences in development (puberty, growth) follow it too.
pub fn role(sim: &Sim, who: Ent) -> Option<Reproductive> {
    let body = who
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()?;
    body.parts
        .iter()
        .find_map(|p| p.view(&sim.world).try_cloned::<&Reproductive>())
}

/// The role of a body plan's anatomy, without a person.
pub fn plan_role(sim: &Sim, plan: Ent) -> Option<Reproductive> {
    let bp = plan
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::BodyPlan>()?;
    bp.parts
        .iter()
        .find_map(|p| p.kind.view(&sim.world).try_cloned::<&Reproductive>())
}

/// Age in fractional years at `t`.
pub fn age_at(sim: &Sim, who: Ent, t: Time) -> Option<f64> {
    life::born(sim, who).map(|b| (t - b).as_hours_f64() / (24.0 * 365.2425))
}

pub fn age(sim: &Sim, who: Ent) -> Option<f64> {
    age_at(sim, who, sim.now())
}

pub(crate) fn hours(d: Duration) -> f64 {
    d.as_hours_f64()
}

pub(crate) fn days(d: Duration) -> f64 {
    d.as_hours_f64() / 24.0
}

pub(crate) fn from_hours(h: f64) -> Duration {
    Duration::from_secs_f64(h.max(0.0) * 3600.0)
}

pub(crate) fn from_days(d: f64) -> Duration {
    from_hours(d * 24.0)
}

/// The instant `d` before `t`.
pub(crate) fn before(t: Time, d: Duration) -> Time {
    Time(t.0.saturating_sub(d.0.min(i64::MAX as u64) as i64))
}

pub(crate) fn rng(sim: &mut Sim) -> &mut Rng {
    &mut sim.single_mut::<WorldRng>().0
}

/// Poisson-distributed count with mean `mean` (small means by inversion, large by normal approximation).
pub(crate) fn poisson(rng: &mut Rng, mean: f64) -> u32 {
    if mean <= 0.0 {
        return 0;
    }
    if mean > 30.0 {
        return (mean + mean.sqrt() * rng.normal()).round().max(0.0) as u32;
    }
    let l = (-mean).exp();
    let mut k = 0;
    let mut p = rng.unit();
    while p > l {
        k += 1;
        p *= rng.unit();
    }
    k
}

/// Binomial draw: exact for small `n`, normal approximation for large.
pub(crate) fn binomial(rng: &mut Rng, n: u32, p: f64) -> u32 {
    let p = p.clamp(0.0, 1.0);
    if n == 0 || p == 0.0 {
        return 0;
    }
    if p == 1.0 {
        return n;
    }
    if n <= 64 {
        return (0..n).filter(|_| rng.unit() < p).count() as u32;
    }
    let mean = n as f64 * p;
    let sd = (mean * (1.0 - p)).sqrt();
    (mean + sd * rng.normal()).round().clamp(0.0, n as f64) as u32
}

/// People directly in `place`.
pub fn people_in(sim: &Sim, place: Ent) -> Vec<Ent> {
    space::contents(sim, place)
        .into_iter()
        .filter(|e| life::is_person(sim, *e) && !is_dead(sim, *e))
        .collect()
}

/// Whether `item` is within reach of `actor`: carried, or in the same place and not held by someone else.
pub fn reachable(sim: &Sim, actor: Ent, item: Ent) -> bool {
    if space::is_within(sim, item, actor) {
        return true;
    }
    if space::place_of(sim, item) != space::place_of(sim, actor) {
        return false;
    }
    let mut c = space::container(sim, item);
    while let Some(holder) = c {
        if holder.view(&sim.world).has(space::Place::id()) {
            return true;
        }
        if life::is_person(sim, holder) {
            return false;
        }
        c = space::container(sim, holder);
    }
    true
}

/// Items within reach of `actor` (carried, or in their place at any depth and not held by another person)
/// that `keep` accepts.
pub fn items_near(sim: &Sim, actor: Ent, keep: impl Fn(Ent) -> bool) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut stack = vec![actor];
    if let Some(here) = space::place_of(sim, actor) {
        stack.push(here);
    }
    while let Some(c) = stack.pop() {
        for e in space::contents(sim, c) {
            if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
                continue;
            }
            if keep(e) {
                out.push(e);
            }
            stack.push(e);
        }
    }
    out
}

/// The nearest place (within `hops` exits) holding an item `keep` accepts. Trips go there in one `base:go`,
/// which walks the whole route: proposing only the first step lets another pull turn someone round halfway.
pub fn nearest_with(sim: &Sim, from: Ent, hops: usize, keep: impl Fn(Ent) -> bool) -> Option<Ent> {
    use std::collections::{HashSet, VecDeque};
    let mut seen = HashSet::from([from]);
    let mut queue = VecDeque::new();
    for ex in space::exits(sim, from) {
        if seen.insert(ex.to) {
            queue.push_back((ex.to, 1));
        }
    }
    while let Some((place, n)) = queue.pop_front() {
        let mut stack = vec![place];
        while let Some(c) = stack.pop() {
            for e in space::contents(sim, c) {
                if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
                    continue;
                }
                if keep(e) {
                    return Some(place);
                }
                stack.push(e);
            }
        }
        if n < hops {
            for ex in space::exits(sim, place) {
                if seen.insert(ex.to) {
                    queue.push_back((ex.to, n + 1));
                }
            }
        }
    }
    None
}

// ----- condition, consciousness and death ---------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Symptom {
    pub name: String,
    /// 0 (absent) to 1 (as bad as it gets).
    pub intensity: f32,
}

/// What a person's body is like right now, summarised for other areas (mind, social, the client).
/// Recomputed whenever something in the body changes; never the source of truth for any process.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Condition {
    /// 0 (none) to 1 (unbearable), after painkillers.
    pub pain: f32,
    /// Core body temperature in °C.
    pub temperature_c: f32,
    /// Fraction of normal blood volume lost.
    pub blood_loss: f32,
    pub conscious: bool,
    /// 1 walks normally, 0 cannot walk.
    pub mobility: f32,
    /// 1 uses hands normally, 0 cannot.
    pub dexterity: f32,
    pub nausea: f32,
    /// Tiredness from illness, blood loss, pregnancy and pain, on top of ordinary fatigue.
    pub malaise: f32,
    pub symptoms: Vec<Symptom>,
    /// 0 (clean) to 1 (reeks): how a person smells to others.
    pub odor: f32,
    /// Weeks since conception, while pregnant.
    #[serde(default)]
    pub pregnant_weeks: Option<f32>,
    pub in_labor: bool,
    pub menstruating: bool,
    /// Depression of the nervous system by what is in the body, 0 (sober) to 1: clumsy and slurring from
    /// about 0.15, unconscious from 0.8, fatal from [`pharma::FATAL_DEPRESSION`].
    #[serde(default)]
    pub intoxication: f32,
    /// Lifted mood from what is in the body, 0 to 1.
    #[serde(default)]
    pub euphoria: f32,
    /// Alertness from stimulants, 0 to 1.
    #[serde(default)]
    pub stimulation: f32,
}

impl Default for Condition {
    fn default() -> Self {
        Condition {
            pain: 0.0,
            temperature_c: 37.0,
            blood_loss: 0.0,
            conscious: true,
            mobility: 1.0,
            dexterity: 1.0,
            nausea: 0.0,
            malaise: 0.0,
            symptoms: Vec::new(),
            odor: 0.0,
            pregnant_weeks: None,
            in_labor: false,
            menstruating: false,
            intoxication: 0.0,
            euphoria: 0.0,
            stimulation: 0.0,
        }
    }
}

impl Condition {
    pub fn symptom(&self, name: &str) -> f32 {
        self.symptoms
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.intensity)
            .unwrap_or(0.0)
    }
    /// Raises a symptom to at least `intensity`.
    pub(crate) fn raise(&mut self, name: &str, intensity: f32) {
        if intensity <= 0.005 {
            return;
        }
        match self.symptoms.iter_mut().find(|s| s.name == name) {
            Some(s) => s.intensity = s.intensity.max(intensity.min(1.0)),
            None => self.symptoms.push(Symptom {
                name: name.to_string(),
                intensity: intensity.min(1.0),
            }),
        }
    }
    /// Adds a pain source. The worst pain dominates; lesser ones add a little of the headroom left.
    pub(crate) fn add_pain(&mut self, p: f32) {
        let p = p.clamp(0.0, 1.0);
        let (hi, lo) = if p > self.pain {
            (p, self.pain)
        } else {
            (self.pain, p)
        };
        self.pain = hi + 0.3 * lo * (1.0 - hi);
    }
}

getter!(pub fn condition -> Condition);

/// A dead body. The person stays in the world as a corpse; they no longer act.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Dead {
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub at: Time,
    pub cause: String,
}

getter!(pub fn dead -> Dead);

pub fn is_dead(sim: &Sim, who: Ent) -> bool {
    sim.is_alive(who) && who.view(&sim.world).has(Dead::id())
}

/// Someone died. `cause` is a namespaced id or a pathogen/condition def id.
#[derive(Serialize, Clone, Debug)]
pub struct Died {
    pub who: Ent,
    pub cause: String,
    pub at: Time,
}

/// Lost or regained consciousness.
#[derive(Serialize, Clone, Debug)]
pub struct ConsciousnessChanged {
    pub who: Ent,
    pub conscious: bool,
}

/// Body fluids or dirt that ended up somewhere they shouldn't: on the person's skin and whatever they
/// wear. Clothing listens to dirty garments; social listens to notice.
#[derive(Serialize, Clone, Debug)]
pub struct Soiled {
    pub who: Ent,
    /// `urine`, `feces`, `vomit`, `blood`, `menstrual_blood`, `semen`, `vaginal_fluid`, `sweat`, `breast_milk`.
    pub what: String,
    /// Millilitres (grams for feces).
    pub amount_ml: f32,
    /// Part key where it is, when it is local.
    pub part: Option<String>,
}

/// Ends a person's life. Idempotent.
pub fn die(sim: &mut Sim, who: Ent, cause: &str) {
    if !sim.is_alive(who) || is_dead(sim, who) {
        return;
    }
    agency::interrupt(sim, who);
    let now = sim.now();
    let v = who.view(&sim.world);
    v.set(Dead {
        at: now,
        cause: cause.to_string(),
    });
    v.remove(agency::Agent::id());
    v.remove(agency::External::id());
    v.remove(agency::AwaitingInput::id());
    // A corpse is no longer part of the living population a coarse representation counts.
    v.remove(population::Member::id());
    let mut c = condition(sim, who).unwrap_or_default();
    c.conscious = false;
    c.mobility = 0.0;
    c.dexterity = 0.0;
    who.view(&sim.world).set(c);
    stop_processes(sim, who);
    sim.emit(Died {
        who,
        cause: cause.to_string(),
        at: now,
    });
}

/// Cancels every scheduled body event of `who` (on death or when they leave the world).
fn stop_processes(sim: &mut Sim, who: Ent) {
    basics::stop(sim, who);
    injury::stop(sim, who);
    disease::stop(sim, who);
    repro::stop(sim, who);
    sex::stop(sim, who);
    measure::stop(sim, who);
    pharma::stop(sim, who);
    if let Some(m) = mortality(sim, who) {
        sim.cancel(m.event);
    }
}

/// Recomputes [`Condition`] from every process, and acts on what follows from it: losing consciousness,
/// dying of blood loss or tissue damage.
pub fn refresh(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || is_dead(sim, who) || !life::is_person(sim, who) {
        return;
    }
    let old = condition(sim, who).unwrap_or_default();
    let mut c = Condition {
        conscious: true,
        ..Default::default()
    };
    injury::contribute(sim, who, &mut c);
    disease::contribute(sim, who, &mut c);
    repro::contribute(sim, who, &mut c);
    basics::contribute(sim, who, &mut c);
    pharma::contribute(sim, who, &mut c);
    carry::contribute(sim, who, &mut c);
    c.mobility = c.mobility.clamp(0.0, 1.0);
    c.dexterity = c.dexterity.clamp(0.0, 1.0);
    c.malaise = c.malaise.clamp(0.0, 1.0);
    c.symptoms
        .sort_by(|a, b| b.intensity.total_cmp(&a.intensity));
    if c.blood_loss >= injury::FATAL_BLOOD_LOSS {
        die(sim, who, "body:blood_loss");
        return;
    }
    if let Some(cause) = disease::fatal(sim, who) {
        die(sim, who, &cause);
        return;
    }
    if c.intoxication >= pharma::FATAL_DEPRESSION {
        let cause = pharma::overdose_cause(sim, who);
        die(sim, who, &cause);
        return;
    }
    // Hypovolaemic shock, or pain past what the body tolerates awake.
    c.conscious =
        c.blood_loss < injury::FAINT_BLOOD_LOSS && c.pain < 0.985 && c.symptom("coma") < 0.5;
    let changed_consciousness = c.conscious != old.conscious;
    if c != old {
        who.view(&sim.world).set(c.clone());
    }
    if changed_consciousness {
        if !c.conscious {
            agency::interrupt(sim, who);
        }
        sim.emit(ConsciousnessChanged {
            who,
            conscious: c.conscious,
        });
        agency::rouse(sim, who);
    }
}

// ----- background mortality ------------------------------------------------------------------------------

/// Deaths not modelled as a specific process (old age, the many rare causes), as a Gompertz hazard
/// `a·e^(b·age)` per year plus a first-year term. Calibrated to a modern high-income life table (life
/// expectancy near 80).
pub const GOMPERTZ_A: f64 = 4.5e-5;
pub const GOMPERTZ_B: f64 = 0.088;
pub const INFANT_HAZARD: f64 = 0.004;

/// Background mortality hazard per year at `age_years`, with a multiplier for chronic conditions.
pub fn mortality_hazard(age_years: f64, multiplier: f64) -> f64 {
    let infant = if age_years < 1.0 { INFANT_HAZARD } else { 0.0 };
    (GOMPERTZ_A * (GOMPERTZ_B * age_years).exp() + infant) * multiplier
}

/// When an individual's background death is due; re-drawn whenever its hazard multiplier changes.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Mortality {
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub due: Time,
    pub multiplier: f64,
    pub event: worldsim_engine::EventId,
}

getter!(pub fn mortality -> Mortality);

/// Draws the time of background death from the Gompertz hazard conditional on surviving to now.
pub(crate) fn schedule_mortality(sim: &mut Sim, who: Ent) {
    let Some(a) = age(sim, who) else { return };
    let mult = disease::mortality_multiplier(sim, who);
    if let Some(m) = mortality(sim, who) {
        sim.cancel(m.event);
    }
    // Two independent hazards: the Gompertz one, inverted in closed form (its cumulative hazard from `a`
    // to `a + x` is A/B·(e^(B(a+x)) − e^(Ba))·mult), and the constant first-year one.
    let target = -rng(sim).unit().max(1e-300).ln();
    let mut years =
        ((GOMPERTZ_B * a).exp() + target * GOMPERTZ_B / (GOMPERTZ_A * mult)).ln() / GOMPERTZ_B - a;
    if a < 1.0 {
        let infant = -rng(sim).unit().max(1e-300).ln() / (INFANT_HAZARD * mult);
        if infant < 1.0 - a {
            years = years.min(infant);
        }
    }
    let due = sim.now() + from_days(years.clamp(0.0, 200.0) * 365.2425);
    let kind = sim.res::<Kinds>().mortality;
    let event = sim.schedule(due, kind, who, 0);
    who.view(&sim.world).set(Mortality {
        due,
        multiplier: mult,
        event,
    });
}

// ----- registration ----------------------------------------------------------------------------------------

pub(crate) struct Kinds {
    pub mortality: EventKind,
}

/// Whether `who` can do anything at all, and how fast. Unconscious people only lie there; people who
/// cannot walk do not walk.
fn constraint(sim: &Sim, who: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let Some(c) = condition(sim, who) else {
        return Ok(());
    };
    if !c.conscious && req.kind() != "base:wait" {
        return Err(Refusal::new(
            "body:unconscious",
            life::display_name(sim, who),
        ));
    }
    if req.kind() == "base:go" && c.mobility < 0.12 {
        return Err(Refusal::new(
            "body:cannot_walk",
            life::display_name(sim, who),
        ));
    }
    if c.in_labor && !repro::allowed_in_labor(sim, who, req) {
        return Err(Refusal::new("body:in_labor", life::display_name(sim, who)));
    }
    Ok(())
}

fn pace(sim: &Sim, who: Ent, req: &ActionRequest) -> f64 {
    let Some(c) = condition(sim, who) else {
        return 1.0;
    };
    let general = 1.0 + 0.6 * c.malaise as f64 + 0.4 * c.pain as f64;
    match req.kind() {
        "base:go" => general / (c.mobility as f64).max(0.12),
        "base:take" | "base:put" => general / (c.dexterity as f64).max(0.2),
        _ => general,
    }
}

fn appeared(sim: &mut Sim, who: Ent) {
    if !life::is_person(sim, who) || is_dead(sim, who) {
        return;
    }
    measure::setup(sim, who);
    basics::setup(sim, who);
    looks::setup(sim, who, &[]);
    chosen::done(sim, who);
    injury::setup(sim, who);
    pharma::setup(sim, who);
    disease::setup(sim, who);
    repro::setup(sim, who);
    sex::setup(sim, who);
    if mortality(sim, who).is_none() {
        schedule_mortality(sim, who);
    }
    refresh(sim, who);
}

/// The operation of doing something to or with a person (tending, hitting, doing their hair, sex), in the
/// ways a person affords. The person is the first target; what it is done with (a bandage, a weapon) the
/// second.
pub const TOUCH: &str = "body:touch";

/// A request to do something to or with someone the way affordance `how` does it.
pub fn touching(how: &str) -> ActionRequest {
    ActionRequest::afforded(TOUCH, how)
}

pub struct BodyMod;

impl Mod for BodyMod {
    fn id(&self) -> &str {
        "body"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<Reproductive>("body:Reproductive")?;
        sim.world
            .component::<Reproductive>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
        sim.component::<Condition>("body:Condition")?;
        sim.component::<Dead>("body:Dead")?;
        sim.component::<Mortality>("body:Mortality")?;
        sim.observable::<Died>("body:Died")?;
        sim.observable::<ConsciousnessChanged>("body:ConsciousnessChanged")?;
        sim.observable::<Soiled>("body:Soiled")?;

        let mortality = sim.on_event("body:mortality", |sim, ev| {
            let who = ev.subject;
            if mortality(sim, who).is_some_and(|m| m.event == ev.id) {
                die(sim, who, "body:natural_causes");
            }
        })?;
        sim.insert_res(Kinds { mortality });

        agency::define(
            sim,
            agency::ActionDef::new(TOUCH).form(
                Form::new()
                    .object("someone", &["base:Person"])
                    .slot(Slot::new("with", &[]).optional()),
            ),
        )?;
        sleep::register(sim)?;
        ingest::register(sim)?;
        felt::register(sim);
        measure::register(sim)?;
        basics::register(sim)?;
        injury::register(sim)?;
        pharma::register(sim)?;
        appear::register(sim);
        disease::register(sim)?;
        repro::register(sim)?;
        sex::register(sim)?;
        looks::register(sim)?;
        chosen::register(sim)?;
        styling::register(sim)?;
        coarse::register(sim)?;
        carry::register(sim)?;

        agency::add_constraint(sim, constraint);
        agency::add_pace(sim, pace);

        sim.subscribe::<Appeared>(|sim, a| appeared(sim, a.who));
        // A newborn takes after their parents.
        sim.subscribe::<life::Birth>(|sim, b| {
            let parents: Vec<Ent> = std::iter::once(b.mother).chain(b.father).collect();
            if let Some(l) = looks::generate(sim, b.child, &parents) {
                b.child.view(&sim.world).set(l);
            }
        });
        sim.subscribe::<Leaving>(|sim, l| {
            disease::leaving(sim, l.who);
            stop_processes(sim, l.who);
        });

        // Illness, pain and blood loss make resting attractive and everything else less so; nausea puts
        // people off eating.
        decide::add_appraiser(sim, |sim, who, req| {
            let Some(c) = condition(sim, who) else {
                return 0.0;
            };
            let unwell = (c.malaise + c.pain * 0.7 + c.nausea * 0.3).min(1.5) as f64;
            if agency::sleeps_through(sim, req.kind()) {
                return unwell * 0.8;
            }
            if ingest::eats(sim, req.kind()) {
                return -(c.nausea as f64) * 1.5;
            }
            match req.kind() {
                "base:wait" => unwell * 0.3,
                "base:go" => -unwell * 0.5,
                _ => 0.0,
            }
        });

        sim.on_new_world(|sim| {
            coarse::ready(sim);
            // People present from data get what a coarse representation would have given them.
            let mut people = Vec::new();
            sim.world
                .query::<()>()
                .with(life::Person::id())
                .build()
                .each_entity(|e, _| people.push(Ent::from(e)));
            for p in people {
                if !p.view(&sim.world).has(population::Member::id()) {
                    disease::seed_individual(sim, p);
                    repro::seed_individual(sim, p);
                }
                // People present from data appeared before the pathogens were catalogued.
                disease::schedule_community(sim, p);
                refresh(sim, p);
            }
            Ok(())
        });
        Ok(())
    }
}

/// A random stream for what is invented about a person, keyed by what identifies them across
/// resolutions (birth instant and body plan), so that a person refined again comes out the same.
pub(crate) fn person_rng(sim: &Sim, who: Ent, salt: u64) -> Rng {
    let seed = sim
        .world
        .try_cloned::<&worldsim_base::WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let born = life::born(sim, who).map(|t| t.0 as u64).unwrap_or(who.0);
    let plan = who
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()
        .and_then(|b| sim.defs.name_of(b.plan).map(str::to_string))
        .unwrap_or_default();
    let plan_key = plan.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    Rng::keyed(seed, &[born, plan_key, salt])
}
