//! Social networks and information spread at coarse resolution.
//!
//! When a population's people fold into counts, social keeps a [`Fabric`] on the population's place:
//!
//! - **Internal ties** as directed tie counts per closeness band. Who exactly knows whom inside the
//!   population is forgotten; how many ties of each strength there are is conserved.
//! - **Ties across the boundary** exactly. A tie between a member and anyone else (an individual, a member
//!   of another population) is kept as a [`Dormant`] record keyed by both people's stable identities, in a
//!   world-wide [`DormantTies`] store, until both ends are individuals again.
//! - **Prevalence** of what social owns about cultural items: how many members use each expression
//!   (picked up, beyond the voice they were generated with) and how many have finished each work. Who
//!   *knows* an item is mind state, conserved by the mind area.
//!
//! The transition stage joins `base:population` and conserves all three. While coarse, a population
//! changes by event-driven diffusion ([`on_spread`]): items pass on through internal talk and through ties
//! to neighbouring populations (recorded in the minds of the members who learn them), expressions catch
//! on and fall out of use, and works get finished, at rates derived from the same constants that drive
//! talk at fine resolution ([`TALK_PER_DAY`], [`MENTION`]).

use crate::ties::{Bond, Tie, Ties};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use worldsim_base::population::{Member, Populated, Population};
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, life, space};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Duration, Ent, EventId, Ledger, Plan, Sim, Time, Transition};

/// Conversations a pair with a tie in each closeness band has per day, per direction.
pub const TALK_PER_DAY: [f64; 4] = [0.02, 0.15, 0.5, 1.2];
/// Chance that one conversation between a knower and a non-knower passes an item on, per unit of the
/// item's virality.
pub const MENTION: f64 = 0.12;
/// Share of an expression.s users who stop using it per day, per unit of (1 − its catchiness).
pub const FADE_PER_DAY: f64 = 0.004;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Prevalence {
    pub item: Ent,
    #[serde(default)]
    pub users: u32,
    #[serde(default)]
    pub finished: u32,
}

/// Ties to another population, counted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Link {
    pub to: Ent,
    pub ties: u32,
}

/// The coarse social representation of a populated place.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Fabric {
    /// Directed internal ties per closeness band.
    pub bands: [u32; 4],
    pub prevalence: Vec<Prevalence>,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub spread_event: EventId,
}

/// A tie with at least one end not an individual right now. Values in thousandths.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Dormant {
    pub holder: u64,
    pub other: u64,
    pub familiarity: i32,
    pub affection: i32,
    pub trust: i32,
    pub respect: i32,
    pub banter: i32,
    pub bonds: u32,
    pub contacts: u32,
    pub name_known: f32,
    pub nick: Option<String>,
    pub met: Time,
    pub last: Time,
}

/// A singleton.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct DormantTies {
    pub list: Vec<Dormant>,
}

fn q(v: f32) -> i32 {
    (v * 1000.0).round() as i32
}
fn uq(v: i32) -> f32 {
    v as f32 / 1000.0
}

const BONDS: [Bond; 13] = [
    Bond::Friend,
    Bond::Partner,
    Bond::Spouse,
    Bond::Ex,
    Bond::Parent,
    Bond::Child,
    Bond::Sibling,
    Bond::Relative,
    Bond::Flatmate,
    Bond::Neighbour,
    Bond::Colleague,
    Bond::Classmate,
    Bond::Rival,
];

fn bond_bits(bs: &[Bond]) -> u32 {
    bs.iter()
        .map(|b| 1u32 << BONDS.iter().position(|x| x == b).unwrap_or(31))
        .fold(0, |a, b| a | b)
}
fn bits_bonds(bits: u32) -> Vec<Bond> {
    BONDS
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .map(|(_, b)| *b)
        .collect()
}

