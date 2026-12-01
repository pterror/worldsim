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
