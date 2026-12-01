//! Clothes on people in the world: reading garments into the fit solver, refitting a person when
//! anything that matters changes, and telling the world what came of it.
//!
//! A person is refitted when they dress or adjust something, when their body changes (growth,
//! pregnancy), when their pose changes, when a creeping edge has crept far enough to matter, and when a
//! garment changes (a wash shrinks it, a seam bursts). A refit:
//!
//! - records what follows physically (a seam that burst becomes damage; a fastening that gave way is
//!   open), and signals [`Mishap`]s;
//! - restarts each creeping edge as a lazy [`Level`] with an event when it has crept far enough to refit;
//! - integrates sustained strain into permanent stretch;
//! - recomputes the [`Appearance`], signals [`ExposureChanged`] to the wearer's mind, and lets everyone
//!   present see the result ([`Seen`]);
//! - updates warmth and how fast the clothes get dirty.

use crate::figure::{Chain, Face, Figure, Lv};
use crate::fit::{self, Flag, Placed, Spec};
use crate::kind::*;
use crate::look::{self, Appearance, Distance, SeenSpot, Shown, View};
use crate::posture::{self, Pose, Posture};
use crate::{care, warmth};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use worldsim_base::matter::MadeOf;
use worldsim_base::quantity::Level;
use worldsim_base::{WorldRng, agency, body as bbody, life, rng, space};
use worldsim_body::measure;
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// The fit of what a person wears, as last solved. On people.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Fit {
    pub placed: Vec<Placed>,
    pub pose: Pose,
}

/// What each viewer last saw of each subject, as spot masks, so that only what is new is reported.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Glances {
    pub seen: Vec<(Ent, u64, Vec<Ent>)>,
}

const GLANCES_KEPT: usize = 24;

/// Why a person was refitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// They dressed, undressed or adjusted something themselves.
    Themselves,
    /// Someone else dressed or adjusted them.
    Other,
    Posture,
    /// An edge crept by itself.
    Creep,
    /// Their body changed.
    Body,
    /// A garment changed: shrank, burst, got wet.
    Garment,
}

impl Cause {
    fn deliberate(self) -> bool {
        self == Cause::Themselves
    }
}

/// A person's exposure changed. For the wearer's own mind (embarrassment, noticing) and for norms.
#[derive(Serialize, Clone, Debug)]
pub struct ExposureChanged {
    pub who: Ent,
    /// Spots now showing that were not.
    pub gained: Vec<Shown>,
    /// Spots no longer showing.
    pub lost: Vec<String>,
    pub cause: Cause,
    /// Whether the wearer is aware of it. Always when they did it; otherwise by feel, more likely the more
    /// it matters.
    pub noticed: bool,
    pub at: Time,
}

/// Someone saw something of someone. Neutral: what it means is for the viewer's mind and for social
/// norms to judge.
#[derive(Serialize, Clone, Debug)]
pub struct Seen {
    pub viewer: Ent,
    pub subject: Ent,
    pub view: View,
    pub distance: Distance,
    /// Spots newly seen, with how much and how.
    pub spots: Vec<SeenSpot>,
    /// Underwear seen (straps, through a gap, through sheer fabric).
    pub underwear: Vec<Ent>,
    pub place: Option<Ent>,
    pub at: Time,
}

/// Something going physically wrong with a worn garment.
#[derive(Serialize, Clone, Debug)]
pub struct Mishap {
    pub who: Ent,
    pub garment: Ent,
    /// `slipped`, `fell`, `rode_up`, `spilled`, `burst`, `gaping`, `cant_close`, `under_belly`.
    pub what: String,
    pub at: Time,
}

/// Reference bodies by plan, and each plan's spot classes and genital feature.
#[derive(Default)]
pub struct Plans {
    pub reference: HashMap<Ent, Rc<Figure>>,
    pub classes: HashMap<Ent, (look::Classes, String)>,
}

pub(crate) struct DriftKind(pub EventKind);

