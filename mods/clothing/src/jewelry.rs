//! Jewelry on the body: through piercings, round fingers, the neck, wrists and ankles. Putting it on and
//! taking it off are `clothing:put_on` and `clothing:take_off`, like any garment; where it goes is a spot
//! (part and feature) the request may name (`in` a body part) and is otherwise inferred.
//!
//! Fit has no geometry: a ring must pass the knuckle and not fall off the finger; a bangle must pass the
//! hand; a chain must reach round to its clasp. Fingers are sized from the wrist and swell with weight
//! gained (a ring that went on may later not come off).
//!
//! Getting pierced (`clothing:pierce` `[needle, jewelry]` or `[needle, jewelry, person]`) makes a hole
//! that heals over weeks to months. An empty piercing closes: a fresh one within hours, a healed one over
//! months (earlobes stay open). Closing is an event, cancelled when something goes back in.

use crate::act::covering_hole;
use crate::kind::*;
use crate::wear::{self, Cause};
use flecs_ecs::prelude::*;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::{Refusal, body as bbody, life, space};
use worldsim_body::measure;
use worldsim_engine::{Duration, Ent, EventKind, Sim};

fn refuse(code: &str, detail: impl Into<String>) -> Refusal {
    Refusal::new(code, detail)
}

fn name(sim: &Sim, e: Ent) -> String {
    life::display_name(sim, e)
}

pub fn jewelry(sim: &Sim, e: Ent) -> Option<Jewelry> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Jewelry>()
}

pub fn worn_jewelry(sim: &Sim, e: Ent) -> Option<WornJewelry> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&WornJewelry>()
}

pub fn piercings(sim: &Sim, who: Ent) -> Piercings {
    who.view(&sim.world)
        .try_cloned::<&Piercings>()
        .unwrap_or_default()
}

/// The spot a request names in `part` and `feature` params.
pub fn spot_param(req: &ActionRequest) -> Option<Spot> {
    Some(Spot {
        part: req.params.get("part")?.as_str()?.to_string(),
        feature: req.params.get("feature")?.as_str()?.to_string(),
    })
}

const FINGERS: [(&str, f32); 5] = [
    ("thumb", 1.25),
    ("index_finger", 1.05),
    ("middle_finger", 1.08),
    ("ring_finger", 1.0),
    ("little_finger", 0.85),
];

/// How much more someone's fingers measure than at their usual weight.
fn swelling(sim: &Sim, who: Ent) -> f32 {
    let now = measure::measurements(sim, who).map(|m| m.mass_g as f32);
    let usual = measure::frame(sim, who).map(|f| f.adult.mass_g as f32);
    match (now, usual) {
        (Some(n), Some(u)) if u > 0.0 && n > u => (n / u).powf(1.0 / 3.0),
        _ => 1.0,
    }
}

/// The girth jewelry goes round at `spot`, mm: a finger at its base, the neck, a wrist or an ankle.
pub fn girth_at(sim: &Sim, who: Ent, spot: &Spot) -> Option<f32> {
    let m = measure::measurements(sim, who)?;
    let wrist = m.wrist_mm as f32;
    if let Some((_, k)) = FINGERS.iter().find(|(f, _)| *f == spot.feature) {
        return Some(wrist * 0.37 * k * swelling(sim, who));
    }
    match spot.feature.as_str() {
        "throat" | "nape" => Some(m.neck_mm as f32),
        "wrist" => Some(wrist),
        "ankle" => Some(wrist * 1.4),
        _ => None,
    }
}

/// The jewelry's inner size, mm, for this instance.
pub fn size_mm(sim: &Sim, j: Ent, kind: &Jewelry) -> f32 {
    let g = j
        .view(&sim.world)
        .try_cloned::<&Sized>()
        .map(|s| s.girth)
        .unwrap_or(1.0);
    kind.inner_mm * g
}

/// What is already worn at `spot` on `who`.
fn worn_at(sim: &Sim, who: Ent, spot: &Spot) -> Vec<Ent> {
    wear::jewelry_worn(sim, who)
        .into_iter()
        .filter(|(_, w)| &w.at == spot)
        .map(|(j, _)| j)
        .collect()
}

/// How many pieces a spot takes at once.
fn room(kind: JewelryKind) -> usize {
    match kind {
        JewelryKind::Chain => 3,
        JewelryKind::Band => 2,
        JewelryKind::Bangle => 4,
        _ => 1,
    }
}

