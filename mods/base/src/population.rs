//! People at coarse resolution, and the transition between that and individuals.
//!
//! A [`Population`] on a place records how many people live there by body plan and year of birth. Refining
//! turns it into individual [`Member`]s; coarsening folds them back. The transition `base:population`
//! conserves the count per (body plan, birth year), which also conserves how many are minors at any date.
//!
//! What a population does not track is invented on refining (birthday, name) and forgotten on coarsening.
//! Each person is generated from a stream keyed by (world seed, population, body plan, birth year, index
//! in cohort), so refining an unchanged population again produces the same people. The exception is people
//! born in the current year: their birthday must fall in the part of the year that has passed, which moves.
//!
//! Mods whose state hangs off people and must survive coarsening (money, ownership) join the transition
//! with their own stage. A person born to a member (a pregnancy mod) should be given [`Member`] of the
//! same population so that coarsening counts them.
//!
//! Which places are refined is decided by [`update_resolution`]: those within [`POLICY_HOPS`] exits of an
//! external agent.

use crate::agency::{External, interrupt};
use crate::body::{Body, BodyPlan};
use crate::life::{Born, PersonName};
use crate::rng::Rng;
use crate::space::{self, place_of};
use crate::{PersonSpec, WorldStart, calendar, spawn_person};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use worldsim_engine::{Ent, Ledger, Plan, Sim, Time, Transition};

pub const TRANSITION: &str = "base:population";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Cohort {
    pub plan: Ent,
    pub born_year: i32,
    pub count: u32,
}

/// The coarse representation: present while the place's people are not individuals.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Population {
    pub cohorts: Vec<Cohort>,
}

/// Marks a place that has a population, at whichever resolution.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Populated;

/// A person who is part of a population.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Member {
    pub population: Ent,
    /// Index within its cohort (body plan and birth year).
    pub slot: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GivenNames {
    pub plan: Ent,
    pub names: Vec<String>,
}

/// Names for generated people. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct NamePool {
    pub given: Vec<GivenNames>,
    pub family: Vec<String>,
}

/// How far from an external agent places are refined, in exits.
pub const POLICY_HOPS: usize = 1;

fn quantity(plan: Ent) -> String {
    format!("base:people/{}", plan.0)
}

fn year_key(year: i32) -> u64 {
    (year as i64 + (1 << 31)) as u64
}

/// A key for `e` that does not depend on entity ids, which differ between runs: its def id if it has one.
fn stable_key(sim: &Sim, e: Ent) -> u64 {
    match sim.defs.name_of(e) {
        // FNV-1a.
        Some(name) => name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
        }),
        None => e.0,
    }
}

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
    out
}

struct PopulationTransition;

struct Spec {
    slot: u32,
    person: PersonSpec,
}

struct RefinePlan {
    scope: Ent,
    people: Vec<Spec>,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        for s in &self.people {
            l.add(
                &quantity(s.person.plan),
                year_key(calendar::to_civil(s.person.born).year as i32),
                1,
            );
        }
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        self.scope.view(&sim.world).remove(Population::id());
        for s in self.people {
            let e = spawn_person(sim, s.person);
            e.view(&sim.world).set(Member {
                population: self.scope,
                slot: s.slot,
            });
        }
    }
}

struct CoarsenPlan {
    scope: Ent,
    people: Vec<(Ent, Ent, i32)>,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        for (_, plan, year) in &self.people {
            l.add(&quantity(*plan), year_key(*year), 1);
        }
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        let mut counts: BTreeMap<(Ent, i32), u32> = BTreeMap::new();
        for &(person, plan, year) in &self.people {
            *counts.entry((plan, year)).or_default() += 1;
            interrupt(sim, person);
            crate::remove_person(sim, person, Some(self.scope));
        }
        let cohorts = counts
            .into_iter()
            .map(|((plan, born_year), count)| Cohort {
                plan,
                born_year,
                count,
            })
            .collect();
        self.scope.view(&sim.world).set(Population { cohorts });
    }
}