impl Dormant {
    pub fn of(holder: u64, other: u64, t: &Tie) -> Self {
        Dormant {
            holder,
            other,
            familiarity: q(t.familiarity),
            affection: q(t.affection),
            trust: q(t.trust),
            respect: q(t.respect),
            banter: q(t.banter),
            bonds: bond_bits(&t.bonds),
            contacts: t.contacts,
            name_known: t.name_known,
            nick: t.nick.clone(),
            met: t.met,
            last: t.last,
        }
    }
    pub fn tie(&self, other: Ent) -> Tie {
        Tie {
            other,
            familiarity: uq(self.familiarity),
            affection: uq(self.affection),
            trust: uq(self.trust),
            respect: uq(self.respect),
            attraction: 0.0,
            banter: uq(self.banter),
            name_known: self.name_known,
            nick: self.nick.clone(),
            bonds: bits_bonds(self.bonds),
            met: self.met,
            last: self.last,
            contacts: self.contacts,
        }
    }
    fn ledger(&self, l: &mut Ledger) {
        let k = crate::key_of(&[self.holder, self.other]);
        l.add("social:tie", k, 1);
        l.add("social:tie/familiarity", k, self.familiarity as i64);
        l.add("social:tie/affection", k, self.affection as i64);
        l.add("social:tie/trust", k, self.trust as i64);
        l.add("social:tie/respect", k, self.respect as i64);
        l.add("social:tie/banter", k, self.banter as i64);
        l.add("social:tie/bonds", k, self.bonds as i64);
        l.add("social:tie/contacts", k, self.contacts as i64);
    }
}

/// Stable identity of a person across resolution changes.
pub fn person_key(sim: &Sim, e: Ent) -> u64 {
    crate::mindlink::person_key(sim, e)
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

/// Every individual by stable key.
fn individuals(sim: &Sim) -> HashMap<u64, Ent> {
    let mut out = HashMap::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| {
            let e = Ent::from(e);
            out.insert(person_key(sim, e), e);
        });
    out
}

/// Keys the members of a coarse population will have when refined.
fn member_keys(sim: &Sim, scope: Ent, pop: &Population) -> Vec<u64> {
    let mut out = Vec::new();
    for c in &pop.cohorts {
        for slot in 0..c.count {
            out.push(crate::mindlink::member_key(
                sim,
                scope,
                c.plan,
                c.born_year,
                slot,
            ));
        }
    }
    out
}

fn add_items(l: &mut Ledger, f: &Fabric) {
    for (i, b) in f.bands.iter().enumerate() {
        l.add("social:ties/band", i as u64, *b as i64);
    }
    for p in &f.prevalence {
        let k = p.item.0;
        l.add("social:users", k, p.users as i64);
        l.add("social:finished", k, p.finished as i64);
    }
    for link in &f.links {
        l.add("social:links", link.to.0, link.ties as i64);
    }
}