fn get<T: ComponentId + DataComponent + ComponentType<flecs_ecs::core::Struct> + Clone>(
    sim: &Sim,
    e: Ent,
) -> Option<T> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&T>()
}

pub fn worn_by(sim: &Sim, e: Ent) -> Option<Worn> {
    get::<Worn>(sim, e)
}

/// Garments `who` is wearing.
pub fn worn(sim: &Sim, who: Ent) -> Vec<Ent> {
    if !sim.is_alive(who) {
        return Vec::new();
    }
    space::contents(sim, who)
        .into_iter()
        .filter(|g| worn_by(sim, *g).is_some_and(|w| w.by == who))
        .collect()
}

pub fn fit_of(sim: &Sim, who: Ent) -> Option<Fit> {
    get::<Fit>(sim, who)
}

pub fn appearance(sim: &Sim, who: Ent) -> Option<Appearance> {
    get::<Appearance>(sim, who)
}

/// Runs `f` on `who`'s fit without copying it.
pub fn with_fit<R>(sim: &Sim, who: Ent, f: impl FnOnce(&Fit) -> R) -> Option<R> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world)
        .try_get::<Option<&Fit>>(|x| x.map(f))
        .flatten()
}

/// Runs `f` on `who`'s appearance without copying it.
pub fn with_appearance<R>(sim: &Sim, who: Ent, f: impl FnOnce(&Appearance) -> R) -> Option<R> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world)
        .try_get::<Option<&Appearance>>(|x| x.map(f))
        .flatten()
}

/// The fabric a garment is made of.
pub fn fabric(sim: &Sim, garment: Ent) -> Option<Fabric> {
    let v = garment.view(&sim.world);
    let mut i = 0;
    while let Some(m) = v.target(MadeOf::id(), i) {
        if let Some(f) = Ent::from(m).view(&sim.world).try_cloned::<&Fabric>() {
            return Some(f);
        }
        i += 1;
    }
    None
}

pub fn is_garment(sim: &Sim, e: Ent) -> bool {
    sim.is_alive(e) && e.view(&sim.world).has(Garment::id())
}

pub fn garment(sim: &Sim, e: Ent) -> Option<Garment> {
    get::<Garment>(sim, e)
}

/// The body plan of a person.
pub fn plan(sim: &Sim, who: Ent) -> Option<Ent> {
    get::<bbody::Body>(sim, who).map(|b| b.plan)
}

/// The measurements clothing fits against: the body area's, or the plan's reference size for a body it
/// has not measured.
pub fn measurements(sim: &Sim, who: Ent) -> Option<measure::Measurements> {
    measure::measurements(sim, who).or_else(|| {
        let p = plan(sim, who)?;
        get::<SizeReference>(sim, p).map(|r| r.0)
    })
}

/// Clothing's view of a person's body now.
pub fn figure(sim: &Sim, who: Ent) -> Option<Figure> {
    let m = measurements(sim, who)?;
    let age = life::age_years(sim, who).unwrap_or(30) as f32;
    Some(Figure::from_measurements(&m, age))
}

fn reference(sim: &Sim, plan: Ent) -> Rc<Figure> {
    if let Some(f) = sim.try_res::<Plans>().and_then(|p| p.reference.get(&plan)) {
        return f.clone();
    }
    let m = get::<SizeReference>(sim, plan)
        .map(|r| r.0)
        .unwrap_or_else(|| {
            // No reference for this plan: an average adult.
            measure::Measurements {
                height_mm: 1700,
                neck_mm: 360,
                shoulder_mm: 390,
                chest_mm: 960,
                underbust_mm: 860,
                waist_mm: 800,
                abdomen_mm: 840,
                hips_mm: 1000,
                thigh_mm: 560,
                upper_arm_mm: 300,
                wrist_mm: 165,
                head_mm: 560,
                arm_mm: 585,
                inseam_mm: 790,
                torso_mm: 430,
                foot_mm: 250,
                belly_projection_mm: 0,
                fundal_height_mm: 0,
                mass_g: 70000,
            }
        });
    Rc::new(Figure::from_measurements(&m, 30.0))
}

