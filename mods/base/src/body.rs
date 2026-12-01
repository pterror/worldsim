//! Bodies: trees of parts with named features.
//!
//! A body plan is a prefab defined in data: its parts, each of a part kind, each attached to a parent part.
//! A part kind is a prefab listing its features, the landmarks other areas refer to (a breast's upper and
//! lower pole, areola, nipple, lateral edge and fold; a shoulder; a waist). No geometry: areas describe
//! where things are by parts, features and relations between them.
//!
//! Parts are entities that inherit from their kind, so an area can give every part of a kind properties
//! (tissue firmness, insulation) by adding components to the kind, and give one person's part its own
//! values by setting them on the part.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Ent, Sim};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlanPart {
    /// Identifies the part within the plan ("left_breast").
    pub key: String,
    pub kind: Ent,
    /// Key of the parent part; `None` for the root.
    #[serde(default)]
    pub parent: Option<String>,
}

/// On a body plan prefab.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct BodyPlan {
    pub parts: Vec<PlanPart>,
}

/// On a part kind prefab: the landmark keys parts of this kind have.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PartKind {
    #[serde(default)]
    pub features: Vec<String>,
}

/// On something with a body. `parts` follows the plan's order and is filled by [`instantiate`].
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Body {
    pub plan: Ent,
    #[serde(default)]
    pub parts: Vec<Ent>,
}

/// On a part entity.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct BodyPart {
    pub owner: Ent,
    /// The parent part, or the owner for the root.
    pub parent: Ent,
    /// Index into the owner's plan.
    pub index: u16,
}

/// Creates the parts of `owner`'s body from its plan, if they do not exist yet.
pub fn instantiate(sim: &Sim, owner: Ent) -> Result<(), String> {
    let Some(mut body) = owner.view(&sim.world).try_cloned::<&Body>() else {
        return Err("no Body".into());
    };
    if !body.parts.is_empty() {
        return Ok(());
    }
    let plan = body
        .plan
        .view(&sim.world)
        .try_cloned::<&BodyPlan>()
        .ok_or_else(|| {
            format!(
                "body plan {:?} has no BodyPlan",
                sim.defs.name_of(body.plan)
            )
        })?;
    let mut parts = Vec::with_capacity(plan.parts.len());
    for (i, p) in plan.parts.iter().enumerate() {
        let parent = match &p.parent {
            None => owner,
            Some(key) => {
                let j = plan.parts[..i]
                    .iter()
                    .position(|q| &q.key == key)
                    .ok_or_else(|| {
                        format!(
                            "part {:?}: parent {key:?} must come earlier in the plan",
                            p.key
                        )
                    })?;
                parts[j]
            }
        };
        let e: Ent = sim
            .world
            .entity()
            .is_a(p.kind.0)
            .set(BodyPart {
                owner,
                parent,
                index: i as u16,
            })
            .into();
        parts.push(e);
    }
    body.parts = parts;
    owner.view(&sim.world).set(body);
    Ok(())
}

/// Deletes `owner`'s part entities.
pub fn remove_parts(sim: &mut Sim, owner: Ent) {
    let Some(body) = owner.view(&sim.world).try_cloned::<&Body>() else {
        return;
    };
    for p in body.parts {
        sim.delete(p);
    }
}

/// The part with this key in `owner`'s plan.
pub fn part(sim: &Sim, owner: Ent, key: &str) -> Option<Ent> {
    let body = owner.view(&sim.world).try_cloned::<&Body>()?;
    let plan = body.plan.view(&sim.world).try_cloned::<&BodyPlan>()?;
    let i = plan.parts.iter().position(|p| p.key == key)?;
    body.parts.get(i).copied()
}

/// The key of a part within its owner's plan.
pub fn part_key(sim: &Sim, part: Ent) -> Option<String> {
    let bp = part.view(&sim.world).try_cloned::<&BodyPart>()?;
    let body = bp.owner.view(&sim.world).try_cloned::<&Body>()?;
    let plan = body.plan.view(&sim.world).try_cloned::<&BodyPlan>()?;
    plan.parts.get(bp.index as usize).map(|p| p.key.clone())
}

/// How people speak of the areas of a body of this plan, head to foot: each region a set of the plan's
/// part keys. Clients lay out what a person wears and what marks their body by region. On body plan
/// prefabs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Regions {
    pub list: Vec<Region>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Region {
    /// Identifies the region within the plan.
    pub key: String,
    pub label: String,
    pub parts: Vec<String>,
}

/// How a body of this plan is drawn as a schematic figure, facing the viewer: each part in a cell of a grid
/// (its right side on the viewer's left). Clients lay out what is on a body over it. On body plan prefabs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Figure {
    pub cols: u8,
    pub cells: Vec<FigureCell>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FigureCell {
    /// Part key in the plan.
    pub part: String,
    /// Row and column from 1, and how many columns it spans.
    pub row: u8,
    pub col: u8,
    #[serde(default = "one")]
    pub span: u8,
    /// What the cell is called on the figure ("right hand").
    pub label: String,
}

fn one() -> u8 {
    1
}
