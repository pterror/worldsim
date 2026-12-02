//! Social's side of the boundary with the mind mod. Every read and write of minds goes through here, and
//! only through the mind's public API.
//!
//! Social never keeps its own copy of what people know, believe or feel. Acts become the mind's
//! statements (a predicate def id, or the action it names, is the statement's predicate concept; a
//! quality is a concept; a work's beats live in its fiction frame), readings become traces with their
//! feeling, and what someone has on their mind is asked of the mind's activation.

use crate::act::{Act, Frame, Prop, Term};
use crate::culture::{self, InJoke, Work};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use worldsim_base::life;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};
use worldsim_mind::{
    Cue, Encoding, Experience, Feel, FrameKind, NewItem, NodeData, NodeId, Source, SourceKind,
    Statement,
};
use worldsim_mind::{fnv, key_of};

pub use worldsim_mind::Emotion;

/// Lexicon nodes of cultural items made at runtime, by entity. Data-defined items are bound by the mind.
/// A singleton.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct ItemNodes(pub HashMap<Ent, NodeId>);

/// Big Five traits as standard scores; zeros for someone without a mind.
#[derive(Clone, Copy, Debug, Default)]
pub struct Traits {
    pub openness: f32,
    pub conscientiousness: f32,
    pub extraversion: f32,
    pub agreeableness: f32,
    pub neuroticism: f32,
}

pub fn traits(sim: &Sim, who: Ent) -> Traits {
    worldsim_mind::personality(sim, who)
        .map(|p| Traits {
            openness: p.openness,
            conscientiousness: p.conscientiousness,
            extraversion: p.extraversion,
            agreeableness: p.agreeableness,
            neuroticism: p.neuroticism,
        })
        .unwrap_or_default()
}

/// Mood valence (-1..1) and arousal (0..1).
pub fn mood(sim: &Sim, who: Ent) -> (f32, f32) {
    worldsim_mind::wellbeing(sim, who)
        .map(|w| (w.mood, w.arousal))
        .unwrap_or((0.0, 0.3))
}

/// How strongly `who` feels `e` now, 0..1.
pub fn emotion(sim: &Sim, who: Ent, e: Emotion) -> f32 {
    worldsim_mind::emotion(sim, who, e)
}

/// How much `who` likes `e`, -1..1.
pub fn liking(sim: &Sim, who: Ent, e: Ent) -> f32 {
    worldsim_mind::liking(sim, who, e)
}

pub fn feel(sim: &mut Sim, who: Ent, e: Emotion, intensity: f32) {
    if intensity > 0.0 {
        worldsim_mind::feel(sim, who, Feel::new(e, intensity.min(1.0)));
    }
}

pub fn person_key(sim: &Sim, e: Ent) -> u64 {
    worldsim_mind::entity_key(sim, e)
}

fn stable(sim: &Sim, e: Ent) -> u64 {
    match sim.defs.name_of(e) {
        Some(n) => fnv(n.as_bytes()),
        None => e.0,
    }
}

/// The key a population member will have, before they exist: what [`person_key`] gives them once they
/// do.
pub fn member_key(sim: &Sim, scope: Ent, plan: Ent, born_year: i32, slot: u32) -> u64 {
    worldsim_mind::member_key(sim, scope, plan, born_year, slot)
}

// ----- cultural items -------------------------------------------------------------------------------------

/// The lexicon node of a cultural item social knows as an entity (expression, work, in-joke, post).
pub fn item_node(sim: &mut Sim, item: Ent) -> NodeId {
    if let Some(n) = find_item(sim, item) {
        return n;
    }
    if worldsim_mind::is_cultural_item(sim, item) {
        return worldsim_mind::node(sim, item);
    }
    let (kind, form, meaning) = match culture::work(sim, item) {
        Some(w) => (
            match w.medium {
                culture::Medium::InJoke => "mind:culture/in_joke",
                culture::Medium::Meme => "mind:culture/meme",
                culture::Medium::Song => "mind:culture/song",
                culture::Medium::Post => "mind:culture/post",
                _ => "mind:culture/work",
            },
            w.title,
            w.about,
        ),
        None => (
            "mind:culture/slang",
            crate::word::expression(sim, item)
                .map(|x| x.form)
                .unwrap_or_default(),
            Vec::new(),
        ),
    };
    let meaning = meaning
        .into_iter()
        .map(|e| worldsim_mind::node(sim, e))
        .collect();
    let node = worldsim_mind::cultural(
        sim,
        NewItem {
            kind: kind.into(),
            form,
            meaning,
            key: Some(key_of(&[0x0050_C1A1, stable(sim, item)])),
            ..Default::default()
        },
    );
    sim.single_mut::<ItemNodes>().0.insert(item, node);
    node
}

