//! The acquaintances people start with, from what the society mod declares about them: partners,
//! parents and children, siblings (sharing a parent), others in the same household, people working for
//! the same employer, classmates, and neighbours (homes opening onto the same place). Each becomes a
//! bonded tie both ways, as familiar as the bond implies; the mind's generated past then includes them
//! ([`crate::mindlink::provide_pasts`]), so people recognise those they live and work with.

use crate::ties::{self, Bond, Nudge};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use worldsim_base::{life, space};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};
use worldsim_society::{household, jobs, school};

/// (familiarity, affection, trust) a bond starts with.
fn start(b: Bond) -> (f32, f32, f32) {
    match b {
        Bond::Partner | Bond::Spouse | Bond::Parent | Bond::Child => (0.85, 0.6, 0.75),
        Bond::Sibling => (0.85, 0.5, 0.7),
        Bond::Relative => (0.5, 0.35, 0.6),
        Bond::Flatmate => (0.6, 0.25, 0.6),
        Bond::Colleague | Bond::Classmate => (0.4, 0.12, 0.55),
        Bond::Neighbour => (0.2, 0.08, 0.55),
        Bond::Friend => (0.6, 0.45, 0.65),
        Bond::Ex | Bond::Rival => (0.4, -0.1, 0.4),
    }
}

/// Every pair `(a, b, bond)` where `b` is `a`'s `bond`, among `people`, each unordered pair once with its
/// closest bond.
fn pairs(sim: &Sim, people: &[Ent]) -> Vec<(Ent, Ent, Bond)> {
    let mut found: HashMap<(Ent, Ent), Bond> = HashMap::new();
    let mut add = |a: Ent, b: Ent, bond: Bond| {
        if a == b || !life::is_person(sim, b) {
            return;
        }
        let (key, bond) = if a < b {
            ((a, b), bond)
        } else {
            ((b, a), bond.converse())
        };
        let rank = |x: Bond| {
            BONDS_BY_CLOSENESS
                .iter()
                .position(|y| *y == x)
                .unwrap_or(usize::MAX)
        };
        match found.get(&key) {
            Some(old) if rank(*old) <= rank(bond) => {}
            _ => {
                found.insert(key, bond);
            }
        }
    };
    let mut by_household: HashMap<Ent, Vec<Ent>> = HashMap::new();
    let mut by_employer: HashMap<Ent, Vec<Ent>> = HashMap::new();
    let mut by_class: HashMap<Ent, Vec<Ent>> = HashMap::new();
    let mut by_doorstep: HashMap<Ent, BTreeSet<Ent>> = HashMap::new();
    for &p in people {
        for q in household::partners(sim, p) {
            add(p, q, Bond::Partner);
        }
        for c in household::children(sim, p) {
            add(p, c, Bond::Child);
        }
        let parents = household::parents(sim, p);
        for par in &parents {
            for sib in household::children(sim, *par) {
                add(p, sib, Bond::Sibling);
            }
        }
        if let Some(h) = household::household_of(sim, p) {
            by_household.entry(h).or_default().push(p);
            if let Some(home) = household::home(sim, h) {
                for x in space::exits(sim, home) {
                    by_doorstep.entry(x.to).or_default().insert(p);
                }
            }
        }
        for j in jobs::jobs(sim, p) {
            if let Some(pos) = jobs::position(sim, j.position) {
                by_employer.entry(pos.employer).or_default().push(p);
            }
        }
        if let Some(e) = school::enrolment(sim, p) {
            by_class.entry(e.class).or_default().push(p);
        }
    }
    for (group, bond) in [
        (
            by_household.values().cloned().collect::<Vec<_>>(),
            Bond::Flatmate,
        ),
        (by_employer.values().cloned().collect(), Bond::Colleague),
        (by_class.values().cloned().collect(), Bond::Classmate),
        (
            by_doorstep
                .values()
                .map(|s| s.iter().copied().collect())
                .collect(),
            Bond::Neighbour,
        ),
    ] {
        for members in group {
            for &a in &members {
                for &b in &members {
                    add(a, b, bond);
                }
            }
        }
    }
    let mut out: Vec<(Ent, Ent, Bond)> = found
        .into_iter()
        .map(|((a, b), bond)| (a, b, bond))
        .collect();
    out.sort_by_key(|(a, b, _)| (*a, *b));
    out
}

