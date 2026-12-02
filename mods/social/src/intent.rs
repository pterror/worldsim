//! What people have said they are going to do, as each person who heard them knows it: a promise, or
//! agreeing to do what they were asked or what was suggested. Beyond what one sees someone doing, this is
//! what one knows of their plans.

use crate::act::{Act, Force};
use crate::convo::Turn;
use crate::interpret::Reading;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::ActionRequest;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Intent {
    pub who: Ent,
    pub deed: ActionRequest,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub at: Time,
}

/// What others have told this person they will do, the latest last.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Told {
    pub list: Vec<Intent>,
}

const KEEP: usize = 12;
/// How long what someone said they would do is taken as their plan.
const FRESH_MS: i64 = 12 * 3_600_000;

/// What the speaker of `act` says they will do, if anything: what they promise, or what they agree to do
/// when asked or when it was suggested (`answered`).
fn deed_of(sim: &Sim, act: &Act, answered: Option<&Turn>) -> Option<ActionRequest> {
    match act.force {
        Force::Promise => act.deed.as_ref().map(|d| d.request(&act.refs)),
        Force::Accept => {
            let asked = answered?.act(sim)?;
            if !matches!(asked.force, Force::Request | Force::Propose) {
                return None;
            }
            asked.deed.as_ref().map(|d| d.request(&asked.refs))
        }
        _ => None,
    }
}

/// Everyone who heard `act` learns what its speaker said they will do.
pub fn heard(sim: &mut Sim, act: &Act, readings: &[Reading], answered: Option<&Turn>) {
    let Some(deed) = deed_of(sim, act, answered) else {
        return;
    };
    for r in readings.iter().filter(|r| !r.missed) {
        let v = r.listener.view(&sim.world);
        let mut t = v.try_cloned::<&Told>().unwrap_or_default();
        t.list.retain(|i| i.who != act.speaker);
        t.list.push(Intent {
            who: act.speaker,
            deed: deed.clone(),
            at: act.at,
        });
        if t.list.len() > KEEP {
            t.list.remove(0);
        }
        v.set(t);
    }
}

/// What `who` last told `observer` they would do, while it still stands.
pub fn told(sim: &Sim, observer: Ent, who: Ent) -> Option<Intent> {
    if !sim.is_alive(observer) {
        return None;
    }
    let now = sim.now();
    observer
        .view(&sim.world)
        .try_cloned::<&Told>()?
        .list
        .into_iter()
        .rev()
        .find(|i| i.who == who && now.0 - i.at.0 < FRESH_MS)
}
