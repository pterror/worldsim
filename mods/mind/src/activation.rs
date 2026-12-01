//! Activation dynamics: spreading activation over a person's graph and ACT-R retrieval.
//!
//! Whatever is present or active is a cue. Cues compete for a fixed attention budget ([`ATTENTION`]),
//! shared in proportion to their salience: alone with a song, the song gets all of it; at a party it gets
//! a sliver, so the breakup it is tied to hits less hard. Activation then spreads over several steps,
//! each edge carrying its share of its source's activation. Personal edges come first; the share of a
//! node's outflow a person has not claimed with their own associations goes along the culture's shared
//! associations. Because minds are densely linked, triggers reach what matters in a few strong steps,
//! and long chains stay weak.
//!
//! A trace's activation is its base-level activation plus what spreads to it, plus a term for its
//! emotional weight: `A = B + G·spread + E·intensity`, retrieved when above a threshold, with logistic
//! noise.

use crate::lexicon::{Minutes, NodeId};
use crate::memory::{Graph, Mind, Ref, TraceId};
use std::collections::HashMap;

/// Total source activation shared by all cues (ACT-R `W`).
pub const ATTENTION: f32 = 1.0;
pub const STEPS: usize = 3;
/// Loss per step on top of edge shares, so long paths stay weak.
pub const STEP_DECAY: f32 = 0.8;
/// Activation below this is not spread further.
pub const MIN_CARRY: f32 = 0.002;
/// Weight of spread activation in a trace's activation (ACT-R `S`, scaled to shares).
pub const SPREAD_GAIN: f64 = 8.0;
pub const EMOTION_GAIN: f64 = 1.5;
/// Activation at which a trace is retrievable when searched for.
pub const RECALL_THRESHOLD: f64 = -4.5;
/// Activation at which a trace comes to mind unbidden.
pub const INTRUSION_THRESHOLD: f64 = -2.0;
/// Logistic noise scale `s`.
pub const NOISE: f64 = 0.3;

/// Something present or active that activation spreads from.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Cue {
    pub node: NodeId,
    /// How much it draws attention, relative to the other cues.
    pub salience: f32,
}

impl Cue {
    pub fn new(node: NodeId, salience: f32) -> Self {
        Cue { node, salience }
    }
}

/// Shares the attention budget among the cues in proportion to salience.
pub fn sources(cues: &[Cue], extra: &[(Ref, f32)]) -> Vec<(Ref, f32)> {
    let mut out: Vec<(Ref, f32)> = cues
        .iter()
        .filter(|c| !c.node.is_none() && c.salience > 0.0)
        .map(|c| (Ref::node(c.node), c.salience))
        .chain(extra.iter().copied().filter(|(_, s)| *s > 0.0))
        .collect();
    let total: f32 = out.iter().map(|(_, s)| s).sum();
    if total > 0.0 {
        for (_, s) in &mut out {
            *s *= ATTENTION / total;
        }
    }
    out
}

