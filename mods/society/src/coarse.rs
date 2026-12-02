//! Society at coarse resolution, and its stage of `base:population`.
//!
//! While a populated place's people are a [`Population`], their society is aggregate, on the same place:
//! - money is the place's [`Funds`] (all of its people's and households' money together);
//! - homes are leases whose tenant is the place itself, among the dwellings its [`Estate`] lists;
//! - employment and schooling are counts per position and per class ([`CoarseSociety`]);
//! - property is what is owned by the place (standing for its residents collectively).
//!
//! The aggregate keeps running: wages come in through [`crate::jobs::payroll`], benefits and pensions by
//! age from the cohorts, rent and bills go out through the leases, people buy and eat food from the
//! town's shops, take vacancies and retire, form households into vacant homes of their estate, and move up
//! a class each school year.
//!
//! The transition conserves money (cents), jobs per position, pupils per class, tenancies per dwelling
//! and the number of things the population owns. Who lives with whom, kinship, names, aptitudes and how
//! money is spread between people are invented on refining and forgotten on coarsening.

use crate::household::{self, Lease};
use crate::money::{self, Funds};
use crate::property;
use crate::{Economy, business, jobs, routine, school};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use worldsim_base::life::{self, Born, PersonName};
use worldsim_base::population::{self, Member, Populated, Population};
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, calendar, space};
use worldsim_engine::{Ent, Ledger, Plan, Sim, Time, Transition};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Count {
    pub of: Ent,
    pub n: u32,
}

/// The aggregate society of a populated place, present while it is coarse.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CoarseSociety {
    #[serde(default)]
    pub jobs: Vec<Count>,
    #[serde(default)]
    pub pupils: Vec<Count>,
    /// Food energy the population went without, since the world began.
    #[serde(default)]
    pub unmet_kcal: f64,
}

/// The homes a populated place's households live in or may move into, at any resolution.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Estate {
    pub dwellings: Vec<Ent>,
}

pub fn coarse(sim: &Sim, scope: Ent) -> Option<CoarseSociety> {
    scope.view(&sim.world).try_cloned::<&CoarseSociety>()
}

/// Coarse populations holding `pos`, with how many of their people hold it.
pub fn holders_of(sim: &Sim, pos: Ent) -> Vec<(Ent, u32)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&CoarseSociety>(|e, c| {
        for j in c.jobs.iter().filter(|j| j.of == pos && j.n > 0) {
            out.push((Ent::from(e), j.n));
        }
    });
    out
}

pub fn jobs_held(sim: &Sim, pos: Ent) -> u32 {
    holders_of(sim, pos).iter().map(|(_, n)| n).sum()
}

fn bump(list: &mut Vec<Count>, of: Ent, by: i64) {
    match list.iter_mut().find(|c| c.of == of) {
        Some(c) => c.n = (c.n as i64 + by).max(0) as u32,
        None if by > 0 => list.push(Count { of, n: by as u32 }),
        None => {}
    }
    list.retain(|c| c.n > 0);
    list.sort_by_key(|c| c.of);
}

// ----- measuring -----------------------------------------------------------------------------------------

fn member_people(sim: &Sim, scope: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Member>(|e, m| {
        if m.population == scope {
            out.push(Ent::from(e));
        }
    });
    out.sort();
    out
}

/// Households every member of which belongs to the population.
fn population_households(sim: &Sim, scope: Ent, people: &[Ent]) -> Vec<Ent> {
    let mut hs: Vec<Ent> = people
        .iter()
        .filter_map(|p| household::household_of(sim, *p))
        .collect();
    hs.sort();
    hs.dedup();
    hs.retain(|h| {
        household::members(sim, *h).iter().all(|m| {
            m.view(&sim.world)
                .try_cloned::<&Member>()
                .is_some_and(|x| x.population == scope)
        })
    });
    hs
}

fn leases_of(sim: &Sim, tenants: &[Ent]) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Lease>(|e, l| {
        if tenants.contains(&l.tenant) {
            out.push(Ent::from(e));
        }
    });
    out.sort();
    out
}

const MONEY: &str = "society:money";
const JOB: &str = "society:job";
const PUPIL: &str = "society:pupil";
const TENANCY: &str = "society:tenancy";
const OWNED: &str = "society:owned";

struct SocietyStage;

