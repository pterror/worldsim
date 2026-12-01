use flecs_ecs::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{Base, decide, life, matter, space};
use worldsim_body::BodyMod;
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_food::cook::{Batch, Cooked};
use worldsim_food::eat::{Ate, Ingested};
use worldsim_food::larder::{self, Larder, Wasted};
use worldsim_food::person::{Cook, Intake, Palate};
use worldsim_food::recipe::Cookbook;
use worldsim_food::state::{self, FoodState};
use worldsim_food::{FoodMod, stock};
use worldsim_needs::NeedsMod;
use worldsim_society::SocietyMod;
use worldsim_society::business::Purchased;

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = vec![
        ModSource::read(&root.join("../base")).unwrap(),
        ModSource::read(&root.join("../needs")).unwrap(),
        ModSource::read(&root.join("../society")).unwrap(),
        ModSource::read(&root.join("../body")).unwrap(),
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(
        &mut sim,
        mods,
        &[&Base, &NeedsMod, &SocietyMod, &BodyMod, &FoodMod],
    )
    .unwrap();
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(id)
        .or_else(|| sim.def(&format!("t:{id}")))
        .unwrap_or_else(|| panic!("no def {id}"))
}

fn hold_everyone(sim: &mut Sim) {
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| people.push(Ent::from(p)));
    for p in people {
        agency::interrupt(sim, p);
        decide::set_external(sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
}

fn spawn(sim: &mut Sim, kind: &str, into: Ent, grams: f32) -> Ent {
    let k = e(sim, kind);
    let item = matter::spawn_item(sim, k, into);
    state::set_mass(sim, item, (grams * 1000.0) as i64);
    state::rebase(&sim.world, item, sim.now());
    item
}

fn run(sim: &mut Sim, d: Duration) {
    let t = sim.now() + d;
    sim.advance(Until::Time(t));
}

/// Runs an action for `who` to completion (or until `limit`), returning whether it completed.
fn act(sim: &mut Sim, who: Ent, req: ActionRequest, limit: Duration) -> bool {
    agency::act(sim, who, req).unwrap_or_else(|r| panic!("refused: {r}"));
    let end = sim.now() + limit;
    while agency::is_busy(sim, who) && sim.now() < end {
        sim.advance(Until::Halt { limit: end });
    }
    !agency::is_busy(sim, who)
}

fn things(sim: &Sim, place: Ent, kind: &str) -> Vec<Ent> {
    let k = sim.def(kind).unwrap();
    worldsim_food::kitchen::things_in(sim, place)
        .into_iter()
        .filter(|x| state::kind_of(&sim.world, *x) == Some(k))
        .collect()
}

#[test]
fn library_loads_with_dish_kinds_and_sane_nominal_profiles() {
    let sim = world();
    let book = sim.res::<Cookbook>();
    assert!(
        book.recipes.len() >= 90,
        "only {} recipes",
        book.recipes.len()
    );
    assert!(book.cuisines.len() >= 15, "cuisines {:?}", book.cuisines);
    assert!(book.methods.len() >= 8);
    let dish = sim
        .def("food:dish/egg_fried_rice")
        .expect("generated dish kind");
    let f = state::food_of(&sim.world, dish).unwrap();
    assert!(
        (120.0..260.0).contains(&f.nutrition.kcal),
        "fried rice {} kcal/100 g",
        f.nutrition.kcal
    );
    assert!(
        f.flavor.salty > 0.1 && f.flavor.salty < 0.9,
        "{:?}",
        f.flavor
    );
    let carbonara = sim.def("food:dish/carbonara").unwrap();
    let c = state::food_of(&sim.world, carbonara).unwrap();
    assert!(c.traits.iter().any(|t| t == "pork") && c.traits.iter().any(|t| t == "egg"));
}

fn hours_to_spoil(sim: &mut Sim, item: Ent) -> f64 {
    let start = sim.now();
    for h in 1..=24 * 30 {
        run(sim, Duration::hours(1));
        if state::looks_spoiled(sim, item) {
            return (sim.now() - start).as_hours_f64();
        }
        let _ = h;
    }
    f64::INFINITY
}

#[test]
fn spoilage_depends_on_storage() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let kitchen = e(&sim, "kitchen");
    let fridge = e(&sim, "fridge");
    let freezer = e(&sim, "freezer");
    let counter = spawn(&mut sim, "food:ingredient/chicken_thigh", kitchen, 500.0);
    let chilled = spawn(&mut sim, "food:ingredient/chicken_thigh", fridge, 500.0);
    let frozen = spawn(&mut sim, "food:ingredient/chicken_thigh", freezer, 500.0);
    let t_counter = hours_to_spoil(&mut sim, counter);
    assert!((4.0..30.0).contains(&t_counter), "counter {t_counter} h");
    let t_fridge = hours_to_spoil(&mut sim, chilled) + t_counter;
    assert!((40.0..200.0).contains(&t_fridge), "fridge {t_fridge} h");
    assert!(!state::looks_spoiled(&sim, frozen));
    let s = state::state(&sim, frozen).unwrap();
    assert!(s.temp_c < -10.0, "frozen at {}", s.temp_c);
}

