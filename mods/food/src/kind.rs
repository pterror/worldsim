//! What a food is, independent of any particular portion of it: data on food kinds, microbes, tools,
//! techniques and storage. All of it is setting content, written in data.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::Ent;

/// Nutrients per 100 g as eaten.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Nutrition {
    pub kcal: f32,
    pub protein: f32,
    pub fat: f32,
    pub carb: f32,
    pub fiber: f32,
    pub sugar: f32,
    pub sodium_mg: f32,
}

impl Nutrition {
    pub fn scaled(&self, f: f32) -> Nutrition {
        Nutrition {
            kcal: self.kcal * f,
            protein: self.protein * f,
            fat: self.fat * f,
            carb: self.carb * f,
            fiber: self.fiber * f,
            sugar: self.sugar * f,
            sodium_mg: self.sodium_mg * f,
        }
    }
    pub fn plus(&self, o: &Nutrition) -> Nutrition {
        Nutrition {
            kcal: self.kcal + o.kcal,
            protein: self.protein + o.protein,
            fat: self.fat + o.fat,
            carb: self.carb + o.carb,
            fiber: self.fiber + o.fiber,
            sugar: self.sugar + o.sugar,
            sodium_mg: self.sodium_mg + o.sodium_mg,
        }
    }
}

pub const FLAVORS: [&str; 7] = ["sweet", "salty", "sour", "bitter", "umami", "spicy", "rich"];

/// How strongly something tastes of each basic dimension, each 0 (not at all) to 1 (as strong as it
/// gets), as it is eaten on its own. `rich` is fattiness and body.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Flavor {
    pub sweet: f32,
    pub salty: f32,
    pub sour: f32,
    pub bitter: f32,
    pub umami: f32,
    pub spicy: f32,
    pub rich: f32,
}

