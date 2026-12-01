use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_base::agency::{self, ActionDef, ActionRequest};
use worldsim_base::carry::{self, How};
use worldsim_base::{Base, body, decide, life, matter, refer, space};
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
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| people.push(Ent::from(p)));
    for p in people {
        agency::interrupt(&mut sim, p);
        decide::set_external(&mut sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(id).unwrap_or_else(|| panic!("no def {id}"))
}

fn spawn(sim: &Sim, kind: &str, at: Ent) -> Ent {
    matter::spawn_item(sim, e(sim, kind), at)
}

fn run(sim: &mut Sim, who: Ent, req: ActionRequest) -> Result<(), worldsim_base::Refusal> {
    agency::act(sim, who, req)?;
    sim.advance(Until::Time(sim.now() + Duration::secs(30)));
    Ok(())
}

fn take(sim: &mut Sim, who: Ent, item: Ent) -> Result<(), worldsim_base::Refusal> {
    run(sim, who, ActionRequest::new("base:take").target(item))
}

#[test]
fn loads_follow_size_and_mass() {
    let sim = world();
    let a = e(&sim, "t:a");
    let phone = spawn(&sim, "base:item/phone", a);
    let book = spawn(&sim, "base:item/book", a);
    let fridge = spawn(&sim, "base:item/fridge", a);
    let bag = spawn(&sim, "base:item/carrier_bag", a);
    assert!(carry::load(&sim, phone) < 0.2);
    assert_eq!(carry::load(&sim, book), 1.0);
    assert_eq!(carry::load(&sim, fridge), 2.0);
    // Handles: one hand however big the bag.
    assert_eq!(carry::load(&sim, bag), 1.0);
}

#[test]
fn taking_fills_hands_then_bags_then_is_refused() {
    let mut sim = world();
    let (ann, a) = (e(&sim, "t:ann"), e(&sim, "t:a"));
    let books: Vec<Ent> = (0..3).map(|_| spawn(&sim, "base:item/book", a)).collect();
    take(&mut sim, ann, books[0]).unwrap();
    take(&mut sim, ann, books[1]).unwrap();
    let hows: Vec<How> = books[..2]
        .iter()
        .map(|b| carry::carried(&sim, *b).unwrap().how)
        .collect();
    assert!(hows.contains(&How::Left) && hows.contains(&How::Right));
    assert_eq!(carry::free_hands(&sim, ann, &[]), 0.0);
    let err = take(&mut sim, ann, books[2]).unwrap_err();
    assert_eq!(err.code, "base:hands_full");

    // A backpack goes on the back, not in a hand, and the next book goes into it.
    let pack = spawn(&sim, "base:item/backpack", a);
    take(&mut sim, ann, pack).unwrap();
    assert_eq!(carry::carried(&sim, pack).unwrap().how, How::Back);
    take(&mut sim, ann, books[2]).unwrap();
    assert_eq!(space::container(&sim, books[2]), Some(pack));

    // Out of one's own bag is fine once a hand is free.
    run(
        &mut sim,
        ann,
        ActionRequest::new("base:drop").target(books[0]),
    )
    .unwrap();
    take(&mut sim, ann, books[2]).unwrap();
    assert_eq!(space::container(&sim, books[2]), Some(ann));
    assert!(carry::carried(&sim, books[2]).unwrap().how != How::Inside);
}

#[test]
fn others_cannot_take_what_someone_holds() {
    let mut sim = world();
    let (ann, bob, a) = (e(&sim, "t:ann"), e(&sim, "t:bob"), e(&sim, "t:a"));
    let phone = spawn(&sim, "base:item/phone", a);
    take(&mut sim, ann, phone).unwrap();
    assert_eq!(
        take(&mut sim, bob, phone).unwrap_err().code,
        "base:held_by_someone"
    );
}

#[test]
fn whatever_lands_on_a_person_is_carried() {
    let mut sim = world();
    let (ann, a) = (e(&sim, "t:ann"), e(&sim, "t:a"));
    let things: Vec<Ent> = (0..4).map(|_| spawn(&sim, "base:item/book", a)).collect();
    for t in &things {
        space::put_in(&sim, *t, ann);
    }
    let held = carry::held(&sim, ann);
    assert_eq!(held.len(), 4);
    // Two in the hands, the rest an armful: no hand free.
    assert_eq!(held.iter().filter(|(_, c)| c.how == How::Arms).count(), 2);
    assert!(carry::hands(&sim, ann, &[]).arms);
    // Moving it elsewhere drops its carrying.
    space::put_in(&sim, things[0], a);
    assert!(
        things[0]
            .view(&sim.world)
            .try_cloned::<&carry::Carried>()
            .is_none()
    );
    let _ = &mut sim;
}

#[test]
fn full_hands_refuse_what_needs_them_but_not_what_uses_the_thing_held() {
    let mut sim = world();
    agency::define(
        &mut sim,
        ActionDef::new("base:test_two_handed").duration(|_, _, _, _| Duration::secs(1)),
    )
    .unwrap();
    carry::set_hands(&mut sim, "base:test_two_handed", 2.0);
    let (ann, a) = (e(&sim, "t:ann"), e(&sim, "t:a"));
    let book = spawn(&sim, "base:item/book", a);
    take(&mut sim, ann, book).unwrap();
    let bare = ActionRequest::new("base:test_two_handed");
    assert_eq!(
        agency::check(&sim, ann, &bare).unwrap_err().code,
        "base:hands_full"
    );
    assert!(agency::check(&sim, ann, &bare.clone().target(book)).is_ok());
}

#[test]
fn openings_decide_what_fits_as_well_as_room() {
    let mut sim = world();
    let (ann, a) = (e(&sim, "t:ann"), e(&sim, "t:a"));
    let phone = spawn(&sim, "base:item/phone", a);
    let wallet = spawn(&sim, "base:item/wallet", a);
    let handbag = spawn(&sim, "base:item/handbag", a);
    take(&mut sim, ann, phone).unwrap();
    let into = |c| ActionRequest::new("base:put").target(phone).target(c);
    assert_eq!(
        agency::check(&sim, ann, &into(wallet)).unwrap_err().code,
        "base:wont_fit"
    );
    run(&mut sim, ann, into(handbag)).unwrap();
    assert_eq!(space::container(&sim, phone), Some(handbag));
}

#[test]
fn others_see_what_is_held_but_not_what_is_in_bags() {
    let mut sim = world();
    let (ann, bob, a) = (e(&sim, "t:ann"), e(&sim, "t:bob"), e(&sim, "t:a"));
    let phone = spawn(&sim, "base:item/phone", a);
    let bag = spawn(&sim, "base:item/handbag", a);
    let book = spawn(&sim, "base:item/book", a);
    take(&mut sim, ann, bag).unwrap();
    take(&mut sim, ann, phone).unwrap();
    run(
        &mut sim,
        ann,
        ActionRequest::new("base:put").target(phone).target(bag),
    )
    .unwrap();
    take(&mut sim, ann, book).unwrap();
    let seen = refer::labelled_referents(&sim, bob);
    let has = |x: Ent| seen.iter().find(|(e, _)| *e == x).map(|(_, l)| l.clone());
    assert!(has(book).is_some_and(|l| l.contains(&"base:held".to_string())));
    assert!(has(bag).is_some());
    assert!(has(phone).is_none());
    // Ann knows what is in her own bag.
    assert!(refer::referents(&sim, ann).iter().any(|(x, _)| *x == phone));
    let p = worldsim_base::perceive::perceive(&sim, bob, book);
    let f = p.facts.iter().find(|f| f.key == "base:carried").unwrap();
    assert!(f.value.plain().ends_with("hand"), "{:?}", f.value);
    assert!(p.on_body.is_some());
}

#[test]
fn putting_something_into_an_intimate_cavity_never_involves_minors() {
    let mut sim = world();
    let (ann, kid, a) = (e(&sim, "t:ann"), e(&sim, "t:kid"), e(&sim, "t:a"));
    let book = spawn(&sim, "base:item/phone", a);
    take(&mut sim, kid, book).unwrap();
    let kid_pelvis = body::part(&sim, kid, "pelvis").unwrap();
    let req = ActionRequest::new("base:put")
        .target(book)
        .target(kid_pelvis);
    assert!(agency::is_sexual(
        &sim,
        kid,
        &agency::completed(&sim, kid, req.clone())
    ));
    assert_eq!(
        agency::check(&sim, kid, &req).unwrap_err().code,
        "base:minor"
    );
    // An adult into a child's body is refused the same way: the owner is involved.
    let phone = spawn(&sim, "base:item/phone", a);
    take(&mut sim, ann, phone).unwrap();
    let req = ActionRequest::new("base:put")
        .target(phone)
        .target(kid_pelvis);
    assert_eq!(
        agency::check(&sim, ann, &req).unwrap_err().code,
        "base:minor"
    );
    // The mouth is not sexual.
    let head = body::part(&sim, kid, "head").unwrap();
    let req = ActionRequest::new("base:put").target(book).target(head);
    assert!(!agency::is_sexual(
        &sim,
        kid,
        &agency::completed(&sim, kid, req.clone())
    ));
    run(&mut sim, kid, req).unwrap();
    let c = carry::carried(&sim, book).unwrap();
    assert_eq!((c.how, c.feature.as_str()), (How::Inside, "mouth"));
}