#[test]
fn moving_food_rebases_its_state() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let kitchen = e(&sim, "kitchen");
    let fridge = e(&sim, "fridge");
    let milk = spawn(&mut sim, "food:ingredient/milk", fridge, 1000.0);
    run(&mut sim, Duration::hours(24));
    let in_fridge = state::state(&sim, milk).unwrap();
    assert!(in_fridge.temp_c < 6.0);
    space::put_in(&sim, milk, kitchen);
    run(&mut sim, Duration::hours(6));
    let out = state::state(&sim, milk).unwrap();
    assert!(out.temp_c > 15.0, "milk left out is at {}", out.temp_c);
    assert!(out.flora_log > in_fridge.flora_log + 0.5);
}

#[test]
fn cooked_rice_becomes_day_old_overnight_in_the_fridge_and_dangerous_on_the_counter() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let kitchen = e(&sim, "kitchen");
    let fridge = e(&sim, "fridge");
    let ana = e(&sim, "ana");
    let rice = e(&sim, "food:ingredient/rice");
    let bc = e(&sim, "food:microbe/bacillus_cereus");
    for into in [kitchen, kitchen] {
        let r = matter::spawn_item(&sim, rice, into);
        state::set_mass(&sim, r, 1_000_000);
        let mut s = state::state(&sim, r).unwrap();
        s.loads.retain(|l| l.microbe != bc);
        s.loads.push(state::Load {
            microbe: bc,
            log: 2.0,
            toxin_ug_g: 0.0,
        });
        r.view(&sim.world).set(s);
    }
    let steamed = e(&sim, "food:recipe/steamed_rice");
    let req = ActionRequest::new("food:cook")
        .about(steamed)
        .param("servings", 6.0);
    assert!(act(&mut sim, ana, req, Duration::hours(2)));
    let cooked = things(&sim, kitchen, "food:ingredient/rice_cooked");
    assert_eq!(cooked.len(), 1, "one pot of cooked rice");
    let pot = cooked[0];
    assert!(
        state::state(&sim, pot).unwrap().temp_c > 60.0,
        "fresh from the pot"
    );
    let total = matter::mass_mg(&sim, pot);
    // Half goes in the fridge, half stays out overnight.
    state::set_mass(&sim, pot, total / 2);
    let k = state::kind_of(&sim.world, pot).unwrap();
    let chilled = matter::spawn_item(&sim, k, fridge);
    state::set_mass(&sim, chilled, total - total / 2);
    chilled
        .view(&sim.world)
        .set(state::state(&sim, pot).unwrap());
    state::rebase(&sim.world, chilled, sim.now());
    run(&mut sim, Duration::hours(14));
    let cold = state::state(&sim, chilled).unwrap();
    let warm = state::state(&sim, pot).unwrap();
    assert!(cold.stale >= 0.5, "fridge rice stale {}", cold.stale);
    assert!(state::describe(&sim, chilled).contains("day-old"));
    let log = |s: &FoodState| {
        s.loads
            .iter()
            .find(|l| l.microbe == bc)
            .map(|l| l.log)
            .unwrap_or(f32::NEG_INFINITY)
    };
    assert!(
        log(&warm) > log(&cold) + 1.5 || log(&cold) == f32::NEG_INFINITY && log(&warm) > -1.0,
        "B. cereus counter {} vs fridge {}",
        log(&warm),
        log(&cold)
    );
}

fn stock_fried_rice(sim: &mut Sim, rice_stale: bool) {
    let kitchen = e(sim, "kitchen");
    let fridge = e(sim, "fridge");
    let pantry = e(sim, "pantry");
    let r = spawn(sim, "food:ingredient/rice_cooked", fridge, 600.0);
    if rice_stale {
        let mut s = state::state(sim, r).unwrap();
        s.stale = 0.6;
        r.view(&sim.world).set(s);
    }
    spawn(sim, "food:ingredient/egg", fridge, 330.0);
    spawn(sim, "food:ingredient/spring_onion", fridge, 100.0);
    spawn(sim, "food:ingredient/garlic", kitchen, 50.0);
    spawn(sim, "food:ingredient/oil", pantry, 500.0);
    spawn(sim, "food:ingredient/soy_sauce", pantry, 250.0);
    spawn(sim, "food:ingredient/salt", pantry, 250.0);
}