/// A body plan's modesty classes per spot and its genital feature.
pub fn classes(sim: &Sim, plan: Ent) -> (look::Classes, String) {
    if let Some(c) = sim.try_res::<Plans>().and_then(|p| p.classes.get(&plan)) {
        return c.clone();
    }
    let modesty = get::<Modesty>(sim, plan).unwrap_or_default();
    let classes = (0..look::spot_count())
        .map(|i| modesty.classes.get(look::spot_id(i)).copied().unwrap_or(1))
        .collect();
    let genital = get::<bbody::BodyPlan>(sim, plan)
        .and_then(|bp| {
            bp.parts
                .iter()
                .find(|p| p.key == "genitals")
                .map(|p| p.kind)
        })
        .and_then(|k| get::<bbody::PartKind>(sim, k))
        .map(|k| look::genital_feature(&k.features))
        .unwrap_or_default();
    (classes, genital)
}

pub(crate) fn build_plans(sim: &mut Sim) {
    let mut plans = Plans::default();
    let defs: Vec<Ent> = sim.defs.iter().map(|(_, e)| e).collect();
    for e in defs {
        if e.view(&sim.world).has(bbody::BodyPlan::id()) {
            plans.reference.insert(e, reference(sim, e));
            plans.classes.insert(e, classes(sim, e));
        }
    }
    sim.insert_res(plans);
}

/// Where a piercing is on the faces of this body.
pub fn hole_position(fig: &Figure, hole: &Spot) -> Option<(Vec<Face>, f32)> {
    let side = |p: &str| {
        if p.starts_with("left") {
            Face::FrontLeft
        } else {
            Face::FrontRight
        }
    };
    match (hole.part.as_str(), hole.feature.as_str()) {
        (p, "nipple" | "areola") if p.ends_with("breast") => {
            Some((vec![side(p)], fig.lv(Chain::Front, Lv::Bust)))
        }
        ("abdomen", "navel") => Some((
            vec![Face::FrontLeft, Face::FrontRight],
            (fig.lv(Chain::Front, Lv::Waist) + fig.lv(Chain::Front, Lv::Belly)) / 2.0,
        )),
        ("genitals", _) => Some((
            vec![Face::FrontLeft, Face::FrontRight],
            (fig.lv(Chain::Front, Lv::Hip) + fig.lv(Chain::Front, Lv::Crotch)) / 2.0,
        )),
        ("torso", "chest") => Some((
            vec![Face::FrontLeft, Face::FrontRight],
            fig.lv(Chain::Front, Lv::BreastTop),
        )),
        _ => None,
    }
}

/// Jewelry in `who`'s piercings, with where it is.
pub fn jewelry_worn(sim: &Sim, who: Ent) -> Vec<(Ent, WornJewelry)> {
    space::contents(sim, who)
        .into_iter()
        .filter_map(|j| {
            get::<WornJewelry>(sim, j)
                .filter(|p| p.by == who)
                .map(|p| (j, p))
        })
        .collect()
}