impl Transition for PopulationTransition {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        if let Some(p) = scope.view(&sim.world).try_cloned::<&Population>() {
            for c in p.cohorts {
                l.add(&quantity(c.plan), year_key(c.born_year), c.count as i64);
            }
        }
        l
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        for (_, plan, year) in members(sim, scope) {
            l.add(&quantity(plan), year_key(year), 1);
        }
        l
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        let v = scope.view(&sim.world);
        v.has(Populated::id()) && !v.has(Population::id())
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let pop = scope
            .view(&sim.world)
            .try_cloned::<&Population>()
            .ok_or("no Population")?;
        let seed = sim
            .world
            .try_cloned::<&WorldStart>()
            .map(|w| w.seed)
            .unwrap_or(0);
        let pool = sim.world.try_cloned::<&NamePool>().unwrap_or_default();
        let now = sim.now();
        let this_year = calendar::to_civil(now).year as i32;
        let mut people = Vec::new();
        // Neighbours rarely share a given name: names already given here are drawn only once the pool runs out.
        let mut given_here: HashSet<String> = HashSet::new();
        for c in &pop.cohorts {
            if c.born_year > this_year {
                return Err(format!("cohort born in {} is in the future", c.born_year));
            }
            if c.plan.view(&sim.world).try_cloned::<&BodyPlan>().is_none() {
                return Err(format!(
                    "cohort plan {:?} is not a body plan",
                    sim.defs.name_of(c.plan)
                ));
            }
            let start =
                calendar::parse(&format!("{:04}-01-01", c.born_year)).map_err(|e| e.to_string())?;
            let end = calendar::parse(&format!("{:04}-01-01", c.born_year + 1))
                .map_err(|e| e.to_string())?;
            for slot in 0..c.count {
                let key = [
                    stable_key(sim, scope),
                    stable_key(sim, c.plan),
                    c.born_year as u64,
                    slot as u64,
                ];
                let mut rng = Rng::keyed(seed, &key);
                let mut born = Time(start.0 + rng.below((end.0 - start.0) as u64) as i64);
                if born > now {
                    // Someone born this year was born in the part of it that has passed.
                    born = Time(start.0 + rng.below((now.0 - start.0).max(1) as u64) as i64);
                }
                let given = pool
                    .given
                    .iter()
                    .find(|g| g.plan == c.plan)
                    .and_then(|g| {
                        let fresh: Vec<String> = g
                            .names
                            .iter()
                            .filter(|n| !given_here.contains(*n))
                            .cloned()
                            .collect();
                        rng.pick(if fresh.is_empty() { &g.names } else { &fresh })
                            .cloned()
                    })
                    .unwrap_or_default();
                given_here.insert(given.clone());
                let family = rng.pick(&pool.family).cloned().unwrap_or_default();
                people.push(Spec {
                    slot,
                    person: PersonSpec {
                        name: PersonName { given, family },
                        born,
                        plan: c.plan,
                        place: scope,
                    },
                });
            }
        }
        Ok(Box::new(RefinePlan { scope, people }))
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        Ok(Box::new(CoarsenPlan {
            scope,
            people: members(sim, scope),
        }))
    }
}

/// Refines populated places near external agents and coarsens the rest.
pub fn update_resolution(sim: &mut Sim) {
    let mut near: HashSet<Ent> = HashSet::new();
    let mut externals = Vec::new();
    sim.world
        .query::<()>()
        .with(External::id())
        .build()
        .each_entity(|e, _| externals.push(Ent::from(e)));
    for a in externals {
        let Some(here) = place_of(sim, a) else {
            continue;
        };
        let mut frontier = vec![here];
        near.insert(here);
        for _ in 0..POLICY_HOPS {
            let mut next = Vec::new();
            for p in frontier {
                for ex in space::exits(sim, p) {
                    if near.insert(ex.to) {
                        next.push(ex.to);
                    }
                }
            }
            frontier = next;
        }
    }
    let mut populated = Vec::new();
    sim.world
        .query::<()>()
        .with(Populated::id())
        .build()
        .each_entity(|e, _| populated.push(Ent::from(e)));
    for p in populated {
        let fine = PopulationTransition.is_fine(sim, p);
        let result = match (near.contains(&p), fine) {
            (true, false) => sim.refine(TRANSITION, p),
            (false, true) => sim.coarsen(TRANSITION, p),
            _ => Ok(()),
        };
        if let Err(e) = result {
            sim.emit(crate::Problem {
                what: format!("population at #{}: {e}", p.0),
            });
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Population>("base:Population")?;
    sim.tag::<Populated>("base:Populated")?;
    sim.component::<Member>("base:Member")?;
    sim.component::<NamePool>("base:NamePool")?;
    sim.transition(TRANSITION, PopulationTransition)?;
    sim.subscribe::<crate::builtin::Moved>(|sim, m| {
        if m.who.view(&sim.world).has(External::id()) {
            update_resolution(sim);
        }
    });
    Ok(())
}