impl Transition for SocietyStage {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        let c = coarse(sim, scope).unwrap_or_default();
        l.add(MONEY, 0, money::balance(sim, scope));
        for j in &c.jobs {
            l.add(JOB, j.of.0, j.n as i64);
        }
        for p in &c.pupils {
            l.add(PUPIL, p.of.0, p.n as i64);
        }
        for d in leases_of(sim, &[scope]) {
            l.add(TENANCY, d.0, 1);
        }
        l.add(OWNED, 0, property::owned_by(sim, scope).len() as i64);
        l
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        let people = member_people(sim, scope);
        let hs = population_households(sim, scope, &people);
        let mut cents = money::balance(sim, scope);
        let mut owned = property::owned_by(sim, scope).len() as i64;
        for &p in people.iter().chain(hs.iter()) {
            cents += money::balance(sim, p);
            owned += property::owned_by(sim, p).len() as i64;
        }
        l.add(MONEY, 0, cents);
        for &p in &people {
            for e in jobs::jobs(sim, p) {
                l.add(JOB, e.position.0, 1);
            }
            if let Some(e) = school::enrolment(sim, p) {
                l.add(PUPIL, e.class.0, 1);
            }
        }
        for d in leases_of(sim, &hs) {
            l.add(TENANCY, d.0, 1);
        }
        l.add(OWNED, 0, owned);
        l
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        !scope.view(&sim.world).has(CoarseSociety::id())
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        plan_refine(sim, scope).map(|p| Box::new(p) as Box<dyn Plan>)
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let people = member_people(sim, scope);
        let hs = population_households(sim, scope, &people);
        let mut cents = money::balance(sim, scope);
        let mut owned = property::owned_by(sim, scope);
        for &p in people.iter().chain(hs.iter()) {
            cents += money::balance(sim, p);
            owned.extend(property::owned_by(sim, p));
        }
        let mut c = CoarseSociety::default();
        for &p in &people {
            for e in jobs::jobs(sim, p) {
                bump(&mut c.jobs, e.position, 1);
            }
            if let Some(e) = school::enrolment(sim, p) {
                bump(&mut c.pupils, e.class, 1);
            }
        }
        c.unmet_kcal = scope
            .view(&sim.world)
            .try_cloned::<&Unmet>()
            .map(|u| u.kcal)
            .unwrap_or(0.0);
        Ok(Box::new(CoarsenPlan {
            scope,
            accounts: people.iter().chain(hs.iter()).copied().collect(),
            households: hs.clone(),
            tenancies: leases_of(sim, &hs),
            owned,
            cents,
            society: c,
        }))
    }
}

/// While fine, the shortfall a coarse population had is kept here so it survives a round trip.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Unmet {
    pub kcal: f64,
}

struct CoarsenPlan {
    scope: Ent,
    accounts: Vec<Ent>,
    households: Vec<Ent>,
    tenancies: Vec<Ent>,
    owned: Vec<Ent>,
    cents: i64,
    society: CoarseSociety,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        l.add(MONEY, 0, self.cents);
        for j in &self.society.jobs {
            l.add(JOB, j.of.0, j.n as i64);
        }
        for p in &self.society.pupils {
            l.add(PUPIL, p.of.0, p.n as i64);
        }
        for d in &self.tenancies {
            l.add(TENANCY, d.0, 1);
        }
        l.add(OWNED, 0, self.owned.len() as i64);
        l
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let s = self.scope;
        for &d in &self.tenancies {
            if let Some(mut l) = household::lease(sim, d) {
                l.tenant = s;
                d.view(&sim.world).set(l);
                sim.emit(household::TenancyChanged {
                    dwelling: d,
                    tenant: s,
                });
            }
        }
        for &e in &self.owned {
            property::set_owner(sim, e, s);
        }
        for &a in &self.accounts {
            a.view(&sim.world).remove(Funds::id());
        }
        s.view(&sim.world).set(Funds { cents: self.cents });
        for &h in &self.households {
            sim.delete(h);
        }
        s.view(&sim.world).remove(Unmet::id());
        s.view(&sim.world).set(self.society);
    }
}

// ----- refining -------------------------------------------------------------------------------------------

struct NewHousehold {
    dwelling: Ent,
    members: Vec<Ent>,
    name: String,
    cents: i64,
}