/// Measures a fine population: its members' ties and what they know.
fn measure_members(sim: &Sim, ms: &[Ent], fabric_links: &[Link]) -> (Fabric, Vec<Dormant>) {
    let now = sim.now();
    let mut f = Fabric {
        links: fabric_links.to_vec(),
        ..Default::default()
    };
    let set: std::collections::HashSet<Ent> = ms.iter().copied().collect();
    let mut ext = Vec::new();
    let mut prev: BTreeMap<Ent, Prevalence> = BTreeMap::new();
    for &m in ms {
        let mk = person_key(sim, m);
        if let Some(ts) = crate::ties::ties(sim, m) {
            for t in &ts.list {
                if set.contains(&t.other) {
                    f.bands[t.band(now)] += 1;
                } else {
                    ext.push(Dormant::of(mk, person_key(sim, t.other), t));
                }
            }
        }
        if let Some(v) = m.view(&sim.world).try_cloned::<&crate::word::Voice>() {
            for u in v.uses.iter().filter(|u| u.acquired && u.w >= USER_W) {
                prev.entry(u.expr)
                    .or_insert(Prevalence {
                        item: u.expr,
                        ..Default::default()
                    })
                    .users += 1;
            }
        }
        if let Some(md) = m.view(&sim.world).try_cloned::<&crate::culture::Media>() {
            for p in md.progress.iter().filter(|p| p.done) {
                prev.entry(p.work)
                    .or_insert(Prevalence {
                        item: p.work,
                        ..Default::default()
                    })
                    .finished += 1;
            }
        }
    }
    // Ties held by individuals outside towards members.
    let mut holders = Vec::new();
    sim.world.each_entity::<&Ties>(|e, ts| {
        let e = Ent::from(e);
        if !set.contains(&e) && ts.list.iter().any(|t| set.contains(&t.other)) {
            holders.push(e);
        }
    });
    for h in holders {
        let hk = person_key(sim, h);
        if let Some(ts) = crate::ties::ties(sim, h) {
            for t in ts.list.iter().filter(|t| set.contains(&t.other)) {
                ext.push(Dormant::of(hk, person_key(sim, t.other), t));
            }
        }
    }
    f.prevalence = prev.into_values().collect();
    (f, ext)
}

/// Usage weight from which someone counts as a user of an expression.
pub const USER_W: f32 = 0.25;

pub struct SocialStage;

fn dormant_involving(sim: &Sim, keys: &std::collections::HashSet<u64>) -> Vec<Dormant> {
    sim.single::<DormantTies>()
        .list
        .iter()
        .filter(|d| keys.contains(&d.holder) || keys.contains(&d.other))
        .cloned()
        .collect()
}

