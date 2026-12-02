//! Generated pasts. A person who comes into being (from data, or refined from a population) arrives
//! with a lifetime: minds are densely linked, so an empty graph would not behave like anyone.
//!
//! **The life plan.** From who the person is (their key), when they were born and their personality,
//! [`LifePlan::generate`] decides which kinds of life event (`mind:Episode` data) their life held, when,
//! with whom, and how strongly they were felt. People who exist only in the past (a grandmother, a
//! childhood friend) are abstract nodes keyed by role, so the grandmother who cooked is the one who
//! died. Events are consistent with each other (nobody visits a grandmother after her funeral; one first
//! marriage) and with the world: settings are the world's own places where the person grew up locally,
//! the cultural items they know are those their cohort met at the right age ([`crate::culture`]), and
//! mods that know who someone shares a past with (a household, a family) say so through
//! [`add_past_provider`], so a partner in the past is the partner in the world.
//!
//! **Chapters and resolution.** The plan is cut into life chapters by age. Each chapter is an entity
//! with a node in the person's graph, linked to its places, people, cues, feelings and songs. Coarse, a
//! chapter keeps only that node and a [`ChapterSummary`]: how many events it holds and their total
//! emotional weight. Refined, it holds one trace per event. The transition `mind:chapter` conserves the
//! count and the weight exactly: refining regenerates the same events from the plan and shares the
//! weight among them in proportion to their generated intensities, so weight a person has worked through
//! since (a trauma processed) stays worked through. A chapter is refined when activation reaches its
//! node and coarsened again when its traces have gone unused.

use crate::affect::Emotion;
use crate::culture;
use crate::data::{Catalog, Episode, ToldPart};
use crate::lexicon::{Minutes, NO_TIME, NodeId, Statement, fnv, key_of};
use crate::memory::{Mind, NO_CHAPTER, Ref, Source, SourceKind, Trace, flags, minutes};
use crate::personality::Personality;
use crate::state::{ensure_loaded, entity_key, minds, minds_mut, name_node, node_of, now_min};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use worldsim_base::prose;
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::rng::Rng;
use worldsim_base::{Problem, calendar, life, space};
use worldsim_engine::{Ent, Ledger, Plan, Sim, Time, Transition};

pub const TRANSITION: &str = "mind:chapter";

/// Life chapters by age: (from, to, name).
pub const BANDS: [(f64, f64, &str); 8] = [
    (0.0, 6.0, "early_childhood"),
    (6.0, 12.0, "childhood"),
    (12.0, 18.0, "adolescence"),
    (18.0, 25.0, "young_adulthood"),
    (25.0, 35.0, "adulthood"),
    (35.0, 50.0, "middle_age"),
    (50.0, 65.0, "later_adulthood"),
    (65.0, 200.0, "old_age"),
];

const YEAR_MS: f64 = 365.2425 * 86_400_000.0;

/// A chapter of someone's generated past. The scope of the `mind:chapter` transition.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Chapter {
    pub person: Ent,
    pub index: u8,
    pub node: NodeId,
    pub start: Time,
    pub end: Time,
}

/// Present while a chapter is coarse: what it holds, without the events themselves.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct ChapterSummary {
    pub events: u32,
    /// Sum of the events' emotional intensities (0–255 each).
    pub weight: u32,
    /// Unprocessed trauma held in the chapter, 0–255.
    pub trauma: u8,
}

/// Someone a person shares a past with, as another mod knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedPast {
    pub other: Ent,
    /// The role they play in the person's past (`mind:role/partner`, `mind:role/mother`). The role's
    /// generated events then involve them rather than someone invented.
    pub role: String,
    pub since: Time,
    /// How close, 0–1.
    pub closeness: f32,
}

pub type PastProvider = Rc<dyn Fn(&Sim, Ent) -> Vec<SharedPast>>;

#[derive(Default)]
pub struct PastProviders(pub Vec<PastProvider>);

/// Lets a mod that knows who someone shares a past with (households, kinship) tell the generator.
pub fn add_past_provider(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> Vec<SharedPast> + 'static) {
    sim.res_mut::<PastProviders>().0.push(Rc::new(f));
}

/// One event of a life plan.
#[derive(Clone, Debug)]
pub struct Planned {
    /// Index into the catalog's episodes.
    pub template: usize,
    pub at: Time,
    /// For a recurring experience, when it last happened.
    pub until: Time,
    pub chapter: u8,
    pub intensity: u8,
    pub trauma: bool,
}

#[derive(Clone, Debug)]
pub struct LifePlan {
    pub events: Vec<Planned>,
    /// (start, end) of each chapter lived so far.
    pub chapters: Vec<(Time, Time)>,
}

fn years_after(t: Time, years: f64) -> Time {
    Time(t.0 + (years * YEAR_MS) as i64)
}

fn age_at(born: Time, t: Time) -> f64 {
    (t.0 - born.0) as f64 / YEAR_MS
}

