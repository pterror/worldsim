//! Households, families and homes.
//!
//! - A [`Household`] is an entity with [`Funds`] and members (`(MemberOf, household)`, exclusive): the
//!   people who live and keep house together. Its home is a [`Dwelling`] it owns or rents.
//! - Kinship is relations between people: `(ParentOf, child)` and `(PartnerOf, partner)` (both ways).
//!   Romance is the social area's; a couple living together is a partnership here.
//! - A [`Lease`] on a dwelling lets it to a tenant for rent; a [`Mortgage`] charges an owner; [`Bills`]
//!   are the running costs (utilities, council tax). Arrears lead to notice and then eviction.
//! - Life events: moving out to rent a home of one's own, moving in with someone who asked, and births
//!   (from [`worldsim_base::life::Birth`]). NPCs decide on these monthly ([`Intents`]); the player does
//!   them through the same actions.

use crate::clock::MS_PER_DAY;
use crate::money::{self, Funds};
use crate::property;
use crate::{Economy, jobs, school};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::life::{self, Birth, PersonName};
use worldsim_base::rng::Rng;
use worldsim_base::{Refusal, WorldStart, calendar, decide, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Household {
    /// Display only.
    pub name: String,
    /// The dwelling it lives in; none if homeless.
    #[serde(default)]
    pub home: Ent,
}

/// `(MemberOf, household)`, exclusive.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct MemberOf;

/// `(ParentOf, child)`.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ParentOf;

/// `(PartnerOf, partner)`, kept on both partners.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct PartnerOf;

/// A dwelling let to a tenant. `tenant` is none while it is vacant.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Lease {
    pub landlord: Ent,
    #[serde(default)]
    pub tenant: Ent,
    pub rent_cents_per_month: i64,
    #[serde(default)]
    pub deposit_cents: i64,
    /// Day of the month rent is due (1–28).
    #[serde(default = "first")]
    pub due_day: u32,
    #[serde(default)]
    pub arrears_cents: i64,
    /// Advertised as available while vacant.
    #[serde(default)]
    pub listed: bool,
    /// When notice to quit was served for arrears.
    #[serde(default)]
    pub notice: Option<i64>,
}

fn first() -> u32 {
    1
}

/// Repayments an owner makes on the dwelling.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Mortgage {
    pub lender: Ent,
    pub payment_cents_per_month: i64,
    pub remaining_cents: i64,
    #[serde(default = "first")]
    pub due_day: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Bill {
    pub payee: Ent,
    pub cents_per_month: i64,
    /// Namespaced code of what it is for (`"society:bill/utilities"`).
    pub purpose: String,
    #[serde(default = "first")]
    pub due_day: u32,
}

/// Running costs of a dwelling, paid by whoever has its use.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Bills {
    pub lines: Vec<Bill>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Intent {
    /// Rent this vacant dwelling and move there.
    MoveOut { dwelling: Ent },
    /// Ask this partner to come and live here.
    AskToLiveTogether { partner: Ent },
    /// Accept an invitation and move into this dwelling.
    MoveIn { dwelling: Ent },
}

/// Life plans an NPC is carrying out.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Intents {
    pub list: Vec<Intent>,
}

/// An invitation to join a household, until when.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LivingInvite {
    pub household: Ent,
    #[serde(with = "calendar::serde_time")]
    pub until: Time,
}

#[derive(Serialize, Clone, Debug)]
pub struct MovedHome {
    pub who: Vec<Ent>,
    pub household: Ent,
    pub from: Option<Ent>,
    pub to: Ent,
}

/// A dwelling's tenant changed: let, vacated, or passed between a coarse population and its households.
#[derive(Serialize, Clone, Debug)]
pub struct TenancyChanged {
    pub dwelling: Ent,
    /// None when vacated.
    pub tenant: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct EvictionNotice {
    pub dwelling: Ent,
    pub tenant: Ent,
    pub arrears_cents: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Evicted {
    pub dwelling: Ent,
    pub tenant: Ent,
}

// ----- queries ---------------------------------------------------------------------------------------

pub fn household_of(sim: &Sim, who: Ent) -> Option<Ent> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world)
        .target(MemberOf::id(), 0)
        .map(Ent::from)
}

pub fn members(sim: &Sim, household: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with((MemberOf::id(), household.0))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out.sort();
    out
}

pub fn adults(sim: &Sim, household: Ent) -> Vec<Ent> {
    members(sim, household)
        .into_iter()
        .filter(|m| life::is_adult(sim, *m))
        .collect()
}

