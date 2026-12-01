//! The body at population level: incidence, prevalence, pregnancies, births and deaths for people held as
//! a coarse [`Population`].
//!
//! For each cohort (body plan × birth year) of a coarse population, [`PopulationHealth`] counts people per
//! infection compartment (exposed, infectious, carrier, immune) and pathogen, per chronic condition, per
//! week of pregnancy, and postpartum. It evolves in stochastic steps (binomial draws; daily while an acute
//! infection circulates, weekly otherwise):
//!
//! - **transmission**: well-mixed SEIR within the population with each pathogen's community R0 and the
//!   incubation and infectious periods taken from its within-host model, so both resolutions share one
//!   biology; sexually transmitted pathogens mix only among cohorts that are all adults; plus importation,
//!   and exposure to the place's air from individuals passing through;
//! - **deaths**: background (Gompertz, raised by chronic conditions) and from infection, with the case
//!   fatality the within-host damage model implies; they remove people from the base cohorts;
//! - **pregnancy and birth**: conceptions at the setting's age-specific fertility, week-by-week loss
//!   hazards and labor onset as for individuals; births add people to the base cohorts;
//! - **chronic conditions**: onset by age-specific incidence.
//!
//! The transition joins `base:population` as a stage. Refining hands each tracked state to members of the
//! right cohort (sexual infections and pregnancies only to adults); coarsening counts the members' states
//! and removes them from the individuals. The ledger conserves every count exactly.

use crate::disease::{self, Compartment, Pathogen, band_value};
use crate::{Reproductive, getter};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use worldsim_base::body::Body;
use worldsim_base::life::Born;
use worldsim_base::population::{self, Cohort, Member, Populated, Population};
use worldsim_base::{calendar, life};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Ledger, Plan, Sim, Time, Transition};

/// Setting-level demography. A world singleton; setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Demography {
    /// Live births per woman per year, by age (age-specific fertility).
    pub births_per_year: Vec<disease::AgeBand>,
    /// Fraction of a population's people in its place's shared air at any time.
    pub presence: f64,
}

impl Demography {
    pub fn birth_rate(&self, age: f64) -> f64 {
        band_value(&self.births_per_year, age, None)
    }
}

