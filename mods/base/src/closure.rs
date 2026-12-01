//! Containers that open and close, and what people know of what is inside them.
//!
//! A container with a [`Closure`] (a fridge, a cupboard, a lidded box, a zipped bag) is open or closed, and
//! that is real state: what is in a closed container cannot be seen, only remembered; anyone where an open
//! one is sees into it. Opening and closing are actions (`base:open`, `base:close`), and the primary thing a
//! click on such a container does. Reaching for something inside closed containers opens them for as long as
//! it takes and closes them again ([`reach_into`]): whoever is there sees inside meanwhile.
//!
//! What someone knows is inside a container they cannot see into is what they saw there last
//! ([`Glimpses`]): when they or someone with them opened it, closed it, or reached into it, and what they put
//! there themselves. Of what they saw, they know what is still there (they would find it if they looked);
//! what was added since, they do not.

use crate::agency::{self, ActionDef, ActionRequest, Step, define};
use crate::form::Form;
use crate::perceive::Access;
use crate::{Refusal, life, space};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// On a container that closes. Kinds give the state things start in.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Closure {
    pub open: bool,
}

/// What someone last saw inside one container.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Glimpse {
    pub container: Ent,
    pub things: Vec<Ent>,
    #[serde(with = "crate::calendar::serde_time")]
    pub at: Time,
}

/// On a person: what they last saw inside the containers they have looked into.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Glimpses {
    pub list: Vec<Glimpse>,
}

/// A container was opened or closed.
#[derive(Serialize, Clone, Debug)]
pub struct Toggled {
    pub container: Ent,
    pub open: bool,
    pub by: Ent,
}

pub fn closure(sim: &Sim, e: Ent) -> Option<Closure> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Closure>()
}

pub fn is_closed(sim: &Sim, e: Ent) -> bool {
    closure(sim, e).is_some_and(|c| !c.open)
}

/// The containers enclosing `thing` up to its place or the person holding it, innermost first.
pub fn enclosing(sim: &Sim, thing: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut cur = space::container(sim, thing);
    while let Some(c) = cur {
        if out.len() > 16 || space::is_place(sim, c) || life::is_person(sim, c) {
            break;
        }
        out.push(c);
        cur = space::container(sim, c);
    }
    out
}

/// Whether one standing where `container` is can see into it: it and everything around it are open.
pub fn open_to_view(sim: &Sim, container: Ent) -> bool {
    !is_closed(sim, container)
        && enclosing(sim, container)
            .iter()
            .all(|c| !is_closed(sim, *c))
}

/// Records that `who` sees what is in `container` now.
pub fn look_in(sim: &Sim, who: Ent, container: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    let things = space::contents(sim, container);
    let at = sim.now();
    let v = who.view(&sim.world);
    let mut g = v.try_cloned::<&Glimpses>().unwrap_or_default();
    g.list
        .retain(|x| x.container != container && sim.is_alive(x.container));
    g.list.push(Glimpse {
        container,
        things,
        at,
    });
    v.set(g);
}

/// Everyone in the place where `container` is sees into it now.
fn all_look_in(sim: &Sim, container: Ent) {
    let Some(here) = space::place_of(sim, container) else {
        return;
    };
    for p in space::contents(sim, here) {
        if life::is_person(sim, p) {
            look_in(sim, p, container);
        }
    }
}

/// What `who` remembers seeing in `container` that is still there; `None` if they never looked.
pub fn remembered(sim: &Sim, who: Ent, container: Ent) -> Option<Vec<Ent>> {
    let g = who.view(&sim.world).try_cloned::<&Glimpses>()?;
    let seen = g.list.into_iter().find(|x| x.container == container)?;
    Some(
        seen.things
            .into_iter()
            .filter(|e| sim.is_alive(*e) && space::container(sim, *e) == Some(container))
            .collect(),
    )
}

/// Reaching for `thing` where it is: every closed container around it is opened and closed again, and
/// everyone there sees inside meanwhile.
pub fn reach_into(sim: &Sim, thing: Ent) {
    for c in enclosing(sim, thing) {
        if is_closed(sim, c) {
            all_look_in(sim, c);
        }
    }
}

fn set_open(sim: &mut Sim, who: Ent, container: Ent, open: bool) {
    container.view(&sim.world).set(Closure { open });
    all_look_in(sim, container);
    sim.emit(Toggled {
        container,
        open,
        by: who,
    });
}

