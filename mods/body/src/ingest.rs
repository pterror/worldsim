//! Ingesting: taking food in by mouth.
//!
//! Areas whose actions eat declare them with [`declare_eating`]; while such an action runs, its actor is
//! ingesting (their mouth is busy), from when it starts until it ends however it ends. Everyone else reads
//! [`ingesting`] for the state and [`eats`] for whether a request would eat, never the action ids. What a
//! meal brings into the body is told with [`crate::basics::ingest`] (stool and urine to come),
//! [`crate::pharma::ingest`] (substances its kind contains) and [`eaten`] (germs on it and on the hands).

use crate::getter;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use worldsim_base::agency::{ActionCompleted, ActionFailed, ActionInterrupted, ActionStarted};
use worldsim_base::{Leaving, calendar};
use worldsim_engine::{Ent, Sim, Time};

/// Eating since `since`.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Ingesting {
    #[serde(with = "calendar::serde_time")]
    pub since: Time,
}

getter!(fn ingesting_since -> Ingesting);

#[derive(Default)]
struct Eating(HashSet<String>);

/// Declares that `action` eats: its actor puts food in their mouth while it runs.
pub fn declare_eating(sim: &mut Sim, action: &str) {
    sim.res_mut::<Eating>().0.insert(action.to_string());
}

/// Whether `action` eats.
pub fn eats(sim: &Sim, action: &str) -> bool {
    sim.res::<Eating>().0.contains(action)
}

/// Whether `who` is eating now.
pub fn ingesting(sim: &Sim, who: Ent) -> bool {
    ingesting_since(sim, who).is_some()
}

/// `who` ate `item`: the germs on it, and some of those on their hands, reach their gut.
pub fn eaten(sim: &mut Sim, who: Ent, item: Ent) {
    crate::disease::ingest(sim, who, item);
}

fn stop(sim: &mut Sim, who: Ent, action: &str) {
    if eats(sim, action) && ingesting(sim, who) {
        who.view(&sim.world).remove(Ingesting::id());
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Ingesting>("body:Ingesting")?;
    sim.insert_res(Eating::default());
    sim.subscribe::<ActionStarted>(|sim, s| {
        if eats(sim, &s.request.action) {
            let since = sim.now();
            s.actor.view(&sim.world).set(Ingesting { since });
        }
    });
    sim.subscribe::<ActionCompleted>(|sim, s| stop(sim, s.actor, &s.request.action));
    sim.subscribe::<ActionInterrupted>(|sim, s| stop(sim, s.actor, &s.request.action));
    sim.subscribe::<ActionFailed>(|sim, s| stop(sim, s.actor, &s.request.action));
    sim.subscribe::<Leaving>(|sim, l| {
        if ingesting(sim, l.who) {
            l.who.view(&sim.world).remove(Ingesting::id());
        }
    });
    Ok(())
}
