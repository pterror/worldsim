//! Wardrobes: the clothes a person has, invented when they appear.
//!
//! A person who appears without clothes gets a wardrobe drawn from the setting's [`Outfit`]s for their
//! body plan and age: sets for ordinary days, for sleeping, and depending on age for school, work, sport,
//! swimming, going out and (adults only) sex. Garments are sized to the person with the error people
//! live with (a size up or down now and then); a pregnant person's ordinary clothes are sized to the body
//! they had before, which is why they stop fitting, alongside a few maternity things. Piercings and
//! jewelry are drawn by age and plan as well.
//!
//! Everything is drawn from a stream keyed by the world seed and a key of the person that does not
//! depend on entity ids, so a person refined again from a population gets the same clothes, and the
//! distribution of what people wear is the same however many are individuals.
//!
//! The person wears one set at once; the rest goes into a wardrobe in their place if there is one. People
//! refined from a population carry only what they wear, and it is forgotten when they are coarsened
//! (the population tracks no clothes).

use crate::act;
use crate::figure::{Figure, Lv};
use crate::jewelry;
use crate::kind::*;
use crate::wear;
use flecs_ecs::prelude::*;
use std::collections::HashMap;
use worldsim_base::population::Member;
use worldsim_base::quantity::Level;
use worldsim_base::rng::Rng;
use worldsim_base::{Leaving, WorldStart, access, calendar, life, space};
use worldsim_engine::{Ent, Sim};

/// The world seed, for keyed streams.
pub struct Seed(pub u64);

/// The setting's outfits, by def.
#[derive(Default)]
pub struct Outfits(pub Vec<(Ent, Outfit)>);

/// Kinds of jewelry for piercings, by the feature they go in.
#[derive(Default)]
pub struct JewelryKinds(pub HashMap<String, Vec<Ent>>);

pub fn owner(sim: &Sim, g: Ent) -> Option<Ent> {
    if !sim.is_alive(g) {
        return None;
    }
    g.view(&sim.world).try_cloned::<&Owner>().map(|o| o.who)
}

