use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::population::Member;
use worldsim_base::{Base, decide, life, matter, perceive, space};
use worldsim_body::looks::{self, DyeKind, MarkKind};
use worldsim_body::{BodyMod, basics, injury};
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
        if !p.view(&sim.world).has(Member::id()) {
            agency::interrupt(&mut sim, p);
            decide::set_external(&mut sim, p, true);
        }
    }
    sim.advance(Until::Time(sim.now()));
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}")).unwrap()
}

fn give(sim: &mut Sim, kind: &str, to: Ent) -> Ent {
    let k = sim.def(kind).unwrap();
    matter::spawn_item(sim, k, to)
}

fn advance(sim: &mut Sim, d: Duration) {
    let t = sim.now() + d;
    sim.advance(Until::Time(t));
}

fn act_now(sim: &mut Sim, who: Ent, req: ActionRequest) -> Result<(), worldsim_base::Refusal> {
    agency::act(sim, who, req)?;
    for _ in 0..40 {
        if agency::doing(sim, who).is_none() {
            break;
        }
        advance(sim, Duration::mins(30));
    }
    Ok(())
}

fn fact(sim: &Sim, observer: Ent, seen: Ent, key: &str) -> Option<String> {
    perceive::perceive(sim, observer, seen)
        .facts
        .into_iter()
        .find(|f| f.key == key)
        .map(|f| f.value.plain())
}

#[test]
fn everyone_has_a_look_that_shows_in_their_description() {
    let sim = world();
    let ann = e(&sim, "ann");
    let bob = e(&sim, "bob");
    for who in [ann, bob, e(&sim, "kid")] {
        let l = looks::looks(&sim, who).expect("a look");
        assert!(looks::get::<looks::SkinTone>(&sim, l.skin).is_some());
        assert!(looks::shade(&sim, l.hair.natural).is_some());
    }
    let hair = fact(&sim, ann, ann, "body:hair").expect("own hair");
    assert!(hair.contains("hair"), "{hair}");
    assert!(fact(&sim, ann, ann, "body:eyes").unwrap().contains("eyes"));
    let p = perceive::perceive(&sim, ann, ann);
    assert!(
        p.prose[0].plain().contains("hair"),
        "{:?}",
        p.prose[0].plain()
    );
    // Bob sees Ann's hair across the room; her eyes only up close.
    let seen = perceive::perceive(&sim, bob, ann);
    assert!(seen.facts.iter().any(|f| f.key == "body:hair"));
}

#[test]
fn shaving_leaves_legs_smooth_and_hair_grows_back() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let mut b = basics::basics(&sim, ann).unwrap();
    for h in b.hair.iter_mut().filter(|h| h.region == "legs") {
        h.max_mm = 12.0;
        h.cut_mm = 10.0;
        h.cut_at = sim.now();
    }
    ann.view(&sim.world).set(b);
    let razor = give(&mut sim, "body:item/razor", ann);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("body:shave")
            .target(razor)
            .param("region", "legs"),
    )
    .unwrap();
    assert!(basics::hair_length(&sim, ann, "legs") < 0.5);
    assert!(
        fact(&sim, ann, ann, "body:body_hair/legs")
            .unwrap()
            .contains("shaved smooth")
    );
    advance(&mut sim, Duration::hours(24 * 6));
    assert!(
        fact(&sim, ann, ann, "body:body_hair/legs")
            .unwrap()
            .contains("stubbly")
    );
}

#[test]
fn naturally_hairless_legs_read_as_such_and_need_no_shave() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let mut b = basics::basics(&sim, ann).unwrap();
    for h in b.hair.iter_mut().filter(|h| h.region == "legs") {
        h.max_mm = 1.0;
        h.cut_mm = 1.0;
    }
    ann.view(&sim.world).set(b);
    assert_eq!(
        fact(&sim, ann, ann, "body:body_hair/legs").unwrap(),
        "legs: naturally smooth"
    );
    let razor = give(&mut sim, "body:item/razor", ann);
    let r = agency::act(
        &mut sim,
        ann,
        ActionRequest::new("body:shave")
            .target(razor)
            .param("region", "legs"),
    );
    assert_eq!(r.unwrap_err().code, "body:no_such_hair");
}

#[test]
fn dye_comes_out_as_hair_allows_fades_and_grows_out() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let black = sim.def("body:hair/black").unwrap();
    let mut l = looks::looks(&sim, ann).unwrap();
    l.hair.natural = black;
    l.hair.dye = None;
    l.hair.grey_onset = 90.0;
    ann.view(&sim.world).set(l);
    let bleach = give(&mut sim, "body:item/hair_bleach", ann);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("body:dye_hair").target(bleach),
    )
    .unwrap();
    assert!(!sim.is_alive(bleach), "the dye is used up");
    let d = looks::looks(&sim, ann).unwrap().hair.dye.unwrap();
    assert_eq!(d.kind, DyeKind::Bleach);
    assert!(d.brassy, "black hair bleached once comes out brassy");
    assert!(
        fact(&sim, ann, ann, "body:hair")
            .unwrap()
            .contains("brassy")
    );
    // Two months on, the roots show.
    advance(&mut sim, Duration::hours(24 * 60));
    let hair = fact(&sim, ann, ann, "body:hair").unwrap();
    assert!(hair.contains("black roots"), "{hair}");

    // A semi-permanent color on light hair fades with every wash.
    let mut l = looks::looks(&sim, ann).unwrap();
    l.hair.natural = sim.def("body:hair/blonde").unwrap();
    l.hair.dye = None;
    ann.view(&sim.world).set(l);
    let pink = give(&mut sim, "body:item/hair_dye_pink", ann);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("body:dye_hair").target(pink),
    )
    .unwrap();
    let shower = e(&sim, "shower");
    space::put_in(&sim, ann, e(&sim, "bath"));
    for _ in 0..12 {
        act_now(
            &mut sim,
            ann,
            ActionRequest::new("body:wash")
                .target(shower)
                .param("what", "body"),
        )
        .unwrap();
    }
    let l = looks::looks(&sim, ann).unwrap();
    assert!(looks::dye_strength(&l.hair) < 0.5);
    let hair = fact(&sim, ann, ann, "body:hair").unwrap();
    assert!(hair.contains("faded"), "{hair}");
}