/// A garment as the fit solver sees it; `worn` overrides how it is worn (for trying it on).
pub fn spec_with(
    sim: &Sim,
    e: Ent,
    worn: Option<Worn>,
    fig: &Figure,
    jewels: &[(Ent, WornJewelry)],
    fresh: bool,
) -> Option<Spec> {
    let g = garment(sim, e)?;
    let worn = worn.or_else(|| worn_by(sim, e))?;
    let care = get::<Care>(sim, e).unwrap_or_default();
    let now = sim.now();
    let mut pins = Vec::new();
    for (_, jp) in jewels {
        if jp.through.contains(&e)
            && let Some((faces, at)) = hole_position(fig, &jp.at)
        {
            pins.extend(faces.into_iter().map(|f| (f, at)));
        }
    }
    Some(Spec {
        e,
        fresh,
        tube: get(sim, e),
        legs: get(sim, e),
        legtube: get(sim, e),
        shoulders: get(sim, e),
        sleeves: get(sim, e),
        cups: get(sim, e),
        closure: get(sim, e),
        cuts: get::<Openings>(sim, e).map(|o| o.cuts).unwrap_or_default(),
        covers: get(sim, e),
        hood: get(sim, e),
        fabric: fabric(sim, e).unwrap_or(Fabric {
            stretch: Stretch::Slight,
            friction: 0.4,
            gsm: 150.0,
            opacity: Opacity::Opaque,
            dry_hours: 4.0,
            wear_per_wash: 0.005,
            ..Default::default()
        }),
        sized: get(sim, e).unwrap_or_default(),
        set: care.set,
        wet: care.wet.at(now) as f32,
        damage: care.damage.clone(),
        drift_mm: worn.drift.at(now) as f32,
        worn,
        light: get::<Look>(sim, e).is_some_and(|l| l.light),
        mass_g: worldsim_base::matter::mass_mg(sim, e) as f32 / 1000.0,
        reference: reference(sim, g.fits),
        pins,
        g,
    })
}

/// Solves `who`'s fit as things stand, without changing anything.
pub fn solve(sim: &Sim, who: Ent, pose: Pose, fresh: &[Ent]) -> Option<(Figure, Vec<Placed>)> {
    let fig = figure(sim, who)?;
    let jewels = jewelry_worn(sim, who);
    let specs: Vec<Spec> = worn(sim, who)
        .into_iter()
        .filter_map(|g| spec_with(sim, g, None, &fig, &jewels, fresh.contains(&g)))
        .collect();
    let placed = fit::solve(&fig, pose, &specs);
    Some((fig, placed))
}

/// Mishaps worth telling the world about, by flag.
fn mishap_name(f: &Flag) -> Option<&'static str> {
    Some(match f {
        Flag::Slipped => "slipped",
        Flag::Fallen => "fell",
        Flag::RidesUp => "rode_up",
        Flag::Spill => "spilled",
        Flag::Burst(_) => "burst",
        Flag::Gaping => "gaping",
        Flag::CantClose => "cant_close",
        Flag::UnderBelly => "under_belly",
        Flag::Straining => "straining",
        _ => return None,
    })
}

/// How a person's posture and motion changed, if it did; refits if it matters for clothes.
pub fn pose_changed(sim: &mut Sim, who: Ent) {
    let pose = posture::pose(sim, who);
    if fit_of(sim, who).is_some_and(|f| f.pose != pose) {
        refit(sim, who, Cause::Posture);
    } else {
        warmth::update(sim, who);
    }
}