impl LifePlan {
    /// The life of the person with `key`, born at `born`, up to `until`.
    pub fn generate(c: &Catalog, key: u64, born: Time, until: Time, p: &Personality) -> LifePlan {
        let age_now = age_at(born, until).max(0.0);
        let mut events = Vec::new();
        for (ti, (id, ep)) in c.episodes.iter().enumerate() {
            if age_now < ep.ages[0] as f64 {
                continue;
            }
            let mut rng = Rng::keyed(c.seed, &[key, fnv(id.as_bytes())]);
            let neg = ep.feel.is_some_and(|f| f.emotion.valence() < 0.0);
            let chance = ep.chance * if neg { 1.0 + 0.1 * p.neuroticism } else { 1.0 };
            if rng.unit() as f32 >= chance {
                continue;
            }
            let lo = ep.ages[0] as f64;
            let hi = (ep.ages[1] as f64).min(age_now);
            let age = lo + rng.unit() * (hi - lo).max(0.0);
            let at = years_after(born, age);
            if at > until {
                continue;
            }
            let until_t = if ep.recurring > 0 {
                years_after(born, hi).min(until).max(at)
            } else {
                at
            };
            let react = if neg {
                p.negative_reactivity()
            } else {
                p.positive_reactivity()
            };
            let base = ep.feel.map(|f| f.intensity).unwrap_or(0.1);
            let intensity = (base * react * (0.75 + 0.5 * rng.unit() as f32)).clamp(0.02, 1.0);
            let trauma = (rng.unit() as f32) < ep.trauma * (1.0 + 0.3 * p.neuroticism).max(0.2);
            events.push(Planned {
                template: ti,
                at,
                until: until_t,
                chapter: 0,
                intensity: (intensity * 255.0).round().max(1.0) as u8,
                trauma,
            });
        }
        events.sort_by_key(|e| (e.at, e.template));
        let mut groups: Vec<&str> = Vec::new();
        let mut deaths: Vec<(String, Time)> = Vec::new();
        let mut kept = Vec::with_capacity(events.len());
        for mut e in events {
            let ep = &c.episodes[e.template].1;
            if !ep.group.is_empty() {
                if groups.contains(&ep.group.as_str()) {
                    continue;
                }
                groups.push(&ep.group);
            }
            let dead_before =
                |role: &str, t: Time| deaths.iter().any(|(r, d)| r == role && *d <= t);
            if ep.with.iter().any(|r| dead_before(r, e.at)) {
                continue;
            }
            for r in &ep.with {
                if let Some((_, d)) = deaths.iter().find(|(x, _)| x == r) {
                    e.until = e.until.min(*d);
                }
            }
            if ep.loss
                && let Some(r) = ep.with.first()
            {
                deaths.push((r.clone(), e.at));
            }
            e.chapter = band_of(age_at(born, e.at));
            kept.push(e);
        }
        let mut chapters = Vec::new();
        for (i, (lo, hi, _)) in BANDS.iter().enumerate() {
            if age_now < *lo && i > 0 {
                break;
            }
            let start = years_after(born, *lo);
            let end = years_after(born, *hi).min(until);
            chapters.push((start, end));
        }
        LifePlan {
            events: kept,
            chapters,
        }
    }

    pub fn in_chapter(&self, ch: u8) -> impl Iterator<Item = &Planned> {
        self.events.iter().filter(move |e| e.chapter == ch)
    }
}

fn band_of(age: f64) -> u8 {
    BANDS
        .iter()
        .position(|(lo, hi, _)| age >= *lo && age < *hi)
        .unwrap_or(BANDS.len() - 1) as u8
}

/// Who a role is in this person's past: a world entity if a provider named one, else someone invented.
fn cast_node(sim: &mut Sim, who: Ent, role: &str) -> NodeId {
    if let Some(&(_, n)) = minds(sim).people[&who]
        .cast
        .0
        .iter()
        .find(|(r, _)| minds(sim).lex.concept_name(*r) == Some(role))
    {
        return n;
    }
    let catalog = crate::state::catalog(sim).clone();
    let m = minds_mut(sim);
    let key = m.people[&who].key;
    let class = m.lex.concept(role);
    let mut rng = Rng::keyed(catalog.seed, &[key, fnv(role.as_bytes()), 0xCA57]);
    let label = rng.pick(&catalog.names).cloned().unwrap_or_default();
    let n = m
        .lex
        .abstract_node(key_of(&[key, fnv(role.as_bytes())]), class, &label);
    m.people
        .get_mut(&who)
        .expect("mind")
        .cast
        .0
        .push((class, n));
    n
}

/// The world's place an event of a chapter happened in, when it happened locally (always, in the current
/// chapter) and the world has a place of its kind.
fn setting_place(
    sim: &Sim,
    key: u64,
    home: Option<Ent>,
    chapter: u8,
    kind: &str,
    current: bool,
) -> Option<Ent> {
    let c = crate::state::catalog(sim);
    let mut rng = Rng::keyed(c.seed, &[key, chapter as u64, 0x10CA1]);
    let local = current || rng.unit() < 0.35;
    if !local {
        return None;
    }
    if kind == "home"
        && let Some(h) = home
    {
        return Some(h);
    }
    let places = c.settings.get(kind)?;
    Rng::keyed(c.seed, &[key, fnv(kind.as_bytes())])
        .pick(places)
        .copied()
}

/// Where an event of a chapter happened.
fn setting_node(
    sim: &mut Sim,
    who: Ent,
    home: Option<Ent>,
    chapter: u8,
    kind: &str,
    current: bool,
) -> NodeId {
    if kind.is_empty() {
        return NodeId::NONE;
    }
    let key = minds(sim).people[&who].key;
    if let Some(p) = setting_place(sim, key, home, chapter, kind, current) {
        return node_of(sim, p);
    }
    let m = minds_mut(sim);
    let class = m.lex.concept(&format!("mind:setting/{kind}"));
    m.lex.abstract_node(
        key_of(&[key, chapter as u64, fnv(kind.as_bytes())]),
        class,
        kind,
    )
}

/// An event ready to become a trace, with everything named so it can be resolved when committed.
struct EventSpec {
    statement_pred: String,
    obj_role: Option<String>,
    others: Vec<String>,
    setting: String,
    cues: Vec<String>,
    trace: Trace,
}

