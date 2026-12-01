//! Perception into memory: whatever happens in the world becomes traces for those present.
//!
//! Any completed action, from any mod, is a statement in the reality frame ("Maria ate a sandwich in
//! the kitchen") that the actor, anyone it was done to and everyone else in the place may encode. Speech
//! acts are the same, from [`Uttered`]; arrivals from [`Moved`]. How each person feels about it comes from
//! data (`mind:Reaction` for the action or speech act, by role), scaled by their personality; tasting
//! something comes from their innate taste for its features. What an utterance means to a listener
//! (whether a "lmao" was mockery) is interpretation: when an area registered with
//! [`crate::add_speech_reader`] reads it, listeners and witnesses remember it here without the act's
//! face-value feeling, and that area adds its readings with their feelings through [`crate::add_trace`].
//!
//! Nobody under 18 encodes anything sexual: a sexual action or speech act creates no trace in a minor
//! present, and [`crate::state::may_hold`] refuses any such trace however it is offered.

use crate::activation::Cue;
use crate::affect::{Emotion, Feel};
use crate::data::Reaction;
use crate::lexicon::{NodeId, Statement};
use crate::likes::Features;
use crate::memory::{MAX_TRACES, Ref, Source, SourceKind, Trace, TraceId, flags};
use crate::recall::resurface;
use crate::state::{feel_in, may_hold, minds, minds_mut, node_of, now_min, statement, sync};
use worldsim_base::agency::{self, ActionCompleted, ActionStarted};
use worldsim_base::builtin::{Moved, Uttered};
use worldsim_base::{WorldRng, life, space};
use worldsim_engine::{Ent, Sim};

/// A trace to store, and how it was experienced.
#[derive(Clone, Debug)]
pub struct Encoding {
    pub content: NodeId,
    pub source: Source,
    /// How it felt, before personality scales it.
    pub feel: Option<Feel>,
    /// 0–1: how much attention it got. Below 1 it may not be encoded at all.
    pub attention: f32,
    /// 0–1.
    pub confidence: f32,
    pub flags: u8,
    /// Further things it is bound up with, linked to the trace (what a remark was about, a smell).
    pub extra: Vec<NodeId>,
    /// Things whose liking the feeling conditions (who said it, what was eaten).
    pub about: Vec<NodeId>,
}

impl Encoding {
    pub fn new(content: NodeId, source: Source) -> Self {
        Encoding {
            content,
            source,
            feel: None,
            attention: 1.0,
            confidence: 1.0,
            flags: 0,
            extra: Vec::new(),
            about: Vec::new(),
        }
    }
}

/// Intensity at which a lived experience is significant enough to keep through coarsening.
pub const SALIENT_INTENSITY: f32 = 0.55;

/// Stores an experience in `who`'s memory. Returns the trace, or `None` if it was not encoded (no mind,
/// not attended to, or not something this person may hold).
pub fn encode(sim: &mut Sim, who: Ent, enc: Encoding) -> Option<TraceId> {
    if !minds(sim).people.contains_key(&who) || may_hold(sim, who, enc.content).is_err() {
        return None;
    }
    if enc.attention < 1.0 && sim.res_mut::<WorldRng>().0.unit() as f32 > enc.attention {
        return None;
    }
    let now = now_min(sim);
    let m = minds_mut(sim);
    let feelings = m.feelings;
    let mind = m.people.get_mut(&who)?;
    let felt = enc.feel.map(|f| feel_in(mind, f, now)).unwrap_or(0.0);
    let mut t = Trace::new(enc.content, enc.source, now).feeling(
        enc.feel.map(|f| f.emotion),
        enc.feel
            .map(|f| {
                let sign = if f.valence == 0.0 {
                    f.emotion.valence()
                } else {
                    f.valence.signum()
                };
                sign * felt
            })
            .unwrap_or(0.0),
        felt,
    );
    t.confidence = (enc.confidence.clamp(0.0, 1.0) * 255.0) as u8;
    t.flags = enc.flags;
    if felt >= SALIENT_INTENSITY {
        t.flags |= flags::SALIENT;
    }
    let id = mind.add(&mut m.lex, &feelings, t);
    let strength = 0.2 + 0.4 * felt;
    let parts: Vec<NodeId> = m
        .lex
        .statement_of(enc.content)
        .map(|s| s.parts().collect())
        .unwrap_or_default();
    for x in &enc.extra {
        mind.graph.link(Ref::trace(id), Ref::node(*x), strength);
        for p in &parts {
            mind.graph
                .link(Ref::node(*x), Ref::node(*p), strength * 0.5);
        }
    }
    for a in &enc.about {
        if *a == mind.me {
            continue;
        }
        mind.attitudes.expose(*a);
        if felt > 0.0 {
            mind.attitudes.learn(*a, t.valence_f(), 0.15 + 0.35 * felt);
        }
    }
    if !mind.residue.contains(&id) {
        mind.residue.push(id);
        if mind.residue.len() > 24 {
            mind.residue.remove(0);
        }
    }
    if mind.trace_count() > MAX_TRACES {
        mind.forget_to_capacity(&mut m.lex, now, MAX_TRACES);
    }
    if enc.flags & flags::TRAUMA != 0 {
        mind.refresh_trauma();
    }
    sync(sim, who);
    Some(id)
}