/// Spreads activation from `sources` for [`STEPS`] steps. Returns the activation every reached node
/// received (sources included).
pub fn spread(personal: &Graph, shared: &Graph, sources: &[(Ref, f32)]) -> HashMap<Ref, f32> {
    let mut acc: HashMap<Ref, f32> = HashMap::with_capacity(256);
    let mut frontier: HashMap<Ref, f32> = HashMap::new();
    for &(r, a) in sources {
        *acc.entry(r).or_default() += a;
        *frontier.entry(r).or_default() += a;
    }
    for _ in 0..STEPS {
        let mut next: HashMap<Ref, f32> = HashMap::with_capacity(frontier.len() * 8);
        for (&from, &a) in &frontier {
            if a < MIN_CARRY {
                continue;
            }
            let mut claimed = 0.0;
            for (to, w) in personal.out(from) {
                claimed += w;
                *next.entry(to).or_default() += a * w * STEP_DECAY;
            }
            let left = (1.0 - claimed).max(0.0);
            if left > 0.0 && from.as_node().is_some() {
                for (to, w) in shared.out(from) {
                    *next.entry(to).or_default() += a * w * left * STEP_DECAY;
                }
            }
        }
        for (&r, &a) in &next {
            *acc.entry(r).or_default() += a;
        }
        frontier = next;
    }
    acc
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Activation {
    pub trace: TraceId,
    pub activation: f64,
    /// The part of `activation` that spread from cues.
    pub spread: f32,
}

/// Activation of one trace given the spread map.
pub fn trace_activation(mind: &Mind, id: TraceId, now: Minutes, spread: &HashMap<Ref, f32>) -> f64 {
    let Some(t) = mind.trace(id) else {
        return f64::NEG_INFINITY;
    };
    let s = spread.get(&Ref::trace(id)).copied().unwrap_or(0.0);
    t.base_level(now) + SPREAD_GAIN * s as f64 + EMOTION_GAIN * t.intensity_f() as f64
}

/// Traces reached by the spread, most active first, with activation of at least `min`.
pub fn rank(mind: &Mind, now: Minutes, spread: &HashMap<Ref, f32>, min: f64) -> Vec<Activation> {
    let mut out: Vec<Activation> = spread
        .iter()
        .filter_map(|(r, &s)| {
            let id = r.as_trace()?;
            let a = trace_activation(mind, id, now, spread);
            (a >= min).then_some(Activation {
                trace: id,
                activation: a,
                spread: s,
            })
        })
        .collect();
    out.sort_by(|a, b| b.activation.total_cmp(&a.activation));
    out
}

/// Every trace's activation without cues, most active first: what is on someone's mind anyway.
pub fn rank_all(mind: &Mind, now: Minutes, limit: usize) -> Vec<Activation> {
    let mut out: Vec<Activation> = mind
        .traces()
        .map(|(id, t)| Activation {
            trace: id,
            activation: t.base_level(now) + EMOTION_GAIN * t.intensity_f() as f64,
            spread: 0.0,
        })
        .collect();
    out.sort_by(|a, b| b.activation.total_cmp(&a.activation));
    out.truncate(limit);
    out
}

/// Probability of retrieval above `threshold` with logistic noise.
pub fn retrieval_probability(activation: f64, threshold: f64) -> f64 {
    1.0 / (1.0 + (-(activation - threshold) / NOISE).exp())
}

/// Logistic noise for one retrieval attempt, from a uniform draw in (0, 1).
pub fn noise(u: f64) -> f64 {
    let u = u.clamp(1e-9, 1.0 - 1e-9);
    NOISE * (u / (1.0 - u)).ln()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreading_follows_strong_chains_and_fades_on_long_ones() {
        let mut g = Graph::default();
        let n = |i: u32| Ref(i);
        g.strengthen(n(1), n(2), 0.6);
        g.strengthen(n(2), n(3), 0.6);
        g.strengthen(n(3), n(4), 0.6);
        let shared = Graph::default();
        let s = spread(&g, &shared, &sources(&[Cue::new(NodeId(1), 1.0)], &[]));
        assert!(s[&n(2)] > s[&n(3)]);
        assert!(s[&n(3)] > s[&n(4)]);
        assert!(s[&n(4)] < 0.15);
    }

    #[test]
    fn many_cues_dilute_each() {
        let mut g = Graph::default();
        g.strengthen(Ref(1), Ref(100), 0.8);
        let shared = Graph::default();
        let alone = spread(&g, &shared, &sources(&[Cue::new(NodeId(1), 1.0)], &[]));
        let crowd: Vec<Cue> = (1..12).map(|i| Cue::new(NodeId(i), 1.0)).collect();
        let party = spread(&g, &shared, &sources(&crowd, &[]));
        assert!(party[&Ref(100)] < alone[&Ref(100)] / 5.0);
    }

    #[test]
    fn shared_associations_carry_what_personal_ones_leave() {
        let mut personal = Graph::default();
        let mut shared = Graph::default();
        shared.strengthen(Ref(1), Ref(2), 0.5);
        let s = spread(
            &personal,
            &shared,
            &sources(&[Cue::new(NodeId(1), 1.0)], &[]),
        );
        let before = s[&Ref(2)];
        personal.strengthen(Ref(1), Ref(3), 0.9);
        let s = spread(
            &personal,
            &shared,
            &sources(&[Cue::new(NodeId(1), 1.0)], &[]),
        );
        assert!(s[&Ref(2)] < before / 5.0);
    }
}
