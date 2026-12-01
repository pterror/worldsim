//! The clothing cases through the whole system: data garments on bodies from the body area, dressing
//! actions through the action registry, viewers, laundry, warmth and NPC routines.

use flecs_ecs::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{Base, decide, invariant, life, space};
use worldsim_body::BodyMod;
use worldsim_body::measure::{Measurements, MeasurementsChanged};
use worldsim_clothing::fit::Flag;
use worldsim_clothing::kind::*;
use worldsim_clothing::look::{Distance, Via, View};
use worldsim_clothing::posture::{self, Motion, Posture};
use worldsim_clothing::wear::{self, Mishap, Seen};
use worldsim_clothing::{ClothingMod, act, care, routine, wardrobe, warmth};
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_needs::NeedsMod;

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = root.parent().unwrap();
    let sources = vec![
        ModSource::read(&mods.join("base")).unwrap(),
        ModSource::read(&mods.join("needs")).unwrap(),
        ModSource::read(&mods.join("body")).unwrap(),
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(
        &mut sim,
        sources,
        &[&Base, &NeedsMod, &BodyMod, &ClothingMod],
    )
    .unwrap();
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

/// Everyone under outside control, so nothing happens unless a test asks.
fn hold(sim: &mut Sim) {
    for p in people(sim) {
        agency::interrupt(sim, p);
        decide::set_external(sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
}

fn strip(sim: &mut Sim, who: Ent) {
    let w = e(sim, "wardrobe");
    for g in wear::worn(sim, who) {
        act::take_off_now(sim, who, g, Some(w));
    }
}

/// A garment of `kind` made for `who`, scaled further by `girth` and `cup`.
fn make(sim: &mut Sim, kind: &str, who: Ent, girth: f32, cup: f32) -> Ent {
    let k = sim
        .def(&format!("clothing:{kind}"))
        .unwrap_or_else(|| panic!("no kind {kind}"));
    let fig = wear::figure(sim, who).unwrap();
    let into = space::place_of(sim, who).unwrap();
    let mut rng = worldsim_base::rng::Rng::new(1);
    let g = wardrobe::make(sim, k, who, &fig, into, &mut rng).unwrap();
    let kg = wear::garment(sim, g).unwrap();
    let reference = sim
        .res::<wear::Plans>()
        .reference
        .get(&kg.fits)
        .unwrap()
        .clone();
    let tube = k.view(&sim.world).try_cloned::<&Tube>();
    let mut s = wardrobe::size_for(&kg, tube.as_ref(), &fig, &reference);
    s.girth *= girth;
    s.cup *= cup;
    g.view(&sim.world).set(s);
    g
}

fn wear_new(sim: &mut Sim, kind: &str, who: Ent, girth: f32, cup: f32) -> Ent {
    let g = make(sim, kind, who, girth, cup);
    act::check_put_on(sim, who, who, g, Mode::Normal).unwrap_or_else(|r| panic!("{kind}: {r}"));
    act::put_on_now(sim, who, who, g, Mode::Normal, true, 0.0);
    g
}

fn bare(sim: &Sim, who: Ent, spot: &str) -> f32 {
    wear::appearance(sim, who)
        .unwrap()
        .shown
        .iter()
        .find(|s| s.spot == spot)
        .map(|s| s.bare)
        .unwrap_or(0.0)
}

fn flags(sim: &Sim, who: Ent, g: Ent) -> Vec<Flag> {
    wear::fit_of(sim, who)
        .unwrap()
        .placed
        .iter()
        .find(|p| p.garment == g)
        .unwrap()
        .flags
        .clone()
}

fn act_now(sim: &mut Sim, who: Ent, req: ActionRequest) -> Result<(), worldsim_base::Refusal> {
    agency::act(sim, who, req)?;
    sim.advance(Until::Time(sim.now() + Duration::mins(3)));
    Ok(())
}

fn adjust(g: Ent, how: &str) -> ActionRequest {
    ActionRequest::new("clothing:adjust")
        .target(g)
        .param("how", how)
}

#[test]
fn everyone_appears_dressed_for_the_day_and_decently() {
    let sim = world();
    for p in people(&sim) {
        let worn = wear::worn(&sim, p);
        assert!(
            !worn.is_empty(),
            "{} has nothing on",
            life::display_name(&sim, p)
        );
        let app = wear::appearance(&sim, p).unwrap();
        let worst = app
            .shown
            .iter()
            .filter(|s| s.bare > 0.2)
            .map(|s| s.class)
            .max()
            .unwrap_or(0);
        assert!(
            worst <= 3,
            "{}: {:?}",
            life::display_name(&sim, p),
            app.shown
        );
    }
    // The adults also have spares put away.
    let w = e(&sim, "wardrobe");
    assert!(space::contents(&sim, w).len() > 10);
    // And nothing erotic was ever given to the child.
    let kid = e(&sim, "kid");
    let mut kid_erotic = 0;
    sim.world.each_entity::<&Owner>(|g, o| {
        if o.who == kid && wear::garment(&sim, Ent::from(g)).is_some_and(|k| k.erotic) {
            kid_erotic += 1;
        }
    });
    assert_eq!(kid_erotic, 0);
}

#[test]
fn off_one_shoulder_off_both_and_not_in_a_crew_neck() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let top = wear_new(&mut sim, "garment/off_shoulder_top", ann, 1.0, 1.0);
    act_now(
        &mut sim,
        ann,
        adjust(top, "off_shoulder").param("side", "left"),
    )
    .unwrap();
    assert!(
        flags(&sim, ann, top).contains(&Flag::OffShoulder(worldsim_clothing::figure::Side::Left))
    );
    assert!(bare(&sim, ann, "shoulder_left") > 0.9 && bare(&sim, ann, "shoulder_right") < 0.1);
    act_now(
        &mut sim,
        ann,
        adjust(top, "off_shoulder").param("side", "both"),
    )
    .unwrap();
    let f = flags(&sim, ann, top);
    assert!(
        !f.contains(&Flag::Slipped) && !f.contains(&Flag::Fallen),
        "{f:?}"
    );
    assert!(bare(&sim, ann, "shoulder_right") > 0.9);
    assert!(bare(&sim, ann, "areola_left") < 0.05);

    let tee = make(&mut sim, "garment/tee", ann, 1.0, 1.0);
    act::take_off_now(&mut sim, ann, top, None);
    act::put_on_now(&mut sim, ann, ann, tee, Mode::Normal, true, 0.0);
    let r = agency::act(
        &mut sim,
        ann,
        adjust(tee, "off_shoulder").param("side", "both"),
    );
    assert_eq!(r.unwrap_err().code, "clothing:too_small");
}

#[test]
fn a_hoodie_tied_round_the_waist_covers_behind() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    wear_new(&mut sim, "garment/briefs", ann, 1.0, 1.0);
    assert!(bare(&sim, ann, "lower_back") > 0.9);
    let h = make(&mut sim, "garment/hoodie", ann, 1.0, 1.0);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on")
            .target(h)
            .param("mode", "waist"),
    )
    .unwrap();
    assert!(flags(&sim, ann, h).contains(&Flag::Tied));
    assert!(bare(&sim, ann, "buttock_left") < 0.05 && bare(&sim, ann, "buttock_right") < 0.05);
    assert!(
        bare(&sim, ann, "upper_back") > 0.9,
        "the body hangs below the waist"
    );
}