pub fn demography(sim: &Sim) -> Demography {
    sim.world.try_cloned::<&Demography>().unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct InfCount {
    pub pathogen: Ent,
    /// 0 exposed, 1 infectious, 2 carrier, 3 immune.
    pub compartment: u8,
    pub count: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CohortHealth {
    pub plan: Ent,
    pub born_year: i32,
    pub infections: Vec<InfCount>,
    pub conditions: Vec<(Ent, u32)>,
    /// Pregnant, by whole weeks since conception (implanted pregnancies only).
    pub pregnant: Vec<u32>,
    pub postpartum: u32,
}

/// The coarse representation, on a populated place while its people are not individuals.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PopulationHealth {
    pub cohorts: Vec<CohortHealth>,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    #[serde(with = "calendar::serde_time")]
    pub week_at: Time,
    /// Cumulative air exposure in the place already accounted for, per pathogen.
    pub air_marks: Vec<(Ent, f64)>,
    #[serde(default)]
    pub event: EventId,
}

/// Marks a populated place whose body state is held by individuals.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Detailed;

getter!(pub fn health -> PopulationHealth);

/// What happened in a coarse population over a step.
#[derive(Serialize, Clone, Debug, Default)]
pub struct PopulationEvents {
    pub place: Ent,
    pub births: u32,
    pub deaths: u32,
    pub infections: u32,
    pub pregnancy_losses: u32,
}

const WEEKS: usize = 44;
const IMMUNE: u8 = 3;

fn comp_index(c: Compartment) -> u8 {
    match c {
        Compartment::Exposed => 0,
        Compartment::Infectious => 1,
        Compartment::Carrier => 2,
        Compartment::Immune => 3,
    }
}

fn comp_of(i: u8) -> Compartment {
    Compartment::ALL[i.min(3) as usize]
}

fn year_key(year: i32) -> u64 {
    (year as i64 + (1 << 31)) as u64
}

fn this_year(sim: &Sim) -> i32 {
    calendar::to_civil(sim.now()).year as i32
}

/// Everyone in a cohort born in `year` is an adult at `now` (so sexual-only states may go to any of them).
fn all_adult(year: i32, now_year: i32) -> bool {
    now_year - year > life::ADULT_AGE_YEARS as i32
}

impl CohortHealth {
    fn inf(&mut self, p: Ent, c: u8) -> &mut u32 {
        if let Some(i) = self
            .infections
            .iter()
            .position(|x| x.pathogen == p && x.compartment == c)
        {
            return &mut self.infections[i].count;
        }
        self.infections.push(InfCount {
            pathogen: p,
            compartment: c,
            count: 0,
        });
        &mut self.infections.last_mut().unwrap().count
    }
    fn get_inf(&self, p: Ent, c: u8) -> u32 {
        self.infections
            .iter()
            .find(|x| x.pathogen == p && x.compartment == c)
            .map(|x| x.count)
            .unwrap_or(0)
    }
    fn cond(&mut self, c: Ent) -> &mut u32 {
        if let Some(i) = self.conditions.iter().position(|x| x.0 == c) {
            return &mut self.conditions[i].1;
        }
        self.conditions.push((c, 0));
        &mut self.conditions.last_mut().unwrap().1
    }
    fn ledger(&self, l: &mut Ledger) {
        let y = year_key(self.born_year);
        let plan = self.plan.0;
        for i in &self.infections {
            l.add(
                &format!(
                    "body:inf/{}/{}/{plan}",
                    i.pathogen.0,
                    comp_of(i.compartment).name()
                ),
                y,
                i.count as i64,
            );
        }
        for (c, n) in &self.conditions {
            l.add(&format!("body:chronic/{}/{plan}", c.0), y, *n as i64);
        }
        for (w, n) in self.pregnant.iter().enumerate() {
            l.add(&format!("body:pregnant/{w}/{plan}"), y, *n as i64);
        }
        l.add(
            &format!("body:postpartum/{plan}"),
            y,
            self.postpartum as i64,
        );
    }
}

fn cohort_mut(h: &mut PopulationHealth, plan: Ent, year: i32) -> &mut CohortHealth {
    if let Some(i) = h
        .cohorts
        .iter()
        .position(|c| c.plan == plan && c.born_year == year)
    {
        return &mut h.cohorts[i];
    }
    h.cohorts.push(CohortHealth {
        plan,
        born_year: year,
        pregnant: vec![0; WEEKS],
        ..Default::default()
    });
    h.cohorts.last_mut().unwrap()
}

/// Airborne emission into a coarse population's place from its infectious people, quanta per hour.
pub(crate) fn emissions(sim: &Sim, place: Ent) -> Vec<(Ent, f64)> {
    let Some(h) = health(sim, place) else {
        return Vec::new();
    };
    let presence = demography(sim).presence;
    let cat = disease::catalog(sim);
    let mut out = Vec::new();
    for (p, path) in &cat.pathogens {
        let Some(r) = path.route(disease::Via::Airborne) else {
            continue;
        };
        let infectious: u32 = h.cohorts.iter().map(|c| c.get_inf(*p, 1)).sum();
        if infectious > 0 {
            // Average shedding over an infectious period is about a third of peak.
            out.push((*p, infectious as f64 * presence * r.strength * 0.3));
        }
    }
    out
}

fn count_of(pop: &Population, plan: Ent, year: i32) -> u32 {
    pop.cohorts
        .iter()
        .filter(|c| c.plan == plan && c.born_year == year)
        .map(|c| c.count)
        .sum()
}

/// Hazard of labor starting in week `w` since conception, given it has not yet.
fn labor_hazard(w: usize) -> f64 {
    fn cdf(x: f64) -> f64 {
        let norm = |m: f64, s: f64| 0.5 * (1.0 + erf((x - m) / (s * std::f64::consts::SQRT_2)));
        0.91 * norm(268.0 / 7.0, 8.5 / 7.0) + 0.09 * norm(238.0 / 7.0, 18.0 / 7.0)
    }
    let (a, b) = (cdf(w as f64), cdf(w as f64 + 1.0));
    if a >= 1.0 {
        1.0
    } else {
        ((b - a) / (1.0 - a)).clamp(0.0, 1.0)
    }
}

/// Abramowitz–Stegun 7.1.26.
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-x * x).exp();
    if x >= 0.0 { y } else { -y }
}