pub fn home(sim: &Sim, household: Ent) -> Option<Ent> {
    household
        .view(&sim.world)
        .try_cloned::<&Household>()
        .map(|h| h.home)
        .filter(|h| !h.is_none() && sim.is_alive(*h))
}

/// The dwelling `who` lives in.
pub fn home_of(sim: &Sim, who: Ent) -> Option<Ent> {
    household_of(sim, who).and_then(|h| home(sim, h))
}

/// Whether `who` is at home (anywhere in their dwelling).
pub fn at_home(sim: &Sim, who: Ent) -> bool {
    let (Some(home), Some(here)) = (home_of(sim, who), space::place_of(sim, who)) else {
        return false;
    };
    is_home(sim, home, here)
}

/// Whether `place` is part of the home `dwelling`: one of its places, or the shared grounds of an estate it
/// belongs to (the courtyard, laundry and shared rooms of a housing estate).
pub fn is_home(sim: &Sim, dwelling: Ent, place: Ent) -> bool {
    property::dwelling_of(sim, place) == Some(dwelling)
        || place
            .view(&sim.world)
            .try_cloned::<&crate::coarse::Estate>()
            .is_some_and(|e| e.dwellings.contains(&dwelling))
}

pub fn lease(sim: &Sim, dwelling: Ent) -> Option<Lease> {
    dwelling.view(&sim.world).try_cloned::<&Lease>()
}

fn related<R: ComponentId>(sim: &Sim, who: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let v = who.view(&sim.world);
    let mut i = 0;
    while let Some(t) = v.target(R::id(), i) {
        out.push(Ent::from(t));
        i += 1;
    }
    out
}

pub fn partners(sim: &Sim, who: Ent) -> Vec<Ent> {
    if !sim.is_alive(who) {
        return Vec::new();
    }
    related::<PartnerOf>(sim, who)
}

pub fn children(sim: &Sim, who: Ent) -> Vec<Ent> {
    if !sim.is_alive(who) {
        return Vec::new();
    }
    related::<ParentOf>(sim, who)
}

pub fn parents(sim: &Sim, child: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with((ParentOf::id(), child.0))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

pub fn is_partner(sim: &Sim, a: Ent, b: Ent) -> bool {
    sim.is_alive(a) && a.view(&sim.world).has((PartnerOf::id(), b.0))
}

/// Whether `adult` is responsible for the minor `child`: a parent, or an adult of the child's household
/// when no parent lives there.
pub fn is_guardian(sim: &Sim, adult: Ent, child: Ent) -> bool {
    if !sim.is_alive(adult) || !sim.is_alive(child) || life::is_adult(sim, child) {
        return false;
    }
    if !life::is_adult(sim, adult) {
        return false;
    }
    if adult.view(&sim.world).has((ParentOf::id(), child.0)) {
        return true;
    }
    let h = household_of(sim, child);
    h.is_some()
        && household_of(sim, adult) == h
        && !parents(sim, child)
            .iter()
            .any(|p| household_of(sim, *p) == h)
}

/// Partners, parent and child, or siblings (sharing a parent).
pub fn is_kin(sim: &Sim, a: Ent, b: Ent) -> bool {
    if !sim.is_alive(a) || !sim.is_alive(b) {
        return false;
    }
    let (va, vb) = (a.view(&sim.world), b.view(&sim.world));
    if is_partner(sim, a, b) || va.has((ParentOf::id(), b.0)) || vb.has((ParentOf::id(), a.0)) {
        return true;
    }
    let pa = parents(sim, a);
    !pa.is_empty() && parents(sim, b).iter().any(|p| pa.contains(p))
}

pub fn set_partners(sim: &Sim, a: Ent, b: Ent) {
    a.view(&sim.world).add((PartnerOf::id(), b.0));
    b.view(&sim.world).add((PartnerOf::id(), a.0));
}

pub fn end_partnership(sim: &Sim, a: Ent, b: Ent) {
    a.view(&sim.world).remove((PartnerOf::id(), b.0));
    b.view(&sim.world).remove((PartnerOf::id(), a.0));
}

// ----- making and unmaking households -------------------------------------------------------------------

pub fn create(sim: &Sim, name: &str, home: Ent) -> Ent {
    sim.world
        .entity()
        .set(Household {
            name: name.to_string(),
            home,
        })
        .set(Funds::default())
        .into()
}

fn join(sim: &Sim, who: Ent, household: Ent) {
    who.view(&sim.world).add((MemberOf::id(), household.0));
}

/// Pays from a household: its own funds first, then its adults' own money. Returns the amount paid.
pub fn pay_from_household(
    sim: &mut Sim,
    household: Ent,
    to: Ent,
    cents: i64,
    purpose: &str,
) -> i64 {
    let mut paid = money::transfer_upto(sim, household, to, cents, purpose);
    for a in adults(sim, household) {
        if paid >= cents {
            break;
        }
        paid += money::transfer_upto(sim, a, to, cents - paid, purpose);
    }
    paid
}

/// Pays on behalf of whoever has the use of a dwelling: a household, a person, a coarse population.
pub fn pay_as(sim: &mut Sim, payer: Ent, to: Ent, cents: i64, purpose: &str) -> i64 {
    if payer.view(&sim.world).has(Household::id()) {
        pay_from_household(sim, payer, to, cents, purpose)
    } else {
        money::transfer_upto(sim, payer, to, cents, purpose)
    }
}

/// Ends a tenancy: the deposit less arrears goes back, what the tenant left there stays theirs, and the
/// dwelling is advertised again.
pub fn end_lease(sim: &mut Sim, dwelling: Ent) {
    let Some(mut l) = lease(sim, dwelling) else {
        return;
    };
    if l.tenant.is_none() {
        return;
    }
    let tenant = l.tenant;
    for place in property::dwelling_places(sim, dwelling) {
        let mut stack = space::contents(sim, place);
        while let Some(e) = stack.pop() {
            if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
                continue;
            }
            if property::explicit_owner(sim, e).is_none() {
                property::set_owner(sim, e, tenant);
            }
            stack.extend(space::contents(sim, e));
        }
    }
    let refund = (l.deposit_cents - l.arrears_cents).max(0);
    money::transfer_upto(sim, l.landlord, tenant, refund, "society:deposit_return");
    l.tenant = Ent::NONE;
    l.arrears_cents = 0;
    l.notice = None;
    l.listed = true;
    dwelling.view(&sim.world).set(l);
    sim.emit(TenancyChanged {
        dwelling,
        tenant: Ent::NONE,
    });
    if let Some(mut h) = tenant.view(&sim.world).try_cloned::<&Household>()
        && h.home == dwelling
    {
        h.home = Ent::NONE;
        tenant.view(&sim.world).set(h);
    }
}

