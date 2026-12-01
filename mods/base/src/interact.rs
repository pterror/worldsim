//! What a person can do with a thing in front of them, ranked: the obvious thing first.
//!
//! [`offers`] lists requests involving a thing for an actor, each with a weight. Mods add the offers that
//! are what their things are for ([`add_offers`]: food is eaten, a garment put on or taken off, a toilet
//! used, a container opened); base adds going to a place, talking to a person, taking and putting down
//! things, and, for every action whose form has a slot the thing fits, that action with the thing in that
//! slot. What the actor's own decision hooks would consider now gains weight. The first offer at or above
//! [`PRIMARY`] is the thing's primary interaction: what a click on it does.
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
    generic(sim, thing, &mut out);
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
    let mut kept: Vec<Offer> = Vec::with_capacity(out.len());
    for o in out {
        match kept
            .iter_mut()
            .find(|k| k.request == o.request && k.at == o.at)
        {
            Some(k) => k.weight = k.weight.max(o.weight),
            None => kept.push(o),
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
    a.action == b.action && a.targets == b.targets && a.refs == b.refs
}

fn has_name(sim: &Sim, e: Ent, name: &str) -> bool {
    sim.names
        .id(name)
        .is_some_and(|id| e.view(&sim.world).has(Entity::new(id)))
}

fn fits(sim: &Sim, e: Ent, with_any: &[String]) -> bool {
    with_any.is_empty() || with_any.iter().any(|n| has_name(sim, e, n))
}

/// Every action whose form has a slot `thing` fits, with `thing` in the first such slot. Slots that take
/// anything at all (a remark's "about") are left out: everything fits them, so they say nothing about
/// this thing.
fn generic(sim: &Sim, thing: Ent, out: &mut Vec<Offer>) {
    let defs: Vec<_> = sim
        .res::<agency::Actions>()
        .defs()
        .filter_map(|d| d.form.clone().map(|f| (d.id.clone(), f)))
        .collect();
    for (id, form) in defs {
        let target = form
            .targets
            .iter()
            .position(|s| !s.with_any.is_empty() && fits(sim, thing, &s.with_any));
        let at = match target {
            Some(i) => At::Target(i),
            None => match form
                .refs
                .iter()
                .position(|s| !s.with_any.is_empty() && fits(sim, thing, &s.with_any))
            {
                Some(i) => At::Refs(i),
                None => continue,
            },
        };
        if out.iter().any(|o| {
            o.at.is_none() && o.request.action == id && o.request.involved().any(|e| e == thing)
        }) {
            continue;
        }
        out.push(Offer {
            request: ActionRequest::new(&id),
            at: Some(at),
            weight: 0.0,
        });
    }
}

/// Base's own: go to a place, talk to a person, take what is within reach, put down what one carries.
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
    if matter::is_item(sim, thing) {
        if space::container(sim, thing) == Some(actor) {
            out.push(Offer::new(
                ActionRequest::new("base:drop").target(thing),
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
