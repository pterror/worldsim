//! Places nested in buildings, buildings at variable resolution, and containers that open and close.

use std::path::PathBuf;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::perceive::{self, Access};
use worldsim_base::{Base, closure, decide, interact, life, matter, rooms, space};
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = vec![
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/places_fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(&mut sim, mods, &[&Base]).unwrap();
    for p in ["ann", "bob"] {
        let who = e(&sim, p);
        agency::interrupt(&mut sim, who);
        decide::set_external(&mut sim, who, true);
    }
    sim.advance(Until::Time(sim.now()));
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("p:{id}"))
        .unwrap_or_else(|| panic!("no def p:{id}"))
}

fn act(sim: &mut Sim, who: Ent, req: ActionRequest) {
    agency::act(sim, who, req).unwrap();
    let until = sim.now() + Duration::mins(10);
    while agency::is_busy(sim, who) && sim.now() < until {
        sim.advance(Until::Time(sim.now() + Duration::secs(5)));
    }
}

fn room_named(sim: &Sim, building: Ent, name: &str) -> Ent {
    space::rooms(sim, building)
        .into_iter()
        .find(|r| life::display_name(sim, *r) == name)
        .unwrap_or_else(|| panic!("no room {name}"))
}

#[test]
fn things_put_in_a_building_go_to_the_rooms_they_belong_in() {
    let sim = world();
    assert_eq!(
        space::container(&sim, e(&sim, "fridge")),
        Some(e(&sim, "kitchen"))
    );
    assert_eq!(
        space::container(&sim, e(&sim, "bed")),
        Some(e(&sim, "bedroom"))
    );
    assert_eq!(space::unit_of(&sim, e(&sim, "bedroom")), e(&sim, "house"));
    assert_eq!(space::unit_of(&sim, e(&sim, "street")), e(&sim, "street"));
}

#[test]
fn going_to_a_building_arrives_in_its_first_room_on_the_way() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let house = e(&sim, "house");
    let legs = space::route(&sim, e(&sim, "street"), house).unwrap();
    assert_eq!(legs.last().map(|l| l.0), Some(e(&sim, "hall")));
    act(&mut sim, ann, ActionRequest::new("base:go").target(house));
    assert_eq!(space::place_of(&sim, ann), Some(e(&sim, "hall")));
    let again = agency::check(&sim, ann, &ActionRequest::new("base:go").target(house));
    assert_eq!(again.unwrap_err().code, "base:already_there");
    let d = space::distances(&sim, e(&sim, "street"), &[house, e(&sim, "bedroom")]);
    assert_eq!(d, vec![Some(10.0), Some(19.0)]);
}

#[test]
fn a_flat_is_one_place_until_refined_into_its_rooms_and_folds_back_keeping_what_is_in_it() {
    let mut sim = world();
    let flat = e(&sim, "flat");
    let street = e(&sim, "street");
    let fridge = e(&sim, "flat_fridge");
    let bed = e(&sim, "flat_bed");
    assert!(
        space::sub_places(&sim, flat).is_empty(),
        "nobody external is near"
    );
    assert_eq!(space::container(&sim, fridge), Some(flat));

    sim.refine(rooms::TRANSITION, flat).unwrap();
    let kitchen = room_named(&sim, flat, "kitchen");
    let bedroom = room_named(&sim, flat, "the back bedroom");
    let hall = room_named(&sim, flat, "hall");
    assert_eq!(space::container(&sim, fridge), Some(kitchen));
    assert_eq!(space::container(&sim, bed), Some(bedroom));
    assert!(space::exits(&sim, street).iter().any(|x| x.to == hall));
    assert!(space::exits(&sim, hall).iter().any(|x| x.to == street));
    assert!(space::exits(&sim, kitchen).iter().any(|x| x.to == hall));
    assert!(space::exits(&sim, flat).is_empty());
    assert_eq!(space::route(&sim, street, bedroom).unwrap().len(), 2);

    // The fridge is moved to the bedroom; folding and refining again keeps it there.
    space::put_in(&sim, fridge, bedroom);
    sim.coarsen(rooms::TRANSITION, flat).unwrap();
    assert!(space::sub_places(&sim, flat).is_empty());
    assert!(!sim.is_alive(kitchen));
    assert_eq!(space::container(&sim, fridge), Some(flat));
    assert!(space::exits(&sim, street).iter().any(|x| x.to == flat));
    assert!(space::exits(&sim, flat).iter().any(|x| x.to == street));
    sim.refine(rooms::TRANSITION, flat).unwrap();
    let bedroom = room_named(&sim, flat, "the back bedroom");
    assert_eq!(space::container(&sim, fridge), Some(bedroom));
}

