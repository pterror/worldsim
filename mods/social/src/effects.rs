//! What saying something does outside the conversation, through other areas' interfaces:
//!
//! - **The body.** A proposition invites each addressee who caught it ([`worldsim_body::sex::invite`]);
//!   saying yes to it is consenting ([`worldsim_body::sex::consent`]), after which the body has them
//!   engage, and saying no declines it ([`worldsim_body::sex::decline`]). Being flirted with, as the
//!   listener takes it, arouses a little ([`worldsim_body::sex::stimulate`]).
//! - **The society.** An act with a [`HouseholdAct`] said by a member of a household invites the
//!   addressees in, asks them to leave, or invites them to live together
//!   ([`worldsim_society::household`]).
//!
//! When someone last propositioned anyone, and when they were last turned down, is kept here
//! ([`Advances`]), so that people wait before asking again.

use crate::act::{Act, Force, HouseholdAct, Key};
use crate::convo::Turn;
use crate::interpret::Reading;
use serde::{Deserialize, Serialize};
use worldsim_base::calendar;
use worldsim_body::sex;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};
use worldsim_society::household;

/// When someone last propositioned anyone and was last turned down. Sexual state.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Advances {
    #[serde(with = "calendar::serde_time")]
    pub asked: Time,
    #[serde(with = "calendar::serde_time")]
    pub rebuffed: Time,
}

pub fn advances(sim: &Sim, who: Ent) -> Advances {
    if !sim.is_alive(who) {
        return Advances::default();
    }
    who.view(&sim.world)
        .try_cloned::<&Advances>()
        .unwrap_or_default()
}

fn note(sim: &Sim, who: Ent, f: impl FnOnce(&mut Advances)) {
    let mut a = advances(sim, who);
    f(&mut a);
    who.view(&sim.world).set(a);
}

/// Applies what `act` does beyond the conversation. `answered` is the turn it answers, if any.
pub fn apply(sim: &mut Sim, act: &Act, readings: &[Reading], answered: Option<&Turn>) {
    let now = sim.now();
    let caught: Vec<&Reading> = readings.iter().filter(|r| !r.missed).collect();
    if act.force == Force::Proposition {
        note(sim, act.speaker, |a| a.asked = now);
        for r in caught.iter().filter(|r| r.addressed) {
            sex::invite(sim, act.speaker, r.listener, vec!["any".into()]);
        }
    }
    for r in caught
        .iter()
        .filter(|r| r.addressed && r.key == Key::Flirty && r.force != Force::Proposition)
    {
        sex::stimulate(sim, r.listener, 0.05);
    }
    let to_proposition = answered.is_some_and(|t| t.force == Force::Proposition);
    if to_proposition || answered.is_none() {
        let invited_by = sex::invitation(sim, act.speaker)
            .map(|i| i.from)
            .filter(|f| act.to.contains(f));
        if let Some(from) = invited_by {
            match act.force {
                Force::Accept => sex::consent(sim, act.speaker, from),
                Force::Refuse => {
                    sex::decline(sim, act.speaker, from);
                    note(sim, from, |a| a.rebuffed = now);
                }
                _ => {}
            }
        }
    }
    if let Some(h) = household_act(sim, &act.def) {
        match h {
            HouseholdAct::InviteIn => household::invite_in(sim, act.speaker, &act.to),
            HouseholdAct::AskToLeave => household::ask_to_leave(sim, act.speaker, &act.to),
            HouseholdAct::InviteToLive => household::invite_to_live(sim, act.speaker, &act.to),
        }
    }
}

pub fn household_act(sim: &Sim, def: &str) -> Option<HouseholdAct> {
    sim.def(def)?.view(&sim.world).try_cloned::<&HouseholdAct>()
}
