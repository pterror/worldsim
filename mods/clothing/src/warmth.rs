//! Warmth: how hot or cold a person feels, from the air, their clothes and what they are doing.
//!
//! Insulation is in clo, summed from what is worn as it is worn (a coat tied round the waist or a jacket
//! hanging open keeps less in; wet clothes keep much less). The air temperature at which someone feels
//! neither warm nor cool falls about 7.5 °C per clo and 3.5 °C per met of activity above rest (after
//! ISO 7730 comfort charts: 29.5 °C naked at rest, about 22 °C in 1 clo). How someone feels moves towards
//! what the conditions dictate over about half an hour, as a lazy [`Level`]; crossing ±1 wakes them, so
//! that they may add or shed a layer.
//!
//! A fever makes people feel cold while it climbs, which the body area's core temperature drives.

use crate::kind::Ambient;
use crate::posture;
use crate::wear;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::quantity::Level;
use worldsim_base::{agency, calendar, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim};

/// How warm a person feels: -3 (freezing) .. 0 (comfortable) .. 3 (sweltering). On people.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Warmth {
    pub sense: Level,
    /// Where it is heading.
    pub target: f32,
    #[serde(default)]
    pub alarm: EventId,
}

pub(crate) struct WarmthKind(pub EventKind);

/// Hours for felt warmth to close most of the way to where conditions put it.
const SETTLE_HOURS: f64 = 0.5;
/// Felt warmth at which a person does something about it.
pub const UNCOMFORTABLE: f64 = 1.0;
const DEFAULT_INDOOR_C: f32 = 21.0;

/// Air temperature at a place now, °C: its own, or that of what contains it.
pub fn ambient_c(sim: &Sim, place: Ent) -> f32 {
    let mut cur = Some(place);
    for _ in 0..16 {
        let Some(p) = cur else { break };
        if let Some(a) = p.view(&sim.world).try_cloned::<&Ambient>() {
            let c = calendar::to_civil(sim.now());
            let hour = c.hour as f32 + c.minute as f32 / 60.0;
            let phase = (hour - 15.0) / 24.0 * std::f32::consts::TAU;
            return a.celsius + a.swing * phase.cos();
        }
        cur = space::container(sim, p);
    }
    DEFAULT_INDOOR_C
}

/// Total insulation of what `who` wears as worn, clo.
pub fn clo(sim: &Sim, who: Ent) -> f32 {
    wear::fit_of(sim, who)
        .map(|f| f.placed.iter().map(|p| p.clo).sum())
        .unwrap_or(0.0)
}

/// How warm `who` feels now.
pub fn warmth(sim: &Sim, who: Ent) -> Option<f64> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world)
        .try_cloned::<&Warmth>()
        .map(|w| w.sense.at(sim.now()))
}

/// Air temperature at which someone feels neutral in `clo` at `met`, °C.
pub fn neutral_c(clo: f32, met: f32) -> f32 {
    29.5 - 7.5 * clo - 3.5 * (met - 1.0)
}

/// Where conditions are taking `who`'s felt warmth.
pub fn target(sim: &Sim, who: Ent) -> f32 {
    let air = space::place_of(sim, who)
        .map(|p| ambient_c(sim, p))
        .unwrap_or(DEFAULT_INDOOR_C);
    let pose = posture::pose(sim, who);
    let met = pose.motion.met(pose.posture);
    let insulation = clo(sim, who);
    let mut t = (air - neutral_c(insulation, met)) / 6.0;
    let wet = wear::worn(sim, who)
        .into_iter()
        .map(|g| crate::care::wetness(sim, g))
        .fold(0.0, f64::max) as f32;
    t -= 0.6 * wet;
    if let Some(c) = worldsim_body::condition(sim, who)
        && c.temperature_c > 37.6
    {
        // Chills: a fever is felt as cold.
        t -= (c.temperature_c - 37.2) * 0.6;
    }
    t.clamp(-3.0, 3.0)
}

/// Re-aims `who`'s felt warmth at what conditions dictate now, and schedules waking them if it will
/// become uncomfortable.
pub fn update(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    let now = sim.now();
    let target = target(sim, who) as f64;
    let mut w = who
        .view(&sim.world)
        .try_cloned::<&Warmth>()
        .unwrap_or(Warmth {
            sense: Level::new(target, 0.0, now, -3.0, 3.0),
            target: target as f32,
            alarm: EventId::default(),
        });
    let cur = w.sense.at(now);
    let rate = (target - cur) / SETTLE_HOURS;
    // Clamped at the target so that it stops there.
    w.sense = Level::new(cur, rate, now, cur.min(target), cur.max(target));
    w.target = target as f32;
    sim.cancel(w.alarm);
    w.alarm = EventId::default();
    let crossing = if cur.abs() < UNCOMFORTABLE && target.abs() >= UNCOMFORTABLE {
        if target > 0.0 {
            w.sense.rises_to(UNCOMFORTABLE, now)
        } else {
            w.sense.falls_to(-UNCOMFORTABLE, now)
        }
    } else {
        None
    };
    if let Some(t) = crossing {
        let kind = sim.res::<WarmthKind>().0;
        w.alarm = sim.schedule(t.max(now + Duration::secs(1)), kind, who.0, 0);
    }
    who.view(&sim.world).set(w);
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Warmth>("clothing:Warmth")?;
    let kind = sim.on_event("clothing:warmth", |sim, ev| {
        let who = Ent(ev.subject);
        let mine = sim.is_alive(who)
            && who
                .view(&sim.world)
                .try_cloned::<&Warmth>()
                .is_some_and(|w| w.alarm == ev.id);
        if mine {
            update(sim, who);
            // Discomfort that is only going to be mild does not wake a sleeper.
            let severe = who
                .view(&sim.world)
                .try_cloned::<&Warmth>()
                .is_some_and(|w| w.target.abs() >= 1.8);
            if severe {
                agency::rouse(sim, who)
            } else {
                agency::wake(sim, who)
            }
        }
    })?;
    sim.insert_res(WarmthKind(kind));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_temperatures_follow_comfort_charts() {
        assert!((neutral_c(0.0, 1.0) - 29.5).abs() < 0.01);
        assert!((neutral_c(1.0, 1.0) - 22.0).abs() < 0.01);
        assert!(neutral_c(0.5, 2.0) < 23.0);
    }
}