impl Flavor {
    pub fn arr(&self) -> [f32; 7] {
        [
            self.sweet,
            self.salty,
            self.sour,
            self.bitter,
            self.umami,
            self.spicy,
            self.rich,
        ]
    }
    pub fn from_arr(a: [f32; 7]) -> Flavor {
        Flavor {
            sweet: a[0],
            salty: a[1],
            sour: a[2],
            bitter: a[3],
            umami: a[4],
            spicy: a[5],
            rich: a[6],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Contamination {
    pub microbe: Ent,
    /// log10 CFU/g when present.
    pub log: f32,
    /// Fraction of units bought that carry it.
    pub prevalence: f32,
}

/// Something that can stand in for a food in a recipe.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Substitute {
    pub kind: Ent,
    /// Grams of the substitute per gram of the original.
    #[serde(default = "one")]
    pub ratio: f32,
    /// How well it works, 0..1: the quality of whatever it goes into is scaled towards this.
    pub fit: f32,
}

fn one() -> f32 {
    1.0
}

/// On food kinds (inherited by every portion). Amounts are per 100 g unless named otherwise.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Food {
    /// grain, vegetable, fruit, meat, poultry, seafood, dairy, egg, legume, nut, oil, condiment, spice,
    /// herb, baked, sweet, beverage, dish.
    pub category: String,
    pub nutrition: Nutrition,
    pub flavor: Flavor,
    /// Flavor strength per gram relative to a staple (1): a gram of chilli flavors far more food than a
    /// gram of rice.
    pub potency: f32,
    /// g/ml.
    pub density: f32,
    /// Mass of one piece (an egg, an apple); 0 for food not counted in pieces.
    pub piece_g: f32,
    /// The usual unit bought (a 1 kg bag, a dozen eggs).
    pub unit_g: f32,
    pub cents_per_kg: i64,
    /// Water activity and pH, which limit what can grow in it.
    pub aw: f32,
    pub ph: f32,
    /// The spoilage flora (a microbe def); none for foods that do not spoil (salt, sugar).
    pub flora: Ent,
    /// Spoilage flora when fresh, log10 CFU/g.
    pub flora_log: f32,
    /// Flora at which it is spoiled: off smell, slime, visible mould.
    pub spoil_log: f32,
    /// Growth of its spoilage flora relative to cut or prepared food, 0..1: whole produce under its skin
    /// (potatoes, onions, apples) keeps far longer than its exposed flesh would.
    pub intact: f32,
    /// Pathogens it may carry when bought.
    pub contam: Vec<Contamination>,
    /// Staling (starch retrogradation, drying) per hour at its fastest, around fridge temperature.
    pub staling: f32,
    /// Whether it is safe and normal to eat as it is, without cooking.
    pub raw_ok: bool,
    /// Whether it is meant to be eaten hot.
    pub serve_hot: bool,
    /// Where people keep it: "chill", "freeze", "dry" or "any".
    pub keep: String,
    /// Classes a recipe can ask for instead of a specific kind ("oil", "onion", "rice_cooked").
    pub classes: Vec<String>,
    /// What it contains that people avoid for diet, belief or allergy: meat, pork, beef, poultry, fish,
    /// shellfish, dairy, egg, gluten, nuts, peanut, soy, sesame, alcohol, animal.
    pub traits: Vec<String>,
    pub cuisines: Vec<String>,
    pub subs: Vec<Substitute>,
    /// Satiety per kcal relative to an average food (protein, fiber and water fill more).
    pub satiety: f32,
    /// How normal it is to eat on its own as a meal or snack, 0 (an onion, flour) to 1 (an apple, a
    /// sandwich). Made dishes count as 1.
    pub snack: f32,
}

impl Default for Food {
    fn default() -> Self {
        Food {
            category: String::new(),
            nutrition: Nutrition::default(),
            flavor: Flavor::default(),
            potency: 1.0,
            intact: 1.0,
            density: 1.0,
            piece_g: 0.0,
            unit_g: 500.0,
            cents_per_kg: 500,
            aw: 0.99,
            ph: 6.5,
            flora: Ent::NONE,
            flora_log: 3.0,
            spoil_log: 7.0,
            contam: Vec::new(),
            staling: 0.0,
            raw_ok: true,
            serve_hot: false,
            keep: "any".into(),
            classes: Vec::new(),
            traits: Vec::new(),
            cuisines: Vec::new(),
            subs: Vec::new(),
            satiety: 1.0,
            snack: 0.0,
        }
    }
}

/// Thermal death above the growth range: the time to kill 90% (`d_min` minutes at `t_ref` °C), which
/// changes tenfold every `z` °C.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Death {
    pub t_ref: f32,
    pub d_min: f32,
    pub z: f32,
}

impl Default for Death {
    fn default() -> Self {
        Death {
            t_ref: 60.0,
            d_min: 2.0,
            z: 6.0,
        }
    }
}

/// A toxin made in the food while the microbe grows past `from_log`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Toxin {
    pub from_log: f32,
    /// µg per g of food per hour of growth above `from_log`.
    pub ug_g_h: f32,
    /// Survives cooking.
    pub heat_stable: bool,
    /// The body area's substance def for the toxin, which acts on whoever swallows it.
    #[serde(default)]
    pub substance: Ent,
}

/// A microbe def: a pathogen or a spoilage flora. Growth follows the cardinal temperature model with
/// gamma factors for water activity and pH.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Microbe {
    pub t_min: f32,
    pub t_opt: f32,
    pub t_max: f32,
    /// log10 CFU/g per hour at `t_opt` in ideal conditions.
    pub rate: f32,
    pub aw_min: f32,
    pub ph_min: f32,
    /// Population ceiling, log10 CFU/g.
    pub max_log: f32,
    pub death: Death,
    /// For spore formers: cooking cannot take the count more than this many logs down. 0 otherwise.
    pub spore_offset: f32,
    pub toxin: Option<Toxin>,
    /// Causes illness (as opposed to spoilage).
    pub pathogen: bool,
    /// The body area's pathogen def for the infection it causes, if the body models it.
    pub illness: Ent,
    /// Dose (CFU, or genome copies for a virus) that infects half of those exposed.
    pub id50: f64,
}

