//! Daily routines: getting up, going to work or school, lunch, shopping, minding children, free time,
//! coming home and going to bed.
//!
//! Nothing polls. Each individual has one pending routine alarm, at the next moment their day changes
//! (setting off for a shift, the end of school, bedtime, waking); it wakes them so that they decide
//! again, and the proposers and appraisers here and in [`crate::jobs`] and [`crate::school`] say what fits
//! the time. Sleep and eating themselves belong to the needs area; this module only weighs when and
//! where they fit a day.

use crate::clock::{self, Tod};
use crate::household;
use crate::property;
use crate::{Economy, business, jobs, school};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{Appeared, Leaving, carry, decide, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// The pending routine alarm of an individual.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Routine {
    pub alarm: EventId,
}

/// A place people go to in their free time (a park, a library, a pub).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Venue {
    #[serde(default)]
    pub adults_only: bool,
}

struct AlarmKind(EventKind);
struct WakeKind(EventKind);

/// Present when another mod (a food area) plans household grocery shopping, so this one does not.
pub struct GroceriesElsewhere;

/// Hands household grocery shopping, and putting the groceries away, to the calling mod; buying still goes
/// through `society:buy`.
pub fn leave_groceries_to_others(sim: &mut Sim) {
    sim.insert_res(GroceriesElsewhere);
}

pub fn bedtime(age: i64) -> Tod {
    match age {
        ..6 => Tod::hm(19, 30),
        6..12 => Tod::hm(20, 30),
        12..16 => Tod::hm(21, 45),
        _ => Tod::hm(23, 0),
    }
}

pub fn wake_time(sim: &Sim, who: Ent, day: Time) -> Tod {
    let busy = jobs::jobs(sim, who).iter().any(|e| {
        jobs::position(sim, e.position).is_some_and(|p| {
            p.shifts
                .iter()
                .any(|s| s.days.has(clock::weekday(day)) && s.start < Tod::hm(10, 0))
        })
    }) || school::enrolment(sim, who).is_some() && clock::weekday(day) < 5;
    if busy { Tod::hm(6, 45) } else { Tod::hm(8, 0) }
}

/// Whether it is the part of the night `who` should be asleep in.
pub fn is_night_for(sim: &Sim, who: Ent, t: Time) -> bool {
    let age = life::age_years(sim, who).unwrap_or(30);
    let m = Tod(clock::minute_of_day(t) as u16);
    m >= bedtime(age) || m < wake_time(sim, who, t)
}

/// Minutes until bedtime (negative once past it).
fn to_bedtime(sim: &Sim, who: Ent, t: Time) -> i64 {
    let age = life::age_years(sim, who).unwrap_or(30);
    bedtime(age).0 as i64 - clock::minute_of_day(t) as i64
}

fn next_alarm(sim: &Sim, who: Ent, now: Time) -> Time {
    let age = life::age_years(sim, who).unwrap_or(30);
    let mut times: Vec<Time> = Vec::new();
    for d in 0..2u64 {
        let day = clock::day_start(now) + Duration::days(d);
        for tod in [
            wake_time(sim, who, day),
            Tod::hm(12, 0),
            Tod::hm(17, 30),
            bedtime(age),
        ] {
            times.push(tod.on(day));
        }
    }
    for e in jobs::jobs(sim, who) {
        if let Some(p) = jobs::position(sim, e.position) {
            if let Some(s) = clock::next_start(&p.shifts, now + jobs::LEAD) {
                times.push(Time(s.0 - jobs::LEAD.0 as i64));
            }
            if let Some(end) = clock::running(&p.shifts, now) {
                times.push(end);
            }
        }
    }
    if let Some(s) = school::enrolment(sim, who)
        .and_then(|e| school::class(sim, e.class))
        .and_then(|c| school::school(sim, c.school))
    {
        for d in 0..2u64 {
            let day = clock::day_start(now) + Duration::days(d);
            times.push(Time(s.day_start.on(day).0 - jobs::LEAD.0 as i64));
            times.push(s.day_end.on(day));
        }
    }
    times
        .into_iter()
        .filter(|t| *t > now)
        .min()
        .unwrap_or(now + Duration::hours(6))
}

