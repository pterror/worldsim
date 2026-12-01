//! Society: how people live together and make a living.
//!
//! - [`money`]: balances and transfers; money is conserved, with the wider economy as an account;
//! - [`property`]: ownership, possession, who may use or enter what, locks;
//! - [`business`]: businesses and institutions, shops, stock, prices;
//! - [`jobs`]: positions, shifts, work, wages, hiring and dismissal;
//! - [`school`]: school and nursery, lessons, learning, homework and grades;
//! - [`household`]: households, kinship, homes, rent and bills, moving out and in, births;
//! - [`supplies`]: what a household keeps in besides food, and buys again;
//! - [`routine`]: the shape of a day;
//! - [`norms`]: what is appropriate where and before whom;
//! - [`law`]: offences, reports, fines and records;
//! - [`coarse`]: the aggregate forms for coarse populations, a stage of `base:population`.
//!
//! The calendar of the economy is one event a night (00:05): restocking, rent and bills, the end of the
//! school day's register, weekly pay on Saturday, monthly benefits, grants and life plans on the 1st, and
//! the new school year on 1 September.
//!
//! What people go through here (a job got or lost, an eviction, graduating, a norm broken before others)
//! is told to the mind. Sleeping and eating are read from the body's state, never from another area's
//! actions. Inviting someone in, asking them to leave and inviting them to live together are
//! [`household::invite_in`], [`household::ask_to_leave`] and [`household::invite_to_live`]: what is said
//! that brings them about is the business of the area that carries conversation.

pub mod business;
pub mod clock;
pub mod coarse;
mod felt;
pub mod household;
pub mod jobs;
pub mod law;
pub mod money;
pub mod norms;
pub mod property;
pub mod routine;
pub mod school;
pub mod supplies;
pub mod views;

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::population::Member;
use worldsim_base::{Appeared, calendar, life};
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Duration, Ent, Sim, Time};

/// The terms of the economy. Setting content (`[singleton."society:Economy"]`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Economy {
    /// The account of everything beyond the town: wholesalers, clients, the state.
    pub outside: Ent,
    /// The town's own government: taxes in, grants and fines.
    pub treasury: Ent,
    pub income_tax_permille: u32,
    /// Of a wage after tax, what goes to the household of someone who lives with others.
    pub household_share_permille: u32,
    pub pension_age: i64,
    pub pension_cents_per_month: i64,
    pub jobseeker_cents_per_month: i64,
    pub child_benefit_cents_per_month: i64,
    /// Food energy a person eats in a day, for aggregate consumption and household larders.
    pub kcal_per_person_day: f64,
}

impl Default for Economy {
    fn default() -> Self {
        Economy {
            outside: Ent::NONE,
            treasury: Ent::NONE,
            income_tax_permille: 150,
            household_share_permille: 600,
            pension_age: 67,
            pension_cents_per_month: 110_000,
            jobseeker_cents_per_month: 60_000,
            child_benefit_cents_per_month: 9_000,
            kcal_per_person_day: 2_200.0,
        }
    }
}

struct Nightly(worldsim_engine::EventKind);

/// The next 00:05 after `t`.
fn next_night(t: Time) -> Time {
    let n = clock::day_start(t) + Duration::mins(5);
    if n > t { n } else { n + Duration::days(1) }
}

fn nightly(sim: &mut Sim) {
    let now = sim.now();
    let today = clock::day_start(now);
    let c = calendar::to_civil(today);
    school::end_of_day(sim, Time(today.0 - clock::MS_PER_DAY));
    if c.month == 9 && c.day == 1 {
        school::new_school_year(sim);
        coarse::place_pupils(sim);
    }
    household::dues(sim, today);
    if c.day == 1 {
        household::income_support(sim);
        business::grants(sim);
        coarse::monthly(sim);
        household::monthly_review(sim);
    }
    if clock::weekday(today) == 5 {
        jobs::payroll(sim, today);
        business::owner_draws(sim);
    }
    business::nightly(sim);
    coarse::daily(sim);
    let kind = sim.res::<Nightly>().0;
    sim.schedule(next_night(now), kind, 0, 0);
}

fn on_appeared(sim: &mut Sim, a: &Appeared) {
    let who = a.who;
    if !life::is_person(sim, who) {
        return;
    }
    if who.view(&sim.world).try_cloned::<&money::Funds>().is_none() {
        who.view(&sim.world).set(money::Funds::default());
    }
    // People refined from a population get their place in society from its transition.
    if !who.view(&sim.world).has(Member::id()) && school::enrolment(sim, who).is_none() {
        school::place_child(sim, who);
    }
}

fn ready(sim: &mut Sim) -> anyhow::Result<()> {
    let mut econ = sim.world.try_cloned::<&Economy>().unwrap_or_default();
    if econ.outside.is_none() {
        econ.outside = sim
            .def("society:org/outside")
            .ok_or_else(|| anyhow::anyhow!("society:org/outside is missing"))?;
    }
    if econ.treasury.is_none() {
        econ.treasury = econ.outside;
    }
    for e in [econ.outside, econ.treasury] {
        let v = e.view(&sim.world);
        v.add(money::Sovereign::id());
        if !v.has(money::Funds::id()) {
            v.set(money::Funds::default());
        }
    }
    sim.insert_res(econ);
    property::index_dwellings(sim);
    business::open_shops(sim);
    coarse::ready(sim);
    supplies::ready(sim);
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        on_appeared(sim, &Appeared { who: p });
        routine::schedule_alarm(sim, p);
    }
    let kind = sim.res::<Nightly>().0;
    let at = next_night(sim.now());
    sim.schedule(at, kind, 0, 0);
    Ok(())
}

pub struct SocietyMod;

impl Mod for SocietyMod {
    fn id(&self) -> &str {
        "society"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<Economy>("society:Economy")?;
        sim.component::<money::Funds>("society:Funds")?;
        sim.tag::<money::Sovereign>("society:Sovereign")?;
        sim.observable::<money::Payment>("society:Payment")?;
        sim.insert_res(Economy::default());

        property::register(sim)?;
        household::register(sim)?;
        business::register(sim)?;
        jobs::register(sim)?;
        school::register(sim)?;
        norms::register(sim)?;
        law::register(sim)?;
        routine::register(sim)?;
        coarse::register(sim)?;
        supplies::register(sim)?;
        views::register(sim);
        felt::register(sim);

        let kind = sim.on_event("society:nightly", |sim, _| nightly(sim))?;
        sim.insert_res(Nightly(kind));
        sim.subscribe::<Appeared>(on_appeared);
        sim.on_ready(ready);
        Ok(())
    }
}