fn cook_fried_rice(sim: &mut Sim) -> (Ent, f32) {
    let ana = e(sim, "ana");
    let cooked: Rc<RefCell<Vec<Cooked>>> = Default::default();
    let c = cooked.clone();
    sim.subscribe::<Cooked>(move |_, s| c.borrow_mut().push(s.clone()));
    let recipe = e(sim, "food:recipe/egg_fried_rice");
    assert!(act(
        sim,
        ana,
        ActionRequest::new("food:cook").about(recipe),
        Duration::hours(1)
    ));
    let done = cooked.borrow();
    assert_eq!(done.len(), 1, "one dish");
    (done[0].dish, done[0].quality)
}

#[test]
fn fried_rice_is_better_with_day_old_rice() {
    let mut fresh_q = Vec::new();
    let mut old_q = Vec::new();
    for _ in 0..1 {
        let mut sim = world();
        hold_everyone(&mut sim);
        let ana = e(&sim, "ana");
        let mut cook = sim.world.entity_from_id(ana.0).cloned::<&Cook>();
        cook.skill = 0.8;
        ana.view(&sim.world).set(cook.clone());
        stock_fried_rice(&mut sim, true);
        let (dish, q) = cook_fried_rice(&mut sim);
        old_q.push(q);
        let m = state::made(&sim, dish).unwrap();
        assert_eq!(m.cook, ana);
        assert!(
            state::mass_g(&sim.world, dish) > 500.0,
            "{} g",
            state::mass_g(&sim.world, dish)
        );
        assert!(sim.def("food:dish/egg_fried_rice") == state::kind_of(&sim.world, dish));
        assert!(m.profile.traits.iter().any(|t| t == "egg"));
        // No batch or parts left behind.
        let mut batches = 0;
        sim.world.each_entity::<&Batch>(|_, _| batches += 1);
        assert_eq!(batches, 0);

        let mut sim = world();
        hold_everyone(&mut sim);
        ana.view(&sim.world).set(cook);
        stock_fried_rice(&mut sim, false);
        let (_, q) = cook_fried_rice(&mut sim);
        fresh_q.push(q);
    }
    assert!(
        old_q[0] > fresh_q[0] + 0.1,
        "day-old {old_q:?} vs fresh {fresh_q:?}"
    );
}

#[test]
fn missing_ingredients_are_refused_and_substitutes_used() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let recipe = e(&sim, "food:recipe/egg_fried_rice");
    let refused = agency::check(&sim, ana, &ActionRequest::new("food:cook").about(recipe));
    assert_eq!(refused.unwrap_err().code, "food:missing_ingredient");
    stock_fried_rice(&mut sim, true);
    // Spring onion swapped for an ordinary onion, its listed substitute.
    let fridge = e(&sim, "fridge");
    for x in things(&sim, fridge, "food:ingredient/spring_onion") {
        sim.delete(x);
    }
    let kitchen = e(&sim, "kitchen");
    spawn(&mut sim, "food:ingredient/onion", kitchen, 300.0);
    assert!(agency::check(&sim, ana, &ActionRequest::new("food:cook").about(recipe)).is_ok());
    let (dish, _) = cook_fried_rice(&mut sim);
    assert!(sim.is_alive(dish));
    let onions: f32 = things(&sim, kitchen, "food:ingredient/onion")
        .iter()
        .map(|o| state::mass_g(&sim.world, *o))
        .sum();
    assert!(onions < 300.0, "the onion was used");
}

#[test]
fn long_waits_end_the_action_and_the_batch_carries_on_later() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let pantry = e(&sim, "pantry");
    spawn(&mut sim, "food:ingredient/flour", pantry, 1000.0);
    spawn(&mut sim, "food:ingredient/yeast", pantry, 50.0);
    spawn(&mut sim, "food:ingredient/salt", pantry, 250.0);
    let recipe = e(&sim, "food:recipe/white_bread");
    assert!(act(
        &mut sim,
        ana,
        ActionRequest::new("food:cook").about(recipe),
        Duration::hours(1)
    ));
    let mut batches = Vec::new();
    sim.world
        .each_entity::<&Batch>(|b, _| batches.push(Ent::from(b)));
    assert_eq!(batches.len(), 1, "dough rising");
    let b = batches[0];
    let resume = ActionRequest::new("food:cook").target(b);
    assert_eq!(
        agency::check(&sim, ana, &resume).unwrap_err().code,
        "food:waiting"
    );
    run(&mut sim, Duration::mins(95));
    assert!(act(&mut sim, ana, resume, Duration::hours(2)));
    let kitchen = e(&sim, "kitchen");
    let loaves = things(&sim, kitchen, "food:dish/white_bread");
    assert_eq!(loaves.len(), 1);
    let g = state::mass_g(&sim.world, loaves[0]);
    assert!((700.0..900.0).contains(&g), "loaf {g} g");
}

