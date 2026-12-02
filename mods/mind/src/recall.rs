//! Recall: deliberate (searching memory for something) and involuntary (a smell, a place, a face that
//! brings something back unbidden).
//!
//! Both run the same activation dynamics over the person's context and whatever cues are given; they
//! differ in threshold and in who chooses. Recalling a trace is a presentation of it (it gets easier to
//! recall again) and brings back some of its feeling. Calm recall of a traumatic memory processes it a
//! little; recall in fear sensitizes it. Negative memories coming back again and again are rumination,
//! which feeds depression. Cues that reach someone being grieved bring a wave of grief.

use crate::activation::{
    self, Activation, Cue, INTRUSION_THRESHOLD, RECALL_THRESHOLD, noise, sources, spread,
};
use crate::affect::{Emotion, Feel};
use crate::lexicon::{Minutes, NodeId};
use crate::memory::{Ref, Source, TraceId, flags};
use crate::state::{feel_in, find_node, minds, minds_mut, now_min, sync};
use serde::Serialize;
use std::collections::HashMap;
use worldsim_base::{WorldRng, agency, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// A trace came to mind. Observable.
#[derive(Serialize, Clone, Debug)]
pub struct Recalled {
    pub who: Ent,
    pub trace: TraceId,
    pub content: NodeId,
    /// It came unbidden rather than being searched for.
    pub involuntary: bool,
    pub at: Time,
}

/// A remembered trace as other mods see it.
#[derive(Clone, Debug, PartialEq)]
pub struct Recollection {
    pub trace: TraceId,
    pub content: NodeId,
    pub activation: f64,
    pub source: Source,
    pub confidence: f32,
    pub valence: f32,
    pub intensity: f32,
    pub emotion: Option<Emotion>,
}

/// Minimum time between unbidden memories for one person.
const INTRUSION_GAP_MIN: Minutes = 20;

/// What is present and active for a person now, as cues: where they are, who is with them, what is
/// around and in hand, what they are doing it with, and what they feel.
pub fn context(sim: &Sim, who: Ent) -> Vec<Cue> {
    let mut out = Vec::new();
    let Some(mind) = minds(sim).people.get(&who) else {
        return out;
    };
    let now = now_min(sim);
    if let Some(here) = space::place_of(sim, who) {
        if let Some(n) = find_node(sim, here) {
            out.push(Cue::new(n, 0.6));
        }
        let mut objects = 0;
        for e in space::contents(sim, here) {
            if e == who {
                continue;
            }
            if life::is_person(sim, e) {
                if let Some(n) = find_node(sim, e) {
                    let known = mind
                        .attitudes
                        .get(n)
                        .map(|a| a.familiarity())
                        .unwrap_or(0.0);
                    out.push(Cue::new(n, 0.7 + 2.0 * known));
                }
            } else if objects < 8
                && let Some(n) = find_node(sim, e)
            {
                objects += 1;
                out.push(Cue::new(n, 0.2));
            }
        }
    }
    for e in space::contents(sim, who) {
        if let Some(n) = find_node(sim, e) {
            out.push(Cue::new(n, 0.35));
        }
    }
    if let Some(d) = agency::doing(sim, who) {
        for e in d.request.involved() {
            if let Some(n) = find_node(sim, e) {
                out.push(Cue::new(n, 0.6));
            }
        }
    }
    for e in Emotion::ALL {
        let v = mind.affect.emotion(e, now);
        if v > 0.1 {
            out.push(Cue::new(minds(sim).feelings[e as usize], v));
        }
    }
    out
}

fn recollection(sim: &Sim, who: Ent, a: &Activation) -> Option<Recollection> {
    let t = minds(sim).people.get(&who)?.trace(a.trace)?;
    Some(Recollection {
        trace: a.trace,
        content: t.content,
        activation: a.activation,
        source: t.source,
        confidence: t.confidence_f(),
        valence: t.valence_f(),
        intensity: t.intensity_f(),
        emotion: t.emotion(),
    })
}

fn spread_for(sim: &Sim, who: Ent, cues: &[Cue], with_context: bool) -> HashMap<Ref, f32> {
    let m = minds(sim);
    let Some(mind) = m.people.get(&who) else {
        return HashMap::new();
    };
    let mut all: Vec<Cue> = cues.to_vec();
    if with_context {
        all.extend(context(sim, who));
    }
    spread(&mind.graph, &m.shared, &sources(&all, &[]))
}

/// What would come to mind for `who` from `cues` (and their context if `with_context`), most active
/// first, without noise and without changing anything. For interpretation and wording, which need to
/// know what a remark would evoke.
pub fn probe(
    sim: &Sim,
    who: Ent,
    cues: &[Cue],
    with_context: bool,
    limit: usize,
) -> Vec<Recollection> {
    let s = spread_for(sim, who, cues, with_context);
    let Some(mind) = minds(sim).people.get(&who) else {
        return Vec::new();
    };
    activation::rank(mind, now_min(sim), &s, RECALL_THRESHOLD)
        .iter()
        .take(limit)
        .filter_map(|a| recollection(sim, who, a))
        .collect()
}

/// How strongly activation from `cues` reaches `node` for `who`: 0 when it does not at all. Cues share
/// one attention budget, so the same cue reaches less among many.
pub fn activation_of(sim: &Sim, who: Ent, node: NodeId, cues: &[Cue], with_context: bool) -> f32 {
    spread_for(sim, who, cues, with_context)
        .get(&Ref::node(node))
        .copied()
        .unwrap_or(0.0)
}

/// Lexicon nodes most activated for `who` by `cues`, strongest first: what a cue makes someone think of.
pub fn associations(sim: &Sim, who: Ent, cues: &[Cue], limit: usize) -> Vec<(NodeId, f32)> {
    let s = spread_for(sim, who, cues, false);
    let skip: Vec<NodeId> = cues.iter().map(|c| c.node).collect();
    let mut out: Vec<(NodeId, f32)> = s
        .into_iter()
        .filter_map(|(r, a)| r.as_node().map(|n| (n, a)))
        .filter(|(n, _)| !skip.contains(n))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(limit);
    out
}

/// Searches memory: the traces `who` retrieves from `cues` and their context, with noise, most active
/// first. Retrieval rehearses what is found and brings back some of its feeling. Chapters of a
/// generated past that the cues reach are refined first, so a past is detailed where it is searched.
pub fn recall(sim: &mut Sim, who: Ent, cues: &[Cue], limit: usize) -> Vec<Recollection> {
    if !minds(sim).people.contains_key(&who) {
        return Vec::new();
    }
    let mut s = spread_for(sim, who, cues, true);
    if crate::past::refine_cued(sim, who, &s) {
        s = spread_for(sim, who, cues, true);
    }
    let now = now_min(sim);
    let mut found: Vec<Activation> = {
        let mind = &minds(sim).people[&who];
        activation::rank(mind, now, &s, RECALL_THRESHOLD - 1.5)
    };
    for a in &mut found {
        let u = sim.single_mut::<WorldRng>().0.unit();
        a.activation += noise(u);
    }
    found.retain(|a| a.activation >= RECALL_THRESHOLD);
    found.sort_by(|a, b| b.activation.total_cmp(&a.activation));
    found.truncate(limit);
    let out: Vec<Recollection> = found
        .iter()
        .filter_map(|a| recollection(sim, who, a))
        .collect();
    for (i, a) in found.iter().enumerate() {
        reexperience(sim, who, a.trace, if i == 0 { 0.4 } else { 0.15 }, false);
    }
    grief_waves(sim, who, &s);
    sync(sim, who);
    out
}

/// Brings back some of a trace's feeling and counts the recall as a presentation. Recall reconsolidates: the
/// trace's links to what it is about are strengthened again, so what keeps coming back keeps its cues.
pub(crate) fn reexperience(sim: &mut Sim, who: Ent, id: TraceId, scale: f32, involuntary: bool) {
    let now = now_min(sim);
    let at = sim.now();
    let ms = minds_mut(sim);
    let feelings = ms.feelings;
    let Some(m) = ms.people.get_mut(&who) else {
        return;
    };
    let Some(t) = m.trace(id).copied() else {
        return;
    };
    m.rehearse(id, now);
    m.relink(&ms.lex, &feelings, id, scale);
    let fear_now = m.affect.emotion(Emotion::Fear, now);
    if let Some(e) = t.emotion() {
        let mut i = t.intensity_f() * scale;
        if t.has(flags::TRAUMA) {
            i = (t.intensity_f() * (0.5 + scale)).min(1.0);
            let tr = m.trace_mut(id).expect("present");
            if fear_now < 0.3 && !involuntary {
                tr.intensity = (tr.intensity as f32 * 0.97) as u8;
            } else {
                tr.intensity = tr.intensity.saturating_add(3);
            }
        }
        feel_in(m, Feel::new(e, i), now);
        if t.valence < 0 {
            let amount = 0.04 * t.intensity_f() * if involuntary { 1.5 } else { 1.0 };
            m.health.ruminate(now, amount);
            m.day.ruminations += 1;
        } else if t.valence > 20 {
            feel_in(
                m,
                Feel::new(Emotion::Joy, 0.25 * t.intensity_f() * scale),
                now,
            );
        }
    }
    if t.has(flags::TRAUMA) {
        m.refresh_trauma();
    }
    let content = t.content;
    sim.emit(Recalled {
        who,
        trace: id,
        content,
        involuntary,
        at,
    });
}

/// Grief surges when activation reaches someone being grieved.
fn grief_waves(sim: &mut Sim, who: Ent, s: &HashMap<Ref, f32>) {
    let now = now_min(sim);
    let Some(m) = minds_mut(sim).people.get_mut(&who) else {
        return;
    };
    let waves: Vec<f32> = m
        .health
        .grief
        .iter()
        .filter_map(|g| {
            let a = s.get(&Ref::node(g.who)).copied().unwrap_or(0.0);
            (a > 0.03).then(|| {
                g.level.value(now, crate::health::GRIEF_HALF_LIFE_MIN, 0.0) * (a * 4.0).min(1.0)
            })
        })
        .collect();
    for w in waves {
        feel_in(m, Feel::new(Emotion::Sadness, w), now);
    }
}

/// An unbidden memory, if the context and `cues` bring one above the intrusion threshold. Returns the
/// trace that came to mind.
pub fn resurface(sim: &mut Sim, who: Ent, cues: &[Cue]) -> Option<TraceId> {
    let now = now_min(sim);
    {
        let m = minds(sim).people.get(&who)?;
        if now - m.last_intrusion < INTRUSION_GAP_MIN {
            return None;
        }
    }
    if minds(sim)
        .people
        .get(&who)
        .is_some_and(|m| m.sleep.since.is_some())
    {
        return None;
    }
    let mut s = spread_for(sim, who, cues, true);
    if crate::past::refine_cued(sim, who, &s) {
        s = spread_for(sim, who, cues, true);
    }
    grief_waves(sim, who, &s);
    let candidates: Vec<Activation> = {
        let mind = &minds(sim).people[&who];
        let mut c = activation::rank(mind, now, &s, INTRUSION_THRESHOLD - 1.0);
        // Something that just happened is being lived, not remembered.
        c.retain(|a| mind.trace(a.trace).is_some_and(|t| now - t.first > 60));
        c
    };
    let mut best: Option<(f64, TraceId)> = None;
    for a in candidates {
        let u = sim.single_mut::<WorldRng>().0.unit();
        let v = a.activation + noise(u);
        if v >= INTRUSION_THRESHOLD && best.is_none_or(|(b, _)| v > b) {
            best = Some((v, a.trace));
        }
    }
    let (_, id) = best?;
    minds_mut(sim).people.get_mut(&who)?.last_intrusion = now;
    reexperience(sim, who, id, 0.5, true);
    sync(sim, who);
    Some(id)
}

/// Unbidden memories come several times a day for anyone, and much more often with trauma, grief,
/// rumination and anxiety. Schedules the next chance for one.
pub fn schedule_intrusion(sim: &mut Sim, who: Ent) {
    let now = now_min(sim);
    let Some(m) = minds(sim).people.get(&who) else {
        return;
    };
    let per_day = 3.0
        + 8.0 * m.health.trauma
        + 5.0 * m.health.grief_level(now)
        + 4.0 * m.health.rumination(now)
        + 3.0 * m.health.anxiety(&m.personality, now);
    let old = m.intrusion;
    let u = sim.single_mut::<WorldRng>().0.unit().max(1e-9);
    let days = -u.ln() / per_day as f64;
    sim.cancel(old);
    let kind = crate::state::kinds(sim).intrusion;
    let id = sim.schedule_in(Duration::from_secs_f64(days * 86_400.0), kind, who, 0);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.intrusion = id;
    }
}

pub(crate) fn on_intrusion(sim: &mut Sim, who: Ent, id: worldsim_engine::EventId) {
    if minds(sim)
        .people
        .get(&who)
        .is_none_or(|m| m.intrusion != id)
    {
        return;
    }
    resurface(sim, who, &[]);
    schedule_intrusion(sim, who);
}