struct RefinePlan {
    scope: Ent,
    households: Vec<NewHousehold>,
    person_cents: Vec<(Ent, i64)>,
    existing_cents: i64,
    jobs: Vec<(Ent, Ent)>,
    pupils: Vec<(Ent, Ent)>,
    partners: Vec<(Ent, Ent)>,
    parents: Vec<(Ent, Ent)>,
    /// Things the population owned that are in a dwelling: (thing, index of its new household).
    possessions: Vec<(Ent, usize)>,
    owned_by_scope: usize,
    unmet: f64,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        let cents: i64 = self.households.iter().map(|h| h.cents).sum::<i64>()
            + self.person_cents.iter().map(|(_, c)| c).sum::<i64>()
            + self.existing_cents;
        l.add(MONEY, 0, cents);
        for (_, pos) in &self.jobs {
            l.add(JOB, pos.0, 1);
        }
        for (_, class) in &self.pupils {
            l.add(PUPIL, class.0, 1);
        }
        for h in &self.households {
            l.add(TENANCY, h.dwelling.0, 1);
        }
        l.add(OWNED, 0, self.owned_by_scope as i64);
        l
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let s = self.scope;
        s.view(&sim.world).remove(CoarseSociety::id());
        s.view(&sim.world).remove(Funds::id());
        s.view(&sim.world).set(Unmet { kcal: self.unmet });
        let mut made = Vec::new();
        for h in &self.households {
            let e = household::create(sim, &h.name, h.dwelling);
            e.view(&sim.world).set(Funds { cents: h.cents });
            for &m in &h.members {
                m.view(&sim.world).add((household::MemberOf::id(), e.0));
                if let Some(mut n) = m.view(&sim.world).try_cloned::<&PersonName>() {
                    n.family = h.name.clone();
                    m.view(&sim.world).set(n);
                }
            }
            if let Some(mut l) = household::lease(sim, h.dwelling) {
                l.tenant = e;
                h.dwelling.view(&sim.world).set(l);
                sim.emit(household::TenancyChanged {
                    dwelling: h.dwelling,
                    tenant: e,
                });
            }
            made.push(e);
        }
        for &(p, c) in &self.person_cents {
            let cur = money::balance(sim, p);
            p.view(&sim.world).set(Funds { cents: cur + c });
        }
        for &(p, pos) in &self.jobs {
            let mut list = jobs::jobs(sim, p);
            list.push(jobs::Employment {
                position: pos,
                since: sim.now(),
                ..Default::default()
            });
            p.view(&sim.world).set(jobs::Jobs { list });
        }
        for &(p, class) in &self.pupils {
            p.view(&sim.world).set(school::Enrolled {
                class,
                ..Default::default()
            });
            if school::is_enrolled(sim, p) {
                school::give_schoolbag(sim, p);
            }
        }
        for &(a, b) in &self.partners {
            household::set_partners(sim, a, b);
        }
        for &(parent, child) in &self.parents {
            parent
                .view(&sim.world)
                .add((household::ParentOf::id(), child.0));
        }
        for &(thing, idx) in &self.possessions {
            property::set_owner(sim, thing, made[idx]);
        }
        for h in &self.households {
            for &m in &h.members {
                routine::schedule_alarm(sim, m);
            }
        }
    }
}

fn seed(sim: &Sim) -> u64 {
    sim.world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0)
}

