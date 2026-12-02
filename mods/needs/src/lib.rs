//! Seed of the needs area: hunger and fatigue.
//!
//! This mod exists to show how an area plugs into the substrate, and to give the populated world a reason
//! to move. It is a starting point for the needs area, not its design. It uses base extension points, the
//! body's public interface and the mind's data:
//!
//! - per-person state set up on [`worldsim_base::Appeared`];
//! - continuous quantities as lazy [`Level`]s, with an event scheduled for the moment a level crosses a
//!   threshold (no ticking), which wakes the person through [`agency::wake`];
//! - actions defined with [`ActionDef`] (`needs:eat`, `needs:sleep`), usable by the player and NPCs alike;
//! - decision hooks: proposers offer eating and sleeping, appraisers score them by how pressing the need is;
//! - properties on shared kinds from data: `needs:Food` on food kinds, `needs:Bed` on bed kinds;
//! - the body's state: `needs:sleep` is slept through, so the body has the sleeper asleep, and fatigue
//!   follows [`worldsim_body::sleep::SleepChanged`]; `needs:eat` is declared as eating, and what is eaten
//!   goes into the body ([`worldsim_body::ingest`]);
//! - how its actions feel, for the mind, as `mind:Reaction` in its data.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::Form;
use worldsim_base::interact::{self, Offer};
use worldsim_base::perceive::{self, Percept};
use worldsim_base::quantity::Level;
use worldsim_base::rich::{Span, Tone};
use worldsim_base::{Appeared, Refusal, WorldRng, access, calendar, decide, life, space};
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// Food energy, on food kinds.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Food {
    pub kcal: f32,
}

/// Something to sleep in, on bed kinds.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Bed;

/// Levels run from 0 (satisfied) to 1 (desperate).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Needs {
    pub hunger: Level,
    pub fatigue: Level,
    #[serde(default)]
    pub alarm: EventId,
}

const HUNGER_PER_HOUR: f64 = 1.0 / 7.0;
const FATIGUE_PER_HOUR: f64 = 1.0 / 16.0;
const SLEEP_RECOVERY_PER_HOUR: f64 = -1.0 / 7.5;
/// Hunger and fatigue at which a person reconsiders what they are doing.
const HUNGER_ALARM: f64 = 0.6;
const FATIGUE_ALARM: f64 = 0.75;
/// Hunger removed per kcal eaten.
const HUNGER_PER_KCAL: f64 = 1.0 / 1000.0;
const SEARCH_HOPS: usize = 8;
/// Hour of day (local, fractional) a night's sleep runs to, and the longest such sleep in hours.
const WAKE_HOUR: f64 = 7.0;
const MAX_NIGHT_SLEEP_H: f64 = 12.0;
/// From this hour (local) a sleep is the night's sleep, not a nap.
const EVENING_FROM_HOUR: f64 = 19.0;
/// What a whole-item meal is drunk with, in ml.
const MEAL_WATER_ML: f64 = 150.0;

struct AlarmKind(EventKind);

pub fn needs(sim: &Sim, who: Ent) -> Option<Needs> {
    if !sim.world.is_alive(Entity::new(who.0)) {
        return None;
    }
    who.view(&sim.world).try_cloned::<&Needs>()
}

/// Sets rates for the person's current activity and schedules the next threshold crossing.
fn update(sim: &mut Sim, who: Ent, mut n: Needs) {
    let now = sim.now();
    let asleep = worldsim_body::sleep::asleep(sim, who);
    n.hunger.set_rate(
        now,
        if asleep {
            HUNGER_PER_HOUR * 0.5
        } else {
            HUNGER_PER_HOUR
        },
    );
    n.fatigue.set_rate(
        now,
        if asleep {
            SLEEP_RECOVERY_PER_HOUR
        } else {
            FATIGUE_PER_HOUR
        },
    );
    sim.cancel(n.alarm);
    // Alarms mark crossing a threshold, so a level already past it raises none. A level a rounding error
    // short of it crosses now, which is no later crossing either: an alarm at this instant would wake the
    // person into the same update again.
    let crossing = |l: &Level, threshold: f64| {
        if l.at(now) < threshold {
            l.rises_to(threshold, now).filter(|t| *t > now)
        } else {
            None
        }
    };
    let next = [
        crossing(&n.hunger, HUNGER_ALARM),
        if asleep {
            None
        } else {
            crossing(&n.fatigue, FATIGUE_ALARM)
        },
    ]
    .into_iter()
    .flatten()
    .min();
    n.alarm = match next {
        Some(t) => {
            let kind = sim.res::<AlarmKind>().0;
            sim.schedule(t, kind, who.0, 0)
        }
        None => EventId::default(),
    };
    who.view(&sim.world).set(n);
}

