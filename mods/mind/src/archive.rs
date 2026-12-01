//! Minds through the population transition. When a place's people are folded into a population, their
//! minds go with them except for what matters most, which the place keeps in a [`MindArchive`]; when
//! they are refined again their pasts are regenerated from who they are and the archive is given back.
//!
//! The mind joins `base:population` with its own stage. It tracks, per person, their significant
//! memories: the [`KEEP`] most retained lived traces that are salient or are cultural items they picked
//! up. Coarsening moves exactly those into the archive and refining moves them back, so the count and
//! total emotional weight per person are conserved; the engine checks both. Everything else lived is
//! forgotten, as the contract allows, and the generated past is regenerated identically because it is
//! keyed by who the person is. Grief, the strongest attitudes and the slow parts of mental health travel
//! in the archive too but are not tracked.
//!
//! While coarse, the archive is also where members learn: what another area spreads through the
//! population (a song heard of in talk) is added to the member's entry ([`learn`]), so it is counted by
//! [`crate::prevalence`] and in their mind once they are refined.
//!
//! An archived person who is not among the members when the place is refined (the population changed
//! while coarse) stays in the archive.

use crate::lexicon::{Minutes, NodeData, NodeId};
use crate::likes::Attitude;
use crate::memory::{Mind, Source, Trace, flags};
use crate::state::{entity_key, minds, minds_mut, now_min};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use worldsim_base::population::{Member, Populated, Population};
use worldsim_engine::{Ent, Ledger, Plan, Sim, Transition};

/// Significant memories kept per person through coarsening.
pub const KEEP: usize = 24;
const KEEP_ATTITUDES: usize = 16;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Archived {
    pub key: u64,
    pub traces: Vec<Trace>,
    #[serde(default)]
    pub attitudes: Vec<(NodeId, Attitude)>,
    /// (who, level, since).
    #[serde(default)]
    pub grief: Vec<(NodeId, f32, Minutes)>,
    #[serde(default)]
    pub depression: f32,
    #[serde(default)]
    pub load: f32,
}

/// What a populated place keeps of the minds of its people while they are not individuals.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct MindArchive {
    pub people: Vec<Archived>,
}

/// On a populated place while the mind holds its people as individuals.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct MindFine;

fn is_cultural(m: &crate::state::Minds, t: &Trace) -> bool {
    matches!(m.lex.get(t.content), NodeData::Cultural(_))
}

/// The traces of a mind that the population transition tracks, most retained first.
pub fn significant(m: &crate::state::Minds, mind: &Mind, now: Minutes) -> Vec<Trace> {
    let mut v: Vec<(f64, Trace)> = mind
        .traces()
        .filter(|(_, t)| !t.has(flags::GENERATED) && (t.has(flags::SALIENT) || is_cultural(m, t)))
        .map(|(id, t)| (mind.retention(id, now), *t))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter().take(KEEP).map(|(_, t)| t).collect()
}

fn add_person(l: &mut Ledger, key: u64, traces: &[Trace]) {
    l.add("mind:significant", key, traces.len() as i64);
    l.add(
        "mind:significant_weight",
        key,
        traces.iter().map(|t| t.intensity as i64).sum(),
    );
}

fn members(sim: &Sim, scope: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Member>(|e, m| {
        if m.population == scope {
            out.push(Ent::from(e));
        }
    });
    out
}

fn archive(sim: &Sim, scope: Ent) -> MindArchive {
    scope
        .view(&sim.world)
        .try_cloned::<&MindArchive>()
        .unwrap_or_default()
}

struct Stage;

struct Coarsen {
    scope: Ent,
    people: Vec<Archived>,
}

