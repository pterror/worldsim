use flecs_ecs::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionCompleted, ActionRequest};
use worldsim_base::population::{self, Member, Population};
use worldsim_base::{Base, decide, invariant, life, space};
use worldsim_body::disease::{self, Immunity, Infected, Infections};
use worldsim_body::injury::{self, Injury, Mechanism};
use worldsim_body::repro::{self, Birth, Conceived, Contraception, Method, Pregnancy};
use worldsim_body::{BodyMod, coarse, measure, sex};
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_needs::NeedsMod;

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = vec![
        ModSource::read(&root.join("../base")).unwrap(),
        ModSource::read(&root.join("../needs")).unwrap(),
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(&mut sim, mods, &[&Base, &NeedsMod, &BodyMod]).unwrap();
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}"))
        .unwrap_or_else(|| panic!("no def t:{id}"))
}

fn people(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| out.push(Ent::from(p)));
    out
}

/// Everyone from data under outside control, so nothing happens unless a test asks for it.
fn hold(sim: &mut Sim) {
    for p in people(sim) {
        if p.view(&sim.world).has(Member::id()) {
            continue;
        }
        agency::interrupt(sim, p);
        decide::set_external(sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
}

/// Removes what a world start may have given someone at random.
fn clean(sim: &mut Sim, who: Ent) {
    let v = who.view(&sim.world);
    v.set(Infections::default());
    v.set(Immunity::default());
    v.set(Contraception::default());
    v.set(worldsim_body::pharma::Medication {
        adherence: 1.0,
        ..Default::default()
    });
    if v.has(Pregnancy::id()) {
        v.remove(Pregnancy::id());
    }
}

fn advance(sim: &mut Sim, d: Duration) {
    let t = sim.now() + d;
    sim.advance(Until::Time(t));
}

fn record<S: Clone + 'static>(sim: &mut Sim) -> Rc<RefCell<Vec<S>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    sim.subscribe::<S>(move |_, s| l.borrow_mut().push(s.clone()));
    log
}

#[test]
fn people_get_bodies_and_only_adults_sexual_state() {
    let sim = world();
    let (ann, kid) = (e(&sim, "ann"), e(&sim, "kid"));
    let a = measure::measurements(&sim, ann).unwrap();
    let k = measure::measurements(&sim, kid).unwrap();
    assert!((1400..1950).contains(&a.height_mm), "{a:?}");
    assert!(
        k.height_mm < a.height_mm && k.mass_g < a.mass_g,
        "{k:?} vs {a:?}"
    );
    assert!(worldsim_body::condition(&sim, ann).is_some());
    assert!(sex::sexuality(&sim, ann).is_some());
    assert!(sex::sexuality(&sim, kid).is_none());
    assert!(repro::cycle(&sim, ann).is_some());
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn a_deep_cut_bleeds_is_tended_and_heals_into_a_scar() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    clean(&mut sim, bob);
    let id = injury::injure(
        &mut sim,
        bob,
        Injury {
            part_key: "left_thigh".into(),
            mechanism: Mechanism::Cut,
            length_mm: 60.0,
            depth_mm: 15.0,
            ..Default::default()
        },
    )
    .unwrap();
    advance(&mut sim, Duration::mins(15));
    let early = worldsim_body::condition(&sim, bob).unwrap();
    assert!(early.blood_loss > 0.01 && early.pain > 0.2, "{early:?}");
    assert!(early.mobility < 1.0);
    for how in ["pressure", "clean", "dress"] {
        let mut req = ActionRequest::new("body:tend")
            .target(bob)
            .param("how", how);
        if how != "pressure" {
            req = req.target(e(&sim, "kit"));
        }
        agency::act(&mut sim, ann, req).unwrap();
        advance(&mut sim, Duration::mins(12));
    }
    let after = worldsim_body::condition(&sim, bob).unwrap();
    assert!(after.blood_loss < 0.3, "{after:?}");
    assert!(after.conscious);
    let w = injury::wounds(&sim, bob).unwrap();
    let wound = w.list.iter().find(|x| x.id == id).unwrap();
    assert!(wound.dressed && wound.cleaned);
    advance(&mut sim, Duration::days(60));
    let w = injury::wounds(&sim, bob).unwrap();
    assert!(w.list.is_empty(), "{:?}", w.list);
    assert!(!injury::scars(&sim, bob).unwrap().list.is_empty());
    let healed = worldsim_body::condition(&sim, bob).unwrap();
    assert!(healed.blood_loss < 0.02 && healed.pain < 0.01, "{healed:?}");
}

#[test]
fn broken_legs_slow_walking_and_then_stop_it() {
    let mut sim = world();
    hold(&mut sim);
    let cal = e(&sim, "cal");
    let home = e(&sim, "home");
    clean(&mut sim, cal);
    let go = |sim: &mut Sim| {
        agency::act(
            sim,
            cal,
            ActionRequest::new("base:go").target(e(sim, "bath")),
        )?;
        Ok::<_, worldsim_base::Refusal>(agency::doing(sim, cal).unwrap().step_ends - sim.now())
    };
    let healthy = go(&mut sim).unwrap();
    advance(&mut sim, Duration::mins(1));
    agency::act(&mut sim, cal, ActionRequest::new("base:go").target(home)).unwrap();
    advance(&mut sim, Duration::mins(1));
    injury::injure(
        &mut sim,
        cal,
        Injury {
            part_key: "left_lower_leg".into(),
            mechanism: Mechanism::Fracture,
            ..Default::default()
        },
    );
    let hurt = go(&mut sim).unwrap();
    assert!(hurt.0 > healthy.0 * 2, "{hurt:?} vs {healthy:?}");
    advance(&mut sim, Duration::mins(1));
    injury::injure(
        &mut sim,
        cal,
        Injury {
            part_key: "right_lower_leg".into(),
            mechanism: Mechanism::Fracture,
            ..Default::default()
        },
    );
    agency::interrupt(&mut sim, cal);
    let refused = agency::act(&mut sim, cal, ActionRequest::new("base:go").target(home));
    assert_eq!(refused.unwrap_err().code, "body:cannot_walk");
}

#[test]
fn influenza_incubates_makes_ill_spreads_through_the_air_and_leaves_immunity() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob, cal) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "cal"));
    for p in [ann, bob, cal] {
        clean(&mut sim, p);
    }
    let infected = record::<Infected>(&mut sim);
    let flu = sim.def("body:pathogen/influenza").unwrap();
    assert!(disease::infect(&mut sim, ann, flu, disease::Via::Airborne));
    advance(&mut sim, Duration::hours(6));
    let c = worldsim_body::condition(&sim, ann).unwrap();
    assert!(c.temperature_c < 37.5, "still incubating: {c:?}");
    advance(&mut sim, Duration::days(3));
    let c = worldsim_body::condition(&sim, ann).unwrap();
    assert!(
        c.temperature_c > 37.8 && c.symptom("cough") > 0.2,
        "ill by now: {c:?}"
    );
    advance(&mut sim, Duration::days(14));
    assert!(
        disease::infections(&sim, ann).unwrap().list.is_empty(),
        "recovered"
    );
    assert!(disease::memory(&sim, ann, flu) > 0.5);
    let caught: Vec<Ent> = infected
        .borrow()
        .iter()
        .map(|i| i.who)
        .filter(|w| *w != ann)
        .collect();
    assert!(caught.contains(&bob) || caught.contains(&cal), "{caught:?}");
    assert!(
        infected
            .borrow()
            .iter()
            .filter(|i| i.who != ann)
            .all(|i| i.via == disease::Via::Airborne || i.via == disease::Via::Contact)
    );
}