/// Whether `who` may treat `g` as theirs to wear: owned by them or by nobody.
pub fn theirs(sim: &Sim, who: Ent, g: Ent) -> bool {
    owner(sim, g).is_none_or(|o| o == who)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// A key for a person that is the same each time they are made: their def, or else what the base mod
/// regenerates identically when a population is refined again (name, birth and body plan). Population
/// membership is set only after a person appears, so it cannot serve.
pub fn stable_key(sim: &Sim, who: Ent) -> u64 {
    if let Some(name) = sim.defs.name_of(who) {
        return fnv(name);
    }
    let name = who
        .view(&sim.world)
        .try_cloned::<&life::PersonName>()
        .map(|n| format!("{} {}", n.given, n.family))
        .unwrap_or_default();
    let born = life::born(sim, who).map(|b| b.0 as u64).unwrap_or(0);
    let plan = wear::plan(sim, who)
        .and_then(|p| sim.defs.name_of(p))
        .map(fnv)
        .unwrap_or(0);
    fnv(&name) ^ born.rotate_left(21) ^ plan.rotate_left(43)
}

fn rng_for(sim: &Sim, who: Ent, purpose: u64) -> Rng {
    let seed = sim.try_res::<Seed>().map(|s| s.0).unwrap_or(0);
    Rng::keyed(seed, &[stable_key(sim, who), purpose])
}

/// Size multipliers that make a garment of `kind` fit `fig`, cut for `reference`: in girth, the size that
/// fits every level the garment encloses (`tube`: from its top edge to its hem), as people buy clothes that
/// go on and close; cups by breast volume.
pub fn size_for(kind: &Garment, tube: Option<&Tube>, fig: &Figure, reference: &Figure) -> Sized {
    let r = |a: f32, b: f32| if b > 0.0 { a / b } else { 1.0 };
    let at = |lv: Lv| r(fig.girth[lv.i()], reference.girth[lv.i()]);
    // The trunk levels a garment hanging from `from` encloses down to its hem, at most to `lowest`.
    let enclosed = |from: Lv, default_hem: Lv, lowest: Lv| {
        let top = tube.map_or(from, |t| t.top);
        let hem = tube.map_or(default_hem, |t| t.hem).min(lowest);
        [
            Lv::Bust,
            Lv::Underbust,
            Lv::Waist,
            Lv::Belly,
            Lv::HighHip,
            Lv::Hip,
        ]
        .into_iter()
        .filter(|l| l.t() >= top.t() && l.t() <= hem.t())
        .map(at)
        .fold(0.0f32, f32::max)
    };
    let girth = match kind.hang {
        Hang::Shoulders | Hang::Neck | Hang::Chest => {
            // Tops are cut with ease below the bust: the waist and belly decide the size only where they are
            // out of proportion with the bust.
            const EASE: f32 = 1.1;
            let body = enclosed(Lv::Bust, Lv::Underbust, Lv::Belly);
            at(Lv::Bust).max(at(Lv::Underbust)).max(body / EASE)
        }
        Hang::Waist => enclosed(Lv::Waist, Lv::Hip, Lv::Hip).max(at(Lv::Hip)),
        Hang::Leg => r(fig.leg[Lv::Thigh.i()], reference.leg[Lv::Thigh.i()]),
        Hang::Feet => r(fig.foot, reference.foot),
        Hang::Head => r(fig.head, reference.head),
        Hang::Hands => r(fig.hand, reference.hand),
        Hang::Throat => r(fig.neck, reference.neck),
    };
    let underbust = r(
        fig.girth[Lv::Underbust.i()],
        reference.girth[Lv::Underbust.i()],
    );
    // A cup holds `ml × cup` whatever the band (fit compares that with the breast's volume).
    let cup = r(fig.breast_ml, reference.breast_ml);
    Sized {
        girth: if kind.role == Role::Bra {
            underbust
        } else {
            girth
        },
        length: r(fig.height, reference.height),
        cup: cup.max(0.05),
    }
}

/// Rounds to the size steps clothes come in, with the error of buying them.
fn as_bought(s: Sized, rng: &mut Rng) -> Sized {
    let step = |v: f32, by: f32| ((v.ln() / (1.0 + by).ln()).round() * (1.0 + by).ln()).exp();
    let off = |rng: &mut Rng| match rng.unit() {
        x if x < 0.12 => -1.0,
        x if x > 0.85 => 1.0,
        _ => 0.0,
    };
    Sized {
        girth: step(s.girth, 0.045) * (1.0 + 0.045 * off(rng)),
        length: step(s.length, 0.03),
        cup: step(s.cup, 0.12) * (1.0 + 0.12 * off(rng) * 0.5),
    }
}

/// Makes a garment of `kind` sized for `fig`, in `container`, owned by `who`.
pub fn make(
    sim: &mut Sim,
    kind: Ent,
    who: Ent,
    fig: &Figure,
    container: Ent,
    rng: &mut Rng,
) -> Option<Ent> {
    let k = kind.view(&sim.world).try_cloned::<&Garment>()?;
    let reference = sim
        .try_res::<wear::Plans>()
        .and_then(|p| p.reference.get(&k.fits).cloned())
        .unwrap_or_else(|| std::rc::Rc::new(fig.clone()));
    let tube = kind.view(&sim.world).try_cloned::<&Tube>();
    let sized = as_bought(size_for(&k, tube.as_ref(), fig, &reference), rng);
    let palette = kind
        .view(&sim.world)
        .try_cloned::<&Palette>()
        .unwrap_or_default();
    let hue = rng.pick(&palette.colors).cloned().unwrap_or(Hue {
        name: "grey".into(),
        light: false,
    });
    let now = sim.now();
    let worn_in = rng.unit() * 0.35;
    let g: Ent = sim.world.entity().is_a(kind.0).into();
    g.view(&sim.world)
        .set(sized)
        .set(Look {
            color: hue.name,
            light: hue.light,
        })
        .set(Care {
            dirt: Level::new(rng.unit() * 0.15, 0.0, now, 0.0, 1.0),
            wet: Level::new(0.0, 0.0, now, 0.0, 1.0),
            wear: worn_in as f32,
            ..Default::default()
        })
        .set(Owner { who })
        .add(Generated::id());
    space::put_in(sim, g, container);
    Some(g)
}

fn age(sim: &Sim, who: Ent) -> f32 {
    life::born(sim, who)
        .map(|b| (sim.now() - b).as_hours_f64() as f32 / (24.0 * 365.25))
        .unwrap_or(30.0)
}

/// The figure a person's ordinary clothes were bought for: before a pregnancy, if they are pregnant.
fn bought_for(sim: &Sim, who: Ent) -> Option<Figure> {
    let now = wear::figure(sim, who)?;
    if now.belly_projection <= 20.0 {
        return Some(now);
    }
    let a = age(sim, who);
    let frame = worldsim_body::measure::frame(sim, who)?;
    if a < 20.0 {
        return Some(now);
    }
    Some(Figure::from_measurements(&frame.adult, a))
}

fn occasions_for(age: f32, rng: &mut Rng) -> Vec<(Occasion, u32)> {
    let mut v = vec![(Occasion::Day, 4), (Occasion::Sleep, 2)];
    if (4.5..18.5).contains(&age) {
        v.push((Occasion::School, 2));
    }
    if (18.0..67.0).contains(&age) && rng.unit() < 0.5 {
        v.push((Occasion::Work, 2));
    }
    if age >= 6.0 && rng.unit() < 0.45 {
        v.push((Occasion::Sport, 1));
    }
    if age >= 1.0 && rng.unit() < 0.4 {
        v.push((Occasion::Swim, 1));
    }
    if age >= 14.0 && rng.unit() < 0.35 {
        v.push((Occasion::Formal, 1));
    }
    if age >= 18.0 && rng.unit() < 0.15 {
        v.push((Occasion::Intimate, 1));
    }
    v
}

/// Templates fit for `who` on an occasion.
fn templates(
    sim: &Sim,
    plan: Ent,
    age: f32,
    occasion: Occasion,
    adult: bool,
    pregnant: bool,
) -> Vec<(Ent, Outfit)> {
    let all = &sim.res::<Outfits>().0;
    all.iter()
        .filter(|(_, o)| {
            o.occasion == occasion && o.plans.contains(&plan) && age >= o.min_age && age < o.max_age
        })
        .filter(|(_, o)| adult || o.occasion != Occasion::Intimate)
        .filter(|(_, o)| {
            let maternity = o.slots.iter().flatten().any(|k| {
                k.view(&sim.world)
                    .try_cloned::<&Garment>()
                    .is_some_and(|g| g.maternity)
            });
            !maternity || pregnant
        })
        .cloned()
        .collect()
}

fn pick_template<'a>(ts: &'a [(Ent, Outfit)], celsius: f32, rng: &mut Rng) -> Option<&'a Outfit> {
    let weight = |o: &Outfit| {
        o.weight
            * if celsius >= o.celsius.0 && celsius <= o.celsius.1 {
                3.0
            } else {
                0.4
            }
    };
    let total: f32 = ts.iter().map(|(_, o)| weight(o)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = rng.unit() as f32 * total;
    for (_, o) in ts {
        if x < weight(o) {
            return Some(o);
        }
        x -= weight(o);
    }
    ts.last().map(|(_, o)| o)
}

