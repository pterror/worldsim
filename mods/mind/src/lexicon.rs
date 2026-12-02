//! The world-wide table of things that can be thought about: items, concepts, cultural items, frames and
//! statements. Minds refer to these by [`NodeId`]; what a person knows or believes is their traces
//! ([`crate::memory`]), never the lexicon itself.
//!
//! Identity never comes from display text. Entities are keyed by what makes them the same across
//! resolution changes (their def id, or for population members their population, cohort and slot), so a
//! person coarsened away and refined again is the same node. Frames and statements are interned, so a
//! statement perceived by twenty people exists once. Statements are reference-counted by the traces and
//! archives that hold them and freed when nobody does.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use worldsim_engine::Ent;

#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const NONE: NodeId = NodeId(0);
    /// The frame of what is actually the case.
    pub const REALITY: NodeId = NodeId(1);
    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

/// Where a statement holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKind {
    Reality,
    /// Inside a work; `owner` is the work.
    Fiction,
    /// Supposed for the sake of argument; `owner` is whoever supposes it, if anyone.
    Hypothetical,
    /// Inside a dream; `owner` is the dreamer.
    Dream,
    /// What `owner` believes.
    Belief,
    /// What `owner` claims, whatever they believe.
    Claim,
}

/// A frame. Frames nest through `within`: "I think Sam believes the show ends badly" is the statement in
/// `Fiction(show)` within `Belief(Sam)`; the "I think" is the thinker's trace and its confidence.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Frame {
    pub kind: FrameKind,
    #[serde(default)]
    pub owner: NodeId,
    #[serde(default)]
    pub within: NodeId,
}

/// Minutes since 1970-01-01 UTC. Memory does not need finer time, and this halves its size.
pub type Minutes = i32;
pub const NO_TIME: Minutes = i32::MIN;

/// Something related to something else, in a frame: "Mia went to Jake's party". `pred` is a concept
/// (an action id, a speech act, a relation such as `mind:rel/likes`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Statement {
    pub subj: NodeId,
    pub pred: NodeId,
    #[serde(default)]
    pub obj: NodeId,
    pub frame: NodeId,
    #[serde(default = "no_time")]
    pub when: Minutes,
    #[serde(default)]
    pub place: NodeId,
    /// "Mia did not go to the party."
    #[serde(default)]
    pub negated: bool,
}

fn no_time() -> Minutes {
    NO_TIME
}

impl Statement {
    pub fn new(subj: NodeId, pred: NodeId, obj: NodeId) -> Self {
        Statement {
            subj,
            pred,
            obj,
            frame: NodeId::REALITY,
            when: NO_TIME,
            place: NodeId::NONE,
            negated: false,
        }
    }
    pub fn in_frame(mut self, frame: NodeId) -> Self {
        self.frame = frame;
        self
    }
    pub fn at(mut self, when: Minutes, place: NodeId) -> Self {
        self.when = when;
        self.place = place;
        self
    }
    /// The items a statement relates, which its traces link to.
    pub fn parts(&self) -> impl Iterator<Item = NodeId> {
        [self.subj, self.pred, self.obj, self.place]
            .into_iter()
            .filter(|n| !n.is_none())
    }
}

/// A word, phrase, meme, joke, song or work. Cultural items are items like any other: they have a form,
/// links to what they mean or came from, and the item they derive from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cultural {
    /// A concept naming the kind (`mind:culture/slang`, `mind:culture/song`, `mind:culture/work`).
    pub kind: NodeId,
    /// The form itself ("lmao", "the goose"): the content of the item, not a label for it.
    pub form: String,
    #[serde(default)]
    pub meaning: Vec<NodeId>,
    #[serde(default)]
    pub derived_from: NodeId,
    /// For a work: the fiction frame its content is in.
    #[serde(default)]
    pub content: NodeId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeData {
    Free,
    /// A world entity. `ent` is [`Ent::NONE`] while it does not exist as one (a person folded into a
    /// population); the node, and memories of it, stay.
    Entity {
        key: u64,
        ent: Ent,
    },
    /// A concept named by a namespaced string: an action, a speech act, a relation, a smell, a feeling.
    Concept {
        name: Box<str>,
        sexual: bool,
    },
    /// A thing that exists only in minds: a childhood friend who never appears in the world, a life
    /// chapter. `label` is for display only.
    Abstract {
        key: u64,
        class: NodeId,
        label: Box<str>,
    },
    Cultural(Box<Cultural>),
    Frame(Frame),
    Statement(Statement),
}

