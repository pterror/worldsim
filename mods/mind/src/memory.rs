//! Per-person memory: traces, and the association graph they live in.
//!
//! A person's mind is a set of [`Trace`]s. A trace holds an experience, a statement in a frame or a
//! cultural item ([`Trace::content`], a lexicon node), with its source, confidence, emotional weight and
//! the presentation history ACT-R base-level activation needs.
//!
//! Associations are edges of one directed graph ([`Graph`]) whose nodes are lexicon nodes and this
//! person's traces ([`Ref`]). An edge's weight is the share of its source's outflow it carries, so the
//! weights leaving a node sum to at most 1. That is where the fan effect lives: when an edge is
//! strengthened the node's other edges give up share to it (competition in learning), rather than a
//! `-ln(fan)` penalty at spread time, which would crush every multi-step chain. Co-activation creates plain
//! links; nothing remembers why a link exists, so an association outlives its origin.
//!
//! Storage is compact for the 512 MB target: a trace is 28 bytes, an edge 12, and a mind keeps at most
//! [`MAX_TRACES`] traces and [`MAX_EDGES`] edges, forgetting what is least active when full.

use crate::affect::{Affect, Emotion};
use crate::health::Health;
use crate::lexicon::{Lexicon, Minutes, NodeData, NodeId};
use crate::likes::Attitudes;
use crate::personality::Personality;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Ent, EventId};

/// Graph references with this bit set are traces of the mind holding the graph; others are lexicon nodes.
pub const TRACE_BIT: u32 = 1 << 31;

pub const MAX_TRACES: usize = 640;
pub const MAX_EDGES: usize = 4096;

/// ACT-R base-level decay `d`.
pub const DECAY: f64 = 0.5;
/// Edges weaker than this share of their source's outflow are dropped.
pub const MIN_WEIGHT: f32 = 1.0 / 512.0;

#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct TraceId(pub u32);

/// A node of a person's association graph: a lexicon node or one of their traces.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ref(pub u32);

impl Ref {
    pub fn node(n: NodeId) -> Ref {
        Ref(n.0)
    }
    pub fn trace(t: TraceId) -> Ref {
        Ref(t.0 | TRACE_BIT)
    }
    pub fn as_trace(self) -> Option<TraceId> {
        (self.0 & TRACE_BIT != 0).then_some(TraceId(self.0 & !TRACE_BIT))
    }
    pub fn as_node(self) -> Option<NodeId> {
        (self.0 & TRACE_BIT == 0).then_some(NodeId(self.0))
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Experienced first hand.
    #[default]
    Lived,
    /// Told by someone (`from` is who).
    Told,
    /// Seen or read in a work (`from` is the work).
    Work,
    Dreamed,
    /// Worked out from other traces.
    Inferred,
    /// Imagined or supposed.
    Imagined,
    /// Part of a generated past: lived, but invented when the person came into being.
    Generated,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Source {
    pub kind: SourceKind,
    #[serde(default)]
    pub from: NodeId,
}

impl Source {
    pub const LIVED: Source = Source {
        kind: SourceKind::Lived,
        from: NodeId::NONE,
    };
}

pub mod flags {
    /// Significant enough to survive coarsening into a population (see [`crate::archive`]).
    pub const SALIENT: u8 = 1;
    /// A traumatic memory: intrudes, drives nightmares and avoidance until processed.
    pub const TRAUMA: u8 = 2;
    /// Belongs to a chapter of a generated past and goes with it when the chapter coarsens.
    pub const GENERATED: u8 = 4;
    /// A recurring experience (Sunday dinners at grandma's) rather than one occasion.
    pub const RECURRING: u8 = 8;
}

pub const NO_CHAPTER: u8 = u8::MAX;

/// One memory.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub content: NodeId,
    pub source: Source,
    /// How sure the person is, 0–255.
    pub confidence: u8,
    /// Emotional valence, -127 (awful) to 127 (wonderful).
    pub valence: i8,
    /// Emotional intensity, 0–255.
    pub intensity: u8,
    /// The emotion felt, as an [`Emotion`] index, or 255 for none.
    pub emotion: u8,
    pub flags: u8,
    /// Index of the generated-past chapter this belongs to, or [`NO_CHAPTER`].
    pub chapter: u8,
    /// Presentations (the event itself, recalls, retellings), saturating.
    pub n: u16,
    pub first: Minutes,
    pub last: Minutes,
}

impl Trace {
    pub fn new(content: NodeId, source: Source, now: Minutes) -> Self {
        Trace {
            content,
            source,
            confidence: 255,
            valence: 0,
            intensity: 0,
            emotion: u8::MAX,
            flags: 0,
            chapter: NO_CHAPTER,
            n: 1,
            first: now,
            last: now,
        }
    }
    pub fn feeling(mut self, emotion: Option<Emotion>, valence: f32, intensity: f32) -> Self {
        self.emotion = emotion.map(|e| e as u8).unwrap_or(u8::MAX);
        self.valence = (valence.clamp(-1.0, 1.0) * 127.0).round() as i8;
        self.intensity = (intensity.clamp(0.0, 1.0) * 255.0).round() as u8;
        self
    }
    pub fn intensity_f(&self) -> f32 {
        self.intensity as f32 / 255.0
    }
    pub fn valence_f(&self) -> f32 {
        self.valence as f32 / 127.0
    }
    pub fn confidence_f(&self) -> f32 {
        self.confidence as f32 / 255.0
    }
    pub fn emotion(&self) -> Option<Emotion> {
        Emotion::from_index(self.emotion)
    }
    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
    fn is_free(&self) -> bool {
        self.content.is_none()
    }

