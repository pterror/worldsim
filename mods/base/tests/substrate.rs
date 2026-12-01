use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::builtin::{Moved, Uttered};
use worldsim_base::population::{self, Member, Population};
use worldsim_base::{Base, calendar, decide, invariant, life, space};
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = vec![
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(&mut sim, mods, &[&Base]).unwrap();
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}"))
        .unwrap_or_else(|| panic!("no def t:{id}"))
}

/// Puts everyone under outside control, so nothing happens unless a test asks for it.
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

fn flirt(to: Ent) -> ActionRequest {
    ActionRequest::new("base:speak")
        .target(to)
        .param("act", "base:act/flirt")
}

#[test]
fn loads_people_with_bodies_and_places() {
    let sim = world();
    assert_eq!(calendar::format(sim.now()), "2026-06-01T12:00:00");
    let ann = e(&sim, "ann");
    assert_eq!(life::age_years(&sim, ann), Some(36));
    assert_eq!(space::place_of(&sim, ann), Some(e(&sim, "a")));
    let breast = worldsim_base::body::part(&sim, ann, "left_breast").unwrap();
    assert_eq!(
        worldsim_base::body::part_key(&sim, breast).as_deref(),
        Some("left_breast")
    );
    let kind = breast
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::PartKind>()
        .unwrap();
    assert!(kind.features.iter().any(|f| f == "inframammary_fold"));
    // Two-way exits declared once are completed.
    assert!(
        space::exits(&sim, e(&sim, "b"))
            .iter()
            .any(|x| x.to == e(&sim, "a"))
    );
}

#[test]
fn sexual_acts_never_involve_minors() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let (ann, bob, kid, almost) = (
        e(&sim, "ann"),
        e(&sim, "bob"),
        e(&sim, "kid"),
        e(&sim, "almost"),
    );

    assert_eq!(
        agency::act(&mut sim, kid, flirt(ann)).unwrap_err().code,
        "base:minor"
    );
    assert_eq!(
        agency::act(&mut sim, ann, flirt(kid)).unwrap_err().code,
        "base:minor"
    );
    // Referring to a minor in sexual content is refused too.
    assert_eq!(
        agency::act(&mut sim, ann, flirt(bob).about(kid))
            .unwrap_err()
            .code,
        "base:minor"
    );
    // Not about the act's wording or a filter: the same people may greet each other.
    let greet = ActionRequest::new("base:speak")
        .target(kid)
        .param("act", "base:act/greet");
    agency::act(&mut sim, ann, greet).unwrap();
    // A population is not an individual and can never be involved.
    assert_eq!(
        agency::check(&sim, ann, &flirt(bob).about(e(&sim, "pop")))
            .unwrap_err()
            .code,
        "base:not_an_individual"
    );

    // Seventeen until midnight, then an adult.
    assert_eq!(
        agency::check(&sim, bob, &flirt(almost)).unwrap_err().code,
        "base:minor"
    );
    sim.advance(Until::Time(calendar::parse("2026-06-02T00:00").unwrap()));
    agency::act(&mut sim, bob, flirt(almost)).unwrap();
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn a_sexual_action_is_rechecked_at_every_step() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let failed = Rc::new(RefCell::new(Vec::new()));
    let f = failed.clone();
    sim.subscribe::<agency::ActionFailed>(move |_, s| f.borrow_mut().push(s.refusal.code.clone()));
    agency::act(&mut sim, ann, flirt(bob)).unwrap();
    // Bob's birth record changes mid-act (a mod correcting it, say): the act must not complete.
    bob.view(&sim.world).set(life::Born {
        at: calendar::parse("2012-01-01").unwrap(),
    });
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    assert_eq!(*failed.borrow(), vec!["base:minor".to_string()]);
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
struct Aroused {
    level: f32,
}

#[derive(Component)]
struct DesiresTo;

#[test]
fn sexual_state_cannot_attach_to_minors() {
    let mut sim = world();
    let aroused = sim.component::<Aroused>("t:Aroused").unwrap();
    let desires = sim.relation::<DesiresTo>("t:DesiresTo").unwrap();
    invariant::guard_component(&mut sim, aroused);
    invariant::guard_relation(&mut sim, desires);
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));

    ann.view(&sim.world).set(Aroused { level: 0.5 });
    ann.view(&sim.world).add((desires, Entity::new(bob.0)));
    assert!(ann.view(&sim.world).has(aroused));
    assert!(ann.view(&sim.world).has((desires, Entity::new(bob.0))));
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);

    kid.view(&sim.world).set(Aroused { level: 0.5 });
    ann.view(&sim.world).add((desires, Entity::new(kid.0)));
    assert!(!kid.view(&sim.world).has(aroused));
    assert!(!ann.view(&sim.world).has((desires, Entity::new(kid.0))));
    assert_eq!(sim.res::<invariant::Violations>().count(), 2);

    // Order of writes doesn't matter: state added before the age is known is checked once it is.
    let late = sim.world.entity().set(Aroused { level: 0.1 });
    late.set(life::Born {
        at: calendar::parse("2016-01-01").unwrap(),
    });
    assert!(!late.has(aroused));
    let late_target = sim.world.entity();
    ann.view(&sim.world).add((desires, late_target.id()));
    late_target.add(life::Person::id()).set(life::Born {
        at: calendar::parse("2016-01-01").unwrap(),
    });
    assert!(!ann.view(&sim.world).has((desires, late_target.id())));
    assert_eq!(sim.res::<invariant::Violations>().count(), 4);
}