/// The parts of `who`'s body with `feature`.
fn parts_with(sim: &Sim, who: Ent, feature: &str) -> Vec<String> {
    let Some(b) = who.view(&sim.world).try_cloned::<&bbody::Body>() else {
        return Vec::new();
    };
    b.parts
        .iter()
        .filter(|p| {
            p.view(&sim.world)
                .try_cloned::<&bbody::PartKind>()
                .is_some_and(|k| k.features.iter().any(|f| f == feature))
        })
        .filter_map(|p| bbody::part_key(sim, *p))
        .collect()
}

/// Where on `who` a piece could go now, best first; within `part` if given.
pub fn spots_for(sim: &Sim, who: Ent, j: Ent, part: Option<&str>) -> Vec<Spot> {
    let Some(kind) = jewelry(sim, j) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if kind.kind.pierces() {
        for h in piercings(sim, who).holes {
            let fits = kind.features.is_empty()
                || kind.features.contains(&h.feature)
                || kind.features.iter().any(|f| f == "piercing");
            if fits {
                out.push(h);
            }
        }
    } else {
        let features: Vec<String> = if kind.features.is_empty() && kind.kind == JewelryKind::Band {
            FINGERS.iter().map(|(f, _)| f.to_string()).collect()
        } else {
            kind.features.clone()
        };
        for f in features {
            for p in parts_with(sim, who, &f) {
                out.push(Spot {
                    part: p,
                    feature: f.clone(),
                });
            }
        }
    }
    out.retain(|s| part.is_none_or(|p| s.part == p));
    out.retain(|s| {
        let here = worn_at(sim, who, s);
        here.len() < room(kind.kind) && !here.contains(&j)
    });
    out
}

/// Fills in where a piece of jewelry goes when the request does not say: in the body part it names, else
/// the first free spot it fits.
pub fn infer_spot(sim: &Sim, who: Ent, req: &mut ActionRequest) {
    let Some(&j) = req.targets.first() else {
        return;
    };
    if jewelry(sim, j).is_none() || spot_param(req).is_some() {
        return;
    }
    let part = req
        .refs
        .iter()
        .find(|e| e.view(&sim.world).has(bbody::BodyPart::id()))
        .and_then(|p| bbody::part_key(sim, *p));
    let spots = spots_for(sim, who, j, part.as_deref());
    if let Some(s) = spots.first() {
        *req = req
            .clone()
            .param("part", s.part.as_str())
            .param("feature", s.feature.as_str());
    }
}

/// Whether the girth at a spot lets a piece on and keeps it on.
fn check_fit(sim: &Sim, who: Ent, j: Ent, kind: &Jewelry, spot: &Spot) -> Result<(), Refusal> {
    if kind.kind.pierces() {
        return Ok(());
    }
    let Some(girth) = girth_at(sim, who, spot) else {
        return Err(refuse("clothing:wrong_place", spot.feature.clone()));
    };
    let size = size_mm(sim, j, kind);
    let (min, max) = match kind.kind {
        // Over the knuckle, and loose enough that it stays on the finger.
        JewelryKind::Band => (girth * 1.08 * 0.97, girth * 1.15),
        // Over the hand.
        JewelryKind::Bangle => (girth * 1.25, girth * 1.9),
        // Round to its clasp.
        _ => (girth + 15.0, f32::MAX),
    };
    if size < min {
        return Err(refuse("clothing:too_small", name(sim, j)));
    }
    if size > max {
        return Err(refuse("clothing:too_loose", name(sim, j)));
    }
    Ok(())
}

/// Whether `actor` can put jewelry `j` on `who` at `spot`: through the fabric of whatever covers a
/// piercing if `through`, otherwise in under it.
pub fn check_on(
    sim: &Sim,
    actor: Ent,
    who: Ent,
    j: Ent,
    spot: Option<&Spot>,
    through: bool,
) -> Result<(), Refusal> {
    let kind = jewelry(sim, j).ok_or_else(|| refuse("clothing:not_jewelry", name(sim, j)))?;
    if worn_jewelry(sim, j).is_some() {
        return Err(refuse("clothing:being_worn", name(sim, j)));
    }
    if !crate::care::reachable(sim, actor, j) {
        return Err(refuse("base:out_of_reach", name(sim, j)));
    }
    let spot = spot.ok_or_else(|| {
        refuse(
            if kind.kind.pierces() {
                "clothing:no_piercing"
            } else {
                "clothing:no_room"
            },
            name(sim, j),
        )
    })?;
    if kind.kind.pierces() && !piercings(sim, who).holes.contains(spot) {
        return Err(refuse(
            "clothing:no_piercing",
            format!("{} {}", spot.part, spot.feature),
        ));
    }
    if worn_at(sim, who, spot).len() >= room(kind.kind) {
        return Err(refuse(
            "clothing:piercing_in_use",
            format!("{} {}", spot.part, spot.feature),
        ));
    }
    check_fit(sim, who, j, &kind, spot)?;
    if let Some(g) = gloves_over(sim, who, &kind, spot).first() {
        return Err(refuse("clothing:covered", name(sim, *g)));
    }
    let mut thickness = 0.0;
    for g in pierced_through(sim, who, &kind, spot, through) {
        let f = wear::fabric(sim, g).unwrap_or_default();
        if f.gsm > 350.0 || f.opacity == Opacity::Dense {
            return Err(refuse("clothing:too_thick", name(sim, g)));
        }
        thickness += (f.gsm / 150.0).max(0.5);
    }
    if thickness > kind.reach_mm / 2.0 {
        return Err(refuse(
            "clothing:too_thick",
            "too many layers for the jewelry to reach through",
        ));
    }
    Ok(())
}