fn event_spec(c: &Catalog, p: &Planned, until: Time, retold_seed: u64) -> EventSpec {
    let ep: &Episode = &c.episodes[p.template].1;
    let now = minutes(until);
    let years_since = ((until.0 - p.at.0) as f64 / YEAR_MS).max(0.0);
    let mut rng = Rng::keyed(c.seed, &[retold_seed, p.template as u64, 0x7E11]);
    let mut n = ep.recurring.max(1) as f64 + ep.retold as f64 * years_since;
    if p.trauma {
        n += 6.0 * years_since.min(5.0);
    }
    let last = if ep.recurring > 0 {
        minutes(p.until)
    } else if ep.retold > 0.0 && years_since > 0.0 {
        let gap_days = 365.0 / ep.retold as f64;
        now - (rng.unit() * gap_days.min(years_since * 365.0) * 1440.0) as Minutes
    } else {
        minutes(p.at)
    };
    let feel = ep.feel;
    let mut t = Trace::new(
        NodeId::NONE,
        Source {
            kind: SourceKind::Generated,
            from: NodeId::NONE,
        },
        minutes(p.at),
    )
    .feeling(
        feel.map(|f| f.emotion),
        feel.map(|f| {
            if f.valence == 0.0 {
                f.emotion.valence()
            } else {
                f.valence.signum()
            }
        })
        .unwrap_or(0.0)
            * p.intensity as f32
            / 255.0,
        p.intensity as f32 / 255.0,
    );
    t.intensity = p.intensity;
    t.n = n.min(u16::MAX as f64) as u16;
    t.last = last.max(t.first);
    t.chapter = p.chapter;
    t.flags = flags::GENERATED;
    if ep.recurring > 0 {
        t.flags |= flags::RECURRING;
    }
    if p.trauma {
        t.flags |= flags::TRAUMA;
    }
    if p.intensity as f32 >= crate::perceive::SALIENT_INTENSITY * 255.0 {
        t.flags |= flags::SALIENT;
    }
    EventSpec {
        statement_pred: ep.what.clone(),
        obj_role: ep.with.first().cloned(),
        others: ep.with.iter().skip(1).cloned().collect(),
        setting: ep.setting.clone(),
        cues: ep.cues.clone(),
        trace: t,
    }
}

fn person_born(sim: &Sim, who: Ent) -> Option<Time> {
    life::born(sim, who)
}

/// The plan of a person whose mind exists.
fn plan_of(sim: &Sim, who: Ent) -> Option<(LifePlan, Time)> {
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let born = person_born(sim, who)?;
    let until = mind_past_until(sim, who)?;
    Some((
        LifePlan::generate(
            crate::state::catalog(sim),
            mind.key,
            born,
            until,
            &mind.personality,
        ),
        until,
    ))
}

fn who_home(sim: &Sim, who: Ent) -> Option<Ent> {
    who.view(&sim.world)
        .try_cloned::<&PastUntil>()
        .map(|p| p.home)
        .filter(|h| !h.is_none() && sim.is_alive(*h))
}

/// When the person's past was generated up to: the moment they came into being as an individual.
fn mind_past_until(sim: &Sim, who: Ent) -> Option<Time> {
    who.view(&sim.world)
        .try_cloned::<&PastUntil>()
        .map(|p| p.at)
}

/// When a person's generated past ends and their lived life begins.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct PastUntil {
    pub at: Time,
    /// Where they lived then: the home their current chapter is set in.
    #[serde(default)]
    pub home: Ent,
}

/// The personality a person's mind invents for them when it is set up, unless one is already set.
pub(crate) fn invent_personality(sim: &mut Sim, who: Ent) -> Personality {
    ensure_loaded(sim);
    let key = entity_key(sim, who);
    Personality::generate(&mut Rng::keyed(
        crate::state::catalog(sim).seed,
        &[key, 0x9E450],
    ))
}

/// Sets up the mind of a person who has just come into being: personality (unless already set, as a
/// character creator does), generated past, likes and the state their past leaves them in. Does nothing
/// if they already have a mind.
pub fn setup(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) || minds(sim).people.contains_key(&who) {
        return;
    }
    ensure_loaded(sim);
    let now = sim.now();
    let nowm = minutes(now);
    let key = entity_key(sim, who);
    let me = node_of(sim, who);
    let catalog = crate::state::catalog(sim).clone();
    let personality = match who.view(&sim.world).try_cloned::<&Personality>() {
        Some(p) => p,
        None => invent_personality(sim, who),
    };
    who.view(&sim.world).set(personality);
    let home = space::place_of(sim, who);
    who.view(&sim.world).set(PastUntil {
        at: now,
        home: home.unwrap_or_default(),
    });
    minds_mut(sim)
        .people
        .insert(who, Mind::new(key, me, personality, nowm));

    let shared = shared_pasts(sim, who);
    for s in &shared {
        cast_shared(sim, who, s);
    }

    if let Some(born) = person_born(sim, who) {
        let plan = LifePlan::generate(&catalog, key, born, now, &personality);
        build_past(sim, who, &catalog, &plan, born, home);
        for s in &shared {
            known_since(sim, who, s);
        }
        let current = minds(sim).people[&who].chapters.last().copied();
        if let Some(ch) = current
            && let Err(e) = sim.refine(TRANSITION, ch)
        {
            sim.emit(Problem {
                what: format!("refining the current chapter of #{}: {e}", who.0),
            });
        }
    }
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.refresh_trauma();
        let h = &mut m.health;
        h.depression =
            (0.35 * h.grief_level(nowm) + 0.25 * h.trauma + 0.04 * personality.neuroticism)
                .clamp(0.0, 0.6);
    }
    crate::recall::schedule_intrusion(sim, who);
    crate::routine::schedule_daily(sim, who);
    crate::state::sync(sim, who);
}

fn shared_pasts(sim: &Sim, who: Ent) -> Vec<SharedPast> {
    sim.res::<PastProviders>()
        .0
        .clone()
        .iter()
        .flat_map(|f| f(sim, who))
        .collect()
}