impl Transition for SocialStage {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        let mut l = Ledger::new();
        let v = scope.view(&sim.world);
        if let Some(f) = v.try_cloned::<&Fabric>() {
            add_items(&mut l, &f);
        }
        // Base holds the population in counts or in people; this stage runs after it on refining and
        // before it on coarsening, so during a transition the members may already (or still) exist.
        let keys = match v.try_cloned::<&Population>() {
            Some(pop) => member_keys(sim, scope, &pop).into_iter().collect(),
            None => members(sim, scope)
                .into_iter()
                .map(|m| person_key(sim, m))
                .collect(),
        };
        for d in dormant_involving(sim, &keys) {
            d.ledger(&mut l);
        }
        l
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let ms = members(sim, scope);
        let links = scope
            .view(&sim.world)
            .try_cloned::<&FineLinks>()
            .map(|f| f.0)
            .unwrap_or_default();
        let (f, live_ext) = measure_members(sim, &ms, &links);
        let mut l = Ledger::new();
        add_items(&mut l, &f);
        for d in &live_ext {
            d.ledger(&mut l);
        }
        let keys = ms.iter().map(|m| person_key(sim, *m)).collect();
        for d in dormant_involving(sim, &keys) {
            d.ledger(&mut l);
        }
        l
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        let v = scope.view(&sim.world);
        !v.has(Fabric::id()) && !v.has(Population::id())
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let ms = members(sim, scope);
        let links = scope
            .view(&sim.world)
            .try_cloned::<&FineLinks>()
            .map(|f| f.0)
            .unwrap_or_default();
        let (fabric, live_ext) = measure_members(sim, &ms, &links);
        let keys = ms.iter().map(|m| person_key(sim, *m)).collect();
        Ok(Box::new(CoarsenPlan {
            scope,
            members: ms,
            fabric,
            live_ext,
            stored: dormant_involving(sim, &keys),
        }))
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let fabric = scope
            .view(&sim.world)
            .try_cloned::<&Fabric>()
            .unwrap_or_default();
        let ms = members(sim, scope);
        let keys: std::collections::HashSet<u64> = ms.iter().map(|m| person_key(sim, *m)).collect();
        let stored = dormant_involving(sim, &keys);
        // Base has made the people already (this stage runs after it), so who exists is known.
        let people = individuals(sim);
        let mut wake = Vec::new();
        let mut keep = Vec::new();
        for d in stored {
            match (people.get(&d.holder), people.get(&d.other)) {
                (Some(h), Some(o)) => wake.push((*h, *o, d)),
                _ => keep.push(d),
            }
        }
        let seed = sim
            .world
            .try_cloned::<&WorldStart>()
            .map(|w| w.seed)
            .unwrap_or(0);
        let mut rng = Rng::keyed(seed, &[0x5_0C1A, scope.0, sim.now().0 as u64]);
        let mut sorted = ms.clone();
        sorted.sort_by_key(|m| person_key(sim, *m));
        // Internal ties: as many of each band as were counted, between distinct pairs.
        let n = sorted.len();
        let mut internal: Vec<(Ent, Ent, usize)> = Vec::new();
        let mut used = std::collections::HashSet::new();
        let pairs = n * n.saturating_sub(1);
        let wanted: u32 = fabric.bands.iter().sum();
        if wanted as usize > pairs {
            return Err(format!(
                "{wanted} internal ties counted but only {pairs} ordered pairs among {n} people"
            ));
        }
        for (band, count) in fabric.bands.iter().enumerate().rev() {
            let mut placed = 0;
            let mut tries = 0;
            while placed < *count {
                tries += 1;
                let (a, b) = if tries < 64 * (*count as usize + 4) {
                    let a = rng.below(n as u64) as usize;
                    let b = rng.below(n as u64) as usize;
                    (a, b)
                } else {
                    // Dense: take the first free pair in order.
                    match (0..n)
                        .flat_map(|a| (0..n).map(move |b| (a, b)))
                        .find(|(a, b)| a != b && !used.contains(&(*a, *b)))
                    {
                        Some(p) => p,
                        None => return Err("no free pair for an internal tie".into()),
                    }
                };
                if a == b || !used.insert((a, b)) {
                    continue;
                }
                internal.push((sorted[a], sorted[b], band));
                placed += 1;
            }
        }
        let mut knowledge = Vec::new();
        for p in &fabric.prevalence {
            let pool = &sorted;
            let users = take_preferring(&mut rng, pool, sim, p.item, p.users as usize);
            let finished = take_preferring(&mut rng, pool, sim, p.item, p.finished as usize);
            if users.len() < p.users as usize || finished.len() < p.finished as usize {
                return Err(format!(
                    "item #{} counted more users than there are people",
                    p.item.0
                ));
            }
            knowledge.push((p.item, users, finished));
        }
        let members = sorted.iter().map(|m| (person_key(sim, *m), *m)).collect();
        Ok(Box::new(RefinePlan {
            scope,
            members,
            fabric,
            internal,
            wake,
            keep_keys: keys,
            keep,
            knowledge,
        }))
    }
}

/// `n` people from `pool`, drawn first from those who know `item`.
fn take_preferring(rng: &mut Rng, pool: &[Ent], sim: &Sim, item: Ent, n: usize) -> Vec<Ent> {
    let (mut knowing, mut rest): (Vec<Ent>, Vec<Ent>) = pool
        .iter()
        .partition(|m| crate::mindlink::knows_item(sim, **m, item));
    let mut out = Vec::new();
    while out.len() < n {
        let from = if knowing.is_empty() {
            &mut rest
        } else {
            &mut knowing
        };
        if from.is_empty() {
            break;
        }
        let i = rng.below(from.len() as u64) as usize;
        out.push(from.swap_remove(i));
    }
    out
}

/// Links of a fine population, kept while it is fine so they survive a round trip.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct FineLinks(pub Vec<Link>);

struct CoarsenPlan {
    scope: Ent,
    members: Vec<Ent>,
    fabric: Fabric,
    live_ext: Vec<Dormant>,
    stored: Vec<Dormant>,
}

impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        for (i, b) in self.fabric.bands.iter().enumerate() {
            l.add("social:ties/band", i as u64, *b as i64);
        }
        for p in &self.fabric.prevalence {
            let k = p.item.0;
            l.add("social:users", k, p.users as i64);
            l.add("social:finished", k, p.finished as i64);
        }
        for link in &self.fabric.links {
            l.add("social:links", link.to.0, link.ties as i64);
        }
        for d in self.live_ext.iter().chain(&self.stored) {
            d.ledger(&mut l);
        }
        l
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let set: std::collections::HashSet<Ent> = self.members.iter().copied().collect();
        // Outsiders forget members as individuals; the store remembers the ties.
        let mut holders = Vec::new();
        sim.world.each_entity::<&Ties>(|e, ts| {
            let e = Ent::from(e);
            if !set.contains(&e) && ts.list.iter().any(|t| set.contains(&t.other)) {
                holders.push(e);
            }
        });
        for h in holders {
            if let Some(mut ts) = crate::ties::ties(sim, h) {
                ts.list.retain(|t| !set.contains(&t.other));
                h.view(&sim.world).set(ts);
            }
        }
        for &m in &self.members {
            m.view(&sim.world).remove(Ties::id());
            let mut targets = Vec::new();
            m.view(&sim.world)
                .each_target(crate::ties::AttractedTo::id(), |t| targets.push(t.id()));
            for t in targets {
                m.view(&sim.world)
                    .remove((crate::ties::AttractedTo::id(), t));
            }
        }
        sim.single_mut::<DormantTies>().list.extend(self.live_ext);
        self.scope.view(&sim.world).remove(FineLinks::id());
        self.scope.view(&sim.world).set(self.fabric);
        schedule_spread(sim, self.scope);
    }
}

struct RefinePlan {
    scope: Ent,
    members: Vec<(u64, Ent)>,
    fabric: Fabric,
    internal: Vec<(Ent, Ent, usize)>,
    wake: Vec<(Ent, Ent, Dormant)>,
    keep_keys: std::collections::HashSet<u64>,
    keep: Vec<Dormant>,
    knowledge: Vec<(Ent, Vec<Ent>, Vec<Ent>)>,
}

impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        let mut bands = [0u32; 4];
        for (_, _, b) in &self.internal {
            bands[*b] += 1;
        }
        for (i, b) in bands.iter().enumerate() {
            l.add("social:ties/band", i as u64, *b as i64);
        }
        for p in &self.fabric.prevalence {
            let k = p.item.0;
            let (_, users, finished) = self
                .knowledge
                .iter()
                .find(|(i, ..)| *i == p.item)
                .cloned()
                .unwrap_or_default();
            l.add("social:users", k, users.len() as i64);
            l.add("social:finished", k, finished.len() as i64);
        }
        for link in &self.fabric.links {
            l.add("social:links", link.to.0, link.ties as i64);
        }
        for (_, _, d) in &self.wake {
            d.ledger(&mut l);
        }
        for d in &self.keep {
            d.ledger(&mut l);
        }
        l
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let now = sim.now();
        let seed = sim
            .world
            .try_cloned::<&WorldStart>()
            .map(|w| w.seed)
            .unwrap_or(0);
        let mut by: HashMap<Ent, Ties> = HashMap::new();
        for (a, b, band) in &self.internal {
            let mut rng = Rng::keyed(seed, &[0x71E5, a.0, b.0]);
            let mut t = Tie::new(*b, now);
            // A tie whose closeness falls in the band's middle; refines the dimensions a band implies.
            let (lo, hi) = [(0.02, 0.14), (0.16, 0.39), (0.41, 0.69), (0.71, 0.98)][*band];
            let c = lo + (hi - lo) * rng.unit() as f32;
            t.familiarity = c;
            t.affection = c;
            t.trust = 0.5 + c * 0.4;
            t.respect = c * 0.5;
            t.banter = c * rng.unit() as f32 * 0.8;
            t.name_known = if *band > 0 { 1.0 } else { 0.0 };
            t.contacts = (c * 40.0) as u32;
            t.met = now;
            t.last = now;
            by.entry(*a).or_default().list.push(t);
        }
        for (h, o, d) in &self.wake {
            by.entry(*h)
                .or_insert_with(|| crate::ties::ties(sim, *h).unwrap_or_default())
                .list
                .push(d.tie(*o));
        }
        for (h, mut ts) in by {
            if let Some(existing) = crate::ties::ties(sim, h) {
                for t in existing.list {
                    if !ts.list.iter().any(|x| x.other == t.other) {
                        ts.list.push(t);
                    }
                }
            }
            ts.sort();
            h.view(&sim.world).set(ts);
        }
        let woken: std::collections::HashSet<(u64, u64)> = self
            .wake
            .iter()
            .map(|(_, _, d)| (d.holder, d.other))
            .collect();
        let keys = self.keep_keys;
        sim.single_mut::<DormantTies>().list.retain(|d| {
            !(woken.contains(&(d.holder, d.other))
                && (keys.contains(&d.holder) || keys.contains(&d.other)))
        });
        for (_, m) in &self.members {
            crate::voice::ensure(sim, *m);
        }
        for (item, users, finished) in self.knowledge {
            for m in users {
                if let Some(mut v) = m.view(&sim.world).try_cloned::<&crate::word::Voice>() {
                    let w = v.usage(item).max(USER_W + 0.05);
                    v.reinforce(item, 0.0);
                    if let Some(u) = v.uses.iter_mut().find(|u| u.expr == item) {
                        u.w = w;
                        u.acquired = true;
                    }
                    m.view(&sim.world).set(v);
                }
            }
            for m in finished {
                let mut md = m
                    .view(&sim.world)
                    .try_cloned::<&crate::culture::Media>()
                    .unwrap_or_default();
                let p = md.entry(item);
                p.done = true;
                p.minutes = crate::culture::work(sim, item)
                    .map(|w| w.minutes())
                    .unwrap_or(0.0);
                m.view(&sim.world).set(md);
            }
        }
        sim.cancel(self.fabric.spread_event);
        self.scope.view(&sim.world).remove(Fabric::id());
        self.scope
            .view(&sim.world)
            .set(FineLinks(self.fabric.links));
    }
}

/// Synthesises a coarse fabric for a population that has none: ties per person by population size, as
/// people in a neighbourhood have, and links to populations sharing the same enclosing place.
pub fn synthesise(sim: &mut Sim, scope: Ent) {
    let Some(pop) = scope.view(&sim.world).try_cloned::<&Population>() else {
        return;
    };
    let n: u32 = pop.cohorts.iter().map(|c| c.count).sum();
    let pairs = (n as u64 * n.saturating_sub(1) as u64) as u32;
    // Directed ties per person in each band, capped by who there is to know.
    let per = [6u32, 5, 3, 1];
    let mut bands = [0u32; 4];
    let mut left = pairs;
    for (i, p) in per.iter().enumerate().rev() {
        let want = (p * n).min(left);
        bands[i] = want;
        left -= want;
    }
    let mut links = Vec::new();
    let parent = space::container(sim, scope);
    let mut others = Vec::new();
    sim.world
        .query::<()>()
        .with(Populated::id())
        .build()
        .each_entity(|e, _| others.push(Ent::from(e)));
    for o in others {
        if o != scope && space::container(sim, o) == parent && parent.is_some() {
            let m: u32 = o
                .view(&sim.world)
                .try_cloned::<&Population>()
                .map(|p| p.cohorts.iter().map(|c| c.count).sum())
                .unwrap_or(0);
            let ties = ((n.min(m)) / 4).max(1);
            links.push(Link { to: o, ties });
        }
    }
    scope.view(&sim.world).set(Fabric {
        bands,
        prevalence: Vec::new(),
        links,
        spread_event: EventId::default(),
    });
    schedule_spread(sim, scope);
}