#[test]
fn underboob_sideboob_and_the_diagonal_view_with_nothing_underneath() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    strip(&mut sim, ann);
    let crop = wear_new(&mut sim, "garment/crop_top", ann, 1.0, 1.0);
    let under = bare(&sim, ann, "lower_pole_left");
    assert!(under > 0.1 && under < 1.0, "{under}");
    assert!(bare(&sim, ann, "areola_left") < 0.05);
    act::take_off_now(&mut sim, ann, crop, None);

    wear_new(&mut sim, "garment/tank_loose", ann, 1.0, 1.0);
    assert!(bare(&sim, ann, "areola_left") < 0.05);
    let (side, _) = wear::sees(&sim, ann, View::Left, Distance::Near).unwrap();
    assert!(
        side.iter().any(|s| s.spot == "side_breast_left"),
        "{side:?}"
    );
    let (diag, _) = wear::sees(&sim, ann, View::FrontLeft, Distance::Close).unwrap();
    assert!(
        diag.iter()
            .any(|s| s.spot == "areola_left" && s.via == Via::Gap),
        "{diag:?}"
    );
    // From in front a thin top without a bra shows only an outline.
    let (front, _) = wear::sees(&sim, ann, View::Front, Distance::Near).unwrap();
    assert!(
        !front
            .iter()
            .any(|s| s.spot.starts_with("areola") && s.via != Via::Outline),
        "{front:?}"
    );

    // Bob, close and diagonally in front, is told what he saw.
    let seen: Rc<RefCell<Vec<Seen>>> = Rc::default();
    let s2 = seen.clone();
    sim.subscribe::<Seen>(move |_, s| s2.borrow_mut().push(s.clone()));
    wear::glance_from(&mut sim, bob, ann, View::FrontLeft, Distance::Close);
    assert!(
        seen.borrow()
            .iter()
            .any(|s| s.viewer == bob && s.spots.iter().any(|x| x.spot == "areola_left"))
    );
}

