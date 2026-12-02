//! What a person can do with a thing in front of them, ranked: the obvious thing first.
//!
//! [`offers`] lists requests involving a thing for an actor, each with a weight. Everything the thing
//! affords is offered (a sink is used to wash, a television to watch something; oneself, to cry or
//! reminisce; the place one is in, to cook or to work). Base adds going to a place, talking to a person,
//! taking things, putting down what one has, putting something into a container, and talking about
//! anything; mods add the operations of theirs a thing is for, weighted ([`add_offers`]: food is eaten, a
//! garment put on or taken off, goods bought, a container opened). What the actor's own decision hooks
//! would consider now gains weight. The first offer at or above [`PRIMARY`] is the thing's primary
//! interaction: what a click on it does. [`afforded_around`] is everything what is with the actor affords.
//!
//! Offers are suggestions for composing, like [`crate::decide::options`]; nothing here restricts what the
//! actor may request.

use crate::agency::{self, ActionRequest};
use crate::{builtin, decide, invariant};
use crate::{life, matter, space};
use flecs_ecs::prelude::*;
use serde::Serialize;
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

/// Weight from which an offer is what a click on the thing does.
pub const PRIMARY: f32 = 10.0;
/// Weight an offer gains when the actor's decision hooks would consider it now.
const PROPOSED: f32 = 3.0;

/// Where the thing goes in a request that does not already name it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case", tag = "kind", content = "index")]
pub enum At {
    Target(usize),
    Refs(usize),
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Offer {
    /// The request, as complete as the offerer can make it.
    pub request: ActionRequest,
    /// The slot the thing fills, when `request` does not name it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<At>,
    pub weight: f32,
}

impl Offer {
    pub fn new(request: ActionRequest, weight: f32) -> Self {
        Offer {
            request,
            at: None,
            weight,
        }
    }
}

/// An offer as clients get it: whether it could be done as it stands.
#[derive(Serialize, Clone, Debug)]
pub struct Offered {
    #[serde(flatten)]
    pub offer: Offer,
    pub ok: bool,
    pub primary: bool,
}

pub type Offerer = Rc<dyn Fn(&Sim, Ent, Ent, &mut Vec<Offer>)>;

#[derive(Default)]
pub struct Offerers(Vec<Offerer>);

/// Adds what `actor` might do with `thing`. Keep it cheap: it runs whenever a player looks at a thing.
pub fn add_offers(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Vec<Offer>) + 'static) {
    sim.res_mut::<Offerers>().0.push(Rc::new(f));
}

/// What `actor` might do with `thing`, heaviest first, each request once.
pub fn offers(sim: &Sim, actor: Ent, thing: Ent) -> Vec<Offered> {
    let mut out = Vec::new();
    if !sim.is_alive(thing) || !sim.is_alive(actor) {
        return Vec::new();
    }
    for f in sim.res::<Offerers>().0.clone() {
        f(sim, actor, thing, &mut out);
    }
    afforded(sim, actor, thing, &mut out);
    let proposed: Vec<ActionRequest> = decide::options(sim, actor)
        .into_iter()
        .filter(|r| r.involved().any(|e| e == thing))
        .collect();
    for r in proposed {
        match out
            .iter_mut()
            .find(|o| o.at.is_none() && same_act(&o.request, &r))
        {
            Some(o) => o.weight += PROPOSED,
            None => out.push(Offer::new(r, PROPOSED)),
        }
    }
    // A bare offer of what a fuller one already offers (an affordance a mod offered with its details) says
    // nothing more.
    let mut kept: Vec<Offer> = Vec::with_capacity(out.len());
    for o in out {
        match kept.iter_mut().find(|k| {
            (k.request == o.request && k.at == o.at)
                || (k.at.is_none() && o.at.is_none() && bare_of(&o.request, &k.request))
        }) {
            Some(k) => k.weight = k.weight.max(o.weight),
            None => {
                let fuller = kept.iter().position(|k| {
                    k.at.is_none() && o.at.is_none() && bare_of(&k.request, &o.request)
                });
                match fuller {
                    Some(i) => {
                        let w = kept[i].weight.max(o.weight);
                        kept[i] = Offer { weight: w, ..o };
                    }
                    None => kept.push(o),
                }
            }
        }
    }
    // Nothing the minor/adult invariant forbids is offered at all.
    kept.retain(|o| {
        !agency::is_sexual(sim, actor, &o.request)
            || invariant::check(
                sim,
                std::iter::once(actor)
                    .chain(o.request.involved())
                    .chain([thing]),
            )
            .is_ok()
    });
    kept.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let mut primary_given = false;
    kept.into_iter()
        .map(|offer| {
            let ok = offer.at.is_none() && agency::check(sim, actor, &offer.request).is_ok();
            let primary = !primary_given && offer.weight >= PRIMARY;
            primary_given |= primary;
            Offered { offer, ok, primary }
        })
        .collect()
}