#[test]
fn improvising_makes_a_dish_and_a_recipe_the_cook_knows() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let kitchen = e(&sim, "kitchen");
    let chicken = spawn(&mut sim, "food:ingredient/chicken_thigh", kitchen, 300.0);
    let pepper = spawn(&mut sim, "food:ingredient/bell_pepper", kitchen, 300.0);
    let oil = spawn(&mut sim, "food:ingredient/oil", kitchen, 500.0);
    let soy = spawn(&mut sim, "food:ingredient/soy_sauce", kitchen, 250.0);
    let method = e(&sim, "food:method/stir_fry");
    let req = ActionRequest::new("food:improvise")
        .about(method)
        .target(chicken)
        .target(pepper)
        .target(oil)
        .target(soy)
        .param("grams", vec![250.0, 250.0, 25.0, 15.0]);
    let cooked: Rc<RefCell<Vec<Cooked>>> = Default::default();
    let c = cooked.clone();
    sim.subscribe::<Cooked>(move |_, s| c.borrow_mut().push(s.clone()));
    assert!(act(&mut sim, ana, req, Duration::hours(1)));
    let done = cooked.borrow().clone();
    assert_eq!(done.len(), 1);
    assert!(done[0].quality > 0.2, "quality {}", done[0].quality);
    let known = sim.world.entity_from_id(ana.0).cloned::<&Cook>().known;
    assert!(
        known.contains(&done[0].recipe),
        "the improvisation is a recipe now"
    );
    // A silly combination comes out worse than a sensible one.
    let more_oil = spawn(&mut sim, "food:ingredient/oil", kitchen, 500.0);
    let salt = spawn(&mut sim, "food:ingredient/salt", kitchen, 250.0);
    let req = ActionRequest::new("food:improvise")
        .about(method)
        .target(more_oil)
        .target(salt)
        .param("grams", vec![300.0, 100.0]);
    assert!(act(&mut sim, ana, req, Duration::hours(1)));
    let worse = cooked.borrow().last().unwrap().quality;
    assert!(worse < done[0].quality, "{worse} vs {}", done[0].quality);
}

#[test]
fn eating_feeds_hunger_and_reports_what_came_in() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let kitchen = e(&sim, "kitchen");
    let before = worldsim_needs::needs(&sim, ana)
        .unwrap()
        .hunger
        .at(sim.now());
    let ingested: Rc<RefCell<Vec<Ingested>>> = Default::default();
    let i = ingested.clone();
    sim.subscribe::<Ingested>(move |_, s| i.borrow_mut().push(s.clone()));
    let ate: Rc<RefCell<Vec<Ate>>> = Default::default();
    let a = ate.clone();
    sim.subscribe::<Ate>(move |_, s| a.borrow_mut().push(s.clone()));
    // Chicken left out a day, eaten raw: the worst idea.
    let chicken = spawn(&mut sim, "food:ingredient/chicken_thigh", kitchen, 300.0);
    let sal = e(&sim, "food:microbe/salmonella");
    let mut s = state::state(&sim, chicken).unwrap();
    s.loads.push(state::Load {
        microbe: sal,
        log: 3.0,
        toxin_ug_g: 0.0,
    });
    chicken.view(&sim.world).set(s);
    let banana = spawn(&mut sim, "food:ingredient/banana", kitchen, 120.0);
    assert!(act(
        &mut sim,
        ana,
        ActionRequest::new("food:eat").target(banana),
        Duration::hours(1)
    ));
    assert!(!sim.is_alive(banana));
    let after = worldsim_needs::needs(&sim, ana)
        .unwrap()
        .hunger
        .at(sim.now());
    assert!(after < before, "hunger {before} -> {after}");
    let intake = sim.world.entity_from_id(ana.0).cloned::<&Intake>();
    assert!(intake.kcal > 1000.0);
    assert!(act(
        &mut sim,
        ana,
        ActionRequest::new("food:eat")
            .target(chicken)
            .param("grams", 100.0),
        Duration::hours(1)
    ));
    let got = ingested.borrow();
    let dose = got
        .iter()
        .flat_map(|g| g.doses.iter())
        .filter(|d| d.microbe == sal)
        .max_by(|a, b| a.cfu.total_cmp(&b.cfu))
        .expect("salmonella reported");
    assert!(dose.cfu > 1e4, "{} cfu", dose.cfu);
    assert!((state::mass_g(&sim.world, chicken) - 200.0).abs() < 1.0);
    assert_eq!(ate.borrow().len(), 2);
}