#[test]
fn open_cups_and_crotchless_expose_and_never_go_on_a_minor() {
    let mut sim = world();
    hold(&mut sim);
    let (ann, kid) = (e(&sim, "ann"), e(&sim, "kid"));
    strip(&mut sim, ann);
    wear_new(&mut sim, "garment/open_cup_bra", ann, 1.0, 1.0);
    assert!(bare(&sim, ann, "areola_left") > 0.5);
    assert!(
        bare(&sim, ann, "lower_pole_left") < 0.1,
        "the frame still holds the lower pole"
    );
    wear_new(&mut sim, "garment/crotchless_briefs", ann, 1.0, 1.0);
    assert!(bare(&sim, ann, "genitals") > 0.3);
    assert!(bare(&sim, ann, "pubic") < 0.5);
    assert!(ann.view(&sim.world).has(worldsim_clothing::InErotic::id()));

    // Dressing a child in it is refused by the invariant, whoever tries.
    let bra = make(&mut sim, "garment/open_cup_bra", ann, 1.0, 1.0);
    space::put_in(&sim, kid, space::place_of(&sim, ann).unwrap());
    let r = agency::act(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on")
            .target(bra)
            .target(kid),
    );
    assert_eq!(r.unwrap_err().code, "base:minor");
    let r = agency::act(
        &mut sim,
        kid,
        ActionRequest::new("clothing:put_on").target(bra),
    );
    assert_eq!(r.unwrap_err().code, "base:minor");
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn pulled_under_the_breasts() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let top = wear_new(&mut sim, "garment/tube_top", ann, 1.0, 1.0);
    assert!(bare(&sim, ann, "areola_left") < 0.05);
    act_now(&mut sim, ann, adjust(top, "under_breasts")).unwrap();
    assert!(bare(&sim, ann, "areola_left") > 0.9 && bare(&sim, ann, "upper_pole_left") > 0.9);
    assert!(bare(&sim, ann, "midriff") < 0.5);
    act_now(&mut sim, ann, adjust(top, "over_breasts")).unwrap();
    assert!(bare(&sim, ann, "areola_left") < 0.05);
}

#[test]
fn a_bandeau_holds_and_a_strapless_top_too_big_slips() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let b = wear_new(&mut sim, "garment/bandeau", ann, 1.0, 1.0);
    assert!(
        !flags(&sim, ann, b)
            .iter()
            .any(|f| matches!(f, Flag::Slipped | Flag::Fallen)),
        "{:?}",
        flags(&sim, ann, b)
    );
    act::take_off_now(&mut sim, ann, b, None);

    // Looser than the upper chest, a little tighter than the bust: it slides down onto the breasts.
    let big = make(&mut sim, "garment/tube_top_loose", ann, 1.0, 1.0);
    let chest = wear::figure(&sim, ann).unwrap().girth[worldsim_clothing::figure::Lv::Bust.i()];
    big.view(&sim.world).set(Sized {
        girth: 0.96 * chest / 860.0,
        length: 1.0,
        cup: 1.0,
    });
    act::put_on_now(&mut sim, ann, ann, big, Mode::Normal, true, 0.0);
    assert!(
        flags(&sim, ann, big).contains(&Flag::Slipped),
        "{:?}",
        flags(&sim, ann, big)
    );
    assert!(bare(&sim, ann, "upper_pole_left") > 0.3);
}

#[test]
fn a_piercing_screwed_in_through_a_top_pins_it() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    ann.view(&sim.world).set(Piercings {
        holes: vec![Spot {
            part: "left_breast".into(),
            feature: "nipple".into(),
        }],
        ..Default::default()
    });
    let top = wear_new(&mut sim, "garment/camisole", ann, 1.0, 1.0);
    let bar: Ent = sim
        .world
        .entity()
        .is_a(sim.def("clothing:jewelry/long_nipple_bar").unwrap().0)
        .into();
    space::put_in(&sim, bar, ann);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on")
            .target(bar)
            .param("part", "left_breast")
            .param("feature", "nipple"),
    )
    .unwrap();
    let p = bar.view(&sim.world).try_cloned::<&WornJewelry>().unwrap();
    assert_eq!(p.through, vec![top]);
    assert!(flags(&sim, ann, top).contains(&Flag::Pinned));
    // It holds the top up even when pulled down.
    act_now(&mut sim, ann, adjust(top, "under_breasts")).unwrap();
    assert!(
        bare(&sim, ann, "areola_left") < 0.5,
        "{}",
        bare(&sim, ann, "areola_left")
    );
    let r = agency::act(
        &mut sim,
        ann,
        ActionRequest::new("clothing:take_off").target(top),
    );
    assert_eq!(r.unwrap_err().code, "clothing:pinned");
    assert!(
        care::care(&sim, top)
            .damage
            .iter()
            .any(|d| d.kind == DamageKind::Pinhole)
    );
}