/// Puts someone `who` shares a past with into their mind's cast, with the familiarity and feeling the
/// relationship has built.
fn cast_shared(sim: &mut Sim, who: Ent, s: &SharedPast) {
    let other = node_of(sim, s.other);
    let m = minds_mut(sim);
    let class = m.lex.concept(&s.role);
    let Some(mind) = m.people.get_mut(&who) else {
        return;
    };
    if !mind.cast.0.iter().any(|(r, _)| *r == class) {
        mind.cast.0.push((class, other));
    }
    if !mind.shared_with.contains(&other) {
        mind.shared_with.push(other);
    }
    mind.attitudes.learn(other, s.closeness, 0.8);
    for _ in 0..(8.0 * s.closeness) as u32 {
        mind.attitudes.expose(other);
    }
}

/// The people `who` shares a past with may have changed (they came into being as an individual after
/// their mind was set up, or someone they have long known did): gives their mind the shared pasts it
/// does not hold yet, as setting up would have.
pub fn update_shared(sim: &mut Sim, who: Ent) {
    if !minds(sim).people.contains_key(&who) {
        return;
    }
    for s in shared_pasts(sim, who) {
        let other = node_of(sim, s.other);
        if minds(sim).people[&who].shared_with.contains(&other) {
            continue;
        }
        cast_shared(sim, who, &s);
        known_since(sim, who, &s);
    }
    crate::state::sync(sim, who);
}

/// A shared past as a memory: knowing someone since a time, with the feeling of the relationship.
fn known_since(sim: &mut Sim, who: Ent, s: &SharedPast) {
    let other = node_of(sim, s.other);
    let me = minds(sim).people[&who].me;
    let knows = minds_mut(sim).lex.concept("mind:rel/knows");
    let st = Statement::new(me, knows, other).at(minutes(s.since), NodeId::NONE);
    let Ok(content) = crate::state::statement(sim, st) else {
        return;
    };
    let now = now_min(sim);
    let m = minds_mut(sim);
    let feelings = m.feelings;
    let mind = m.people.get_mut(&who).expect("mind");
    let mut t = Trace::new(
        content,
        Source {
            kind: SourceKind::Generated,
            from: NodeId::NONE,
        },
        minutes(s.since),
    )
    .feeling(Some(Emotion::Affection), s.closeness, s.closeness);
    let years = ((now - minutes(s.since)) as f32 / (1440.0 * 365.0)).max(0.0);
    t.n = (1.0 + 50.0 * years * s.closeness).min(u16::MAX as f32) as u16;
    t.last = now - 60;
    t.flags = flags::GENERATED | flags::RECURRING;
    mind.add(&mut m.lex, &feelings, t);
}

fn build_past(
    sim: &mut Sim,
    who: Ent,
    c: &Catalog,
    plan: &LifePlan,
    born: Time,
    home: Option<Ent>,
) {
    let now = sim.now();
    let nowm = minutes(now);
    let me = minds(sim).people[&who].me;
    let last = plan.chapters.len().saturating_sub(1);
    let mut chapter_nodes = Vec::new();
    for (i, &(start, end)) in plan.chapters.iter().enumerate() {
        let name = BANDS[i].2;
        let m = minds_mut(sim);
        let key = m.people[&who].key;
        let class = m.lex.concept(&format!("mind:chapter/{name}"));
        let node = m
            .lex
            .abstract_node(key_of(&[key, 0xC4A9, i as u64]), class, name);
        let (events, weight, trauma) = plan.in_chapter(i as u8).fold((0u32, 0u32, 0u32), |a, e| {
            (
                a.0 + 1,
                a.1 + e.intensity as u32,
                a.2 + if e.trauma { e.intensity as u32 / 2 } else { 0 },
            )
        });
        let ent: Ent = sim
            .world
            .entity()
            .set(Chapter {
                person: who,
                index: i as u8,
                node,
                start,
                end,
            })
            .set(ChapterSummary {
                events,
                weight,
                trauma: trauma.min(255) as u8,
            })
            .into();
        let m = minds_mut(sim);
        let mind = m.people.get_mut(&who).expect("mind");
        mind.chapters.push(ent);
        mind.coarse_trauma += trauma.min(255) as f32 / 255.0 * 0.5;
        // Recent chapters are more accessible.
        let recency = 0.15 + 0.35 * (i as f32 + 1.0) / (last as f32 + 1.0);
        mind.graph.link(Ref::node(me), Ref::node(node), recency);
        chapter_nodes.push(node);
    }

    for e in &plan.events {
        let ep = &c.episodes[e.template].1;
        let ch = chapter_nodes
            .get(e.chapter as usize)
            .copied()
            .unwrap_or_default();
        let w = 0.1 + 0.5 * e.intensity as f32 / 255.0;
        let mut parts: Vec<NodeId> = Vec::new();
        for r in &ep.with {
            parts.push(cast_node(sim, who, r));
        }
        let current = e.chapter as usize == last;
        parts.push(setting_node(
            sim,
            who,
            home,
            e.chapter,
            &ep.setting,
            current,
        ));
        for cue in &ep.cues {
            parts.push(name_node(sim, cue));
        }
        parts.push(minds_mut(sim).lex.concept(&ep.what));
        if let Some(f) = ep.feel {
            parts.push(minds(sim).feelings[f.emotion as usize]);
        }
        parts.retain(|n| !n.is_none());
        let rec = if ep.recurring > 0 { 2.0 } else { 1.0 };
        let mind = minds_mut(sim).people.get_mut(&who).expect("mind");
        for (i, &p) in parts.iter().enumerate() {
            mind.graph
                .link(Ref::node(ch), Ref::node(p), (w * 0.6).min(0.9));
            for &q in &parts[i + 1..] {
                mind.graph
                    .link(Ref::node(p), Ref::node(q), (w * 0.4 * rec).min(0.9));
            }
        }
        let features: Vec<(NodeId, f32)> = ep
            .likes
            .iter()
            .map(|(f, v)| (name_node(sim, f), *v))
            .collect();
        let mind = minds_mut(sim).people.get_mut(&who).expect("mind");
        for (f, v) in features {
            mind.attitudes
                .learn(f, v.clamp(-1.0, 1.0), 0.6 * e.intensity as f32 / 255.0);
        }
        if ep.loss
            && let Some(r) = ep.with.first()
        {
            let lost = cast_node(sim, who, r);
            let feelings = minds(sim).feelings;
            let mind = minds_mut(sim).people.get_mut(&who).expect("mind");
            mind.health
                .bereave(lost, e.intensity as f32 / 255.0, minutes(e.at), nowm);
            if let Some(f) = ep.feel {
                mind.graph.link(
                    Ref::node(lost),
                    Ref::node(feelings[f.emotion as usize]),
                    0.4,
                );
            }
        }
    }

    let key = minds(sim).people[&who].key;
    for (def, ent, item) in &c.cultural {
        if !culture::knows(c.seed, key, born, now, def, item) {
            continue;
        }
        let node = crate::state::cultural_node(sim, def, *ent, item);
        let year_t = calendar::parse(&format!("{:04}-06-01", item.year)).unwrap_or(born);
        let ch = band_of(age_at(born, year_t.max(born)));
        let ch_node = chapter_nodes
            .get(ch as usize)
            .or(chapter_nodes.last())
            .copied()
            .unwrap_or_default();
        let feature_nodes: Vec<NodeId> = item.features.iter().map(|f| name_node(sim, f)).collect();
        let m = minds_mut(sim);
        let feelings = m.feelings;
        let mind = m.people.get_mut(&who).expect("mind");
        let first = minutes(year_t.max(born));
        let mut t = Trace::new(
            node,
            Source {
                kind: SourceKind::Generated,
                from: NodeId::NONE,
            },
            first,
        )
        .feeling(
            Some(if item.valence >= 0.0 {
                Emotion::Joy
            } else {
                Emotion::Disgust
            }),
            item.valence,
            item.valence.abs() * 0.6,
        );
        let years = ((nowm - first) as f32 / (1440.0 * 365.0)).max(0.0);
        t.n = (3.0 + 4.0 * years.min(10.0)) as u16;
        t.last = (first + (years.min(3.0) * 1440.0 * 365.0) as Minutes).min(nowm);
        t.flags = flags::GENERATED;
        t.chapter = NO_CHAPTER;
        mind.add(&mut m.lex, &feelings, t);
        if !ch_node.is_none() {
            mind.graph.link(Ref::node(ch_node), Ref::node(node), 0.3);
        }
        mind.attitudes.learn(node, item.valence, 0.6);
        for f in feature_nodes {
            mind.attitudes.learn(f, item.valence, 0.2);
        }
    }
}