#[test]
fn a_ponytail_needs_a_tie_and_comes_down_in_the_shower() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let mut b = basics::basics(&sim, ann).unwrap();
    for h in b.hair.iter_mut().filter(|h| h.region == "scalp") {
        h.cut_mm = 300.0;
        h.cut_at = sim.now();
    }
    ann.view(&sim.world).set(b);
    for a in looks::accessories(&sim, ann) {
        sim.delete(a);
    }
    let ponytail = ActionRequest::new("body:do_hair").param("style", "body:style/ponytail");
    let r = agency::act(&mut sim, ann, ponytail.clone());
    assert_eq!(r.unwrap_err().code, "body:nothing_to_hold_hair");
    let tie = give(&mut sim, "body:item/hair_tie", ann);
    act_now(&mut sim, ann, ponytail.target(tie)).unwrap();
    assert_eq!(looks::accessories(&sim, ann), vec![tie]);
    assert!(
        fact(&sim, ann, ann, "body:hair")
            .unwrap()
            .contains("ponytail")
    );
    let bath = e(&sim, "bath");
    let shower = e(&sim, "shower");
    space::put_in(&sim, ann, bath);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("body:wash")
            .target(shower)
            .param("what", "body"),
    )
    .unwrap();
    assert!(looks::looks(&sim, ann).unwrap().hair.style.is_none());
    assert!(looks::accessories(&sim, ann).is_empty());
    assert_eq!(
        space::container(&sim, tie),
        Some(ann),
        "the tie is back in hand"
    );
}

#[test]
fn gums_get_inflamed_without_brushing_and_recover_with_it() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    space::put_in(&sim, ann, e(&sim, "bath"));
    let brush = give(&mut sim, "body:item/toothbrush", ann);
    let mut l = looks::looks(&sim, ann).unwrap();
    l.mouth.gums = 0.0;
    l.mouth.gums_at = sim.now();
    ann.view(&sim.world).set(l);
    advance(&mut sim, Duration::hours(24 * 10));
    let l = looks::looks(&sim, ann).unwrap();
    let bad = looks::gums_now(&l.mouth, sim.now());
    assert!(bad > 0.5, "{bad}");
    assert!(fact(&sim, ann, ann, "body:mouth").unwrap().contains("gums"));
    for _ in 0..28 {
        act_now(
            &mut sim,
            ann,
            ActionRequest::new("body:brush_teeth").target(brush),
        )
        .unwrap();
        advance(&mut sim, Duration::hours(12));
    }
    let l = looks::looks(&sim, ann).unwrap();
    let good = looks::gums_now(&l.mouth, sim.now());
    assert!(good < bad * 0.5, "{good} vs {bad}");
}

#[test]
fn a_tattoo_takes_hours_heals_and_is_not_for_children() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let bob = e(&sim, "bob");
    let kit = give(&mut sim, "body:item/tattoo_machine", bob);
    let mut l = looks::looks(&sim, ann).unwrap();
    l.marks.clear();
    ann.view(&sim.world).set(l);
    let req = ActionRequest::new("body:tattoo")
        .target(kit)
        .target(ann)
        .param("design", "body:motif/koi");
    agency::act(&mut sim, bob, req.clone()).unwrap();
    advance(&mut sim, Duration::hours(2));
    let partial = looks::looks(&sim, ann).unwrap().marks[0].done;
    assert!(partial > 0.0 && partial < 1.0, "{partial}");
    advance(&mut sim, Duration::hours(4));
    let l = looks::looks(&sim, ann).unwrap();
    let m = &l.marks[0];
    assert_eq!(m.kind, MarkKind::Tattoo);
    assert_eq!(m.done, 1.0);
    assert!(
        injury::wounds(&sim, ann)
            .unwrap()
            .list
            .iter()
            .any(|w| w.mechanism == injury::Mechanism::Abrasion)
    );
    assert!(fact(&sim, ann, ann, "body:tattoo").unwrap().contains("koi"));
    let kid = e(&sim, "kid");
    space::put_in(&sim, kid, space::place_of(&sim, bob).unwrap());
    let r = agency::check(
        &sim,
        bob,
        &ActionRequest::new("body:tattoo")
            .target(kit)
            .target(kid)
            .param("design", "body:motif/star"),
    );
    assert_eq!(r.unwrap_err().code, "body:too_young");
}