/// Garment kinds drawn from an outfit.
fn draw(sim: &Sim, o: &Outfit, adult: bool, rng: &mut Rng) -> Vec<Ent> {
    let mut out = Vec::new();
    for (i, slot) in o.slots.iter().enumerate() {
        if let Some((_, p)) = o.optional.iter().find(|(s, _)| *s == i)
            && rng.unit() < *p as f64
        {
            continue;
        }
        let allowed: Vec<Ent> = slot
            .iter()
            .copied()
            .filter(|k| {
                adult
                    || !k
                        .view(&sim.world)
                        .try_cloned::<&Garment>()
                        .is_some_and(|g| g.erotic)
            })
            .collect();
        if let Some(k) = rng.pick(&allowed) {
            out.push(*k);
        }
    }
    out
}

/// A wardrobe `who` keeps clothes in: one of theirs, or else the nearest one nobody owns, in their place or
/// in a private place they may use within a couple of exits (the rooms of their home).
pub fn wardrobe_for(sim: &Sim, who: Ent) -> Option<Ent> {
    let here = space::place_of(sim, who)?;
    let mut found = None;
    let mut seen = std::collections::HashSet::from([here]);
    let mut queue = std::collections::VecDeque::from([(here, 0)]);
    while let Some((p, hops)) = queue.pop_front() {
        for e in space::contents(sim, p) {
            if !e.view(&sim.world).has(Wardrobe::id()) {
                continue;
            }
            match owner(sim, e) {
                Some(o) if o == who => return Some(e),
                None if found.is_none() && access::permitted(sim, who, e) => found = Some(e),
                _ => {}
            }
        }
        if hops == 2 {
            continue;
        }
        for ex in space::exits(sim, p) {
            if seen.insert(ex.to)
                && crate::norms::dress_code(sim, ex.to).private
                && access::permitted(sim, who, ex.to)
            {
                queue.push_back((ex.to, hops + 1));
            }
        }
    }
    found
}

