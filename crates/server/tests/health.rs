//! Medicine in the town as a whole: prescriptions open the dispensary, and people on regular medicine
//! refill it before they run out.

use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_body::pharma;
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_server::load_world;
use worldsim_society::business;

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

/// Every item of a drug kind.
fn items_of(sim: &Sim, kind: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(sim.id("body:Drug"))
        .build()
        .each_entity(|e, _| {
            let e = Ent::from(e);
            if e != kind && business::kind_of(sim, e) == Some(kind) {
                out.push(e);
            }
        });
    out
}

#[test]
fn a_prescription_lets_people_buy_and_they_refill_before_running_out() {
    let mut sim = world();
    let on_regimen: Vec<(Ent, Ent)> = people(&sim)
        .into_iter()
        .filter_map(|p| {
            let m = pharma::medication(&sim, p)?;
            let r = m.regimens.iter().find(|r| r.until.is_none())?;
            Some((p, r.drug))
        })
        .collect();
    let (who, kind) = *on_regimen.first().expect("someone in town takes a regular medicine");
    let other = people(&sim).into_iter().find(|p| !on_regimen.iter().any(|(q, _)| q == p)).unwrap();
    assert!(business::prescribed(&sim, who, kind));
    assert!(!business::prescribed(&sim, other, kind));

    // Their supply is lost; within a few days they have bought more.
    for i in items_of(&sim, kind) {
        if worldsim_base::space::is_within(&sim, i, who) {
            sim.delete(i);
        }
    }
    assert!(!pharma::running_low(&sim, who).is_empty());
    let until = sim.now() + Duration::hours(24 * 3);
    sim.advance(Until::Time(until));
    assert!(
        pharma::running_low(&sim, who).iter().all(|(k, _)| *k != kind),
        "{:?}",
        pharma::medication(&sim, who)
    );
}
