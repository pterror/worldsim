//! Emotion and mood: a state of the person, separate from the graph.
//!
//! Emotions are short-lived (minutes to hours), each decaying exponentially towards zero. Mood is core
//! affect, valence and arousal, moving slowly (half a day) towards a baseline that personality and mental
//! health set. Emotions feed mood; traces' emotional weight feeds emotions when they are recalled; and
//! the current emotions are cues for recall in turn (mood-congruent memory, see [`crate::activation`]).
//!
//! Everything is evaluated lazily from the value at the last change, so nothing ticks.

use crate::lexicon::Minutes;
use serde::{Deserialize, Serialize};

pub const EMOTIONS: usize = 7;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Emotion {
    Joy = 0,
    Sadness = 1,
    Anger = 2,
    Fear = 3,
    Disgust = 4,
    Shame = 5,
    Affection = 6,
}

impl Emotion {
    pub const ALL: [Emotion; EMOTIONS] = [
        Emotion::Joy,
        Emotion::Sadness,
        Emotion::Anger,
        Emotion::Fear,
        Emotion::Disgust,
        Emotion::Shame,
        Emotion::Affection,
    ];

    pub fn from_index(i: u8) -> Option<Emotion> {
        Self::ALL.get(i as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Emotion::Joy => "joy",
            Emotion::Sadness => "sadness",
            Emotion::Anger => "anger",
            Emotion::Fear => "fear",
            Emotion::Disgust => "disgust",
            Emotion::Shame => "shame",
            Emotion::Affection => "affection",
        }
    }

    /// The concept naming this feeling in the lexicon.
    pub fn concept(self) -> String {
        format!("mind:feeling/{}", self.name())
    }

    /// Sign of the valence this emotion carries.
    pub fn valence(self) -> f32 {
        match self {
            Emotion::Joy | Emotion::Affection => 1.0,
            _ => -1.0,
        }
    }

    /// How much this emotion raises arousal.
    pub fn arousal(self) -> f32 {
        match self {
            Emotion::Fear | Emotion::Anger => 1.0,
            Emotion::Joy | Emotion::Disgust | Emotion::Shame => 0.5,
            Emotion::Sadness | Emotion::Affection => 0.1,
        }
    }

    pub fn half_life_min(self) -> f32 {
        match self {
            Emotion::Joy => 45.0,
            Emotion::Sadness => 120.0,
            Emotion::Anger => 30.0,
            Emotion::Fear => 20.0,
            Emotion::Disgust => 10.0,
            Emotion::Shame => 60.0,
            Emotion::Affection => 180.0,
        }
    }
}

/// A value relaxing exponentially towards a baseline.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Decay {
    pub v: f32,
    pub at: Minutes,
}

impl Decay {
    pub fn new(v: f32, at: Minutes) -> Self {
        Decay { v, at }
    }
    pub fn value(&self, now: Minutes, half_life_min: f32, base: f32) -> f32 {
        let dt = (now as f32 - self.at as f32).max(0.0);
        base + (self.v - base) * 0.5f32.powf(dt / half_life_min)
    }
    /// Re-bases at `now` and adds `dv`, clamped to `[lo, hi]`.
    pub fn add(&mut self, now: Minutes, half_life_min: f32, base: f32, dv: f32, lo: f32, hi: f32) {
        self.v = (self.value(now, half_life_min, base) + dv).clamp(lo, hi);
        self.at = now;
    }
    pub fn scale(&mut self, now: Minutes, half_life_min: f32, base: f32, factor: f32) {
        let cur = self.value(now, half_life_min, base);
        self.v = base + (cur - base) * factor;
        self.at = now;
    }
    /// The area under the curve from `at` to `now`, in value·minutes: how much of it there has been.
    pub fn integral(&self, now: Minutes, half_life_min: f32, base: f32) -> f32 {
        let dt = (now as f32 - self.at as f32).max(0.0);
        let k = std::f32::consts::LN_2 / half_life_min;
        base * dt + (self.v - base) * (1.0 - (-k * dt).exp()) / k
    }
}