    /// ACT-R base-level activation, `ln(Σ t_j^-d)`, by Petrov's (2006) approximation from the first and
    /// last presentation and their count. Emotional memories decay more slowly.
    pub fn base_level(&self, now: Minutes) -> f64 {
        let d = DECAY * (1.0 - 0.4 * self.intensity_f() as f64);
        let t1 = ((now as f64 - self.last as f64) * 60.0).max(30.0);
        let tn = ((now as f64 - self.first as f64) * 60.0).max(t1);
        let mut s = t1.powf(-d);
        if self.n > 1 && tn > t1 {
            s += (self.n - 1) as f64 * (tn.powf(1.0 - d) - t1.powf(1.0 - d))
                / ((1.0 - d) * (tn - t1));
        }
        s.ln()
    }

    /// How much the trace resists forgetting: its base-level activation, with salient and traumatic
    /// memories held much more firmly.
    pub fn retention(&self, now: Minutes) -> f64 {
        let mut r = self.base_level(now) + 2.0 * self.intensity_f() as f64;
        if self.has(flags::SALIENT) {
            r += 4.0;
        }
        if self.has(flags::TRAUMA) {
            r += 6.0;
        }
        r
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Edge {
    from: u32,
    to: u32,
    /// Share of `from`'s outflow, in 1/65535.
    w: u16,
}

fn wq(w: f32) -> u16 {
    (w.clamp(0.0, 1.0) * 65535.0).round() as u16
}
fn wf(w: u16) -> f32 {
    w as f32 / 65535.0
}

/// A directed association graph kept as a sorted edge list: 12 bytes an edge, no per-node allocation.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    edges: Vec<Edge>,
}

impl Graph {
    fn range(&self, from: u32) -> std::ops::Range<usize> {
        let lo = self.edges.partition_point(|e| e.from < from);
        let hi = lo + self.edges[lo..].partition_point(|e| e.from == from);
        lo..hi
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.edges.len()
    }

    pub fn out(&self, from: Ref) -> impl Iterator<Item = (Ref, f32)> + '_ {
        self.edges[self.range(from.0)]
            .iter()
            .map(|e| (Ref(e.to), wf(e.w)))
    }