fn plan_refine(sim: &Sim, scope: Ent) -> Result<RefinePlan, String> {
    let c = coarse(sim, scope).unwrap_or_default();
    let now = sim.now();
    let pension_age = sim.single::<Economy>().pension_age;
    let mut rng = Rng::keyed(seed(sim), &[0xc0a55e, scope.0]);
    let mut people: Vec<(Ent, Time, u64)> = member_people(sim, scope)
        .into_iter()
        .filter_map(|p| {
            let born = p.view(&sim.world).try_cloned::<&Born>()?.at;
            let slot = p.view(&sim.world).try_cloned::<&Member>()?.slot as u64;
            Some((p, born, slot))
        })
        .collect();
    // A stable order that does not depend on entity ids.
    people.sort_by_key(|(_, born, slot)| (*born, *slot));
    let age = |born: Time| calendar::age_years(born, now);
    let mut adults: Vec<(Ent, Time)> = people
        .iter()
        .filter(|(_, b, _)| age(*b) >= life::ADULT_AGE_YEARS)
        .map(|(p, b, _)| (*p, *b))
        .collect();
    let children: Vec<(Ent, Time)> = people
        .iter()
        .filter(|(_, b, _)| age(*b) < life::ADULT_AGE_YEARS)
        .map(|(p, b, _)| (*p, *b))
        .collect();
    let dwellings = leases_of(sim, &[scope]);
    if adults.len() < dwellings.len() {
        return Err(format!(
            "{} homes but only {} adults",
            dwellings.len(),
            adults.len()
        ));
    }
    if dwellings.is_empty() && !people.is_empty() {
        return Err("people but no homes".into());
    }
    // Heads of household: a deterministic shuffle, so that ages mix across homes.
    for i in (1..adults.len()).rev() {
        let j = rng.below(i as u64 + 1) as usize;
        adults.swap(i, j);
    }
    let mut homes: Vec<Vec<(Ent, Time)>> = dwellings.iter().map(|_| Vec::new()).collect();
    for (i, h) in homes.iter_mut().enumerate() {
        h.push(adults[i]);
    }
    let years = |a: Time, b: Time| (calendar::to_civil(a).year - calendar::to_civil(b).year).abs();
    for &(p, b) in &adults[dwellings.len()..] {
        let partnerable = homes
            .iter()
            .enumerate()
            .filter(|(_, h)| h.len() == 1)
            .filter(|(_, h)| years(h[0].1, b) <= 12)
            .min_by_key(|(i, h)| (years(h[0].1, b), *i))
            .map(|(i, _)| i);
        let idx = partnerable.unwrap_or_else(|| {
            (0..homes.len())
                .min_by_key(|i| (homes[*i].len(), *i))
                .unwrap_or(0)
        });
        homes[idx].push((p, b));
    }
    for &(p, b) in &children {
        let fits = |h: &Vec<(Ent, Time)>| {
            h.iter()
                .any(|(_, ab)| (18..=50).contains(&(calendar::age_years(*ab, b))))
        };
        let idx = (0..homes.len())
            .filter(|i| fits(&homes[*i]))
            .min_by_key(|i| (homes[*i].len(), *i))
            .or_else(|| (0..homes.len()).min_by_key(|i| (homes[*i].len(), *i)))
            .ok_or("children but no homes")?;
        homes[idx].push((p, b));
    }

    let is_adult = |b: Time| age(b) >= life::ADULT_AGE_YEARS;
    let mut partners = Vec::new();
    let mut parents = Vec::new();
    for h in &homes {
        let grown: Vec<&(Ent, Time)> = h.iter().filter(|(_, b)| is_adult(*b)).collect();
        if grown.len() >= 2 && years(grown[0].1, grown[1].1) <= 12 {
            partners.push((grown[0].0, grown[1].0));
        }
        for (child, cb) in h.iter().filter(|(_, b)| !is_adult(*b)) {
            for (a, ab) in grown.iter().take(2) {
                if (18..=50).contains(&calendar::age_years(*ab, *cb)) {
                    parents.push((*a, *child));
                }
            }
        }
    }

    // Money: most of it is the households', the rest is the adults' own.
    let total = money::balance(sim, scope);
    let hh_total = money::permille(total, 700);
    let all_adults: Vec<Ent> = homes
        .iter()
        .flat_map(|h| h.iter().filter(|(_, b)| is_adult(*b)).map(|(p, _)| *p))
        .collect();
    let (hh_total, person_total) = if all_adults.is_empty() {
        (total, 0)
    } else {
        (hh_total, total - hh_total)
    };
    if homes.is_empty() && total != 0 {
        return Err("money but no households to hold it".into());
    }
    let hh_shares = money::split(hh_total, homes.len());
    let person_cents: Vec<(Ent, i64)> = all_adults
        .iter()
        .copied()
        .zip(money::split(person_total, all_adults.len()))
        .collect();
    let existing_cents: i64 = people.iter().map(|(p, _, _)| money::balance(sim, *p)).sum();

    let households: Vec<NewHousehold> = homes
        .iter()
        .zip(dwellings.iter())
        .zip(hh_shares)
        .map(|((h, d), cents)| NewHousehold {
            dwelling: *d,
            members: h.iter().map(|(p, _)| *p).collect(),
            name: h[0]
                .0
                .view(&sim.world)
                .try_cloned::<&PersonName>()
                .map(|n| n.family)
                .unwrap_or_default(),
            cents,
        })
        .collect();

    // Jobs to working-age adults.
    let mut workers: Vec<Ent> = adults
        .iter()
        .filter(|(_, b)| age(*b) < pension_age)
        .map(|(p, _)| *p)
        .collect();
    workers.sort_by_key(|p| people.iter().position(|(x, _, _)| x == p));
    let mut job_list = Vec::new();
    let mut next = 0;
    for j in &c.jobs {
        for _ in 0..j.n {
            let p = *workers.get(next).ok_or_else(|| {
                format!(
                    "not enough working-age adults for the jobs held ({})",
                    next + 1
                )
            })?;
            next += 1;
            job_list.push((p, j.of));
        }
    }

    // Pupils to children of the right year, else the nearest.
    let mut free: Vec<(Ent, Time)> = people
        .iter()
        .filter(|(_, b, _)| age(*b) <= life::ADULT_AGE_YEARS)
        .map(|(p, b, _)| (*p, *b))
        .collect();
    let mut pupil_list = Vec::new();
    for pc in &c.pupils {
        let years_of = school::class(sim, pc.of).map(|c| c.years).unwrap_or((0, 0));
        for _ in 0..pc.n {
            let dist = |b: Time| {
                let y = school::year_group(b, now);
                if y < years_of.0 {
                    years_of.0 - y
                } else if y > years_of.1 {
                    y - years_of.1
                } else {
                    0
                }
            };
            let best = (0..free.len())
                .min_by_key(|i| (dist(free[*i].1), *i))
                .ok_or("more pupils than children")?;
            let (p, _) = free.remove(best);
            pupil_list.push((p, pc.of));
        }
    }

    let owned = property::owned_by(sim, scope);
    let possessions = owned
        .iter()
        .filter_map(|e| {
            let place = space::place_of(sim, *e)?;
            let d = property::dwelling_of(sim, place)?;
            dwellings.iter().position(|x| *x == d).map(|i| (*e, i))
        })
        .collect();

    Ok(RefinePlan {
        scope,
        households,
        person_cents,
        existing_cents,
        jobs: job_list,
        pupils: pupil_list,
        partners,
        parents,
        possessions,
        owned_by_scope: owned.len(),
        unmet: c.unmet_kcal,
    })
}

