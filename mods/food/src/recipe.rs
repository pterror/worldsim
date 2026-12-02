//! Recipes and improvisation methods, as data.
//!
//! A recipe is a set of steps forming a dependency graph. Each step uses a technique and tools, takes
//! ingredients (a specific kind, any food of a class, tap water, or the product of an earlier step), may
//! heat what it makes to a core temperature, and may be followed by a hands-off wait (simmering,
//! rising, marinating, chilling). A step's product is a real food object, so intermediate products
//! spoil, can be eaten, and can be left in the fridge. Prerequisites can also span recipes: fried rice
//! asks for cooked rice that has staled for a day, which the steamed rice recipe makes.
//!
//! A method is the shape of a dish people improvise without a recipe: which roles (protein, vegetable,
//! starch, fat, seasoning) go into it in what proportions, and how it is cooked.

use crate::kind::{Flavor, Food, Nutrition};
use crate::state::Profile;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use worldsim_base::life::Name;
use worldsim_engine::store::set_owned;
use worldsim_engine::{Ent, Sim};

fn one() -> f32 {
    1.0
}

/// What a step takes. Exactly one of `kind`, `class`, `step` and `water` is set.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Input {
    pub kind: Ent,
    pub class: String,
    pub step: String,
    pub water: bool,
    /// Grams for the recipe's stated servings. Ignored for `step`, whose whole product is used.
    pub g: f32,
    pub optional: bool,
    /// Staling the ingredient should have reached, 0..1 (day-old rice is about 0.5).
    pub stale_min: f32,
    pub stale_max: f32,
    /// How much it matters to the result relative to other inputs of the step.
    pub weight: f32,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            kind: Ent::NONE,
            class: String::new(),
            step: String::new(),
            water: false,
            g: 0.0,
            optional: false,
            stale_min: 0.0,
            stale_max: 1.0,
            weight: 1.0,
        }
    }
}

/// Heating to a core temperature, held for some minutes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Heat {
    pub c: f32,
    pub min: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RecipeStep {
    pub id: String,
    #[serde(default)]
    pub after: Vec<String>,
    pub technique: Ent,
    #[serde(default)]
    pub inputs: Vec<Input>,
    /// Capabilities needed ("hob", "oven", "wok", "knife").
    #[serde(default)]
    pub tools: Vec<String>,
    /// Hands-on minutes for the stated servings.
    #[serde(default)]
    pub minutes: f32,
    /// Hands-off minutes after the hands-on part.
    #[serde(default)]
    pub wait: f32,
    /// The wait happens in the fridge.
    #[serde(default)]
    pub chill: bool,
    #[serde(default)]
    pub heat: Option<Heat>,
    /// Output mass per input mass.
    #[serde(default = "one", rename = "yield")]
    pub yield_: f32,
    /// The food kind the step makes, if it is one in its own right (cooked rice, stock, dough).
    #[serde(default)]
    pub output: Ent,
}

/// On recipe defs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Recipe {
    pub cuisine: String,
    /// breakfast, main, side, soup, salad, snack, dessert, bread, sauce, component, drink.
    pub course: String,
    pub serves: f32,
    /// The kind made. If unset, a dish kind is made for the recipe from `form`.
    pub product: Ent,
    /// Template for the generated dish kind (how it keeps, how dense it is).
    pub form: Ent,
    pub steps: Vec<RecipeStep>,
    pub serve_hot: bool,
}

/// A role in an improvised dish.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Role {
    pub role: String,
    /// Food categories that fill it.
    pub categories: Vec<String>,
    /// Food classes that fill it.
    pub classes: Vec<String>,
    /// Share of the dish's mass it should have.
    pub min: f32,
    pub max: f32,
    pub required: bool,
}

/// On improvisation method defs: stir-fry, soup, salad, omelette, sandwich, stew, bake.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Method {
    pub technique: Ent,
    /// Hands-on minutes for about two servings.
    pub minutes: f32,
    pub heat: Option<Heat>,
    pub tools: Vec<String>,
    pub roles: Vec<Role>,
    #[serde(rename = "yield")]
    pub yield_: f32,
    pub form: Ent,
    pub serve_hot: bool,
    /// Water added per gram of solids (soups, stews, boiled grains).
    pub water: f32,
    /// Whether what is made this way becomes a recipe of the cook's own (not for reheating).
    pub invent: bool,
}