pub fn schedule_alarm(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    if let Some(r) = who.view(&sim.world).try_cloned::<&Routine>() {
        sim.cancel(r.alarm);
    }
    let at = next_alarm(sim, who, sim.now());
    let kind = sim.res::<AlarmKind>().0;
    let alarm = sim.schedule(at, kind, who, 0);
    who.view(&sim.world).set(Routine { alarm });
}

fn on_alarm(sim: &mut Sim, who: Ent, id: EventId) {
    if !sim.is_alive(who) {
        return;
    }
    if who
        .view(&sim.world)
        .try_cloned::<&Routine>()
        .is_none_or(|r| r.alarm != id)
    {
        return;
    }
    schedule_alarm(sim, who);
    // A step ending at this moment (the last hour of a shift) completes before the wake, not cut short by it.
    if agency::doing(sim, who).is_some_and(|d| d.step_ends <= sim.now()) {
        let kind = sim.res::<WakeKind>().0;
        sim.schedule(sim.now(), kind, who, 0);
    } else {
        wake(sim, who);
    }
}

fn wake(sim: &mut Sim, who: Ent) {
    // Someone played from outside keeps their own time.
    if !sim.is_alive(who) || who.view(&sim.world).has(agency::External::id()) {
        return;
    }
    // Only getting up in the morning or for a shift or school gets anyone out of bed; other changes of the
    // day are for the waking to reconsider.
    let now = sim.now();
    let get_up = clock::minute_of_day(now) == wake_time(sim, who, now).0 as u32
        || jobs::due_at_work(sim, who, now).is_some()
        || school::due_at_school(sim, who, now).is_some();
    if get_up {
        agency::rouse(sim, who);
    } else {
        agency::wake(sim, who);
    }
}

/// Where `who` goes to be at home: their own room if they have one, else the dwelling's entrance.
pub fn home_spot(sim: &Sim, who: Ent) -> Option<Ent> {
    let Some(home) = household::home_of(sim, who) else {
        // Without a home, a shelter.
        let mut shelter = None;
        sim.world.each_entity::<&property::Access>(|e, a| {
            if matches!(a.rule, property::Rule::Shelter) && shelter.is_none() {
                shelter = Some(Ent::from(e));
            }
        });
        return shelter;
    };
    property::dwelling_places(sim, home)
        .into_iter()
        .find(|p| property::assigned_to(sim, *p).contains(&who))
        .or(Some(home))
}

/// Food `who` may eat within reach now: carried, or anywhere in their place.
pub fn food_at_hand(sim: &Sim, who: Ent) -> bool {
    let mut stack = space::contents(sim, who);
    if let Some(here) = space::place_of(sim, who) {
        stack.extend(space::contents(sim, here));
    }
    while let Some(e) = stack.pop() {
        if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
            continue;
        }
        if business::kcal(sim, e).is_some() && property::may_use(sim, who, e) {
            return true;
        }
        stack.extend(space::contents(sim, e));
    }
    false
}

/// Food energy (kcal) a household has at home and on its members.
pub fn household_food(sim: &Sim, h: Ent) -> f64 {
    let mut stack: Vec<Ent> = household::home(sim, h)
        .map(|d| property::dwelling_places(sim, d))
        .unwrap_or_default()
        .into_iter()
        .flat_map(|p| space::contents(sim, p))
        .collect();
    stack.extend(
        household::members(sim, h)
            .into_iter()
            .flat_map(|m| space::contents(sim, m)),
    );
    let members = household::members(sim, h);
    let mut kcal = 0.0;
    while let Some(e) = stack.pop() {
        if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
            continue;
        }
        if let Some(k) = business::kcal(sim, e)
            && members
                .first()
                .is_some_and(|m| property::may_use(sim, *m, e))
        {
            kcal += k;
        }
        stack.extend(space::contents(sim, e));
    }
    kcal
}

