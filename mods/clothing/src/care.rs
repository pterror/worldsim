//! Garment condition: dirt, wetness, wear and damage, and laundry.
//!
//! Dirt and wetness are lazy [`Level`]s whose rates change only when something changes (put on, taken
//! off, the wearer starts walking, a garment is hung up), so nothing ticks. Dirt rises while worn, fastest
//! next to the skin and when active or sweating. Wetness falls at a rate set by the fabric, the air and
//! whether the garment is spread out, worn (body heat) or in a heap.
//!
//! Washing cleans, wets, wears and may shrink; a machine runs on by itself once started, and what is in
//! it cannot be taken out until it finishes. Wear accumulates from washing and from wearing under strain,
//! and a garment worn through gets holes where its kind wears first. Spills and body fluids reported by the
//! body area soil what covers that part and can stain.

use crate::kind::*;
use crate::posture::Pose;
use crate::wear::{self, Cause};
use flecs_ecs::prelude::*;
use serde::Serialize;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::quantity::Level;
use worldsim_base::{Refusal, WorldRng, life, space};
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// Dirt per hour for a garment worn next to the skin, sitting still.
const DIRT_SKIN_PER_HOUR: f64 = 0.04;
const DIRT_OUTER_PER_HOUR: f64 = 0.012;
/// Dirt at which a garment counts as needing a wash.
pub const DIRTY: f64 = 0.6;
/// Wetness below which a garment counts as dry.
pub const DRY: f64 = 0.05;

pub(crate) struct CycleKind(pub EventKind);

/// A garment finished a wash or dry cycle.
#[derive(Serialize, Clone, Debug)]
pub struct Laundered {
    pub machine: Ent,
    pub garments: Vec<Ent>,
    pub washed: bool,
    pub at: Time,
}

pub fn care(sim: &Sim, g: Ent) -> Care {
    if !sim.is_alive(g) {
        return Care::default();
    }
    g.view(&sim.world).try_cloned::<&Care>().unwrap_or_default()
}

pub fn dirt(sim: &Sim, g: Ent) -> f64 {
    care(sim, g).dirt.at(sim.now())
}

pub fn wetness(sim: &Sim, g: Ent) -> f64 {
    care(sim, g).wet.at(sim.now())
}

pub fn is_clean(sim: &Sim, g: Ent) -> bool {
    dirt(sim, g) < DIRTY && wetness(sim, g) < 0.3
}

/// How much what `who` wears smells, 0 to 1. Clothes next to the skin take up sweat and whatever soiled
/// them; outer layers smell less.
pub fn odor(sim: &Sim, who: Ent) -> f32 {
    let Some(fit) = wear::fit_of(sim, who) else {
        return 0.0;
    };
    let now = sim.now();
    fit.placed
        .iter()
        .map(|p| {
            let d = care(sim, p.garment).dirt.at(now) as f32;
            (if p.layer <= 2 { 0.7 } else { 0.35 }) * d * d
        })
        .fold(0.0, f32::max)
}

fn write(sim: &Sim, g: Ent, c: Care) {
    g.view(&sim.world).set(c);
}

/// Drying per hour at `celsius`, as a fraction of the fabric's 20 °C rate.
fn air_factor(celsius: f32) -> f64 {
    (((celsius - 5.0) / 15.0) as f64).clamp(0.2, 2.0)
}

/// Sets the dirt and drying rates of a garment for where it is and how it is worn.
pub fn update_rates(sim: &Sim, g: Ent) {
    if !wear::is_garment(sim, g) {
        return;
    }
    let now = sim.now();
    let mut c = care(sim, g);
    let fabric = wear::fabric(sim, g).unwrap_or_default();
    let dry_hours = fabric.dry_hours.max(0.5) as f64;
    let place = space::place_of(sim, g);
    let air = place
        .map(|p| crate::warmth::ambient_c(sim, p))
        .unwrap_or(20.0);
    let worn = wear::worn_by(sim, g);
    let in_machine = space::container(sim, g).is_some_and(|m| {
        m.view(&sim.world).has(Washer::id()) || m.view(&sim.world).has(Dryer::id())
    });
    let dry_rate = if in_machine {
        0.0
    } else if worn.is_some() {
        1.5 / dry_hours
    } else if c.spread {
        air_factor(air) / dry_hours
    } else {
        0.3 * air_factor(air) / dry_hours
    };
    c.wet.set_rate(now, -dry_rate);
    c.wet.min = 0.0;
    c.wet.max = 1.0;
    if worn.is_none() {
        c.dirt.set_rate(now, 0.0);
    }
    c.dirt.max = 1.0;
    write(sim, g, c);
}