/// Refits `who` after a change. `fresh`: garments just put on or adjusted, which settle where they can
/// (a waistband that will not close goes under the belly) rather than strain where they were.
pub fn refit_with(sim: &mut Sim, who: Ent, cause: Cause, fresh: &[Ent]) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    let pose = posture::pose(sim, who);
    let Some((fig, mut placed)) = solve(sim, who, pose, fresh) else {
        return;
    };
    let now = sim.now();
    let old = fit_of(sim, who).unwrap_or_default();

    // What follows physically.
    let mut again = false;
    for p in &placed {
        let Some(mut w) = worn_by(sim, p.garment) else {
            continue;
        };
        let mut care = get::<Care>(sim, p.garment).unwrap_or_default();
        let mut changed = false;
        for f in &p.flags {
            if let Flag::Burst(lv) = f
                && !care
                    .damage
                    .iter()
                    .any(|d| d.kind == DamageKind::Burst && d.at == *lv)
            {
                care.damage.push(Damage {
                    kind: DamageKind::Burst,
                    face: Face::Left,
                    at: *lv,
                    size_mm: 80.0,
                    what: String::new(),
                });
                changed = true;
                again = true;
            }
        }
        if p.has(Flag::CantClose) && w.fastened == Fasten::Closed {
            w.fastened = Fasten::Open;
            again = true;
        }
        // Permanent stretch from the strain held since the last fit.
        let hours = (now - w.strain_since).as_hours_f64() as f32;
        if hours > 0.0 && w.strain > 0.5 {
            let rate = match fabric(sim, p.garment)
                .map(|f| f.recovery)
                .unwrap_or_default()
            {
                Grade::Poor => 3e-4,
                Grade::Fair => 1.2e-4,
                Grade::Good => 4e-5,
                Grade::Excellent => 1e-5,
            };
            care.set = (care.set + rate * hours * (w.strain - 0.5)).min(0.35);
            changed = true;
        }
        w.strain = p.strain;
        w.strain_since = now;
        // Creep: a lazy level, refitted when it has gone far enough to matter.
        sim.cancel(w.drift_event);
        let crept = w.drift.at(now);
        w.drift_event = EventId::default();
        match p.drift {
            Some(d) if d.rate > 0.0 => {
                let limit = match d.edge {
                    fit::Edge::Hem => 150.0,
                    fit::Edge::Top => 160.0,
                };
                w.drift = Level::new(crept, d.rate as f64, now, 0.0, limit);
                if let Some(t) = w.drift.rises_to((crept + 40.0).min(limit), now)
                    && t > now
                {
                    let kind = sim.res::<DriftKind>().0;
                    w.drift_event = sim.schedule(t, kind, p.garment.0, 0);
                }
            }
            _ => w.drift = Level::new(crept, 0.0, now, 0.0, crept.max(0.0)),
        }
        p.garment.view(&sim.world).set(w);
        if changed {
            p.garment.view(&sim.world).set(care);
        }
        care::wearing_rates(sim, p.garment, p.layer, pose);
        for f in &p.flags {
            if let Some(name) = mishap_name(f)
                && !old
                    .placed
                    .iter()
                    .any(|q| q.garment == p.garment && q.flags.contains(f))
            {
                sim.emit(Mishap {
                    who,
                    garment: p.garment,
                    what: name.to_string(),
                    at: now,
                });
            }
        }
    }
    if again && let Some((_, p2)) = solve(sim, who, pose, fresh) {
        placed = p2;
    }
    who.view(&sim.world).set(Fit {
        placed: placed.clone(),
        pose,
    });
    refresh_appearance(sim, who, &fig, &placed, cause);
    warmth::update(sim, who);
}

pub fn refit(sim: &mut Sim, who: Ent, cause: Cause) {
    refit_with(sim, who, cause, &[]);
}

fn showing(s: &Shown) -> bool {
    s.bare + s.sheer > 0.15
}

fn refresh_appearance(sim: &mut Sim, who: Ent, fig: &Figure, placed: &[Placed], cause: Cause) {
    let Some(p) = plan(sim, who) else { return };
    let (classes, genital) = classes(sim, p);
    let (mut app, _) = look::appearance(fig, placed, &classes, &genital);
    let now = sim.now();
    let mut dirt = 0.0f32;
    let mut wet = 0.0f32;
    let mut damaged = false;
    for e in &app.outer {
        if let Some(c) = get::<Care>(sim, *e) {
            dirt = dirt.max(c.dirt.at(now) as f32);
            wet = wet.max(c.wet.at(now) as f32);
            damaged |= c.damage.iter().any(|d| d.kind != DamageKind::Pinhole);
        }
    }
    app.dirt = dirt;
    app.wet = wet;
    app.damaged = damaged;
    let old = appearance(sim, who).unwrap_or_default();
    let mut gained = Vec::new();
    for s in app.shown.iter_mut() {
        let before = old.shown.iter().find(|o| o.spot == s.spot);
        let was = before.is_some_and(showing);
        if showing(s) {
            s.unintended = if cause.deliberate() {
                false
            } else if was {
                before.is_some_and(|b| b.unintended)
            } else {
                true
            };
            if !was {
                gained.push(s.clone());
            }
        }
    }
    let lost: Vec<String> = old
        .shown
        .iter()
        .filter(|o| showing(o) && !app.shown.iter().any(|s| s.spot == o.spot && showing(s)))
        .map(|o| o.spot.clone())
        .collect();
    who.view(&sim.world).set(app.clone());
    if gained.is_empty() && lost.is_empty() {
        glance_all(sim, who);
        return;
    }
    let noticed = cause.deliberate() || {
        let top = gained.iter().map(|s| s.class).max().unwrap_or(0) as f64;
        let rng = &mut sim.res_mut::<WorldRng>().0;
        rng.unit() < 0.35 + 0.12 * top
    };
    sim.emit(ExposureChanged {
        who,
        gained: gained.clone(),
        lost,
        cause,
        noticed,
        at: now,
    });
    glance_all(sim, who);
    if noticed && !cause.deliberate() && !gained.is_empty() && !others_present(sim, who).is_empty()
    {
        agency::wake(sim, who);
    }
}