#[test]
fn walking_takes_time_leg_by_leg() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let ann = e(&sim, "ann");
    let moves = Rc::new(RefCell::new(Vec::new()));
    let m = moves.clone();
    sim.subscribe::<Moved>(move |_, mv| m.borrow_mut().push(mv.to));
    let start = sim.now();
    let c = e(&sim, "c");
    agency::act(&mut sim, ann, ActionRequest::new("base:go").target(c)).unwrap();
    let out = sim.advance(Until::Halt {
        limit: start + Duration::hours(1),
    });
    // 14 m then 28 m at 1.4 m/s.
    assert_eq!(out.halts.len(), 1);
    assert_eq!(out.now - start, Duration::secs(30));
    assert_eq!(*moves.borrow(), vec![e(&sim, "b"), e(&sim, "c")]);
    assert_eq!(space::place_of(&sim, ann), Some(e(&sim, "c")));
}

#[test]
fn objects_are_taken_put_and_dropped() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let (ann, bob, bag, book) = (
        e(&sim, "ann"),
        e(&sim, "bob"),
        e(&sim, "box"),
        e(&sim, "book"),
    );
    let step = |sim: &mut Sim| {
        let t = sim.now() + Duration::mins(1);
        sim.advance(Until::Time(t));
    };
    agency::act(&mut sim, ann, ActionRequest::new("base:take").target(book)).unwrap();
    step(&mut sim);
    assert_eq!(space::container(&sim, book), Some(ann));
    assert_eq!(
        agency::check(&sim, bob, &ActionRequest::new("base:take").target(book))
            .unwrap_err()
            .code,
        "base:held_by_someone"
    );
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:put").target(book).target(bag),
    )
    .unwrap();
    step(&mut sim);
    assert_eq!(space::container(&sim, book), Some(bag));
    agency::act(&mut sim, ann, ActionRequest::new("base:take").target(bag)).unwrap();
    step(&mut sim);
    assert!(space::is_within(&sim, book, ann));
    agency::act(&mut sim, ann, ActionRequest::new("base:drop").target(bag)).unwrap();
    step(&mut sim);
    assert_eq!(space::container(&sim, bag), Some(e(&sim, "a")));
}

#[test]
fn external_agents_halt_the_world_and_npcs_do_not() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    decide::set_external(&mut sim, ann, true);
    let out = sim.advance(Until::Halt {
        limit: sim.now() + Duration::days(1),
    });
    assert_eq!(
        out.halts.first().map(|h| (h.reason.as_str(), h.subject)),
        Some((decide::AWAITING_INPUT, ann.0))
    );
    assert_eq!(decide::awaiting(&sim), vec![ann]);
    let options = decide::options(&sim, ann);
    assert!(options.iter().any(|o| o.action == "base:go"));
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:wait").param("minutes", 90),
    )
    .unwrap();
    assert!(decide::awaiting(&sim).is_empty());
    let t0 = sim.now();
    let out = sim.advance(Until::Halt {
        limit: t0 + Duration::days(1),
    });
    assert_eq!(out.now - t0, Duration::mins(90));
    // Meanwhile NPCs kept living.
    assert!(out.events > 1);
}

#[test]
fn speech_wakes_whoever_is_addressed() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    decide::set_external(&mut sim, bob, false);
    agency::interrupt(&mut sim, bob);
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("base:wait").param("minutes", 600),
    )
    .unwrap();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let h = heard.clone();
    sim.subscribe::<Uttered>(move |_, u| h.borrow_mut().push(u.act.clone()));
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:speak")
            .target(bob)
            .param("act", "base:act/greet"),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::secs(3)));
    assert_eq!(*heard.borrow(), vec!["base:act/greet".to_string()]);
    let doing = agency::doing(&sim, bob).map(|d| d.request);
    assert!(
        doing
            .as_ref()
            .is_none_or(|r| r.params.get("minutes").and_then(|m| m.as_u64()) != Some(600)),
        "{doing:?}"
    );
}

fn people_of(sim: &Sim, pop: Ent) -> Vec<(Ent, Member)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Member>(|p, m| {
        if m.population == pop {
            out.push((Ent::from(p), *m));
        }
    });
    out.sort_by_key(|(_, m)| m.slot);
    out
}