    #[cfg(test)]
    pub fn weight(&self, from: Ref, to: Ref) -> f32 {
        let r = self.range(from.0);
        self.edges[r.clone()]
            .binary_search_by_key(&to.0, |e| e.to)
            .map(|i| wf(self.edges[r.start + i].w))
            .unwrap_or(0.0)
    }

    #[cfg(test)]
    pub fn outflow(&self, from: Ref) -> f32 {
        self.out(from).map(|(_, w)| w).sum()
    }

    /// Strengthens `from → to` by `amount` of the remaining headroom; the other edges leaving `from`
    /// give up share in proportion so the outflow stays at most 1.
    pub fn strengthen(&mut self, from: Ref, to: Ref, amount: f32) {
        if from == to || amount <= 0.0 {
            return;
        }
        let r = self.range(from.0);
        let pos = self.edges[r.clone()].binary_search_by_key(&to.0, |e| e.to);
        let idx = match pos {
            Ok(i) => r.start + i,
            Err(i) => {
                self.edges.insert(
                    r.start + i,
                    Edge {
                        from: from.0,
                        to: to.0,
                        w: 0,
                    },
                );
                r.start + i
            }
        };
        let old = wf(self.edges[idx].w);
        let new = old + amount.min(1.0) * (1.0 - old);
        self.edges[idx].w = wq(new);
        let r = self.range(from.0);
        let total: f32 = self.edges[r.clone()].iter().map(|e| wf(e.w)).sum();
        if total > 1.0 {
            let others = total - new;
            let scale = if others > 0.0 {
                (1.0 - new) / others
            } else {
                0.0
            };
            for e in &mut self.edges[r] {
                if e.to != to.0 {
                    e.w = wq(wf(e.w) * scale);
                }
            }
        }
        self.drop_weak(from.0);
    }

    /// Strengthens both directions.
    pub fn link(&mut self, a: Ref, b: Ref, amount: f32) {
        self.strengthen(a, b, amount);
        self.strengthen(b, a, amount);
    }


    fn drop_weak(&mut self, from: u32) {
        let min = wq(MIN_WEIGHT);
        let r = self.range(from);
        if self.edges[r.clone()].iter().any(|e| e.w < min) {
            let keep: Vec<Edge> = self.edges[r.clone()]
                .iter()
                .copied()
                .filter(|e| e.w >= min)
                .collect();
            self.edges.splice(r, keep);
        }
    }

    /// Removes every edge from or to `r`.
    pub fn remove(&mut self, r: Ref) {
        self.edges.retain(|e| e.from != r.0 && e.to != r.0);
    }

    /// Drops the weakest edges until at most `max` remain.
    pub fn prune_to(&mut self, max: usize) {
        if self.edges.len() <= max {
            return;
        }
        let mut ws: Vec<u16> = self.edges.iter().map(|e| e.w).collect();
        let cut = self.edges.len() - max;
        let (_, &mut threshold, _) = ws.select_nth_unstable(cut);
        let mut dropped = 0;
        self.edges.retain(|e| {
            if e.w < threshold || (e.w == threshold && dropped < cut) {
                dropped += 1;
                false
            } else {
                true
            }
        });
    }