/// Handwear in the way of jewelry going on at a hand.
fn gloves_over(sim: &Sim, who: Ent, kind: &Jewelry, spot: &Spot) -> Vec<Ent> {
    if kind.kind.pierces() || !spot.part.ends_with("_hand") {
        return Vec::new();
    }
    wear::worn(sim, who)
        .into_iter()
        .filter(|g| wear::garment(sim, *g).is_some_and(|k| k.role == Role::Handwear))
        .collect()
}

/// The garments a piece in a piercing goes through: what covers the piercing if put `through` its fabric,
/// else none (it sits under them).
fn pierced_through(sim: &Sim, who: Ent, kind: &Jewelry, spot: &Spot, through: bool) -> Vec<Ent> {
    if !through || !kind.kind.pierces() {
        return Vec::new();
    }
    covering_hole(sim, who, spot)
}

/// The jewelry through `g`'s fabric, which holds it on its wearer.
pub fn pinning(sim: &Sim, g: Ent) -> Vec<Ent> {
    let Some(w) = wear::worn_by(sim, g) else {
        return Vec::new();
    };
    wear::jewelry_worn(sim, w.by)
        .into_iter()
        .filter(|(_, p)| p.through.contains(&g))
        .map(|(j, _)| j)
        .collect()
}

/// Drops `g` from what `who`'s jewelry goes through, for a garment coming off.
pub fn unpin(sim: &mut Sim, who: Ent, g: Ent) {
    for (j, mut p) in wear::jewelry_worn(sim, who) {
        if p.through.contains(&g) {
            p.through.retain(|e| *e != g);
            j.view(&sim.world).set(p);
        }
    }
}

/// Puts `j` on `who` at `spot`; in a piercing, through the fabric over it if `through`, else under it.
pub fn put_on(sim: &mut Sim, actor: Ent, who: Ent, j: Ent, spot: Spot, through: bool) {
    let Some(kind) = jewelry(sim, j) else { return };
    let through = pierced_through(sim, who, &kind, &spot, through);
    for g in &through {
        let mut c = crate::care::care(sim, *g);
        c.damage.push(Damage {
            kind: DamageKind::Pinhole,
            face: crate::figure::Face::FrontLeft,
            at: crate::figure::Lv::Bust,
            size_mm: 1.0,
            what: String::new(),
        });
        g.view(&sim.world).set(c);
    }
    space::put_in(sim, j, who);
    j.view(&sim.world).set(WornJewelry {
        by: who,
        at: spot.clone(),
        through,
    });
    stop_closing(sim, who, &spot);
    let cause = if actor == who {
        Cause::Themselves
    } else {
        Cause::Other
    };
    wear::refit(sim, who, cause);
}

pub fn check_off(sim: &Sim, actor: Ent, j: Ent) -> Result<(), Refusal> {
    let w = worn_jewelry(sim, j).ok_or_else(|| refuse("clothing:not_worn", name(sim, j)))?;
    if actor != w.by && space::place_of(sim, actor) != space::place_of(sim, w.by) {
        return Err(refuse("base:out_of_reach", name(sim, w.by)));
    }
    if let Some(kind) = jewelry(sim, j)
        && kind.kind == JewelryKind::Band
        && let Some(g) = girth_at(sim, w.by, &w.at)
        && g * 1.08 > size_mm(sim, j, &kind) * 1.03
    {
        return Err(refuse("clothing:stuck", name(sim, j)));
    }
    Ok(())
}

