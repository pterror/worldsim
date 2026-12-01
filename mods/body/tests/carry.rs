use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::carry::{self, Dims, How};
use worldsim_base::matter::{Item, Mass};
use worldsim_base::quantity::Level;
use worldsim_base::{Base, body, decide, life, space};
use worldsim_body::{BodyMod, sex};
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
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| people.push(Ent::from(p)));
    for p in people {
        if p.view(&sim.world)
            .has(worldsim_base::population::Member::id())
        {
            continue;
        }
        agency::interrupt(&mut sim, p);
        decide::set_external(&mut sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}")).unwrap()
}

/// A thing of the given size, in `who`'s hand.
fn thing(sim: &mut Sim, who: Ent, mm: [i32; 3]) -> Ent {
    let t: Ent = sim
        .world
        .entity()
        .add(Item::id())
        .set(Dims { mm })
        .set(Mass { mg: 50_000 })
        .into();
    space::put_in(sim, t, who);
    assert!(carry::carried(sim, t).is_some());
    t
}

fn into(item: Ent, part: Ent) -> ActionRequest {
    ActionRequest::new("base:put").target(item).target(part)
}

fn aroused(sim: &mut Sim, who: Ent, a: f64) {
    let mut s = sex::sexuality(sim, who).unwrap();
    s.arousal = Level::new(a, 0.0, sim.now(), 0.0, 1.2);
    who.view(&sim.world).set(s);
}

fn code(sim: &Sim, who: Ent, req: &ActionRequest) -> String {
    agency::check(sim, who, req)
        .err()
        .map(|r| r.code)
        .unwrap_or_default()
}

#[test]
fn what_fits_inside_depends_on_size_and_arousal() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    aroused(&mut sim, ann, 0.0);
    let vagina = body::part(&sim, ann, "genitals").unwrap();
    let small = thing(&mut sim, ann, [13, 13, 50]);
    let wide = thing(&mut sim, ann, [36, 36, 150]);
    let long = thing(&mut sim, ann, [15, 15, 400]);
    assert_eq!(code(&sim, ann, &into(small, vagina)), "");
    assert_eq!(code(&sim, ann, &into(wide, vagina)), "body:too_big");
    assert_eq!(code(&sim, ann, &into(long, vagina)), "body:too_long");
    aroused(&mut sim, ann, 1.0);
    assert_eq!(code(&sim, ann, &into(wide, vagina)), "");

    agency::act(&mut sim, ann, into(wide, vagina)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::secs(30)));
    let c = carry::carried(&sim, wide).unwrap();
    assert_eq!((c.how, c.feature.as_str()), (How::Inside, "vagina"));
    // Bulky for the cavity at rest: uncomfortable.
    assert!(worldsim_body::condition(&sim, ann).unwrap().pain > 0.0);
    // Out again, by taking it.
    agency::act(&mut sim, ann, ActionRequest::new("base:take").target(wide)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::secs(30)));
    assert_ne!(carry::carried(&sim, wide).unwrap().how, How::Inside);
}

#[test]
fn something_in_the_mouth_stops_speech() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let head = body::part(&sim, ann, "head").unwrap();
    let sweet = thing(&mut sim, ann, [15, 20, 25]);
    let speak = ActionRequest::new("base:speak").param("act", "base:act/greet");
    assert_eq!(code(&sim, ann, &speak), "");
    agency::act(&mut sim, ann, into(sweet, head)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::secs(30)));
    assert_eq!(code(&sim, ann, &speak), "body:mouth_full");
    // A phone does not go in a mouth.
    let phone = thing(&mut sim, ann, [8, 71, 147]);
    assert_eq!(code(&sim, ann, &into(phone, head)), "body:too_big");
}

#[test]
fn others_bodies_and_minors() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    let t = thing(&mut sim, bob, [10, 10, 40]);
    let ann_mouth = body::part(&sim, ann, "head").unwrap();
    assert_eq!(code(&sim, bob, &into(t, ann_mouth)), "body:no_consent");
    let k = thing(&mut sim, kid, [10, 10, 40]);
    let kid_vagina = body::part(&sim, kid, "genitals").unwrap();
    assert_eq!(code(&sim, kid, &into(k, kid_vagina)), "base:minor");
}