// ----- the aggregate running -------------------------------------------------------------------------------

/// Coarse populations: (place, cohorts).
fn coarse_populations(sim: &Sim) -> Vec<(Ent, Population)> {
    let mut out = Vec::new();
    sim.world
        .each_entity::<(&CoarseSociety, &Population)>(|e, (_, p)| {
            out.push((Ent::from(e), p.clone()))
        });
    out.sort_by_key(|(e, _)| *e);
    out
}

/// Approximate whole years of age of someone born in `born_year`, at `t`: the cohort's middle.
fn cohort_age(born_year: i32, t: Time) -> i64 {
    let c = calendar::to_civil(t);
    let years = c.year as i64 - born_year as i64;
    if c.month < 7 { years - 1 } else { years }
}

pub struct Ages {
    pub people: u32,
    pub children: u32,
    pub adults: u32,
    pub working: u32,
    pub pensioners: u32,
}

pub fn ages(sim: &Sim, pop: &Population, t: Time) -> Ages {
    let pension = sim.single::<Economy>().pension_age;
    let mut a = Ages {
        people: 0,
        children: 0,
        adults: 0,
        working: 0,
        pensioners: 0,
    };
    for c in &pop.cohorts {
        let age = cohort_age(c.born_year, t);
        a.people += c.count;
        if age < life::ADULT_AGE_YEARS {
            a.children += c.count;
        } else {
            a.adults += c.count;
            if age >= pension {
                a.pensioners += c.count;
            } else {
                a.working += c.count;
            }
        }
    }
    a
}

/// The coarse population whose home `place` is part of: the populated place itself, or a place of a dwelling
/// let to it. Its people eat from the food kept there as objects ([`home_food`]).
pub fn population_home(sim: &Sim, place: Ent) -> Option<Ent> {
    if !sim.is_alive(place) {
        return None;
    }
    if place.view(&sim.world).has(CoarseSociety::id()) {
        return Some(place);
    }
    let d = property::dwelling_of(sim, place)?;
    household::lease(sim, d)
        .map(|l| l.tenant)
        .filter(|t| sim.is_alive(*t) && t.view(&sim.world).has(CoarseSociety::id()))
}