/// What a household should keep in, in kcal: two days for everyone.
fn larder_target(sim: &Sim, h: Ent) -> f64 {
    household::members(sim, h).len() as f64 * sim.single::<Economy>().kcal_per_person_day * 2.0
}

fn free_now(sim: &Sim, who: Ent, t: Time) -> bool {
    jobs::due_at_work(sim, who, t).is_none() && school::due_at_school(sim, who, t).is_none()
}

/// The household's shopper now: its first adult who is free.
fn shopper(sim: &Sim, h: Ent, t: Time) -> Option<Ent> {
    household::adults(sim, h)
        .into_iter()
        .find(|a| free_now(sim, *a, t) && !a.view(&sim.world).has(agency::External::id()))
}

fn hunger(sim: &Sim, who: Ent) -> f64 {
    worldsim_needs::needs(sim, who)
        .map(|n| n.hunger.at(sim.now()))
        .unwrap_or(0.0)
}

/// Whether a young child is without anyone looking after them.
pub fn unsupervised(sim: &Sim, child: Ent) -> bool {
    unsupervised_without(sim, child, Ent::NONE)
}

/// Whether a young child would be without anyone looking after them if `gone` were not there.
fn unsupervised_without(sim: &Sim, child: Ent, gone: Ent) -> bool {
    let Some(here) = space::place_of(sim, child) else {
        return false;
    };
    let h = household::household_of(sim, child);
    // At home with an adult of the household anywhere in it.
    if let (Some(h), Some(home)) = (h, h.and_then(|h| household::home(sim, h)))
        && household::is_home(sim, home, here)
        && household::adults(sim, h).iter().any(|a| {
            *a != gone && space::place_of(sim, *a).is_some_and(|p| household::is_home(sim, home, p))
        })
    {
        return false;
    }
    // In class, or with any adult who has a care or teaching duty there, or with a guardian.
    if agency::doing(sim, child).is_some_and(|d| d.request.kind() == "society:attend") {
        return false;
    }
    !space::contents(sim, here).iter().any(|p| {
        *p != child
            && *p != gone
            && life::is_adult(sim, *p)
            && (household::is_guardian(sim, *p, child)
                || household::household_of(sim, *p) == h && h.is_some()
                || agency::doing(sim, *p).is_some_and(|d| d.request.kind() == "society:work"))
    })
}

/// Children below this age are not left alone.
pub const SUPERVISION_AGE: i64 = 10;

fn venues(sim: &Sim, adult: bool) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Venue>(|e, v| {
        if adult || !v.adults_only {
            out.push(Ent::from(e));
        }
    });
    out.sort();
    out
}

