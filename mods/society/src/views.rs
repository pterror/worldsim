//! What society adds to what a person perceives and knows: whose a place is to them (their home, someone
//! else's, a shop and whether it is open), a price on what is for sale, what they know is in the
//! cupboards of their own household, what a shop has on show, and the jobs they hold as things they can
//! name. Buying is what a click on something for sale does.

use crate::{business, household, jobs, property};
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::{self, Offer};
use worldsim_base::perceive::{self, Access, Percept};
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::{closure, life, refer, space};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};

/// An amount of money as people say it: "£4", "£2.50".
pub fn price_words(cents: i64) -> String {
    if cents % 100 == 0 {
        format!("£{}", cents / 100)
    } else {
        format!("£{}.{:02}", cents / 100, cents % 100)
    }
}

/// Who someone is to `observer`, in a possessive: "your", "Maria's"; `None` when the observer does not
/// know them by name.
fn whose(sim: &Sim, observer: Ent, owner: Ent) -> Option<Rich> {
    if property::acts_for(sim, observer, owner) {
        return Some(Rich::text("your"));
    }
    if !life::is_person(sim, owner) {
        return None;
    }
    let n = perceive::name(sim, observer, owner);
    n.noun
        .is_empty()
        .then(|| Rich::ent(owner, possessive(&n.text.plain())))
}

fn possessive(name: &str) -> String {
    if name.ends_with('s') {
        format!("{name}'")
    } else {
        format!("{name}'s")
    }
}

/// Whose a place is, as the observer knows it: a room by whom it is kept for ("your bedroom", "Sofia and
/// Leo's room"), any other room by whose home it is in ("your hall", "Sam's hall"). People the observer
/// does not know by name say nothing.
fn features(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<perceive::Feature>) {
    if !space::is_place(sim, seen) {
        return;
    }
    let assigned = property::assigned_to(sim, seen);
    if !assigned.is_empty() {
        let words = if assigned.contains(&observer) {
            Some("your".to_string())
        } else {
            let names: Option<Vec<String>> = assigned
                .iter()
                .map(|a| {
                    let n = perceive::name(sim, observer, *a);
                    n.noun.is_empty().then(|| n.text.plain())
                })
                .collect();
            names.map(|ns| {
                let all = Rich::list(ns.into_iter().map(Rich::text)).plain();
                possessive(&all)
            })
        };
        if let Some(words) = words {
            let mut ids: Vec<String> = assigned.iter().map(|a| a.0.to_string()).collect();
            ids.sort();
            out.push(perceive::Feature {
                key: "society:kept_for".into(),
                value: ids.join(","),
                words,
                attach: perceive::Attach::Det,
                rank: 3,
            });
        }
    }
    if let Some(d) = property::dwelling_of(sim, seen) {
        let words = if household::home_of(sim, observer) == Some(d) {
            Some("your".to_string())
        } else {
            property::possessor(sim, seen)
                .and_then(|o| whose(sim, observer, o))
                .map(|w| w.plain())
        };
        if let Some(words) = words {
            out.push(perceive::Feature {
                key: "society:home".into(),
                value: d.0.to_string(),
                words,
                attach: perceive::Attach::Det,
                rank: 10,
            });
        }
    }
}

/// A job by its title.
fn namer(sim: &Sim, _observer: Ent, seen: Ent, n: &mut perceive::Naming) {
    if let Some(job) = seen.view(&sim.world).try_cloned::<&jobs::Position>() {
        n.text = Rich::text(job.title.clone());
        n.noun = job.title;
    }
}

fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    let v = seen.view(&sim.world);
    if let Some(job) = v.try_cloned::<&jobs::Position>() {
        p.icon = "mdi:briefcase".into();
        if sim.is_alive(job.workplace) {
            p.glance(
                "society:workplace",
                "",
                Rich::seq([
                    Rich::text("at "),
                    perceive::reference(sim, observer, job.workplace),
                ]),
            );
        }
        p.detail(
            "society:wage",
            "pay",
            format!("{} an hour", price_words(job.wage_cents_per_hour)),
        );
        return;
    }
    if v.has(space::Place::id()) {
        if let Some(d) = property::dwelling_of(sim, seen) {
            if household::home_of(sim, observer) == Some(d) {
                p.detail("society:whose", "", "your home");
            } else if let Some(o) = property::possessor(sim, seen)
                && let Some(w) = whose(sim, observer, o)
            {
                p.detail("society:whose", "", Rich::seq([w, Rich::text(" home")]));
            }
        }
        let mut shops = Vec::new();
        sim.world.each_entity::<&business::Shop>(|e, s| {
            if s.shelf == seen || space::place_of(sim, s.shelf) == Some(seen) {
                shops.push(Ent::from(e));
            }
        });
        for b in shops {
            let open = business::is_open(sim, b, sim.now());
            p.glance(
                "society:shop",
                "",
                Span::new()
                    .text(if open { "open" } else { "closed" })
                    .tone(if open { Tone::Good } else { Tone::Dim }),
            );
        }
        return;
    }
    if let Some((_, line)) = business::for_sale(sim, seen) {
        p.glance(
            "society:price",
            "",
            Span::new().text(price_words(line.price_cents)).strong(),
        );
        return;
    }
    if observer != seen
        && !life::is_person(sim, seen)
        && let Some(o) = property::explicit_owner(sim, seen)
        && o != observer
        && life::is_person(sim, o)
        && !property::acts_for(sim, observer, o)
        && let n = perceive::name(sim, observer, o)
        && n.noun.is_empty()
    {
        p.detail("society:owner", "belongs to", Rich::ent(o, n.text));
    }
}

/// A shop's goods are on show to anyone in it, behind glass doors or not.
fn access(sim: &Sim, observer: Ent, container: Ent) -> Option<Access> {
    if life::is_person(sim, container) || container.view(&sim.world).has(space::Place::id()) {
        return None;
    }
    let owner = property::owner_of(sim, container)?;
    if container.view(&sim.world).has(business::Shop::id()) || business::shop(sim, owner).is_some()
    {
        let here = space::place_of(sim, observer);
        return (here.is_some() && here == space::place_of(sim, container)).then_some(Access::Seen);
    }
    None
}

/// Someone who lives somewhere has looked in its cupboards: they know what was in every container of their
/// home when they came to be part of the world.
pub fn know_home(sim: &Sim, who: Ent) {
    let Some(home) = household::home_of(sim, who) else {
        return;
    };
    let mut stack: Vec<Ent> = property::dwelling_places(sim, home)
        .into_iter()
        .flat_map(|p| space::contents(sim, p))
        .collect();
    while let Some(e) = stack.pop() {
        if life::is_person(sim, e) || space::is_place(sim, e) {
            continue;
        }
        let inner = space::contents(sim, e);
        if !inner.is_empty() {
            closure::look_in(sim, who, e);
            stack.extend(inner);
        }
    }
}

/// Someone's things go in the room that is theirs (a wardrobe of Maria's clothes in her bedroom), and so do
/// they.
fn placement(sim: &Sim, thing: Ent, rooms: &[Ent]) -> Option<Ent> {
    let who = if life::is_person(sim, thing) {
        thing
    } else {
        property::explicit_owner(sim, thing)
            .or_else(|| {
                space::contents(sim, thing)
                    .into_iter()
                    .find_map(|e| property::explicit_owner(sim, e))
            })
            .filter(|o| life::is_person(sim, *o))?
    };
    rooms
        .iter()
        .copied()
        .find(|r| property::assigned_to(sim, *r).contains(&who))
}

fn offers(sim: &Sim, _actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    if business::for_sale(sim, thing).is_some() {
        out.push(Offer::new(
            ActionRequest::new("society:buy").target(thing),
            interact::PRIMARY,
        ));
    }
}

pub(crate) fn register(sim: &mut Sim) {
    perceive::add_namer(sim, namer);
    perceive::add_features(sim, features);
    perceive::add_view(sim, view);
    perceive::add_access(sim, access);
    space::add_placement(sim, placement);
    sim.subscribe::<worldsim_base::Appeared>(|sim, a| know_home(sim, a.who));
    interact::add_offers(sim, offers);
    refer::add_source(sim, |sim, actor, out| {
        for j in jobs::jobs(sim, actor) {
            if sim.is_alive(j.position) {
                out.push((j.position, "society:job".to_string()));
            }
        }
    });
}
