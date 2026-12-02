//! Conversations: who is talking with whom, what has been said, what is being talked about, and what is
//! still waiting for an answer.
//!
//! A conversation forms when someone speaks to someone and ends when its members part or fall quiet. It
//! keeps a short log of turns (the context interpretation reads: what "lmao" is laughing at), topic
//! salience that fades over minutes, and expectations of replies, so that not answering is itself an act
//! that the asker reads.

use crate::act::{Act, Force, Key};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use worldsim_base::space;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Duration, Ent, EventId, Sim, Time};

/// Turns kept per conversation.
pub const LOG_LEN: usize = 16;
/// A conversation with no turn for this long is over.
pub const IDLE_END: Duration = Duration::mins(10);
/// Topic salience halves over this long.
pub const TOPIC_HALF_LIFE_S: f64 = 120.0;
/// How long an addressee has to answer before the silence counts.
pub const REPLY_WAIT: Duration = Duration::secs(45);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Turn {
    pub id: u64,
    pub speaker: Ent,
    pub to: Vec<Ent>,
    pub refs: Vec<Ent>,
    pub def: String,
    pub params: Value,
    pub force: Force,
    pub key: Key,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub at: Time,
    pub text: String,
    /// Who it touched and how much it mattered to them (a confession matters to the confessor).
    pub stakes: Vec<(Ent, f32)>,
    /// Who caught it.
    pub heard: Vec<Ent>,
    /// How each listener took it: (listener, key read, warmth read).
    #[serde(default)]
    pub taken: Vec<(Ent, Key, f32)>,
}

