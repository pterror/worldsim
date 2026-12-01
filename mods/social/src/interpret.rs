//! Interpretation: each listener's own reading of an act.
//!
//! Nobody reads the speaker's intent directly. Each listener weighs hypotheses about what an act means
//! against what they have: the cues in its delivery, the conversation so far (what a laugh is laughing
//! at), their relationship with the speaker, what they believe, and what is on their mind right now
//! (recent events, strong or resurfaced memories, a nightmare's residue, their mood). The reading is drawn
//! from those weights, so two listeners can take the same "lmao" in opposite ways, and a speaker can be
//! misunderstood without anything forcing it.
//!
//! A reading then has effects: beliefs (with confidence from trust and plausibility), feelings,
//! relationship changes (to the speaker, and to whoever the content is about: reputation), and traces in
//! the listener's mind.

use crate::act::{Act, Force, Key, Prop, Term};
use crate::convo::{Conversation, Turn};
use crate::mindlink::{self, Emotion};
use crate::ties::{self, Nudge};
use serde::{Deserialize, Serialize};
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, agency, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};

/// What a listener made of an act.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Reading {
    pub utterance: u64,
    pub listener: Ent,
    pub speaker: Ent,
    pub force: Force,
    /// The key the listener took it in.
    pub key: Key,
    /// The turn they think it responds to or reacts to.
    pub target: Option<u64>,
    /// Whose turn that was.
    pub target_speaker: Option<Ent>,
    /// How friendly they took it to be towards them, -1..1.
    pub warmth: f32,
    /// How funny they found it, 0..1.
    pub amusement: f32,
    /// How much they believe its content, if it asserted anything: -1 (the opposite) .. 1.
    pub belief: Option<f32>,
    /// They did not understand it (an expression or in-joke they do not know).
    pub confused: bool,
    /// They did not catch it at all.
    pub missed: bool,
    /// The act was addressed to them.
    pub addressed: bool,
    pub at: Time,
}

/// A listener's reading differs from what the speaker meant.
#[derive(Serialize, Clone, Debug)]
pub struct Misread {
    pub utterance: u64,
    pub speaker: Ent,
    pub listener: Ent,
    pub meant: Key,
    pub taken: Key,
    pub meant_target: Option<u64>,
    pub taken_target: Option<u64>,
}

/// Readings a person has yet to respond to, newest last.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Heard {
    pub readings: Vec<Reading>,
}

pub const HEARD_LEN: usize = 6;

/// Everything about the listener that a reading depends on.
struct Lens {
    tie: ties::Tie,
    agreeable: f32,
    neurotic: f32,
    open: f32,
    mood: f32,
    arousal: f32,
    attention: f32,
}

fn lens(sim: &Sim, listener: Ent, speaker: Ent, addressed: bool, member: bool) -> Lens {
    let tie =
        ties::tie(sim, listener, speaker).unwrap_or_else(|| ties::Tie::new(speaker, sim.now()));
    let p = mindlink::traits(sim, listener);
    let (mood, arousal) = mindlink::mood(sim, listener);
    let busy = agency::doing(sim, listener)
        .is_some_and(|d| d.request.action != "base:wait" && d.request.action != "base:speak");
    let base = if addressed {
        1.0
    } else if member {
        0.8
    } else {
        0.4
    };
    Lens {
        tie,
        agreeable: p.agreeableness,
        neurotic: p.neuroticism,
        open: p.openness,
        mood,
        arousal,
        attention: base * if busy { 0.7 } else { 1.0 },
    }
}

/// Prior weight of each key for a force, before anything about the people involved.
fn force_prior(force: Force, key: Key) -> f32 {
    use Force::*;
    use Key::*;
    match (force, key) {
        (_, Sincere) => 1.0,
        (Insult, Playful) => 0.9,
        (Insult, Mocking) => 0.7,
        (Insult, Angry) => 0.8,
        (Joke | Quote, Playful) => 1.6,
        (Joke | Quote, Mocking) => 0.25,
        (React, Playful) => 0.6,
        (React, Mocking) => 0.35,
        (React, Sarcastic) => 0.15,
        (Compliment, Flirty) => 0.45,
        (Compliment, Sarcastic) => 0.2,
        (Compliment, Tender) => 0.35,
        (Greet, Flirty) => 0.1,
        (Proposition, Flirty) => 2.0,
        (Threaten, Angry) => 1.0,
        (Threaten, Playful) => 0.35,
        (Complain, Angry) => 0.5,
        (Comfort, Tender) => 1.0,
        (Assert | Agree, Sarcastic) => 0.12,
        (Assert, Playful) => 0.15,
        (Exclaim, Sarcastic) => 0.2,
        (Thank | Apologize, Sarcastic) => 0.1,
        (_, Playful) => 0.12,
        (_, Tender) => 0.08,
        (_, Sarcastic) => 0.06,
        (_, Flirty) => 0.05,
        (_, Mocking) => 0.05,
        (_, Angry) => 0.06,
    }
}