#[test]
fn sex_needs_consent_condoms_are_used_and_minors_are_never_present() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    let condoms = e(&sim, "condoms");
    for p in [ann, bob] {
        clean(&mut sim, p);
    }
    let vaginal = || {
        ActionRequest::new("body:sex")
            .target(ann)
            .target(condoms)
            .param("act", "body:sex/vaginal")
            .param("role", "insertive")
    };
    let r = agency::act(&mut sim, bob, vaginal());
    assert_eq!(r.unwrap_err().code, "body:no_consent");
    // A child in the room stops anything sexual from starting at all.
    space::put_in(&sim, kid, e(&sim, "home"));
    let r = agency::act(
        &mut sim,
        ann,
        ActionRequest::new("body:engage")
            .target(bob)
            .param("acts", serde_json::json!(["body:sex/vaginal"])),
    );
    assert_eq!(r.unwrap_err().code, "base:minor");
    let r = agency::act(&mut sim, kid, ActionRequest::new("body:engage").target(bob));
    assert!(r.is_err());
    space::put_in(&sim, kid, e(&sim, "bath"));

    let had = record::<sex::Had>(&mut sim);
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("body:engage")
            .target(bob)
            .param("acts", serde_json::json!(["body:sex/vaginal"])),
    )
    .unwrap();
    agency::act(&mut sim, bob, vaginal()).unwrap();
    advance(&mut sim, Duration::mins(90));
    let had = had.borrow();
    assert_eq!(had.len(), 1, "{had:?}");
    assert!(had[0].condom && had[0].minutes > 1.0);
    let left = condoms
        .view(&sim.world)
        .try_cloned::<&injury::Uses>()
        .map(|u| u.left);
    assert_eq!(left, Some(11));
    if !had[0].condom_broke {
        assert!(repro::sperm(&sim, ann).is_none_or(|s| s.deposits.is_empty()));
    }
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn withdrawing_consent_ends_the_act() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let failed = record::<agency::ActionFailed>(&mut sim);
    agency::act(&mut sim, ann, ActionRequest::new("body:engage").target(bob)).unwrap();
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("body:sex")
            .target(ann)
            .param("act", "body:sex/kissing"),
    )
    .unwrap();
    advance(&mut sim, Duration::mins(3));
    agency::interrupt(&mut sim, ann);
    advance(&mut sim, Duration::mins(5));
    assert!(agency::doing(&sim, bob).is_none_or(|d| d.request.action != "body:sex"));
    assert!(
        failed
            .borrow()
            .iter()
            .any(|f| f.actor == bob && f.refusal.code == "body:no_consent")
    );
    assert!(sex::session(&sim, bob).is_none());
}