/// Relieves hunger by `kcal` of satiety, for eating modelled by another mod (portions, nutrition,
/// spoilage) rather than by `needs:eat`.
pub fn satiate(sim: &mut Sim, who: Ent, kcal: f64) {
    if let Some(mut n) = needs(sim, who) {
        n.hunger.add(sim.now(), -kcal.max(0.0) * HUNGER_PER_KCAL);
        update(sim, who, n);
    }
}

/// The kcal of satiety that would take `who`'s hunger to zero now.
pub fn kcal_to_sate(sim: &Sim, who: Ent) -> Option<f64> {
    needs(sim, who).map(|n| n.hunger.at(sim.now()) / HUNGER_PER_KCAL)
}

/// Whether `req` is a trip this area proposed to get to a bed.
pub fn going_to_bed(req: &ActionRequest) -> bool {
    req.action == "base:go"
        && req.params.get("purpose").and_then(|p| p.as_str()) == Some(BED_PURPOSE)
}

const BED_PURPOSE: &str = "needs:bed";

fn reachable(sim: &Sim, actor: Ent, item: Ent) -> bool {
    if space::is_within(sim, item, actor) {
        return true;
    }
    if space::place_of(sim, item) != space::place_of(sim, actor) {
        return false;
    }
    let mut c = space::container(sim, item);
    while let Some(holder) = c {
        if life::is_person(sim, holder) {
            return false;
        }
        c = space::container(sim, holder);
    }
    true
}

/// The first item in `place` (at any depth, not held by a person) that has component `T` and that `who` may
/// use.
fn item_with<T: ComponentId>(sim: &Sim, who: Ent, place: Ent) -> Option<Ent> {
    let mut stack = vec![place];
    while let Some(c) = stack.pop() {
        for e in space::contents(sim, c) {
            if life::is_person(sim, e) {
                continue;
            }
            if e.view(&sim.world).has(T::id()) && access::permitted(sim, who, e) {
                return Some(e);
            }
            if !e.view(&sim.world).has(space::Place::id()) && !space::is_empty(sim, e) {
                stack.push(e);
            }
        }
    }
    None
}

/// Places holding an item of component `T` that `who` may use and that no person is holding. Found from the
/// items rather than by searching places, since such items are few and places are many and full of things.
fn places_with<T: ComponentId>(sim: &Sim, who: Ent) -> HashSet<Ent> {
    let mut items = Vec::new();
    sim.world
        .query::<()>()
        .with(T::id())
        .build()
        .each_entity(|e, _| items.push(Ent::from(e)));
    let mut out = HashSet::new();
    'items: for item in items {
        let mut c = space::container(sim, item);
        while let Some(holder) = c {
            if life::is_person(sim, holder) {
                continue 'items;
            }
            if holder.view(&sim.world).has(space::Place::id()) {
                break;
            }
            c = space::container(sim, holder);
        }
        if let Some(place) = c
            && !out.contains(&place)
            && access::permitted(sim, who, item)
        {
            out.insert(place);
        }
    }
    out
}

/// The nearest place, by number of exits through places `who` may enter, with an item of component `T` that
/// `who` may use. Proposals walk there in one go: re-deciding at every place on the way lets other pulls
/// turn people round mid-route.
fn nearest_with<T: ComponentId>(sim: &Sim, who: Ent, from: Ent) -> Option<Ent> {
    let targets = places_with::<T>(sim, who);
    if targets.is_empty() {
        return None;
    }
    let mut seen = HashSet::from([from]);
    let mut queue = VecDeque::new();
    for ex in space::exits(sim, from) {
        if seen.insert(ex.to) && access::permitted(sim, who, ex.to) {
            queue.push_back((ex.to, 1));
        }
    }
    while let Some((place, hops)) = queue.pop_front() {
        if targets.contains(&place) {
            return Some(place);
        }
        if hops < SEARCH_HOPS {
            for ex in space::exits(sim, place) {
                if seen.insert(ex.to) && access::permitted(sim, who, ex.to) {
                    queue.push_back((ex.to, hops + 1));
                }
            }
        }
    }
    None
}