/// Whether two requests do the same thing to the same things, whatever annotations they carry.
fn same_act(a: &ActionRequest, b: &ActionRequest) -> bool {
    a.action == b.action && a.how == b.how && a.targets == b.targets && a.refs == b.refs
}

/// Whether `bare` names only what `full` names first: the same way of doing it with the same affording
/// thing, and nothing else.
fn bare_of(bare: &ActionRequest, full: &ActionRequest) -> bool {
    bare.how.is_some()
        && bare.action == full.action
        && bare.how == full.how
        && bare.refs.is_empty()
        && (bare.params.is_null() || bare.params.as_object().is_some_and(|m| m.is_empty()))
        && bare.targets.len() <= full.targets.len()
        && full.targets.starts_with(&bare.targets)
        && bare != full
}

/// Everything what is with `actor` affords them: themselves, the place they are in, the people and things
/// there and what they carry, each way of doing something once per thing that offers it. What is
/// elsewhere (a workplace across town, a phone left at home) affords nothing until one is with it.
pub fn afforded_around(sim: &Sim, actor: Ent) -> Vec<ActionRequest> {
    if !sim.is_alive(actor) {
        return Vec::new();
    }
    let mut things = vec![actor];
    things.extend(space::place_of(sim, actor));
    things.extend(
        crate::refer::labelled_referents(sim, actor)
            .into_iter()
            .filter(|(_, labels)| {
                labels
                    .iter()
                    .any(|l| matches!(l.as_str(), "base:here" | "base:carried"))
            })
            .map(|(e, _)| e),
    );
    let mut offers = Vec::new();
    for t in things {
        afforded(sim, actor, t, &mut offers);
    }
    let mut out: Vec<ActionRequest> = Vec::with_capacity(offers.len());
    for o in offers {
        if !out.contains(&o.request) && !forbidden(sim, actor, &o.request) {
            out.push(o.request);
        }
    }
    out
}

/// Whether the minor/adult invariant forbids a request outright, so that it is not offered at all.
fn forbidden(sim: &Sim, actor: Ent, req: &ActionRequest) -> bool {
    agency::is_sexual(sim, actor, req)
        && invariant::check(sim, std::iter::once(actor).chain(req.involved())).is_err()
}

/// Everything `thing` affords `actor`, with the thing as what affords it (what the place the actor is in
/// affords names no place); oneself also affords what the actor does with no target.
fn afforded(sim: &Sim, actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    for d in agency::afforded_by(sim, actor, thing) {
        let Some(a) = &d.afforded else { continue };
        let req = ActionRequest::afforded(&a.op, &d.id);
        out.push(Offer::new(
            if a.here { req } else { req.target(thing) },
            0.0,
        ));
    }
    if thing == actor {
        for d in agency::own(sim) {
            let Some(a) = &d.afforded else { continue };
            out.push(Offer::new(ActionRequest::afforded(&a.op, &d.id), 0.0));
        }
    }
}

/// Base's own: go to a place, talk to a person, take what is within reach, put down what one carries, put
/// something into a container, talk about anything.
fn base_offers(sim: &Sim, actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    if thing == actor {
        return;
    }
    let v = thing.view(&sim.world);
    if v.has(space::Place::id()) {
        if !space::place_of(sim, actor).is_some_and(|h| space::arrives(sim, h, thing)) {
            out.push(Offer::new(
                ActionRequest::new("base:go").target(thing),
                PRIMARY,
            ));
        }
        return;
    }
    if life::is_person(sim, thing) {
        // Talking to someone: the act left open, and each act one could say to them.
        out.push(Offer::new(
            ActionRequest::new("base:speak").target(thing),
            PRIMARY,
        ));
        let mut acts = Vec::new();
        sim.world
            .each_entity::<&builtin::SpeechAct>(|e, _| acts.push(Ent::from(e)));
        for a in acts {
            if let Some(def) = sim.defs.name_of(a) {
                out.push(Offer::new(
                    ActionRequest::new("base:speak")
                        .target(thing)
                        .param("act", def),
                    0.5,
                ));
            }
        }
        return;
    }
    // Something to put things in: what is put there is for the actor to say.
    if v.has(matter::Container::id()) && crate::carry::within_reach(sim, actor, thing) {
        out.push(Offer {
            request: ActionRequest::new("base:put"),
            at: Some(At::Target(1)),
            weight: 0.0,
        });
    }
    if matter::is_item(sim, thing) {
        if space::container(sim, thing) == Some(actor) {
            out.push(Offer::new(
                ActionRequest::new("base:put").target(thing),
                2.0,
            ));
        } else if space::place_of(sim, thing) == space::place_of(sim, actor) {
            out.push(Offer::new(
                ActionRequest::new("base:take").target(thing),
                4.0,
            ));
        }
    }
    // Talking about something is always possible, and never the point of a thing.
    out.push(Offer {
        request: ActionRequest::new("base:speak"),
        at: Some(At::Refs(0)),
        weight: -1.0,
    });
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Offerers::default());
    add_offers(sim, base_offers);
}