#[test]
fn cups_too_small_spill_and_too_big_stand_empty_where_a_viewer_above_sees_in() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let small = wear_new(&mut sim, "garment/bra_balconette", ann, 1.0, 0.55);
    let f = flags(&sim, ann, small);
    assert!(
        f.contains(&Flag::Spill) && f.contains(&Flag::WirePress),
        "{f:?}"
    );
    act::take_off_now(&mut sim, ann, small, None);
    let big = wear_new(&mut sim, "garment/bra_tshirt", ann, 1.0, 2.2);
    assert!(flags(&sim, ann, big).contains(&Flag::EmptyCups));
    let (above, _) = wear::sees(&sim, ann, View::Above, Distance::Close).unwrap();
    assert!(
        above
            .iter()
            .any(|s| s.spot.starts_with("areola") && s.via == Via::Gap),
        "{above:?}"
    );
    // Under a crew-neck T-shirt the gap is out of sight.
    wear_new(&mut sim, "garment/tee", ann, 1.0, 1.0);
    let (above, _) = wear::sees(&sim, ann, View::Above, Distance::Close).unwrap();
    assert!(
        !above.iter().any(|s| s.spot.starts_with("areola")),
        "{above:?}"
    );
}

#[test]
fn a_tight_top_spills_through_its_least_constrained_edge() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    // Low neckline and a long body, too small: out of the top, and the edge presses in.
    let tube = wear_new(&mut sim, "garment/tube_dress", ann, 0.7, 1.0);
    let f = flags(&sim, ann, tube);
    assert!(f.contains(&Flag::Spill), "{f:?}");
    let pl = wear::fit_of(&sim, ann)
        .unwrap()
        .placed
        .into_iter()
        .find(|p| p.garment == tube)
        .unwrap();
    assert_eq!(pl.spill_edge[0], Some(worldsim_clothing::fit::Edge::Top));
    assert!(f.iter().any(|x| matches!(x, Flag::DigsIn(_))), "{f:?}");
    act::take_off_now(&mut sim, ann, tube, None);
    // High neck and short: out of the hem, which shows underboob.
    let crop = wear_new(&mut sim, "garment/crop_top", ann, 0.75, 1.0);
    let pl = wear::fit_of(&sim, ann)
        .unwrap()
        .placed
        .into_iter()
        .find(|p| p.garment == crop)
        .unwrap();
    assert_eq!(
        pl.spill_edge[0],
        Some(worldsim_clothing::fit::Edge::Hem),
        "{:?}",
        pl.flags
    );
    assert!(bare(&sim, ann, "lower_pole_left") > 0.3);
}

#[test]
fn a_crop_top_too_narrow_will_not_come_down() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let top = wear_new(&mut sim, "garment/baby_tee", ann, 0.86, 1.0);
    act_now(&mut sim, ann, adjust(top, "pull_down").param("mm", 250.0)).unwrap();
    let f = flags(&sim, ann, top);
    assert!(f.iter().any(|x| matches!(x, Flag::Stuck(_))), "{f:?}");
    assert!(bare(&sim, ann, "midriff") > 0.9);
}

#[test]
fn leaning_forward_opens_a_loose_neckline_to_whoever_is_in_front() {
    let mut sim = world();
    hold(&mut sim);
    posture::set(&mut sim, "base:wait", Posture::Leaning, Motion::Still);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    wear_new(&mut sim, "garment/tee_oversized", ann, 1.0, 1.0);
    let (front, _) = wear::sees(&sim, ann, View::Front, Distance::Near).unwrap();
    assert!(!front.iter().any(|s| s.spot.starts_with("areola")));
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:wait").param("minutes", 5),
    )
    .unwrap();
    assert_eq!(
        wear::fit_of(&sim, ann).unwrap().pose.posture,
        Posture::Leaning
    );
    let (front, _) = wear::sees(&sim, ann, View::Front, Distance::Near).unwrap();
    assert!(
        front
            .iter()
            .any(|s| s.spot.starts_with("areola") && s.via == Via::Gap),
        "{front:?}"
    );
    let (back, _) = wear::sees(&sim, ann, View::Back, Distance::Near).unwrap();
    assert!(!back.iter().any(|s| s.via == Via::Gap));
    // With a bra on, it is the bra that is seen.
    agency::interrupt(&mut sim, ann);
    let tee = wear::worn(&sim, ann)[0];
    act::take_off_now(&mut sim, ann, tee, None);
    let bra = wear_new(&mut sim, "garment/bra_tshirt", ann, 1.0, 1.0);
    act::put_on_now(&mut sim, ann, ann, tee, Mode::Normal, true, 0.0);
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:wait").param("minutes", 5),
    )
    .unwrap();
    let (front, garments) = wear::sees(&sim, ann, View::Front, Distance::Near).unwrap();
    assert!(
        !front.iter().any(|s| s.spot.starts_with("areola")),
        "{front:?}"
    );
    assert!(garments.contains(&bra));
}

