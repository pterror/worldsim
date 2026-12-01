//! The body's side of carrying: hands an injury leaves unable to hold, and what fits in a body cavity.
//!
//! Base carries things inside a body ([`worldsim_base::carry::How::Inside`]) in a part with a
//! `base:Cavity`; how much goes in is judged here from the body. A cavity has an opening, the widest a thing
//! can be to pass it now, and a depth, from measurements: the mouth from the size of the head; the vagina
//! and the anus from the size of the body, opening and lengthening with arousal ([`crate::sex`]), and the
//! vagina wider after vaginal births. A thing fits if its thickness and its girth pass the opening, its
//! length is not far beyond the depth, and what is already inside leaves room for it.
//!
//! While inside: something in the mouth stops speaking, eating and drinking; something bulky in the vagina
//! or anus is uncomfortable (pain in [`crate::Condition`]) and makes walking awkward, and slips out in time
//! when it is wide for the cavity at rest or longer than it is deep (an event drawn when it goes in).

use crate::{Condition, getter, refresh, sex};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionCompleted, ActionRequest};
use worldsim_base::carry::{self, Carried, How, Side};
use worldsim_base::{Refusal, life, space};
use worldsim_engine::{Ent, EventId, Sim};

/// A cavity's size now, in mm and ml.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// The widest a thing can be to pass the opening now.
    pub opening_mm: f64,
    /// The opening at rest, without arousal.
    pub rest_mm: f64,
    pub depth_mm: f64,
    pub capacity_ml: f64,
}

