//! The base mod: the shared world substrate.
//!
//! Every area (cooking, clothing, disease, injury, pregnancy, needs, mind, social, economy, ...) is its
//! own mod built on this one. They meet through what this mod defines rather than through each other:
//!
//! - [`life`]: people, birth and age; [`body`]: bodies as trees of parts with features;
//! - [`space`]: places and containment; [`matter`]: objects, materials, mass and volume;
//! - [`agency`]: actions with durations, identical for the player and NPCs;
//! - [`decide`]: the hooks NPC decision-making uses (proposers and appraisers);
//! - [`builtin`]: waiting, walking, handling objects, and speaking (the carrier of utterances, whose acts
//!   other mods define);
//! - [`population`]: people at coarse resolution and the transition to individuals;
//! - [`invariant`]: the minor/adult invariant;
//! - [`quantity`]: shared representations of quantities; [`calendar`]: dates; [`rng`]: determinism;
//! - [`prose`]: writing descriptions from parts.

pub mod access;
pub mod agency;
pub mod body;
pub mod builtin;
pub mod calendar;
pub mod carry;
pub mod closure;
pub mod decide;
pub mod form;
pub mod interact;
pub mod invariant;
pub mod life;
pub mod matter;
pub mod perceive;
pub mod population;
pub mod present;
pub mod prose;
pub mod quantity;
pub mod refer;
pub mod rich;
pub mod rng;
pub mod rooms;
pub mod screen;
pub mod space;

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::fmt;
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim, Time};

/// Why something was refused. `code` is a namespaced identifier (`"base:out_of_reach"`) that clients
/// and other mods match on; `detail` is for people reading logs. `say` is what the refused person is
/// told, when the refusing code knows better than the code's general explanation
/// ([`present::Reason`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub code: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub say: String,
}

impl Refusal {
    pub fn new(code: &str, detail: impl Into<String>) -> Self {
        Refusal {
            code: code.to_string(),
            detail: detail.into(),
            say: String::new(),
        }
    }
    pub fn say(mut self, s: impl Into<String>) -> Self {
        self.say = s.into();
        self
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.code, self.detail)
    }
}

/// Where a world starts on the timeline and the seed everything random derives from. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct WorldStart {
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    #[serde(default)]
    pub seed: u64,
}

/// The world's shared random stream.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct WorldRng(pub rng::Rng);

/// Something went wrong that the simulation can continue past. Observable, so clients and logs see it.
#[derive(Serialize, Clone, Debug)]
pub struct Problem {
    pub what: String,
}

/// A person now exists as an individual: created in data, born, or refined from a population. Mods that
/// keep per-person state set it up here.
#[derive(Serialize, Clone, Debug)]
pub struct Appeared {
    pub who: Ent,
}

/// A person is about to stop existing as an individual (coarsened into a population, or removed). Their
/// entity is still intact while this is handled.
#[derive(Serialize, Clone, Debug)]
pub struct Leaving {
    pub who: Ent,
}

pub struct PersonSpec {
    pub name: life::PersonName,
    pub born: Time,
    /// Body plan def.
    pub plan: Ent,
    pub place: Ent,
}

/// Creates a person, with a body from their plan, in a place, and lets them start deciding.
pub fn spawn_person(sim: &mut Sim, spec: PersonSpec) -> Ent {
    let e = create_person(sim, spec);
    setup_person(sim, e);
    e
}

/// Creates a person as [`spawn_person`] does but does not set them up, so that whoever decides things
/// about them (a character creator, as data does) can set those first; [`setup_person`] then lets every
/// mod invent the rest.
pub fn create_person(sim: &mut Sim, spec: PersonSpec) -> Ent {
    let e: Ent = sim
        .world
        .entity()
        .add(life::Person::id())
        .set(life::Born { at: spec.born })
        .set(spec.name)
        .set(body::Body {
            plan: spec.plan,
            parts: Vec::new(),
        })
        .into();
    space::put_in(sim, e, spec.place);
    e
}

/// Completes a person whose components were set elsewhere (by data): agent, body parts, then
/// [`Appeared`] and a first decision.
pub fn setup_person(sim: &mut Sim, e: Ent) {
    e.view(&sim.world).add(agency::Agent::id());
    if let Err(err) = body::instantiate(sim, e) {
        sim.emit(Problem {
            what: format!("body of {}: {err}", life::display_name(sim, e)),
        });
    }
    sim.emit(Appeared { who: e });
    decide::idle(sim, e);
}

