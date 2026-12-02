//! Ownership, possession and access: who owns what, who may use or enter it, and locks.
//!
//! - **Ownership** is the relation `(OwnedBy, owner)`; an owner is a person, a household, a business, an
//!   institution or a coarse population (a populated place, standing for its residents collectively).
//! - **Possession** of a place goes to its tenant if it is let, else its owner. A thing with no owner of
//!   its own belongs to whoever carries it, or else to whoever possesses the place it is in: the food in a
//!   rented flat's fridge is the tenants', not the landlord's who owns the fridge. Ownership becomes
//!   explicit whenever a thing is taken or bought, so it follows the thing.
//! - **Access** answers [`worldsim_base::access::permitted`] for the whole simulation. It is normative:
//!   NPCs keep to it, and breaking it is what norms and laws react to.
//! - **Locks** are physical: a [`Lockable`] place cannot be entered by anyone not permitted to enter it,
//!   unless they force the way in.

use crate::household::{self, Household};
use crate::{business, jobs};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::population::Member;
use worldsim_base::{Refusal, access, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// `(OwnedBy, owner)`, exclusive.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct OwnedBy;

/// A home: the place you enter it by, listing every place that belongs to it.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Dwelling {
    pub places: Vec<Ent>,
}

/// `(PartOf, dwelling)`: derived from [`Dwelling`] when the world is ready.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct PartOf;

/// `(AssignedTo, person)` on a room: the people whose room it is (a bedroom).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct AssignedTo;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rule {
    /// Anyone (streets, parks, a library).
    Public,
    /// Its possessor's household and their guests. Places without an [`Access`] are public if nobody
    /// possesses them and private otherwise.
    #[default]
    Private,
    /// Open to the public while the business is open; to its staff and owners always.
    Business { business: Ent },
    /// Staff and owners of the business only (a stock room, a staff room).
    Staff { business: Ent },
    /// Anyone without a home of their own.
    Shelter,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Access {
    #[serde(flatten)]
    pub rule: Rule,
}

/// A place with a door that locks against everyone not permitted to enter.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Lockable;

/// Entry forced through a lock: `who` may pass it until `until`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Forced {
    pub entries: Vec<(Ent, i64)>,
}

/// People a household has let in, until when.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Guests {
    pub list: Vec<Guest>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Guest {
    pub who: Ent,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub until: Time,
}

pub fn explicit_owner(sim: &Sim, e: Ent) -> Option<Ent> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).target(OwnedBy::id(), 0).map(Ent::from)
}

pub fn set_owner(sim: &Sim, e: Ent, owner: Ent) {
    e.view(&sim.world).add((OwnedBy::id(), owner.0));
}

pub fn clear_owner(sim: &Sim, e: Ent) {
    e.view(&sim.world)
        .remove((OwnedBy::id(), flecs::Wildcard::ID));
}