/// Chance an infection kills, at an age, implied by the within-host damage model with its host spread.
pub fn infection_fatality(p: &Pathogen, infectious_days: f64, age: f64) -> f64 {
    if p.damage_per_day <= 0.0 {
        return 0.0;
    }
    let expected = p.damage_per_day * disease::frailty_at(age) * infectious_days * 0.3;
    // Damage scales with a lognormal host factor (σ = HOST_SIGMA); death when it reaches 1.
    let z = (1.0 / expected).ln() / disease::HOST_SIGMA;
    0.5 * (1.0 - erf(z / std::f64::consts::SQRT_2))
}

fn step(sim: &mut Sim, scope: Ent) {
    let Some(mut h) = health(sim, scope) else {
        return;
    };
    let Some(mut pop) = scope.view(&sim.world).try_cloned::<&Population>() else {
        return;
    };
    let now = sim.now();
    let dt = crate::days(now - h.at).max(0.0);
    let year = this_year(sim);
    let demo = demography(sim);
    let cat = disease::catalog(sim).clone();
    let mut ev = PopulationEvents {
        place: scope,
        ..Default::default()
    };
    for c in &pop.cohorts {
        cohort_mut(&mut h, c.plan, c.born_year);
    }
    // Air from individuals passing through.
    let mut air_dose: BTreeMap<Ent, f64> = BTreeMap::new();
    for (p, _) in &cat.pathogens {
        let cum = disease::cumulative_exposure(sim, scope, *p);
        let mark = h
            .air_marks
            .iter()
            .find(|(x, _)| x == p)
            .map(|(_, m)| *m)
            .unwrap_or(0.0);
        let mark = if cum < mark { 0.0 } else { mark };
        air_dose.insert(*p, (cum - mark) * 0.5 * demo.presence);
        h.air_marks.retain(|(x, _)| x != p);
        h.air_marks.push((*p, cum));
    }

    // Transmission and course of infections.
    for (p, path) in &cat.pathogens {
        let (latent_d, infectious_d) = cat.courses.get(p).copied().unwrap_or((2.0, 7.0));
        let sexual = path.sexual_only();
        let eligible = |c: &CohortHealth| !sexual || all_adult(c.born_year, year);
        let n_mix: u32 = h
            .cohorts
            .iter()
            .filter(|c| eligible(c))
            .map(|c| count_of(&pop, c.plan, c.born_year))
            .sum();
        let carrier_inf = match (path.persistent, path.latent) {
            (Some(set), _) => 10f64.powf(set - path.peak) * 50.0,
            (None, Some(l)) => l.reactivations_per_year * infectious_d / 365.0,
            _ => 0.0,
        };
        let i_eff: f64 = h
            .cohorts
            .iter()
            .filter(|c| eligible(c))
            .map(|c| c.get_inf(*p, 1) as f64 + c.get_inf(*p, 2) as f64 * carrier_inf)
            .sum();
        let beta = path.r0 / infectious_d.max(0.1);
        let lambda = if n_mix > 0 {
            beta * i_eff / n_mix as f64
        } else {
            0.0
        } + path.importation_per_year / 365.0;
        let p_inf = 1.0 - (-(lambda * dt) - air_dose.get(p).copied().unwrap_or(0.0)).exp();
        let rng = crate::rng(sim);
        for c in h.cohorts.iter_mut() {
            if !eligible(c) {
                continue;
            }
            let n = count_of(&pop, c.plan, c.born_year);
            let held: u32 = (0..4).map(|k| c.get_inf(*p, k)).sum();
            let s = n.saturating_sub(held);
            let new = crate::binomial(rng, s, p_inf);
            ev.infections += new;
            let age = (year - c.born_year) as f64 + 0.5;
            if path.carrier() {
                *c.inf(*p, 2) += new;
                if let Some(set) = path.persistent {
                    // Slow damage at the set point, as within a host; most carriers are treated.
                    let rate = path.damage_per_day
                        * 10f64.powf(set - path.peak)
                        * disease::frailty_at(age)
                        * 0.3;
                    let fatal = crate::binomial(rng, c.get_inf(*p, 2), 1.0 - (-rate * dt).exp());
                    if fatal > 0 {
                        *c.inf(*p, 2) -= fatal;
                        remove_people(&mut pop, c, fatal, rng);
                        ev.deaths += fatal;
                    }
                }
                continue;
            }
            let e_out = crate::binomial(
                rng,
                c.get_inf(*p, 0),
                1.0 - (-dt / latent_d.max(0.05)).exp(),
            );
            let i_out = crate::binomial(
                rng,
                c.get_inf(*p, 1),
                1.0 - (-dt / infectious_d.max(0.05)).exp(),
            );
            let r_out = crate::binomial(
                rng,
                c.get_inf(*p, IMMUNE),
                1.0 - 0.5f64.powf(dt / path.memory_days.max(1.0)),
            );
            let fatal = crate::binomial(rng, i_out, infection_fatality(path, infectious_d, age));
            *c.inf(*p, 0) = c.get_inf(*p, 0) + new - e_out;
            *c.inf(*p, 1) = c.get_inf(*p, 1) + e_out - i_out;
            *c.inf(*p, IMMUNE) = c.get_inf(*p, IMMUNE) + (i_out - fatal) - r_out;
            if fatal > 0 {
                remove_people(&mut pop, c, fatal, rng);
                ev.deaths += fatal;
            }
        }
    }

    // Background deaths and chronic onset.
    let rng = crate::rng(sim);
    for c in h.cohorts.iter_mut() {
        let n = count_of(&pop, c.plan, c.born_year);
        if n == 0 {
            continue;
        }
        let age = (year - c.born_year) as f64 + 0.5;
        let role = cat.roles.get(&c.plan).copied().flatten();
        let mut mult = 1.0;
        for (cond, k) in &c.conditions {
            if let Some((_, d)) = cat.conditions.iter().find(|(e, _)| e == cond) {
                // Most people with a controllable condition are treated.
                let uncontrolled = 1.0 - 0.7 * d.control;
                mult += (*k as f64 / n as f64) * (d.mortality - 1.0) * uncontrolled;
            }
        }
        let p_die = 1.0 - (-crate::mortality_hazard(age, mult) * dt / 365.2425).exp();
        let deaths = crate::binomial(rng, n, p_die);
        if deaths > 0 {
            remove_people(&mut pop, c, deaths, rng);
            ev.deaths += deaths;
        }
        let n = count_of(&pop, c.plan, c.born_year);
        for (cond, d) in &cat.conditions {
            let have = c
                .conditions
                .iter()
                .find(|x| x.0 == *cond)
                .map(|x| x.1)
                .unwrap_or(0);
            let rate = band_value(&d.incidence, age, role);
            let new = crate::binomial(
                rng,
                n.saturating_sub(have),
                1.0 - (-rate * dt / 365.2425).exp(),
            );
            if new > 0 {
                *c.cond(*cond) += new;
            }
        }
    }

    // Pregnancy, weekly.
    let weeks = (crate::days(now - h.week_at) / 7.0).floor() as u32;
    for _ in 0..weeks {
        week(sim, &mut h, &mut pop, &demo, &cat, &mut ev);
    }
    h.week_at += Duration::days(7 * weeks as u64);

    h.at = now;
    let acute = h.cohorts.iter().any(|c| {
        c.infections
            .iter()
            .any(|i| i.count > 0 && i.compartment < 2)
    });
    let kind = sim.res::<Kinds>().step;
    h.event = sim.schedule_in(
        if acute {
            Duration::days(1)
        } else {
            Duration::days(7)
        },
        kind,
        scope.0,
        0,
    );
    scope.view(&sim.world).set(h);
    scope.view(&sim.world).set(pop);
    if ev.births + ev.deaths + ev.infections + ev.pregnancy_losses > 0 {
        sim.emit(ev);
    }
}