pub struct SpreadKind(pub worldsim_engine::EventKind);

fn pop_size(sim: &Sim, scope: Ent) -> u32 {
    scope
        .view(&sim.world)
        .try_cloned::<&Population>()
        .map(|p| p.cohorts.iter().map(|c| c.count).sum())
        .unwrap_or(0)
}

/// Daily conversations among members, from the tie counts (each tie talks in its own direction).
fn talk_per_day(f: &Fabric) -> f64 {
    f.bands
        .iter()
        .zip(TALK_PER_DAY)
        .map(|(c, r)| *c as f64 * r)
        .sum()
}

#[derive(Clone, Copy, Debug)]
enum Change {
    /// Someone who did not know the item hears of it in talk.
    Learn(Ent),
    /// Someone who knows an expression starts using it, from hearing others use it.
    Use(Ent),
    /// Someone stops using an expression.
    Drop(Ent),
    /// Someone who knows a work finishes it.
    Finish(Ent),
}

/// Cultural items social gives meaning to: expressions and works.
fn items(sim: &Sim) -> Vec<(Ent, f64, bool)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&crate::word::Expression>(|e, x| {
        let v = match x.register {
            crate::word::Register::Online | crate::word::Register::Casual => 0.6,
            _ => 0.4,
        };
        out.push((Ent::from(e), v, false));
    });
    sim.world.each_entity::<&crate::culture::Work>(|e, w| {
        out.push((Ent::from(e), w.virality as f64, true));
    });
    out
}

fn rates(sim: &Sim, scope: Ent, f: &Fabric) -> Vec<(Change, f64)> {
    let n = pop_size(sim, scope) as f64;
    if n < 1.0 {
        return Vec::new();
    }
    let talk = talk_per_day(f);
    let mut out = Vec::new();
    for (item, v, is_work) in items(sim) {
        let k = crate::mindlink::coarse_knowers(sim, scope, item) as f64;
        let p = f.prevalence.iter().find(|p| p.item == item);
        let users = p.map(|p| p.users as f64).unwrap_or(0.0);
        let finished = p.map(|p| p.finished as f64).unwrap_or(0.0);
        if k > 0.0 && k < n {
            let mut contacts = talk * (k / n) * ((n - k) / n);
            for link in &f.links {
                if link.to.view(&sim.world).has(Fabric::id()) {
                    let m = pop_size(sim, link.to).max(1) as f64;
                    let kk = crate::mindlink::coarse_knowers(sim, link.to, item) as f64;
                    contacts += link.ties as f64 * TALK_PER_DAY[1] * (kk / m) * ((n - k) / n);
                }
            }
            out.push((Change::Learn(item), contacts * MENTION * v));
        }
        if !is_work {
            if users > 0.0 && users < n {
                out.push((
                    Change::Use(item),
                    talk * (users / n) * ((n - users) / n) * ACCOMMODATE,
                ));
            }
            if users > 0.0 {
                out.push((Change::Drop(item), users * FADE_PER_DAY * (1.0 - v)));
            }
        } else if k > finished {
            out.push((Change::Finish(item), (k - finished) * FINISH_PER_DAY * v));
        }
    }
    out
}

/// Chance per conversation between a user and a non-user of an expression that the other picks it up.
pub const ACCOMMODATE: f64 = 0.04;
/// Share of the people who know a work but have not finished it who finish it per day, per unit of
/// virality.
pub const FINISH_PER_DAY: f64 = 0.01;