fn propose(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    let now = sim.now();
    let Some(here) = space::place_of(sim, actor) else {
        return;
    };
    let h = household::household_of(sim, actor);
    let at_home = household::at_home(sim, actor);
    let adult = life::is_adult(sim, actor);
    let free = free_now(sim, actor, now);

    if let Some(spot) = home_spot(sim, actor)
        && !at_home
        && here != spot
    {
        out.push(
            ActionRequest::new("base:go")
                .target(spot)
                .param("purpose", "society:home"),
        );
    }

    let groceries_here = sim.try_res::<GroceriesElsewhere>().is_none();
    // Shopping goes into the larder and cupboards once home, one thing after another, walking to where
    // each is kept.
    if at_home && let Some((item, into)) = business::put_away(sim, actor).first().copied() {
        match space::place_of(sim, into) {
            Some(there) if there != here => out.push(
                ActionRequest::new("base:go")
                    .target(there)
                    .param("purpose", PUT_AWAY),
            ),
            _ => out.push(
                ActionRequest::new("base:put")
                    .target(item)
                    .target(into)
                    .param("purpose", PUT_AWAY),
            ),
        }
    }

    let m = clock::minute_of_day(now);
    let shopping_hours = (8 * 60..20 * 60).contains(&m);
    if groceries_here
        && adult
        && free
        && shopping_hours
        && let Some(h) = h
        && household::home(sim, h).is_some()
        && shopper(sim, h, now) == Some(actor)
        && business::groceries_carried(sim, actor).is_empty()
        && household_food(sim, h) < larder_target(sim, h)
    {
        let shops = business::food_shops(sim, here, now);
        if let Some(&(shop, at, _)) = shops.iter().find(|(s, _, _)| business::staffed(sim, *s)) {
            if at == here {
                let want = larder_target(sim, h) * 1.5 - household_food(sim, h);
                let budget = crate::money::available(sim, h) + crate::money::available(sim, actor);
                let carried = worldsim_base::carry::load_mg(sim, actor);
                let items = business::basket(sim, shop, want, budget, Some(carried));
                if !items.is_empty() {
                    let mut req = ActionRequest::new("society:buy").param("for", "household");
                    req.targets = items;
                    out.push(req);
                }
            } else {
                out.push(
                    ActionRequest::new("base:go")
                        .target(at)
                        .param("purpose", "society:shop"),
                );
            }
        }
    }

    if adult && free && shopping_hours {
        // What the household keeps in, if it is their turn to shop, and what they need for themselves (the
        // body area's regular medicines running low).
        let short = match h {
            Some(h) if shopper(sim, h, now) == Some(actor) => crate::supplies::shortfalls(sim, h),
            _ => Vec::new(),
        };
        propose_supplies(sim, actor, short, here, "society:supplies", out);
        // Running out of a regular medicine is more pressing than the household's other supplies.
        let medicine = worldsim_body::pharma::running_low(sim, actor);
        propose_supplies(sim, actor, medicine, here, "society:medicine", out);
    }

    // A meal out when hungry, out, and with nothing to eat at hand; children are fed by their households
    // and schools.
    if !at_home
        && hunger(sim, actor) >= 0.45
        && life::age_years(sim, actor).unwrap_or(0) >= 12
        && crate::money::available(sim, actor) > 0
        && !(free && h.is_some_and(|h| household_food(sim, h) > 0.0))
        && !food_at_hand(sim, actor)
    {
        let budget = crate::money::available(sim, actor);
        // A shop counts only if it has a meal to sell them: it is what they would buy on arriving.
        let meal = |shop: Ent| business::basket(sim, shop, 500.0, budget, Some(0));
        let shops = business::food_shops(sim, here, now);
        if let Some((shop, at, dist)) = shops
            .iter()
            .copied()
            .find(|(s, _, _)| business::staffed(sim, *s) && !meal(*s).is_empty())
        {
            if at == here {
                if let Some(first) = meal(shop).first() {
                    out.push(ActionRequest::new("society:buy").target(*first));
                }
            } else if dist < 900.0 || household::home_of(sim, actor).is_none() {
                out.push(
                    ActionRequest::new("base:go")
                        .target(at)
                        .param("purpose", "society:meal"),
                );
            }
        }
    }

    // Children too young to be left alone.
    if adult && free {
        for child in household::children(sim, actor) {
            if life::age_years(sim, child).is_some_and(|a| a < SUPERVISION_AGE)
                && household::household_of(sim, child) == h
                && let Some(p) = space::place_of(sim, child)
            {
                if p != here && unsupervised(sim, child) {
                    out.push(
                        ActionRequest::new("base:go")
                            .target(p)
                            .param("purpose", "society:care"),
                    );
                } else if p == here
                    && !household::at_home(sim, child)
                    && unsupervised_without(sim, child, actor)
                {
                    // Minding them while out: not leaving them on their own.
                    out.push(
                        ActionRequest::new("base:wait")
                            .param("minutes", 15)
                            .param("purpose", "society:care"),
                    );
                }
            }
        }
    }

    // Free time out, in the day.
    if free && (10 * 60..19 * 60).contains(&m) && life::age_years(sim, actor).unwrap_or(0) >= 8 {
        let vs = venues(sim, adult);
        if vs.contains(&here) {
            out.push(
                ActionRequest::new("base:wait")
                    .param("minutes", 45)
                    .param("purpose", "society:leisure"),
            );
        } else if !vs.is_empty() {
            let day = clock::day_start(now).0 / clock::MS_PER_DAY;
            let pick = vs[((actor.0 as i64 + day) as usize) % vs.len()];
            out.push(
                ActionRequest::new("base:go")
                    .target(pick)
                    .param("purpose", "society:leisure"),
            );
        }
    }
}