/// Removes `n` people from a cohort: from the base count and proportionally from every tracked state.
fn remove_people(
    pop: &mut Population,
    c: &mut CohortHealth,
    n: u32,
    rng: &mut worldsim_base::rng::Rng,
) {
    let total = count_of(pop, c.plan, c.born_year);
    let n = n.min(total);
    if n == 0 {
        return;
    }
    let f = n as f64 / total as f64;
    for i in c.infections.iter_mut() {
        i.count -= crate::binomial(rng, i.count, f);
    }
    for x in c.conditions.iter_mut() {
        x.1 -= crate::binomial(rng, x.1, f);
    }
    for w in c.pregnant.iter_mut() {
        *w -= crate::binomial(rng, *w, f);
    }
    c.postpartum -= crate::binomial(rng, c.postpartum, f);
    let mut left = n;
    for co in pop
        .cohorts
        .iter_mut()
        .filter(|x| x.plan == c.plan && x.born_year == c.born_year)
    {
        let take = left.min(co.count);
        co.count -= take;
        left -= take;
    }
    clamp_cohort(c, total - n);
}

/// Keeps tracked counts within what the cohort can hold.
fn clamp_cohort(c: &mut CohortHealth, n: u32) {
    let mut by_pathogen: BTreeMap<Ent, u32> = BTreeMap::new();
    for i in c.infections.iter_mut() {
        let used = by_pathogen.entry(i.pathogen).or_default();
        i.count = i.count.min(n - (*used).min(n));
        *used += i.count;
    }
    for x in c.conditions.iter_mut() {
        x.1 = x.1.min(n);
    }
    let mut room = n;
    for w in c.pregnant.iter_mut() {
        *w = (*w).min(room);
        room -= *w;
    }
    c.postpartum = c.postpartum.min(room);
    c.infections.retain(|i| i.count > 0);
    c.conditions.retain(|x| x.1 > 0);
}