// ----- the chapter transition --------------------------------------------------------------------------

fn chapter(sim: &Sim, scope: Ent) -> Option<Chapter> {
    if !sim.is_alive(scope) {
        return None;
    }
    scope.view(&sim.world).try_cloned::<&Chapter>()
}

fn ledger(events: i64, weight: i64) -> Ledger {
    let mut l = Ledger::new();
    l.add("mind:chapter_events", 0, events);
    l.add("mind:chapter_weight", 0, weight);
    l
}

fn fine_traces(sim: &Sim, ch: &Chapter) -> Vec<(crate::memory::TraceId, Trace)> {
    minds(sim)
        .people
        .get(&ch.person)
        .map(|m| {
            m.traces()
                .filter(|(_, t)| t.has(flags::GENERATED) && t.chapter == ch.index)
                .map(|(id, t)| (id, *t))
                .collect()
        })
        .unwrap_or_default()
}

struct ChapterTransition;

struct RefineChapter {
    scope: Ent,
    ch: Chapter,
    events: Vec<EventSpec>,
    trauma: u8,
    home: Option<Ent>,
    current: bool,
}

impl Plan for RefineChapter {
    fn ledger(&self) -> Ledger {
        ledger(
            self.events.len() as i64,
            self.events.iter().map(|e| e.trace.intensity as i64).sum(),
        )
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let who = self.ch.person;
        self.scope.view(&sim.world).remove(ChapterSummary::id());
        let me = minds(sim).people[&who].me;
        let mut taken: Vec<Statement> = Vec::new();
        for ev in self.events {
            let pred = name_node(sim, &ev.statement_pred);
            let obj = ev
                .obj_role
                .as_deref()
                .map(|r| cast_node(sim, who, r))
                .unwrap_or_default();
            let place = setting_node(
                sim,
                who,
                self.home,
                self.ch.index,
                &ev.setting,
                self.current,
            );
            let mut st = Statement::new(me, pred, obj).at(ev.trace.first, place);
            // Two events may not share one statement: each is its own trace.
            while taken.contains(&st) || st.when == NO_TIME {
                st.when += 1;
            }
            taken.push(st);
            let content = minds_mut(sim).lex.statement(st);
            let mut extra: Vec<NodeId> = ev.others.iter().map(|r| cast_node(sim, who, r)).collect();
            extra.extend(ev.cues.iter().map(|c| name_node(sim, c)));
            extra.push(self.ch.node);
            let m = minds_mut(sim);
            let feelings = m.feelings;
            let mind = m.people.get_mut(&who).expect("mind of a chapter's person");
            let mut t = ev.trace;
            t.content = content;
            let id = mind.add(&mut m.lex, &feelings, t);
            let w = 0.15 + 0.4 * t.intensity_f();
            for x in extra {
                mind.graph.link(Ref::trace(id), Ref::node(x), w);
            }
        }
        let m = minds_mut(sim).people.get_mut(&who).expect("mind");
        m.coarse_trauma = (m.coarse_trauma - self.trauma as f32 / 255.0 * 0.5).max(0.0);
        m.refresh_trauma();
    }
}