/// Restocking supplies (`short`: kinds and how many): buying them where they are sold, else going to the nearest
/// shop that sells some of it.
fn propose_supplies(
    sim: &Sim,
    actor: Ent,
    short: Vec<(Ent, u32)>,
    here: Ent,
    purpose: &str,
    out: &mut Vec<ActionRequest>,
) {
    if short.is_empty() {
        return;
    }
    let now = sim.now();
    let mut shops = Vec::new();
    sim.world
        .each_entity::<(&business::Shop, &business::Business)>(|e, (s, b)| {
            if s.lines
                .iter()
                .any(|l| short.iter().any(|(k, _)| *k == l.kind))
                && let Some(&at) = b.premises.first()
            {
                shops.push((Ent::from(e), at));
            }
        });
    shops.sort();
    // Units of what is short that this shop has and may sell to `actor`.
    let units = |shop: Ent| -> Vec<Ent> {
        let mut out = Vec::new();
        for (kind, items) in business::stock(sim, shop) {
            let Some(&(_, n)) = short.iter().find(|(k, _)| *k == kind) else {
                continue;
            };
            out.extend(
                items
                    .into_iter()
                    .filter(|i| {
                        !business::gone_off(sim, *i)
                            && business::sale_forbidden(sim, actor, *i).is_none()
                    })
                    .take(n as usize),
            );
        }
        out
    };
    let open: Vec<(Ent, Ent)> = shops
        .into_iter()
        .filter(|(s, _)| business::is_open(sim, *s, now) && business::staffed(sim, *s))
        .collect();
    if let Some(&(shop, _)) = open.iter().find(|(_, at)| *at == here) {
        let items: Vec<Ent> = units(shop)
            .into_iter()
            .filter(|i| space::place_of(sim, *i) == Some(here))
            .collect();
        if !items.is_empty() {
            let mut req = ActionRequest::new("society:buy")
                .param("for", "household")
                .param("purpose", purpose);
            req.targets = items;
            out.push(req);
            return;
        }
    }
    let premises: Vec<Ent> = open.iter().map(|(_, at)| *at).collect();
    let nearest = open
        .iter()
        .zip(space::distances(sim, here, &premises))
        .filter(|((_, at), d)| *at != here && d.is_some())
        .filter(|((s, _), _)| !units(*s).is_empty())
        .min_by(|a, b| a.1.unwrap_or(f32::MAX).total_cmp(&b.1.unwrap_or(f32::MAX)));
    if let Some(((shop, at), _)) = nearest {
        out.push(
            ActionRequest::new("base:go")
                .target(*at)
                .about(*shop)
                .param("purpose", purpose),
        );
    }
}

/// How much less sleeping away from home is worth than at home: more than sleepiness gives a bed, since going
/// home answers sleepiness as well.
const AWAY_FROM_HOME: f64 = 1.5;

/// Whether sleeping at `place` would be away from home for no reason: people sleep in their own home when
/// they can get there, not on the cot at work or in someone else's bed, unless they are due at work or school.
fn sleeps_away(sim: &Sim, actor: Ent, place: Option<Ent>) -> bool {
    let Some(home) = household::home_of(sim, actor) else {
        return false;
    };
    let Some(place) = place else {
        return false;
    };
    !household::is_home(sim, home, place)
        && free_now(sim, actor, sim.now())
        && space::place_of(sim, actor).is_some_and(|here| space::route(sim, here, home).is_some())
}

/// What going to a young child left on their own is worth; leaving one on their own costs the same, so a
/// parent does not go out only to be called straight back.
const CARE: f64 = 1.6;