/// Lets a vacant dwelling to `tenant`, who pays the deposit and the first month from `payer`.
pub fn sign_lease(sim: &mut Sim, dwelling: Ent, tenant: Ent, payer: Ent) -> Result<(), Refusal> {
    let mut l = lease(sim, dwelling)
        .ok_or_else(|| Refusal::new("society:not_for_rent", life::display_name(sim, dwelling)))?;
    if !l.tenant.is_none() {
        return Err(Refusal::new(
            "society:not_vacant",
            life::display_name(sim, dwelling),
        ));
    }
    let upfront = l.deposit_cents + l.rent_cents_per_month;
    if money::available(sim, payer) < upfront {
        return Err(Refusal::new(
            "society:insufficient_funds",
            format!("needs {upfront} cents"),
        ));
    }
    money::transfer(sim, payer, l.landlord, upfront, "society:rent")?;
    l.tenant = tenant;
    l.listed = false;
    l.arrears_cents = 0;
    l.notice = None;
    dwelling.view(&sim.world).set(l);
    for room in property::dwelling_places(sim, dwelling) {
        room.view(&sim.world)
            .remove((property::AssignedTo::id(), flecs::Wildcard::ID));
    }
    sim.emit(TenancyChanged { dwelling, tenant });
    Ok(())
}

/// Moves `who`'s own things from their old home to `to` (the new dwelling).
fn move_belongings(sim: &Sim, who: Ent, from_home: Option<Ent>, to: Ent) {
    let Some(old) = from_home else { return };
    for place in property::dwelling_places(sim, old) {
        for e in space::contents(sim, place) {
            if property::explicit_owner(sim, e) == Some(who) && !life::is_person(sim, e) {
                space::put_in(sim, e, to);
            }
        }
    }
}