    pub fn heap_bytes(&self) -> usize {
        self.edges.capacity() * std::mem::size_of::<Edge>()
    }
}

/// Generated-past people by role (`mind:role/grandparent`), each the same abstract node across the
/// person's chapters so the grandmother who cooked is the grandmother who died.
#[derive(Clone, Debug, Default)]
pub struct Cast(pub Vec<(NodeId, NodeId)>);

/// Sleep in progress.
#[derive(Clone, Debug, Default)]
pub struct SleepState {
    pub since: Option<Minutes>,
    pub rem: EventId,
    pub cycles: u8,
    pub nightmares: u8,
    pub last_dream: Option<TraceId>,
}

/// Feelings accumulated over a day, read by the daily update of mental health.
#[derive(Clone, Debug, Default)]
pub struct DayTally {
    pub positive: f32,
    pub negative: f32,
    pub ruminations: u16,
    pub social: u16,
}

/// Everything the mind area keeps for one individual.
pub struct Mind {
    pub key: u64,
    /// The person's own node in the lexicon.
    pub me: NodeId,
    traces: Vec<Trace>,
    free: Vec<u32>,
    pub graph: Graph,
    pub attitudes: Attitudes,
    pub affect: Affect,
    pub health: Health,
    pub personality: Personality,
    /// Chapter entities of the generated past, oldest first.
    pub chapters: Vec<Ent>,
    pub cast: Cast,
    /// People whose shared past (a [`crate::SharedPast`]) is in this mind already.
    pub shared_with: Vec<NodeId>,
    pub sleep: SleepState,
    pub intrusion: EventId,
    pub daily: EventId,
    /// Traces formed since the last sleep: the day's residue dreams draw on.
    pub residue: Vec<TraceId>,
    pub last_social: Minutes,
    pub last_intrusion: Minutes,
    pub day: DayTally,
    /// Trauma held by chapters of the past that are coarse now, so it counts without their traces.
    pub coarse_trauma: f32,
}

impl Mind {
    pub fn new(key: u64, me: NodeId, personality: Personality, now: Minutes) -> Self {
        Mind {
            key,
            me,
            traces: Vec::new(),
            free: Vec::new(),
            graph: Graph::default(),
            attitudes: Attitudes::default(),
            affect: Affect::new(now),
            health: Health::new(now),
            personality,
            chapters: Vec::new(),
            cast: Cast::default(),
            shared_with: Vec::new(),
            sleep: SleepState::default(),
            intrusion: EventId::default(),
            daily: EventId::default(),
            residue: Vec::new(),
            last_social: now,
            last_intrusion: i32::MIN / 2,
            day: DayTally::default(),
            coarse_trauma: 0.0,
        }
    }

    pub fn trace(&self, id: TraceId) -> Option<&Trace> {
        self.traces.get(id.0 as usize).filter(|t| !t.is_free())
    }

    pub fn trace_mut(&mut self, id: TraceId) -> Option<&mut Trace> {
        self.traces.get_mut(id.0 as usize).filter(|t| !t.is_free())
    }

    pub fn traces(&self) -> impl Iterator<Item = (TraceId, &Trace)> {
        self.traces
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.is_free())
            .map(|(i, t)| (TraceId(i as u32), t))
    }

    pub fn trace_count(&self) -> usize {
        self.traces.len() - self.free.len()
    }

    /// The trace holding `content` from a source of the same kind, if any.
    pub fn find(&self, content: NodeId, kind: SourceKind) -> Option<TraceId> {
        self.traces()
            .find(|(_, t)| t.content == content && t.source.kind == kind)
            .map(|(id, _)| id)
    }

    /// Stores a trace and links it into the graph. Holding the same content from the same kind of
    /// source again is a new presentation of the existing trace, not a second trace.
    pub fn add(&mut self, lex: &mut Lexicon, feelings: &[NodeId], t: Trace) -> TraceId {
        if let Some(id) = self.find(t.content, t.source.kind) {
            let old = &mut self.traces[id.0 as usize];
            old.n = old.n.saturating_add(t.n);
            old.last = old.last.max(t.last);
            old.first = old.first.min(t.first);
            old.confidence = old.confidence.max(t.confidence);
            if t.intensity > old.intensity {
                old.intensity = t.intensity;
                old.valence = t.valence;
                old.emotion = t.emotion;
            }
            old.flags |= t.flags;
            let t = *old;
            self.link_parts(lex, feelings, id, &t, 0.25);
            return id;
        }
        lex.retain(t.content);
        if !t.source.from.is_none() {
            lex.retain(t.source.from);
        }
        let id = match self.free.pop() {
            Some(i) => {
                self.traces[i as usize] = t;
                TraceId(i)
            }
            None => {
                self.traces.push(t);
                TraceId(self.traces.len() as u32 - 1)
            }
        };
        self.link_parts(lex, feelings, id, &t, 1.0);
        id
    }

