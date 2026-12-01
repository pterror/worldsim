//! Personality: the Big Five traits, stable over a life.
//!
//! Traits are standard scores clamped to [-2.5, 2.5], drawn from a stream keyed by who the person is, so
//! a person regenerated from a population has the same personality. They shape everything else in the
//! mind: how strongly events are felt (neuroticism), baseline mood (extraversion, neuroticism), how
//! sociable choices are (extraversion, agreeableness), how readily feelings are managed
//! (conscientiousness), and how wide-ranging tastes and dreams are (openness).

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::rng::Rng;

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Personality {
    pub openness: f32,
    pub conscientiousness: f32,
    pub extraversion: f32,
    pub agreeableness: f32,
    pub neuroticism: f32,
}

impl Personality {
    /// Draws a personality. The traits are mildly correlated as in population studies (neuroticism
    /// against conscientiousness and extraversion).
    pub fn generate(rng: &mut Rng) -> Self {
        let z = |rng: &mut Rng| rng.normal().clamp(-2.5, 2.5) as f32;
        let neuroticism = z(rng);
        Personality {
            openness: z(rng),
            conscientiousness: (z(rng) - 0.25 * neuroticism).clamp(-2.5, 2.5),
            extraversion: (z(rng) - 0.2 * neuroticism).clamp(-2.5, 2.5),
            agreeableness: z(rng),
            neuroticism,
        }
    }

    /// Mood a person drifts back to, before mental health shifts it.
    pub fn mood_baseline(&self) -> f32 {
        (0.1 + 0.08 * self.extraversion - 0.1 * self.neuroticism).clamp(-0.5, 0.5)
    }

    pub fn arousal_baseline(&self) -> f32 {
        (0.2 + 0.04 * self.extraversion + 0.04 * self.neuroticism).clamp(0.05, 0.5)
    }

    /// Multiplier on the intensity of negative feelings.
    pub fn negative_reactivity(&self) -> f32 {
        (1.0 + 0.25 * self.neuroticism).clamp(0.4, 1.8)
    }

    /// Multiplier on the intensity of positive feelings.
    pub fn positive_reactivity(&self) -> f32 {
        (1.0 + 0.15 * self.extraversion).clamp(0.5, 1.5)
    }

    /// How quickly someone gets a hold of their feelings, 0–1.
    pub fn self_regulation(&self) -> f32 {
        (0.5 + 0.12 * self.conscientiousness - 0.1 * self.neuroticism).clamp(0.1, 0.9)
    }
}

/// A personality trait as a character creator offers it.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct Trait {
    /// The [`Personality`] field.
    pub key: &'static str,
    pub label: &'static str,
    /// How someone at the low and the high end comes across.
    pub low: &'static str,
    pub high: &'static str,
    /// What the trait shapes in the simulation.
    pub about: &'static str,
    /// Standard scores.
    pub min: f32,
    pub max: f32,
}

const fn t(
    key: &'static str,
    label: &'static str,
    low: &'static str,
    high: &'static str,
    about: &'static str,
) -> Trait {
    Trait {
        key,
        label,
        low,
        high,
        about,
        min: -2.5,
        max: 2.5,
    }
}

pub const TRAITS: [Trait; 5] = [
    t(
        "openness",
        "Openness",
        "down to earth, set in their ways",
        "curious, imaginative",
        "How wide their tastes run, and how vivid their dreams",
    ),
    t(
        "conscientiousness",
        "Conscientiousness",
        "easygoing, careless",
        "organised, dependable",
        "How readily they get a hold of their feelings",
    ),
    t(
        "extraversion",
        "Extraversion",
        "reserved, quiet",
        "outgoing, energetic",
        "How sociable their choices are, and how bright their mood",
    ),
    t(
        "agreeableness",
        "Agreeableness",
        "blunt, competitive",
        "warm, accommodating",
        "How kindly they deal with people",
    ),
    t(
        "neuroticism",
        "Neuroticism",
        "calm, even-tempered",
        "sensitive, anxious",
        "How hard bad things hit them, and how often life's knocks leave a mark",
    ),
];

/// Traits a character creator chose; `None` is left to be drawn.
#[derive(Deserialize, Clone, Copy, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ChosenTraits {
    pub openness: Option<f32>,
    pub conscientiousness: Option<f32>,
    pub extraversion: Option<f32>,
    pub agreeableness: Option<f32>,
    pub neuroticism: Option<f32>,
}

impl ChosenTraits {
    pub fn is_empty(&self) -> bool {
        [
            self.openness,
            self.conscientiousness,
            self.extraversion,
            self.agreeableness,
            self.neuroticism,
        ]
        .iter()
        .all(Option::is_none)
    }

    /// `drawn` with the chosen traits in place of its own, clamped to the scale.
    pub fn over(&self, drawn: Personality) -> Personality {
        let c = |v: Option<f32>, d: f32| v.map_or(d, |x| x.clamp(-2.5, 2.5));
        Personality {
            openness: c(self.openness, drawn.openness),
            conscientiousness: c(self.conscientiousness, drawn.conscientiousness),
            extraversion: c(self.extraversion, drawn.extraversion),
            agreeableness: c(self.agreeableness, drawn.agreeableness),
            neuroticism: c(self.neuroticism, drawn.neuroticism),
        }
    }
}