impl Default for Method {
    fn default() -> Self {
        Method {
            technique: Ent::NONE,
            minutes: 15.0,
            heat: None,
            tools: Vec::new(),
            roles: Vec::new(),
            yield_: 1.0,
            form: Ent::NONE,
            serve_hot: true,
            water: 0.0,
            invent: true,
        }
    }
}

/// Accumulates what goes into a food to work out the profile of what comes out.
#[derive(Default, Clone, Debug)]
pub struct Mixer {
    nutrients: Nutrition,
    flavor: [f32; 7],
    satiety_kcal: f32,
    pub mass_g: f32,
    traits: Vec<String>,
    cuisines: BTreeMap<String, f32>,
}

impl Mixer {
    /// Adds `g` grams of something with `p` profile, flavoring with `potency`.
    pub fn add(&mut self, p: &Profile, g: f32, potency: f32) {
        let kcal = p.nutrition.kcal * g / 100.0;
        self.nutrients = self.nutrients.plus(&p.nutrition.scaled(g / 100.0));
        for (acc, f) in self.flavor.iter_mut().zip(p.flavor.arr()) {
            *acc += f * g * potency;
        }
        self.satiety_kcal += p.satiety * kcal;
        self.mass_g += g;
        for t in &p.traits {
            if !self.traits.contains(t) {
                self.traits.push(t.clone());
            }
        }
        for c in &p.cuisines {
            *self.cuisines.entry(c.clone()).or_default() += g * potency.max(1.0);
        }
    }

    pub fn add_water(&mut self, g: f32) {
        self.mass_g += g;
    }

    /// The profile of `out_g` grams made from everything added.
    pub fn finish(&self, out_g: f32, cuisine: Option<&str>) -> Profile {
        let out = out_g.max(1e-3);
        let nutrition = self.nutrients.scaled(100.0 / out);
        let mut fl = [0.0f32; 7];
        for (o, f) in fl.iter_mut().zip(self.flavor) {
            *o = (f / out).clamp(0.0, 1.0);
        }
        let mut cuisines: Vec<(String, f32)> = self.cuisines.clone().into_iter().collect();
        cuisines.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut cuisines: Vec<String> = cuisines.into_iter().take(2).map(|(c, _)| c).collect();
        if let Some(c) = cuisine
            && !c.is_empty()
        {
            cuisines.retain(|x| x != c);
            cuisines.insert(0, c.to_string());
        }
        Profile {
            nutrition,
            flavor: Flavor::from_arr(fl),
            traits: self.traits.clone(),
            cuisines,
            satiety: if self.nutrients.kcal > 0.0 {
                self.satiety_kcal / self.nutrients.kcal
            } else {
                1.0
            },
        }
    }
}

pub fn kind_profile(f: &Food) -> Profile {
    Profile {
        nutrition: f.nutrition,
        flavor: f.flavor,
        traits: f.traits.clone(),
        cuisines: f.cuisines.clone(),
        satiety: f.satiety,
    }
}

/// All recipes and methods, indexed when a world is built and added to as people write recipes. A
/// singleton (`food:Cookbook`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct Cookbook {
    pub recipes: Vec<Ent>,
    pub methods: Vec<Ent>,
    /// Recipes by the kind they make.
    pub making: HashMap<Ent, Vec<Ent>>,
    pub cuisines: Vec<String>,
    /// Difficulty of each recipe, 0..1: the hardest technique, raised for long recipes.
    pub difficulty: HashMap<Ent, f32>,
    pub ready: bool,
}

impl Cookbook {
    pub fn difficulty(&self, r: Ent) -> f32 {
        self.difficulty.get(&r).copied().unwrap_or(0.5)
    }
}

pub fn recipe(sim: &Sim, r: Ent) -> Option<Recipe> {
    if !sim.is_alive(r) {
        return None;
    }
    r.view(&sim.world).try_cloned::<&Recipe>()
}