/// Women from the refined population, cleared of what they were given.
fn women(sim: &mut Sim) -> Vec<Ent> {
    let pop = e(sim, "pop");
    sim.refine(population::TRANSITION, pop).unwrap();
    // Held too: these tests are about bodies, not about what people choose to do.
    for p in people(sim) {
        if let Some(m) = p.view(&sim.world).try_cloned::<&Member>() {
            agency::interrupt(sim, p);
            decide::set_external(sim, p, true);
            p.view(&sim.world).set(m);
        }
    }
    let mut out: Vec<Ent> = people(sim)
        .into_iter()
        .filter(|p| {
            p.view(&sim.world)
                .try_cloned::<&Member>()
                .is_some_and(|m| m.population == pop)
                && worldsim_body::role(sim, *p) == Some(worldsim_body::Reproductive::Uterine)
                && life::is_adult(sim, *p)
        })
        .collect();
    out.sort();
    for w in &out {
        clean(sim, *w);
        repro::cycle(sim, *w).unwrap();
        measure::update(sim, *w);
    }
    out
}

#[test]
fn conception_happens_through_sperm_meeting_an_egg_and_contraception_stops_it() {
    let mut sim = world();
    hold(&mut sim);
    let bob = e(&sim, "bob");
    let ws = women(&mut sim);
    let (open, implant) = ws.split_at(ws.len() / 2);
    for w in implant {
        w.view(&sim.world).set(Contraception {
            method: Method::Implant,
        });
    }
    let conceived = record::<Conceived>(&mut sim);
    let mut done: Vec<(Ent, worldsim_engine::Time)> = Vec::new();
    for _ in 0..(45 * 4) {
        let now = sim.now();
        for &w in &ws {
            let Some(c) = repro::cycle(&sim, w) else {
                continue;
            };
            let soon = c.ovulation > now && c.ovulation - now <= Duration::hours(6);
            if soon && !done.iter().any(|(x, t)| *x == w && *t == c.ovulation) {
                done.push((w, c.ovulation));
                bob.view(&sim.world).set(repro::Seminal {
                    last_ejaculation: worldsim_engine::Time(now.0 - Duration::days(3).0 as i64),
                    capacity: 150.0,
                });
                repro::inseminate(&mut sim, w, bob);
            }
        }
        advance(&mut sim, Duration::hours(6));
    }
    let c = conceived.borrow();
    let in_open = c.iter().filter(|x| open.contains(&x.who)).count();
    let in_implant = c.iter().filter(|x| implant.contains(&x.who)).count();
    assert!(
        in_open >= 3,
        "{in_open} of {} timed inseminations",
        done.len()
    );
    assert_eq!(in_implant, 0);
    assert!(c.iter().all(|x| x.father == bob));
}