/// Moves people into `household`, which lives at `to`. Each leaves their old household; one left with
/// no adult hands its remaining members along, and one left empty gives up its home and passes its money
/// on. Returns everyone who moved.
pub fn relocate(sim: &mut Sim, movers: &[Ent], household: Ent) -> Vec<Ent> {
    let to = home(sim, household).unwrap_or(Ent::NONE);
    let mut moved: Vec<Ent> = Vec::new();
    let mut queue: Vec<Ent> = movers.to_vec();
    let mut old_households = Vec::new();
    while let Some(p) = queue.pop() {
        if moved.contains(&p) {
            continue;
        }
        let old = household_of(sim, p);
        if old == Some(household) {
            continue;
        }
        let old_home = old.and_then(|h| home(sim, h));
        if !to.is_none() {
            move_belongings(sim, p, old_home, to);
        }
        join(sim, p, household);
        moved.push(p);
        if let Some(old) = old {
            old_households.push(old);
            if adults(sim, old).is_empty() {
                queue.extend(members(sim, old));
            }
        }
    }
    for old in old_households {
        if !sim.is_alive(old) || !members(sim, old).is_empty() {
            continue;
        }
        if let Some(h) = home(sim, old)
            && lease(sim, h).is_some_and(|l| l.tenant == old)
        {
            end_lease(sim, h);
        }
        // An owned home stays owned by the people who owned it through the household.
        if let Some(h) = home(sim, old)
            && property::explicit_owner(sim, h) == Some(old)
        {
            property::set_owner(sim, h, household);
        }
        for e in property::owned_by(sim, old) {
            property::set_owner(sim, e, household);
        }
        let rest = money::balance(sim, old);
        let _ = money::transfer(sim, old, household, rest, "society:household_merge");
        sim.delete(old);
    }
    if !moved.is_empty() {
        sim.emit(MovedHome {
            who: moved.clone(),
            household,
            from: None,
            to,
        });
    }
    moved
}

// ----- money owed on homes --------------------------------------------------------------------------

fn months_rent(l: &Lease) -> i64 {
    l.rent_cents_per_month.max(1)
}

/// Rent, mortgages and bills that fall due today.
pub(crate) fn dues(sim: &mut Sim, today: Time) {
    let day = calendar::to_civil(today).day;
    let mut leases = Vec::new();
    sim.world
        .each_entity::<&Lease>(|e, l| leases.push((Ent::from(e), l.clone())));
    for (d, mut l) in leases {
        if l.tenant.is_none() || !sim.is_alive(l.tenant) || l.due_day != day {
            continue;
        }
        let due = l.rent_cents_per_month + l.arrears_cents;
        let paid = pay_as(sim, l.tenant, l.landlord, due, "society:rent");
        l.arrears_cents = due - paid;
        if l.arrears_cents >= 3 * months_rent(&l) && l.notice.is_some() {
            let tenant = l.tenant;
            d.view(&sim.world).set(l);
            end_lease(sim, d);
            sim.emit(Evicted {
                dwelling: d,
                tenant,
            });
            continue;
        }
        if l.arrears_cents >= 2 * months_rent(&l) && l.notice.is_none() {
            l.notice = Some(today.0);
            sim.emit(EvictionNotice {
                dwelling: d,
                tenant: l.tenant,
                arrears_cents: l.arrears_cents,
            });
        } else if l.arrears_cents == 0 {
            l.notice = None;
        }
        d.view(&sim.world).set(l);
    }

    let mut mortgages = Vec::new();
    sim.world
        .each_entity::<&Mortgage>(|e, m| mortgages.push((Ent::from(e), m.clone())));
    for (d, mut m) in mortgages {
        if m.due_day != day || m.remaining_cents <= 0 {
            continue;
        }
        let Some(owner) = property::explicit_owner(sim, d) else {
            continue;
        };
        let due = m.payment_cents_per_month.min(m.remaining_cents);
        let paid = pay_as(sim, owner, m.lender, due, "society:mortgage");
        m.remaining_cents -= paid;
        d.view(&sim.world).set(m);
    }

    let mut bills = Vec::new();
    sim.world
        .each_entity::<&Bills>(|e, b| bills.push((Ent::from(e), b.clone())));
    for (d, b) in bills {
        let Some(payer) = property::possessor(sim, d) else {
            continue;
        };
        for line in b.lines.iter().filter(|l| l.due_day == day) {
            pay_as(sim, payer, line.payee, line.cents_per_month, &line.purpose);
        }
    }
}