impl Plan for Coarsen {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        for p in &self.people {
            add_person(&mut l, p.key, &p.traces);
        }
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        // Entries already in the archive hold their nodes; new ones take a hold here, since the minds
        // they come from release theirs when the people leave.
        let held: HashSet<u64> = archive(sim, self.scope)
            .people
            .iter()
            .map(|p| p.key)
            .collect();
        let lex = &mut minds_mut(sim).lex;
        for p in self.people.iter().filter(|p| !held.contains(&p.key)) {
            for t in &p.traces {
                lex.retain(t.content);
                if !t.source.from.is_none() {
                    lex.retain(t.source.from);
                }
            }
        }
        let v = self.scope.view(&sim.world);
        v.remove(MindFine::id());
        v.set(MindArchive {
            people: self.people,
        });
    }
}

struct Refine {
    scope: Ent,
    /// (member, archived entry to give back).
    restore: Vec<(Ent, Archived)>,
    orphans: Vec<Archived>,
}

impl Plan for Refine {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        for (_, p) in &self.restore {
            add_person(&mut l, p.key, &p.traces);
        }
        for p in &self.orphans {
            add_person(&mut l, p.key, &p.traces);
        }
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        for p in members(sim, self.scope) {
            crate::past::setup(sim, p);
        }
        let now = now_min(sim);
        for (who, a) in self.restore {
            let m = minds_mut(sim);
            let feelings = m.feelings;
            let Some(mind) = m.people.get_mut(&who) else {
                continue;
            };
            for t in &a.traces {
                mind.add(&mut m.lex, &feelings, *t);
                m.lex.release(t.content);
                if !t.source.from.is_none() {
                    m.lex.release(t.source.from);
                }
            }
            for (n, at) in &a.attitudes {
                mind.attitudes.set(*n, *at);
            }
            for &(n, level, since) in &a.grief {
                mind.health.grief.retain(|g| g.who != n);
                mind.health.grief.push(crate::health::Grief {
                    who: n,
                    level: crate::affect::Decay::new(level, now),
                    since,
                });
            }
            mind.health.depression = mind.health.depression.max(a.depression);
            mind.health.load.add(
                now,
                crate::health::LOAD_HALF_LIFE_MIN,
                0.0,
                a.load,
                0.0,
                1.0,
            );
            mind.refresh_trauma();
            crate::state::sync(sim, who);
        }
        let v = self.scope.view(&sim.world);
        v.add(MindFine::id());
        v.set(MindArchive {
            people: self.orphans,
        });
    }
}

fn archived(sim: &Sim, who: Ent, now: Minutes) -> Option<Archived> {
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let mut attitudes: Vec<(NodeId, Attitude)> = mind.attitudes.iter().collect();
    attitudes.sort_by_key(|(_, a)| std::cmp::Reverse(a.value.unsigned_abs()));
    attitudes.truncate(KEEP_ATTITUDES);
    Some(Archived {
        key: mind.key,
        traces: significant(m, mind, now),
        attitudes,
        grief: mind
            .health
            .grief
            .iter()
            .map(|g| {
                (
                    g.who,
                    g.level.value(now, crate::health::GRIEF_HALF_LIFE_MIN, 0.0),
                    g.since,
                )
            })
            .collect(),
        depression: mind.health.depression,
        load: mind.health.load(now),
    })
}

impl Transition for Stage {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        for p in archive(sim, scope).people {
            add_person(&mut l, p.key, &p.traces);
        }
        l
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let now = now_min(sim);
        let mut l = Ledger::new();
        let mut keys = HashSet::new();
        let m = minds(sim);
        for who in members(sim, scope) {
            if let Some(mind) = m.people.get(&who) {
                keys.insert(mind.key);
                add_person(&mut l, mind.key, &significant(m, mind, now));
            }
        }
        for p in archive(sim, scope).people {
            if !keys.contains(&p.key) {
                add_person(&mut l, p.key, &p.traces);
            }
        }
        l
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        scope.view(&sim.world).has(MindFine::id())
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let held = archive(sim, scope).people;
        let by_key: Vec<(Ent, u64)> = members(sim, scope)
            .into_iter()
            .map(|e| (e, entity_key(sim, e)))
            .collect();
        let mut restore = Vec::new();
        let mut orphans = Vec::new();
        for p in held {
            match by_key.iter().find(|(_, k)| *k == p.key) {
                Some((e, _)) => restore.push((*e, p)),
                None => orphans.push(p),
            }
        }
        Ok(Box::new(Refine {
            scope,
            restore,
            orphans,
        }))
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let now = now_min(sim);
        let mut people: Vec<Archived> = members(sim, scope)
            .into_iter()
            .filter_map(|e| archived(sim, e, now))
            .collect();
        let keys: HashSet<u64> = people.iter().map(|p| p.key).collect();
        people.extend(
            archive(sim, scope)
                .people
                .into_iter()
                .filter(|p| !keys.contains(&p.key)),
        );
        Ok(Box::new(Coarsen { scope, people }))
    }
}