pub fn method(sim: &Sim, m: Ent) -> Option<Method> {
    if !sim.is_alive(m) {
        return None;
    }
    m.view(&sim.world).try_cloned::<&Method>()
}

/// Steps in an order that respects dependencies; inputs from a step count as depending on it.
pub fn dependencies(step: &RecipeStep) -> Vec<String> {
    let mut d = step.after.clone();
    for i in &step.inputs {
        if !i.step.is_empty() && !d.contains(&i.step) {
            d.push(i.step.clone());
        }
    }
    d
}

/// Steps whose product no later step takes: together they are the dish.
pub fn terminal_steps(r: &Recipe) -> Vec<String> {
    r.steps
        .iter()
        .filter(|s| {
            !r.steps
                .iter()
                .any(|o| dependencies(o).iter().any(|d| d == &s.id))
        })
        .map(|s| s.id.clone())
        .collect()
}

/// Checks a recipe's structure: unique step ids, known dependencies, no cycles, one input kind each.
pub fn check(r: &Recipe) -> Result<(), String> {
    if r.steps.is_empty() {
        return Err("no steps".into());
    }
    if r.serves <= 0.0 {
        return Err("serves must be positive".into());
    }
    for (i, s) in r.steps.iter().enumerate() {
        if r.steps[..i].iter().any(|o| o.id == s.id) {
            return Err(format!("step {:?} twice", s.id));
        }
        for d in dependencies(s) {
            if !r.steps[..i].iter().any(|o| o.id == d) {
                return Err(format!(
                    "step {:?} depends on {d:?}, which is not an earlier step",
                    s.id
                ));
            }
        }
        for inp in &s.inputs {
            let set = [
                !inp.kind.is_none(),
                !inp.class.is_empty(),
                !inp.step.is_empty(),
                inp.water,
            ]
            .iter()
            .filter(|x| **x)
            .count();
            if set != 1 {
                return Err(format!(
                    "an input of step {:?} must name exactly one of kind, class, step, water",
                    s.id
                ));
            }
            if inp.step.is_empty() && inp.g <= 0.0 {
                return Err(format!("an input of step {:?} has no grams", s.id));
            }
        }
        if s.technique.is_none() {
            return Err(format!("step {:?} has no technique", s.id));
        }
    }
    let used: Vec<&String> = r
        .steps
        .iter()
        .flat_map(|s| s.inputs.iter().map(|i| &i.step))
        .filter(|s| !s.is_empty())
        .collect();
    for (i, a) in used.iter().enumerate() {
        if used[..i].contains(a) {
            return Err(format!("the product of step {a:?} is used twice"));
        }
    }
    Ok(())
}

/// A food kind standing for a class in nominal calculations: the first kind with that class.
fn class_kind(sim: &Sim, class: &str, cache: &mut HashMap<String, Option<Food>>) -> Option<Food> {
    if let Some(f) = cache.get(class) {
        return f.clone();
    }
    let mut found: Option<(String, Food)> = None;
    for (name, e) in sim.defs.iter() {
        if let Some(f) = e.view(&sim.world).try_cloned::<&Food>()
            && f.classes.iter().any(|c| c == class)
            && found.as_ref().is_none_or(|(n, _)| name < n.as_str())
        {
            found = Some((name.to_string(), f));
        }
    }
    let f = found.map(|(_, f)| f);
    cache.insert(class.to_string(), f.clone());
    f
}

/// The nominal profile and mass of a recipe's product, made as written from typical ingredients.
pub fn nominal(sim: &Sim, r: &Recipe, cache: &mut HashMap<String, Option<Food>>) -> (Profile, f32) {
    let mut parts: HashMap<String, Mixer> = HashMap::new();
    let mut outs: HashMap<String, f32> = HashMap::new();
    for s in &r.steps {
        let mut m = Mixer::default();
        for i in &s.inputs {
            if i.water {
                m.add_water(i.g);
            } else if !i.step.is_empty() {
                if let (Some(p), Some(g)) = (parts.get(&i.step), outs.get(&i.step)) {
                    let prof = p.finish(*g, None);
                    m.add(&prof, *g, 1.0);
                }
            } else {
                let food = if !i.kind.is_none() {
                    i.kind.view(&sim.world).try_cloned::<&Food>()
                } else {
                    class_kind(sim, &i.class, cache)
                };
                if let Some(f) = food {
                    m.add(&kind_profile(&f), i.g, f.potency);
                }
            }
        }
        outs.insert(s.id.clone(), m.mass_g * s.yield_);
        parts.insert(s.id.clone(), m);
    }
    let mut total = Mixer::default();
    let mut mass = 0.0;
    for t in terminal_steps(r) {
        if let (Some(p), Some(g)) = (parts.get(&t), outs.get(&t)) {
            total.add(&p.finish(*g, None), *g, 1.0);
            mass += g;
        }
    }
    (total.finish(mass, Some(&r.cuisine)), mass)
}