#[test]
fn a_room_holding_state_of_its_own_is_not_folded() {
    let mut sim = world();
    let flat = e(&sim, "flat");
    sim.refine(rooms::TRANSITION, flat).unwrap();
    let kitchen = room_named(&sim, flat, "kitchen");
    kitchen.view(&sim.world).set(matter::Wear { level: 0.5 });
    assert!(sim.coarsen(rooms::TRANSITION, flat).is_err());
    assert!(sim.is_alive(kitchen));
}

#[test]
fn an_external_agent_nearby_refines_a_flat_and_leaving_folds_it() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let flat = e(&sim, "flat");
    rooms::update_resolution(&mut sim);
    assert!(
        !space::sub_places(&sim, flat).is_empty(),
        "the flat is next to the street"
    );
    let bedroom = e(&sim, "bedroom");
    act(&mut sim, ann, ActionRequest::new("base:go").target(bedroom));
    assert!(
        space::sub_places(&sim, flat).is_empty(),
        "two exits away now"
    );
}

#[test]
fn what_is_in_a_closed_box_is_known_only_by_having_looked() {
    let mut sim = world();
    let bob = e(&sim, "bob");
    let ann = e(&sim, "ann");
    let b = e(&sim, "box");
    let apples = e(&sim, "apples");
    let p = perceive::perceive(&sim, bob, b);
    assert_eq!(p.access, Access::Hidden);
    assert!(p.inside.is_empty());
    let offers = interact::offers(&sim, bob, b);
    let primary = offers.iter().find(|o| o.primary).unwrap();
    assert_eq!(primary.offer.request.action, "base:open");

    act(&mut sim, bob, ActionRequest::new("base:open").target(b));
    assert!(!closure::is_closed(&sim, b));
    let p = perceive::perceive(&sim, bob, b);
    assert_eq!(p.access, Access::Seen);
    assert_eq!(p.inside, vec![apples]);
    let primary = interact::offers(&sim, bob, b)
        .into_iter()
        .find(|o| o.primary)
        .unwrap();
    assert_eq!(primary.offer.request.action, "base:close");

    act(&mut sim, bob, ActionRequest::new("base:close").target(b));
    let p = perceive::perceive(&sim, bob, b);
    assert_eq!(p.access, Access::Known, "remembered");
    assert_eq!(p.inside, vec![apples]);

    // Ann comes in after it was closed: she has not seen inside.
    let kitchen = e(&sim, "kitchen");
    act(&mut sim, ann, ActionRequest::new("base:go").target(kitchen));
    assert_eq!(perceive::perceive(&sim, ann, b).access, Access::Hidden);
    // Taking something out reaches in: she sees what is there as she does.
    act(
        &mut sim,
        ann,
        ActionRequest::new("base:take").target(apples),
    );
    assert!(
        closure::is_closed(&sim, b),
        "closed again after reaching in"
    );
    assert_eq!(
        perceive::perceive(&sim, ann, apples)
            .facts
            .iter()
            .find(|f| f.key == "base:amount")
            .map(|f| f.value.plain()),
        Some("3 apples".into())
    );
}

#[test]
fn amounts_read_in_the_units_people_use() {
    use matter::{By, Measure, amount_words, pack_words};
    let tin = Measure {
        by: By::Share,
        pack: "tin".into(),
        full_mg: 400_000,
        ..Default::default()
    };
    assert_eq!(amount_words(&tin, 400_000), "full");
    assert_eq!(amount_words(&tin, 190_000), "about half left");
    assert_eq!(pack_words(&tin).as_deref(), Some("a 400 g tin"));
    let garlic = Measure {
        by: By::Count,
        piece: "clove".into(),
        pieces: "cloves".into(),
        piece_mg: 5_000,
        ..Default::default()
    };
    assert_eq!(amount_words(&garlic, 46_000), "9 cloves");
    let milk = Measure {
        by: By::Volume,
        pack: "carton".into(),
        full_mg: 1_030_000,
        g_per_ml: 1.03,
        ..Default::default()
    };
    assert_eq!(amount_words(&milk, 412_000), "about 400 ml left");
    let cabbage = Measure {
        by: By::Share,
        full_mg: 1_000_000,
        ..Default::default()
    };
    assert_eq!(amount_words(&cabbage, 450_000), "about half");
}