#[test]
fn pregnancies_grow_the_belly_and_end_in_births_of_new_people() {
    let mut sim = world();
    hold(&mut sim);
    let bob = e(&sim, "bob");
    let ws: Vec<Ent> = women(&mut sim).into_iter().take(10).collect();
    let births = record::<Birth>(&mut sim);
    let died = record::<worldsim_body::Died>(&mut sim);
    let before: Vec<u32> = ws
        .iter()
        .map(|w| measure::measurements(&sim, *w).unwrap().abdomen_mm)
        .collect();
    let now = sim.now();
    for &w in &ws {
        repro::conceive(&mut sim, w, bob, now);
        let mut p = repro::pregnancy(&sim, w).unwrap();
        p.implanted = true;
        w.view(&sim.world).set(p);
    }
    advance(&mut sim, Duration::days(30 * 7));
    let mut grew = 0;
    for (i, &w) in ws.iter().enumerate() {
        if repro::pregnancy(&sim, w).is_some() {
            let m = measure::measurements(&sim, w).unwrap();
            assert!(
                m.abdomen_mm > before[i] + 120,
                "{} -> {}",
                before[i],
                m.abdomen_mm
            );
            assert!(
                m.fundal_height_mm > 250 && m.belly_projection_mm > 50,
                "{m:?}"
            );
            grew += 1;
        }
    }
    assert!(grew >= 6, "{grew}");
    advance(&mut sim, Duration::days(90));
    let all = births.borrow();
    let b: Vec<&Birth> = all.iter().filter(|x| ws.contains(&x.mother)).collect();
    assert!(b.len() >= 6, "{}", b.len());
    let pop = e(&sim, "pop");
    for birth in &b {
        assert_eq!(birth.father, bob);
        let child = birth.child;
        assert!(life::is_person(&sim, child));
        assert!(life::age_years(&sim, child).unwrap() < 1);
        assert_eq!(
            child
                .view(&sim.world)
                .try_cloned::<&Member>()
                .map(|m| m.population),
            Some(pop)
        );
        let m = measure::measurements(&sim, child).unwrap();
        assert!((350..700).contains(&m.height_mm), "{m:?}");
    }
    assert!(
        died.borrow().iter().filter(|d| ws.contains(&d.who)).count() <= 1,
        "{:?}",
        died.borrow()
    );
    // Coarsening folds the newborns in with everyone else, and conserves every tracked count.
    sim.coarsen(population::TRANSITION, pop).unwrap();
    let count: u32 = pop
        .view(&sim.world)
        .try_cloned::<&Population>()
        .unwrap()
        .cohorts
        .iter()
        .map(|c| c.count)
        .sum();
    assert!(count >= 48 + all.len() as u32 - 5, "{count}");
}