fn has_clothes(sim: &Sim, who: Ent) -> bool {
    who.view(&sim.world).has(Closet::id()) || !wear::worn(sim, who).is_empty()
}

/// Where `who` keeps their clothes.
pub fn closet(sim: &Sim, who: Ent) -> Option<Ent> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world)
        .try_cloned::<&Closet>()
        .and_then(|c| c.wardrobe)
        .filter(|w| sim.is_alive(*w))
}

fn sleeping_now(sim: &Sim) -> bool {
    let c = calendar::to_civil(sim.now());
    c.hour >= 22 || c.hour < 7
}

/// Gives `who` their clothes if they have none: wears one set, puts the rest away.
pub fn generate(sim: &mut Sim, who: Ent) {
    if !life::is_person(sim, who) || has_clothes(sim, who) {
        return;
    }
    let Some(plan) = wear::plan(sim, who) else {
        return;
    };
    let Some(fig_now) = wear::figure(sim, who) else {
        return;
    };
    let fig = bought_for(sim, who).unwrap_or_else(|| fig_now.clone());
    let a = age(sim, who);
    let adult = life::is_adult(sim, who);
    let pregnant = fig_now.belly_projection > 20.0;
    let mut rng = rng_for(sim, who, 1);
    let here = space::place_of(sim, who);
    let celsius = here.map(|p| usual_celsius(sim, p)).unwrap_or(21.0);
    // People of a population (refined into its place) carry only what they wear.
    let member = who.view(&sim.world).has(Member::id())
        || here.is_some_and(|p| {
            p.view(&sim.world)
                .has(worldsim_base::population::Populated::id())
        });
    let wardrobe = if member { None } else { wardrobe_for(sim, who) };

    let wear_now = if sleeping_now(sim) && !member {
        Occasion::Sleep
    } else {
        Occasion::Day
    };
    let mut wearing: Vec<Ent> = Vec::new();
    let occasions = if wardrobe.is_some() {
        occasions_for(a, &mut rng)
    } else {
        vec![(wear_now, 1)]
    };
    for (occasion, sets) in occasions {
        let ts = templates(sim, plan, a, occasion, adult, pregnant);
        for n in 0..sets {
            let Some(o) = pick_template(&ts, celsius, &mut rng) else {
                break;
            };
            let kinds = draw(sim, o, adult, &mut rng);
            let first = occasion == wear_now && n == 0 && wearing.is_empty();
            let dest = if first { who } else { wardrobe.unwrap_or(who) };
            if !first && wardrobe.is_none() {
                continue;
            }
            for k in kinds {
                let body = if k
                    .view(&sim.world)
                    .try_cloned::<&Garment>()
                    .is_some_and(|g| g.maternity)
                {
                    &fig_now
                } else {
                    &fig
                };
                if let Some(g) = make(sim, k, who, body, dest, &mut rng)
                    && first
                {
                    wearing.push(g);
                }
            }
        }
        if pregnant && occasion == Occasion::Day {
            let ts: Vec<_> = templates(sim, plan, a, Occasion::Day, adult, true)
                .into_iter()
                .filter(|(_, o)| {
                    o.slots.iter().flatten().any(|k| {
                        k.view(&sim.world)
                            .try_cloned::<&Garment>()
                            .is_some_and(|g| g.maternity)
                    })
                })
                .collect();
            if let (Some(o), Some(w)) = (pick_template(&ts, celsius, &mut rng), wardrobe) {
                for k in draw(sim, o, adult, &mut rng) {
                    make(sim, k, who, &fig_now, w, &mut rng);
                }
            }
        }
    }
    // Dress in the worn set, innermost first, as far as it goes on.
    wearing.sort_by_key(|g| wear::garment(sim, *g).map(|k| k.layer).unwrap_or(2));
    for g in wearing {
        if act::check_put_on(sim, who, who, g, Mode::Normal).is_ok() {
            act::dress(sim, who, g);
        } else if let Some(w) = wardrobe {
            space::put_in(sim, g, w);
        } else {
            // Nowhere to keep what does not go on.
            sim.delete(g);
        }
    }
    who.view(&sim.world).set(Closet { wardrobe });
    piercings(sim, who, a, adult);
    adornments(sim, who, a);
}