/// People in the same place as `who`, other than them, who are alive.
pub fn others_present(sim: &Sim, who: Ent) -> Vec<Ent> {
    let Some(here) = space::place_of(sim, who) else {
        return Vec::new();
    };
    space::contents(sim, here)
        .into_iter()
        .filter(|e| *e != who && life::is_person(sim, *e) && !worldsim_body::is_dead(sim, *e))
        .collect()
}

/// Whether `viewer` can see at all now.
fn can_see(sim: &Sim, viewer: Ent) -> bool {
    if agency::doing(sim, viewer).is_some_and(|d| d.request.action == "needs:sleep") {
        return false;
    }
    worldsim_body::condition(sim, viewer).is_none_or(|c| c.conscious)
}

/// Where `viewer` is relative to `subject` for a glance now.
pub fn vantage(sim: &Sim, viewer: Ent, subject: Ent) -> (View, Distance) {
    let engaged =
        |a: Ent, b: Ent| agency::doing(sim, a).is_some_and(|d| d.request.targets.contains(&b));
    let vp = posture::pose(sim, viewer).posture;
    let sp = posture::pose(sim, subject).posture;
    let seed = sim
        .try_res::<crate::wardrobe::Seed>()
        .map(|s| s.0)
        .unwrap_or(0);
    let bucket = (sim.now().0 / 600_000) as u64;
    let mut r = rng::Rng::keyed(seed, &[viewer.0, subject.0, bucket]);
    let low = |p: Posture| matches!(p, Posture::Sitting | Posture::Lying | Posture::Bending);
    if engaged(viewer, subject) || engaged(subject, viewer) {
        if low(sp) && !low(vp) {
            return (View::Above, Distance::Near);
        }
        if low(vp) && !low(sp) && r.unit() < 0.3 {
            return (View::Below, Distance::Near);
        }
        return (View::Front, Distance::Near);
    }
    if low(sp) && !low(vp) && r.unit() < 0.4 {
        return (View::Above, Distance::Room);
    }
    let weights = [0.3, 0.12, 0.12, 0.08, 0.08, 0.16, 0.07, 0.07];
    let mut x = r.unit() * weights.iter().sum::<f64>();
    let mut view = View::Front;
    for (v, w) in View::AROUND.iter().zip(weights) {
        if x < w {
            view = *v;
            break;
        }
        x -= w;
    }
    (view, Distance::Room)
}

/// What `viewer` sees of `subject` from where they are, without recording anything.
pub fn sees(
    sim: &Sim,
    subject: Ent,
    view: View,
    distance: Distance,
) -> Option<(Vec<SeenSpot>, Vec<Ent>)> {
    let fit = fit_of(sim, subject)?;
    let app = appearance(sim, subject)?;
    let fig = fit::posed(&figure(sim, subject)?, fit.pose.posture);
    let (mut seen, garments) = look::sees(&fig, &fit.placed, &app, view, distance);
    let p = plan(sim, subject)?;
    let (classes, genital) = classes(sim, p);
    look::classify(&mut seen, &classes, &genital);
    Some((seen, garments))
}