/// Monthly income support from the wider economy, on the first of the month: pensions, jobseeker's
/// allowance and child benefit.
pub(crate) fn income_support(sim: &mut Sim) {
    let econ = sim.single::<Economy>().clone();
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        let Some(age) = life::age_years(sim, p) else {
            continue;
        };
        if age >= econ.pension_age {
            money::transfer(
                sim,
                econ.outside,
                p,
                econ.pension_cents_per_month,
                "society:pension",
            )
            .ok();
        } else if age >= life::ADULT_AGE_YEARS
            && jobs::jobs(sim, p).is_empty()
            && !school::is_enrolled(sim, p)
        {
            money::transfer(
                sim,
                econ.outside,
                p,
                econ.jobseeker_cents_per_month,
                "society:jobseeker",
            )
            .ok();
        } else if age < life::ADULT_AGE_YEARS {
            let to = household_of(sim, p).unwrap_or(p);
            money::transfer(
                sim,
                econ.outside,
                to,
                econ.child_benefit_cents_per_month,
                "society:child_benefit",
            )
            .ok();
        }
    }
}

// ----- births ------------------------------------------------------------------------------------------

fn on_birth(sim: &mut Sim, b: &Birth) {
    let child = b.child;
    if !sim.is_alive(child) {
        return;
    }
    b.mother.view(&sim.world).add((ParentOf::id(), child.0));
    if let Some(f) = b.father.filter(|f| sim.is_alive(*f)) {
        f.view(&sim.world).add((ParentOf::id(), child.0));
    }
    let h = household_of(sim, b.mother).or_else(|| b.father.and_then(|f| household_of(sim, f)));
    if let Some(h) = h {
        join(sim, child, h);
    }
    if child.view(&sim.world).try_cloned::<&Funds>().is_none() {
        child.view(&sim.world).set(Funds::default());
    }
    if let Some(name) = h.and_then(|h| h.view(&sim.world).try_cloned::<&Household>())
        && let Some(mut pn) = child.view(&sim.world).try_cloned::<&PersonName>()
        && pn.family.is_empty()
    {
        pn.family = name.name;
        child.view(&sim.world).set(pn);
    }
    // Parental leave: the mother is away from work for six months.
    jobs::grant_leave(sim, b.mother, sim.now() + Duration::days(182));
}

// ----- life events -------------------------------------------------------------------------------------

fn first_target(req: &ActionRequest) -> Result<Ent, Refusal> {
    match req.targets.as_slice() {
        [t] => Ok(*t),
        _ => Err(Refusal::new("base:bad_request", "expects [dwelling]")),
    }
}

fn at_dwelling(sim: &Sim, actor: Ent, dwelling: Ent) -> bool {
    space::place_of(sim, actor).and_then(|p| property::dwelling_of(sim, p)) == Some(dwelling)
        || space::place_of(sim, actor)
            .is_some_and(|p| space::exits(sim, p).iter().any(|x| x.to == dwelling))
}

/// Whether `who` moves alone or with their household when they rent: alone if they leave other adults
/// behind.
fn moves_alone(sim: &Sim, who: Ent) -> bool {
    household_of(sim, who).is_some_and(|h| adults(sim, h).len() > 1)
}

pub fn vacancies(sim: &Sim) -> Vec<(Ent, Lease)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Lease>(|e, l| {
        if l.tenant.is_none() && l.listed {
            out.push((Ent::from(e), l.clone()));
        }
    });
    out.sort_by_key(|(e, _)| *e);
    out
}

fn rent_home(sim: &mut Sim, actor: Ent, dwelling: Ent) -> Result<(), Refusal> {
    let alone = moves_alone(sim, actor);
    let old = household_of(sim, actor);
    let family = actor
        .view(&sim.world)
        .try_cloned::<&PersonName>()
        .map(|n| n.family)
        .unwrap_or_default();
    let new_h = create(sim, &family, dwelling);
    // A household that moves as a whole pays from its own money; someone leaving pays from theirs.
    let payer = if alone { actor } else { old.unwrap_or(actor) };
    let payer = if money::available(sim, payer) < upfront(sim, dwelling) && !alone {
        actor
    } else {
        payer
    };
    if let Err(r) = sign_lease(sim, dwelling, new_h, payer) {
        sim.delete(new_h);
        return Err(r);
    }
    let movers = match (alone, old) {
        (false, Some(h)) => members(sim, h),
        _ => vec![actor],
    };
    if !alone && let Some(h) = old {
        let rest = money::balance(sim, h);
        let _ = money::transfer(sim, h, new_h, rest, "society:household_merge");
        if let Some(home) = home(sim, h)
            && lease(sim, home).is_some_and(|l| l.tenant == h)
        {
            end_lease(sim, home);
        }
    }
    relocate(sim, &movers, new_h);
    Ok(())
}

fn upfront(sim: &Sim, dwelling: Ent) -> i64 {
    lease(sim, dwelling)
        .map(|l| l.deposit_cents + l.rent_cents_per_month)
        .unwrap_or(0)
}