fn is_night(t: Time) -> bool {
    let h = calendar::to_civil(t).hour;
    !(6..22).contains(&h)
}

pub struct NeedsMod;

impl Mod for NeedsMod {
    fn id(&self) -> &str {
        "needs"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<Food>("needs:Food")?;
        sim.tag::<Bed>("needs:Bed")?;
        sim.component::<Needs>("needs:Needs")?;
        sim.world
            .component::<Food>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();

        let kind = sim.on_event("needs:alarm", |sim, ev| {
            let who = Ent(ev.subject);
            if needs(sim, who).is_some_and(|n| n.alarm == ev.id) {
                agency::wake(sim, who);
            }
        })?;
        sim.insert_res(AlarmKind(kind));

        sim.subscribe::<Appeared>(|sim, a| {
            if !life::is_person(sim, a.who) || needs(sim, a.who).is_some() {
                return;
            }
            let now = sim.now();
            let rng = &mut sim.res_mut::<WorldRng>().0;
            let (h, f) = (0.1 + rng.unit() * 0.4, 0.1 + rng.unit() * 0.3);
            let n = Needs {
                hunger: Level::new(h, HUNGER_PER_HOUR, now, 0.0, 1.0),
                fatigue: Level::new(f, FATIGUE_PER_HOUR, now, 0.0, 1.0),
                alarm: EventId::default(),
            };
            update(sim, a.who, n);
        });
        sim.subscribe::<worldsim_base::Leaving>(|sim, l| {
            if let Some(n) = needs(sim, l.who) {
                sim.cancel(n.alarm);
            }
        });

        agency::define(
            sim,
            ActionDef::new("needs:eat")
                .form(Form::new().object("food", &["needs:Food"]))
                .validate(|sim, actor, req| {
                    let [food] = req.targets.as_slice() else {
                        return Err(Refusal::new("base:bad_request", "expects [food]"));
                    };
                    if !food.view(&sim.world).has(Food::id()) {
                        return Err(Refusal::new(
                            "needs:not_food",
                            life::display_name(sim, *food),
                        ));
                    }
                    if !reachable(sim, actor, *food) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, *food),
                        ));
                    }
                    if needs(sim, actor).is_none() {
                        return Err(Refusal::new(
                            "needs:no_needs",
                            life::display_name(sim, actor),
                        ));
                    }
                    Ok(())
                })
                .duration(|_, _, _, _| Duration::mins(15))
                .on_start(|sim, actor, req| {
                    worldsim_body::ingest::eaten(sim, actor, req.targets[0]);
                })
                .effect(|sim, actor, req, _| {
                    let food = req.targets[0];
                    let kcal = food
                        .view(&sim.world)
                        .try_cloned::<&Food>()
                        .map(|f| f.kcal)
                        .unwrap_or(0.0);
                    if let Some(mut n) = needs(sim, actor) {
                        n.hunger.add(sim.now(), -(kcal as f64) * HUNGER_PER_KCAL);
                        update(sim, actor, n);
                    }
                    worldsim_body::basics::ingest(sim, actor, kcal as f64, MEAL_WATER_ML);
                    sim.delete(food);
                    Step::Done
                }),
        )?;

        agency::define(
            sim,
            ActionDef::new("needs:sleep")
                .form(Form::new().target("in", &["needs:Bed"]))
                .asleep()
                .clock_bound()
                .validate(|sim, actor, req| {
                    let [bed] = req.targets.as_slice() else {
                        return Err(Refusal::new("base:bad_request", "expects [bed]"));
                    };
                    if !bed.view(&sim.world).has(Bed::id()) || !reachable(sim, actor, *bed) {
                        return Err(Refusal::new("needs:no_bed", life::display_name(sim, *bed)));
                    }
                    Ok(())
                })
                .duration(|sim, actor, _, _| {
                    let now = sim.now();
                    let f = needs(sim, actor).map(|n| n.fatigue.at(now)).unwrap_or(0.5);
                    let rested = (f / -SLEEP_RECOVERY_PER_HOUR).max(1.0);
                    // Sleep begun in the evening or at night lasts until morning even once rested.
                    let c = calendar::to_civil(now);
                    let h = c.hour as f64 + c.minute as f64 / 60.0;
                    let to_morning = if !(6.0..EVENING_FROM_HOUR).contains(&h) {
                        (WAKE_HOUR + 24.0 - h) % 24.0
                    } else {
                        0.0
                    };
                    Duration::from_secs_f64(rested.max(to_morning.min(MAX_NIGHT_SLEEP_H)) * 3600.0)
                }),
        )?;
        perceive::add_view(sim, felt);
        worldsim_base::carry::set_hands(sim, "needs:eat", 1.0);
        interact::add_offers(sim, |sim, _actor, thing, out| {
            let v = thing.view(&sim.world);
            if v.has(Bed::id()) {
                out.push(Offer::new(
                    ActionRequest::new("needs:sleep").target(thing),
                    6.0,
                ));
            } else if v.has(Food::id()) {
                out.push(Offer::new(
                    ActionRequest::new("needs:eat").target(thing),
                    6.0,
                ));
            }
        });
        worldsim_body::ingest::declare_eating(sim, "needs:eat");
        // Falling asleep and waking, however it happens, set the rates.
        sim.subscribe::<worldsim_body::sleep::SleepChanged>(|sim, s| {
            if let Some(n) = needs(sim, s.who) {
                update(sim, s.who, n);
            }
        });

        decide::add_proposer(sim, |sim, actor, out| {
            let Some(n) = needs(sim, actor) else { return };
            let Some(here) = space::place_of(sim, actor) else {
                return;
            };
            let now = sim.now();
            if n.hunger.at(now) >= 0.35 {
                let food = item_with::<Food>(sim, actor, here).or_else(|| {
                    worldsim_base::carry::at_hand(sim, actor)
                        .into_iter()
                        .find(|f| {
                            f.view(&sim.world).has(Food::id()) && access::permitted(sim, actor, *f)
                        })
                });
                match food {
                    Some(f) => out.push(ActionRequest::new("needs:eat").target(f)),
                    None => out.extend(nearest_with::<Food>(sim, actor, here).map(|p| {
                        ActionRequest::new("base:go")
                            .target(p)
                            .param("purpose", "needs:food")
                    })),
                }
            }
            if n.fatigue.at(now) >= 0.5 || is_night(now) {
                match item_with::<Bed>(sim, actor, here) {
                    Some(b) => out.push(ActionRequest::new("needs:sleep").target(b)),
                    None => out.extend(nearest_with::<Bed>(sim, actor, here).map(|p| {
                        ActionRequest::new("base:go")
                            .target(p)
                            .param("purpose", BED_PURPOSE)
                    })),
                }
            }
        });

        decide::add_appraiser(sim, |sim, actor, req| {
            let Some(n) = needs(sim, actor) else {
                return 0.0;
            };
            let now = sim.now();
            let (hunger, fatigue) = (n.hunger.at(now), n.fatigue.at(now));
            // At night people sleep, or go back to sleep, whether or not they feel tired.
            let night = if is_night(now) { 1.2 } else { 0.0 };
            match req.action.as_str() {
                "needs:eat" => hunger * 2.0 - 0.6,
                "needs:sleep" => fatigue * 2.0 - 0.8 + night,
                "base:go" => match req.params.get("purpose").and_then(|p| p.as_str()) {
                    Some("needs:food") => hunger * 1.8 - 0.6,
                    Some(BED_PURPOSE) => fatigue * 1.8 - 0.8 + night,
                    _ => 0.0,
                },
                _ => 0.0,
            }
        });
        Ok(())
    }
}

/// How hungry and tired someone feels, in their own words, once it is worth noticing.
fn felt(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if observer != seen {
        return;
    }
    let Some(n) = needs(sim, seen) else {
        return;
    };
    let now = sim.now();
    let say = |v: f64, icon: &str, words: [&str; 3]| -> Option<Span> {
        let (text, tone) = match v {
            v if v >= 0.85 => (words[2], Tone::Bad),
            v if v >= 0.6 => (words[1], Tone::Warn),
            v if v >= 0.35 => (words[0], Tone::Dim),
            _ => return None,
        };
        Some(
            Span::new()
                .icon(icon)
                .text(text)
                .tone(tone)
                .gauge(v as f32),
        )
    };
    if let Some(s) = say(
        n.hunger.at(now),
        "mdi:silverware-fork-knife",
        ["peckish", "hungry", "starving"],
    ) {
        p.glance("needs:hunger", "", s);
    }
    if let Some(s) = say(
        n.fatigue.at(now),
        "mdi:sleep",
        ["a little tired", "tired", "exhausted"],
    ) {
        p.glance("needs:fatigue", "", s);
    }
}
