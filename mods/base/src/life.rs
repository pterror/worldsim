//! People: identity, birth and age.
//!
//! Age is never stored; it is derived from [`Born`] and the current time, so it is always right without
//! anything updating it.

use crate::calendar;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Ent, Sim, Time};

/// A person. Marks an entity as someone with a life: an agent, a body and an age.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Person;

/// When something with an age came into being. Anything that has an age carries this, including fictional
/// characters that exist only inside a work, so that age-dependent rules apply to them.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Born {
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
}

/// What something is called, for display. Never used as identity.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Name {
    pub text: String,
}

/// A person's names, for display and for speech. Never used as identity.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PersonName {
    pub given: String,
    #[serde(default)]
    pub family: String,
}

/// A person was born to `mother` (and `father`, if known). Whoever creates a newborn (a pregnancy area)
/// emits this once the child exists as a person, so that families, households and populations can take
/// them in.
#[derive(serde::Serialize, Clone, Debug)]
pub struct Birth {
    pub child: Ent,
    pub mother: Ent,
    pub father: Option<Ent>,
}

/// The age at which a person is an adult for every purpose of the minor/adult invariant. A constant of
/// the base mod, deliberately not data: no setting or mod can lower it.
pub const ADULT_AGE_YEARS: i64 = 18;

pub fn born(sim: &Sim, e: Ent) -> Option<Time> {
    e.view(&sim.world).try_cloned::<&Born>().map(|b| b.at)
}

pub fn age_years(sim: &Sim, e: Ent) -> Option<i64> {
    born(sim, e).map(|b| calendar::age_years(b, sim.now()))
}

/// Whether `e` is known to be an adult now. Unknown age is not adult.
pub fn is_adult(sim: &Sim, e: Ent) -> bool {
    age_years(sim, e).is_some_and(|a| a >= ADULT_AGE_YEARS)
}

pub fn is_person(sim: &Sim, e: Ent) -> bool {
    e.view(&sim.world).has(Person::id())
}

/// Display name of anything: a person's given and family name, a [`Name`], or the def id.
pub fn display_name(sim: &Sim, e: Ent) -> String {
    let v = e.view(&sim.world);
    if let Some(n) = v.try_cloned::<&PersonName>() {
        return if n.family.is_empty() {
            n.given
        } else {
            format!("{} {}", n.given, n.family)
        };
    }
    if let Some(n) = v.try_cloned::<&Name>() {
        return n.text;
    }
    sim.defs
        .name_of(e)
        .map(str::to_string)
        .unwrap_or_else(|| format!("#{}", e.0))
}
