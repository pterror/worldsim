//! Objects and materials.
//!
//! Item kinds and materials are prefabs defined in data; an object is an instance (`is_a`) of its kind and
//! inherits the kind's components. Every area hangs its own properties on the same material and kind
//! entities (a clothing mod adds stretch and friction to fabric materials, a cooking mod adds moisture and
//! doneness to foods), which is how areas meet: through shared things rather than rules for each pair.
//!
//! Amounts that can be split, merged or coarsened are integers in small units so that they are conserved
//! exactly: mass in milligrams, volume in microlitres.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Ent, Sim};

/// An object: something that can be carried, put in things and acted on.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Item;

/// Properties of a material that are best measured.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Material {
    pub density_kg_m3: f32,
}

/// Relation `(MadeOf, material)`; an object may be made of several materials.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct MadeOf;

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Mass {
    pub mg: i64,
}

/// The space something takes up.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Volume {
    pub ul: i64,
}

/// Something other things can be put in.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Container {
    pub capacity_ul: i64,
}

/// What a person can carry in total, in milligrams.
pub const CARRY_LIMIT_MG: i64 = 25_000_000;

pub fn mass_mg(sim: &Sim, e: Ent) -> i64 {
    e.view(&sim.world)
        .try_cloned::<&Mass>()
        .map(|m| m.mg)
        .unwrap_or(0)
}

pub fn volume_ul(sim: &Sim, e: Ent) -> i64 {
    e.view(&sim.world)
        .try_cloned::<&Volume>()
        .map(|v| v.ul)
        .unwrap_or(0)
}

pub fn is_item(sim: &Sim, e: Ent) -> bool {
    e.view(&sim.world).has(Item::id())
}

/// Creates an instance of a kind (a prefab def) inside `container`. It is an [`Item`] if the kind is.
pub fn spawn_item(sim: &Sim, kind: Ent, container: Ent) -> Ent {
    let e: Ent = sim.world.entity().is_a(kind.0).into();
    crate::space::put_in(sim, e, container);
    e
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StockLine {
    pub kind: Ent,
    pub count: u32,
}

/// Data shorthand for filling a container or place with objects: when the world is ready each line
/// becomes `count` objects of `kind` inside the entity, and the component is removed.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Stock {
    pub items: Vec<StockLine>,
}

pub(crate) fn expand_stock(sim: &Sim) {
    let mut stocked = Vec::new();
    sim.world
        .each_entity::<&Stock>(|e, s| stocked.push((Ent::from(e), s.clone())));
    for (e, stock) in stocked {
        for line in stock.items {
            for _ in 0..line.count {
                spawn_item(sim, line.kind, e);
            }
        }
        e.view(&sim.world).remove(Stock::id());
    }
}