/// Indexes recipes and methods, checks them, and makes a dish kind for every recipe that names no
/// product, with the nominal profile of the recipe as written.
pub fn index(sim: &mut Sim) -> anyhow::Result<()> {
    let mut recipes = Vec::new();
    sim.world
        .query::<&Recipe>()
        .build()
        .each_entity(|e, r| recipes.push((Ent::from(e), r.clone())));
    let mut methods = Vec::new();
    sim.world
        .query::<&Method>()
        .build()
        .each_entity(|e, _| methods.push(Ent::from(e)));
    let mut book = Cookbook::default();
    let mut cache = HashMap::new();
    recipes.sort_by_key(|(e, _)| sim.defs.name_of(*e).map(str::to_string));
    let default_form = sim.def("food:form/dish").unwrap_or(Ent::NONE);
    for (e, mut r) in recipes {
        let name = sim
            .defs
            .name_of(e)
            .map(str::to_string)
            .unwrap_or_else(|| format!("#{}", e.0));
        check(&r).map_err(|err| anyhow::anyhow!("recipe {name}: {err}"))?;
        let (nominal, _) = nominal(sim, &r, &mut cache);
        if r.product.is_none() {
            let form = if r.form.is_none() {
                default_form
            } else {
                r.form
            };
            let kind: Ent = sim.world.prefab().into();
            if !form.is_none() {
                kind.view(&sim.world).is_a(Entity::new(form.0));
            }
            let mut food = form
                .view(&sim.world)
                .try_cloned::<&Food>()
                .unwrap_or_default();
            food.nutrition = nominal.nutrition;
            food.flavor = nominal.flavor;
            food.potency = 1.0;
            food.traits = nominal.traits.clone();
            food.cuisines = nominal.cuisines.clone();
            food.satiety = nominal.satiety;
            food.serve_hot = r.serve_hot;
            food.category = "dish".into();
            let v = kind.view(&sim.world);
            set_owned(v, food);
            let label = e
                .view(&sim.world)
                .try_cloned::<&Name>()
                .map(|n| n.text)
                .unwrap_or_else(|| name.clone());
            set_owned(
                v,
                Name {
                    text: label,
                    plural: false,
                },
            );
            let dish_id = match name.split_once("recipe/") {
                Some((ns, rest)) => format!("{ns}dish/{rest}"),
                None => format!("{name}/dish"),
            };
            sim.name_def(&dish_id, kind)?;
            r.product = kind;
            set_owned(e.view(&sim.world), r.clone());
        }
        let hardest = r
            .steps
            .iter()
            .filter_map(|s| {
                s.technique
                    .view(&sim.world)
                    .try_cloned::<&crate::kind::Technique>()
                    .map(|t| t.difficulty)
            })
            .fold(0.0f32, f32::max);
        let difficulty = (hardest + 0.03 * r.steps.len().saturating_sub(2) as f32).min(1.0);
        book.difficulty.insert(e, difficulty);
        book.making.entry(r.product).or_default().push(e);
        if !r.cuisine.is_empty() && !book.cuisines.contains(&r.cuisine) {
            book.cuisines.push(r.cuisine.clone());
        }
        book.recipes.push(e);
    }
    methods.sort_by_key(|e| sim.defs.name_of(*e).map(str::to_string));
    book.methods = methods;
    book.cuisines.sort();
    book.ready = true;
    *sim.single_mut::<Cookbook>() = book;
    Ok(())
}