pub fn take_off(sim: &mut Sim, actor: Ent, j: Ent, into: Option<Ent>) {
    let Some(w) = worn_jewelry(sim, j) else {
        return;
    };
    j.view(&sim.world).remove(WornJewelry::id());
    space::put_in(sim, j, into.unwrap_or(actor));
    if piercings(sim, w.by).holes.contains(&w.at) && worn_at(sim, w.by, &w.at).is_empty() {
        start_closing(sim, w.by, &w.at);
    }
    let cause = if actor == w.by {
        Cause::Themselves
    } else {
        Cause::Other
    };
    wear::refit(sim, w.by, cause);
}

/// How long an empty piercing stays open, in hours: hours while healing, months once healed; `None` for
/// earlobes, which stay open for years.
fn open_for_h(p: &Piercings, spot: &Spot, now: worldsim_engine::Time) -> Option<f64> {
    if p.healing
        .iter()
        .any(|h| &h.spot == spot && h.healed_at > now)
    {
        return Some(12.0);
    }
    match spot.feature.as_str() {
        "ears" => None,
        "navel" => Some(180.0 * 24.0),
        "nipple" => Some(90.0 * 24.0),
        _ => Some(60.0 * 24.0),
    }
}

fn start_closing(sim: &mut Sim, who: Ent, spot: &Spot) {
    let mut p = piercings(sim, who);
    let now = sim.now();
    let Some(h) = open_for_h(&p, spot, now) else {
        return;
    };
    let at = now + Duration::from_secs_f64(h * 3600.0);
    let kind = sim.res::<Kinds>().close;
    let event = sim.schedule(at, kind, who, 0);
    p.closing.retain(|c| &c.spot != spot);
    p.closing.push(Closing {
        spot: spot.clone(),
        at,
        event,
    });
    who.view(&sim.world).set(p);
}

fn stop_closing(sim: &mut Sim, who: Ent, spot: &Spot) {
    let mut p = piercings(sim, who);
    let mut cancel = Vec::new();
    p.closing.retain(|c| {
        if &c.spot == spot {
            cancel.push(c.event);
            false
        } else {
            true
        }
    });
    if cancel.is_empty() {
        return;
    }
    for e in cancel {
        sim.cancel(e);
    }
    who.view(&sim.world).set(p);
}

/// How long a new piercing takes to heal, days.
fn heal_days(feature: &str) -> f64 {
    match feature {
        "ears" => 42.0,
        "navel" | "nipple" => 270.0,
        _ => 90.0,
    }
}

struct Kinds {
    close: EventKind,
}

/// The spot a piercing goes in: the request's, else the first of the jewelry's features found on the
/// named body part (or anywhere on the body) that is not pierced already.
fn pierce_spot(sim: &Sim, who: Ent, req: &ActionRequest) -> Option<Spot> {
    if let Some(s) = spot_param(req) {
        return Some(s);
    }
    let j = jewelry(sim, *req.targets.get(1)?)?;
    let part = req
        .refs
        .iter()
        .find(|e| e.view(&sim.world).has(bbody::BodyPart::id()))
        .and_then(|p| bbody::part_key(sim, *p));
    let holes = piercings(sim, who).holes;
    j.features
        .iter()
        .flat_map(|f| {
            parts_with(sim, who, f).into_iter().map(move |p| Spot {
                part: p,
                feature: f.clone(),
            })
        })
        .filter(|s| part.as_ref().is_none_or(|p| &s.part == p))
        .find(|s| !holes.contains(s))
}

fn pierced_whom(sim: &Sim, actor: Ent, req: &ActionRequest) -> Ent {
    req.targets
        .iter()
        .skip(2)
        .copied()
        .find(|e| life::is_person(sim, *e))
        .unwrap_or(actor)
}

