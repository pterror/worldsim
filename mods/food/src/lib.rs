//! Food: what people eat, keep, buy, cook and get ill from.
//!
//! - [`kind`]: food kinds, microbes, tools, techniques and storage, as data;
//! - [`state`]: the state of a portion of food over time (temperature, spoilage flora, pathogens and
//!   their toxins, staling), evaluated lazily and rebased whenever it moves;
//! - [`recipe`]: multi-step recipes and improvisation methods; [`cook`]: following, improvising and
//!   writing recipes, with skill;
//! - [`eat`]: portions, satiety and nutrition into the needs mod's hunger, taste, and what comes in with
//!   the food ([`eat::Ingested`], the body area's disease hook); serving and discarding;
//! - [`person`]: tastes, diets, cooking skill and known recipes, recent meals, home kitchens;
//! - [`stock`]: what a household keeps in and buys, from the society area's shops; deliveries' freshness;
//! - [`larder`]: household stocks at coarse resolution, with spoilage, and the transition to objects;
//! - [`forms`]: the shapes of food's requests, for clients;
//! - [`decide`]: what people propose to do about food.

pub mod cook;
pub mod decide;
pub mod eat;
pub mod forms;
pub mod kind;
pub mod kitchen;
pub mod larder;
pub mod person;
pub mod recipe;
pub mod state;
pub mod stock;

use flecs_ecs::prelude::*;
use worldsim_base::matter::Item;
use worldsim_base::space::In;
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim};
use worldsim_body::disease;

pub struct FoodMod;

fn inherit<T: ComponentId>(sim: &Sim) {
    sim.world
        .component::<T>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
}

impl Mod for FoodMod {
    fn id(&self) -> &str {
        "food"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<kind::Food>("food:Food")?;
        sim.component::<kind::Microbe>("food:Microbe")?;
        sim.component::<kind::Storage>("food:Storage")?;
        sim.component::<kind::Ambient>("food:Ambient")?;
        sim.component::<kind::Climate>("food:Climate")?;
        sim.component::<kind::Tool>("food:Tool")?;
        sim.component::<kind::Technique>("food:Technique")?;
        sim.component::<kind::Aged>("food:Aged")?;
        sim.component::<state::FoodState>("food:FoodState")?;
        sim.component::<state::Made>("food:Made")?;
        sim.component::<recipe::Recipe>("food:Recipe")?;
        sim.component::<recipe::Method>("food:Method")?;
        sim.component::<person::Palate>("food:Palate")?;
        sim.component::<person::Cook>("food:Cook")?;
        sim.component::<person::Intake>("food:Intake")?;
        sim.component::<person::Meals>("food:Meals")?;
        sim.component::<person::Regular>("food:Regular")?;
        sim.component::<person::Foodways>("food:Foodways")?;
        sim.tag::<person::Kitchen>("food:Kitchen")?;
        inherit::<kind::Food>(sim);
        inherit::<kind::Storage>(sim);
        inherit::<kind::Tool>(sim);
        sim.insert_res(person::LikingSources::default());

        // Food keeps its state true to where it is: whenever it, or anything holding it, is put somewhere,
        // it is evaluated up to now under its old surroundings and takes on the new ones.
        let clock = sim.clock();
        sim.world
            .observer::<flecs::OnAdd, ()>()
            .with((In::id(), flecs::Wildcard::ID))
            .each_iter(move |it, i, _| {
                let world = it.world();
                let e = Ent::from(it.entity(i).id());
                state::relocated(&world, e, clock.now());
            });

        forms::register(sim)?;
        cook::register(sim)?;
        eat::register(sim)?;
        stock::register(sim)?;
        larder::register(sim)?;
        decide::register(sim);

        sim.subscribe::<worldsim_base::Appeared>(|sim, a| person::setup(sim, a.who));
        // Falling ill with something caught from food teaches an aversion to what was eaten before.
        sim.subscribe::<disease::FellIll>(|sim, f| {
            let foodborne = disease::pathogen(sim, f.pathogen)
                .is_some_and(|p| p.route(disease::Via::FecalOral).is_some());
            if foodborne {
                let now = sim.now();
                person::attribute_illness(sim, f.who, now);
            }
        });
        sim.subscribe::<worldsim_base::Leaving>(|sim, l| {
            if sim.is_alive(l.who) {
                l.who.view(&sim.world).remove(cook::Cooking::id());
            }
        });
        worldsim_base::perceive::add_view(sim, view);
        sim.on_ready(ready);
        Ok(())
    }
}

/// What anyone can see and smell of a food object.
fn view(sim: &Sim, _observer: Ent, seen: Ent, out: &mut Vec<worldsim_base::perceive::Fact>) {
    if !state::is_food(sim, seen) {
        return;
    }
    let (Some(food), Some(s)) = (state::food_of(&sim.world, seen), state::state(sim, seen)) else {
        return;
    };
    let fact = |label: &str, value: String| worldsim_base::perceive::Fact {
        label: label.into(),
        value: value.into(),
        group: "food".into(),
    };
    let spoil = state::spoilage(&sim.world, &food, &s);
    let condition = match spoil {
        x if x >= 1.0 => "spoiled: it smells off",
        x if x >= 0.75 => "past its best",
        _ => "fresh",
    };
    out.push(fact("condition", condition.into()));
    let temp = match s.temp_c {
        t if t <= -2.0 => "frozen",
        t if t < 10.0 => "cold",
        t if t < 30.0 => "room temperature",
        t if t < 50.0 => "warm",
        _ => "hot",
    };
    out.push(fact("temperature", temp.into()));
    if food.staling > 0.0 && s.stale >= 0.3 {
        out.push(fact("texture", if s.stale >= 0.5 { "dry and firm, a day old or more" } else { "drying out" }.into()));
    }
    out.push(fact("amount", format!("about {:.0} g", state::mass_g(&sim.world, seen))));
}

fn ready(sim: &mut Sim) -> anyhow::Result<()> {
    recipe::index(sim)?;
    let now = sim.now();
    let mut items = Vec::new();
    sim.world
        .query::<()>()
        .with(Item::id())
        .build()
        .each_entity(|e, _| items.push(Ent::from(e)));
    for e in items {
        if e.view(&sim.world).has(kind::Food::id()) {
            state::ensure(&sim.world, e, now);
        }
    }
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(worldsim_base::life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        person::setup(sim, p);
    }
    larder::update_all(sim);
    Ok(())
}