fn find_item(sim: &Sim, item: Ent) -> Option<NodeId> {
    sim.single::<ItemNodes>()
        .0
        .get(&item)
        .copied()
        .or_else(|| worldsim_mind::lexicon(sim).node_of_ent(item))
}

/// The node of any entity, without creating it.
fn find_ent(sim: &Sim, e: Ent) -> Option<NodeId> {
    find_item(sim, e).or_else(|| worldsim_mind::find_node(sim, e))
}

pub fn knows_item(sim: &Sim, who: Ent, item: Ent) -> bool {
    find_item(sim, item).is_some_and(|n| worldsim_mind::holds(sim, who, n).is_some())
}

/// `who` comes to hold a cultural item, told by `from` or met first hand.
pub fn learn_item(sim: &mut Sim, who: Ent, item: Ent, from: Option<Ent>) {
    let node = item_node(sim, item);
    if worldsim_mind::holds(sim, who, node).is_some() {
        return;
    }
    match from {
        Some(f) => {
            worldsim_mind::told(sim, who, node, f, 0.9);
        }
        None => {
            let _ = worldsim_mind::add_trace(sim, who, Encoding::new(node, Source::LIVED));
        }
    }
}

/// Works `who` has heard of or met, that are not private and not posts.
pub fn works_known(sim: &Sim, who: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Work>(|e, w| {
        let e = Ent::from(e);
        if !w.private && w.medium != culture::Medium::Post && knows_item(sim, who, e) {
            out.push(e);
        }
    });
    out
}

/// In-jokes `me` holds that `other` was there for.
pub fn shared_in_jokes(sim: &Sim, me: Ent, other: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&InJoke>(|e, j| {
        let e = Ent::from(e);
        if j.group.contains(&other) && j.group.contains(&me) && knows_item(sim, me, e) {
            out.push(e);
        }
    });
    out
}

/// A new in-joke is held by the group, each trace linked to what they were talking about and to the
/// others who were there.
pub fn coin(sim: &mut Sim, item: Ent, topics: &[Ent], group: &[Ent]) {
    let node = item_node(sim, item);
    let meaning: Vec<NodeId> = topics
        .iter()
        .map(|t| worldsim_mind::node(sim, *t))
        .collect();
    for g in group {
        let others: Vec<NodeId> = group
            .iter()
            .filter(|o| *o != g)
            .map(|o| worldsim_mind::node(sim, *o))
            .collect();
        let mut enc = Encoding::new(node, Source::LIVED);
        enc.feel = Some(Feel::new(Emotion::Joy, 0.5));
        enc.extra = meaning.iter().chain(&others).copied().collect();
        enc.about = others;
        let _ = worldsim_mind::add_trace(sim, *g, enc);
    }
}

/// How much `who` likes a work (or would, from its features), -1..1.
pub fn taste_for(sim: &Sim, who: Ent, work: Ent) -> Option<f32> {
    worldsim_mind::has_mind(sim, who).then(|| worldsim_mind::liking(sim, who, work))
}

/// `who` finished a work and liked it this much: a memory of it carrying that feeling, which is what
/// their attitude to it learns from.
pub fn judge_work(sim: &mut Sim, who: Ent, work: Ent, liking: f32) {
    let node = item_node(sim, work);
    let mut enc = Encoding::new(node, Source::LIVED);
    enc.feel = Some(Feel {
        emotion: if liking >= 0.0 {
            Emotion::Joy
        } else {
            Emotion::Disgust
        },
        valence: if liking >= 0.0 { 1.0 } else { -1.0 },
        intensity: liking.abs().min(1.0),
    });
    enc.about = vec![node];
    let _ = worldsim_mind::add_trace(sim, who, enc);
}

// ----- statements -----------------------------------------------------------------------------------------

/// The concept a predicate def stands for in minds: the action it names if it names one, so that what
/// people saw done and what they are told was done are the same statement.
fn predicate_concept(sim: &Sim, pred: &str) -> String {
    crate::word::predicate(sim, pred)
        .and_then(|p| p.action)
        .unwrap_or_else(|| pred.to_string())
}