/// How easily the listener picks up delivery cues, ~0.2..1.4.
fn sensitivity(l: &Lens) -> f32 {
    (0.6 + 0.12 * l.agreeable + 0.1 * l.open + 0.5 * l.tie.familiarity - 0.25 * l.arousal)
        .clamp(0.2, 1.4)
        * l.attention
}

/// Chooses the turn a reaction responds to, from the listener's point of view.
fn resolve_target(
    act: &Act,
    conv: &Conversation,
    listener: Ent,
    l: &Lens,
    rng: &mut Rng,
) -> Option<u64> {
    let reacts = matches!(
        act.force,
        Force::React
            | Force::Backchannel
            | Force::Agree
            | Force::Disagree
            | Force::Accept
            | Force::Refuse
            | Force::Thank
            | Force::Silence
    ) || act.re.is_some();
    if !reacts {
        return None;
    }
    let earlier: Vec<&Turn> = conv
        .log
        .iter()
        .rev()
        .filter(|t| t.speaker != act.speaker || act.force != Force::React)
        .take(6)
        .collect();
    if earlier.is_empty() {
        return act.re;
    }
    let mut cands: Vec<(u64, f32)> = Vec::new();
    for (k, t) in earlier.iter().enumerate() {
        let mut w = 0.65f32.powi(k as i32);
        if Some(t.id) == act.re {
            w += if act.re_marked { 6.0 } else { 0.5 };
        }
        if t.to.contains(&act.speaker) {
            w += 0.3;
        }
        if act.force == Force::React {
            if matches!(t.force, Force::Joke | Force::Quote) || t.key == Key::Playful {
                w += 0.8;
            }
            let stakes = t.stakes.iter().map(|(_, s)| *s).fold(0.0, f32::max);
            w += 0.4 * stakes;
        }
        // Someone anxious about what they just said assumes a reaction is about it.
        if t.speaker == listener {
            w += (0.25 * l.neurotic).max(0.0) * (1.0 + t.stakes_for(listener));
        }
        cands.push((t.id, w.max(0.001)));
    }
    let total: f32 = cands.iter().map(|c| c.1).sum();
    let mut x = rng.unit() as f32 * total;
    for (id, w) in &cands {
        x -= w;
        if x <= 0.0 {
            return Some(*id);
        }
    }
    cands.last().map(|c| c.0)
}

/// How much the listener's current state makes the content touch a nerve: negative emotional weight on
/// what it is about, scaled by how active it is in their mind now. 0..1.
fn nerve(sim: &Sim, listener: Ent, about: &[Ent]) -> f32 {
    about
        .iter()
        .map(|e| {
            let (valence, intensity, activation) = mindlink::weight(sim, listener, *e);
            if valence < 0.0 {
                -valence * intensity * (0.3 + 0.7 * activation)
            } else {
                0.0
            }
        })
        .fold(0.0, f32::max)
        .clamp(0.0, 1.0)
}

/// Whether the listener thinks the speaker knows the content to be otherwise: they were there, or the two
/// are close enough to share what each knows.
fn shared_ground(sim: &Sim, listener: Ent, speaker: Ent, topics: &[Ent]) -> f32 {
    let fam = ties::tie(sim, listener, speaker)
        .map(|t| t.familiarity_at(sim.now()))
        .unwrap_or(0.0);
    let witnessed = topics
        .iter()
        .map(|t| mindlink::believes_knows(sim, listener, speaker, *t))
        .fold(0.0, f32::max);
    (0.6 * fam + witnessed).clamp(0.0, 1.0)
}