fn pregnant(m: Measurements) -> Measurements {
    Measurements {
        chest_mm: m.chest_mm + 90,
        underbust_mm: m.underbust_mm + 40,
        waist_mm: m.waist_mm + 240,
        abdomen_mm: m.abdomen_mm + 320,
        hips_mm: m.hips_mm + 60,
        belly_projection_mm: 180,
        fundal_height_mm: 340,
        ..m
    }
}

#[test]
fn a_pregnancy_outgrows_jeans_and_tops_and_maternity_clothes_fit() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let jeans = wear_new(&mut sim, "garment/jeans_high_waist", ann, 1.0, 1.0);
    let tee = wear_new(&mut sim, "garment/tee_fitted", ann, 1.0, 1.0);
    let mishaps: Rc<RefCell<Vec<String>>> = Rc::default();
    let m2 = mishaps.clone();
    sim.subscribe::<Mishap>(move |_, m| m2.borrow_mut().push(m.what.clone()));

    let now = pregnant(wear::measurements(&sim, ann).unwrap());
    ann.view(&sim.world).set(now);
    sim.emit(MeasurementsChanged { who: ann, now });
    let jf = flags(&sim, ann, jeans);
    // The waistband strains or bursts, or is pulled down under the belly by a crotch now too short.
    assert!(
        jf.iter()
            .any(|f| matches!(f, Flag::Burst(_) | Flag::Straining | Flag::UnderBelly)),
        "{jf:?}"
    );
    assert!(
        mishaps
            .borrow()
            .iter()
            .any(|m| m == "burst" || m == "straining" || m == "under_belly")
    );
    // The top rides up the belly, and pulling it down does not hold.
    assert!(bare(&sim, ann, "lower_belly") > 0.5 || bare(&sim, ann, "navel") > 0.5);
    act_now(&mut sim, ann, adjust(tee, "pull_down").param("mm", 200.0)).unwrap();
    let tf = flags(&sim, ann, tee);
    assert!(
        tf.contains(&Flag::RidesUp) || tf.iter().any(|f| matches!(f, Flag::Stuck(_))),
        "{tf:?}"
    );

    // Getting the old jeans on fresh: they will not close, or sit under the belly.
    act::take_off_now(&mut sim, ann, jeans, None);
    let old = make(&mut sim, "garment/jeans", ann, 1.0, 1.0);
    let fig_before = {
        let mut m = wear::measurements(&sim, ann).unwrap();
        m.waist_mm -= 240;
        m.abdomen_mm -= 320;
        m.hips_mm -= 60;
        m.belly_projection_mm = 0;
        m.fundal_height_mm = 0;
        worldsim_clothing::figure::Figure::from_measurements(&m, 34.0)
    };
    let kg = wear::garment(&sim, old).unwrap();
    let reference = sim
        .res::<wear::Plans>()
        .reference
        .get(&kg.fits)
        .unwrap()
        .clone();
    old.view(&sim.world).set(wardrobe::size_for(
        &kg,
        old.view(&sim.world).try_cloned::<&Tube>().as_ref(),
        &fig_before,
        &reference,
    ));
    if act::check_put_on(&sim, ann, ann, old, Mode::Normal).is_ok() {
        act::put_on_now(&mut sim, ann, ann, old, Mode::Normal, true, 0.0);
        let of = flags(&sim, ann, old);
        assert!(
            of.iter()
                .any(|f| matches!(f, Flag::UnderBelly | Flag::CantClose | Flag::Unfastened)),
            "{of:?}"
        );
        act::take_off_now(&mut sim, ann, old, None);
    }
    act::take_off_now(&mut sim, ann, tee, None);
    // Maternity clothes go over it.
    let mj = wear_new(&mut sim, "garment/jeans_maternity", ann, 1.0, 1.0);
    let mt = wear_new(&mut sim, "garment/tunic_maternity", ann, 1.0, 1.0);
    for g in [mj, mt] {
        let f = flags(&sim, ann, g);
        assert!(
            !f.iter()
                .any(|x| matches!(x, Flag::Burst(_) | Flag::CantClose)),
            "{f:?}"
        );
    }
    assert!(
        bare(&sim, ann, "navel") < 0.2,
        "{}",
        bare(&sim, ann, "navel")
    );
}