/// Piercings and the jewelry in them.
fn piercings(sim: &mut Sim, who: Ent, age: f32, adult: bool) {
    let mut rng = rng_for(sim, who, 2);
    let breasts = wear::figure(sim, who).is_some_and(|f| f.breast_ml > 150.0);
    let mut holes = Vec::new();
    let ears = if breasts { 0.7 } else { 0.18 };
    if age >= 6.0 && rng.unit() < ears {
        holes.push(Spot {
            part: "head".into(),
            feature: "ears".into(),
        });
    }
    if age >= 16.0 && rng.unit() < if breasts { 0.1 } else { 0.02 } {
        holes.push(Spot {
            part: "abdomen".into(),
            feature: "navel".into(),
        });
    }
    if adult && rng.unit() < 0.04 {
        holes.push(Spot {
            part: "left_breast".into(),
            feature: "nipple".into(),
        });
        holes.push(Spot {
            part: "right_breast".into(),
            feature: "nipple".into(),
        });
    }
    if adult && rng.unit() < 0.01 {
        holes.push(Spot {
            part: "genitals".into(),
            feature: "piercing".into(),
        });
    }
    if holes.is_empty() {
        return;
    }
    who.view(&sim.world).set(Piercings {
        holes: holes.clone(),
        ..Default::default()
    });
    let kinds = sim
        .try_res::<JewelryKinds>()
        .map(|j| j.0.clone())
        .unwrap_or_default();
    for hole in holes {
        if rng.unit() < 0.2 {
            continue;
        }
        let Some(k) = kinds
            .get(&hole.feature)
            .and_then(|ks| rng.pick(ks))
            .copied()
        else {
            continue;
        };
        let j: Ent = sim.world.entity().is_a(k.0).into();
        j.view(&sim.world).set(Owner { who }).add(Generated::id());
        space::put_in(sim, j, who);
        let through = act::covering_hole(sim, who, &hole);
        j.view(&sim.world).set(WornJewelry {
            by: who,
            at: hole,
            through,
        });
    }
    wear::refit(sim, who, wear::Cause::Themselves);
}

/// A person folded back into a population takes their invented clothes with them.
fn forget(sim: &mut Sim, who: Ent) {
    if !who.view(&sim.world).has(Member::id()) {
        return;
    }
    // Members carry everything they have: what they wear, and jewelry.
    let gone: Vec<Ent> = space::contents(sim, who)
        .into_iter()
        .filter(|g| g.view(&sim.world).has(Generated::id()) && owner(sim, *g) == Some(who))
        .collect();
    for g in gone {
        if let Some(w) = wear::worn_by(sim, g) {
            sim.cancel(w.drift_event);
        }
        sim.delete(g);
    }
}