fn find_term(sim: &Sim, act: &Act, t: &Term) -> Option<NodeId> {
    match t {
        Term::Ref(_) => find_ent(sim, act.ref_ent(t)?),
        Term::Lex(l) => worldsim_mind::lexicon(sim).find_concept(l),
        Term::Num(_) | Term::Gap(_) => Some(NodeId::NONE),
        Term::Prop(p) => {
            let s = find_statement(sim, act, p, p.neg)?;
            worldsim_mind::lexicon(sim).find_statement(&s)
        }
    }
}

fn make_term(sim: &mut Sim, act: &Act, t: &Term) -> Option<NodeId> {
    match t {
        Term::Ref(_) => {
            let e = act.ref_ent(t)?;
            Some(
                if culture::work(sim, e).is_some() || crate::word::expression(sim, e).is_some() {
                    item_node(sim, e)
                } else {
                    worldsim_mind::node(sim, e)
                },
            )
        }
        Term::Lex(l) => Some(worldsim_mind::concept(sim, l)),
        Term::Num(_) | Term::Gap(_) => Some(NodeId::NONE),
        Term::Prop(p) => make_statement(sim, act, p, p.neg),
    }
}

fn make_frame(sim: &mut Sim, act: &Act, f: &Frame) -> Option<NodeId> {
    Some(match f {
        Frame::Real => NodeId::REALITY,
        Frame::Work(t) => {
            let w = make_term(sim, act, t)?;
            worldsim_mind::fiction_frame(sim, w)
        }
        Frame::Dream(t) => {
            let d = make_term(sim, act, t)?;
            worldsim_mind::frame(sim, FrameKind::Dream, d, NodeId::NONE)
        }
        Frame::Hypothetical => {
            let by = worldsim_mind::node(sim, act.speaker);
            worldsim_mind::hypothetical_frame(sim, by)
        }
    })
}

fn find_frame(sim: &Sim, act: &Act, f: &Frame) -> Option<NodeId> {
    match f {
        Frame::Real => Some(NodeId::REALITY),
        Frame::Work(t) => {
            let w = find_term(sim, act, t)?;
            worldsim_mind::lexicon(sim)
                .cultural_of(w)
                .map(|c| c.content)
                .filter(|c| !c.is_none())
        }
        // The lexicon finds these frames only by interning them, which needs it mutably; beliefs about
        // dreams and hypotheticals are not looked up.
        Frame::Dream(_) | Frame::Hypothetical => None,
    }
}

/// The statement a proposition makes, if every part of it is already in the lexicon.
pub fn find_statement(sim: &Sim, act: &Act, p: &Prop, neg: bool) -> Option<Statement> {
    let subj = find_term(sim, act, &p.subj)?;
    let obj = match &p.obj {
        Some(o) => find_term(sim, act, o)?,
        None => NodeId::NONE,
    };
    let pred = worldsim_mind::lexicon(sim).find_concept(&predicate_concept(sim, &p.pred))?;
    let frame = find_frame(sim, act, &p.frame)?;
    let mut s = Statement::new(subj, pred, obj).in_frame(frame);
    s.negated = neg;
    Some(s)
}

pub fn make_statement(sim: &mut Sim, act: &Act, p: &Prop, neg: bool) -> Option<NodeId> {
    let subj = make_term(sim, act, &p.subj)?;
    let obj = match &p.obj {
        Some(o) => make_term(sim, act, o)?,
        None => NodeId::NONE,
    };
    let name = predicate_concept(sim, &p.pred);
    let pred = worldsim_mind::concept(sim, &name);
    let frame = make_frame(sim, act, &p.frame)?;
    let mut s = Statement::new(subj, pred, obj).in_frame(frame);
    s.negated = neg;
    worldsim_mind::statement(sim, s).ok()
}

/// What `who` believes of a proposition: their confidence in it (positive) or in its negation (negative).
pub fn belief(sim: &Sim, who: Ent, p: &Prop, act: &Act) -> Option<f32> {
    let s = find_statement(sim, act, p, p.neg)?;
    worldsim_mind::belief(sim, who, &s)
}