/// The size of `who`'s cavity at `feature`, if they have one there.
pub fn size(sim: &Sim, who: Ent, feature: &str) -> Option<Size> {
    let m = crate::measure::measurements(sim, who)?;
    let hs = (m.height_mm as f64 / 1640.0).clamp(0.3, 1.3);
    let arousal = sex::sexuality(sim, who)
        .map(|s| s.arousal.at(sim.now()).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    // The canal widens past its opening.
    let tube =
        |open: f64, depth: f64| std::f64::consts::FRAC_PI_4 * (1.4 * open).powi(2) * depth / 1000.0;
    match feature {
        "mouth" => {
            let s = (m.head_mm as f64 / 560.0) * hs.powf(0.3);
            Some(Size {
                opening_mm: 48.0 * s,
                rest_mm: 48.0 * s,
                depth_mm: 85.0 * s,
                capacity_ml: 70.0 * s.powi(3),
            })
        }
        "vagina" => {
            let births = crate::repro::obstetric(sim, who).map_or(0, |o| o.births.min(4));
            let rest = 22.0 * hs + 3.0 * births as f64;
            let open = rest * (1.0 + 0.8 * arousal);
            let depth = (85.0 + 40.0 * arousal) * hs;
            Some(Size {
                opening_mm: open,
                rest_mm: rest,
                depth_mm: depth,
                capacity_ml: tube(open, depth),
            })
        }
        "anus" => {
            let rest = 15.0 * hs;
            let open = rest * (1.0 + 1.2 * arousal);
            let depth = 150.0 * hs;
            Some(Size {
                opening_mm: open,
                rest_mm: rest,
                depth_mm: depth,
                capacity_ml: tube(open, depth),
            })
        }
        _ => None,
    }
}

/// How wide a thing of these dims is to an opening that stretches round it: its girth as a diameter.
fn girth_mm(d: [i32; 3]) -> f64 {
    (d[0] + d[1]) as f64 / 2.0
}

fn ml(sim: &Sim, e: Ent) -> f64 {
    carry::bulk_ul(sim, e) as f64 / 1000.0
}

/// Whether `item` would go into `who`'s cavity at `part` now.
pub fn fits(sim: &Sim, who: Ent, part: Ent, feature: &str, item: Ent) -> Result<(), Refusal> {
    let name = || life::display_name(sim, item);
    let Some(s) = size(sim, who, feature) else {
        return Err(Refusal::new("body:no_cavity", feature.to_string()));
    };
    let d = carry::dims(sim, item);
    if d[0] as f64 > s.opening_mm || girth_mm(d) > s.opening_mm || d[1] as f64 > 1.4 * s.opening_mm
    {
        return Err(Refusal::new("body:too_big", name()));
    }
    if d[2] as f64 > 1.5 * s.depth_mm {
        return Err(Refusal::new("body:too_long", name()));
    }
    let used: f64 = carry::inside(sim, who, part)
        .into_iter()
        .filter(|e| *e != item)
        .map(|e| ml(sim, e))
        .sum();
    if used + ml(sim, item) > s.capacity_ml {
        return Err(Refusal::new("body:too_full", feature.to_string()));
    }
    Ok(())
}

/// Whether `a` and `b` are having sex together: a cavity of someone else's body is theirs to offer.
fn together(sim: &Sim, a: Ent, b: Ent) -> bool {
    let partners = |x: Ent, y: Ent| sex::session(sim, x).is_some_and(|s| s.partners.contains(&y));
    let engaged = |x: Ent, y: Ent| sex::engaged(sim, x).is_some_and(|e| e.with == y);
    partners(a, b) || partners(b, a) || engaged(a, b) || engaged(b, a)
}

/// What is in `who`'s cavities, each with its feature.
fn lodged(sim: &Sim, who: Ent) -> Vec<(Ent, Carried)> {
    carry::held(sim, who)
        .into_iter()
        .filter(|(_, c)| c.how == How::Inside)
        .collect()
}

/// Whether a request needs the mouth free: speaking, eating, taking something by mouth.
fn by_mouth(sim: &Sim, req: &ActionRequest) -> bool {
    matches!(req.action.as_str(), "base:speak" | "body:consume")
        || crate::ingest::eats(sim, &req.action)
}

fn constraint(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    if by_mouth(sim, req) {
        let full = lodged(sim, actor)
            .into_iter()
            .any(|(e, c)| c.feature == "mouth" && !req.targets.contains(&e));
        if full {
            return Err(Refusal::new(
                "body:mouth_full",
                life::display_name(sim, actor),
            ));
        }
    }
    if req.action != "base:put" {
        return Ok(());
    }
    let (Some(&item), Some(&into)) = (req.targets.first(), req.targets.get(1)) else {
        return Ok(());
    };
    let Some((owner, cav)) = carry::cavity_of(sim, into) else {
        return Ok(());
    };
    if owner != actor {
        let awake = crate::condition(sim, owner).is_none_or(|c| c.conscious);
        if !awake || !together(sim, actor, owner) {
            return Err(Refusal::new(
                "body:no_consent",
                life::display_name(sim, owner),
            ));
        }
    }
    fits(sim, owner, into, &cav.feature, item)
}

/// How bulky a thing inside is for its cavity at rest: 0 for what sits unnoticed, more as it stretches.
fn bulk(sim: &Sim, who: Ent, item: Ent, feature: &str) -> f64 {
    if feature == "mouth" {
        return 0.0;
    }
    let Some(s) = size(sim, who, feature) else {
        return 0.0;
    };
    let d = carry::dims(sim, item);
    let wide = (girth_mm(d) / s.rest_mm - 0.6).max(0.0);
    let long = (d[2] as f64 / (s.depth_mm * 0.8) - 1.0).max(0.0);
    (wide + 0.5 * long).min(2.0)
}

/// Discomfort from what is inside.
pub(crate) fn contribute(sim: &Sim, who: Ent, c: &mut Condition) {
    let total: f64 = lodged(sim, who)
        .into_iter()
        .map(|(e, k)| bulk(sim, who, e, &k.feature))
        .filter(|b| *b > 0.0)
        .map(|b| 0.04 + 0.1 * b)
        .sum();
    if total > 0.0 {
        c.add_pain(total.min(0.3) as f32);
        c.raise("discomfort", total.min(1.0) as f32);
    }
}

fn pace(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    if req.action != "base:go" || !life::is_person(sim, actor) {
        return 1.0;
    }
    let b: f64 = lodged(sim, actor)
        .into_iter()
        .map(|(e, k)| bulk(sim, actor, e, &k.feature))
        .sum();
    1.0 + (0.15 * b).min(0.5)
}

/// A slip-out due for a thing inside a body. On the thing.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Lodged {
    pub event: EventId,
}

getter!(pub fn lodged_event -> Lodged);

/// Something slipped out of a body cavity.
#[derive(Serialize, Clone, Debug)]
pub struct SlippedOut {
    pub who: Ent,
    pub item: Ent,
    pub feature: String,
}

