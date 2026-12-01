//! Who may use or enter what.
//!
//! Permission is a question many areas ask (may I eat this food, sleep in this bed, walk into this room,
//! wear this coat) and few answer. Rules are registered by the mods that model ownership, tenancy,
//! invitations and the like; everyone else only asks [`permitted`].
//!
//! Permission is normative, not physical: a forbidden thing can still be used, and doing so is what a
//! norms or law area reacts to. NPCs normally avoid what they may not use. Physical impossibility (a
//! locked door) is an [`crate::agency::add_constraint`].

use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

/// Returns true if `who` may not use or enter `thing` under this rule.
pub type Rule = Rc<dyn Fn(&Sim, Ent, Ent) -> bool>;

#[derive(Default)]
pub struct Access {
    forbidding: Vec<Rule>,
}

/// Adds a rule that forbids `who` to use or enter `thing` when it returns true.
pub fn add_rule(sim: &mut Sim, forbids: impl Fn(&Sim, Ent, Ent) -> bool + 'static) {
    sim.res_mut::<Access>().forbidding.push(Rc::new(forbids));
}

/// Whether `who` may use (an object) or enter (a place) `thing`: unless some rule forbids it.
pub fn permitted(sim: &Sim, who: Ent, thing: Ent) -> bool {
    sim.try_res::<Access>()
        .is_none_or(|a| !a.forbidding.iter().any(|r| r(sim, who, thing)))
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Access::default());
}