struct CoarsenChapter {
    scope: Ent,
    ch: Chapter,
    traces: Vec<(crate::memory::TraceId, Trace)>,
}

impl Plan for CoarsenChapter {
    fn ledger(&self) -> Ledger {
        ledger(
            self.traces.len() as i64,
            self.traces.iter().map(|(_, t)| t.intensity as i64).sum(),
        )
    }

    fn commit(self: Box<Self>, sim: &mut Sim) {
        let trauma: u32 = self
            .traces
            .iter()
            .filter(|(_, t)| t.has(flags::TRAUMA))
            .map(|(_, t)| t.intensity as u32 / 2)
            .sum();
        let m = minds_mut(sim);
        let mind = m
            .people
            .get_mut(&self.ch.person)
            .expect("mind of a chapter's person");
        for (id, _) in &self.traces {
            mind.remove(&mut m.lex, *id);
        }
        mind.coarse_trauma += trauma.min(255) as f32 / 255.0 * 0.5;
        mind.refresh_trauma();
        self.scope.view(&sim.world).set(ChapterSummary {
            events: self.traces.len() as u32,
            weight: self.traces.iter().map(|(_, t)| t.intensity as u32).sum(),
            trauma: trauma.min(255) as u8,
        });
    }
}

/// Shares `total` among `n` slots in proportion to `shares`, each at least 1 and at most 255, exactly.
fn apportion(shares: &[u8], total: u32) -> Option<Vec<u8>> {
    let n = shares.len() as u32;
    if n == 0 {
        return (total == 0).then(Vec::new);
    }
    if total < n || total > 255 * n {
        return None;
    }
    let sum: u32 = shares.iter().map(|&s| s.max(1) as u32).sum();
    let mut out: Vec<u32> = shares
        .iter()
        .map(|&s| ((s.max(1) as u64 * total as u64) / sum as u64).clamp(1, 255) as u32)
        .collect();
    let mut have: u32 = out.iter().sum();
    let mut i = 0;
    while have != total {
        let k = i % out.len();
        if have < total && out[k] < 255 {
            out[k] += 1;
            have += 1;
        } else if have > total && out[k] > 1 {
            out[k] -= 1;
            have -= 1;
        }
        i += 1;
    }
    Some(out.into_iter().map(|v| v as u8).collect())
}

impl Transition for ChapterTransition {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        match scope.view(&sim.world).try_cloned::<&ChapterSummary>() {
            Some(s) => ledger(s.events as i64, s.weight as i64),
            None => Ledger::new(),
        }
    }

    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let Some(ch) = chapter(sim, scope) else {
            return Ledger::new();
        };
        let t = fine_traces(sim, &ch);
        ledger(
            t.len() as i64,
            t.iter().map(|(_, t)| t.intensity as i64).sum(),
        )
    }

    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        sim.is_alive(scope) && !scope.view(&sim.world).has(ChapterSummary::id())
    }

    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let ch = chapter(sim, scope).ok_or("not a chapter")?;
        let summary = scope
            .view(&sim.world)
            .try_cloned::<&ChapterSummary>()
            .ok_or("no summary")?;
        let (plan, until) = plan_of(sim, ch.person).ok_or("no mind or no past")?;
        let catalog = crate::state::catalog(sim).clone();
        let key = minds(sim).people[&ch.person].key;
        let planned: Vec<&Planned> = plan.in_chapter(ch.index).collect();
        let lex = &minds(sim).lex;
        if let Some(p) = planned.iter().find(|p| {
            lex.find_concept(&catalog.episodes[p.template].1.what)
                .is_some_and(|c| lex.is_sexual(c))
        }) {
            return Err(format!(
                "episode {} is sexual; generated pasts hold nothing sexual",
                catalog.episodes[p.template].0
            ));
        }
        if planned.len() < summary.events as usize {
            return Err(format!(
                "chapter holds {} events but its plan has {}",
                summary.events,
                planned.len()
            ));
        }
        let mut events: Vec<EventSpec> = planned
            .iter()
            .take(summary.events as usize)
            .map(|p| event_spec(&catalog, p, until, key))
            .collect();
        let shares: Vec<u8> = events.iter().map(|e| e.trace.intensity).collect();
        let weights = apportion(&shares, summary.weight).ok_or_else(|| {
            format!(
                "weight {} cannot be shared by {} events",
                summary.weight,
                events.len()
            )
        })?;
        for (e, w) in events.iter_mut().zip(weights) {
            e.trace.intensity = w;
        }
        let last = minds(sim).people[&ch.person]
            .chapters
            .len()
            .saturating_sub(1);
        Ok(Box::new(RefineChapter {
            scope,
            ch,
            events,
            trauma: summary.trauma,
            home: who_home(sim, ch.person),
            current: ch.index as usize == last,
        }))
    }

    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let ch = chapter(sim, scope).ok_or("not a chapter")?;
        Ok(Box::new(CoarsenChapter {
            scope,
            ch,
            traces: fine_traces(sim, &ch),
        }))
    }
}

/// Refines a coarse chapter of `who` that the spread reaches strongly enough. Returns whether one was.
pub fn refine_cued(sim: &mut Sim, who: Ent, spread: &HashMap<Ref, f32>) -> bool {
    let Some(m) = minds(sim).people.get(&who) else {
        return false;
    };
    let mut best: Option<(f32, Ent)> = None;
    for &ch in &m.chapters {
        if !sim.is_alive(ch) || !ch.view(&sim.world).has(ChapterSummary::id()) {
            continue;
        }
        let Some(c) = ch.view(&sim.world).try_cloned::<&Chapter>() else {
            continue;
        };
        let a = spread.get(&Ref::node(c.node)).copied().unwrap_or(0.0);
        if a >= CHAPTER_CUE && best.is_none_or(|(b, _)| a > b) {
            best = Some((a, ch));
        }
    }
    let Some((_, ch)) = best else {
        return false;
    };
    match sim.refine(TRANSITION, ch) {
        Ok(()) => true,
        Err(e) => {
            sim.emit(Problem {
                what: format!("refining chapter #{}: {e}", ch.0),
            });
            false
        }
    }
}

