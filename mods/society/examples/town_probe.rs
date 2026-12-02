//! Runs a mods directory for some hours and tallies what people did. `town_probe DIR HOURS`.
use flecs_ecs::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency;
use worldsim_engine::modhost;
use worldsim_engine::{Duration, Sim, Until};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("mods dir"));
    let hours: u64 = args.next().and_then(|h| h.parse().ok()).unwrap_or(6);
    let verbose = args.next().is_some();
    let mut sim = Sim::new();
    let mods = modhost::discover(&[dir]).unwrap();
    modhost::load(
        &mut sim,
        mods,
        &[
            &worldsim_base::Base,
            &worldsim_mind::MindMod,
            &worldsim_body::BodyMod,
            &worldsim_needs::NeedsMod,
            &worldsim_society::SocietyMod,
        ],
    )
    .unwrap();
    if std::env::var_os("REFINE").is_some() {
        let elm = sim.def("town:place/elm_estates").unwrap();
        sim.refine(worldsim_base::population::TRANSITION, elm)
            .unwrap();
    }
    let total = worldsim_society::money::total(&sim);
    let tally: Rc<RefCell<BTreeMap<String, u64>>> = Default::default();
    let t = tally.clone();
    sim.subscribe::<agency::ActionStarted>(move |sim, s| {
        let key = format!(
            "{} {} {}",
            worldsim_base::life::display_name(sim, s.actor),
            s.request.kind(),
            s.request
                .params
                .get("purpose")
                .and_then(|p| p.as_str())
                .unwrap_or("")
        );
        *t.borrow_mut().entry(key).or_default() += 1
    });
    for h in 0..hours {
        let t0 = std::time::Instant::now();
        let out = sim.advance(Until::Time(sim.now() + Duration::hours(1)));
        if !verbose {
            tally.borrow_mut().clear();
            continue;
        }
        println!(
            "{} {} events in {:?} {:?}",
            worldsim_base::calendar::format(sim.now()),
            out.events,
            t0.elapsed(),
            std::mem::take(&mut *tally.borrow_mut())
                .into_iter()
                .filter(|(_, n)| *n > 3)
                .collect::<Vec<_>>()
        );
        let _ = h;
    }
    println!(
        "money conserved: {}",
        worldsim_society::money::total(&sim) == total
    );
    if let Some(elm) = sim.def("town:place/elm_estates") {
        println!("elm: {}", sim.entity_json(elm));
    }
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(sim.id("base:Person"))
        .build()
        .each_entity(|e, _| people.push(worldsim_engine::Ent::from(e)));
    for p in people {
        let place = worldsim_base::space::place_of(&sim, p)
            .map(|x| worldsim_base::life::display_name(&sim, x))
            .unwrap_or_default();
        let doing = agency::doing(&sim, p)
            .map(|d| d.request.kind().to_string())
            .unwrap_or_default();
        println!(
            "{:<18} {:>8} {:<40} {}",
            worldsim_base::life::display_name(&sim, p),
            worldsim_society::money::balance(&sim, p),
            place,
            doing
        );
    }
}
