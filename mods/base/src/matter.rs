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
/// Makes a thing of `kind` in `container`, filled with what its kind stocks (a pack of pads holds its pads).
pub fn spawn_item(sim: &Sim, kind: Ent, container: Ent) -> Ent {
    let e: Ent = sim.world.entity().is_a(kind.0).into();
    crate::space::put_in(sim, e, container);
    if let Some(stock) = e.view(&sim.world).try_cloned::<&Stock>() {
        e.view(&sim.world).remove(Stock::id());
        for line in stock.items {
            for _ in 0..line.count {
                spawn_item(sim, line.kind, e);
            }
        }
    }
    e
}

/// How an amount of a kind is reckoned when people speak of it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// By weight ("about 600 g").
    #[default]
    Mass,
    /// In pieces of [`Measure::piece_mg`] ("6 eggs", "4 cloves").
    Count,
    /// By volume, at [`Measure::g_per_ml`] ("about 750 ml").
    Volume,
    /// As a share of the full pack ("about half left").
    Share,
}

/// On a kind: how amounts of it are counted and named, and the pack it comes in. The amount itself is
/// always the thing's [`Mass`]: using part of something leaves the rest with less mass, which this says in
/// the units people use.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Measure {
    pub by: By,
    /// Mass of one piece, for counting.
    pub piece_mg: i64,
    /// A piece, and pieces ("clove", "cloves").
    pub piece: String,
    pub pieces: String,
    /// What it comes in when whole ("tin", "carton", "bulb"); empty when it does not come packed.
    pub pack: String,
    /// Its mass when whole: a full pack, or the usual piece.
    pub full_mg: i64,
    pub g_per_ml: f32,
}

/// On a kind or a thing: who made it and as what. Real makes and models in a modern setting.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Make {
    pub brand: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

/// How worn something is: 0 new, 1 worn out. Areas read it where wear matters (a blunt knife, a non-stick
/// pan that no longer is).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Wear {
    pub level: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SpecLine {
    pub label: String,
    pub value: crate::rich::Rich,
}

/// On a kind: specifications as a buyer would read them (dimensions, capacity, power) that no area models.
/// What an area does model it presents itself, from its own state.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Specs {
    pub lines: Vec<SpecLine>,
}

/// On a thing: where it came from. Set by whatever made, served, bought or split it.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Origin {
    /// How it came to be, as one would say it: "made", "left over", "served", "bought".
    pub how: String,
    /// Who made or got it.
    #[serde(default)]
    pub by: Ent,
    /// Where: the place it was made or the shop it came from.
    #[serde(default)]
    pub at: Ent,
    #[serde(with = "crate::calendar::serde_time")]
    pub when: worldsim_engine::Time,
    /// The kind of thing it was made as or is part of (the dish it is left over from), if not its own kind.
    #[serde(default)]
    pub of: Ent,
    /// What went into it, the most first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<Ent>,
}

/// An amount of a kind, in the words people use for it: "6 eggs", "about 600 g", "about half left".
pub fn amount_words(m: &Measure, mg: i64) -> String {
    let g = mg as f64 / 1000.0;
    let grams = |g: f64| match g {
        g if g < 1.0 => "a trace".to_string(),
        g if g < 20.0 => format!("about {g:.0} g"),
        g if g < 1000.0 => format!("about {:.0} g", (g / 10.0).round() * 10.0),
        g => format!("about {:.1} kg", g / 1000.0).replace(".0 kg", " kg"),
    };
    let share = |f: f64| match f {
        f if f >= 0.97 => "full",
        f if f >= 0.7 => "mostly full",
        f if f >= 0.4 => "about half left",
        f if f >= 0.15 => "a little left",
        _ => "almost empty",
    };
    match m.by {
        By::Count if m.piece_mg > 0 => {
            let n = (mg as f64 / m.piece_mg as f64).round().max(0.0) as i64;
            match n {
                0 => format!("less than a {}", m.piece),
                1 => format!("1 {}", m.piece),
                n => format!("{n} {}", m.pieces),
            }
        }
        By::Volume => {
            let ml = g / m.g_per_ml.max(0.05) as f64;
            let words = match ml {
                ml if ml < 5.0 => "a drop".to_string(),
                ml if ml < 100.0 => format!("about {:.0} ml", ml),
                ml if ml < 1000.0 => format!("about {:.0} ml", (ml / 50.0).round() * 50.0),
                ml => format!("about {:.1} l", ml / 1000.0).replace(".0 l", " l"),
            };
            if m.full_mg > 0 && !m.pack.is_empty() {
                let f = mg as f64 / m.full_mg as f64;
                if f >= 0.97 {
                    return "full".into();
                }
                return format!("{words} left");
            }
            words
        }
        By::Share if m.full_mg > 0 && m.pack.is_empty() => match mg as f64 / m.full_mg as f64 {
            f if f >= 0.97 => "whole",
            f if f >= 0.7 => "most of one",
            f if f >= 0.4 => "about half",
            f if f >= 0.15 => "a piece",
            _ => "a sliver",
        }
        .into(),
        By::Share if m.full_mg > 0 => share(mg as f64 / m.full_mg as f64).into(),
        _ => {
            if m.full_mg > 0 && !m.pack.is_empty() && mg as f64 >= m.full_mg as f64 * 0.97 {
                return "full".into();
            }
            if m.full_mg > 0 && !m.pack.is_empty() {
                return format!("{} left", grams(g));
            }
            grams(g)
        }
    }
}

/// The whole pack, as one would describe it: "a 400 g tin", "a 1 l carton", "a box of 12".
pub fn pack_words(m: &Measure) -> Option<String> {
    if m.pack.is_empty() || m.full_mg <= 0 {
        return None;
    }
    let g = m.full_mg as f64 / 1000.0;
    let size = match m.by {
        By::Count if m.piece_mg > 0 => {
            let n = (m.full_mg as f64 / m.piece_mg as f64).round();
            return Some(format!("a {} of {n}", m.pack));
        }
        _ if m.by == By::Volume || m.g_per_ml > 0.0 => {
            let ml = g / m.g_per_ml.max(0.05) as f64;
            if ml >= 1000.0 {
                format!("{} l", (ml / 100.0).round() / 10.0)
            } else {
                format!("{:.0} ml", (ml / 10.0).round() * 10.0)
            }
        }
        _ if g >= 1000.0 => format!("{} kg", (g / 100.0).round() / 10.0),
        _ => format!("{:.0} g", g),
    };
    Some(format!("a {size} {}", m.pack))
}

pub fn measure(sim: &Sim, e: Ent) -> Option<Measure> {
    e.view(&sim.world).try_cloned::<&Measure>()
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