fn softmax_pick(weights: &[(Key, f32)], temperature: f32, rng: &mut Rng) -> Key {
    let max = weights.iter().map(|w| w.1).fold(f32::MIN, f32::max);
    let ps: Vec<(Key, f32)> = weights
        .iter()
        .map(|(k, s)| (*k, ((s - max) / temperature.max(0.05)).exp()))
        .collect();
    let total: f32 = ps.iter().map(|p| p.1).sum();
    let mut x = rng.unit() as f32 * total;
    for (k, p) in &ps {
        x -= p;
        if x <= 0.0 {
            return *k;
        }
    }
    ps.last().map(|p| p.0).unwrap_or_default()
}

/// Reads an act as `listener`. Pure: nothing in the world changes.
pub fn read(sim: &Sim, act: &Act, id: u64, conv: Option<&Conversation>, listener: Ent) -> Reading {
    let addressed = act.to.contains(&listener);
    let member = conv.is_some_and(|c| c.members.contains(&listener));
    let l = lens(sim, listener, act.speaker, addressed, member);
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0x8EAD, id, listener.0]);
    let mut r = Reading {
        utterance: id,
        listener,
        speaker: act.speaker,
        force: act.force,
        key: Key::Sincere,
        target: None,
        target_speaker: None,
        warmth: 0.0,
        amusement: 0.0,
        belief: None,
        confused: false,
        missed: false,
        addressed,
        at: act.at,
    };
    if rng.unit() as f32 > l.attention.min(1.0) * 0.97 + 0.03 {
        r.missed = true;
        return r;
    }
    let target_turn = conv.and_then(|c| {
        resolve_target(act, c, listener, &l, &mut rng).and_then(|id| c.turn(id).cloned())
    });
    r.target = target_turn.as_ref().map(|t| t.id);
    r.target_speaker = target_turn.as_ref().map(|t| t.speaker);

    // Understanding the words: an expression, quote or in-joke the listener does not know leaves them
    // to guess from context.
    for item in act.expr.iter().chain(act.item.iter()) {
        if !mindlink::knows_item(sim, listener, *item) && !crate::culture::is_common(sim, *item) {
            r.confused = true;
        }
    }

    let topics = act.topics();
    let about_listener = topics.contains(&listener)
        || act.quality.is_some() && act.quality_subject() == Some(listener)
        || target_turn.as_ref().is_some_and(|t| t.speaker == listener);
    let nerve = if about_listener {
        let mut about: Vec<Ent> = topics.clone();
        if let Some(t) = &target_turn {
            about.extend(t.refs.iter().copied());
        }
        nerve(sim, listener, &about)
    } else {
        0.0
    };
    let stakes_for_me = target_turn
        .as_ref()
        .map(|t| t.stakes_for(listener))
        .unwrap_or(0.0);

    // Plausibility of what is asserted, against what the listener believes.
    let prior = act
        .prop
        .as_ref()
        .and_then(|p| mindlink::belief(sim, listener, p, act));
    let ground = shared_ground(sim, listener, act.speaker, &topics);

    // Laughing at a joke the listener told is what a joke asks for: it is read as laughing with them,
    // and only a strong cue or a bad relationship makes it laughing at them.
    let laugh_at_my_joke = act.force == Force::React
        && act
            .expr
            .and_then(|e| crate::word::expression(sim, e))
            .is_some_and(|x| x.reaction == Some(crate::word::Reaction::Laugh))
        && target_turn.as_ref().is_some_and(|tt| {
            tt.speaker == listener
                && (matches!(tt.force, Force::Joke | Force::Quote) || tt.key == Key::Playful)
        });
    let sens = sensitivity(&l);
    let t = &l.tie;
    let mut weights = Vec::with_capacity(Key::ALL.len());
    for k in Key::ALL {
        let mut s = force_prior(act.force, k).ln();
        if k == act.key {
            s += 2.2 * act.cue * sens;
        }
        // A muffled cue is misheard as something nearby.
        if k != act.key && act.cue > 0.5 {
            s += 0.3 * act.cue * (1.0 - sens).max(0.0);
        }
        match k {
            Key::Playful => {
                s += 1.6 * t.banter + 0.8 * t.affection.max(0.0) + 0.3 * l.mood;
                s -= 1.2 * nerve + 1.2 * stakes_for_me * (1.0 - t.banter);
            }
            Key::Mocking => {
                s += 1.0 * (-t.affection).max(0.0) + 0.6 * (0.5 - t.trust).max(0.0) * 2.0;
                s += 0.9 * (-l.mood).max(0.0) + 0.35 * l.neurotic.max(0.0);
                s += 2.0 * nerve + 1.6 * stakes_for_me;
                if laugh_at_my_joke {
                    s -= 1.5;
                }
                s -= 1.2 * t.banter * t.affection.max(0.0);
            }
            Key::Sarcastic => {
                s += 0.5 * (-t.affection).max(0.0) + 0.4 * (-l.mood).max(0.0);
                if let Some(b) = prior {
                    // Asserting what both know is false is not meant literally.
                    s += 2.5 * (-b).max(0.0) * ground;
                }
                if act.force == Force::Compliment && t.respect < 0.0 {
                    s += 0.6 * -t.respect;
                }
            }
            Key::Flirty => {
                s += 1.2 * ties::attraction(sim, listener, act.speaker);
                if !ties::may_be_attracted(sim, act.speaker, listener) {
                    s -= 6.0;
                }
            }
            Key::Tender => s += 1.0 * t.affection.max(0.0) * t.familiarity,
            Key::Angry => s += 0.6 * (-l.mood).max(0.0) * l.arousal + 0.8 * (-t.affection).max(0.0),
            Key::Sincere => {
                if let Some(b) = prior {
                    s -= 1.0 * (-b).max(0.0) * ground;
                }
            }
        }
        weights.push((k, s));
    }
    let temperature = 0.45 + 0.4 * (1.0 - l.attention).max(0.0);
    r.key = softmax_pick(&weights, temperature, &mut rng);

    let literal_sign = if r.key == Key::Sarcastic { -0.6 } else { 1.0 };
    let face = act.force.face_warmth() * literal_sign;
    let mut warmth = if addressed || about_listener {
        0.5 * face + 0.6 * r.key.warmth()
    } else {
        0.15 * r.key.warmth()
    };
    // A reaction to what I said: laughing with me or at me.
    if act.force == Force::React
        && let Some(tt) = &target_turn
        && tt.speaker == listener
    {
        warmth = match r.key {
            Key::Mocking | Key::Sarcastic => -0.6 - 0.3 * stakes_for_me,
            _ if matches!(tt.force, Force::Joke | Force::Quote) || tt.key == Key::Playful => 0.5,
            _ => 0.15 - 0.6 * stakes_for_me,
        };
    }
    if r.confused {
        warmth *= 0.3;
    }
    r.warmth = warmth.clamp(-1.0, 1.0);

    let funny_intent = matches!(act.force, Force::Joke | Force::Quote)
        || matches!(act.key, Key::Playful)
        || act
            .expr
            .and_then(|e| crate::word::expression(sim, e))
            .is_some_and(|x| x.reaction == Some(crate::word::Reaction::Laugh))
            && act.force != Force::React;
    if funny_intent && !r.confused {
        let humour = mindlink::humour_match(sim, listener, act);
        let base = 0.35 + 0.4 * act.intensity + 0.2 * l.mood + 0.1 * l.open;
        let offence = (-r.warmth).max(0.0);
        r.amusement = (base * humour * (1.0 - offence)).clamp(0.0, 1.0);
        if r.key == Key::Mocking && about_listener {
            r.amusement *= 0.1;
        }
    }
    if act.force == Force::Quote
        && let Some(item) = act.item
        && crate::culture::is_in_joke(sim, item)
        && mindlink::knows_item(sim, listener, item)
    {
        // Those who were there share the moment; someone who only picked the phrase up gets the joke
        // without the memory behind it.
        let there = sim.is_alive(item)
            && item
                .view(&sim.world)
                .try_cloned::<&crate::culture::InJoke>()
                .is_some_and(|j| j.group.contains(&listener));
        let (fun, warm) = if there { (0.55, 0.4) } else { (0.25, 0.1) };
        r.amusement = r.amusement.max(fun + 0.3 * t.affection.max(0.0));
        r.warmth = r.warmth.max(warm);
    }

    if act.prop.is_some()
        && matches!(
            act.force,
            Force::Assert | Force::Exclaim | Force::Complain | Force::Promise
        )
        && !r.confused
    {
        let conf = match r.key {
            k if k.literal() => {
                let trust = t.trust.powf(1.2);
                let plaus = match prior {
                    Some(b) if b < 0.0 => (1.0 + b).max(0.0),
                    _ => 1.0,
                };
                (trust * plaus * (0.6 + 0.4 * l.attention)).clamp(0.0, 1.0)
            }
            Key::Sarcastic => -(t.trust * 0.8),
            _ => 0.0,
        };
        if conf != 0.0 {
            r.belief = Some(conf);
        }
    }
    r
}