fn week(
    sim: &mut Sim,
    h: &mut PopulationHealth,
    pop: &mut Population,
    demo: &Demography,
    cat: &disease::Catalog,
    ev: &mut PopulationEvents,
) {
    let year = this_year(sim);
    let mut births: Vec<(Ent, u32)> = Vec::new();
    let offspring: BTreeMap<Ent, Vec<(Ent, f64)>> = cat.offspring.clone();
    let rng = crate::rng(sim);
    for c in h.cohorts.iter_mut() {
        if cat.roles.get(&c.plan).copied().flatten() != Some(Reproductive::Uterine) {
            continue;
        }
        if c.pregnant.len() < WEEKS {
            c.pregnant.resize(WEEKS, 0);
        }
        let n = count_of(pop, c.plan, c.born_year);
        let age = (year - c.born_year) as f64 + 0.5;
        // Advance pregnancies a week: losses, labor, the rest one week further on.
        let mut next = vec![0u32; WEEKS];
        let mut born = 0;
        for w in (0..WEEKS).rev() {
            let k = c.pregnant[w];
            if k == 0 {
                continue;
            }
            let lost = crate::binomial(rng, k, crate::repro::loss_hazard(age, w as u32 + 2));
            let labor = crate::binomial(rng, k - lost, labor_hazard(w));
            ev.pregnancy_losses += lost;
            born += labor;
            let stay = k - lost - labor;
            if w + 1 < WEEKS {
                next[w + 1] += stay;
            } else {
                born += stay;
            }
        }
        // Postpartum ends after about six months on average.
        let back = crate::binomial(rng, c.postpartum, 1.0 / 26.0);
        c.postpartum = c.postpartum - back + born;
        // Conceptions that implant, among adult women neither pregnant nor recently delivered.
        if all_adult(c.born_year, year) && age < 50.0 {
            let busy: u32 = next.iter().sum::<u32>() + c.postpartum;
            let free = n.saturating_sub(busy);
            let per_week =
                demo.birth_rate(age) / 52.0 / (1.0 - crate::repro::miscarriage_risk(age));
            next[0] += crate::binomial(rng, free, per_week);
        }
        c.pregnant = next;
        if born > 0 {
            births.push((c.plan, born));
        }
    }
    for (mother_plan, n) in births {
        let plans = offspring.get(&mother_plan).cloned().unwrap_or_default();
        let total: f64 = plans.iter().map(|(_, w)| w).sum();
        for _ in 0..n {
            let twins = if rng.unit() < 0.014 { 2 } else { 1 };
            for _ in 0..twins {
                let mut x = rng.unit() * total;
                let mut plan = mother_plan;
                for (p, w) in &plans {
                    if x < *w {
                        plan = *p;
                        break;
                    }
                    x -= w;
                }
                match pop
                    .cohorts
                    .iter_mut()
                    .find(|c| c.plan == plan && c.born_year == year)
                {
                    Some(c) => c.count += 1,
                    None => pop.cohorts.push(Cohort {
                        plan,
                        born_year: year,
                        count: 1,
                    }),
                }
                cohort_mut(h, plan, year);
                ev.births += 1;
            }
        }
    }
}