/// Sets a worn garment's rates from its layer and the wearer's pose and warmth.
pub fn wearing_rates(sim: &Sim, g: Ent, layer: u8, pose: Pose) {
    update_rates(sim, g);
    let Some(w) = wear::worn_by(sim, g) else {
        return;
    };
    let now = sim.now();
    let mut c = care(sim, g);
    let base = if layer <= 2 {
        DIRT_SKIN_PER_HOUR
    } else {
        DIRT_OUTER_PER_HOUR
    };
    let motion = match pose.motion {
        crate::posture::Motion::Still => 1.0,
        crate::posture::Motion::Walking => 1.6,
        crate::posture::Motion::Active => 2.5,
    };
    let sweat = crate::warmth::warmth(sim, w.by)
        .map(|s| if s > 0.6 { 1.8 } else { 1.0 })
        .unwrap_or(1.0);
    c.dirt.set_rate(now, base * motion * sweat);
    c.dirt.max = 1.0;
    write(sim, g, c);
}

/// Adds dirt (and wetness) to a garment, as from a spill.
pub fn soil(sim: &mut Sim, g: Ent, dirt: f64, wet: f64, stain: Option<&str>) {
    let now = sim.now();
    let mut c = care(sim, g);
    c.dirt.add(now, dirt);
    c.wet.add(now, wet);
    if let Some(what) = stain {
        let (face, at) = (crate::figure::Face::FrontLeft, crate::figure::Lv::Belly);
        if !c
            .damage
            .iter()
            .any(|d| d.kind == DamageKind::Stain && d.what == what)
        {
            c.damage.push(Damage {
                kind: DamageKind::Stain,
                face,
                at,
                size_mm: 40.0,
                what: what.to_string(),
            });
        }
    }
    write(sim, g, c);
}

/// Wets everything someone wears (rain, a swim, a bucket of water) by `amount` (0..1).
pub fn wet_through(sim: &mut Sim, who: Ent, amount: f64) {
    for g in wear::worn(sim, who) {
        soil(sim, g, 0.0, amount, None);
        update_rates(sim, g);
    }
    wear::refit(sim, who, Cause::Garment);
}

/// The worn garments covering a body part (by part key), innermost first.
pub fn covering(sim: &Sim, who: Ent, part: &str) -> Vec<Ent> {
    let Some(fit) = wear::fit_of(sim, who) else {
        return Vec::new();
    };
    let Some(app) = wear::appearance(sim, who) else {
        return Vec::new();
    };
    let exposed: Vec<&str> = app
        .shown
        .iter()
        .filter(|s| s.bare > 0.9)
        .map(|s| s.part.as_str())
        .collect();
    if exposed.contains(&part) {
        return Vec::new();
    }
    let trunk = |r: Role| {
        !matches!(
            r,
            Role::Footwear | Role::Headwear | Role::Handwear | Role::Neckwear
        )
    };
    let lower =
        part.contains("thigh") || part.contains("leg") || part == "pelvis" || part == "genitals";
    let upper = part.contains("breast")
        || part == "torso"
        || part.contains("shoulder")
        || part.contains("arm");
    fit.placed
        .iter()
        .filter(|p| trunk(p.role))
        .filter(|p| {
            let covers_upper = matches!(
                p.role,
                Role::Top
                    | Role::Bra
                    | Role::Dress
                    | Role::Body
                    | Role::Outer
                    | Role::Undershirt
                    | Role::Sleepwear
            );
            let covers_lower = matches!(
                p.role,
                Role::Bottom
                    | Role::Underpants
                    | Role::Dress
                    | Role::Body
                    | Role::Legwear
                    | Role::Nappy
                    | Role::Sleepwear
            );
            (upper && covers_upper) || (lower && covers_lower) || (!upper && !lower)
        })
        .map(|p| p.garment)
        .collect()
}