#[test]
fn proper_cooking_kills_pathogens() {
    let sim = world();
    let chicken = e(&sim, "food:ingredient/chicken_thigh");
    let food = state::food_of(&sim.world, chicken).unwrap();
    let sal = e(&sim, "food:microbe/salmonella");
    let bc = e(&sim, "food:microbe/bacillus_cereus");
    let mut s = FoodState {
        loads: vec![
            state::Load {
                microbe: sal,
                log: 5.0,
                toxin_ug_g: 0.0,
            },
            state::Load {
                microbe: bc,
                log: 5.0,
                toxin_ug_g: 2.0,
            },
        ],
        flora_log: 5.0,
        ..Default::default()
    };
    let mut under = s.clone();
    state::heat(&sim.world, &food, &mut s, 75.0, 2.0);
    state::heat(&sim.world, &food, &mut under, 52.0, 2.0);
    let log = |s: &FoodState, m: Ent| s.loads.iter().find(|l| l.microbe == m).map(|l| l.log);
    assert!(
        log(&s, sal).is_none(),
        "salmonella survives 75 °C: {:?}",
        log(&s, sal)
    );
    assert!(log(&under, sal).unwrap() > 4.0, "52 °C barely touches it");
    let spores = log(&s, bc).unwrap();
    assert!((3.0..4.0).contains(&spores), "spores survive: {spores}");
    assert!(
        s.loads.iter().find(|l| l.microbe == bc).unwrap().toxin_ug_g > 1.9,
        "cereulide survives cooking"
    );
}

#[test]
fn shops_sell_food_that_arrives_some_days_old() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let shop = e(&sim, "shop");
    let shelf = e(&sim, "shelf");
    let grocer = e(&sim, "grocer");
    let eggs = e(&sim, "food:ingredient/egg");
    let on_shelf: Vec<Ent> = space::contents(&sim, shelf)
        .into_iter()
        .filter(|x| state::kind_of(&sim.world, *x) == Some(eggs))
        .collect();
    assert!(!on_shelf.is_empty(), "the grocer has eggs");
    let s = state::state(&sim, on_shelf[0]).unwrap();
    let age_h = (sim.now() - s.made).as_hours_f64();
    assert!((12.0..80.0).contains(&age_h), "eggs packed {age_h} h ago");
    assert!(
        stock::kcal(&sim, on_shelf[0]).unwrap() > 800.0,
        "a dozen eggs"
    );

    // Shop food is not anyone's to eat or cook with until bought.
    space::put_in(&sim, ana, shop);
    assert!(!worldsim_food::kitchen::food_at_hand(&sim, ana).contains(&on_shelf[0]));
    let bought: Rc<RefCell<Vec<Purchased>>> = Default::default();
    let b = bought.clone();
    sim.subscribe::<Purchased>(move |_, s| b.borrow_mut().push(s.clone()));
    let req = ActionRequest::new("society:buy")
        .target(on_shelf[0])
        .param("for", "household");
    match agency::check(&sim, ana, &req) {
        Ok(_) => {
            assert!(act(&mut sim, ana, req, Duration::hours(1)));
            assert_eq!(bought.borrow().len(), 1);
            assert_eq!(bought.borrow()[0].shop, grocer);
            assert!(worldsim_food::kitchen::food_at_hand(&sim, ana).contains(&on_shelf[0]));
        }
        // Nobody serving: the economy says no, and food has nothing to add.
        Err(r) => assert_eq!(r.code, "society:unstaffed"),
    }
}

#[test]
fn larders_conserve_food_and_throw_out_what_went_off() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let kitchen = e(&sim, "kitchen");
    let fridge = e(&sim, "fridge");
    let pantry = e(&sim, "pantry");
    let shop = e(&sim, "shop");
    spawn(&mut sim, "food:ingredient/chicken_thigh", fridge, 500.0);
    spawn(&mut sim, "food:ingredient/chicken_thigh", pantry, 500.0);
    spawn(&mut sim, "food:ingredient/rice", pantry, 1000.0);
    // Already off when the kitchen is left: still conserved by the transition, thrown out afterwards.
    let off = spawn(&mut sim, "food:ingredient/milk", kitchen, 1000.0);
    let mut s = state::state(&sim, off).unwrap();
    s.flora_log = 8.5;
    off.view(&sim.world).set(s);
    assert!(state::looks_spoiled(&sim, off));
    // Everyone leaves: the kitchen's food becomes a larder.
    for p in ["ana", "ben"] {
        let who = e(&sim, p);
        space::put_in(&sim, who, shop);
    }
    larder::update_scope(&mut sim, kitchen);
    let l = sim.world.entity_from_id(kitchen.0).try_cloned::<&Larder>();
    assert!(l.is_some(), "kitchen coarse");
    assert!(things(&sim, kitchen, "food:ingredient/chicken_thigh").is_empty());
    let chicken = e(&sim, "food:ingredient/chicken_thigh");
    let rice = e(&sim, "food:ingredient/rice");
    let before = larder::coarse_stock(&sim, kitchen);
    assert_eq!(before.get(&chicken), Some(&1_000_000));

    // Refining at once and coarsening again conserves every kind exactly.
    sim.refine(larder::TRANSITION, kitchen).unwrap();
    let fine: i64 = things(&sim, kitchen, "food:ingredient/chicken_thigh")
        .iter()
        .map(|x| matter::mass_mg(&sim, *x))
        .sum();
    assert_eq!(fine, 1_000_000);
    sim.coarsen(larder::TRANSITION, kitchen).unwrap();
    assert_eq!(larder::coarse_stock(&sim, kitchen), before);

    // A day and a half later the chicken left in the cupboard has gone off and been thrown out.
    let wasted: Rc<RefCell<Vec<Wasted>>> = Default::default();
    let w = wasted.clone();
    sim.subscribe::<Wasted>(move |_, s| w.borrow_mut().push(s.clone()));
    run(&mut sim, Duration::hours(36));
    let after = larder::coarse_stock(&sim, kitchen);
    assert_eq!(after.get(&chicken), Some(&500_000), "{after:?}");
    assert_eq!(after.get(&rice), Some(&1_000_000));
    let milk = e(&sim, "food:ingredient/milk");
    assert_eq!(after.get(&milk), None, "the spoilt milk went");
    sim.refine(larder::TRANSITION, kitchen).unwrap();
    assert_eq!(wasted.borrow()[0].mg.get(&chicken.0), Some(&500_000));
    let left = things(&sim, kitchen, "food:ingredient/chicken_thigh");
    assert_eq!(left.len(), 1);
    assert_eq!(space::container(&sim, left[0]), Some(fridge));
    assert!(!state::looks_spoiled(&sim, left[0]));

    // A populated place's food stays objects: its people eat from it through the economy.
    let estate = e(&sim, "estate");
    assert!(
        sim.world
            .entity_from_id(estate.0)
            .try_cloned::<&Larder>()
            .is_none()
    );
}