/// `who` now holds what `act`'s speaker told them, at `conf` (negative: they hold the opposite).
pub fn believe(sim: &mut Sim, who: Ent, p: &Prop, act: &Act, conf: f32) {
    let neg = if conf < 0.0 { !p.neg } else { p.neg };
    if let Some(content) = make_statement(sim, act, p, neg) {
        worldsim_mind::told(sim, who, content, act.speaker, conf.abs());
    }
}

/// The liar remembers what they told whom: the statement in the frame of their own claims, linked to
/// the person they told.
pub fn remember_lie(sim: &mut Sim, liar: Ent, to: Ent, p: &Prop, act: &Act) {
    let Some(content) = make_statement(sim, act, p, p.neg) else {
        return;
    };
    let Some(s) = worldsim_mind::lexicon(sim).statement_of(content) else {
        return;
    };
    let me = worldsim_mind::node(sim, liar);
    let claim = worldsim_mind::claim_frame(sim, me);
    let Ok(claimed) = worldsim_mind::statement(sim, s.in_frame(claim)) else {
        return;
    };
    let mut enc = Encoding::new(claimed, Source::LIVED);
    enc.extra = vec![worldsim_mind::node(sim, to)];
    let _ = worldsim_mind::add_trace(sim, liar, enc);
}

/// The listener's reading becomes part of their memory of the moment ("Sam was mocking me"), with the
/// feeling it left, which conditions how they feel about Sam.
pub fn remember_utterance(sim: &mut Sim, who: Ent, act: &Act, r: &crate::interpret::Reading) {
    if r.warmth.abs() < 0.15 && r.amusement < 0.2 {
        return;
    }
    let pred = worldsim_mind::concept(sim, &format!("social:key/{}", key_name(r.key)));
    let subj = worldsim_mind::node(sim, act.speaker);
    let obj = worldsim_mind::node(sim, who);
    let place = act
        .place
        .map(|p| worldsim_mind::node(sim, p))
        .unwrap_or_default();
    let when = worldsim_mind::minutes(sim.now());
    let Ok(content) =
        worldsim_mind::statement(sim, Statement::new(subj, pred, obj).at(when, place))
    else {
        return;
    };
    let (emotion, valence, intensity) = if r.amusement > r.warmth.abs() {
        (Emotion::Joy, 1.0, r.amusement)
    } else if r.warmth > 0.0 {
        (Emotion::Affection, 1.0, r.warmth)
    } else {
        (Emotion::Sadness, -1.0, -r.warmth)
    };
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = Some(Feel {
        emotion,
        valence,
        intensity: intensity * 0.5,
    });
    enc.about = vec![subj];
    enc.extra = act
        .topics()
        .into_iter()
        .map(|t| worldsim_mind::node(sim, t))
        .collect();
    let _ = worldsim_mind::add_trace(sim, who, enc);
}

fn key_name(k: crate::act::Key) -> &'static str {
    use crate::act::Key::*;
    match k {
        Sincere => "sincere",
        Playful => "playful",
        Sarcastic => "sarcastic",
        Flirty => "flirty",
        Mocking => "mocking",
        Tender => "tender",
        Angry => "angry",
    }
}

// ----- what is on someone's mind --------------------------------------------------------------------------

/// The emotional weight `who` attaches to `e` and how active it is in their mind now: the strongest
/// trace about it, as (valence, intensity, activation 0..1).
pub fn weight(sim: &Sim, who: Ent, e: Ent) -> (f32, f32, f32) {
    let Some(node) = find_ent(sim, e) else {
        return (0.0, 0.0, 0.0);
    };
    let s = worldsim_mind::salience(sim, who, node);
    (s.valence, s.intensity, s.activation)
}

/// Whether `listener` thinks `speaker` knows about `topic`: the speaker told them about it, or did it.
pub fn believes_knows(sim: &Sim, listener: Ent, speaker: Ent, topic: Ent) -> f32 {
    let (Some(t), Some(s)) = (find_ent(sim, topic), find_ent(sim, speaker)) else {
        return 0.0;
    };
    let lex = worldsim_mind::lexicon(sim);
    let mut best: f32 = 0.0;
    for r in worldsim_mind::traces_about(sim, listener, t, 16) {
        if r.source.kind == SourceKind::Told && r.source.from == s {
            best = best.max(1.0);
        } else if lex.statement_of(r.content).is_some_and(|st| st.subj == s) {
            best = best.max(0.8);
        }
    }
    best
}