/// Everything owned outright by `owner`.
pub fn owned_by(sim: &Sim, owner: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with((OwnedBy::id(), owner.0))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

/// The dwelling a place belongs to, if any: itself, the dwelling that lists it, or the nearest place it is
/// within that is one (the rooms of a house).
pub fn dwelling_of(sim: &Sim, place: Ent) -> Option<Ent> {
    let mut cur = place;
    for _ in 0..16 {
        let v = cur.view(&sim.world);
        if v.has(Dwelling::id()) {
            return Some(cur);
        }
        if let Some(d) = v.target(PartOf::id(), 0) {
            return Some(Ent::from(d));
        }
        cur = space::container(sim, cur).filter(|c| space::is_place(sim, *c))?;
    }
    None
}

/// Every place of a dwelling: the ones it lists and every place within them.
pub fn dwelling_places(sim: &Sim, dwelling: Ent) -> Vec<Ent> {
    let mut out = vec![dwelling];
    if let Some(d) = dwelling.view(&sim.world).try_cloned::<&Dwelling>() {
        out.extend(d.places.into_iter().filter(|p| *p != dwelling));
    }
    let mut i = 0;
    while i < out.len() {
        for p in space::sub_places(sim, out[i]) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        i += 1;
    }
    out
}

/// `place` and the places it is within, innermost first.
fn place_chain(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut out = vec![place];
    while out.len() < 16 {
        match space::container(sim, out[out.len() - 1]).filter(|c| space::is_place(sim, *c)) {
            Some(c) => out.push(c),
            None => break,
        }
    }
    out
}

/// The access rule of the nearest of `place` and the places it is within that has one: a room of a shop
/// is open when the shop is.
fn access_rule(sim: &Sim, place: Ent) -> Option<Rule> {
    place_chain(sim, place)
        .into_iter()
        .find_map(|p| p.view(&sim.world).try_cloned::<&Access>())
        .map(|a| a.rule)
}

/// The explicit owner of `place` or of the nearest place it is within that has one.
fn place_owner(sim: &Sim, place: Ent) -> Option<Ent> {
    place_chain(sim, place)
        .into_iter()
        .find_map(|p| explicit_owner(sim, p))
}

/// Who has the use of a place: the tenant of its dwelling if let, else its owner.
pub fn possessor(sim: &Sim, place: Ent) -> Option<Ent> {
    if let Some(d) = dwelling_of(sim, place) {
        if let Some(tenant) = household::lease(sim, d)
            .map(|l| l.tenant)
            .filter(|t| !t.is_none())
        {
            return Some(tenant);
        }
        if let Some(o) = place_owner(sim, place).or_else(|| explicit_owner(sim, d)) {
            return Some(o);
        }
    }
    place_owner(sim, place)
}

/// Whose a thing is: its own owner, else whoever carries it, else whoever possesses its place.
pub fn owner_of(sim: &Sim, e: Ent) -> Option<Ent> {
    if let Some(o) = explicit_owner(sim, e) {
        return Some(o);
    }
    if e.view(&sim.world).has(space::Place::id()) {
        return possessor(sim, e);
    }
    let mut cur = space::container(sim, e);
    while let Some(c) = cur {
        if life::is_person(sim, c) {
            return Some(c);
        }
        if c.view(&sim.world).has(space::Place::id()) {
            return possessor(sim, c);
        }
        cur = space::container(sim, c);
    }
    None
}

/// Makes a thing's implicit owner explicit, so that it stays theirs wherever it goes.
pub fn settle_owner(sim: &Sim, e: Ent) {
    if explicit_owner(sim, e).is_none()
        && let Some(o) = owner_of(sim, e)
    {
        set_owner(sim, e, o);
    }
}

/// Whether `who` counts as `owner` for using its things and entering its places.
pub fn acts_for(sim: &Sim, who: Ent, owner: Ent) -> bool {
    if who == owner {
        return true;
    }
    let v = owner.view(&sim.world);
    if v.has(Household::id()) {
        return household::household_of(sim, who) == Some(owner);
    }
    if v.has(business::Business::id()) {
        return jobs::works_for(sim, who, owner)
            || business::is_owner(sim, who, owner)
            || crate::school::attends(sim, who, owner);
    }
    if v.has(worldsim_base::population::Populated::id()) {
        return who
            .view(&sim.world)
            .try_cloned::<&Member>()
            .is_some_and(|m| m.population == owner);
    }
    if life::is_person(sim, owner) {
        // Family share what is theirs; housemates who are not family do not.
        let same_household = household::household_of(sim, who).is_some()
            && household::household_of(sim, who) == household::household_of(sim, owner);
        return household::is_partner(sim, who, owner)
            || household::is_guardian(sim, who, owner)
            || (same_household && household::is_kin(sim, who, owner));
    }
    false
}

fn is_guest(sim: &Sim, household: Ent, who: Ent) -> bool {
    let now = sim.now();
    household
        .view(&sim.world)
        .try_cloned::<&Guests>()
        .is_some_and(|g| g.list.iter().any(|x| x.who == who && x.until > now))
}

pub fn has_home(sim: &Sim, who: Ent) -> bool {
    household::household_of(sim, who)
        .and_then(|h| household::home(sim, h))
        .is_some()
}

/// Whether `who` may enter `place`.
pub fn may_enter(sim: &Sim, who: Ent, place: Ent) -> bool {
    let rule = access_rule(sim, place);
    let possessor = possessor(sim, place);
    let rule = match rule {
        Some(r) => r,
        None if possessor.is_none() => Rule::Public,
        None => Rule::Private,
    };
    let base = match rule {
        Rule::Public => true,
        Rule::Shelter => !has_home(sim, who),
        Rule::Business { business } => {
            business::is_open(sim, business, sim.now()) || acts_for(sim, who, business)
        }
        Rule::Staff { business } => acts_for(sim, who, business),
        Rule::Private => possessor.is_none_or(|p| acts_for(sim, who, p) || is_guest(sim, p, who)),
    };
    if !base {
        return false;
    }
    // A room of one's own: housemates keep out unless it is their partner's or their child's.
    let assigned = assigned_to(sim, place);
    assigned.is_empty()
        || assigned.iter().any(|&a| {
            a == who || household::is_partner(sim, who, a) || household::is_guardian(sim, who, a)
        })
        || possessor.is_some_and(|p| is_guest(sim, p, who))
}

pub fn assigned_to(sim: &Sim, room: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let v = room.view(&sim.world);
    let mut i = 0;
    while let Some(t) = v.target(AssignedTo::id(), i) {
        out.push(Ent::from(t));
        i += 1;
    }
    out
}

/// Whether `who` may use the thing `item`.
pub fn may_use(sim: &Sim, who: Ent, item: Ent) -> bool {
    let shelter =
        space::place_of(sim, item).is_some_and(|p| access_rule(sim, p) == Some(Rule::Shelter));
    if shelter {
        return !has_home(sim, who);
    }
    let Some(owner) = owner_of(sim, item) else {
        return true;
    };
    if business::for_sale(sim, item).is_some() {
        return false;
    }
    if acts_for(sim, who, owner) {
        return true;
    }
    let v = owner.view(&sim.world);
    if v.has(crate::money::Sovereign::id()) && !v.has(business::Business::id()) {
        // Public property: benches, the shelter's beds.
        return true;
    }
    // Tenants use the furnishings the landlord leaves in what they rent.
    let place = space::place_of(sim, item);
    place.is_some_and(|p| {
        possessor(sim, p).is_some_and(|pos| pos != owner && acts_for(sim, who, pos))
            && dwelling_of(sim, p)
                .and_then(|d| explicit_owner(sim, d))
                .is_some_and(|landlord| landlord == owner)
    })
}

fn forbids(sim: &Sim, who: Ent, thing: Ent) -> bool {
    if !sim.is_alive(thing) || !life::is_person(sim, who) {
        return false;
    }
    let v = thing.view(&sim.world);
    if v.has(space::Place::id()) {
        return !may_enter(sim, who, thing);
    }
    if life::is_person(sim, thing) {
        return false;
    }
    !may_use(sim, who, thing)
}

fn locked_against(sim: &Sim, who: Ent, place: Ent) -> bool {
    if !place.view(&sim.world).has(Lockable::id()) || may_enter(sim, who, place) {
        return false;
    }
    let now = sim.now().0;
    !place
        .view(&sim.world)
        .try_cloned::<&Forced>()
        .is_some_and(|f| f.entries.iter().any(|(w, until)| *w == who && *until > now))
}

/// The first locked place on the way from `who`'s place to `to`, if any: a place entered on the way, or a
/// place it is within that the way enters from outside (the front door of a house is the house's lock).
/// A lock keeps people out, not in: whoever is inside the building a locked room is in may pass through
/// it on the way out of the building.
pub fn locked_on_route(sim: &Sim, who: Ent, to: Ent) -> Option<Ent> {
    let here = space::place_of(sim, who)?;
    let leaving = |c: Ent| {
        space::container(sim, c)
            .filter(|b| space::is_place(sim, *b))
            .is_some_and(|b| space::is_within(sim, here, b) && !space::arrives(sim, to, b))
    };
    let mut prev = here;
    for (p, _) in space::route(sim, here, to)? {
        let entered = place_chain(sim, p)
            .into_iter()
            .take_while(|c| !space::arrives(sim, prev, *c));
        for c in entered {
            if locked_against(sim, who, c) && !leaving(c) {
                return Some(c);
            }
        }
        prev = p;
    }
    None
}

/// Grants entry to guests of `household` for `hours`.
pub fn admit(sim: &Sim, household: Ent, guests: &[Ent], hours: u64) {
    let until = sim.now() + Duration::hours(hours);
    let now = sim.now();
    let mut g = household
        .view(&sim.world)
        .try_cloned::<&Guests>()
        .unwrap_or_default();
    g.list.retain(|x| x.until > now && !guests.contains(&x.who));
    g.list
        .extend(guests.iter().map(|&who| Guest { who, until }));
    household.view(&sim.world).set(g);
}

pub fn dismiss(sim: &Sim, household: Ent, guests: &[Ent]) {
    if let Some(mut g) = household.view(&sim.world).try_cloned::<&Guests>() {
        g.list.retain(|x| !guests.contains(&x.who));
        household.view(&sim.world).set(g);
    }
}

/// Monetary value of a thing to its owner, for restitution: its shop price if some shop sells its kind,
/// else a nominal amount.
pub fn value_cents(sim: &Sim, item: Ent) -> i64 {
    business::kind_of(sim, item)
        .and_then(|k| business::going_price(sim, k))
        .unwrap_or(500)
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.relation::<OwnedBy>("society:OwnedBy")?;
    sim.world.component::<OwnedBy>().add(flecs::Exclusive);
    sim.relation::<PartOf>("society:PartOf")?;
    sim.world.component::<PartOf>().add(flecs::Exclusive);
    sim.relation::<AssignedTo>("society:AssignedTo")?;
    sim.component::<Dwelling>("society:Dwelling")?;
    sim.component::<Access>("society:Access")?;
    sim.tag::<Lockable>("society:Lockable")?;
    sim.component::<Forced>("society:Forced")?;
    sim.component::<Guests>("society:Guests")?;

    access::add_rule(sim, forbids);
    agency::add_constraint(sim, |sim, actor, req| {
        if req.kind() != "base:go" {
            return Ok(());
        }
        match req
            .targets
            .first()
            .and_then(|to| locked_on_route(sim, actor, *to))
        {
            Some(p) => Err(Refusal::new("society:locked", life::display_name(sim, p))),
            None => Ok(()),
        }
    });

    // Taking something fixes whose it is before it moves.
    sim.subscribe::<agency::ActionStarted>(|sim, s| {
        if s.request.kind() == "base:take" {
            for &t in &s.request.targets {
                settle_owner(sim, t);
            }
        }
    });

    // Forcing a door: noisy, slow, and an offence wherever the law says so.
    agency::define(
        sim,
        ActionDef::new("society:force_entry")
            .of(USE)
            .by(&["base:Place"])
            .when(locked_against)
            .form(worldsim_base::form::Form::new().target("into", &["base:Place"]))
            .validate(|sim, actor, req| {
                let [place] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [place]"));
                };
                let here = space::place_of(sim, actor)
                    .ok_or_else(|| Refusal::new("base:nowhere", "actor is not in a place"))?;
                if !space::exits(sim, here).iter().any(|x| x.to == *place) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, *place),
                    ));
                }
                if !locked_against(sim, actor, *place) {
                    return Err(Refusal::new(
                        "society:not_locked",
                        life::display_name(sim, *place),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(3))
            .effect(|sim, actor, req, _| {
                let place = req.targets[0];
                let now = sim.now();
                let until = (now + Duration::hours(2)).0;
                let mut f = place
                    .view(&sim.world)
                    .try_cloned::<&Forced>()
                    .unwrap_or_default();
                f.entries.retain(|(_, u)| *u > now.0);
                f.entries.push((actor, until));
                place.view(&sim.world).set(f);
                Step::Done
            }),
    )?;
    Ok(())
}

/// Called when the world is ready: rooms learn which dwelling they belong to.
pub(crate) fn index_dwellings(sim: &mut Sim) {
    let mut dwellings = Vec::new();
    sim.world
        .each_entity::<&Dwelling>(|e, d| dwellings.push((Ent::from(e), d.places.clone())));
    for (d, places) in dwellings {
        for p in places {
            if p != d {
                p.view(&sim.world).add((PartOf::id(), d.0));
            }
        }
    }
}

pub fn req_targets_forbidden(sim: &Sim, actor: Ent, req: &ActionRequest) -> Vec<Ent> {
    req.targets
        .iter()
        .copied()
        .filter(|t| *t != actor && forbids(sim, actor, *t))
        .collect()
}