    /// Links a trace to what it is about, and those things to each other: things active together get
    /// linked. Strength grows with emotional intensity and repetition.
    fn link_parts(
        &mut self,
        lex: &Lexicon,
        feelings: &[NodeId],
        id: TraceId,
        t: &Trace,
        scale: f32,
    ) {
        let mut parts: Vec<NodeId> = Vec::with_capacity(6);
        match lex.get(t.content) {
            NodeData::Statement(s) => {
                parts.extend(s.parts());
                if let Some(f) = lex.frame_of(s.frame)
                    && !f.owner.is_none()
                {
                    parts.push(f.owner);
                }
            }
            NodeData::Free => {}
            _ => parts.push(t.content),
        }
        if !t.source.from.is_none() {
            parts.push(t.source.from);
        }
        if let Some(e) = t.emotion()
            && t.intensity > 0
        {
            parts.push(feelings[e as usize]);
        }
        parts.dedup();
        let rep = (1.0 + (t.n as f32).ln()).min(4.0);
        let base = scale * (0.25 + 0.5 * t.intensity_f()) * rep / 2.0;
        let me = Ref::trace(id);
        for &p in &parts {
            self.graph.link(me, Ref::node(p), base.min(0.9));
        }
        for (i, &a) in parts.iter().enumerate() {
            for &b in &parts[i + 1..] {
                self.graph
                    .link(Ref::node(a), Ref::node(b), (base * 0.5).min(0.9));
            }
        }
    }

    /// Re-links a trace's parts after its emotional weight changed.
    pub fn relink(&mut self, lex: &Lexicon, feelings: &[NodeId], id: TraceId, scale: f32) {
        if let Some(t) = self.trace(id).copied() {
            self.link_parts(lex, feelings, id, &t, scale);
        }
    }

    /// A new presentation: recalled, retold, seen again.
    pub fn rehearse(&mut self, id: TraceId, now: Minutes) {
        if let Some(t) = self.trace_mut(id) {
            t.n = t.n.saturating_add(1);
            t.last = t.last.max(now);
        }
    }

    pub fn remove(&mut self, lex: &mut Lexicon, id: TraceId) {
        let Some(t) = self.trace(id).copied() else {
            return;
        };
        self.graph.remove(Ref::trace(id));
        lex.release(t.content);
        if !t.source.from.is_none() {
            lex.release(t.source.from);
        }
        self.traces[id.0 as usize].content = NodeId::NONE;
        self.free.push(id.0);
        self.residue.retain(|r| *r != id);
        if self.sleep.last_dream == Some(id) {
            self.sleep.last_dream = None;
        }
    }

    /// How much a trace resists forgetting ([`Trace::retention`]).
    pub fn retention(&self, id: TraceId, now: Minutes) -> f64 {
        self.trace(id)
            .map(|t| t.retention(now))
            .unwrap_or(f64::NEG_INFINITY)
    }

