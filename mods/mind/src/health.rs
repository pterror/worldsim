//! Mental health: stress, anxiety, depression, trauma and grief.
//!
//! Each is a quantity with its own time scale, evaluated lazily:
//!
//! - **Stress** is acute (half-life 8 h), raised by negative feelings in proportion to neuroticism.
//! - **Allostatic load** (half-life 30 days) is the integral of stress over time: weeks of stress add up
//!   where a bad afternoon does not.
//! - **Anxiety** is a state (half-life 3 h) relaxing to a trait level that neuroticism, load and
//!   unprocessed trauma raise.
//! - **Depression** moves once a day towards a target set by load, grief, rumination, loneliness and
//!   neuroticism, against the day's positive feelings. It lowers baseline mood, blunts liking (anhedonia)
//!   and makes withdrawal attractive.
//! - **Trauma** lives in traces flagged traumatic (see [`crate::memory::flags::TRAUMA`]); its severity
//!   here is cached from them. Calm recall processes a traumatic trace a little; recall in a state of
//!   fear sensitizes it.
//! - **Grief** is per lost person, fading over months but surging whenever something cues them.

use crate::affect::Decay;
use crate::lexicon::{Minutes, NodeId};
use crate::memory::DayTally;
use crate::personality::Personality;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};

pub const STRESS_HALF_LIFE_MIN: f32 = 8.0 * 60.0;
pub const LOAD_HALF_LIFE_MIN: f32 = 30.0 * 1440.0;
pub const ANXIETY_HALF_LIFE_MIN: f32 = 3.0 * 60.0;
pub const RUMINATION_HALF_LIFE_MIN: f32 = 2.0 * 1440.0;
/// Grief fades slowly: a year after a close loss it is about a quarter of what it was.
pub const GRIEF_HALF_LIFE_MIN: f32 = 180.0 * 1440.0;
/// Load gained per day spent at full stress.
const LOAD_PER_STRESS_DAY: f32 = 0.08;

#[derive(Clone, Debug, PartialEq)]
pub struct Grief {
    pub who: NodeId,
    pub level: Decay,
    pub since: Minutes,
}

#[derive(Clone, Debug)]
pub struct Health {
    pub stress: Decay,
    pub load: Decay,
    pub anxiety: Decay,
    pub depression: f32,
    pub rumination: Decay,
    pub grief: Vec<Grief>,
    /// Severity of unprocessed trauma, 0–1, cached from traumatic traces.
    pub trauma: f32,
    /// Quality of the last sleep, 0–1.
    pub sleep_quality: f32,
}

impl Health {
    pub fn new(now: Minutes) -> Self {
        Health {
            stress: Decay::new(0.0, now),
            load: Decay::new(0.0, now),
            anxiety: Decay::new(0.0, now),
            depression: 0.0,
            rumination: Decay::new(0.0, now),
            grief: Vec::new(),
            trauma: 0.0,
            sleep_quality: 0.8,
        }
    }

    pub fn stress(&self, now: Minutes) -> f32 {
        self.stress.value(now, STRESS_HALF_LIFE_MIN, 0.0)
    }

    pub fn load(&self, now: Minutes) -> f32 {
        self.load.value(now, LOAD_HALF_LIFE_MIN, 0.0)
    }

    pub fn trait_anxiety(&self, p: &Personality, now: Minutes) -> f32 {
        (0.12 + 0.08 * p.neuroticism + 0.3 * self.load(now) + 0.25 * self.trauma).clamp(0.0, 0.8)
    }

    pub fn anxiety(&self, p: &Personality, now: Minutes) -> f32 {
        self.anxiety
            .value(now, ANXIETY_HALF_LIFE_MIN, self.trait_anxiety(p, now))
    }

    pub fn rumination(&self, now: Minutes) -> f32 {
        self.rumination.value(now, RUMINATION_HALF_LIFE_MIN, 0.0)
    }

    pub fn grief_level(&self, now: Minutes) -> f32 {
        self.grief
            .iter()
            .map(|g| g.level.value(now, GRIEF_HALF_LIFE_MIN, 0.0))
            .sum::<f32>()
            .min(1.0)
    }

    pub fn grief_for(&self, who: NodeId, now: Minutes) -> f32 {
        self.grief
            .iter()
            .find(|g| g.who == who)
            .map(|g| g.level.value(now, GRIEF_HALF_LIFE_MIN, 0.0))
            .unwrap_or(0.0)
    }

