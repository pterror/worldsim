//! The minor/adult invariant: the sexual parts of the simulation never involve minors.
//!
//! This is an invariant of the simulation state, not a filter on output. It holds in three layers:
//!
//! 1. **Actions.** An action is sexual if its definition says so or any registered classifier says so
//!    (see [`crate::agency::add_sexual_classifier`]). A sexual action is refused unless every participant
//!    *and* everything it refers to passes [`check`]. The check runs when the action starts and again at
//!    every step boundary, inside the action registry, so no mod's action can skip it.
//! 2. **State.** Components and relations that carry sexual meaning (arousal, attraction to someone, a
//!    sexual memory about someone) are registered with [`guard_component`] / [`guard_relation`]. If one is
//!    ever added to an entity that fails the check, or with a target that fails it, it is removed at once
//!    and the violation is recorded in [`Violations`]. Mods should check before writing; this is the
//!    backstop that keeps the state clean if one doesn't.
//! 3. **Fail-closed identity.** The check passes an entity only if it is not age-bearing (an object, a
//!    place) or is an individual known to be an adult now. Anything age-bearing with an unknown age, and any
//!    aggregate of people (a population), fails.
//!
//! The adult age is [`crate::life::ADULT_AGE_YEARS`], a constant no data or mod can change.

use crate::Refusal;
use crate::life::{ADULT_AGE_YEARS, Born, Person};
use crate::population::{Populated, Population};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use worldsim_engine::{Clock, Ent, Sim, Time};

/// Whether `e` may be involved in something sexual at `now`, as a participant or as what it is about.
pub fn check_entity(world: &World, now: Time, e: Entity) -> Result<(), Refusal> {
    if !world.is_alive(e) {
        return Err(Refusal::new("base:no_such_entity", format!("#{}", *e)));
    }
    let v = world.entity_from_id(e);
    if v.has(Population::id()) || v.has(Populated::id()) {
        return Err(Refusal::new(
            "base:not_an_individual",
            "an aggregate of people cannot be involved",
        ));
    }
    let born = v.try_cloned::<&Born>();
    if born.is_none() && !v.has(Person::id()) {
        return Ok(());
    }
    match born {
        None => Err(Refusal::new(
            "base:age_unknown",
            "age-bearing entity without a known age",
        )),
        Some(b) if crate::calendar::age_years(b.at, now) < ADULT_AGE_YEARS => Err(Refusal::new(
            "base:minor",
            "the sexual parts of the simulation never involve minors",
        )),
        Some(_) => Ok(()),
    }
}

/// Checks every entity in `involved`.
pub fn check(sim: &Sim, involved: impl IntoIterator<Item = Ent>) -> Result<(), Refusal> {
    let now = sim.now();
    for e in involved {
        check_entity(&sim.world, now, Entity::new(e.0))?;
    }
    Ok(())
}

/// Record of state the backstop had to remove. Empty in a correct world; tests assert it stays empty.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct Violations(pub Vec<String>);

impl Violations {
    pub fn count(&self) -> usize {
        self.0.len()
    }
    pub fn list(&self) -> Vec<String> {
        self.0.clone()
    }
}

/// The guarded ids, shared by the observers.
pub(crate) struct Guard {
    clock: Clock,
    components: RefCell<Vec<(Entity, String)>>,
    relations: RefCell<Vec<(Entity, String)>>,
}

impl Guard {
    pub(crate) fn new(sim: &Sim) -> Rc<Guard> {
        Rc::new(Guard {
            clock: sim.clock(),
            components: Default::default(),
            relations: Default::default(),
        })
    }

    fn reject(world: &World, what: String) {
        world.get::<&mut Violations>(|v| v.0.push(what));
    }

    fn check_component(&self, world: &World, e: Entity, id: Entity, name: &str) {
        if let Err(r) = check_entity(world, self.clock.now(), e) {
            Self::reject(world, format!("{name} on #{}: {}", *e, r.code));
            world.entity_from_id(e).remove(id);
        }
    }

    fn check_pair(&self, world: &World, e: Entity, rel: Entity, target: Entity, name: &str) {
        let now = self.clock.now();
        if let Err(r) = check_entity(world, now, e).and_then(|_| check_entity(world, now, target)) {
            Self::reject(world, format!("{name} #{} -> #{}: {}", *e, *target, r.code));
            world.entity_from_id(e).remove((rel, target));
        }
    }

    /// Re-checks everything guarded that involves `e`, after `e` became age-bearing or its birth changed.
    fn recheck(&self, world: &World, e: Entity) {
        let view = world.entity_from_id(e);
        for (id, name) in self.components.borrow().iter() {
            if view.has(*id) {
                self.check_component(world, e, *id, name);
            }
        }
        for (rel, name) in self.relations.borrow().iter() {
            let mut targets = Vec::new();
            view.each_target(*rel, |t| targets.push(t.id()));
            for t in targets {
                self.check_pair(world, e, *rel, t, name);
            }
            let mut holders = Vec::new();
            world
                .query::<()>()
                .with((*rel, e))
                .build()
                .each_entity(|h, _| holders.push(h.id()));
            for h in holders {
                self.check_pair(world, h, *rel, e, name);
            }
        }
    }
}

pub(crate) fn install(sim: &mut Sim, guard: Rc<Guard>) {
    let g = guard.clone();
    sim.world
        .observer::<flecs::OnSet, ()>()
        .with(Born::id())
        .each_entity(move |e, _| g.recheck(&e.world(), e.id()));
    let g = guard;
    sim.world
        .observer::<flecs::OnAdd, ()>()
        .with(Person::id())
        .each_entity(move |e, _| g.recheck(&e.world(), e.id()));
}

fn guard_of(sim: &Sim) -> Rc<Guard> {
    sim.res::<Rc<Guard>>().clone()
}

/// Registers a component (or tag) as sexual: an entity holding it must pass [`check`].
pub fn guard_component(sim: &mut Sim, id: Entity) {
    let guard = guard_of(sim);
    let name = sim
        .names
        .by_id(*id)
        .map(|i| i.name.clone())
        .unwrap_or_else(|| format!("#{}", *id));
    guard.components.borrow_mut().push((id, name.clone()));
    let has_data = sim
        .names
        .by_id(*id)
        .is_some_and(|i| i.kind == worldsim_engine::Kind::Component);
    // A component with data may only be removed once its value is written (OnSet); a tag has no value
    // and no OnSet.
    let check = move |e: EntityView, _: ()| guard.check_component(&e.world(), e.id(), id, &name);
    if has_data {
        sim.world
            .observer::<flecs::OnSet, ()>()
            .with(id)
            .each_entity(check);
    } else {
        sim.world
            .observer::<flecs::OnAdd, ()>()
            .with(id)
            .each_entity(check);
    }
}

/// Registers a relation as sexual: both the subject and the target of `(rel, target)` must pass [`check`].
pub fn guard_relation(sim: &mut Sim, rel: Entity) {
    let guard = guard_of(sim);
    let name = sim
        .names
        .by_id(*rel)
        .map(|i| i.name.clone())
        .unwrap_or_else(|| format!("#{}", *rel));
    guard.relations.borrow_mut().push((rel, name.clone()));
    sim.world
        .observer::<flecs::OnAdd, ()>()
        .with((rel, flecs::Wildcard::ID))
        .each_iter(move |it, i, _| {
            let world = it.world();
            let e = it.entity(i).id();
            let target = it.pair(0).second_id().id();
            guard.check_pair(&world, e, rel, target, &name);
        });
}