/// How well an act's humour suits `who`.
pub fn humour_match(sim: &Sim, who: Ent, act: &Act) -> f32 {
    let p = traits(sim, who);
    let liked = act.item.and_then(|i| taste_for(sim, who, i)).unwrap_or(0.0);
    (0.75 + 0.1 * p.openness + 0.08 * p.extraversion + 0.3 * liked).clamp(0.1, 1.5)
}

/// Something `me` would tell `other` now: the most active news about someone or something in their own
/// memory, cued by `other` and the moment, that `other` was not the source or subject of. Returns the
/// proposition, its refs, and who it is about.
pub fn tellable(sim: &Sim, me: Ent, other: Ent) -> Option<(Prop, Vec<Ent>, Option<Ent>)> {
    let cue = find_ent(sim, other)?;
    let recs = worldsim_mind::probe(sim, me, &[Cue::new(cue, 1.0)], true, 12);
    let lex = worldsim_mind::lexicon(sim);
    let me_node = find_ent(sim, me);
    for r in recs {
        let NodeData::Statement(s) = lex.get(r.content) else {
            continue;
        };
        if s.frame != NodeId::REALITY || r.intensity < 0.2 {
            continue;
        }
        if r.source.kind == SourceKind::Told && r.source.from == cue {
            continue;
        }
        let Some(pred_def) = lex
            .concept_name(s.pred)
            .and_then(|c| predicate_for_concept(sim, c))
        else {
            continue;
        };
        let Some(subj) = lex.ent_of(s.subj) else {
            continue;
        };
        if subj == other || (Some(s.subj) == me_node && r.intensity < 0.4) {
            continue;
        }
        let mut refs = vec![subj];
        let obj = if s.obj.is_none() {
            None
        } else if let Some(e) = lex.ent_of(s.obj) {
            if e == other {
                continue;
            }
            refs.push(e);
            Some(Term::Ref(1))
        } else if let Some(c) = lex.concept_name(s.obj) {
            Some(Term::Lex(c.to_string()))
        } else {
            continue;
        };
        let mut p = Prop::new(&pred_def, Term::Ref(0), obj).tense(crate::act::Tense::Past);
        p.neg = s.negated;
        return Some((p, refs, Some(subj)));
    }
    None
}

/// The predicate def that stands for a mind concept: the def itself, or one naming it as its action.
fn predicate_for_concept(sim: &Sim, concept: &str) -> Option<String> {
    if crate::word::predicate(sim, concept).is_some() {
        return Some(concept.to_string());
    }
    let mut found = None;
    sim.world.each_entity::<&crate::word::Predicate>(|e, p| {
        if found.is_none() && p.action.as_deref() == Some(concept) {
            found = sim.defs.name_of(Ent::from(e)).map(str::to_string);
        }
    });
    found
}

/// What fills a question's gap, from what `who` remembers.
pub fn fill_gap(sim: &Sim, who: Ent, p: &Prop, act: &Act) -> Option<Ent> {
    let lex = worldsim_mind::lexicon(sim);
    let pred = lex.find_concept(&predicate_concept(sim, &p.pred))?;
    let subj_known = match &p.subj {
        Term::Gap(_) => None,
        t => Some(find_term(sim, act, t)?),
    };
    let obj_known = match &p.obj {
        Some(Term::Gap(_)) | None => None,
        Some(t) => Some(find_term(sim, act, t)?),
    };
    let anchor = subj_known.or(obj_known)?;
    let mut best: Option<(f32, Ent)> = None;
    for r in worldsim_mind::traces_about(sim, who, anchor, 32) {
        let Some(s) = lex.statement_of(r.content) else {
            continue;
        };
        if s.pred != pred || s.negated {
            continue;
        }
        let gap = match (subj_known, obj_known) {
            (None, Some(o)) if s.obj == o => s.subj,
            (Some(sj), _) if s.subj == sj && matches!(p.obj, Some(Term::Gap(_))) => s.obj,
            (Some(sj), None) if s.subj == sj => s.place,
            _ => continue,
        };
        if let Some(e) = lex.ent_of(gap)
            && best.is_none_or(|(c, _)| r.confidence > c)
        {
            best = Some((r.confidence, e));
        }
    }
    best.map(|b| b.1)
}

// ----- works ----------------------------------------------------------------------------------------------