fn on_soiled(sim: &mut Sim, s: &worldsim_body::Soiled) {
    let garments = match &s.part {
        Some(part) => covering(sim, s.who, part),
        None => wear::fit_of(sim, s.who)
            .map(|f| {
                f.placed
                    .iter()
                    .filter(|p| p.layer <= 2)
                    .map(|p| p.garment)
                    .collect()
            })
            .unwrap_or_default(),
    };
    let Some(first) = garments.first().copied() else {
        return;
    };
    let stain = matches!(
        s.what.as_str(),
        "blood" | "menstrual_blood" | "vomit" | "feces" | "breast_milk"
    );
    let ml = s.amount_ml as f64;
    // The layer next to the body takes most; a lot soaks through to the next.
    let wet = (ml / 150.0).min(1.0);
    let dirt = if s.what == "sweat" {
        (ml / 400.0).min(0.5)
    } else {
        (ml / 50.0).min(1.0)
    };
    soil(sim, first, dirt, wet, stain.then_some(s.what.as_str()));
    if ml > 100.0 {
        for g in garments.iter().skip(1).take(1) {
            soil(
                sim,
                *g,
                dirt * 0.5,
                wet * 0.5,
                stain.then_some(s.what.as_str()),
            );
        }
    }
    if wet > 0.3 {
        wear::refit(sim, s.who, Cause::Garment);
    }
}

/// Where a garment of this role wears through first.
fn wears_at(role: Role) -> (crate::figure::Face, crate::figure::Lv) {
    use crate::figure::{Face, Lv};
    match role {
        Role::Bottom | Role::Legwear => (Face::FrontLeft, Lv::Knee),
        Role::Underpants | Role::Nappy | Role::Body => (Face::FrontLeft, Lv::Crotch),
        Role::Footwear => (Face::FrontLeft, Lv::Floor),
        _ => (Face::Left, Lv::Armpit),
    }
}

/// Adds wear; a garment worn through gets a hole where it wears first.
pub fn add_wear(sim: &mut Sim, g: Ent, amount: f32) {
    let mut c = care(sim, g);
    let before = c.wear;
    c.wear += amount;
    let role = wear::garment(sim, g).map(|g| g.role).unwrap_or_default();
    if before < 1.0 && c.wear >= 1.0 {
        let (face, at) = wears_at(role);
        c.damage.push(Damage {
            kind: DamageKind::Spot,
            face,
            at,
            size_mm: 25.0,
            what: String::new(),
        });
    }
    write(sim, g, c);
}

fn washing(sim: &mut Sim, g: Ent, temp: Wash, hand: bool) {
    let now = sim.now();
    let fabric = wear::fabric(sim, g).unwrap_or_default();
    let mut c = care(sim, g);
    c.dirt = Level::new(if hand { 0.05 } else { 0.0 }, 0.0, now, 0.0, 1.0);
    c.wet = Level::new(if hand { 0.9 } else { 0.6 }, 0.0, now, 0.0, 1.0);
    c.spread = false;
    let temp_k = match temp {
        Wash::Cold => 0.7,
        Wash::Warm => 1.0,
        Wash::Hot => 1.4,
    };
    let rng = &mut sim.res_mut::<WorldRng>().0;
    c.damage
        .retain(|d| d.kind != DamageKind::Stain || rng.unit() > 0.5 * temp_k);
    // Elastic recovers some of its stretch in the wash.
    if fabric.recovery >= Grade::Good {
        c.set *= 0.8;
    }
    write(sim, g, c);
    let wear = fabric.wear_per_wash * temp_k as f32 * if hand { 0.5 } else { 1.0 };
    add_wear(sim, g, wear);
    if temp == Wash::Hot && !hand {
        shrink(sim, g, fabric.shrink_hot);
    }
}

fn shrink(sim: &Sim, g: Ent, by: f32) {
    if by <= 0.0 {
        return;
    }
    let mut s = g
        .view(&sim.world)
        .try_cloned::<&Sized>()
        .unwrap_or_default();
    s.girth *= 1.0 - by;
    s.length *= 1.0 - 0.8 * by;
    g.view(&sim.world).set(s);
}

fn machine_contents(sim: &Sim, m: Ent) -> Vec<Ent> {
    space::contents(sim, m)
        .into_iter()
        .filter(|g| wear::is_garment(sim, *g))
        .collect()
}