/// Opens or closes `container` as part of some other act (a mod that models doors left open); the same as
/// the action's effect.
pub fn set(sim: &mut Sim, who: Ent, container: Ent, open: bool) {
    if closure(sim, container).is_some_and(|c| c.open != open) {
        set_open(sim, who, container, open);
    }
}

/// Base's say on contents: one sees into an open container where one is, or that one holds. What one
/// remembers of a closed one is [`remembered`], which perception falls back on.
pub(crate) fn access(sim: &Sim, observer: Ent, container: Ent) -> Option<Access> {
    if life::is_person(sim, container) || space::is_place(sim, container) {
        return None;
    }
    let holder = enclosing(sim, container)
        .last()
        .copied()
        .unwrap_or(container);
    let held_by = space::container(sim, holder);
    let reachable = match held_by {
        Some(h) if h == observer => true,
        Some(h) if life::is_person(sim, h) => false,
        _ => space::place_of(sim, container) == space::place_of(sim, observer),
    };
    (reachable && open_to_view(sim, container)).then_some(Access::Seen)
}

fn one_target(req: &ActionRequest) -> Result<Ent, Refusal> {
    match req.targets.as_slice() {
        [t] => Ok(*t),
        _ => Err(Refusal::new("base:bad_request", "expects one container")),
    }
}

fn validate(sim: &Sim, actor: Ent, req: &ActionRequest, open: bool) -> Result<(), Refusal> {
    let c = one_target(req)?;
    let Some(cl) = closure(sim, c) else {
        return Err(Refusal::new(
            "base:does_not_close",
            life::display_name(sim, c),
        ));
    };
    if cl.open == open {
        return Err(Refusal::new(
            if open {
                "base:already_open"
            } else {
                "base:already_closed"
            },
            life::display_name(sim, c),
        ));
    }
    let held_by = enclosing(sim, c)
        .last()
        .and_then(|h| space::container(sim, *h))
        .or_else(|| space::container(sim, c));
    if held_by.is_some_and(|h| h != actor && life::is_person(sim, h)) {
        return Err(Refusal::new(
            "base:held_by_someone",
            life::display_name(sim, c),
        ));
    }
    if space::place_of(sim, c) != space::place_of(sim, actor) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, c),
        ));
    }
    if enclosing(sim, c).iter().any(|e| is_closed(sim, *e)) {
        return Err(Refusal::new("base:closed", life::display_name(sim, c)));
    }
    Ok(())
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Closure>("base:Closure")?;
    sim.component::<Glimpses>("base:Glimpses")?;
    sim.observable::<Toggled>("base:Toggled")?;
    for (id, open) in [("base:open", true), ("base:close", false)] {
        define(
            sim,
            ActionDef::new(id)
                .form(Form::new().object("container", &["base:Closure"]))
                .validate(move |sim, actor, req| validate(sim, actor, req, open))
                .duration(|_, _, _, _| Duration::secs(2))
                .effect(move |sim, actor, req, _| {
                    set_open(sim, actor, req.targets[0], open);
                    Step::Done
                }),
        )?;
    }
    crate::interact::add_offers(sim, |sim, actor, thing, out| {
        if let Some(c) = closure(sim, thing)
            && space::place_of(sim, thing) == space::place_of(sim, actor)
        {
            out.push(crate::interact::Offer::new(
                ActionRequest::new(if c.open { "base:close" } else { "base:open" }).target(thing),
                crate::interact::PRIMARY,
            ));
        }
    });
    // Whatever an act involves that is in closed containers is reached into; what it leaves in a container,
    // its actor knows is there.
    sim.subscribe::<agency::ActionStarted>(|sim, s| {
        for e in s.request.involved() {
            if sim.is_alive(e) && !space::is_place(sim, e) && !life::is_person(sim, e) {
                reach_into(sim, e);
            }
        }
    });
    sim.subscribe::<agency::ActionCompleted>(|sim, s| {
        for e in s.request.involved() {
            if !sim.is_alive(e) || space::is_place(sim, e) || life::is_person(sim, e) {
                continue;
            }
            if let Some(c) = space::container(sim, e)
                && !space::is_place(sim, c)
                && !life::is_person(sim, c)
            {
                look_in(sim, s.actor, c);
            }
        }
    });
    Ok(())
}
