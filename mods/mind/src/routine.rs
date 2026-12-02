//! The once-a-day update of each individual mind: mental health moves, unused memories are forgotten,
//! idle chapters of the past coarsen, and the day's tallies start over.

use crate::state::{minds, minds_mut, now_min, sync};
use worldsim_engine::{Duration, Ent, EventId, Sim};

/// Lived, unremarkable memories whose activation (with their emotional weight) falls below this are
/// forgotten: about two weeks for a single neutral experience.
pub const FORGET_THRESHOLD: f64 = -7.0;

pub fn schedule_daily(sim: &mut Sim, who: Ent) {
    let Some(m) = minds(sim).people.get(&who) else {
        return;
    };
    let (old, key) = (m.daily, m.key);
    sim.cancel(old);
    // Spread over the day so a large world does not do everyone's update at the same instant.
    let first = if old == EventId::default() {
        Duration::mins(key % 1440)
    } else {
        Duration::days(1)
    };
    let kind = crate::state::kinds(sim).daily;
    let id = sim.schedule_in(first, kind, who, 0);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.daily = id;
    }
}

/// How lonely someone is, 0–1: time since social contact, felt more by extraverts.
pub fn loneliness(m: &crate::memory::Mind, now: crate::lexicon::Minutes) -> f32 {
    let days = (now - m.last_social) as f32 / 1440.0;
    ((days / 2.0).min(1.0) * (0.7 + 0.15 * m.personality.extraversion)).clamp(0.0, 1.0)
}

pub(crate) fn on_daily(sim: &mut Sim, who: Ent, id: EventId) {
    if minds(sim).people.get(&who).is_none_or(|m| m.daily != id) {
        return;
    }
    let now = now_min(sim);
    {
        let ms = minds_mut(sim);
        let mind = ms.people.get_mut(&who).expect("mind");
        let lonely = loneliness(mind, now);
        let p = mind.personality;
        let day = std::mem::take(&mut mind.day);
        mind.health.daily(&p, now, &day, lonely);
        mind.forget_below(&mut ms.lex, now, FORGET_THRESHOLD);
        mind.graph.prune_to(crate::memory::MAX_EDGES);
    }
    crate::past::coarsen_idle(sim, who);
    sync(sim, who);
    schedule_daily(sim, who);
}
