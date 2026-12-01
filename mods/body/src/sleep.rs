//! Sleep and awareness: whether someone is asleep, and whether they take in what goes on around them.
//!
//! Someone is asleep from the moment an action they sleep through ([`agency::sleeps_through`]) starts
//! until it ends, however it ends: slept out, roused, or cut short by anything else. Whoever defines such
//! an action needs nothing more from the body; everyone else reads [`asleep`] and [`aware`], or listens
//! for [`SleepChanged`]. The mind is told, so that dreams and memory consolidation follow the body's
//! sleep.

use crate::getter;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{
    self, ActionCompleted, ActionFailed, ActionInterrupted, ActionStarted,
};
use worldsim_base::{Leaving, calendar};
use worldsim_engine::{Ent, Sim, Time};

/// Asleep since `since`.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Asleep {
    #[serde(with = "calendar::serde_time")]
    pub since: Time,
}

getter!(fn asleep_since -> Asleep);

/// Fell asleep or woke. `roused` when a sleep was cut short rather than slept out.
#[derive(Serialize, Clone, Debug)]
pub struct SleepChanged {
    pub who: Ent,
    pub asleep: bool,
    pub roused: bool,
}

pub fn asleep(sim: &Sim, who: Ent) -> bool {
    asleep_since(sim, who).is_some()
}

/// Whether `who` takes in what goes on around them: alive, conscious and awake.
pub fn aware(sim: &Sim, who: Ent) -> bool {
    sim.is_alive(who)
        && !crate::is_dead(sim, who)
        && !asleep(sim, who)
        && crate::condition(sim, who).is_none_or(|c| c.conscious)
}

fn fall_asleep(sim: &mut Sim, who: Ent) {
    if asleep(sim, who) {
        return;
    }
    let since = sim.now();
    who.view(&sim.world).set(Asleep { since });
    worldsim_mind::fell_asleep(sim, who);
    crate::basics::update(sim, who);
    sim.emit(SleepChanged {
        who,
        asleep: true,
        roused: false,
    });
}

fn wake(sim: &mut Sim, who: Ent, roused: bool) {
    if !asleep(sim, who) {
        return;
    }
    who.view(&sim.world).remove(Asleep::id());
    worldsim_mind::woke(sim, who, roused);
    crate::looks::slept(sim, who);
    crate::basics::update(sim, who);
    sim.emit(SleepChanged {
        who,
        asleep: false,
        roused,
    });
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Asleep>("body:Asleep")?;
    sim.observable::<SleepChanged>("body:SleepChanged")?;
    sim.subscribe::<ActionStarted>(|sim, s| {
        if agency::sleeps_through(sim, &s.request.action) {
            fall_asleep(sim, s.actor);
        }
    });
    sim.subscribe::<ActionCompleted>(|sim, s| {
        if agency::sleeps_through(sim, &s.request.action) {
            wake(sim, s.actor, false);
        }
    });
    sim.subscribe::<ActionInterrupted>(|sim, s| {
        if agency::sleeps_through(sim, &s.request.action) {
            wake(sim, s.actor, true);
        }
    });
    sim.subscribe::<ActionFailed>(|sim, s| {
        if agency::sleeps_through(sim, &s.request.action) {
            wake(sim, s.actor, true);
        }
    });
    sim.subscribe::<Leaving>(|sim, l| {
        if asleep(sim, l.who) {
            l.who.view(&sim.world).remove(Asleep::id());
        }
    });
    Ok(())
}