#[test]
fn friction_held_edges_creep_while_walking() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    // Alone, so that nobody seeing it makes her stop to fix it.
    let bob = e(&sim, "bob");
    space::put_in(&sim, bob, e(&sim, "street"));
    strip(&mut sim, ann);
    // A strapless top a touch too big, in a grippy knit: friction holds it, but walking works it down.
    let top = wear_new(&mut sim, "garment/tube_top", ann, 1.1, 1.0);
    let f = flags(&sim, ann, top);
    assert!(f.contains(&Flag::FrictionHeld), "{f:?}");
    let start = wear::fit_of(&sim, ann)
        .unwrap()
        .placed
        .iter()
        .find(|p| p.garment == top)
        .unwrap()
        .cover[0]
        .unwrap()
        .0;
    posture::set(&mut sim, "base:wait", Posture::Standing, Motion::Walking);
    // Walking about for four hours; the cold may make her stop, so she keeps going.
    for _ in 0..8 {
        if !agency::is_busy(&sim, ann) {
            agency::act(
                &mut sim,
                ann,
                ActionRequest::new("base:wait").param("minutes", 30),
            )
            .unwrap();
        }
        sim.advance(Until::Time(sim.now() + Duration::mins(30)));
    }
    wear::refit(&mut sim, ann, wear::Cause::Creep);
    let later = wear::fit_of(&sim, ann)
        .unwrap()
        .placed
        .iter()
        .find(|p| p.garment == top)
        .unwrap()
        .cover[0]
        .unwrap()
        .0;
    assert!(later > start + 30.0, "{start} -> {later}");
    // Tugging it back up resets the creep.
    agency::interrupt(&mut sim, ann);
    act_now(&mut sim, ann, adjust(top, "restore")).unwrap();
    let back = wear::fit_of(&sim, ann)
        .unwrap()
        .placed
        .iter()
        .find(|p| p.garment == top)
        .unwrap()
        .cover[0]
        .unwrap()
        .0;
    assert!((back - start).abs() < 5.0, "{start} vs {back}");
}

#[test]
fn laundry_cleans_wets_and_dries() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    let tee = make(&mut sim, "garment/tee", ann, 1.0, 1.0);
    care::soil(&mut sim, tee, 0.9, 0.0, Some("blood"));
    assert!(!care::is_clean(&sim, tee));
    let washer = e(&sim, "washer");
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:wash")
            .target(washer)
            .target(tee)
            .param("temperature", "hot"),
    )
    .unwrap();
    assert_eq!(space::container(&sim, tee), Some(washer));
    // The door stays shut while it runs.
    let r = agency::act(&mut sim, ann, ActionRequest::new("base:take").target(tee));
    assert_eq!(r.unwrap_err().code, "clothing:machine_running");
    sim.advance(Until::Time(sim.now() + Duration::mins(80)));
    assert!(care::dirt(&sim, tee) < 0.01);
    assert!(care::wetness(&sim, tee) > 0.5);
    let rack = e(&sim, "rack");
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:dry").target(rack).target(tee),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(6)));
    assert!(
        care::wetness(&sim, tee) < care::DRY,
        "{}",
        care::wetness(&sim, tee)
    );
    assert!(care::care(&sim, tee).wear > 0.0);
}

#[test]
fn warmth_follows_the_air_and_the_clothes() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    let dressed = warmth::target(&sim, ann);
    strip(&mut sim, ann);
    let naked = warmth::target(&sim, ann);
    assert!(naked < dressed - 0.3, "{naked} vs {dressed}");
    let coat = make(&mut sim, "garment/wool_coat", ann, 1.0, 1.0);
    act::put_on_now(&mut sim, ann, ann, coat, Mode::Normal, true, 0.0);
    assert!(warmth::clo(&sim, ann) > 0.5);
    care::wet_through(&mut sim, ann, 1.0);
    assert!(warmth::clo(&sim, ann) < 0.5);
}