impl Turn {
    pub fn stakes_for(&self, who: Ent) -> f32 {
        self.stakes
            .iter()
            .filter(|(e, _)| *e == who)
            .map(|(_, s)| *s)
            .fold(0.0, f32::max)
    }
    pub fn act(&self, sim: &Sim) -> Option<Act> {
        crate::act::parse(
            sim,
            self.speaker,
            &self.def,
            &self.to,
            &self.refs,
            &self.params,
        )
        .ok()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Topic {
    pub item: Ent,
    pub salience: f32,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub at: Time,
}

impl Topic {
    pub fn at(&self, now: Time) -> f32 {
        let s = (now.0 - self.at.0).max(0) as f64 / 1000.0;
        self.salience * 0.5f64.powf(s / TOPIC_HALF_LIFE_S) as f32
    }
}

/// A reply someone owes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Expect {
    pub turn: u64,
    pub from: Ent,
    pub asker: Ent,
    pub event: EventId,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Conversation {
    pub place: Ent,
    pub members: Vec<Ent>,
    pub log: Vec<Turn>,
    pub topics: Vec<Topic>,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub started: Time,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub last: Time,
    pub expects: Vec<Expect>,
    #[serde(default)]
    pub end_event: EventId,
    /// Everything said in it, once each, for as long as it lasts (the log keeps only the last turns).
    #[serde(default)]
    pub said: Vec<Saying>,
}

/// What someone said to whom: the act and its content, without the manner of saying it or what prompted it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Saying {
    pub speaker: Ent,
    pub to: Vec<Ent>,
    pub refs: Vec<Ent>,
    pub params: Value,
}

impl Saying {
    pub fn new(speaker: Ent, to: &[Ent], refs: &[Ent], params: &Value) -> Self {
        let mut params = params.clone();
        if let Value::Object(m) = &mut params {
            for k in [
                "purpose",
                "reply_to",
                "re",
                "re_marked",
                "key",
                "cue",
                "intensity",
            ] {
                m.remove(k);
            }
        }
        Saying {
            speaker,
            to: to.to_vec(),
            refs: refs.to_vec(),
            params,
        }
    }
}

impl Conversation {
    pub fn turn(&self, id: u64) -> Option<&Turn> {
        self.log.iter().rev().find(|t| t.id == id)
    }
    pub fn turn_mut(&mut self, id: u64) -> Option<&mut Turn> {
        self.log.iter_mut().rev().find(|t| t.id == id)
    }
    pub fn last_turn(&self) -> Option<&Turn> {
        self.log.last()
    }
    /// Topics by current salience, strongest first.
    pub fn salient(&self, now: Time) -> Vec<(Ent, f32)> {
        let mut v: Vec<(Ent, f32)> = self.topics.iter().map(|t| (t.item, t.at(now))).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }
    pub fn touch_topic(&mut self, item: Ent, by: f32, now: Time) {
        match self.topics.iter_mut().find(|t| t.item == item) {
            Some(t) => {
                t.salience = t.at(now) + by;
                t.at = now;
            }
            None => self.topics.push(Topic {
                item,
                salience: by,
                at: now,
            }),
        }
        self.topics.retain(|t| t.at(now) > 0.02);
        if self.topics.len() > 12 {
            self.topics.sort_by(|a, b| b.at(now).total_cmp(&a.at(now)));
            self.topics.truncate(12);
        }
    }
    /// Recently mentioned entities, most recent first, for pronouns.
    pub fn recent_mentions(&self) -> Vec<Ent> {
        let mut out = Vec::new();
        for t in self.log.iter().rev().take(3) {
            for r in &t.refs {
                if !out.contains(r) {
                    out.push(*r);
                }
            }
        }
        out
    }
}

pub fn conversation(sim: &Sim, c: Ent) -> Option<Conversation> {
    if !sim.is_alive(c) {
        return None;
    }
    c.view(&sim.world).try_cloned::<&Conversation>()
}

/// Every conversation in `place`.
pub fn conversations_at(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Conversation>(|e, c| {
        if c.place == place {
            out.push(Ent::from(e));
        }
    });
    out
}

/// The conversation `who` is part of, if any.
pub fn conversation_of(sim: &Sim, who: Ent) -> Option<Ent> {
    let place = space::place_of(sim, who)?;
    conversations_at(sim, place)
        .into_iter()
        .find(|c| conversation(sim, *c).is_some_and(|c| c.members.contains(&who)))
}

/// The conversation an utterance belongs to: the speaker's, else one of the addressees', else a new one.
/// Joins the speaker and addressees to it.
pub fn join_for(sim: &mut Sim, speaker: Ent, to: &[Ent], place: Ent) -> Ent {
    let now = sim.now();
    let existing = conversations_at(sim, place)
        .into_iter()
        .find(|c| conversation(sim, *c).is_some_and(|c| c.members.contains(&speaker)));
    let existing = existing.or_else(|| {
        conversations_at(sim, place).into_iter().find(|c| {
            conversation(sim, *c).is_some_and(|c| to.iter().any(|t| c.members.contains(t)))
        })
    });
    let c = match existing {
        Some(c) => c,
        None => {
            let e: Ent = sim
                .world
                .entity()
                .set(Conversation {
                    place,
                    started: now,
                    last: now,
                    ..Default::default()
                })
                .into();
            e
        }
    };
    // Someone already in another conversation here moves to this one.
    for who in std::iter::once(speaker).chain(to.iter().copied()) {
        for other in conversations_at(sim, place) {
            if other != c {
                leave(sim, other, who);
            }
        }
    }
    let mut conv = conversation(sim, c).expect("just found or made");
    for who in std::iter::once(speaker).chain(to.iter().copied()) {
        if !conv.members.contains(&who) {
            conv.members.push(who);
        }
    }
    c.view(&sim.world).set(conv);
    c
}

/// Removes `who` from a conversation; a conversation left with one member or none ends.
pub fn leave(sim: &mut Sim, c: Ent, who: Ent) {
    let Some(mut conv) = conversation(sim, c) else {
        return;
    };
    if !conv.members.contains(&who) {
        return;
    }
    conv.members.retain(|m| *m != who);
    let mut cancel = Vec::new();
    conv.expects.retain(|x| {
        let keep = x.from != who && x.asker != who;
        if !keep {
            cancel.push(x.event);
        }
        keep
    });
    for ev in cancel {
        sim.cancel(ev);
    }
    if conv.members.len() < 2 {
        end(sim, c, conv);
    } else {
        c.view(&sim.world).set(conv);
    }
}

/// A conversation is over.
#[derive(Serialize, Clone, Debug)]
pub struct ConversationEnded {
    pub conversation: Ent,
    pub place: Ent,
    pub members: Vec<Ent>,
    /// Everyone who took part at some point.
    pub participants: Vec<Ent>,
    /// Pairs who spoke to each other (speaker, addressee), each once, in the order first spoken.
    pub exchanged: Vec<(Ent, Ent)>,
    pub turns: u32,
    pub started: Time,
    pub ended: Time,
}

pub fn end(sim: &mut Sim, c: Ent, conv: Conversation) {
    for x in &conv.expects {
        sim.cancel(x.event);
    }
    sim.cancel(conv.end_event);
    let mut participants: Vec<Ent> = Vec::new();
    for t in &conv.log {
        for p in std::iter::once(t.speaker).chain(t.heard.iter().copied()) {
            if !participants.contains(&p) {
                participants.push(p);
            }
        }
    }
    for m in &conv.members {
        if !participants.contains(m) {
            participants.push(*m);
        }
    }
    let mut exchanged: Vec<(Ent, Ent)> = Vec::new();
    for t in &conv.log {
        for to in &t.to {
            if *to != t.speaker && !exchanged.contains(&(t.speaker, *to)) {
                exchanged.push((t.speaker, *to));
            }
        }
    }
    let now = sim.now();
    sim.emit(ConversationEnded {
        conversation: c,
        place: conv.place,
        members: conv.members.clone(),
        participants,
        exchanged,
        turns: conv.log.len() as u32,
        started: conv.started,
        ended: now,
    });
    sim.delete(c);
}

/// Ends conversations whose members have all gone quiet.
pub fn on_idle_check(sim: &mut Sim, c: Ent, ev: EventId) {
    let Some(conv) = conversation(sim, c) else {
        return;
    };
    if conv.end_event != ev {
        return;
    }
    if sim.now() >= conv.last + IDLE_END {
        end(sim, c, conv);
    }
}

/// Appends a turn and keeps the log, topics and idle timer current.
pub fn record(
    sim: &mut Sim,
    c: Ent,
    turn: Turn,
    topics: &[Ent],
    idle_kind: worldsim_engine::EventKind,
) {
    let Some(mut conv) = conversation(sim, c) else {
        return;
    };
    let now = sim.now();
    for t in topics {
        conv.touch_topic(*t, 1.0, now);
    }
    let saying = Saying::new(turn.speaker, &turn.to, &turn.refs, &turn.params);
    if !conv.said.contains(&saying) {
        conv.said.push(saying);
    }
    conv.log.push(turn);
    if conv.log.len() > LOG_LEN {
        conv.log.remove(0);
    }
    conv.last = now;
    sim.cancel(conv.end_event);
    conv.end_event = sim.schedule(now + IDLE_END, idle_kind, c, 0);
    c.view(&sim.world).set(conv);
}