/// People in `place` with a mind, plus `also` wherever they are.
fn present(sim: &Sim, place: Option<Ent>, also: &[Ent]) -> Vec<Ent> {
    let mut out: Vec<Ent> = place
        .map(|p| {
            space::contents(sim, p)
                .into_iter()
                .filter(|e| life::is_person(sim, *e))
                .collect()
        })
        .unwrap_or_default();
    for a in also {
        if !out.contains(a) {
            out.push(*a);
        }
    }
    let m = minds(sim);
    out.retain(|e| m.people.contains_key(e));
    out
}

#[derive(Copy, Clone, PartialEq)]
enum Role {
    Actor,
    Target,
    Witness,
}

/// The innate taste of `who` for what `thing` is like, -1–1, if it has features they have tastes for.
pub fn taste(sim: &Sim, who: Ent, thing: Ent) -> Option<f32> {
    if !sim.is_alive(thing) {
        return None;
    }
    let features = thing.view(&sim.world).try_cloned::<&Features>()?;
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let child = life::age_years(sim, who).is_some_and(|a| a < 13);
    let vals: Vec<f32> = features
        .list
        .iter()
        .filter_map(|f| m.catalog.tastes.get(f))
        .map(|t| {
            crate::likes::innate(
                t,
                mind.key,
                m.catalog.seed,
                mind.personality.openness,
                child,
            )
        })
        .collect();
    (!vals.is_empty()).then(|| vals.iter().sum::<f32>() / vals.len() as f32)
}

fn feel_for(r: Option<&Reaction>, role: Role) -> Option<Feel> {
    let r = r?;
    match role {
        Role::Actor => r.actor,
        Role::Target => r.target,
        Role::Witness => r.witness,
    }
}

fn cue_nodes(sim: &mut Sim, r: Option<&Reaction>) -> Vec<NodeId> {
    r.map(|r| r.cues.clone())
        .unwrap_or_default()
        .iter()
        .map(|c| crate::state::name_node(sim, c))
        .collect()
}

/// What an action involved when it started.
#[derive(Clone, Debug)]
pub struct Seen {
    pub action: String,
    pub nodes: Vec<(Ent, NodeId)>,
    /// The actor's taste for what they act on, for actions that taste it.
    pub taste: Option<f32>,
    /// The kind of what they act on, which liking learns about too.
    pub kind: Option<NodeId>,
}

fn trivial(action: &str) -> bool {
    matches!(action, "base:go" | "base:speak" | "base:wait")
}