fn invite_of(sim: &Sim, who: Ent) -> Option<LivingInvite> {
    who.view(&sim.world)
        .try_cloned::<&LivingInvite>()
        .filter(|i| i.until > sim.now() && sim.is_alive(i.household))
}

// ----- invitations: what members of a household grant others ----------------------------------------------

/// How long someone invited in may stay, in hours.
const VISIT_HOURS: u64 = 4;
/// How long an invitation to live together stands.
const LIVING_INVITE: Duration = Duration::days(30);

/// `host` invites `guests` into their household's home: they may come in and stay a while.
pub fn invite_in(sim: &mut Sim, host: Ent, guests: &[Ent]) {
    if let Some(h) = household_of(sim, host) {
        property::admit(sim, h, guests, VISIT_HOURS);
    }
}

/// `host` asks `guests` to leave their household's home: whatever invitation they had ends.
pub fn ask_to_leave(sim: &mut Sim, host: Ent, guests: &[Ent]) {
    if let Some(h) = household_of(sim, host) {
        property::dismiss(sim, h, guests);
    }
}

/// `host` invites `others` to come and live in their household; each may then move in
/// (`society:move_in`) for a while. Asking is done once: the host no longer means to ask them.
pub fn invite_to_live(sim: &mut Sim, host: Ent, others: &[Ent]) {
    drop_intent(
        sim,
        host,
        |i| matches!(i, Intent::AskToLiveTogether { partner } if others.contains(partner)),
    );
    let Some(h) = household_of(sim, host) else {
        return;
    };
    let until = sim.now() + LIVING_INVITE;
    for &to in others {
        if household_of(sim, to) != Some(h) {
            to.view(&sim.world).set(LivingInvite {
                household: h,
                until,
            });
        }
    }
}

/// The people `who` means to ask to live together, for whatever carries the asking (conversation).
pub fn means_to_ask_to_live(sim: &Sim, who: Ent) -> Vec<Ent> {
    intents_of(sim, who)
        .into_iter()
        .filter_map(|i| match i {
            Intent::AskToLiveTogether { partner } => Some(partner),
            _ => None,
        })
        .collect()
}

/// Monthly life review for an NPC: whether to move out, or to ask a partner to live together.
fn review(sim: &mut Sim, who: Ent, rng: &mut Rng) {
    if !life::is_adult(sim, who)
        || sim
            .world
            .entity_from_id(who.0)
            .has(worldsim_base::agency::External::id())
    {
        return;
    }
    let mut intents = who
        .view(&sim.world)
        .try_cloned::<&Intents>()
        .unwrap_or_default();
    intents.list.retain(|i| match i {
        Intent::MoveOut { dwelling } => lease(sim, *dwelling).is_some_and(|l| l.tenant.is_none()),
        Intent::AskToLiveTogether { partner } => {
            is_partner(sim, who, *partner) && household_of(sim, *partner) != household_of(sim, who)
        }
        Intent::MoveIn { .. } => invite_of(sim, who).is_some(),
    });
    let h = household_of(sim, who);
    let age = life::age_years(sim, who).unwrap_or(0);
    // Grown children leave their parents' home once they can afford to.
    let with_parents = h.is_some() && parents(sim, who).iter().any(|p| household_of(sim, *p) == h);
    let income = jobs::monthly_income(sim, who);
    if with_parents && age >= 19 && intents.list.is_empty() && rng.unit() < 0.25 {
        let savings = money::balance(sim, who);
        let pick = vacancies(sim).into_iter().find(|(_, l)| {
            l.rent_cents_per_month * 10 <= income * 4
                && l.deposit_cents + l.rent_cents_per_month <= savings
        });
        if let Some((d, _)) = pick {
            intents.list.push(Intent::MoveOut { dwelling: d });
        }
    }
    // Partners living apart move in together; the one with the roomier home asks.
    for p in partners(sim, who) {
        let ph = household_of(sim, p);
        if ph == h || !life::is_adult(sim, p) || h.is_none() || home(sim, h.unwrap()).is_none() {
            continue;
        }
        let mine = members(sim, h.unwrap()).len();
        let theirs = ph.map(|x| members(sim, x).len()).unwrap_or(0);
        let they_have_home = ph.and_then(|x| home(sim, x)).is_some();
        if (mine < theirs || !they_have_home || (mine == theirs && who < p))
            && rng.unit() < 0.3
            && !intents
                .list
                .iter()
                .any(|i| matches!(i, Intent::AskToLiveTogether { .. }))
        {
            intents.list.push(Intent::AskToLiveTogether { partner: p });
        }
    }
    if let Some(inv) = invite_of(sim, who)
        && !intents
            .list
            .iter()
            .any(|i| matches!(i, Intent::MoveIn { .. }))
        && let Some(d) = home(sim, inv.household)
        && members(sim, inv.household)
            .iter()
            .any(|m| is_partner(sim, who, *m))
    {
        intents.list.push(Intent::MoveIn { dwelling: d });
    }
    who.view(&sim.world).set(intents);
}