#[test]
fn a_couple_of_days_of_ordinary_life() {
    let mut sim = world();
    let changed: Rc<RefCell<Vec<(Ent, Ent, bool)>>> = Rc::default();
    let c2 = changed.clone();
    sim.subscribe::<act::Dressed>(move |_, d| c2.borrow_mut().push((d.who, d.garment, d.on)));
    let seen: Rc<RefCell<usize>> = Rc::default();
    let s2 = seen.clone();
    sim.subscribe::<Seen>(move |_, _| *s2.borrow_mut() += 1);
    sim.advance(Until::Time(sim.now() + Duration::days(2)));
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
    let sleepwear_on = changed.borrow().iter().any(|(_, g, on)| {
        *on && sim.is_alive(*g)
            && g.view(&sim.world)
                .try_cloned::<&For>()
                .is_some_and(|f| f.occasions.contains(&Occasion::Sleep))
    });
    assert!(sleepwear_on, "nobody changed for bed in two days");
    for p in people(&sim) {
        assert!(
            !wear::worn(&sim, p).is_empty(),
            "{} ended up with nothing on",
            life::display_name(&sim, p)
        );
        assert!(routine::dressed_for(&sim, p).is_some());
    }
}

#[test]
fn population_members_are_dressed_the_same_each_time_and_forgotten_after() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    let refined = |sim: &Sim| {
        let mut v: Vec<(u64, Vec<String>)> = Vec::new();
        for p in people(sim) {
            if p.view(&sim.world)
                .has(worldsim_base::population::Member::id())
            {
                let mut kinds: Vec<String> = space::contents(sim, p)
                    .into_iter()
                    .filter(|g| wear::is_garment(sim, *g))
                    .filter_map(|g| g.view(&sim.world).target(flecs::IsA::ID, 0).map(Ent::from))
                    .filter_map(|k| sim.defs.name_of(k).map(str::to_string))
                    .collect();
                kinds.sort();
                v.push((wardrobe::stable_key(sim, p), kinds));
            }
        }
        v.sort();
        v
    };
    if sim
        .refine(worldsim_base::population::TRANSITION, pop)
        .is_err()
    {
        sim.coarsen(worldsim_base::population::TRANSITION, pop)
            .unwrap();
        sim.refine(worldsim_base::population::TRANSITION, pop)
            .unwrap();
    }
    let first = refined(&sim);
    assert!(
        !first.is_empty() && first.iter().all(|(_, k)| !k.is_empty()),
        "{first:?}"
    );
    let garments = |sim: &Sim| {
        let mut n = 0;
        sim.world
            .query::<()>()
            .with(Generated::id())
            .build()
            .each_entity(|_, _| n += 1);
        n
    };
    let with = garments(&sim);
    sim.coarsen(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    assert!(garments(&sim) < with);
    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    assert_eq!(refined(&sim), first);
}

#[test]
fn a_full_hamper_is_carried_to_the_washing_machine_and_washed() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    for p in [bob, kid] {
        decide::set_external(&mut sim, p, true);
    }
    let washer = e(&sim, "washer");
    space::put_in(&sim, washer, e(&sim, "home"));
    let hamper = e(&sim, "hamper");
    let mut dirty = Vec::new();
    for _ in 0..10 {
        let g = make(&mut sim, "garment/tee", ann, 1.0, 1.0);
        care::soil(&mut sim, g, 0.9, 0.0, None);
        space::put_in(&sim, g, hamper);
        dirty.push(g);
    }
    sim.advance(Until::Time(sim.now() + Duration::hours(6)));
    let washed = dirty.iter().filter(|g| care::dirt(&sim, **g) < 0.1).count();
    assert!(washed >= 8, "{washed} of 10 washed");
}

#[test]
fn a_viewer_sees_a_wound_on_a_bare_arm_but_not_under_a_sleeve() {
    use worldsim_body::injury::{self, Injury, Mechanism};
    let mut sim = world();
    hold(&mut sim);
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    strip(&mut sim, ann);
    wear_new(&mut sim, "garment/briefs", ann, 1.0, 1.0);
    wear_new(&mut sim, "garment/tank_top", ann, 1.0, 1.0);
    injury::injure(
        &mut sim,
        ann,
        Injury {
            part_key: "left_forearm".into(),
            feature: None,
            mechanism: Mechanism::Cut,
            length_mm: 60.0,
            depth_mm: 3.0,
            area_mm2: 0.0,
            degree: 0,
            contamination: 0.0,
            bleed_ml_min: None,
            by: None,
        },
    );
    let wound = |sim: &Sim| {
        worldsim_base::perceive::perceive(sim, bob, ann)
            .facts
            .into_iter()
            .any(|f| f.key == "body:wound")
    };
    assert!(
        wound(&sim),
        "{:?}",
        worldsim_base::perceive::perceive(&sim, bob, ann)
    );
    let facts = worldsim_base::perceive::perceive(&sim, bob, ann);
    assert!(facts.has("clothing:wearing"), "{facts:?}");
    wear_new(&mut sim, "garment/cardigan", ann, 1.0, 1.0);
    assert!(
        !wound(&sim),
        "{:?}",
        worldsim_base::perceive::perceive(&sim, bob, ann)
    );
    // Ann herself still knows it is there.
    assert!(
        worldsim_base::perceive::perceive(&sim, ann, ann)
            .facts
            .into_iter()
            .any(|f| f.key == "body:wound")
    );
}