pub(crate) fn ready(sim: &mut Sim) {
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    sim.insert_res(Seed(seed));
    let mut outfits = Vec::new();
    let mut jewels: HashMap<String, Vec<Ent>> = HashMap::new();
    let defs: Vec<(String, Ent)> = sim.defs.iter().map(|(n, e)| (n.to_string(), e)).collect();
    for (_, e) in defs {
        let v = e.view(&sim.world);
        if let Some(o) = v.try_cloned::<&Outfit>() {
            outfits.push((e, o));
        }
        if let Some(j) = v.try_cloned::<&Jewelry>() {
            for feature in j.features {
                jewels.entry(feature).or_default().push(e);
            }
        }
    }
    outfits.sort_by_key(|(e, _)| sim.defs.name_of(*e).map(str::to_string));
    for v in jewels.values_mut() {
        v.sort_by_key(|e| sim.defs.name_of(*e).map(str::to_string));
    }
    sim.insert_res(Outfits(outfits));
    sim.insert_res(JewelryKinds(jewels));
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Outfits::default());
    sim.insert_res(JewelryKinds::default());
    sim.subscribe::<Leaving>(|sim, l| forget(sim, l.who));
}

/// A place's usual air temperature, without the time of day, so that what people are given does not
/// depend on the hour they appear.
fn usual_celsius(sim: &Sim, place: Ent) -> f32 {
    let mut cur = Some(place);
    for _ in 0..16 {
        let Some(p) = cur else { break };
        if let Some(a) = p.view(&sim.world).try_cloned::<&Ambient>() {
            return a.celsius;
        }
        cur = space::container(sim, p);
    }
    21.0
}

/// Rings, necklaces, bracelets and anklets someone wears every day, sized to fit them.
fn adornments(sim: &mut Sim, who: Ent, age: f32) {
    if age < 14.0 {
        return;
    }
    let mut rng = rng_for(sim, who, 3);
    let breasts = wear::figure(sim, who).is_some_and(|f| f.breast_ml > 150.0);
    let mut kinds: Vec<&str> = Vec::new();
    if age >= 24.0 && rng.unit() < 0.45 {
        kinds.push("clothing:jewelry/wedding_band");
        if breasts && rng.unit() < 0.5 {
            kinds.push("clothing:jewelry/engagement_ring");
        }
    }
    let p = |b: f64, n: f64| if breasts { b } else { n };
    for (kind, chance) in [
        ("clothing:jewelry/silver_ring", p(0.2, 0.06)),
        ("clothing:jewelry/signet_ring", p(0.01, 0.05)),
        ("clothing:jewelry/thumb_ring", p(0.04, 0.01)),
        ("clothing:jewelry/pendant_necklace", p(0.3, 0.05)),
        ("clothing:jewelry/chain_necklace", p(0.06, 0.08)),
        ("clothing:jewelry/choker", p(0.04, 0.0)),
        ("clothing:jewelry/chain_bracelet", p(0.15, 0.05)),
        ("clothing:jewelry/bangle", p(0.08, 0.0)),
        ("clothing:jewelry/anklet", p(0.05, 0.0)),
    ] {
        if rng.unit() < chance {
            kinds.push(kind);
        }
    }
    for kind in kinds {
        let Some(k) = sim.def(kind) else { continue };
        let Some(spec) = k.view(&sim.world).try_cloned::<&Jewelry>() else {
            continue;
        };
        let j: Ent = sim.world.entity().is_a(k.0).into();
        j.view(&sim.world).set(Owner { who }).add(Generated::id());
        space::put_in(sim, j, who);
        let Some(spot) = jewelry::spots_for(sim, who, j, None).into_iter().next() else {
            sim.delete(j);
            continue;
        };
        // Made to fit: a ring just over the knuckle, a bangle just over the hand, a chain with some slack.
        if let Some(girth) = jewelry::girth_at(sim, who, &spot)
            && spec.inner_mm > 0.0
        {
            let want = match spec.kind {
                JewelryKind::Band => girth * 1.08 * (1.0 + 0.03 * rng.unit() as f32),
                JewelryKind::Bangle => girth * (1.3 + 0.2 * rng.unit() as f32),
                _ => (girth + 20.0).max(spec.inner_mm),
            };
            j.view(&sim.world).set(Sized {
                girth: want / spec.inner_mm,
                ..Default::default()
            });
        }
        if jewelry::check_on(sim, who, who, j, Some(&spot), false).is_ok() {
            jewelry::put_on(sim, who, who, j, spot);
        } else {
            sim.delete(j);
        }
    }
}