/// (plan, slot, birth) of members not born this year, sorted.
fn identities(sim: &Sim, pop: Ent) -> Vec<(Ent, u32, i64)> {
    let this_year = calendar::to_civil(sim.now()).year;
    let mut out: Vec<_> = people_of(sim, pop)
        .into_iter()
        .map(|(p, m)| {
            (
                p.view(&sim.world)
                    .cloned::<&worldsim_base::body::Body>()
                    .plan,
                m.slot,
                life::born(sim, p).unwrap(),
            )
        })
        .filter(|(_, _, born)| calendar::to_civil(*born).year != this_year)
        .map(|(plan, slot, born)| (plan, slot, born.0))
        .collect();
    out.sort();
    out
}

#[test]
fn populations_refine_and_coarsen_without_creating_or_losing_people() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    assert!(people_of(&sim, pop).is_empty());
    sim.refine(population::TRANSITION, pop).unwrap();
    let people = people_of(&sim, pop);
    assert_eq!(people.len(), 6);
    let minors = people
        .iter()
        .filter(|(p, _)| !life::is_adult(&sim, *p))
        .count();
    assert_eq!(minors, 3);
    // The baby of this year was born before now.
    assert!(
        people
            .iter()
            .all(|(p, _)| life::born(&sim, *p).unwrap() <= sim.now())
    );
    let first = identities(&sim, pop);
    assert_eq!(first.len(), 5);

    sim.advance(Until::Time(sim.now() + Duration::hours(3)));
    sim.coarsen(population::TRANSITION, pop).unwrap();
    assert!(people_of(&sim, pop).is_empty());
    let cohorts = pop
        .view(&sim.world)
        .try_cloned::<&Population>()
        .unwrap()
        .cohorts;
    assert_eq!(cohorts.iter().map(|c| c.count).sum::<u32>(), 6);

    // Regenerated identically, except this year's baby, whose birthday depends on how much of the year has passed.
    sim.refine(population::TRANSITION, pop).unwrap();
    assert_eq!(first, identities(&sim, pop));
}

#[test]
fn populations_follow_external_agents() {
    let mut sim = world();
    hold_everyone(&mut sim);
    let (ann, pop) = (e(&sim, "ann"), e(&sim, "pop"));
    assert!(people_of(&sim, pop).is_empty());
    let b = e(&sim, "b");
    agency::act(&mut sim, ann, ActionRequest::new("base:go").target(b)).unwrap();
    sim.advance(Until::Halt {
        limit: sim.now() + Duration::hours(1),
    });
    assert_eq!(people_of(&sim, pop).len(), 6);
    let a = e(&sim, "a");
    agency::act(&mut sim, ann, ActionRequest::new("base:go").target(a)).unwrap();
    sim.advance(Until::Halt {
        limit: sim.now() + Duration::hours(1),
    });
    assert!(people_of(&sim, pop).is_empty());
    assert!(pop.view(&sim.world).has(Population::id()));
}

#[test]
fn contents_follow_every_change_of_containment() {
    let mut sim = world();
    let (a, b) = (e(&sim, "a"), e(&sim, "b"));
    let box_ = Ent::from(sim.world.entity());
    let cup = Ent::from(sim.world.entity());
    space::put_in(&sim, box_, a);
    space::put_in(&sim, cup, box_);
    assert!(space::contents(&sim, a).contains(&box_));
    assert_eq!(space::contents(&sim, box_), vec![cup]);

    space::put_in(&sim, box_, b);
    assert!(!space::contents(&sim, a).contains(&box_));
    assert!(space::contents(&sim, b).contains(&box_));

    space::put_in(&sim, cup, b);
    assert!(space::is_empty(&sim, box_));
    space::put_in(&sim, cup, box_);

    // Deleting the container leaves its contents nowhere; deleting a thing takes it out.
    sim.delete(box_);
    assert!(!space::contents(&sim, b).contains(&box_));
    assert_eq!(space::container(&sim, cup), None);
    assert!(space::is_empty(&sim, box_));
    space::put_in(&sim, cup, a);
    sim.delete(cup);
    assert!(!space::contents(&sim, a).contains(&cup));
}

#[test]
fn waking_leaves_sleepers_asleep_and_rousing_wakes_them() {
    let mut sim = world();
    hold_everyone(&mut sim);
    agency::define(
        &mut sim,
        agency::ActionDef::new("t:doze")
            .asleep()
            .duration(|_, _, _, _| Duration::hours(8)),
    )
    .unwrap();
    let ann = e(&sim, "ann");
    agency::act(&mut sim, ann, ActionRequest::new("t:doze")).unwrap();
    agency::wake(&mut sim, ann);
    assert!(agency::doing(&sim, ann).is_some_and(|d| d.request.action == "t:doze"));
    agency::rouse(&mut sim, ann);
    assert!(agency::doing(&sim, ann).is_none());
}