/// Closest first: a flatmate who is also a sibling is a sibling.
const BONDS_BY_CLOSENESS: [Bond; 13] = [
    Bond::Spouse,
    Bond::Partner,
    Bond::Parent,
    Bond::Child,
    Bond::Sibling,
    Bond::Relative,
    Bond::Friend,
    Bond::Flatmate,
    Bond::Ex,
    Bond::Rival,
    Bond::Colleague,
    Bond::Classmate,
    Bond::Neighbour,
];

/// Gives everyone the acquaintances society declares for them. Ties already closer are kept as they are.
pub fn from_society(sim: &mut Sim) {
    apply(sim, None);
}

/// People who came into being as individuals since the last [`on_settle`]. A singleton.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct Arrived {
    pub people: Vec<Ent>,
    pub event: worldsim_engine::EventId,
}

/// Someone appeared (from data, birth or refinement). Their acquaintances are settled once whatever
/// brought them into being has finished, since a refined person's household and job are set by society
/// only after they appear; everyone who appeared at that moment is settled in one pass.
pub fn on_appeared(sim: &mut Sim, who: Ent, kind: worldsim_engine::EventKind) {
    let now = sim.now();
    let a = sim.single_mut::<Arrived>();
    a.people.push(who);
    if a.event == worldsim_engine::EventId::default() {
        let ev = sim.schedule(now, kind, Ent::NONE, 0);
        sim.single_mut::<Arrived>().event = ev;
    }
}

pub fn on_settle(sim: &mut Sim) {
    let a = std::mem::take(sim.single_mut::<Arrived>());
    let only: HashSet<Ent> = a.people.into_iter().filter(|e| sim.is_alive(*e)).collect();
    if only.is_empty() {
        return;
    }
    for who in apply(sim, Some(&only)) {
        worldsim_mind::shared_past_changed(sim, who);
    }
}

/// Applies the acquaintances among all people, or only those involving someone in `only`. Returns
/// everyone whose ties it touched.
fn apply(sim: &mut Sim, only: Option<&HashSet<Ent>>) -> Vec<Ent> {
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    let mut touched = BTreeSet::new();
    for (a, b, bond) in pairs(sim, &people) {
        if only.is_some_and(|o| !o.contains(&a) && !o.contains(&b)) {
            continue;
        }
        touched.insert(a);
        touched.insert(b);
        ties::bond(sim, a, b, bond);
        for (x, y, bx) in [(a, b, bond), (b, a, bond.converse())] {
            let (f, aff, trust) = start(bx);
            // Family have known each other since the younger was born.
            let since = (bx.is_family() && !bx.is_romantic())
                .then(|| life::born(sim, x).max(life::born(sim, y)))
                .flatten();
            ties::with_tie(sim, x, y, |t| {
                if let Some(s) = since {
                    t.met = t.met.min(s);
                }
                t.familiarity = t.familiarity.max(f);
                t.affection = t.affection.max(aff);
                t.trust = t.trust.max(trust);
                if bx.is_romantic() || bx.is_family() || bx == Bond::Flatmate {
                    t.knows_name = true;
                }
            });
            if bx.is_romantic() && ties::attraction(sim, x, y) < 0.5 {
                ties::nudge(
                    sim,
                    x,
                    y,
                    Nudge {
                        attraction: 0.6,
                        ..Default::default()
                    },
                );
            }
        }
    }
    touched.into_iter().collect()
}