#[test]
fn a_household_feeds_itself_for_days() {
    let mut sim = world();
    let kitchen = e(&sim, "kitchen");
    let pantry = e(&sim, "pantry");
    let fridge = e(&sim, "fridge");
    for (k, into, g) in [
        ("food:ingredient/rice", pantry, 2000.0),
        ("food:ingredient/spaghetti", pantry, 1000.0),
        ("food:ingredient/oil", pantry, 1000.0),
        ("food:ingredient/salt", pantry, 750.0),
        ("food:ingredient/soy_sauce", pantry, 500.0),
        ("food:ingredient/canned_tomatoes", pantry, 1600.0),
        ("food:ingredient/egg", fridge, 660.0),
        ("food:ingredient/chicken_thigh", fridge, 1000.0),
        ("food:ingredient/spring_onion", fridge, 200.0),
        ("food:ingredient/onion", kitchen, 1000.0),
        ("food:ingredient/garlic", kitchen, 100.0),
        ("food:ingredient/bread", kitchen, 800.0),
        ("food:ingredient/milk", fridge, 2000.0),
        ("food:ingredient/banana", kitchen, 720.0),
    ] {
        spawn(&mut sim, k, into, g);
    }
    let ate: Rc<RefCell<Vec<Ate>>> = Default::default();
    let a = ate.clone();
    sim.subscribe::<Ate>(move |_, s| a.borrow_mut().push(s.clone()));
    let cooked: Rc<RefCell<u32>> = Default::default();
    let c = cooked.clone();
    sim.subscribe::<Cooked>(move |_, _| *c.borrow_mut() += 1);
    run(&mut sim, Duration::days(3));
    let ana = e(&sim, "ana");
    let ben = e(&sim, "ben");
    let meals_by = |p: Ent| ate.borrow().iter().filter(|a| a.who == p).count();
    assert!(meals_by(ana) >= 3, "Ana ate {} times", meals_by(ana));
    assert!(meals_by(ben) >= 3, "Ben ate {} times", meals_by(ben));
    assert!(*cooked.borrow() >= 1, "nobody cooked");
    for p in [ana, ben] {
        let h = worldsim_needs::needs(&sim, p).unwrap().hunger.at(sim.now());
        assert!(h < 0.95, "{} starving at {h}", life::display_name(&sim, p));
        assert!(sim.world.entity_from_id(p.0).has(Palate::id()));
    }
    let v = sim.res::<worldsim_base::invariant::Violations>().count();
    assert_eq!(v, 0);
}

/// Puts `item` past the point of spoiling, as if it had been left out for days.
fn spoil(sim: &mut Sim, item: Ent) {
    let food = state::food_of(&sim.world, item).unwrap();
    let mut s = state::state(sim, item).unwrap();
    s.flora_log = food.spoil_log + 1.0;
    item.view(&sim.world).set(s);
    assert!(state::looks_spoiled(sim, item));
}