fn beat_act(work: Ent, refs: Vec<Ent>) -> Act {
    Act {
        def: String::new(),
        force: crate::act::Force::Assert,
        key: crate::act::Key::Sincere,
        cue: 0.5,
        intensity: 0.5,
        deceive: false,
        confide: false,
        prop: None,
        quality: None,
        expr: None,
        item: None,
        line: None,
        re: None,
        re_marked: false,
        deed: None,
        speaker: work,
        to: Vec::new(),
        refs,
        place: None,
        at: Default::default(),
    }
}

/// Whether `who` was told a beat of a work before meeting it in the work.
pub fn was_told_beat(sim: &Sim, who: Ent, work_ent: Ent, w: &Work, i: usize) -> bool {
    let Some(beat) = w.beats.get(i) else {
        return false;
    };
    let (prop, refs) = culture::beat_prop(w, work_ent, beat);
    let act = beat_act(work_ent, refs);
    let Some(s) = find_statement(sim, &act, &prop, false) else {
        return false;
    };
    let Some(node) = worldsim_mind::lexicon(sim).find_statement(&s) else {
        return false;
    };
    worldsim_mind::holds(sim, who, node).is_some_and(|r| r.source.kind == SourceKind::Told)
}

/// `who` meets a beat of a work: a trace in the work's fiction frame, sourced to the work, with feeling.
pub fn experience_beat(sim: &mut Sim, who: Ent, work_ent: Ent, w: &Work, i: usize, felt: f32) {
    let Some(beat) = w.beats.get(i) else { return };
    let (prop, refs) = culture::beat_prop(w, work_ent, beat);
    let act = beat_act(work_ent, refs);
    let Some(content) = make_statement(sim, &act, &prop, false) else {
        return;
    };
    let node = item_node(sim, work_ent);
    let mut enc = Encoding::new(
        content,
        Source {
            kind: SourceKind::Work,
            from: node,
        },
    );
    if felt > 0.02 {
        let good = beat.valence >= 0.0;
        enc.feel = Some(Feel {
            emotion: if good { Emotion::Joy } else { Emotion::Sadness },
            valence: if good { 1.0 } else { -1.0 },
            intensity: felt,
        });
    }
    enc.about = vec![node];
    enc.extra = vec![node];
    let _ = worldsim_mind::add_trace(sim, who, enc);
}

/// Gives every completed work its node, and its beats their statements in the work's fiction frame.
pub fn load_works(sim: &mut Sim) {
    let mut works = Vec::new();
    sim.world.each_entity::<&Work>(|e, w| {
        if w.completed {
            works.push(Ent::from(e));
        }
    });
    for e in works {
        let node = item_node(sim, e);
        let Some(w) = culture::work(sim, e) else {
            continue;
        };
        worldsim_mind::fiction_frame(sim, node);
        for (i, b) in w.beats.iter().enumerate() {
            let (prop, refs) = culture::beat_prop(&w, e, b);
            let act = beat_act(e, refs);
            if make_statement(sim, &act, &prop, false).is_none() {
                sim.emit(worldsim_base::Problem {
                    what: format!("beat {i} of {:?} could not be stated", w.title),
                });
            }
        }
    }
}

// ----- coarse ---------------------------------------------------------------------------------------------

/// How many members of a coarse population hold an item, as the mind counts them. An item nobody has a
/// node for yet is held by nobody.
pub fn coarse_knowers(sim: &Sim, scope: Ent, item: Ent) -> u32 {
    find_item(sim, item)
        .map(|n| worldsim_mind::prevalence(sim, scope, n).0 as u32)
        .unwrap_or(0)
}

/// Whether the member with `key`, born in `born_year`, of a coarse population holds an item.
pub fn coarse_knows(sim: &Sim, scope: Ent, item: Ent, key: u64, born_year: i32) -> bool {
    find_item(sim, item).is_some_and(|n| worldsim_mind::knows_coarse(sim, scope, key, born_year, n))
}

/// The member with `key` of a coarse population hears of an item in talk.
pub fn coarse_learn(sim: &mut Sim, scope: Ent, item: Ent, key: u64) {
    let node = item_node(sim, item);
    worldsim_mind::learn_coarse(sim, scope, key, node, NodeId::NONE);
}