#[test]
fn coarse_populations_conserve_on_refine_and_coarsen_and_have_births() {
    let mut sim = world();
    hold(&mut sim);
    let pop = e(&sim, "pop");
    let h = coarse::health(&sim, pop).expect("coarse health at start");
    assert!(!h.cohorts.is_empty());
    sim.refine(population::TRANSITION, pop).unwrap();
    assert!(coarse::health(&sim, pop).is_none());
    sim.coarsen(population::TRANSITION, pop).unwrap();
    let events = record::<coarse::PopulationEvents>(&mut sim);
    let total = |sim: &Sim| -> u32 {
        pop.view(&sim.world)
            .try_cloned::<&Population>()
            .unwrap()
            .cohorts
            .iter()
            .map(|c| c.count)
            .sum()
    };
    let start = total(&sim);
    advance(&mut sim, Duration::days(730));
    let births: u32 = events.borrow().iter().map(|e| e.births).sum();
    let deaths: u32 = events.borrow().iter().map(|e| e.deaths).sum();
    assert!(births >= 1, "{births}");
    assert_eq!(total(&sim), start + births - deaths);
    // The evolved state still refines and coarsens exactly.
    sim.refine(population::TRANSITION, pop).unwrap();
    sim.coarsen(population::TRANSITION, pop).unwrap();
    assert_eq!(total(&sim), start + births - deaths);
}

#[test]
fn a_full_bladder_sends_people_to_the_toilet() {
    let mut sim = world();
    let cal = e(&sim, "cal");
    let done = Rc::new(RefCell::new(Vec::new()));
    let d = done.clone();
    sim.subscribe::<ActionCompleted>(move |_, s| {
        if s.actor == cal {
            d.borrow_mut().push(s.request.clone());
        }
    });
    let mut b = worldsim_body::basics::basics(&sim, cal).unwrap();
    let now = sim.now();
    let v = b.bladder_ml.at(now);
    b.bladder_ml.add(now, 420.0 - v);
    cal.view(&sim.world).set(b);
    agency::interrupt(&mut sim, cal);
    agency::wake(&mut sim, cal);
    advance(&mut sim, Duration::hours(2));
    let toilet = e(&sim, "toilet");
    assert!(
        done.borrow()
            .iter()
            .any(|r| r.action == "body:pee" && r.targets == vec![toilet]),
        "{:?}",
        done.borrow()
            .iter()
            .map(|r| r.action.clone())
            .collect::<Vec<_>>()
    );
    assert!(worldsim_body::basics::bladder(&sim, cal) < 0.3);
}

#[test]
fn drinking_intoxicates_wears_off_and_leaves_a_hangover() {
    use worldsim_body::pharma;
    let mut sim = world();
    hold(&mut sim);
    let bob = e(&sim, "bob");
    clean(&mut sim, bob);
    let ethanol = sim.def("body:substance/ethanol").unwrap();
    // Eight drinks over two hours.
    for _ in 0..8 {
        pharma::absorb(&mut sim, bob, ethanol, 13_000.0);
        advance(&mut sim, Duration::mins(15));
    }
    advance(&mut sim, Duration::mins(30));
    let drunk = worldsim_body::condition(&sim, bob).unwrap();
    assert!(drunk.intoxication > 0.15 && drunk.conscious, "{drunk:?}");
    assert!(drunk.mobility < 0.95 && drunk.euphoria > 0.3, "{drunk:?}");
    let perceived = worldsim_base::perceive::perceive(&sim, bob, bob);
    assert!(perceived.has("body:intoxicated"), "{perceived:?}");
    // Sober by the next day, with a headache while what it was broken down into clears.
    advance(&mut sim, Duration::hours(15));
    let after = worldsim_body::condition(&sim, bob).unwrap();
    assert!(after.intoxication < 0.02, "{after:?}");
    assert!(after.symptom("headache") > 0.05, "{after:?}");
    advance(&mut sim, Duration::hours(30));
    let later = worldsim_body::condition(&sim, bob).unwrap();
    assert!(later.symptom("headache") < 0.02, "{later:?}");
}

#[test]
fn a_bottle_of_spirits_at_once_can_kill() {
    use worldsim_body::pharma;
    let mut sim = world();
    hold(&mut sim);
    let bob = e(&sim, "bob");
    clean(&mut sim, bob);
    let ethanol = sim.def("body:substance/ethanol").unwrap();
    pharma::absorb(&mut sim, bob, ethanol, 400_000.0);
    advance(&mut sim, Duration::hours(4));
    let dead = worldsim_body::dead(&sim, bob);
    assert!(
        dead.as_ref()
            .is_some_and(|d| d.cause == "body:substance/ethanol"),
        "{dead:?} {:?}",
        worldsim_body::condition(&sim, bob)
    );
}