// ----- the transition stage -----------------------------------------------------------------------------

struct Stage;

/// Members of a population: (person, plan, birth year).
fn members(sim: &Sim, scope: Ent) -> Vec<(Ent, Ent, i32)> {
    let mut out = Vec::new();
    sim.world
        .each_entity::<(&Member, &Body, &Born)>(|e, (m, b, born)| {
            if m.population == scope {
                out.push((
                    Ent::from(e),
                    b.plan,
                    calendar::to_civil(born.at).year as i32,
                ));
            }
        });
    out.sort();
    out
}

fn measure_people(sim: &Sim, scope: Ent) -> PopulationHealth {
    let cat = disease::catalog(sim);
    let mut h = PopulationHealth::default();
    let now = sim.now();
    for (who, plan, year) in members(sim, scope) {
        let c = cohort_mut(&mut h, plan, year);
        for (p, path) in &cat.pathogens {
            if let Some(k) = disease::compartment(sim, who, *p, path) {
                *c.inf(*p, comp_index(k)) += 1;
            }
        }
        if let Some(ch) = disease::chronic(sim, who) {
            for s in ch.list {
                *c.cond(s.condition) += 1;
            }
        }
        if let Some(p) = crate::repro::pregnancy(sim, who).filter(|p| p.implanted) {
            let w = ((crate::days(now - p.conceived) / 7.0).floor() as usize).min(WEEKS - 1);
            c.pregnant[w] += 1;
        }
        if crate::repro::postpartum(sim, who).is_some()
            && crate::repro::pregnancy(sim, who).is_none()
        {
            c.postpartum += 1;
        }
    }
    for c in h.cohorts.iter_mut() {
        c.infections.retain(|i| i.count > 0);
        c.conditions.retain(|x| x.1 > 0);
    }
    h
}

fn ledger_of(h: &PopulationHealth) -> Ledger {
    let mut l = Ledger::new();
    for c in &h.cohorts {
        c.ledger(&mut l);
    }
    l
}

/// What each member gets on refining.
#[derive(Default)]
struct Assign {
    infections: Vec<(Ent, Ent, Compartment)>,
    conditions: Vec<(Ent, Ent)>,
    pregnancies: Vec<(Ent, f64)>,
    postpartum: Vec<Ent>,
}

struct RefinePlan {
    scope: Ent,
    assign: Assign,
    ledger: Ledger,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        self.ledger.clone()
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        sim.res_mut::<Quiet>().0 = true;
        for (who, p, k) in &self.assign.infections {
            disease::place_infection(sim, *who, *p, *k);
        }
        let now = sim.now();
        for (who, c) in &self.assign.conditions {
            let years = crate::rng(sim).unit() * 10.0;
            disease::add_chronic(
                sim,
                *who,
                *c,
                crate::before(now, crate::from_days(years * 365.0)),
            );
        }
        for (who, w) in &self.assign.pregnancies {
            crate::repro::place_pregnancy(sim, *who, *w);
        }
        for who in &self.assign.postpartum {
            crate::repro::place_postpartum(sim, *who);
        }
        sim.res_mut::<Quiet>().0 = false;
        if let Some(h) = health(sim, self.scope) {
            sim.cancel(h.event);
        }
        let v = self.scope.view(&sim.world);
        v.remove(PopulationHealth::id());
        v.add(Detailed::id());
    }
}