/// Removes a person from the world. What they carry is left in their place, or in `fallback` if they
/// are nowhere.
pub fn remove_person(sim: &mut Sim, e: Ent, fallback: Option<Ent>) {
    sim.emit(Leaving { who: e });
    agency::interrupt(sim, e);
    if let Some(here) = space::place_of(sim, e).or(fallback) {
        for item in space::contents(sim, e) {
            space::put_in(sim, item, here);
        }
    }
    body::remove_parts(sim, e);
    sim.delete(e);
}

fn inherit<T: ComponentId>(sim: &Sim) {
    sim.world
        .component::<T>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
}

pub struct Base;

impl Mod for Base {
    fn id(&self) -> &str {
        "base"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<WorldStart>("base:WorldStart")?;
        sim.observable::<Problem>("base:Problem")?;
        sim.observable::<Appeared>("base:Appeared")?;
        sim.observable::<Leaving>("base:Leaving")?;
        sim.singleton("base:WorldRng", WorldRng(rng::Rng::new(0)))?;

        sim.tag::<life::Person>("base:Person")?;
        sim.component::<life::Born>("base:Born")?;
        sim.component::<life::Name>("base:Name")?;
        sim.component::<life::PersonName>("base:PersonName")?;
        sim.component::<life::Pronouns>("base:Pronouns")?;

        sim.component::<body::BodyPlan>("base:BodyPlan")?;
        sim.component::<body::PartKind>("base:PartKind")?;
        sim.component::<body::Body>("base:Body")?;
        sim.component::<body::BodyPart>("base:BodyPart")?;

        sim.tag::<space::Place>("base:Place")?;
        sim.relation::<space::In>("base:In")?;
        sim.world
            .component::<space::In>()
            .add(flecs::Exclusive)
            .add(flecs::DontFragment);
        space::register(sim)?;
        sim.component::<space::Exits>("base:Exits")?;
        sim.component::<space::Belongs>("base:Belongs")?;
        sim.component::<matter::Measure>("base:Measure")?;
        sim.component::<matter::Make>("base:Make")?;
        sim.component::<matter::Wear>("base:Wear")?;
        sim.component::<matter::Specs>("base:Specs")?;
        sim.component::<matter::Origin>("base:Origin")?;

        sim.tag::<matter::Item>("base:Item")?;
        sim.component::<matter::Material>("base:Material")?;
        sim.relation::<matter::MadeOf>("base:MadeOf")?;
        sim.component::<matter::Mass>("base:Mass")?;
        sim.component::<matter::Volume>("base:Volume")?;
        sim.component::<matter::Container>("base:Container")?;
        sim.component::<matter::Stock>("base:Stock")?;

        // Kind-level data is shared by instances rather than copied into each.
        inherit::<body::BodyPlan>(sim);
        inherit::<body::PartKind>(sim);
        inherit::<matter::Material>(sim);
        inherit::<space::Belongs>(sim);
        inherit::<matter::Measure>(sim);
        inherit::<matter::Make>(sim);
        inherit::<matter::Specs>(sim);
        inherit::<builtin::SpeechAct>(sim);
        inherit::<life::Name>(sim);
        inherit::<life::Pronouns>(sim);

        sim.singleton("base:Violations", invariant::Violations::default())?;
        let guard = invariant::Guard::new(sim);
        invariant::install(sim, guard.clone());
        sim.insert_res(guard);

        agency::register(sim)?;
        decide::register(sim)?;
        builtin::register(sim)?;
        population::register(sim)?;
        refer::register(sim);
        form::register(sim)?;
        perceive::register(sim);
        present::register(sim)?;
        interact::register(sim);
        closure::register(sim)?;
        rooms::register(sim)?;
        access::register(sim);
        carry::register(sim)?;
        screen::register(sim)?;
        inherit::<screen::Screen>(sim);
        sim.observable::<life::Birth>("base:Birth")?;

        sim.on_new_world(new_world);
        Ok(())
    }
}

/// Sets up a world built from data: places it on its timeline, completes what data leaves to code, and
/// sets up the people in it.
fn new_world(sim: &mut Sim) -> anyhow::Result<()> {
    if let Some(start) = sim.world.try_cloned::<&WorldStart>() {
        sim.set_now(start.at)?;
        *sim.single_mut::<WorldRng>() = WorldRng(rng::Rng::keyed(start.seed, &[0]));
    }
    space::mirror_exits(sim);
    matter::expand_stock(sim);
    space::settle_all(sim);
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        setup_person(sim, p);
    }
    population::update_resolution(sim);
    rooms::update_resolution(sim);
    Ok(())
}