pub(crate) fn monthly_review(sim: &mut Sim) {
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let month = (sim.now().0 / (30 * MS_PER_DAY)) as u64;
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        let mut rng = Rng::keyed(seed, &[0x50c1e7, p.0, month]);
        review(sim, p, &mut rng);
    }
}

fn intents_of(sim: &Sim, who: Ent) -> Vec<Intent> {
    who.view(&sim.world)
        .try_cloned::<&Intents>()
        .map(|i| i.list)
        .unwrap_or_default()
}

fn drop_intent(sim: &Sim, who: Ent, f: impl Fn(&Intent) -> bool) {
    if let Some(mut i) = who.view(&sim.world).try_cloned::<&Intents>() {
        i.list.retain(|x| !f(x));
        who.view(&sim.world).set(i);
    }
}

fn propose(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    let here = space::place_of(sim, actor);
    for intent in intents_of(sim, actor) {
        match intent {
            Intent::MoveOut { dwelling } | Intent::MoveIn { dwelling } => {
                let verb = if matches!(intent, Intent::MoveOut { .. }) {
                    "society:rent_home"
                } else {
                    "society:move_in"
                };
                if at_dwelling(sim, actor, dwelling) {
                    out.push(ActionRequest::using(verb).target(dwelling));
                } else if here != Some(dwelling) {
                    out.push(
                        ActionRequest::new("base:go")
                            .target(nearest_public(sim, dwelling))
                            .param("purpose", "society:life_event"),
                    );
                }
            }
            // Asking is done in conversation, through `means_to_ask_to_live` and `invite_to_live`.
            Intent::AskToLiveTogether { .. } => {}
        }
    }
}

