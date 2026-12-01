//! Likes and dislikes, as one general mechanism for anything: foods, people, places, activities, media.
//!
//! How much a person likes something comes from three sources, read together by [`crate::liking`]:
//!
//! 1. **Innate taste** for features. Things carry features (`mind:Features`, inherited from their kind:
//!    a food is `mind:taste/sweet`, a song `mind:genre/pop`), and data describes how tastes for each
//!    feature are distributed in people (`mind:Taste`). A person's taste for a feature is drawn from a
//!    stream keyed by who they are and the feature, shifted by openness and age.
//! 2. **Learned attitude**, per node: evaluative conditioning. Whenever something is part of an
//!    experience with feeling, the person's attitude towards it moves towards that feeling. A
//!    grandmother's cooking makes home cooking liked; a bad night out at a bar makes that bar disliked.
//! 3. **Familiarity**: mere exposure makes things a little more liked.
//!
//! Depression blunts liking (anhedonia). Other mods read liking through [`crate::liking`] and feed it
//! through experiences ([`crate::experience`]), never by writing attitudes directly.

use crate::lexicon::NodeId;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};

/// What a thing is like, on kinds (inherited by instances) or on things themselves. Each entry is a
/// feature concept (`mind:taste/sweet`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Features {
    pub list: Vec<String>,
}

/// How tastes for a feature are distributed among people. On a def; setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Taste {
    pub feature: String,
    /// Mean taste, -1 (disliked by most) to 1 (liked by most).
    #[serde(default)]
    pub mean: f32,
    /// Spread between people.
    #[serde(default = "default_sd")]
    pub sd: f32,
    /// Shift per standard deviation of openness (adventurous foods, unusual music).
    #[serde(default)]
    pub openness: f32,
    /// Shift for children under 13 (sweetness, bitterness).
    #[serde(default)]
    pub child: f32,
}

fn default_sd() -> f32 {
    0.4
}

/// A learned attitude: `value` from -127 (hated) to 127 (loved), `exposure` a saturating count of
/// encounters.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Attitude {
    pub value: i8,
    pub exposure: u8,
}

impl Attitude {
    pub fn value_f(&self) -> f32 {
        self.value as f32 / 127.0
    }
    /// The mere-exposure effect: a small, saturating gain in liking with familiarity.
    pub fn familiarity(&self) -> f32 {
        0.12 * (1.0 - (-(self.exposure as f32) / 8.0).exp())
    }
}

/// A person's learned attitudes, sorted by node: 6 bytes each.
#[derive(Clone, Debug, Default)]
pub struct Attitudes(Vec<(NodeId, Attitude)>);

/// At most this many attitudes are kept; the weakest and least familiar are forgotten first.
pub const MAX_ATTITUDES: usize = 512;

impl Attitudes {
    pub fn get(&self, n: NodeId) -> Option<Attitude> {
        self.0
            .binary_search_by_key(&n, |(k, _)| *k)
            .ok()
            .map(|i| self.0[i].1)
    }

    fn entry(&mut self, n: NodeId) -> &mut Attitude {
        let i = match self.0.binary_search_by_key(&n, |(k, _)| *k) {
            Ok(i) => i,
            Err(i) => {
                self.0.insert(i, (n, Attitude::default()));
                i
            }
        };
        &mut self.0[i].1
    }

    /// Moves the attitude towards `valence` (-1–1) by `rate` (0–1).
    pub fn learn(&mut self, n: NodeId, valence: f32, rate: f32) {
        if n.is_none() || rate <= 0.0 {
            return;
        }
        let a = self.entry(n);
        let cur = a.value_f();
        let new = cur + (valence.clamp(-1.0, 1.0) - cur) * rate.clamp(0.0, 1.0);
        a.value = (new * 127.0).round().clamp(-127.0, 127.0) as i8;
        self.trim();
    }

    pub fn expose(&mut self, n: NodeId) {
        if n.is_none() {
            return;
        }
        let a = self.entry(n);
        a.exposure = a.exposure.saturating_add(1);
        self.trim();
    }

    pub fn set(&mut self, n: NodeId, a: Attitude) {
        *self.entry(n) = a;
    }

    fn trim(&mut self) {
        if self.0.len() <= MAX_ATTITUDES {
            return;
        }
        let weakest = self
            .0
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, a))| (a.value.unsigned_abs() as u16) * 4 + a.exposure as u16)
            .map(|(i, _)| i);
        if let Some(i) = weakest {
            self.0.remove(i);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, Attitude)> + '_ {
        self.0.iter().copied()
    }

    pub fn heap_bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<(NodeId, Attitude)>()
    }
}

/// A person's innate taste for one feature, -1 to 1.
pub fn innate(taste: &Taste, person_key: u64, seed: u64, openness: f32, child: bool) -> f32 {
    let mut rng = worldsim_base::rng::Rng::keyed(
        seed,
        &[person_key, crate::lexicon::fnv(taste.feature.as_bytes())],
    );
    let z = rng.normal().clamp(-2.5, 2.5) as f32;
    (taste.mean + taste.sd * z + taste.openness * openness + if child { taste.child } else { 0.0 })
        .clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attitudes_learn_towards_feeling() {
        let mut a = Attitudes::default();
        let n = NodeId(3);
        for _ in 0..10 {
            a.learn(n, 1.0, 0.3);
        }
        assert!(a.get(n).unwrap().value_f() > 0.9);
        a.learn(n, -1.0, 0.5);
        assert!(a.get(n).unwrap().value_f() < 0.5);
    }

    #[test]
    fn attitudes_stay_bounded() {
        let mut a = Attitudes::default();
        for i in 1..2000 {
            a.expose(NodeId(i));
        }
        assert!(a.iter().count() <= MAX_ATTITUDES);
    }
}