    /// How far mental health pulls baseline mood down.
    pub fn mood_shift(&self, now: Minutes) -> f32 {
        -0.5 * self.depression - 0.3 * self.grief_level(now) - 0.15 * self.load(now)
    }

    /// Adds acute stress, first folding the stress since the last change into allostatic load.
    pub fn add_stress(&mut self, now: Minutes, amount: f32) {
        let area_days = self.stress.integral(now, STRESS_HALF_LIFE_MIN, 0.0) / 1440.0;
        self.load.add(
            now,
            LOAD_HALF_LIFE_MIN,
            0.0,
            area_days * LOAD_PER_STRESS_DAY,
            0.0,
            1.0,
        );
        self.stress
            .add(now, STRESS_HALF_LIFE_MIN, 0.0, amount, 0.0, 1.0);
    }

    pub fn add_anxiety(&mut self, p: &Personality, now: Minutes, amount: f32) {
        let base = self.trait_anxiety(p, now);
        self.anxiety
            .add(now, ANXIETY_HALF_LIFE_MIN, base, amount, 0.0, 1.0);
    }

    pub fn ruminate(&mut self, now: Minutes, amount: f32) {
        self.rumination
            .add(now, RUMINATION_HALF_LIFE_MIN, 0.0, amount, 0.0, 1.0);
    }

    /// Starts grieving `who`, or deepens grief already there.
    pub fn bereave(&mut self, who: NodeId, intensity: f32, since: Minutes, now: Minutes) {
        let i = intensity.clamp(0.0, 1.0);
        match self.grief.iter_mut().find(|g| g.who == who) {
            Some(g) => g.level.add(now, GRIEF_HALF_LIFE_MIN, 0.0, i, 0.0, 1.0),
            None => {
                // A loss long past is felt at what is left of it now.
                let level = Decay::new(i, since);
                let left = level.value(now, GRIEF_HALF_LIFE_MIN, 0.0);
                if left >= 0.02 {
                    self.grief.push(Grief {
                        who,
                        level: Decay::new(left, now),
                        since,
                    });
                }
            }
        }
    }

    /// The once-a-day update: depression moves towards what the day and the person's state call for,
    /// and griefs that have faded are let go.
    pub fn daily(&mut self, p: &Personality, now: Minutes, day: &DayTally, lonely: f32) {
        let positive = (day.positive / 3.0).min(1.0);
        let negative = (day.negative / 3.0).min(1.0);
        let target = (0.45 * self.load(now)
            + 0.35 * self.grief_level(now)
            + 0.3 * self.rumination(now)
            + 0.15 * negative
            + 0.2 * lonely
            + 0.2 * self.trauma
            + 0.06 * p.neuroticism
            + 0.15 * (1.0 - self.sleep_quality)
            - 0.35 * positive)
            .clamp(0.0, 1.0);
        let rate = if target > self.depression { 0.06 } else { 0.1 };
        self.depression += (target - self.depression) * rate;
        self.grief
            .retain(|g| g.level.value(now, GRIEF_HALF_LIFE_MIN, 0.0) >= 0.02);
    }

    pub fn heap_bytes(&self) -> usize {
        self.grief.capacity() * std::mem::size_of::<Grief>()
    }
}

/// A summary of a person's inner state, kept on the person for clients and other mods to read. Updated
/// whenever the mind changes it; the mind's own state is authoritative.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Wellbeing {
    /// Mood valence, -1 to 1.
    pub mood: f32,
    pub arousal: f32,
    /// The strongest emotion felt now, if any is noticeable.
    #[serde(default)]
    pub feeling: Option<String>,
    #[serde(default)]
    pub feeling_level: f32,
    pub stress: f32,
    pub anxiety: f32,
    pub depression: f32,
    pub grief: f32,
    pub trauma: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sustained_stress_builds_load_but_a_spike_does_not() {
        let mut h = Health::new(0);
        h.add_stress(0, 0.6);
        h.add_stress(60 * 24 * 3, 0.0);
        let after_spike = h.load(60 * 24 * 3);
        let mut c = Health::new(0);
        for d in 0..21 {
            c.add_stress(d * 1440, 0.5);
        }
        assert!(c.load(21 * 1440) > 4.0 * after_spike);
    }

    #[test]
    fn grief_fades_over_months() {
        let mut h = Health::new(0);
        h.bereave(NodeId(9), 0.9, 0, 0);
        let year = 365 * 1440;
        let g = h.grief_level(year);
        assert!(g > 0.15 && g < 0.4, "{g}");
    }
}