/// The stakes of an act for each person: how much it matters to them that it was said (a confession, bad
/// news about them, a public insult).
pub fn stakes(sim: &Sim, act: &Act) -> Vec<(Ent, f32)> {
    let mut out: Vec<(Ent, f32)> = Vec::new();
    let add = |e: Ent, s: f32, out: &mut Vec<(Ent, f32)>| {
        if s <= 0.0 || !life::is_person(sim, e) {
            return;
        }
        match out.iter_mut().find(|(x, _)| *x == e) {
            Some(x) => x.1 = x.1.max(s),
            None => out.push((e, s.min(1.0))),
        }
    };
    if let Some(p) = &act.prop
        && let Some(pred) = crate::word::predicate(sim, &p.pred)
        && let Some(subj) = act.ref_ent(&p.subj)
    {
        let s = pred.stakes * (0.5 + 0.5 * (-pred.valence).max(0.0));
        let s = if act.confide { s + 0.3 } else { s };
        add(subj, s, &mut out);
    }
    if act.confide {
        add(act.speaker, 0.6, &mut out);
    }
    if let Some(q) = act
        .quality
        .as_deref()
        .and_then(|q| crate::word::quality(sim, q))
        && let Some(subj) = act.quality_subject()
    {
        add(subj, 0.2 + 0.5 * (-q.valence).max(0.0), &mut out);
    }
    if act.force == Force::Proposition || act.key == Key::Flirty {
        for t in &act.to {
            add(*t, 0.4, &mut out);
        }
    }
    out
}