pub const MOOD_HALF_LIFE_MIN: f32 = 12.0 * 60.0;
pub const AROUSAL_HALF_LIFE_MIN: f32 = 90.0;

#[derive(Clone, Debug)]
pub struct Affect {
    pub emotions: [Decay; EMOTIONS],
    pub valence: Decay,
    pub arousal: Decay,
}

impl Affect {
    pub fn new(now: Minutes) -> Self {
        Affect {
            emotions: [Decay::new(0.0, now); EMOTIONS],
            valence: Decay::new(0.0, now),
            arousal: Decay::new(0.2, now),
        }
    }

    pub fn emotion(&self, e: Emotion, now: Minutes) -> f32 {
        self.emotions[e as usize].value(now, e.half_life_min(), 0.0)
    }

    pub fn mood(&self, now: Minutes, baseline: f32) -> f32 {
        self.valence.value(now, MOOD_HALF_LIFE_MIN, baseline)
    }

    pub fn arousal(&self, now: Minutes, baseline: f32) -> f32 {
        self.arousal.value(now, AROUSAL_HALF_LIFE_MIN, baseline)
    }

    /// Feels `e` at `intensity` (0–1): the emotion rises towards 1, mood moves with its valence and
    /// arousal with its activation.
    pub fn feel(
        &mut self,
        e: Emotion,
        intensity: f32,
        now: Minutes,
        mood_base: f32,
        arousal_base: f32,
    ) {
        let i = intensity.clamp(0.0, 1.0);
        let cur = self.emotion(e, now);
        self.emotions[e as usize] = Decay::new(cur + i * (1.0 - cur), now);
        self.valence.add(
            now,
            MOOD_HALF_LIFE_MIN,
            mood_base,
            e.valence() * i * 0.15,
            -1.0,
            1.0,
        );
        self.arousal.add(
            now,
            AROUSAL_HALF_LIFE_MIN,
            arousal_base,
            e.arousal() * i * 0.3,
            0.0,
            1.0,
        );
    }

    /// Lowers an emotion to `factor` of its current level (crying out sadness, calming down).
    pub fn soothe(&mut self, e: Emotion, factor: f32, now: Minutes) {
        self.emotions[e as usize].scale(now, e.half_life_min(), 0.0, factor);
    }

    pub fn calm(&mut self, factor: f32, now: Minutes, arousal_base: f32) {
        self.arousal
            .scale(now, AROUSAL_HALF_LIFE_MIN, arousal_base, factor);
    }

    /// The strongest emotion now, if any is above `min`.
    pub fn dominant(&self, now: Minutes, min: f32) -> Option<(Emotion, f32)> {
        Emotion::ALL
            .iter()
            .map(|&e| (e, self.emotion(e, now)))
            .filter(|(_, v)| *v >= min)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// What a person feels about something happening, as data: which emotion, how good or bad, how strong.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feel {
    pub emotion: Emotion,
    #[serde(default)]
    pub valence: f32,
    pub intensity: f32,
}

impl Feel {
    pub fn new(emotion: Emotion, intensity: f32) -> Self {
        Feel {
            emotion,
            valence: emotion.valence() * intensity,
            intensity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emotions_decay_and_feed_mood() {
        let mut a = Affect::new(0);
        a.feel(Emotion::Sadness, 0.8, 0, 0.0, 0.2);
        assert!(a.emotion(Emotion::Sadness, 0) > 0.79);
        assert!(a.emotion(Emotion::Sadness, 120) < 0.41);
        assert!(a.mood(0, 0.0) < -0.1);
        assert!(a.mood(60 * 48, 0.0) > -0.02);
    }

    #[test]
    fn decay_integral_matches_a_sum() {
        let d = Decay::new(1.0, 0);
        let exact = d.integral(100, 30.0, 0.0);
        let approx: f32 = (0..1000)
            .map(|i| d.value((i as f32 * 0.1) as i32, 30.0, 0.0) * 0.1)
            .sum();
        assert!((exact - approx).abs() / exact < 0.05);
    }
}
