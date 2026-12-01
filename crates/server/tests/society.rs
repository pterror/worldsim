//! The town as a whole keeps to its households: people live at home, work, shop and pay their way.

use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_base::{life, space};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_server::load_world;
use worldsim_society::{household, money};

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods");
    load_world(&[root]).unwrap().0
}

fn people(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(sim.id("base:Person"))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

#[test]
fn townsfolk_live_at_home_and_money_is_conserved() {
    let mut sim = world();
    let total = money::total(&sim);
    let elm = sim.def("town:place/elm_estates").unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(20)));
    assert_eq!(money::total(&sim), total);
    // Tuesday 03:00: everyone who has a home is in it, and nobody has moved into the estate's kitchens.
    for p in people(&sim) {
        if sim.world.entity_from_id(p.0).has(sim.id("base:Member")) {
            continue;
        }
        let name = life::display_name(&sim, p);
        let here = space::place_of(&sim, p);
        assert_ne!(here, Some(elm), "{name} is at Elm Estates");
        if household::home_of(&sim, p).is_some() {
            assert!(household::at_home(&sim, p), "{name} is not at home but at {:?}", here.map(|h| life::display_name(&sim, h)));
        }
    }
}