#[test]
fn dirty_clothes_make_the_wearer_smell() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    strip(&mut sim, ann);
    let tank = wear_new(&mut sim, "garment/tank_top", ann, 1.0, 1.0);
    worldsim_body::refresh(&mut sim, ann);
    let before = worldsim_body::condition(&sim, ann).unwrap().odor;
    care::soil(&mut sim, tank, 1.0, 0.0, None);
    worldsim_body::refresh(&mut sim, ann);
    let after = worldsim_body::condition(&sim, ann).unwrap().odor;
    assert!(after > before + 0.4, "{before} -> {after}");
}

fn jewel(sim: &Sim, kind: &str, to: Ent) -> Ent {
    let j: Ent = sim.world.entity().is_a(sim.def(kind).unwrap().0).into();
    space::put_in(sim, j, to);
    j
}

#[test]
fn a_ring_is_put_on_like_clothes_where_it_fits() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    for (j, _) in wear::jewelry_worn(&sim, ann) {
        sim.delete(j);
    }
    let ring = jewel(&sim, "clothing:jewelry/wedding_band", ann);
    let spot = Spot {
        part: "left_hand".into(),
        feature: "ring_finger".into(),
    };
    let girth = worldsim_clothing::jewelry::girth_at(&sim, ann, &spot).unwrap();
    // Too small to pass the knuckle.
    ring.view(&sim.world).set(Sized {
        girth: girth * 0.9 / 56.0,
        ..Default::default()
    });
    let r = agency::act(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on").target(ring),
    );
    assert_eq!(r.unwrap_err().code, "clothing:too_small");
    ring.view(&sim.world).set(Sized {
        girth: girth * 1.1 / 56.0,
        ..Default::default()
    });
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on").target(ring),
    )
    .unwrap();
    let w = ring.view(&sim.world).try_cloned::<&WornJewelry>().unwrap();
    assert_eq!(w.at, spot);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:take_off").target(ring),
    )
    .unwrap();
    assert!(!ring.view(&sim.world).has(WornJewelry::id()));
    assert_eq!(space::container(&sim, ring), Some(ann));
}

#[test]
fn a_new_piercing_heals_and_closes_if_left_empty() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    ann.view(&sim.world).set(Piercings::default());
    let needle = jewel(&sim, "clothing:item/piercing_needle", ann);
    let studs = jewel(&sim, "clothing:jewelry/stud_earrings", ann);
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("clothing:pierce")
            .target(needle)
            .target(studs),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(15)));
    let p = ann.view(&sim.world).try_cloned::<&Piercings>().unwrap();
    let ears = Spot {
        part: "head".into(),
        feature: "ears".into(),
    };
    assert!(p.holes.contains(&ears));
    assert_eq!(p.healing.len(), 1);
    assert!(studs.view(&sim.world).has(WornJewelry::id()));
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:take_off").target(studs),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(24)));
    let p = ann.view(&sim.world).try_cloned::<&Piercings>().unwrap();
    assert!(
        !p.holes.contains(&ears),
        "a fresh piercing closes within hours"
    );
}

#[test]
fn a_hair_tie_goes_in_and_out_with_put_on_and_take_off() {
    let mut sim = world();
    hold(&mut sim);
    let ann = e(&sim, "ann");
    let mut b = worldsim_body::basics::basics(&sim, ann).unwrap();
    for h in b.hair.iter_mut().filter(|h| h.region == "scalp") {
        h.cut_mm = 250.0;
    }
    ann.view(&sim.world).set(b);
    let clip = jewel(&sim, "body:item/hair_clip", ann);
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:put_on").target(clip),
    )
    .unwrap();
    assert_eq!(worldsim_body::styling::worn_in_hair(&sim, clip), Some(ann));
    act_now(
        &mut sim,
        ann,
        ActionRequest::new("clothing:take_off").target(clip),
    )
    .unwrap();
    assert_eq!(worldsim_body::styling::worn_in_hair(&sim, clip), None);
}