struct SlipKind(worldsim_engine::EventKind);

/// Draws when `item`, just put inside `who`, slips out: a hazard per hour from how wide it is for the cavity
/// at rest and how far it is longer than deep.
fn schedule_slip(sim: &mut Sim, who: Ent, item: Ent, feature: &str) {
    if let Some(l) = lodged_event(sim, item) {
        sim.cancel(l.event);
    }
    let Some(s) = size(sim, who, feature) else {
        return;
    };
    if feature == "mouth" {
        return;
    }
    let d = carry::dims(sim, item);
    let per_hour = 0.4 * (girth_mm(d) / s.rest_mm - 0.8).max(0.0)
        + 0.3 * (d[2] as f64 / s.depth_mm - 1.0).max(0.0);
    if per_hour <= 0.0 {
        item.view(&sim.world).remove(Lodged::id());
        return;
    }
    let u = crate::rng(sim).unit().max(1e-12);
    let hours = (-u.ln() / per_hour).min(24.0 * 7.0);
    let kind = sim.res::<SlipKind>().0;
    let event = sim.schedule_in(crate::from_hours(hours), kind, item.0, 0);
    item.view(&sim.world).set(Lodged { event });
}

fn slip(sim: &mut Sim, item: Ent, id: EventId) {
    if lodged_event(sim, item).is_none_or(|l| l.event != id) {
        return;
    }
    item.view(&sim.world).remove(Lodged::id());
    let Some(c) = carry::carried(sim, item).filter(|c| c.how == How::Inside) else {
        return;
    };
    let Some(who) = space::container(sim, item) else {
        return;
    };
    let Some(here) = space::place_of(sim, who) else {
        return;
    };
    space::put_in(sim, item, here);
    sim.emit(SlippedOut {
        who,
        item,
        feature: c.feature,
    });
    refresh(sim, who);
    agency::wake(sim, who);
}

/// What someone was holding in a hand that can no longer hold falls.
fn drop_from_unusable(sim: &mut Sim, who: Ent) {
    let Some(here) = space::place_of(sim, who) else {
        return;
    };
    for (e, c) in carry::held(sim, who) {
        let sides: &[Side] = match c.how {
            How::Left => &[Side::Left],
            How::Right => &[Side::Right],
            How::Both | How::Arms => &[Side::Left, Side::Right],
            _ => &[],
        };
        if sides.iter().any(|s| !carry::hand_usable(sim, who, *s)) {
            space::put_in(sim, e, here);
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Lodged>("body:Lodged")?;
    sim.observable::<SlippedOut>("body:SlippedOut")?;
    let kind = sim.on_event("body:slip", |sim, ev| slip(sim, Ent(ev.subject), ev.id))?;
    sim.insert_res(SlipKind(kind));
    agency::add_constraint(sim, constraint);
    agency::add_pace(sim, pace);
    sim.subscribe::<ActionCompleted>(|sim, s| {
        if !matches!(
            s.request.action.as_str(),
            "base:put" | "base:take" | "base:drop" | "base:hold"
        ) {
            return;
        }
        let mut owners = vec![s.actor];
        if let (Some(&item), Some(&into)) = (s.request.targets.first(), s.request.targets.get(1))
            && let Some((owner, cav)) = carry::cavity_of(sim, into)
        {
            owners.push(owner);
            schedule_slip(sim, owner, item, &cav.feature);
        }
        owners.dedup();
        for o in owners {
            refresh(sim, o);
        }
    });
    sim.subscribe::<crate::injury::Injured>(|sim, i| drop_from_unusable(sim, i.who));
    for (action, hands) in [
        ("body:tend", 2.0),
        ("body:strike", 1.0),
        ("body:sex", 1.0),
        ("body:consume", 1.0),
        ("body:pee", 1.0),
        ("body:poop", 1.0),
        ("body:wash", 2.0),
        ("body:use_menstrual_product", 2.0),
        ("body:shave", 2.0),
        ("body:cut_hair", 2.0),
        ("body:dye_hair", 2.0),
        ("body:do_hair", 2.0),
        ("body:brush_teeth", 1.0),
        ("body:tattoo", 2.0),
    ] {
        carry::set_hands(sim, action, hands);
    }
    Ok(())
}