struct CoarsenPlan {
    scope: Ent,
    health: PopulationHealth,
    people: Vec<Ent>,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        ledger_of(&self.health)
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        for who in &self.people {
            disease::clear(sim, *who);
            crate::repro::clear(sim, *who);
        }
        let now = sim.now();
        let mut h = self.health;
        h.at = now;
        h.week_at = now;
        let cat = disease::catalog(sim).clone();
        h.air_marks = cat
            .pathogens
            .iter()
            .map(|(p, _)| (*p, disease::cumulative_exposure(sim, self.scope, *p)))
            .collect();
        let kind = sim.res::<Kinds>().step;
        h.event = sim.schedule_in(Duration::days(1), kind, self.scope.0, 0);
        let v = self.scope.view(&sim.world);
        v.remove(Detailed::id());
        v.set(h);
    }
}

/// Whether refining assigns states, not simulates: suppresses transmission while it runs.
pub(crate) struct Quiet(pub bool);

pub(crate) fn quiet(sim: &Sim) -> bool {
    sim.try_res::<Quiet>().is_some_and(|q| q.0)
}

impl Transition for Stage {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        health(sim, scope)
            .map(|h| ledger_of(&h))
            .unwrap_or_default()
    }
    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        ledger_of(&measure_people(sim, scope))
    }
    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        scope.view(&sim.world).has(Detailed::id())
    }
    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let h = health(sim, scope).unwrap_or_default();
        let cat = disease::catalog(sim);
        let mut assign = Assign::default();
        let mut rng = worldsim_base::rng::Rng::keyed(sim.now().0 as u64, &[scope.0]);
        let ms = members(sim, scope);
        for c in &h.cohorts {
            let mut people: Vec<Ent> = ms
                .iter()
                .filter(|(_, p, y)| *p == c.plan && *y == c.born_year)
                .map(|(e, _, _)| *e)
                .collect();
            // Shuffle so that states land on random members.
            for i in (1..people.len()).rev() {
                let j = rng.below(i as u64 + 1) as usize;
                people.swap(i, j);
            }
            let adults: Vec<Ent> = people
                .iter()
                .copied()
                .filter(|e| life::is_adult(sim, *e))
                .collect();
            for (p, path) in &cat.pathogens {
                let pool = if path.sexual_only() { &adults } else { &people };
                let mut next = 0;
                for k in Compartment::ALL {
                    let n = c.get_inf(*p, comp_index(k)) as usize;
                    if next + n > pool.len() {
                        return Err(format!(
                            "{} {:?} in cohort {} cannot be placed on {} members",
                            n,
                            k,
                            c.born_year,
                            pool.len()
                        ));
                    }
                    for &who in &pool[next..next + n] {
                        assign.infections.push((who, *p, k));
                    }
                    next += n;
                }
            }
            for (cond, n) in &c.conditions {
                let n = *n as usize;
                if n > people.len() {
                    return Err(format!(
                        "condition count {n} exceeds cohort {}",
                        c.born_year
                    ));
                }
                // Rotate so conditions do not all land on the same people.
                let start = rng.below(people.len().max(1) as u64) as usize;
                for i in 0..n {
                    assign
                        .conditions
                        .push((people[(start + i) % people.len()], *cond));
                }
            }
            let women: Vec<Ent> = adults
                .iter()
                .copied()
                .filter(|e| crate::role(sim, *e) == Some(Reproductive::Uterine))
                .collect();
            let mut next = 0;
            for (w, n) in c.pregnant.iter().enumerate() {
                let n = *n as usize;
                if next + n > women.len() {
                    return Err(format!(
                        "pregnancies in cohort {} exceed its adult women",
                        c.born_year
                    ));
                }
                for &who in &women[next..next + n] {
                    assign
                        .pregnancies
                        .push((who, w as f64 + 0.01 + rng.unit() * 0.97));
                }
                next += n;
            }
            let n = c.postpartum as usize;
            if next + n > women.len() {
                return Err(format!(
                    "postpartum in cohort {} exceeds its adult women",
                    c.born_year
                ));
            }
            assign
                .postpartum
                .extend(women[next..next + n].iter().copied());
        }
        Ok(Box::new(RefinePlan {
            scope,
            assign,
            ledger: ledger_of(&h),
        }))
    }
    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let health = measure_people(sim, scope);
        let people = members(sim, scope).into_iter().map(|(e, _, _)| e).collect();
        Ok(Box::new(CoarsenPlan {
            scope,
            health,
            people,
        }))
    }
}