/// Whether the archived member with `key` holds `content`.
pub(crate) fn holds(sim: &Sim, scope: Ent, key: u64, content: NodeId) -> bool {
    scope
        .view(&sim.world)
        .try_get::<Option<&MindArchive>>(|a| {
            a.is_some_and(|a| {
                a.people
                    .iter()
                    .any(|p| p.key == key && p.traces.iter().any(|t| t.content == content))
            })
        })
        .unwrap_or(false)
}

/// Keys of the archived people holding `content`.
pub(crate) fn holders(sim: &Sim, scope: Ent, content: NodeId) -> HashSet<u64> {
    scope
        .view(&sim.world)
        .try_get::<Option<&MindArchive>>(|a| {
            a.map(|a| {
                a.people
                    .iter()
                    .filter(|p| p.traces.iter().any(|t| t.content == content))
                    .map(|p| p.key)
                    .collect()
            })
            .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The member with `key` of the coarse population on `scope` comes to hold `content` (a cultural item
/// heard of, a piece of news) from `source`. It is kept as one of their significant memories, displacing
/// the least retained one when they already have [`KEEP`]. Returns whether it was new to them; false
/// also when the place's people are individuals, whose minds hold such things themselves.
pub(crate) fn learn(sim: &mut Sim, scope: Ent, key: u64, content: NodeId, source: Source) -> bool {
    if !sim.is_alive(scope)
        || scope.view(&sim.world).has(MindFine::id())
        || holds(sim, scope, key, content)
    {
        return false;
    }
    let now = now_min(sim);
    let mut a = archive(sim, scope);
    let i = match a.people.iter().position(|p| p.key == key) {
        Some(i) => i,
        None => {
            a.people.push(Archived {
                key,
                ..Default::default()
            });
            a.people.len() - 1
        }
    };
    let traces = &mut a.people[i].traces;
    let lex = &mut minds_mut(sim).lex;
    if traces.len() >= KEEP
        && let Some((j, _)) = traces
            .iter()
            .enumerate()
            .min_by(|x, y| x.1.retention(now).total_cmp(&y.1.retention(now)))
    {
        let old = traces.swap_remove(j);
        lex.release(old.content);
        if !old.source.from.is_none() {
            lex.release(old.source.from);
        }
    }
    let t = Trace::new(content, source, now);
    lex.retain(t.content);
    if !t.source.from.is_none() {
        lex.retain(t.source.from);
    }
    traces.push(t);
    scope.view(&sim.world).set(a);
    true
}

/// Marks populated places that start with individuals as fine for the mind's stage.
pub(crate) fn mark_fine_places(sim: &mut Sim) {
    let mut places = Vec::new();
    sim.world
        .query::<()>()
        .with(Populated::id())
        .without(Population::id())
        .build()
        .each_entity(|e, _| places.push(Ent::from(e)));
    for p in places {
        p.view(&sim.world).add(MindFine::id());
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<MindArchive>("mind:MindArchive")?;
    sim.tag::<MindFine>("mind:MindFine")?;
    sim.transition(worldsim_base::population::TRANSITION, Stage)?;
    Ok(())
}