impl Default for Microbe {
    fn default() -> Self {
        Microbe {
            t_min: 5.0,
            t_opt: 35.0,
            t_max: 45.0,
            rate: 0.5,
            aw_min: 0.94,
            ph_min: 4.5,
            max_log: 9.0,
            death: Death::default(),
            spore_offset: 0.0,
            toxin: None,
            pathogen: false,
            illness: Ent::NONE,
            id50: 1e5,
        }
    }
}

/// Keeps what is inside at a temperature: a fridge, freezer, pantry, cool box, rice cooker on warm.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Storage {
    pub temp_c: f32,
    /// Thermal time constant for 300 g of food in it, in minutes.
    pub tau_min: f32,
    /// "chill", "freeze", "dry" or "warm": what people use it for.
    pub keeps: String,
}

impl Default for Storage {
    fn default() -> Self {
        Storage {
            temp_c: 4.0,
            tau_min: 50.0,
            keeps: "chill".into(),
        }
    }
}

/// Air temperature of a place, where it differs from the climate's indoor temperature.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Ambient {
    pub temp_c: f32,
}

/// World-wide temperatures. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Climate {
    pub indoor_c: f32,
    /// Thermal time constant for 300 g of food in still room air, in minutes.
    pub tau_min: f32,
}

impl Default for Climate {
    fn default() -> Self {
        Climate {
            indoor_c: 21.0,
            tau_min: 60.0,
        }
    }
}

/// A capability a tool provides, with how well it serves (a wok makes a good frying pan).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Provides {
    pub cap: String,
    #[serde(default = "one")]
    pub fit: f32,
}

/// On kitchen tools and appliances.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Tool {
    pub provides: Vec<Provides>,
    /// Heat output of its largest ring or element, watts, for what heats (a hob, a kettle). Zero where it
    /// does not apply.
    #[serde(default)]
    pub power_w: f32,
}

/// Heat output of an ordinary hob ring, watts: what recipe times assume.
pub const TYPICAL_RING_W: f32 = 2000.0;

/// On a material food is cooked against: how readily food catches on it, 0 (nothing sticks) to 1 (bare
/// steel), and how far that rises as it wears (a non-stick coating scratched through).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Cookware {
    pub stick: f32,
    #[serde(default)]
    pub worn_stick: Option<f32>,
}

/// A cooking technique def: chopping, stir-frying, baking. Skill is learned per technique.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Technique {
    /// How hard it is to do well, 0..1.
    pub difficulty: f32,
    /// How badly inattention or inexperience burns things, 0..1.
    pub burn_risk: f32,
    /// How far short of its target an unskilled cook falls on core temperature, °C.
    pub undercook_c: f32,
    /// Ways it hurts the cook.
    pub hazards: Vec<Hazard>,
}

/// A way a technique hurts the cook: a knife slipping, spitting oil, a hot oven shelf.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Hazard {
    /// `cut` or `burn`.
    pub kind: String,
    /// Injuries per hour of the work for a complete novice; an expert has about a sixth of that.
    pub per_hour: f32,
    /// Body part keys it may hit (the hand holding the food, the forearm over the pan).
    pub parts: Vec<String>,
}

impl Default for Technique {
    fn default() -> Self {
        Technique {
            difficulty: 0.3,
            burn_risk: 0.0,
            undercook_c: 0.0,
            hazards: Vec::new(),
        }
    }
}

/// Initial age of a food object written in data: when the world is ready it is set up as if made `hours`
/// ago at `temp_c` (leftover rice cooked last night), then the component is removed.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Aged {
    pub hours: f32,
    #[serde(default)]
    pub temp_c: Option<f32>,
}