/// Food a coarse population has at home, in order: anything with food value in the populated place or the
/// places of its homes, at any depth but not on anyone, that is the population's or no one's, and what it
/// owns elsewhere.
pub fn home_food(sim: &Sim, scope: Ent) -> Vec<Ent> {
    let mut places = vec![scope];
    for d in leases_of(sim, &[scope]) {
        places.extend(property::dwelling_places(sim, d));
    }
    let mut stack: Vec<Ent> = places
        .iter()
        .flat_map(|p| space::contents(sim, *p))
        .collect();
    let mut out = Vec::new();
    while let Some(e) = stack.pop() {
        if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
            continue;
        }
        if business::kcal(sim, e).is_some()
            && property::owner_of(sim, e).is_none_or(|o| o == scope)
        {
            out.push(e);
        }
        stack.extend(space::contents(sim, e));
    }
    out.extend(property::owned_by(sim, scope).into_iter().filter(|e| {
        business::kcal(sim, *e).is_some()
            && !space::container(sim, *e).is_some_and(|c| life::is_person(sim, c))
    }));
    out.sort();
    out.dedup();
    out
}

/// Every coarse population eats for a day: from its own food first, the rest bought from the shops. What
/// has gone off at home is thrown out.
pub(crate) fn daily(sim: &mut Sim) {
    let now = sim.now();
    let per_day = sim.single::<Economy>().kcal_per_person_day;
    for (scope, pop) in coarse_populations(sim) {
        let mut need = ages(sim, &pop, now).people as f64 * per_day;
        let (off, own): (Vec<Ent>, Vec<Ent>) = home_food(sim, scope)
            .into_iter()
            .partition(|e| business::gone_off(sim, *e));
        business::write_off(sim, scope, off);
        // Home cooking from what they have in: at most a third of the day.
        let mut from_home = need / 3.0;
        for e in own {
            if from_home <= 0.0 {
                break;
            }
            let k = business::kcal(sim, e).unwrap_or(0.0);
            from_home -= k;
            need -= k;
            sim.delete(e);
        }
        // The rest from the shops, nearest first, while the money lasts.
        let mut shops = Vec::new();
        sim.world
            .each_entity::<&business::Shop>(|e, _| shops.push(Ent::from(e)));
        shops.sort_by_key(|s| {
            business::business(sim, *s)
                .and_then(|b| b.premises.first().copied())
                .and_then(|p| space::route(sim, scope, p))
                .map(|r| r.iter().map(|(_, d)| *d as i64).sum::<i64>())
                .unwrap_or(i64::MAX)
        });
        for shop_e in shops {
            if need <= 0.0 {
                break;
            }
            let budget = money::available(sim, scope);
            let basket = business::basket(sim, shop_e, need, budget, None);
            let mut by_kind: BTreeMap<Ent, u32> = BTreeMap::new();
            let mut cost = 0;
            for &item in &basket {
                if let Some((_, line)) = business::for_sale(sim, item) {
                    cost += line.price_cents;
                }
            }
            if basket.is_empty()
                || money::transfer(sim, scope, shop_e, cost, "society:purchase").is_err()
            {
                continue;
            }
            for item in basket {
                need -= business::kcal(sim, item).unwrap_or(0.0);
                if let Some(k) = business::kind_of(sim, item) {
                    *by_kind.entry(k).or_default() += 1;
                }
                sim.delete(item);
            }
            for (kind, count) in by_kind {
                sim.emit(business::Consumed {
                    population: scope,
                    shop: shop_e,
                    kind,
                    count,
                });
            }
        }
        if need > 0.0
            && let Some(mut c) = coarse(sim, scope)
        {
            c.unmet_kcal += need;
            scope.view(&sim.world).set(c);
        }
    }
}