#[test]
fn a_kitchen_with_food_gone_off_coarsens_and_refines_for_days() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let kitchen = e(&sim, "kitchen");
    let fridge = e(&sim, "fridge");
    let freezer = e(&sim, "freezer");
    let pantry = e(&sim, "pantry");
    let shop = e(&sim, "shop");
    let chicken = e(&sim, "food:ingredient/chicken_thigh");
    let milk = e(&sim, "food:ingredient/milk");
    let rice = e(&sim, "food:ingredient/rice");
    spawn(&mut sim, "food:ingredient/chicken_thigh", fridge, 500.0);
    // The same kind in the same store, bought the same day, but already off.
    let bad = spawn(&mut sim, "food:ingredient/chicken_thigh", fridge, 300.0);
    spoil(&mut sim, bad);
    // Off and frozen, where nothing grows any more; off in a warm cupboard.
    let frozen = spawn(&mut sim, "food:ingredient/milk", freezer, 1000.0);
    spoil(&mut sim, frozen);
    let warm = spawn(&mut sim, "food:ingredient/chicken_thigh", pantry, 200.0);
    spoil(&mut sim, warm);
    spawn(&mut sim, "food:ingredient/rice", pantry, 1000.0);
    for p in ["ana", "ben"] {
        let who = e(&sim, p);
        space::put_in(&sim, who, shop);
    }
    larder::update_scope(&mut sim, kitchen);
    assert!(
        sim.world.entity_from_id(kitchen.0).has(Larder::id()),
        "kitchen coarse"
    );
    let now = larder::coarse_stock(&sim, kitchen);
    assert_eq!(now.get(&chicken), Some(&1_000_000), "conserved, off or not");
    assert_eq!(now.get(&milk), Some(&1_000_000));

    run(&mut sim, Duration::hours(1));
    let later = larder::coarse_stock(&sim, kitchen);
    assert_eq!(
        later.get(&chicken),
        Some(&500_000),
        "only the good chicken is kept: {later:?}"
    );
    assert_eq!(later.get(&milk), None);
    assert_eq!(later.get(&rice), Some(&1_000_000));

    // Refining and coarsening twice a day as people come and go, while the chicken goes off too.
    for _ in 0..8 {
        sim.refine(larder::TRANSITION, kitchen).unwrap();
        run(&mut sim, Duration::hours(6));
        sim.coarsen(larder::TRANSITION, kitchen).unwrap();
        run(&mut sim, Duration::hours(6));
    }
    let end = larder::coarse_stock(&sim, kitchen);
    assert_eq!(
        end.get(&chicken),
        None,
        "chicken a week old in the fridge went: {end:?}"
    );
    assert_eq!(end.get(&rice), Some(&1_000_000));
}

#[test]
fn a_coarse_population_eats_from_its_home_and_throws_out_what_went_off() {
    use worldsim_society::business::WrittenOff;
    let mut sim = world();
    let estate = e(&sim, "estate");
    let fridge = e(&sim, "estate_fridge");
    assert_eq!(
        worldsim_society::coarse::population_home(&sim, estate),
        Some(estate)
    );
    let milk = e(&sim, "food:ingredient/milk");
    let off = space::contents(&sim, fridge)
        .into_iter()
        .find(|x| state::kind_of(&sim.world, *x) == Some(milk))
        .unwrap();
    spoil(&mut sim, off);
    let food_before = worldsim_society::coarse::home_food(&sim, estate).len();
    assert!(
        food_before >= 10,
        "food in the fridge and pantry counts as home food"
    );
    let thrown: Rc<RefCell<Vec<WrittenOff>>> = Default::default();
    let t = thrown.clone();
    sim.subscribe::<WrittenOff>(move |_, w| t.borrow_mut().push(w.clone()));
    run(&mut sim, Duration::days(1));
    assert!(!sim.is_alive(off), "the sour milk was thrown out");
    assert!(
        thrown
            .borrow()
            .iter()
            .any(|w| w.owner == estate && w.kind == milk && w.count >= 1)
    );
    assert!(
        worldsim_society::coarse::home_food(&sim, estate).len() < food_before - 1,
        "and some of the rest was eaten"
    );
    assert!(
        sim.world
            .entity_from_id(estate.0)
            .try_cloned::<&Larder>()
            .is_none(),
        "their kitchen stays objects"
    );
}