fn on_cycle(sim: &mut Sim, m: Ent, id: EventId) {
    let Some(cycle) = (sim.is_alive(m))
        .then(|| m.view(&sim.world).try_cloned::<&Cycle>())
        .flatten()
    else {
        return;
    };
    if cycle.event != id {
        return;
    }
    m.view(&sim.world).remove(Cycle::id());
    let garments = machine_contents(sim, m);
    let now = sim.now();
    match cycle.wash {
        Some(t) => {
            for g in &garments {
                washing(sim, *g, t, false);
            }
        }
        None => {
            for g in &garments {
                let fabric = wear::fabric(sim, *g).unwrap_or_default();
                let mut c = care(sim, *g);
                c.wet = Level::new(0.0, 0.0, now, 0.0, 1.0);
                write(sim, *g, c);
                add_wear(sim, *g, fabric.wear_per_wash * 0.5);
                shrink(sim, *g, fabric.shrink_hot * 0.7);
            }
        }
    }
    for g in &garments {
        update_rates(sim, *g);
    }
    sim.emit(Laundered {
        machine: m,
        garments,
        washed: cycle.wash.is_some(),
        at: now,
    });
}

fn running(sim: &Sim, m: Ent) -> bool {
    m.view(&sim.world)
        .try_cloned::<&Cycle>()
        .is_some_and(|c| c.ends > sim.now())
}

pub fn reachable(sim: &Sim, actor: Ent, item: Ent) -> bool {
    if !sim.is_alive(item) {
        return false;
    }
    if space::is_within(sim, item, actor) {
        return true;
    }
    if space::place_of(sim, item) != space::place_of(sim, actor) {
        return false;
    }
    let mut c = space::container(sim, item);
    while let Some(h) = c {
        if h.view(&sim.world).has(space::Place::id()) {
            return true;
        }
        if life::is_person(sim, h) {
            return false;
        }
        c = space::container(sim, h);
    }
    true
}

/// Things in reach of `actor` (carried, or in their place, not held by someone else) that `keep` accepts.
pub fn in_reach(sim: &Sim, actor: Ent, keep: impl Fn(Ent) -> bool) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut stack = vec![actor];
    if let Some(here) = space::place_of(sim, actor) {
        stack.push(here);
    }
    let mut depth = 0;
    while let Some(c) = stack.pop() {
        depth += 1;
        if depth > 4096 {
            break;
        }
        for e in space::contents(sim, c) {
            if life::is_person(sim, e) && e != actor {
                continue;
            }
            if e != actor && keep(e) {
                out.push(e);
            }
            if !e.view(&sim.world).has(space::Place::id())
                && (e == actor || !life::is_person(sim, e))
            {
                stack.push(e);
            }
        }
    }
    out
}

fn garments_from(sim: &Sim, req: &ActionRequest) -> Vec<Ent> {
    req.targets
        .iter()
        .copied()
        .filter(|g| wear::is_garment(sim, *g))
        .collect()
}

fn not_worn(sim: &Sim, g: Ent) -> Result<(), Refusal> {
    if wear::worn_by(sim, g).is_some() {
        return Err(Refusal::new(
            "clothing:being_worn",
            life::display_name(sim, g),
        ));
    }
    Ok(())
}