fn validate_pierce(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let needle = *req
        .targets
        .first()
        .ok_or_else(|| refuse("base:bad_request", "expects [needle, jewelry]"))?;
    if !needle.view(&sim.world).has(PiercingNeedle::id()) {
        return Err(refuse("body:no_tool", name(sim, needle)));
    }
    if !crate::care::reachable(sim, actor, needle) {
        return Err(refuse("base:out_of_reach", name(sim, needle)));
    }
    let j = *req
        .targets
        .get(1)
        .ok_or_else(|| refuse("base:bad_request", "expects [needle, jewelry]"))?;
    let kind = jewelry(sim, j).ok_or_else(|| refuse("clothing:not_jewelry", name(sim, j)))?;
    if !kind.kind.pierces() {
        return Err(refuse("clothing:not_for_piercing", name(sim, j)));
    }
    let who = pierced_whom(sim, actor, req);
    if who != actor && space::place_of(sim, who) != space::place_of(sim, actor) {
        return Err(refuse("base:out_of_reach", name(sim, who)));
    }
    if worldsim_body::condition(sim, who).is_some_and(|c| !c.conscious) {
        return Err(refuse("body:unconscious", name(sim, who)));
    }
    let spot = pierce_spot(sim, who, req)
        .ok_or_else(|| refuse("clothing:already_pierced", name(sim, who)))?;
    if piercings(sim, who).holes.contains(&spot) {
        return Err(refuse("clothing:already_pierced", spot.feature));
    }
    if !covering_hole(sim, who, &spot).is_empty() {
        return Err(refuse("clothing:covered", spot.feature));
    }
    Ok(())
}

fn pierce(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let who = pierced_whom(sim, actor, req);
    let Some(spot) = pierce_spot(sim, who, req) else {
        return;
    };
    let j = req.targets[1];
    let mut p = piercings(sim, who);
    let now = sim.now();
    p.holes.push(spot.clone());
    p.healing.push(Healing {
        spot: spot.clone(),
        healed_at: now + Duration::from_secs_f64(heal_days(&spot.feature) * 86_400.0),
    });
    who.view(&sim.world).set(p);
    worldsim_body::injury::injure(
        sim,
        who,
        worldsim_body::injury::Injury {
            part_key: spot.part.clone(),
            feature: Some(spot.feature.clone()),
            mechanism: worldsim_body::injury::Mechanism::Puncture,
            length_mm: 1.6,
            depth_mm: 6.0,
            by: Some(actor),
            ..Default::default()
        },
    );
    put_on(sim, actor, who, j, spot, false);
}

/// Whether a request involving jewelry is sexual: anything at the genitals, a nipple piercing, or jewelry
/// in someone else's nipples.
pub fn sexual(sim: &Sim, actor: Ent, req: &ActionRequest) -> bool {
    let (who, spot, piercing) = match req.kind() {
        "clothing:pierce" => {
            let who = pierced_whom(sim, actor, req);
            (who, pierce_spot(sim, who, req), true)
        }
        "clothing:put_on" | "clothing:take_off" => {
            let Some(&j) = req.targets.first() else {
                return false;
            };
            if jewelry(sim, j).is_none() {
                return false;
            }
            match worn_jewelry(sim, j) {
                Some(w) => (w.by, Some(w.at), false),
                None => {
                    let who = req
                        .targets
                        .iter()
                        .skip(1)
                        .copied()
                        .find(|e| life::is_person(sim, *e))
                        .unwrap_or(actor);
                    (who, spot_param(req), false)
                }
            }
        }
        _ => return false,
    };
    let Some(spot) = spot else { return false };
    spot.part == "genitals" || (spot.part.ends_with("breast") && (piercing || who != actor))
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.tag::<PiercingNeedle>("clothing:PiercingNeedle")?;
    sim.world
        .component::<PiercingNeedle>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    let close = sim.on_event("clothing:piercing_close", |sim, ev| {
        let who = ev.subject;
        if !sim.is_alive(who) {
            return;
        }
        let mut p = piercings(sim, who);
        let Some(i) = p.closing.iter().position(|c| c.event == ev.id) else {
            return;
        };
        let c = p.closing.remove(i);
        if worn_at(sim, who, &c.spot).is_empty() {
            p.holes.retain(|h| h != &c.spot);
            p.healing.retain(|h| h.spot != c.spot);
        }
        who.view(&sim.world).set(p);
    })?;
    sim.insert_res(Kinds { close });
    agency::define(
        sim,
        ActionDef::new("clothing:pierce")
            .of(worldsim_base::builtin::USE)
            .by(&["clothing:PiercingNeedle"])
            .form(
                Form::new()
                    .object("needle", &["clothing:PiercingNeedle"])
                    .slot(Slot::new("with", &["clothing:Jewelry"]))
                    .slot(Slot::new("on", &["base:Person"]).optional())
                    .refs(Slot::new("in", &["base:BodyPart"]).optional())
                    .implicit("part", ParamKind::Text)
                    .implicit("feature", ParamKind::Text),
            )
            .validate(validate_pierce)
            .duration(|_, _, _, _| Duration::mins(10))
            .effect(|sim, actor, req, _| {
                pierce(sim, actor, req);
                Step::Done
            }),
    )?;
    Ok(())
}