/// Whether `actor` going to `to` would leave a young child of their household, whom they now look after,
/// on their own.
fn leaves_child_alone(sim: &Sim, actor: Ent, to: Ent) -> bool {
    if !life::is_adult(sim, actor) {
        return false;
    }
    let h = household::household_of(sim, actor);
    let home = h.and_then(|h| household::home(sim, h));
    household::children(sim, actor).into_iter().any(|child| {
        let Some(p) = space::place_of(sim, child) else {
            return false;
        };
        let still_with = to == p
            || home.is_some_and(|home| {
                household::is_home(sim, home, p) && household::is_home(sim, home, to)
            });
        life::age_years(sim, child).is_some_and(|a| a < SUPERVISION_AGE)
            && household::household_of(sim, child) == h
            && !still_with
            && !unsupervised(sim, child)
            && unsupervised_without(sim, child, actor)
    })
}

fn appraise(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    let purpose = req.params.get("purpose").and_then(|p| p.as_str());
    let left_alone = match (req.kind(), purpose, req.targets.first()) {
        ("base:go", p, Some(&to)) if p != Some("society:care") => {
            leaves_child_alone(sim, actor, to)
        }
        _ => false,
    };
    appraise_purpose(sim, actor, req, purpose) - if left_alone { CARE } else { 0.0 }
}