/// Schedules the next change to a coarse population (Gillespie).
pub fn schedule_spread(sim: &mut Sim, scope: Ent) {
    let Some(mut f) = scope.view(&sim.world).try_cloned::<&Fabric>() else {
        return;
    };
    sim.cancel(f.spread_event);
    let total: f64 = rates(sim, scope, &f).iter().map(|(_, r)| r).sum();
    f.spread_event = if total > 0.0 {
        let u = sim
            .single_mut::<worldsim_base::WorldRng>()
            .0
            .unit()
            .max(1e-12);
        let days = -u.ln() / total;
        let kind = sim.res::<SpreadKind>().0;
        let at = sim.now() + Duration::from_secs_f64((days * 86_400.0).min(3.0e9));
        sim.schedule(at, kind, scope, 0)
    } else {
        EventId::default()
    };
    scope.view(&sim.world).set(f);
}

/// One change to a coarse population.
pub fn on_spread(sim: &mut Sim, scope: Ent, ev: EventId) {
    let Some(mut f) = scope.view(&sim.world).try_cloned::<&Fabric>() else {
        return;
    };
    if f.spread_event != ev {
        return;
    }
    let rs = rates(sim, scope, &f);
    let total: f64 = rs.iter().map(|(_, r)| r).sum();
    if total > 0.0 {
        let mut x = sim.single_mut::<worldsim_base::WorldRng>().0.unit() * total;
        let mut pick = rs[0].0;
        for (c, r) in &rs {
            x -= r;
            if x <= 0.0 {
                pick = *c;
                break;
            }
        }
        let n = pop_size(sim, scope);
        let entry = |f: &mut Fabric, item: Ent| -> usize {
            match f.prevalence.iter().position(|p| p.item == item) {
                Some(i) => i,
                None => {
                    f.prevalence.push(Prevalence {
                        item,
                        users: 0,
                        finished: 0,
                    });
                    f.prevalence.len() - 1
                }
            }
        };
        match pick {
            Change::Learn(item) => {
                if let Some(key) = pick_learner(sim, scope, item) {
                    crate::mindlink::coarse_learn(sim, scope, item, key);
                }
            }
            Change::Use(item) => {
                let i = entry(&mut f, item);
                f.prevalence[i].users = (f.prevalence[i].users + 1).min(n);
            }
            Change::Drop(item) => {
                let i = entry(&mut f, item);
                f.prevalence[i].users = f.prevalence[i].users.saturating_sub(1);
            }
            Change::Finish(item) => {
                let i = entry(&mut f, item);
                f.prevalence[i].finished = (f.prevalence[i].finished + 1).min(n);
            }
        }
        f.prevalence.retain(|p| p.users > 0 || p.finished > 0);
    }
    f.spread_event = EventId::default();
    scope.view(&sim.world).set(f);
    schedule_spread(sim, scope);
}

/// Gives every coarse population without a fabric one. Runs at ready, after base has settled resolution.
pub fn ensure_fabrics(sim: &mut Sim) {
    let mut scopes = Vec::new();
    sim.world
        .query::<()>()
        .with(Population::id())
        .build()
        .each_entity(|e, _| scopes.push(Ent::from(e)));
    for s in scopes {
        if !s.view(&sim.world).has(Fabric::id()) {
            synthesise(sim, s);
        }
    }
}

/// A member of a coarse population who does not hold `item` yet, drawn at random.
fn pick_learner(sim: &mut Sim, scope: Ent, item: Ent) -> Option<u64> {
    let pop = scope.view(&sim.world).try_cloned::<&Population>()?;
    let n: u32 = pop.cohorts.iter().map(|c| c.count).sum();
    for _ in 0..32 {
        let mut i = sim
            .single_mut::<worldsim_base::WorldRng>()
            .0
            .below(n.max(1) as u64) as u32;
        for c in &pop.cohorts {
            if i < c.count {
                let key = crate::mindlink::member_key(sim, scope, c.plan, c.born_year, i);
                if !crate::mindlink::coarse_knows(sim, scope, item, key, c.born_year) {
                    return Some(key);
                }
                break;
            }
            i -= c.count;
        }
    }
    None
}