/// Monthly: pensions and benefits by age; the job market; households forming and folding.
pub(crate) fn monthly(sim: &mut Sim) {
    let now = sim.now();
    let econ = sim.single::<Economy>().clone();
    for (scope, pop) in coarse_populations(sim) {
        let a = ages(sim, &pop, now);
        let Some(mut c) = coarse(sim, scope) else {
            continue;
        };
        let mut rng = Rng::keyed(seed(sim), &[0xc0a5e, scope.0, (now.0 / 86_400_000) as u64]);

        // Retirement and the job market.
        let mut held: u32 = c.jobs.iter().map(|j| j.n).sum();
        while held > a.working {
            let Some(j) = c.jobs.iter().max_by_key(|j| (j.n, j.of)).map(|j| j.of) else {
                break;
            };
            bump(&mut c.jobs, j, -1);
            held -= 1;
        }
        let mut unemployed = a.working.saturating_sub(held);
        for (pe, p) in jobs::all_positions(sim) {
            if unemployed == 0 {
                break;
            }
            if p.wage_cents_per_hour > 0 && jobs::vacancies(sim, pe) > 0 && rng.unit() < 0.5 {
                bump(&mut c.jobs, pe, 1);
                unemployed -= 1;
            }
        }
        scope.view(&sim.world).set(c);

        let pay = |sim: &mut Sim, n: u32, rate: i64, purpose: &str| {
            money::transfer(sim, econ.outside, scope, rate * n as i64, purpose).ok();
        };
        pay(
            sim,
            a.pensioners,
            econ.pension_cents_per_month,
            "society:pension",
        );
        pay(
            sim,
            unemployed,
            econ.jobseeker_cents_per_month,
            "society:jobseeker",
        );
        pay(
            sim,
            a.children,
            econ.child_benefit_cents_per_month,
            "society:child_benefit",
        );

        // Households: about one home per 1.8 adults, within the estate.
        let tenancies = leases_of(sim, &[scope]);
        let target = (a.adults as usize * 10)
            .div_ceil(18)
            .max(usize::from(a.people > 0));
        if tenancies.len() < target {
            let estate = scope
                .view(&sim.world)
                .try_cloned::<&Estate>()
                .unwrap_or_default();
            if let Some(d) =
                estate.dwellings.iter().copied().find(|d| {
                    household::lease(sim, *d).is_some_and(|l| l.tenant.is_none() && l.listed)
                })
            {
                let _ = household::sign_lease(sim, d, scope, scope);
            }
        } else if tenancies.len() > (a.adults as usize).max(1)
            && let Some(&d) = tenancies.last()
        {
            household::end_lease(sim, d);
        }
    }
}

/// Classes for coarse children, from their cohorts, for the school year at `t`.
pub(crate) fn place_pupils(sim: &mut Sim) {
    let now = sim.now();
    let mut classes = Vec::new();
    sim.world
        .each_entity::<&school::Class>(|e, c| classes.push((Ent::from(e), c.clone())));
    classes.sort_by_key(|(e, _)| *e);
    for (scope, pop) in coarse_populations(sim) {
        let mut counts: Vec<Count> = Vec::new();
        for c in &pop.cohorts {
            // Births from January to August are a year ahead of those from September.
            let early = (c.count as u64 * 243).div_ceil(365) as u32;
            let y = school::cohort_year_group(c.born_year, now);
            for (year, n) in [(y, early), (y - 1, c.count - early)] {
                if n == 0 {
                    continue;
                }
                if let Some((ce, _)) = classes
                    .iter()
                    .find(|(_, cl)| cl.years.0 <= year && year <= cl.years.1)
                {
                    bump(&mut counts, *ce, n as i64);
                }
            }
        }
        if let Some(mut c) = coarse(sim, scope) {
            c.pupils = counts;
            scope.view(&sim.world).set(c);
        }
    }
}

/// Every populated place starts with an aggregate society (if coarse) and an account.
pub(crate) fn ready(sim: &mut Sim) {
    let mut places = Vec::new();
    sim.world
        .query::<()>()
        .with(Populated::id())
        .build()
        .each_entity(|e, _| places.push(Ent::from(e)));
    for p in places {
        let v = p.view(&sim.world);
        if v.has(Population::id()) && !v.has(CoarseSociety::id()) {
            v.set(CoarseSociety::default());
        }
        if v.has(CoarseSociety::id()) && !v.has(Funds::id()) {
            v.set(Funds::default());
        }
    }
    place_pupils(sim);
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<CoarseSociety>("society:CoarseSociety")?;
    sim.component::<Estate>("society:Estate")?;
    sim.component::<Unmet>("society:Unmet")?;
    sim.transition(population::TRANSITION, SocietyStage)?;
    Ok(())
}