fn appraise_purpose(sim: &Sim, actor: Ent, req: &ActionRequest, purpose: Option<&str>) -> f64 {
    let now = sim.now();
    let weekend = clock::weekday(now) >= 5;
    let to_bed = to_bedtime(sim, actor, now);
    let night = is_night_for(sim, actor, now);
    match (req.kind(), purpose) {
        ("base:go", Some("society:home")) => {
            // Shopping this mod puts away; groceries another mod plans are taken home by that mod.
            let carrying = !crate::supplies::carried(sim, actor).is_empty()
                || sim.try_res::<GroceriesElsewhere>().is_none()
                    && !business::groceries_carried(sim, actor).is_empty();
            let base = if night {
                1.2
            } else if to_bed <= 60 {
                0.9
            } else if clock::minute_of_day(now) >= 18 * 60 {
                0.4
            } else if space::place_of(sim, actor)
                .is_some_and(|p| p.view(&sim.world).has(Venue::id()))
            {
                0.05
            } else {
                // Nothing keeps them where they are (school is out, the shift is over): home rather than idle.
                0.3
            };
            base + if carrying { 0.8 } else { 0.0 }
        }
        (_, Some(PUT_AWAY)) => 1.0,
        ("base:go", Some("society:shop")) => 0.55,
        ("base:go", Some("society:supplies")) => 0.4,
        ("base:go", Some("society:medicine")) => 1.0,
        ("society:buy", _) if req.params.get("for").is_some() => 0.8,
        ("base:go", Some("society:meal")) => hunger(sim, actor) * 2.0 - 0.5,
        ("society:buy", _) => hunger(sim, actor) * 2.0 - 0.2,
        ("base:go", Some("society:care")) => CARE,
        ("base:wait", Some("society:care")) => 1.0,
        ("base:go", Some("society:leisure")) => {
            if night {
                -1.0
            } else if weekend {
                0.25
            } else {
                0.1
            }
        }
        ("base:wait", Some("society:leisure")) => {
            if night {
                -1.0
            } else if weekend {
                0.3
            } else {
                0.15
            }
        }
        (a, _) if agency::sleeps_through(sim, a) => {
            let mut s = 0.0;
            if night {
                s += 0.7;
            } else if to_bed > 180 && !free_now(sim, actor, now) {
                s -= 0.5;
            }
            if sleeps_away(sim, actor, space::place_of(sim, actor)) {
                s -= AWAY_FROM_HOME;
            }
            s
        }
        ("base:go", _) if worldsim_needs::going_to_bed(req) => {
            if sleeps_away(sim, actor, req.targets.first().copied()) {
                -AWAY_FROM_HOME
            } else {
                0.0
            }
        }
        (a, _) if worldsim_body::ingest::eats(sim, a) => {
            let h = hunger(sim, actor);
            let lunch = (11 * 60 + 30..14 * 60).contains(&clock::minute_of_day(now));
            (if lunch && h >= 0.45 { 0.8 } else { 0.0 }) + if h >= 0.8 { 0.5 } else { 0.0 }
        }
        _ => 0.0,
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Routine>("society:Routine")?;
    sim.component::<Venue>("society:Venue")?;
    let kind = sim.on_event("society:routine", |sim, ev| {
        on_alarm(sim, ev.subject, ev.id)
    })?;
    sim.insert_res(AlarmKind(kind));
    let kind = sim.on_event("society:routine_wake", |sim, ev| wake(sim, ev.subject))?;
    sim.insert_res(WakeKind(kind));
    sim.subscribe::<Appeared>(|sim, a| schedule_alarm(sim, a.who));
    sim.subscribe::<Leaving>(|sim, l| {
        if let Some(r) = l.who.view(&sim.world).try_cloned::<&Routine>() {
            sim.cancel(r.alarm);
        }
    });
    // A new job or school changes the day.
    sim.subscribe::<jobs::Hired>(|sim, h| schedule_alarm(sim, h.who));
    sim.subscribe::<jobs::JobEnded>(|sim, h| schedule_alarm(sim, h.who));
    decide::add_proposer(sim, propose);
    decide::add_appraiser(sim, appraise);
    decide::add_proposer(sim, propose_putting_down);
    decide::add_appraiser(sim, |sim, actor, req| {
        if req.params.get("purpose").and_then(|p| p.as_str()) != Some(PUT_DOWN) {
            return 0.0;
        }
        0.25 + 0.5 * carry::hands(sim, actor, &[]).fullness() as f64
    });
    for (action, hands) in [
        ("society:buy", 1.0),

        ("society:force_entry", 2.0),
        ("society:work", 1.0),
        ("society:study", 1.0),
    ] {
        carry::set_hands(sim, action, hands);
    }
    Ok(())
}

const PUT_DOWN: &str = "society:put_down";
/// The purpose of putting the shopping away.
const PUT_AWAY: &str = "society:put_away";

/// At home, the bags one carried in (a handbag, a backpack, an emptied carrier bag: what has a strap or
/// handles to carry it by) go somewhere: into the
/// roomiest cupboard, wardrobe or the like here they fit, or else down. A bag with shopping still in it
/// waits to be unpacked; what else one holds stays in hand until something needs the hand
/// (`carry` sets it down then).
fn propose_putting_down(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    if !household::at_home(sim, actor) {
        return;
    }
    let Some(here) = space::place_of(sim, actor) else {
        return;
    };
    let shopping = |e: Ent| {
        business::kcal(sim, e).is_some()
            || crate::supplies::carried(sim, actor)
                .iter()
                .any(|(s, _)| *s == e)
    };
    let mut fixtures: Vec<(i64, Ent)> = space::contents(sim, here)
        .into_iter()
        .filter(|f| !worldsim_base::matter::is_item(sim, *f))
        .filter_map(|f| {
            f.view(&sim.world)
                .try_cloned::<&worldsim_base::matter::Container>()
                .map(|c| (c.capacity_ul, f))
        })
        .collect();
    fixtures.sort_by_key(|(c, f)| (std::cmp::Reverse(*c), *f));
    for (e, c) in carry::held(sim, actor) {
        let bag = e.view(&sim.world).has(carry::Strap::id());
        if !bag || c.how == carry::How::Inside || space::contents(sim, e).into_iter().any(shopping)
        {
            continue;
        }
        let req = match fixtures
            .iter()
            .find(|(_, f)| carry::fits_in(sim, e, *f).is_ok())
        {
            Some((_, f)) => ActionRequest::new("base:put").target(e).target(*f),
            None => ActionRequest::new("base:put").target(e),
        };
        out.push(req.param("purpose", PUT_DOWN));
    }
}