    /// Forgets until within capacity: lived traces with the lowest retention go first. Generated traces
    /// are never forgotten one by one; their chapter coarsens as a whole (see [`crate::past`]).
    pub fn forget_to_capacity(&mut self, lex: &mut Lexicon, now: Minutes, max_traces: usize) {
        let excess = self.trace_count().saturating_sub(max_traces);
        if excess > 0 {
            let mut candidates: Vec<(f64, TraceId)> = self
                .traces()
                .filter(|(_, t)| !t.has(flags::GENERATED))
                .map(|(id, _)| (self.retention(id, now), id))
                .collect();
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, id) in candidates.into_iter().take(excess) {
                self.remove(lex, id);
            }
        }
        self.graph.prune_to(MAX_EDGES);
    }

    /// Forgets lived traces whose activation has fallen below `threshold` and that are not salient.
    pub fn forget_below(&mut self, lex: &mut Lexicon, now: Minutes, threshold: f64) -> usize {
        let gone: Vec<TraceId> = self
            .traces()
            .filter(|(_, t)| {
                !t.has(flags::GENERATED | flags::SALIENT | flags::TRAUMA)
                    && t.base_level(now) + 2.0 * (t.intensity_f() as f64) < threshold
            })
            .map(|(id, _)| id)
            .collect();
        for &id in &gone {
            self.remove(lex, id);
        }
        gone.len()
    }

    /// Recomputes trauma severity from traumatic traces and coarse chapters.
    pub fn refresh_trauma(&mut self) {
        let fine: f32 = self
            .traces()
            .filter(|(_, t)| t.has(flags::TRAUMA))
            .map(|(_, t)| t.intensity_f() * 0.5)
            .sum();
        self.health.trauma = (fine + self.coarse_trauma).min(1.0);
    }

    /// Approximate heap use, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.traces.capacity() * std::mem::size_of::<Trace>()
            + self.free.capacity() * 4
            + self.graph.heap_bytes()
            + self.attitudes.heap_bytes()
            + self.chapters.capacity() * 8
            + self.cast.0.capacity() * 8
            + self.residue.capacity() * 4
            + self.health.heap_bytes()
    }

    /// Releases everything this mind holds in the lexicon.
    pub fn release_all(&mut self, lex: &mut Lexicon) {
        let ids: Vec<TraceId> = self.traces().map(|(id, _)| id).collect();
        for id in ids {
            self.remove(lex, id);
        }
    }
}

pub fn minutes(t: worldsim_engine::Time) -> Minutes {
    t.0.div_euclid(60_000)
        .clamp(i32::MIN as i64 + 1, i32::MAX as i64) as Minutes
}

pub fn time_of(m: Minutes) -> worldsim_engine::Time {
    worldsim_engine::Time(m as i64 * 60_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_is_compact() {
        assert!(std::mem::size_of::<Trace>() <= 28);
        assert_eq!(std::mem::size_of::<Edge>(), 12);
    }

    #[test]
    fn base_level_falls_with_time_and_rises_with_practice() {
        let now = 1_000_000;
        let mut t = Trace::new(NodeId(5), Source::LIVED, now - 60);
        let fresh = t.base_level(now);
        let old = t.base_level(now + 60 * 24 * 30);
        assert!(fresh > old);
        t.n = 30;
        t.first = now - 60 * 24 * 365;
        assert!(t.base_level(now + 60 * 24 * 30) > old);
        let calm = t.base_level(now + 60 * 24 * 365 * 5);
        let emotional = t
            .feeling(None, -1.0, 1.0)
            .base_level(now + 60 * 24 * 365 * 5);
        assert!(emotional > calm);
    }

    #[test]
    fn strengthening_one_edge_takes_share_from_the_others() {
        let mut g = Graph::default();
        let (a, b, c) = (Ref(1), Ref(2), Ref(3));
        g.strengthen(a, b, 0.8);
        g.strengthen(a, c, 0.8);
        assert!(g.outflow(a) <= 1.0 + 1e-3);
        assert!(g.weight(a, c) > g.weight(a, b));
        for i in 10..200 {
            g.strengthen(a, Ref(i), 0.3);
        }
        assert!(g.outflow(a) <= 1.0 + 1e-3);
        assert!(g.weight(a, b) < 0.05, "a wide fan dilutes each edge");
    }

    #[test]
    fn pruning_keeps_the_strongest() {
        let mut g = Graph::default();
        for i in 0..100u32 {
            g.strengthen(Ref(1000 + i), Ref(1), (i + 1) as f32 / 100.0);
        }
        g.prune_to(10);
        assert_eq!(g.len(), 10);
        assert!(g.weight(Ref(1099), Ref(1)) > 0.9);
        assert_eq!(g.weight(Ref(1000), Ref(1)), 0.0);
    }
}