/// Applies a reading: feelings, beliefs, ties, reputation and memory.
pub fn apply(sim: &mut Sim, act: &Act, r: &Reading) {
    if r.missed {
        return;
    }
    let listener = r.listener;
    let speaker = act.speaker;
    let intensity = act.intensity;
    if r.amusement > 0.05 {
        mindlink::feel(sim, listener, Emotion::Joy, r.amusement * 0.6);
    }
    if r.warmth < -0.2 && (r.addressed || r.target_speaker == Some(listener)) {
        let hurt = -r.warmth * (0.5 + 0.5 * intensity);
        let p = mindlink::traits(sim, listener);
        let (emotion, scale) =
            if p.agreeableness < -0.3 || act.force == Force::Threaten && p.neuroticism < 0.0 {
                (Emotion::Anger, 1.0)
            } else if act.force == Force::Threaten {
                (Emotion::Fear, 1.0)
            } else if p.neuroticism > 0.3 {
                (Emotion::Shame, 0.9)
            } else {
                (Emotion::Sadness, 0.8)
            };
        mindlink::feel(sim, listener, emotion, hurt * scale);
    }
    if r.warmth > 0.3 && r.addressed {
        let e = if r.key == Key::Flirty && ties::attraction(sim, listener, speaker) > 0.2 {
            Emotion::Affection
        } else {
            Emotion::Joy
        };
        mindlink::feel(sim, listener, e, r.warmth * 0.4);
    }
    if r.key == Key::Flirty
        && r.addressed
        && ties::attraction(sim, listener, speaker) < 0.1
        && ties::tie(sim, listener, speaker).is_none_or(|t| t.affection < 0.4)
    {
        mindlink::feel(sim, listener, Emotion::Disgust, 0.15 + 0.25 * intensity);
    }

    let fam = if r.addressed { 0.04 } else { 0.015 };
    let mut n = Nudge {
        familiarity: fam,
        affection: 0.12 * r.warmth * (0.5 + intensity) + 0.08 * r.amusement,
        ..Default::default()
    };
    if r.key == Key::Playful && r.amusement > 0.2 {
        n.banter = 0.06;
    }
    if r.key == Key::Mocking && r.addressed {
        n.trust = -0.04;
        n.banter = -0.05;
    }
    if r.key == Key::Flirty && r.addressed {
        let attraction = ties::attraction(sim, listener, speaker);
        if attraction > 0.1 {
            n.attraction = 0.08 * (0.5 + intensity);
        } else {
            n.affection -= 0.05;
        }
    }
    if r.belief.is_some_and(|b| b < -0.3) && r.key.literal() {
        n.trust = -0.02;
    }
    if matches!(act.force, Force::Compliment) && r.key.literal() {
        n.respect = 0.02;
    }
    ties::nudge(sim, listener, speaker, n);
    let introduced = act.force == Force::Greet && act.topics().contains(&speaker);
    if r.addressed {
        ties::with_tie(sim, listener, speaker, |t| {
            t.knows_name |= introduced || t.familiarity > 0.1;
        });
    }

    // Overhearers judge the speaker by how they treat people the overhearer cares about.
    if !r.addressed
        && let Some(&victim) = act.to.first()
        && victim != listener
    {
        let care = ties::tie(sim, listener, victim)
            .map(|t| t.affection)
            .unwrap_or(0.0);
        if r.key == Key::Mocking || r.key == Key::Angry {
            ties::nudge(
                sim,
                listener,
                speaker,
                Nudge {
                    respect: -0.05 * (0.3 + care.max(0.0)),
                    affection: -0.04 * care.max(0.0),
                    ..Default::default()
                },
            );
        }
    }

    if let (Some(conf), Some(p)) = (r.belief, &act.prop) {
        mindlink::believe(sim, listener, p, act, conf);
        reputation(sim, listener, act, p, conf);
    }
    mindlink::remember_utterance(sim, listener, act, r);
}