/// Initial coarse state for every coarse population: prevalence of carriers and chronic conditions,
/// pregnancies in steady state.
pub(crate) fn ready(sim: &mut Sim) {
    let mut places = Vec::new();
    sim.world
        .query::<()>()
        .with(Populated::id())
        .build()
        .each_entity(|e, _| places.push(Ent::from(e)));
    places.sort();
    let cat = disease::catalog(sim).clone();
    let demo = demography(sim);
    let now = sim.now();
    let year = this_year(sim);
    for scope in places {
        let v = scope.view(&sim.world);
        let Some(pop) = v.try_cloned::<&Population>() else {
            v.add(Detailed::id());
            continue;
        };
        if v.has(PopulationHealth::id()) || v.has(Detailed::id()) {
            continue;
        }
        let mut h = PopulationHealth {
            at: now,
            week_at: now,
            ..Default::default()
        };
        let rng = crate::rng(sim);
        for co in &pop.cohorts {
            let role = cat.roles.get(&co.plan).copied().flatten();
            let age = (year - co.born_year) as f64 + 0.5;
            let adult = all_adult(co.born_year, year);
            let c = cohort_mut(&mut h, co.plan, co.born_year);
            let mut used: BTreeMap<Ent, u32> = BTreeMap::new();
            for (p, path) in &cat.pathogens {
                if path.sexual_only() && !adult {
                    continue;
                }
                let prev = band_value(&path.prevalence, age, role);
                let k = crate::binomial(rng, co.count, prev);
                let comp = if path.carrier() { 2 } else { 1 };
                *c.inf(*p, comp) += k;
                *used.entry(*p).or_default() += k;
            }
            for (cond, d) in &cat.conditions {
                let k = crate::binomial(rng, co.count, band_value(&d.prevalence, age, role));
                if k > 0 {
                    *c.cond(*cond) += k;
                }
            }
            if role == Some(Reproductive::Uterine) && adult && age < 50.0 {
                let pregnant = crate::binomial(rng, co.count, demo.birth_rate(age) * 0.73);
                for _ in 0..pregnant {
                    let w = rng.below(38) as usize;
                    c.pregnant[w] += 1;
                }
            }
            c.infections.retain(|i| i.count > 0);
        }
        let kind = sim.res::<Kinds>().step;
        h.event = sim.schedule_in(Duration::days(1), kind, scope.0, 0);
        scope.view(&sim.world).set(h);
    }
}

struct Kinds {
    step: EventKind,
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Demography>("body:Demography")?;
    sim.component::<PopulationHealth>("body:PopulationHealth")?;
    sim.tag::<Detailed>("body:Detailed")?;
    sim.observable::<PopulationEvents>("body:PopulationEvents")?;
    sim.insert_res(Quiet(false));
    let kind = sim.on_event("body:population", |sim, ev| {
        let scope = Ent(ev.subject);
        if health(sim, scope).is_some_and(|h| h.event == ev.id) {
            step(sim, scope);
        }
    })?;
    sim.insert_res(Kinds { step: kind });
    sim.transition(population::TRANSITION, Stage)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labor_hazards_put_most_births_at_term() {
        let mut alive = 1.0;
        let mut by_week = vec![0.0; WEEKS];
        for (w, slot) in by_week.iter_mut().enumerate() {
            let h = labor_hazard(w);
            *slot = alive * h;
            alive *= 1.0 - h;
        }
        let term: f64 = by_week[35..=40].iter().sum();
        let preterm: f64 = by_week[..35].iter().sum();
        assert!(term > 0.8, "{term}");
        assert!((0.03..0.15).contains(&preterm), "{preterm}");
    }

    #[test]
    fn erf_is_accurate() {
        assert!((erf(1.0) - 0.8427).abs() < 1e-3);
        assert!((erf(-0.5) + 0.5205).abs() < 1e-3);
    }
}