#[test]
fn shops_write_off_what_went_off_and_restock() {
    use worldsim_society::business::{self, WrittenOff};
    let mut sim = world();
    let grocer = e(&sim, "grocer");
    let eggs = e(&sim, "food:ingredient/egg");
    let on_shelf = |sim: &Sim| -> Vec<Ent> {
        business::stock(sim, grocer)
            .into_iter()
            .flat_map(|(_, v)| v)
            .filter(|x| state::kind_of(&sim.world, *x) == Some(eggs))
            .collect()
    };
    let before = on_shelf(&sim);
    let off = before[0];
    spoil(&mut sim, off);
    assert!(
        !stock::units_on_shelf(&sim, grocer, eggs, 10_000.0).contains(&off),
        "nobody picks the bad box"
    );
    let thrown: Rc<RefCell<Vec<WrittenOff>>> = Default::default();
    let t = thrown.clone();
    sim.subscribe::<WrittenOff>(move |_, w| t.borrow_mut().push(w.clone()));
    // Up to just after the nightly restock at 00:05: what is on the shelf then has just been checked. Eggs
    // kept warm can still go off later in the day, before the next night.
    run(&mut sim, Duration::hours(16) + Duration::mins(10));
    assert!(!sim.is_alive(off));
    assert!(
        thrown
            .borrow()
            .iter()
            .any(|w| w.owner == grocer && w.kind == eggs)
    );
    assert!(
        on_shelf(&sim)
            .iter()
            .all(|x| !state::looks_spoiled(&sim, *x))
    );
}

#[test]
fn whole_produce_keeps_for_weeks_and_bread_for_days() {
    let sim = world();
    let days = |id: &str| {
        let f = state::food_of(&sim.world, e(&sim, id)).unwrap();
        larder::shelf_life_h(&sim, &f, 20.0) / 24.0
    };
    for (id, lo, hi) in [
        ("food:ingredient/onion", 20.0, 60.0),
        ("food:ingredient/potato", 14.0, 45.0),
        ("food:ingredient/garlic", 30.0, 120.0),
        ("food:ingredient/apple", 7.0, 30.0),
        ("food:ingredient/bread", 2.0, 7.0),
    ] {
        let d = days(id);
        assert!(
            (lo..hi).contains(&d),
            "{id} keeps {d:.1} days at room temperature"
        );
    }
}

#[test]
fn careless_knife_work_cuts_the_cook() {
    use worldsim_body::injury::{Injured, Mechanism};
    use worldsim_food::kind::Technique;
    let mut sim = world();
    hold_everyone(&mut sim);
    let chop = e(&sim, "food:technique/chop");
    let mut t = sim.world.entity_from_id(chop.0).cloned::<&Technique>();
    assert!(
        t.hazards
            .iter()
            .any(|h| h.kind == "cut" && (0.02..0.5).contains(&h.per_hour)),
        "chopping cuts a novice a few times in a hundred hours"
    );
    // Make the knife certain to slip, to see where it lands.
    for h in t.hazards.iter_mut() {
        h.per_hour = 1.0e6;
    }
    sim.world.entity_from_id(chop.0).set(t);
    let hurt: Rc<RefCell<Vec<Injured>>> = Default::default();
    let h = hurt.clone();
    sim.subscribe::<Injured>(move |_, i| h.borrow_mut().push(i.clone()));
    stock_fried_rice(&mut sim, true);
    cook_fried_rice(&mut sim);
    let ana = e(&sim, "ana");
    let cuts: Vec<_> = hurt
        .borrow()
        .iter()
        .filter(|i| i.who == ana && i.mechanism == Mechanism::Cut)
        .cloned()
        .collect();
    assert!(!cuts.is_empty(), "the cook was cut");
    assert!(cuts.iter().all(|c| c.part == "left_hand"));
}

#[test]
fn a_cook_cooks_a_dish_and_how_much_follows_from_who_eats() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ana = e(&sim, "ana");
    let ben = e(&sim, "ben");
    let omelette = e(&sim, "food:recipe/omelette");
    // Nobody named: the cook and whoever of the household would eat now.
    let req = agency::completed(&sim, ana, ActionRequest::new("food:cook").about(omelette));
    assert_eq!(req.refs[0], omelette);
    assert!(req.refs.contains(&ana), "the cook eats too");
    let eaters = req.refs.len() - 1;
    assert_eq!(req.params["servings"].as_f64(), Some(eaters as f64));
    // Cooking for oneself alone.
    let mine = agency::completed(
        &sim,
        ana,
        ActionRequest::new("food:cook").about(omelette).about(ana),
    );
    assert_eq!(mine.refs, vec![omelette, ana]);
    assert_eq!(mine.params["servings"].as_f64(), Some(1.0));
    let said = worldsim_base::present::phrase(&sim, ana, &mine)
        .unwrap()
        .plain();
    assert_eq!(said, "cook French omelette for you");
    // For someone else and oneself: two servings, nobody stated a number.
    let both = agency::completed(
        &sim,
        ana,
        ActionRequest::new("food:cook")
            .about(omelette)
            .about(ben)
            .about(ana),
    );
    assert_eq!(both.params["servings"].as_f64(), Some(2.0));
    // A loaf is made as the recipe makes it, whoever is about.
    let bread = e(&sim, "food:recipe/white_bread");
    let loaf = agency::completed(&sim, ana, ActionRequest::new("food:cook").about(bread));
    assert_eq!(loaf.refs, vec![bread]);
    assert!(loaf.params.get("servings").is_none());
}