fn first_with<T: ComponentId>(sim: &Sim, req: &ActionRequest) -> Option<Ent> {
    req.targets
        .iter()
        .copied()
        .find(|e| sim.is_alive(*e) && e.view(&sim.world).has(T::id()))
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    let kind = sim.on_event("clothing:cycle", |sim, ev| {
        on_cycle(sim, Ent(ev.subject), ev.id)
    })?;
    sim.insert_res(CycleKind(kind));
    sim.observable::<Laundered>("clothing:Laundered")?;
    sim.subscribe::<worldsim_body::Soiled>(on_soiled);
    worldsim_body::basics::add_odor_source(sim, odor);

    // A running machine keeps its door shut.
    agency::add_constraint(sim, |sim, _, req| {
        if !matches!(
            req.action.as_str(),
            "base:take"
                | "clothing:put_away"
                | "clothing:hang"
                | "clothing:put_on"
                | "clothing:dry"
        ) {
            return Ok(());
        }
        for t in &req.targets {
            if let Some(m) = space::container(sim, *t)
                && running(sim, m)
            {
                return Err(Refusal::new(
                    "clothing:machine_running",
                    life::display_name(sim, m),
                ));
            }
        }
        Ok(())
    });

    let garments_slot = || Slot::object("garments", &["clothing:Garment"]).many();
    agency::define(
        sim,
        ActionDef::new("clothing:wash")
            .form(
                Form::new()
                    .object("machine", &["clothing:Washer"])
                    .slot(garments_slot().optional())
                    .param(
                        "temperature",
                        ParamKind::Choice {
                            options: vec!["cold".into(), "warm".into(), "hot".into()],
                        },
                        true,
                    ),
            )
            .validate(|sim, actor, req| {
                let m = first_with::<Washer>(sim, req)
                    .ok_or_else(|| Refusal::new("base:bad_request", "expects a washing machine"))?;
                if !reachable(sim, actor, m) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, m),
                    ));
                }
                if running(sim, m) {
                    return Err(Refusal::new(
                        "clothing:machine_running",
                        life::display_name(sim, m),
                    ));
                }
                for g in garments_from(sim, req) {
                    not_worn(sim, g)?;
                    if !reachable(sim, actor, g) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, g),
                        ));
                    }
                }
                if garments_from(sim, req).is_empty() && machine_contents(sim, m).is_empty() {
                    return Err(Refusal::new(
                        "clothing:nothing_to_wash",
                        life::display_name(sim, m),
                    ));
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                Duration::from_secs_f64(60.0 + 8.0 * garments_from(sim, req).len() as f64)
            })
            .effect(|sim, _, req, _| {
                let m = first_with::<Washer>(sim, req).expect("validated");
                for g in garments_from(sim, req) {
                    space::put_in(sim, g, m);
                }
                let temp = match req.params.get("temperature").and_then(|v| v.as_str()) {
                    Some("cold") => Wash::Cold,
                    Some("hot") => Wash::Hot,
                    _ => Wash::Warm,
                };
                let minutes = m
                    .view(&sim.world)
                    .try_cloned::<&Washer>()
                    .map(|w| w.minutes)
                    .unwrap_or(60.0);
                start(sim, m, Some(temp), minutes);
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:dry")
            .form(
                Form::new()
                    .object("dryer or rack", &["clothing:Dryer", "clothing:Rack"])
                    .slot(garments_slot().optional()),
            )
            .validate(|sim, actor, req| {
                let m = first_with::<Dryer>(sim, req)
                    .or_else(|| first_with::<Rack>(sim, req))
                    .ok_or_else(|| Refusal::new("base:bad_request", "expects a dryer or a rack"))?;
                if !reachable(sim, actor, m) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, m),
                    ));
                }
                if running(sim, m) {
                    return Err(Refusal::new(
                        "clothing:machine_running",
                        life::display_name(sim, m),
                    ));
                }
                for g in garments_from(sim, req) {
                    not_worn(sim, g)?;
                    if !reachable(sim, actor, g) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, g),
                        ));
                    }
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                Duration::from_secs_f64(40.0 + 15.0 * garments_from(sim, req).len() as f64)
            })
            .effect(|sim, _, req, _| {
                let garments = garments_from(sim, req);
                if let Some(d) = first_with::<Dryer>(sim, req) {
                    for g in &garments {
                        space::put_in(sim, *g, d);
                    }
                    let minutes = d
                        .view(&sim.world)
                        .try_cloned::<&Dryer>()
                        .map(|w| w.minutes)
                        .unwrap_or(50.0);
                    start(sim, d, None, minutes);
                } else if let Some(r) = first_with::<Rack>(sim, req) {
                    for g in garments {
                        space::put_in(sim, g, r);
                        let mut c = care(sim, g);
                        c.spread = true;
                        write(sim, g, c);
                        update_rates(sim, g);
                    }
                }
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:put_away")
            .form(
                Form::new()
                    .target("into", &["clothing:Wardrobe", "clothing:Hamper"])
                    .slot(garments_slot()),
            )
            .validate(|sim, actor, req| {
                let into = first_with::<Wardrobe>(sim, req)
                    .or_else(|| first_with::<Hamper>(sim, req))
                    .ok_or_else(|| {
                        Refusal::new("base:bad_request", "expects a wardrobe or a hamper")
                    })?;
                if !reachable(sim, actor, into) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, into),
                    ));
                }
                let gs = garments_from(sim, req);
                if gs.is_empty() {
                    return Err(Refusal::new("base:bad_request", "expects garments"));
                }
                for g in gs {
                    not_worn(sim, g)?;
                    if !reachable(sim, actor, g) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, g),
                        ));
                    }
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                Duration::from_secs_f64(5.0 + 12.0 * garments_from(sim, req).len() as f64)
            })
            .effect(|sim, _, req, _| {
                let into = first_with::<Wardrobe>(sim, req)
                    .or_else(|| first_with::<Hamper>(sim, req))
                    .expect("validated");
                for g in garments_from(sim, req) {
                    space::put_in(sim, g, into);
                    let mut c = care(sim, g);
                    c.spread = false;
                    write(sim, g, c);
                    update_rates(sim, g);
                }
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:hand_wash")
            .form(
                Form::new()
                    .object("basin", &["clothing:Basin"])
                    .slot(garments_slot()),
            )
            .validate(|sim, actor, req| {
                let b = first_with::<Basin>(sim, req)
                    .ok_or_else(|| Refusal::new("base:bad_request", "expects a basin"))?;
                if !reachable(sim, actor, b) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, b),
                    ));
                }
                let gs = garments_from(sim, req);
                if gs.is_empty() {
                    return Err(Refusal::new("base:bad_request", "expects garments"));
                }
                for g in gs {
                    not_worn(sim, g)?;
                    if !reachable(sim, actor, g) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, g),
                        ));
                    }
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(6))
            .effect(|sim, _, req, step| {
                let gs = garments_from(sim, req);
                if let Some(g) = gs.get(step as usize) {
                    washing(sim, *g, Wash::Cold, true);
                    update_rates(sim, *g);
                }
                if (step as usize) + 1 < gs.len() {
                    Step::Continue
                } else {
                    Step::Done
                }
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:mend")
            .form(
                Form::new()
                    .object("garment", &["clothing:Garment"])
                    .object("kit", &["clothing:SewingKit"]),
            )
            .validate(|sim, actor, req| {
                let [g, kit] = req.targets.as_slice() else {
                    return Err(Refusal::new(
                        "base:bad_request",
                        "expects [garment, sewing kit]",
                    ));
                };
                if !wear::is_garment(sim, *g) || !kit.view(&sim.world).has(SewingKit::id()) {
                    return Err(Refusal::new(
                        "base:bad_request",
                        "expects [garment, sewing kit]",
                    ));
                }
                not_worn(sim, *g)?;
                for e in [*g, *kit] {
                    if !reachable(sim, actor, e) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, e),
                        ));
                    }
                }
                if !care(sim, *g)
                    .damage
                    .iter()
                    .any(|d| d.kind != DamageKind::Stain)
                {
                    return Err(Refusal::new(
                        "clothing:nothing_to_mend",
                        life::display_name(sim, *g),
                    ));
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                let n = care(sim, req.targets[0])
                    .damage
                    .iter()
                    .filter(|d| d.kind != DamageKind::Stain)
                    .count();
                Duration::from_secs_f64(600.0 * n as f64)
            })
            .effect(|sim, _, req, _| {
                let g = req.targets[0];
                let mut c = care(sim, g);
                c.damage.retain(|d| d.kind == DamageKind::Stain);
                c.wear = (c.wear - 0.05).max(0.0);
                write(sim, g, c);
                Step::Done
            }),
    )?;
    Ok(())
}

fn start(sim: &mut Sim, m: Ent, wash: Option<Wash>, minutes: f32) {
    let kind = sim.res::<CycleKind>().0;
    let d = Duration::from_secs_f64(minutes as f64 * 60.0);
    let event = sim.schedule_in(d, kind, m.0, 0);
    let ends = sim.now() + d;
    m.view(&sim.world).set(Cycle { wash, ends, event });
    for g in machine_contents(sim, m) {
        update_rates(sim, g);
    }
}

/// Whether a garment is clean, dry and whole enough to put on.
pub fn wearable(sim: &Sim, g: Ent) -> bool {
    is_clean(sim, g)
        && !care(sim, g)
            .damage
            .iter()
            .any(|d| matches!(d.kind, DamageKind::Burst) || d.size_mm > 60.0)
}