/// Activation reaching a chapter's node at which its events come back in detail.
pub const CHAPTER_CUE: f32 = 0.04;
/// A fine chapter none of whose events has been this active is coarsened again.
const CHAPTER_IDLE: f64 = -6.0;

/// Coarsens chapters whose events have gone unused, keeping the current one. Under memory pressure the
/// least active fine chapter goes too.
pub fn coarsen_idle(sim: &mut Sim, who: Ent) {
    let now = now_min(sim);
    let Some(m) = minds(sim).people.get(&who) else {
        return;
    };
    let last = m.chapters.len().saturating_sub(1);
    let pressure = m.trace_count() > crate::memory::MAX_TRACES * 4 / 5;
    let mut fine: Vec<(f64, Ent)> = Vec::new();
    for (i, &ch) in m.chapters.iter().enumerate() {
        if i == last || !sim.is_alive(ch) || ch.view(&sim.world).has(ChapterSummary::id()) {
            continue;
        }
        let Some(c) = ch.view(&sim.world).try_cloned::<&Chapter>() else {
            continue;
        };
        let best = fine_traces(sim, &c)
            .iter()
            .map(|(_, t)| t.base_level(now))
            .fold(f64::NEG_INFINITY, f64::max);
        fine.push((best, ch));
    }
    fine.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (i, (best, ch)) in fine.into_iter().enumerate() {
        if (best < CHAPTER_IDLE || (pressure && i == 0))
            && let Err(e) = sim.coarsen(TRANSITION, ch)
        {
            sim.emit(Problem {
                what: format!("coarsening chapter #{}: {e}", ch.0),
            });
        }
    }
}

/// Removes a person's chapters (they are leaving as an individual; their past is regenerated if they
/// come back).
pub fn drop_chapters(sim: &mut Sim, chapters: &[Ent]) {
    for &ch in chapters {
        sim.delete(ch);
    }
}

// ----- the past in words ---------------------------------------------------------------------------------

/// A person's generated past as they would recount it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Recounted {
    /// Their life as a story, in paragraphs, from their earliest memories to where they live now.
    pub story: Vec<Rich>,
    /// The people of the world they share a past with, each with what they are to them where known.
    pub people: Vec<Rich>,
}

/// Who a role is in `who`'s past: the world entity a shared past names, or the name invented for it.
fn cast_of(sim: &Sim, who: Ent, role: &str) -> Option<Rich> {
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let &(_, n) = mind
        .cast
        .0
        .iter()
        .find(|(r, _)| m.lex.concept_name(*r) == Some(role))?;
    if let Some(e) = m.lex.ent_of(n).filter(|e| sim.is_alive(*e)) {
        return Some(Rich::ent(e, life::display_name(sim, e)));
    }
    match m.lex.get(n) {
        crate::lexicon::NodeData::Abstract { label, .. } => Some(Rich::text(label.to_string())),
        _ => None,
    }
}

/// What someone in a role is to the person, as the episodes put it ("your mum"), if they say.
fn role_word(c: &Catalog, role: &str) -> Option<String> {
    c.episodes
        .iter()
        .flat_map(|(_, ep)| &ep.told)
        .find_map(|p| match p {
            ToldPart::Role { role: r, what, .. } if r == role => {
                let w = what.trim_end_matches(',').to_lowercase();
                w.starts_with("your ").then_some(w)
            }
            _ => None,
        })
}

fn told(sim: &Sim, who: Ent, parts: &[ToldPart]) -> Rich {
    Rich::seq(parts.iter().map(|p| match p {
        ToldPart::Words(w) => Rich::text(w.clone()),
        ToldPart::Role { role, what, name } => match cast_of(sim, who, role).filter(|_| *name) {
            Some(n) => Rich::seq([Rich::text(format!("{what} ")), n]),
            None => Rich::text(what.clone()),
        },
    }))
}

/// `r` without the full stop it ends with.
fn unstopped(r: Rich) -> Rich {
    fn go(r: &mut Rich) -> bool {
        match r {
            Rich::Text(s) => {
                let t = s.trim_end();
                if t.is_empty() {
                    return false;
                }
                *s = t.trim_end_matches('.').to_string();
                true
            }
            Rich::Seq(v) => v.iter_mut().rev().any(go),
            Rich::Span(s) if s.ent.is_some() => true,
            Rich::Span(s) => {
                s.of.iter_mut().rev().any(go) || {
                    let t = s.text.trim_end().trim_end_matches('.').to_string();
                    let found = !s.text.is_empty();
                    s.text = t;
                    found
                }
            }
        }
    }
    let mut r = r;
    go(&mut r);
    r
}

/// A number of years as one says it: "five", "twenty-three".
fn number_words(n: u32) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    match n {
        n if n < 20 => ONES[n as usize].into(),
        n if n < 100 && n % 10 == 0 => TENS[(n / 10) as usize].into(),
        n if n < 100 => format!("{}-{}", TENS[(n / 10) as usize], ONES[(n % 10) as usize]),
        n => n.to_string(),
    }
}