/// Tells the mind who shares a past with whom, from relationship bonds.
pub fn provide_pasts(sim: &mut Sim) {
    worldsim_mind::add_past_provider(sim, |sim, who| {
        let Some(ts) = crate::ties::ties(sim, who) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for t in &ts.list {
            if !life::is_person(sim, t.other) {
                continue;
            }
            let she = crate::word::pronouns(sim, t.other).subj == "she";
            for b in &t.bonds {
                let role = match b {
                    crate::ties::Bond::Partner => "mind:role/partner",
                    crate::ties::Bond::Spouse => "mind:role/spouse",
                    crate::ties::Bond::Parent if she => "mind:role/mother",
                    crate::ties::Bond::Parent => "mind:role/father",
                    crate::ties::Bond::Child => "mind:role/child",
                    crate::ties::Bond::Sibling => "mind:role/sibling",
                    crate::ties::Bond::Friend => "mind:role/friend",
                    crate::ties::Bond::Relative => "mind:role/relative",
                    crate::ties::Bond::Flatmate => "mind:role/flatmate",
                    crate::ties::Bond::Colleague => "mind:role/coworker",
                    crate::ties::Bond::Classmate => "mind:role/classmate",
                    crate::ties::Bond::Neighbour => "mind:role/neighbour",
                    crate::ties::Bond::Ex => "mind:role/ex",
                    crate::ties::Bond::Rival => "mind:role/rival",
                };
                out.push(worldsim_mind::SharedPast {
                    other: t.other,
                    role: role.into(),
                    since: t.met,
                    closeness: t.closeness(sim.now()),
                });
            }
        }
        out
    });
}

/// How `who` came to hold a beat of a work, if they hold it.
pub fn beat_source(sim: &Sim, who: Ent, work_ent: Ent, w: &Work, i: usize) -> Option<SourceKind> {
    let beat = w.beats.get(i)?;
    let (prop, refs) = culture::beat_prop(w, work_ent, beat);
    let act = beat_act(work_ent, refs);
    let s = find_statement(sim, &act, &prop, false)?;
    let node = worldsim_mind::lexicon(sim).find_statement(&s)?;
    worldsim_mind::holds(sim, who, node).map(|r| r.source.kind)
}

// ----- the moment itself ----------------------------------------------------------------------------------

/// How saying it feels to the speaker: thanks and compliments warm them, an apology or a lie leaves some
/// shame, a joke amuses, a real insult carries their anger.
fn speaker_feel(act: &Act) -> Option<Feel> {
    use crate::act::{Force, Key};
    if act.deceive {
        return Some(Feel::new(Emotion::Shame, 0.1));
    }
    match (act.force, act.key) {
        (Force::Thank, _) => Some(Feel::new(Emotion::Affection, 0.1)),
        (Force::Compliment, Key::Flirty) | (Force::Proposition, _) => {
            Some(Feel::new(Emotion::Joy, 0.1))
        }
        (Force::Compliment, _) => Some(Feel::new(Emotion::Affection, 0.1)),
        (Force::Apologize, _) => Some(Feel::new(Emotion::Shame, 0.2)),
        (Force::Joke, _) => Some(Feel::new(Emotion::Joy, 0.2)),
        (Force::Insult, k) if k != Key::Playful => Some(Feel::new(Emotion::Anger, 0.2)),
        _ => None,
    }
}

/// Everyone who took part keeps the moment: the speaker, with how saying it felt, and each listener who
/// caught it (how they took it is their reading, kept by [`remember_utterance`]). Speaking to someone and
/// being spoken to are company.
pub fn remember_said(sim: &mut Sim, act: &Act, readings: &[crate::interpret::Reading]) {
    let sexual = crate::act::is_sexual(sim, act);
    let mut e = Experience::new(&act.def).sexual(sexual);
    if let Some(p) = act.place {
        e = e.at(p);
    }
    for x in act.to.iter().chain(&act.topics()) {
        if !e.about.contains(x) {
            e = e.about(*x);
        }
    }
    let mut own = e.clone();
    own.feel = speaker_feel(act);
    if !act.to.is_empty() {
        own = own.social();
    }
    worldsim_mind::experience(sim, act.speaker, &own);
    let heard = e.by(act.speaker);
    for r in readings.iter().filter(|r| !r.missed) {
        let mut mine = heard.clone();
        if r.addressed {
            mine = mine.social();
        } else {
            mine = mine.attention(0.4);
        }
        worldsim_mind::experience(sim, r.listener, &mine);
    }
}