pub(crate) fn on_started(sim: &mut Sim, s: &ActionStarted) {
    let action = s.request.action.as_str();
    if trivial(action) || !minds(sim).loaded {
        return;
    }
    let catalog = minds(sim).catalog.clone();
    let reaction = catalog.reaction(action);
    if reaction.is_some_and(|r| r.ignore || r.sleep) {
        return;
    }
    let nodes: Vec<(Ent, NodeId)> = s
        .request
        .involved()
        .collect::<Vec<_>>()
        .into_iter()
        .map(|e| (e, node_of(sim, e)))
        .collect();
    let taste = reaction
        .filter(|r| r.taste)
        .and(s.request.targets.first())
        .and_then(|t| taste(sim, s.actor, *t));
    let kind = s
        .request
        .targets
        .first()
        .and_then(|t| crate::state::kind_of(sim, *t))
        .map(|k| node_of(sim, k));
    minds_mut(sim).seen.insert(
        s.actor,
        Seen {
            action: action.to_string(),
            nodes,
            taste,
            kind,
        },
    );
}

pub(crate) fn on_interrupted(sim: &mut Sim, actor: Ent) {
    minds_mut(sim).seen.remove(&actor);
}

pub(crate) fn on_completed(sim: &mut Sim, s: &ActionCompleted) {
    let action = s.request.action.as_str();
    let seen = minds_mut(sim)
        .seen
        .remove(&s.actor)
        .filter(|x| x.action == action);
    if trivial(action) {
        return;
    }
    let node = |sim: &mut Sim, e: Ent| match seen
        .as_ref()
        .and_then(|x| x.nodes.iter().find(|(y, _)| *y == e))
    {
        Some((_, n)) if !sim.is_alive(e) => *n,
        _ => node_of(sim, e),
    };
    let catalog = minds(sim).catalog.clone();
    let reaction = catalog.reaction(action);
    if reaction.is_some_and(|r| r.ignore || r.sleep) {
        return;
    }
    let observers = present(sim, s.place, &[s.actor]);
    if observers.is_empty() {
        return;
    }
    let sexual = agency::is_sexual(sim, s.actor, &s.request);
    let pred = minds_mut(sim).lex.concept(action);
    if sexual {
        minds_mut(sim).lex.mark_sexual(pred);
    }
    let subj = node_of(sim, s.actor);
    let target = s.request.targets.first().copied();
    let obj = target.map(|t| node(sim, t)).unwrap_or_default();
    let place = s.place.map(|p| node_of(sim, p)).unwrap_or_default();
    let mut extra: Vec<NodeId> = s
        .request
        .involved()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .map(|e| node(sim, e))
        .collect();
    extra.extend(cue_nodes(sim, reaction));
    let st = Statement::new(subj, pred, obj).at(now_min(sim), place);
    let Ok(content) = statement(sim, st) else {
        return;
    };
    for who in observers {
        if sexual && !life::is_adult(sim, who) {
            continue;
        }
        if who == s.actor && reaction.is_some_and(|r| r.witness_only) {
            continue;
        }
        let role = if who == s.actor {
            Role::Actor
        } else if s.request.targets.contains(&who) {
            Role::Target
        } else {
            Role::Witness
        };
        let mut feel = feel_for(reaction, role);
        if role == Role::Actor
            && reaction.is_some_and(|r| r.taste)
            && let Some(t) = target
            && let Some(v) = taste(sim, who, t).or(seen.as_ref().and_then(|x| x.taste))
        {
            let e = if v >= 0.0 {
                Emotion::Joy
            } else {
                Emotion::Disgust
            };
            feel = Some(Feel {
                emotion: e,
                valence: v,
                intensity: v.abs() * 0.5,
            });
        }
        let mut enc = Encoding::new(content, Source::LIVED);
        enc.feel = feel;
        enc.attention = if role == Role::Witness { 0.5 } else { 1.0 };
        enc.extra = extra.clone();
        enc.about = match role {
            Role::Actor => std::iter::once(obj)
                .chain(seen.as_ref().and_then(|x| x.kind))
                .collect(),
            _ => vec![subj],
        };
        encode(sim, who, enc);
        if reaction.is_some_and(|r| r.social) && role != Role::Witness {
            social_contact(sim, who);
        }
    }
    minds_mut(sim).lex.drop_if_unheld(content);
}