/// When something happened, said after what came before it: "When you were six,", "A year later,", "That
/// same year,"; a recurring experience from when it began ("From the age of five,"). `prev` is the way the
/// last one was said, which the next one does not repeat; returns the words and the way they were said.
fn when_words(
    key: u64,
    i: usize,
    age: u32,
    before: Option<u32>,
    recurring: bool,
    prev: Option<(u8, usize)>,
) -> (String, (u8, usize)) {
    let n = number_words(age);
    let (kind, options): (u8, Vec<String>) = if recurring {
        (
            0,
            vec![
                format!("From the age of {n},"),
                format!("From when you were {n},"),
                format!("Starting when you were {n},"),
            ],
        )
    } else if age < 4 && before.is_none() {
        (1, vec!["When you were very small,".into()])
    } else {
        match before {
            Some(b) if b == age => (2, vec!["That same year,".into(), "The same year,".into()]),
            Some(b) if b + 1 == age => (
                3,
                vec![
                    "A year later,".into(),
                    "The next year,".into(),
                    "The year after,".into(),
                ],
            ),
            _ => (
                4,
                vec![
                    format!("When you were {n},"),
                    format!("At {n},"),
                    format!("The year you turned {n},"),
                ],
            ),
        }
    };
    let mut at = *prose::pick(&[key, i as u64, age as u64], &[0usize, 1, 2]) % options.len();
    if prev == Some((kind, at)) && options.len() > 1 {
        at = (at + 1) % options.len();
    }
    (options[at].clone(), (kind, at))
}

/// How a hard event stays with someone, in a sentence.
fn still_hurts(key: u64, i: usize) -> Rich {
    let s = prose::pick(
        &[key, i as u64, 0x7A],
        &[
            "It still haunts you.",
            "You've never quite got over it.",
            "It left its mark on you.",
        ],
    );
    Span::new().text(*s).tone(Tone::Bad).into()
}

/// A paragraph ends after this many sentences, or after a few once its years span a while.
const PARAGRAPH_MAX: usize = 5;
const PARAGRAPH_YEARS: u32 = 4;

/// `who`'s generated past as they would recount it, as a story told in order; none if they have no mind
/// or no past. Episodes whose data does not say how they are told are left out.
pub fn recount(sim: &Sim, who: Ent) -> Option<Recounted> {
    let (plan, _until) = plan_of(sim, who)?;
    let born = person_born(sim, who)?;
    let m = minds(sim);
    let key = m.people.get(&who)?.key;
    let c = crate::state::catalog(sim);
    let home = who_home(sim, who);
    let last = plan.chapters.len().saturating_sub(1);
    let years = |t: Time| age_at(born, t).max(0.0) as u32;
    let mut story: Vec<Rich> = Vec::new();
    let mut para: Vec<Rich> = Vec::new();
    let mut para_from = 0u32;
    let mut before: Option<u32> = None;
    let mut said: Option<(u8, usize)> = None;
    for (i, e) in plan.events.iter().enumerate() {
        let ep = &c.episodes[e.template].1;
        if ep.told.is_empty() {
            continue;
        }
        let age = years(e.at);
        if !para.is_empty()
            && (para.len() >= PARAGRAPH_MAX
                || (para.len() >= 3 && age >= para_from + PARAGRAPH_YEARS))
        {
            story.push(prose::paragraph(std::mem::take(&mut para)));
        }
        if para.is_empty() {
            para_from = age;
        }
        let recurring = ep.recurring > 0 && ep.told_from && years(e.until) > age;
        let mut words = prose::uncap(told(sim, who, &ep.told));
        let valence = ep.feel.map_or(0.0, |f| {
            if f.valence == 0.0 {
                f.emotion.valence()
            } else {
                f.valence
            }
        });
        let salient = e.intensity as f32 >= crate::perceive::SALIENT_INTENSITY * 255.0;
        let chapter = e.chapter as usize;
        let place = setting_place(sim, key, home, e.chapter, &ep.setting, chapter == last)
            .filter(|p| Some(*p) != home);
        if let Some(p) = place {
            words = Rich::seq([
                unstopped(words),
                Rich::text(", at "),
                Rich::ent(p, life::display_name(sim, p)),
            ]);
        }
        if salient && valence > 0.0 {
            words = Span::new().of(words).tone(Tone::Good).into();
        } else if salient && valence < 0.0 {
            words = Span::new().of(words).tone(Tone::Warn).into();
        }
        let (when, way) = when_words(key, i, age, before, recurring, said);
        said = Some(way);
        para.push(prose::sentence([Rich::text(format!("{when} ")), words]));
        if e.trauma {
            para.push(still_hurts(key, i));
        }
        before = Some(age);
    }
    if let Some(h) = home.map(|h| space::unit_of(sim, h)) {
        para.push(prose::sentence([
            Rich::text("these days you live at "),
            Rich::ent(h, life::display_name(sim, h)),
        ]));
    }
    if !para.is_empty() {
        story.push(prose::paragraph(para));
    }
    let mind = m.people.get(&who)?;
    let mut people = Vec::new();
    let mut seen = Vec::new();
    for &(role, n) in &mind.cast.0 {
        let Some(e) = m
            .lex
            .ent_of(n)
            .filter(|e| sim.is_alive(*e) && *e != who && !seen.contains(e))
        else {
            continue;
        };
        seen.push(e);
        let word = m.lex.concept_name(role).and_then(|r| role_word(c, r));
        let name = Rich::ent(e, life::display_name(sim, e));
        people.push(match word {
            Some(w) => Rich::seq([
                name,
                Span::new().text(format!(" ({w})")).tone(Tone::Dim).into(),
            ]),
            None => name,
        });
    }
    for &n in &mind.shared_with {
        if let Some(e) = m
            .lex
            .ent_of(n)
            .filter(|e| sim.is_alive(*e) && *e != who && !seen.contains(e))
        {
            seen.push(e);
            people.push(Rich::ent(e, life::display_name(sim, e)));
        }
    }
    Some(Recounted { story, people })
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Chapter>("mind:Chapter")?;
    sim.component::<ChapterSummary>("mind:ChapterSummary")?;
    sim.component::<PastUntil>("mind:PastUntil")?;
    sim.insert_res(PastProviders::default());
    sim.transition(TRANSITION, ChapterTransition)?;
    Ok(())
}