/// `viewer` looks at `subject` from `view` and `distance`; signals [`Seen`] if they see anything new
/// that matters (spots above the commonest class, or underwear).
pub fn glance_from(sim: &mut Sim, viewer: Ent, subject: Ent, view: View, distance: Distance) {
    if viewer == subject || !can_see(sim, viewer) {
        return;
    }
    let Some((seen, underwear)) = sees(sim, subject, view, distance) else {
        return;
    };
    let mask = look::mask(&seen);
    let mut gl = get::<Glances>(sim, viewer).unwrap_or_default();
    let (old_mask, old_under) = gl
        .seen
        .iter()
        .find(|(s, _, _)| *s == subject)
        .map(|(_, m, u)| (*m, u.clone()))
        .unwrap_or((0, Vec::new()));
    let new_spots: Vec<SeenSpot> = seen
        .into_iter()
        .filter(|s| s.class >= 2 && s.amount > 0.05)
        .filter(|s| look::spot_index(&s.spot).is_some_and(|i| old_mask & (1 << i) == 0))
        .collect();
    let new_under = underwear.iter().any(|u| !old_under.contains(u));
    gl.seen.retain(|(s, _, _)| *s != subject);
    gl.seen.push((subject, mask, underwear.clone()));
    if gl.seen.len() > GLANCES_KEPT {
        gl.seen.remove(0);
    }
    viewer.view(&sim.world).set(gl);
    if new_spots.is_empty() && !new_under {
        return;
    }
    let at = sim.now();
    let place = space::place_of(sim, subject);
    sim.emit(Seen {
        viewer,
        subject,
        view,
        distance,
        spots: new_spots,
        underwear,
        place,
        at,
    });
}

pub fn glance(sim: &mut Sim, viewer: Ent, subject: Ent) {
    let (view, distance) = vantage(sim, viewer, subject);
    glance_from(sim, viewer, subject, view, distance);
}

/// Everyone present glances at `subject`.
pub fn glance_all(sim: &mut Sim, subject: Ent) {
    for v in others_present(sim, subject) {
        glance(sim, v, subject);
    }
}

/// `who` arrived somewhere: they look round, and everyone there sees them.
pub fn arrived(sim: &mut Sim, who: Ent) {
    for o in others_present(sim, who) {
        glance(sim, who, o);
        glance(sim, o, who);
    }
}

pub(crate) fn on_drift(sim: &mut Sim, garment: Ent, id: EventId) {
    let Some(w) = worn_by(sim, garment) else {
        return;
    };
    if w.drift_event != id {
        return;
    }
    refit(sim, w.by, Cause::Creep);
}

/// Resets a garment's creep, as when the wearer tugs it back into place.
pub fn reset_creep(sim: &mut Sim, garment: Ent) {
    if let Some(mut w) = worn_by(sim, garment) {
        sim.cancel(w.drift_event);
        w.drift = Level::default();
        w.drift_event = EventId::default();
        garment.view(&sim.world).set(w);
    }
}

/// How long a step of dressing takes for `who`, from the garment's time and their condition.
pub fn dressing_time(sim: &Sim, actor: Ent, wearer: Ent, garment: Ent) -> Duration {
    let base = self::garment(sim, garment)
        .map(|g| g.dress_s)
        .unwrap_or(20.0);
    let other = if actor != wearer { 1.4 } else { 1.0 };
    let body = worldsim_body::condition(sim, actor)
        .map(|c| {
            if c.dexterity > 0.05 {
                1.0 / c.dexterity.clamp(0.2, 1.0)
            } else {
                5.0
            }
        })
        .unwrap_or(1.0);
    let belly = figure(sim, wearer)
        .map(|f| 1.0 + f.belly_projection / 250.0)
        .unwrap_or(1.0);
    Duration::from_secs_f64((base * other * body * belly) as f64)
}