#[test]
fn a_food_toxin_makes_people_vomit_within_hours() {
    use worldsim_body::pharma;
    let mut sim = world();
    hold(&mut sim);
    let bob = e(&sim, "bob");
    clean(&mut sim, bob);
    let vomited = Rc::new(RefCell::new(0));
    let v = vomited.clone();
    sim.subscribe::<worldsim_body::Soiled>(move |_, s| {
        if s.what == "vomit" {
            *v.borrow_mut() += 1;
        }
    });
    let toxin = sim.def("body:substance/staph_enterotoxin").unwrap();
    pharma::absorb(&mut sim, bob, toxin, 0.005);
    advance(&mut sim, Duration::hours(8));
    assert!(*vomited.borrow() > 0);
    advance(&mut sim, Duration::hours(48));
    let c = worldsim_body::condition(&sim, bob).unwrap();
    assert!(c.nausea < 0.05, "{c:?}");
}

#[test]
fn others_see_a_bleeding_wound_and_nothing_from_elsewhere() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    clean(&mut sim, bob);
    injury::injure(
        &mut sim,
        bob,
        Injury {
            part_key: "left_forearm".into(),
            feature: None,
            mechanism: Mechanism::Cut,
            length_mm: 60.0,
            depth_mm: 6.0,
            area_mm2: 0.0,
            degree: 0,
            contamination: 0.0,
            bleed_ml_min: None,
            by: None,
        },
    );
    if space::place_of(&sim, ann) != space::place_of(&sim, bob) {
        let here = space::place_of(&sim, bob).unwrap();
        space::put_in(&sim, ann, here);
    }
    let facts = worldsim_base::perceive::perceive(&sim, ann, bob);
    assert!(
        facts
            .facts
            .iter()
            .any(|f| f.key == "body:wound" && f.value.plain().contains("bleeding")),
        "{facts:?}"
    );
    assert!(
        facts.prose.iter().any(|p| p.plain().contains(" m tall")),
        "{facts:?}"
    );
}

#[test]
fn turned_down_people_wait_before_asking_again_and_nobody_asks_with_a_child_there() {
    use worldsim_base::quantity::Level;
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    sex::add_interest(&mut sim, move |_, who, other| if (who == bob && other == ann) || (who == ann && other == bob) { 1.0 } else { 0.0 });
    let eager = |sim: &mut Sim| {
        let mut s = sex::sexuality(sim, bob).unwrap();
        s.drive = Level::new(0.95, 0.0, sim.now(), 0.0, 1.0);
        bob.view(&sim.world).set(s);
    };
    let asks = |sim: &Sim| {
        decide::options(sim, bob)
            .iter()
            .any(|r| r.params.get("act").and_then(|a| a.as_str()) == Some("base:act/proposition"))
    };
    eager(&mut sim);
    assert!(asks(&sim));

    let speak = |act: &str, to: Ent| ActionRequest::new("base:speak").target(to).param("act", act);
    agency::act(&mut sim, bob, speak("base:act/proposition", ann)).unwrap();
    advance(&mut sim, Duration::mins(1));
    agency::act(&mut sim, ann, speak("base:act/refuse", bob)).unwrap();
    advance(&mut sim, Duration::mins(1));
    // Checked at 1, 12 and 30 hours after.
    for hours in [1, 11, 18] {
        advance(&mut sim, Duration::hours(hours));
        eager(&mut sim);
        assert!(!asks(&sim), "asked again within 36 hours of being turned down");
    }
    advance(&mut sim, Duration::hours(8));
    eager(&mut sim);
    assert!(asks(&sim), "never asked again");

    space::put_in(&sim, kid, space::place_of(&sim, bob).unwrap());
    assert!(!asks(&sim), "asked with a child in the room");
}