#[derive(Clone, Serialize, Deserialize)]
struct Slot {
    data: NodeData,
    /// Traces and archives holding this node, for statements. Other nodes are kept for good.
    refs: u32,
}

/// The lexicon, part of the mind mod's state.
#[derive(Clone)]
pub struct Lexicon {
    slots: Vec<Slot>,
    free: Vec<u32>,
    concepts: HashMap<Box<str>, NodeId>,
    by_key: HashMap<u64, NodeId>,
    by_ent: HashMap<Ent, NodeId>,
    abstracts: HashMap<u64, NodeId>,
    cultural_keys: HashMap<u64, NodeId>,
    frames: HashMap<Frame, NodeId>,
    statements: HashMap<Statement, NodeId>,
}

/// How a lexicon is saved: its slots, and the entity bindings and cultural keys, which the slots do not
/// hold. The other indexes are rebuilt from the slots.
#[derive(Serialize)]
struct Saved<'a> {
    slots: &'a [Slot],
    free: &'a [u32],
    by_ent: Vec<(Ent, NodeId)>,
    cultural_keys: Vec<(u64, NodeId)>,
}

#[derive(Deserialize)]
struct Loaded {
    slots: Vec<Slot>,
    free: Vec<u32>,
    by_ent: Vec<(Ent, NodeId)>,
    cultural_keys: Vec<(u64, NodeId)>,
}

impl Serialize for Lexicon {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Saved {
            slots: &self.slots,
            free: &self.free,
            by_ent: self.by_ent.iter().map(|(e, n)| (*e, *n)).collect(),
            cultural_keys: self.cultural_keys.iter().map(|(k, n)| (*k, *n)).collect(),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Lexicon {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let l = Loaded::deserialize(d)?;
        let mut lex = Lexicon {
            slots: l.slots,
            free: l.free,
            concepts: HashMap::new(),
            by_key: HashMap::new(),
            by_ent: l.by_ent.into_iter().collect(),
            abstracts: HashMap::new(),
            cultural_keys: l.cultural_keys.into_iter().collect(),
            frames: HashMap::new(),
            statements: HashMap::new(),
        };
        for (i, slot) in lex.slots.iter().enumerate() {
            let id = NodeId(i as u32);
            match &slot.data {
                NodeData::Free | NodeData::Cultural(_) => {}
                NodeData::Entity { key, .. } => {
                    lex.by_key.insert(*key, id);
                }
                NodeData::Concept { name, .. } => {
                    lex.concepts.insert(name.clone(), id);
                }
                NodeData::Abstract { key, .. } => {
                    lex.abstracts.insert(*key, id);
                }
                NodeData::Frame(f) => {
                    lex.frames.insert(*f, id);
                }
                NodeData::Statement(s) => {
                    lex.statements.insert(*s, id);
                }
            }
        }
        Ok(lex)
    }
}

impl Default for Lexicon {
    fn default() -> Self {
        let mut l = Lexicon {
            slots: vec![Slot {
                data: NodeData::Free,
                refs: 0,
            }],
            free: Vec::new(),
            concepts: HashMap::new(),
            by_key: HashMap::new(),
            by_ent: HashMap::new(),
            abstracts: HashMap::new(),
            cultural_keys: HashMap::new(),
            frames: HashMap::new(),
            statements: HashMap::new(),
        };
        let reality = l.frame(Frame {
            kind: FrameKind::Reality,
            owner: NodeId::NONE,
            within: NodeId::NONE,
        });
        debug_assert_eq!(reality, NodeId::REALITY);
        l
    }
}

impl Lexicon {
    fn alloc(&mut self, data: NodeData) -> NodeId {
        let slot = Slot { data, refs: 0 };
        match self.free.pop() {
            Some(i) => {
                self.slots[i as usize] = slot;
                NodeId(i)
            }
            None => {
                let id = self.slots.len() as u32;
                assert!(id < crate::memory::TRACE_BIT, "lexicon full");
                self.slots.push(slot);
                NodeId(id)
            }
        }
    }

