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
//!
//! `food:eat` is declared to the body as eating, so the body has the eater ingesting while it runs. Every
//! meal is told to the mind as an experience, with how much it was liked; liking takes in what the mind
//! has learned of the dish ([`worldsim_mind::learned_liking`]) beside food's own palate.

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
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::Offer;
use worldsim_base::life;
use worldsim_base::matter::Item;
use worldsim_base::perceive::Percept;
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::space::In;
use worldsim_body::disease;
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim};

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
        sim.component::<kind::Cookware>("food:Cookware")?;
        sim.component::<kind::Technique>("food:Technique")?;
        sim.component::<kind::Aged>("food:Aged")?;
        sim.component::<state::FoodState>("food:FoodState")?;
        sim.component::<state::Made>("food:Made")?;
        sim.component::<recipe::Recipe>("food:Recipe")?;
        sim.singleton("food:Cookbook", recipe::Cookbook::default())?;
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
        for (action, hands) in [
            ("food:eat", 1.0),
            ("food:serve", 2.0),
            ("food:discard", 1.0),
            ("food:cook", 2.0),
            ("food:improvise", 2.0),
            ("food:write_recipe", 1.0),
        ] {
            worldsim_base::carry::set_hands(sim, action, hands);
        }
        worldsim_body::ingest::declare_eating(sim, "food:eat");
        sim.subscribe::<eat::Ate>(eat::remember);

        sim.subscribe::<worldsim_base::Appeared>(|sim, a| person::setup(sim, a.who));
        // Opening or closing a fridge changes what its food is kept at from then on.
        sim.subscribe::<worldsim_base::closure::Toggled>(|sim, t| {
            let now = sim.now();
            for e in kitchen::things_in(sim, t.container) {
                if state::is_food(sim, e) {
                    state::rebase(&sim.world, e, now);
                }
            }
        });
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
        sim.component::<Presentation>("food:Presentation")?;
        worldsim_base::perceive::add_view(sim, view);
        worldsim_base::interact::add_offers(sim, offers);
        worldsim_base::present::add_phraser(sim, phrase);
        // The recipes a person knows by heart are theirs to name, wherever they are.
        worldsim_base::refer::add_source(sim, |sim, actor, out| {
            if let Some(c) = person::get::<person::Cook>(sim, actor) {
                out.extend(
                    c.known
                        .into_iter()
                        .map(|r| (r, "food:known_recipe".to_string())),
                );
            }
        });
        sim.on_new_world(new_world);
        Ok(())
    }
}

/// How each category of food is presented: an icon for kinds with none of their own, and a tag. On one
/// def in data (`food:presentation`).
#[derive(Component, serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Presentation {
    pub categories: Vec<CategoryLook>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct CategoryLook {
    pub category: String,
    pub icon: String,
    #[serde(default)]
    pub tag: Option<Ent>,
}

fn category_look(sim: &Sim, category: &str) -> Option<CategoryLook> {
    let mut found = None;
    sim.world.each_entity::<&Presentation>(|_, p| {
        if found.is_none() {
            found = p
                .categories
                .iter()
                .find(|c| c.category == category)
                .cloned();
        }
    });
    found
}

/// What anyone can see and smell of a food object, and how much of it there is.
fn view(sim: &Sim, _observer: Ent, seen: Ent, p: &mut Percept) {
    if !state::is_food(sim, seen) {
        return;
    }
    let (Some(food), Some(s)) = (state::food_of(&sim.world, seen), state::state(sim, seen)) else {
        return;
    };
    if let Some(c) = category_look(sim, &food.category) {
        if p.icon.is_empty() {
            p.icon = c.icon;
        }
        if let Some(t) = c.tag.and_then(|t| worldsim_base::present::tag(sim, t)) {
            p.tag(t);
        }
    }
    let spoil = state::spoilage(&sim.world, &food, &s);
    if spoil >= 1.0 {
        p.glance(
            "food:condition",
            "",
            Span::new().text("spoiled: it smells off").tone(Tone::Bad),
        );
    } else if spoil >= 0.75 {
        p.glance(
            "food:condition",
            "",
            Span::new().text("past its best").tone(Tone::Warn),
        );
    }
    let temp = match s.temp_c {
        t if t <= -2.0 => Some("frozen"),
        t if t < 10.0 => Some("cold"),
        t if t < 30.0 => None,
        t if t < 50.0 => Some("warm"),
        _ => Some("hot"),
    };
    if let Some(t) = temp {
        p.glance("food:temperature", "", t);
    }
    if food.staling > 0.0 && s.stale >= 0.3 {
        p.detail(
            "food:texture",
            "texture",
            if s.stale >= 0.5 {
                "dry and firm, a day old or more"
            } else {
                "drying out"
            },
        );
    }
}

/// What a click on food does: eat it.
fn offers(sim: &Sim, _actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    if state::is_food(sim, thing) {
        out.push(Offer::new(
            ActionRequest::new("food:eat").target(thing),
            worldsim_base::interact::PRIMARY,
        ));
    }
}

/// Sets up the food of a world built from data, and the people who eat it.
fn new_world(sim: &mut Sim) -> anyhow::Result<()> {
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

/// `e` as `actor` would name it, or "yourself" when it is them.
fn named(sim: &Sim, actor: Ent, e: Ent, own: &str) -> Rich {
    if e == actor {
        Rich::text(own)
    } else {
        worldsim_base::perceive::reference(sim, actor, e)
    }
}

/// How food's requests read as the person would put them: "cook chilli con carne for you, Leo and Sofia",
/// "eat the apple", "carry on with the jeera rice".
fn phrase(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<Rich> {
    let refer = |e: Ent| named(sim, actor, e, "yourself");
    let people = |es: &[Ent]| Rich::list(es.iter().map(|e| named(sim, actor, *e, "you")));
    match req.action.as_str() {
        "food:cook" => {
            let first = req.targets.first().or(req.refs.first()).copied()?;
            if let Some(b) = cook::batch(sim, first) {
                return Some(Rich::seq([
                    Rich::text("carry on with the "),
                    Rich::ent(first, life::display_name(sim, b.recipe)),
                ]));
            }
            let mut out = vec![
                Rich::text("cook "),
                Rich::ent(first, life::display_name(sim, first)),
            ];
            let eaters: Vec<Ent> = req
                .refs
                .iter()
                .skip(1)
                .copied()
                .filter(|e| life::is_person(sim, *e))
                .collect();
            match eaters.as_slice() {
                [] => {}
                [one] if *one == actor => out.push(Rich::text(" for you")),
                es => {
                    out.push(Rich::text(" for "));
                    out.push(people(es));
                }
            }
            Some(Rich::seq(out))
        }
        "food:eat" => Some(Rich::seq([
            Rich::text("eat "),
            refer(*req.targets.first()?),
        ])),
        "food:discard" => Some(Rich::seq([
            Rich::text("throw away "),
            refer(*req.targets.first()?),
        ])),
        "food:serve" => {
            let (dish, to) = req.targets.split_first()?;
            Some(Rich::seq([
                Rich::text("serve "),
                refer(*dish),
                Rich::text(" to "),
                people(to),
            ]))
        }
        "food:improvise" => {
            let how = *req.refs.first()?;
            Some(Rich::seq([
                Rich::text("make "),
                Rich::text(life::display_name(sim, how)),
                Rich::text(" with "),
                Rich::list(req.targets.iter().map(|e| refer(*e))),
            ]))
        }
        _ => None,
    }
}