/// The place outside a dwelling's door: the first place next to it that is not part of it.
fn nearest_public(sim: &Sim, dwelling: Ent) -> Ent {
    space::exits(sim, dwelling)
        .into_iter()
        .map(|x| x.to)
        .find(|p| property::dwelling_of(sim, *p) != Some(dwelling))
        .unwrap_or(dwelling)
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Household>("society:Household")?;
    sim.relation::<MemberOf>("society:MemberOf")?;
    sim.world.component::<MemberOf>().add(flecs::Exclusive);
    sim.relation::<ParentOf>("society:ParentOf")?;
    sim.relation::<PartnerOf>("society:PartnerOf")?;
    sim.component::<Lease>("society:Lease")?;
    sim.component::<Mortgage>("society:Mortgage")?;
    sim.component::<Bills>("society:Bills")?;
    sim.component::<Intents>("society:Intents")?;
    sim.component::<LivingInvite>("society:LivingInvite")?;
    sim.observable::<MovedHome>("society:MovedHome")?;
    sim.observable::<EvictionNotice>("society:EvictionNotice")?;
    sim.observable::<Evicted>("society:Evicted")?;
    sim.observable::<TenancyChanged>("society:TenancyChanged")?;

    sim.subscribe::<Birth>(on_birth);

    agency::define(
        sim,
        ActionDef::new("society:rent_home")
            .of(USE)
            .by(&["society:Dwelling"])
            .form(worldsim_base::form::Form::new().object("home", &["society:Dwelling"]))
            .validate(|sim, actor, req| {
                let d = first_target(req)?;
                let l = lease(sim, d).ok_or_else(|| {
                    Refusal::new("society:not_for_rent", life::display_name(sim, d))
                })?;
                if !l.tenant.is_none() || !l.listed {
                    return Err(Refusal::new(
                        "society:not_vacant",
                        life::display_name(sim, d),
                    ));
                }
                if !life::is_adult(sim, actor) {
                    return Err(Refusal::new("society:minor", "only adults sign leases"));
                }
                if !at_dwelling(sim, actor, d) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, d),
                    ));
                }
                let pool = money::available(sim, actor)
                    + if moves_alone(sim, actor) {
                        0
                    } else {
                        household_of(sim, actor)
                            .map(|h| money::available(sim, h))
                            .unwrap_or(0)
                    };
                if pool < l.deposit_cents + l.rent_cents_per_month {
                    return Err(Refusal::new(
                        "society:insufficient_funds",
                        "deposit and first month's rent",
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(45))
            .effect(|sim, actor, req, _| {
                let d = req.targets[0];
                if rent_home(sim, actor, d).is_ok() {
                    drop_intent(sim, actor, |i| matches!(i, Intent::MoveOut { .. }));
                }
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("society:move_in")
            .of(USE)
            .by(&["society:Dwelling"])
            .form(worldsim_base::form::Form::new().target("into", &["society:Dwelling"]))
            .validate(|sim, actor, req| {
                let d = first_target(req)?;
                let inv = invite_of(sim, actor).ok_or_else(|| {
                    Refusal::new("society:not_invited", life::display_name(sim, d))
                })?;
                if home(sim, inv.household) != Some(d) {
                    return Err(Refusal::new(
                        "society:not_invited",
                        life::display_name(sim, d),
                    ));
                }
                if !at_dwelling(sim, actor, d) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, d),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::hours(2))
            .effect(|sim, actor, _, _| {
                if let Some(inv) = invite_of(sim, actor) {
                    let partners_there: Vec<Ent> = members(sim, inv.household)
                        .into_iter()
                        .filter(|m| is_partner(sim, actor, *m))
                        .collect();
                    relocate(sim, &[actor], inv.household);
                    if let Some(home) = home(sim, inv.household) {
                        for room in property::dwelling_places(sim, home) {
                            if property::assigned_to(sim, room)
                                .iter()
                                .any(|a| partners_there.contains(a))
                            {
                                room.view(&sim.world)
                                    .add((property::AssignedTo::id(), actor.0));
                            }
                        }
                    }
                    actor.view(&sim.world).remove(LivingInvite::id());
                }
                drop_intent(sim, actor, |i| matches!(i, Intent::MoveIn { .. }));
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, propose);
    decide::add_appraiser(sim, |_, _, req| {
        if req.params.get("purpose").and_then(|p| p.as_str()) == Some("society:life_event") {
            return 0.45;
        }
        match req.kind() {
            "society:rent_home" | "society:move_in" => 0.9,
            _ => 0.0,
        }
    });
    Ok(())
}

// ----- newcomers ------------------------------------------------------------------------------------------

/// `who`, arriving from beyond the town, rents the vacant `dwelling` as a new household named `family`,
/// bringing the deposit and two months' rent from the wider economy, and moves in. Returns the household.
/// On a refusal nothing is left changed.
pub fn settle_newcomer(
    sim: &mut Sim,
    who: Ent,
    family: &str,
    dwelling: Ent,
) -> Result<Ent, Refusal> {
    let lease = vacancies(sim)
        .into_iter()
        .find(|(v, _)| *v == dwelling)
        .map(|(_, l)| l)
        .ok_or_else(|| Refusal::new("society:not_vacant", life::display_name(sim, dwelling)))?;
    let h = create(sim, family, dwelling);
    let bring = lease.deposit_cents + 2 * lease.rent_cents_per_month;
    let signed = money::transfer(sim, money::outside(sim), h, bring, "society:newcomer")
        .and_then(|_| sign_lease(sim, dwelling, h, h));
    if let Err(r) = signed {
        let back = money::balance(sim, h);
        let _ = money::transfer(sim, h, money::outside(sim), back, "society:newcomer");
        sim.delete(h);
        return Err(r);
    }
    relocate(sim, &[who], h);
    Ok(h)
}

/// Undoes [`settle_newcomer`] once nobody is left in the household `h`: the tenancy ends with the rent
/// paid back, whatever it owned is no one's, and its money goes back to the wider economy.
pub fn withdraw_newcomer(sim: &mut Sim, h: Ent, dwelling: Ent) {
    if !sim.is_alive(h) || !members(sim, h).is_empty() {
        return;
    }
    if let Some(l) = lease(sim, dwelling).filter(|l| l.tenant == h) {
        end_lease(sim, dwelling);
        money::transfer_upto(
            sim,
            l.landlord,
            h,
            l.rent_cents_per_month,
            "society:newcomer",
        );
    }
    for e in property::owned_by(sim, h) {
        property::clear_owner(sim, e);
    }
    let back = money::balance(sim, h);
    let _ = money::transfer(sim, h, money::outside(sim), back, "society:newcomer");
    sim.delete(h);
}