    pub fn get(&self, id: NodeId) -> &NodeData {
        self.slots
            .get(id.0 as usize)
            .map(|s| &s.data)
            .unwrap_or(&NodeData::Free)
    }

    pub fn len(&self) -> usize {
        self.slots.len() - self.free.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn concept(&mut self, name: &str) -> NodeId {
        if let Some(&id) = self.concepts.get(name) {
            return id;
        }
        let id = self.alloc(NodeData::Concept {
            name: name.into(),
            sexual: false,
        });
        self.concepts.insert(name.into(), id);
        id
    }

    pub fn find_concept(&self, name: &str) -> Option<NodeId> {
        self.concepts.get(name).copied()
    }

    /// Marks a concept as sexual: statements with it as predicate never involve minors.
    pub fn mark_sexual(&mut self, id: NodeId) {
        if let Some(Slot {
            data: NodeData::Concept { sexual, .. },
            ..
        }) = self.slots.get_mut(id.0 as usize)
        {
            *sexual = true;
        }
    }

    pub fn is_sexual(&self, id: NodeId) -> bool {
        matches!(self.get(id), NodeData::Concept { sexual: true, .. })
    }

    pub fn concept_name(&self, id: NodeId) -> Option<&str> {
        match self.get(id) {
            NodeData::Concept { name, .. } => Some(name),
            _ => None,
        }
    }

    /// The node for an entity with stable key `key`, bound to `ent` (which may be [`Ent::NONE`]).
    pub fn entity(&mut self, key: u64, ent: Ent) -> NodeId {
        let id = match self.by_key.get(&key) {
            Some(&id) => id,
            None => {
                let id = self.alloc(NodeData::Entity {
                    key,
                    ent: Ent::NONE,
                });
                self.by_key.insert(key, id);
                id
            }
        };
        if !ent.is_none() {
            self.bind(id, ent);
        }
        id
    }

    fn bind(&mut self, id: NodeId, ent: Ent) {
        if let NodeData::Entity { ent: bound, .. } = &mut self.slots[id.0 as usize].data {
            if *bound != ent {
                if !bound.is_none() {
                    self.by_ent.remove(bound);
                }
                *bound = ent;
            }
            self.by_ent.insert(ent, id);
        }
    }

    /// Makes `ent` stand for `id`, a node that is not an entity node (the def entity of a data-defined
    /// cultural item stands for the item).
    pub fn alias(&mut self, ent: Ent, id: NodeId) {
        self.by_ent.insert(ent, id);
    }

    /// Forgets which entity a node is bound to; the node stays.
    pub fn unbind(&mut self, ent: Ent) {
        if let Some(id) = self.by_ent.remove(&ent)
            && let NodeData::Entity { ent: bound, .. } = &mut self.slots[id.0 as usize].data
        {
            *bound = Ent::NONE;
        }
    }

    pub fn node_of_ent(&self, ent: Ent) -> Option<NodeId> {
        self.by_ent.get(&ent).copied()
    }

    pub fn node_of_key(&self, key: u64) -> Option<NodeId> {
        self.by_key.get(&key).copied()
    }

    /// The entity a node stands for, if it exists as one now.
    pub fn ent_of(&self, id: NodeId) -> Option<Ent> {
        match self.get(id) {
            NodeData::Entity { ent, .. } if !ent.is_none() => Some(*ent),
            _ => None,
        }
    }

    pub fn abstract_node(&mut self, key: u64, class: NodeId, label: &str) -> NodeId {
        if let Some(&id) = self.abstracts.get(&key) {
            return id;
        }
        let id = self.alloc(NodeData::Abstract {
            key,
            class,
            label: label.into(),
        });
        self.abstracts.insert(key, id);
        id
    }

    /// A cultural item. With a key, the same key always gives the same item (data-defined items, items
    /// regenerated from a seed); without one, every call makes a new item (a new in-joke).
    pub fn cultural(&mut self, item: Cultural, key: Option<u64>) -> NodeId {
        if let Some(k) = key
            && let Some(&id) = self.cultural_keys.get(&k)
        {
            return id;
        }
        let id = self.alloc(NodeData::Cultural(Box::new(item)));
        if let Some(k) = key {
            self.cultural_keys.insert(k, id);
        }
        id
    }

    pub fn cultural_of(&self, id: NodeId) -> Option<&Cultural> {
        match self.get(id) {
            NodeData::Cultural(c) => Some(c),
            _ => None,
        }
    }

    pub fn set_work_content(&mut self, work: NodeId, frame: NodeId) {
        if let Some(Slot {
            data: NodeData::Cultural(c),
            ..
        }) = self.slots.get_mut(work.0 as usize)
        {
            c.content = frame;
        }
    }

    pub fn frame(&mut self, f: Frame) -> NodeId {
        if let Some(&id) = self.frames.get(&f) {
            return id;
        }
        let id = self.alloc(NodeData::Frame(f));
        self.frames.insert(f, id);
        id
    }

    pub fn frame_of(&self, id: NodeId) -> Option<Frame> {
        match self.get(id) {
            NodeData::Frame(f) => Some(*f),
            _ => None,
        }
    }

    /// The frames from `frame` outwards, innermost first.
    pub fn frame_chain(&self, frame: NodeId) -> Vec<Frame> {
        let mut out = Vec::new();
        let mut cur = frame;
        for _ in 0..16 {
            let Some(f) = self.frame_of(cur) else { break };
            out.push(f);
            if f.within.is_none() {
                break;
            }
            cur = f.within;
        }
        out
    }

    /// Interns a statement. Callers that keep it call [`Lexicon::retain`].
    pub fn statement(&mut self, s: Statement) -> NodeId {
        if let Some(&id) = self.statements.get(&s) {
            return id;
        }
        let id = self.alloc(NodeData::Statement(s));
        self.statements.insert(s, id);
        id
    }

    pub fn statement_of(&self, id: NodeId) -> Option<Statement> {
        match self.get(id) {
            NodeData::Statement(s) => Some(*s),
            _ => None,
        }
    }

    pub fn find_statement(&self, s: &Statement) -> Option<NodeId> {
        self.statements.get(s).copied()
    }

    pub fn retain(&mut self, id: NodeId) {
        if let Some(s) = self.slots.get_mut(id.0 as usize) {
            s.refs += 1;
        }
    }

    /// Drops a hold on a node. A statement nobody holds is freed.
    pub fn release(&mut self, id: NodeId) {
        let Some(slot) = self.slots.get_mut(id.0 as usize) else {
            return;
        };
        slot.refs = slot.refs.saturating_sub(1);
        if slot.refs == 0
            && let NodeData::Statement(s) = slot.data
        {
            slot.data = NodeData::Free;
            self.statements.remove(&s);
            self.free.push(id.0);
        }
    }

    /// Frees a statement that was interned but never retained.
    pub fn drop_if_unheld(&mut self, id: NodeId) {
        if self
            .slots
            .get(id.0 as usize)
            .is_some_and(|s| s.refs == 0 && matches!(s.data, NodeData::Statement(_)))
        {
            self.retain(id);
            self.release(id);
        }
    }

    pub fn refs(&self, id: NodeId) -> u32 {
        self.slots.get(id.0 as usize).map(|s| s.refs).unwrap_or(0)
    }

    /// Approximate heap use, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.slots.capacity() * std::mem::size_of::<Slot>()
            + (self.statements.capacity() + self.frames.capacity())
                * (std::mem::size_of::<Statement>() + 8)
            + (self.by_key.capacity() + self.by_ent.capacity() + self.abstracts.capacity()) * 24
    }
}

/// FNV-1a over bytes: stable keys from def ids and names that do not depend on entity ids.
pub fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ *b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Mixes several keys into one.
pub fn key_of(parts: &[u64]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for &p in parts {
        h ^= p;
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
    }
    h
}