pub(crate) fn on_uttered(sim: &mut Sim, u: &Uttered) {
    let observers = present(sim, u.place, &[u.speaker]);
    if observers.is_empty() {
        return;
    }
    let catalog = minds(sim).catalog.clone();
    let reaction = catalog.reaction(&u.act);
    // What hearing it does to a listener is then that area's reading, not the act's face value.
    let interpreted = minds(sim).speech_readers.clone().iter().any(|f| f(sim, u));
    let pred = minds_mut(sim).lex.concept(&u.act);
    let sexual = minds(sim).lex.is_sexual(pred);
    let subj = node_of(sim, u.speaker);
    let first = u.to.first().or(u.about.first()).copied();
    let obj = first.map(|e| node_of(sim, e)).unwrap_or_default();
    let place = u.place.map(|p| node_of(sim, p)).unwrap_or_default();
    let mut extra: Vec<NodeId> =
        u.to.iter()
            .chain(&u.about)
            .copied()
            .filter(|e| Some(*e) != first)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|e| node_of(sim, e))
            .collect();
    extra.extend(cue_nodes(sim, reaction));
    let st = Statement::new(subj, pred, obj).at(now_min(sim), place);
    let Ok(content) = statement(sim, st) else {
        return;
    };
    for who in observers {
        if sexual && !life::is_adult(sim, who) {
            continue;
        }
        let role = if who == u.speaker {
            Role::Actor
        } else if u.to.contains(&who) {
            Role::Target
        } else {
            Role::Witness
        };
        let mut enc = Encoding::new(content, Source::LIVED);
        enc.feel = if interpreted && role != Role::Actor {
            None
        } else {
            feel_for(reaction, role)
        };
        enc.attention = if role == Role::Witness { 0.4 } else { 1.0 };
        enc.extra = extra.clone();
        enc.about = match role {
            Role::Actor => u.to.iter().map(|e| node_of(sim, *e)).collect(),
            _ => vec![subj],
        };
        encode(sim, who, enc);
        if role != Role::Witness {
            social_contact(sim, who);
        }
    }
    minds_mut(sim).lex.drop_if_unheld(content);
}

pub(crate) fn on_moved(sim: &mut Sim, mv: &Moved) {
    let place = node_of(sim, mv.to);
    if let Some(m) = minds_mut(sim).people.get_mut(&mv.who) {
        m.attitudes.expose(place);
    }
    if minds(sim).people.contains_key(&mv.who) {
        resurface(sim, mv.who, &[Cue::new(place, 1.0)]);
    }
    let arrived = minds_mut(sim).lex.concept("mind:arrived");
    let mover = node_of(sim, mv.who);
    let st = Statement::new(mover, arrived, NodeId::NONE).at(now_min(sim), place);
    let Ok(content) = statement(sim, st) else {
        return;
    };
    for who in present(sim, Some(mv.to), &[]) {
        if who == mv.who {
            continue;
        }
        let mut enc = Encoding::new(content, Source::LIVED);
        enc.attention = 0.3;
        enc.about = vec![mover];
        encode(sim, who, enc);
        resurface(sim, who, &[Cue::new(mover, 1.0)]);
    }
    minds_mut(sim).lex.drop_if_unheld(content);
}

/// Being spoken to, or speaking to someone, is social contact.
pub fn social_contact(sim: &mut Sim, who: Ent) {
    let now = now_min(sim);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.last_social = now;
        m.day.social = m.day.social.saturating_add(1);
    }
}

/// Holds a trace sourced to someone else (told, seen in a work) at the given confidence: what social
/// transmission calls.
pub fn told(
    sim: &mut Sim,
    who: Ent,
    content: NodeId,
    by: NodeId,
    confidence: f32,
) -> Option<TraceId> {
    let mut enc = Encoding::new(
        content,
        Source {
            kind: SourceKind::Told,
            from: by,
        },
    );
    enc.confidence = confidence;
    enc.about = vec![by];
    encode(sim, who, enc)
}