/// What the listener now thinks of whoever the content is about.
fn reputation(sim: &mut Sim, listener: Ent, act: &Act, p: &Prop, conf: f32) {
    let Some(pred) = crate::word::predicate(sim, &p.pred) else {
        return;
    };
    let judge = |sim: &mut Sim, who: Ent, valence: f32, weight: f32| {
        if who == listener || !life::is_person(sim, who) {
            return;
        }
        let v = valence * weight * conf * if p.neg { -1.0 } else { 1.0 };
        if v.abs() < 0.005 {
            return;
        }
        ties::nudge(
            sim,
            listener,
            who,
            Nudge {
                respect: 0.25 * v,
                affection: 0.12 * v,
                trust: if v < 0.0 { 0.08 * v } else { 0.0 },
                ..Default::default()
            },
        );
    };
    if let Some(subj) = act.ref_ent(&p.subj) {
        judge(sim, subj, pred.valence, pred.stakes);
    }
    if let Some(Term::Lex(q)) = &p.obj
        && pred.copula
        && let Some(qual) = crate::word::quality(sim, q)
        && let Some(subj) = act.ref_ent(&p.subj)
    {
        judge(sim, subj, qual.valence, 0.6);
    }
}

/// Why a reading differs from what the speaker meant, if it does.
pub fn misread(act: &Act, id: u64, r: &Reading) -> Option<Misread> {
    if r.missed {
        return None;
    }
    let key_off = r.key != act.key
        && (r.key.literal() != act.key.literal()
            || (r.key.warmth() - act.key.warmth()).abs() > 0.5);
    let target_off = act.re.is_some() && r.target.is_some() && r.target != act.re;
    (key_off || target_off).then_some(Misread {
        utterance: id,
        speaker: act.speaker,
        listener: r.listener,
        meant: act.key,
        taken: r.key,
        meant_target: act.re,
        taken_target: r.target,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn softmax_prefers_heavy_weights() {
        let mut rng = Rng::new(3);
        let w = [(Key::Sincere, 0.0), (Key::Playful, 3.0)];
        let mut playful = 0;
        for _ in 0..200 {
            if softmax_pick(&w, 0.5, &mut rng) == Key::Playful {
                playful += 1;
            }
        }
        assert!(playful > 190);
    }

    #[test]
    fn every_force_key_prior_is_positive() {
        for f in Force::ALL {
            for k in Key::ALL {
                assert!(force_prior(f, k) > 0.0);
            }
        }
    }
}
