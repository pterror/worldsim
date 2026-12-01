//! Changing one's looks, for oneself or someone else: shaving, cutting hair, dyeing it, doing it up,
//! brushing teeth and tattooing; and the upkeep NPCs do from how they keep themselves ([`looks::Keeps`]).
//!
//! - `body:shave` `[razor]` or `[razor, person]`, `region`.
//! - `body:cut_hair` `[scissors or clippers]` or `[tool, person]`; `cut` (a `body:HairCut`), `length` (mm),
//!   `region` (`scalp`, or `face` for a beard).
//! - `body:dye_hair` `[dye]` or `[dye, person]`. The dye is used up.
//! - `body:do_hair` `[accessories…]` refs `[person]`; `style` (a `body:HairStyle`). Accessories that hold
//!   go into the hair; `style/loose` takes them all out.
//! - `body:brush_teeth` `[toothbrush]`, at a sink.
//! - `body:tattoo` `[machine]` or `[machine, person]` refs `[body part]`; `design` (a `body:Motif`). An
//!   hour a step; stopping early leaves it unfinished.
//!
//! Putting an accessory in one's hair or taking it out alone is putting it on or taking it off
//! (`clothing:put_on`, `clothing:take_off`), through [`put_in_hair`] and [`take_from_hair`].

use crate::looks::{self, InHair, Looks, Mark, MarkKind};
use crate::{basics, getter, injury, items_near, reachable};
use flecs_ecs::prelude::*;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::rich::Rich;
use worldsim_base::{Refusal, body as bbody, calendar, decide, life, space};
use worldsim_engine::{Duration, Ent, Sim};

getter!(fn in_hair -> InHair);

const REGIONS: [&str; 6] = ["scalp", "face", "armpits", "legs", "pubic", "chest"];

fn name(sim: &Sim, e: Ent) -> String {
    life::display_name(sim, e)
}

fn param_str<'a>(req: &'a ActionRequest, key: &str) -> Option<&'a str> {
    req.params.get(key).and_then(|v| v.as_str())
}

/// Whose looks a request changes: the person among its targets after the tool, else the actor.
fn whom(sim: &Sim, actor: Ent, req: &ActionRequest) -> Ent {
    req.targets
        .iter()
        .chain(req.refs.iter())
        .copied()
        .find(|e| life::is_person(sim, *e))
        .unwrap_or(actor)
}

fn present(sim: &Sim, actor: Ent, who: Ent) -> Result<(), Refusal> {
    if who != actor && space::place_of(sim, who) != space::place_of(sim, actor) {
        return Err(Refusal::new("base:not_present", name(sim, who)));
    }
    Ok(())
}

fn tool<T: ComponentId>(
    sim: &Sim,
    actor: Ent,
    req: &ActionRequest,
    code: &str,
) -> Result<Ent, Refusal> {
    let t = *req
        .targets
        .first()
        .ok_or_else(|| Refusal::new("base:bad_request", "expects a tool first"))?;
    if !t.view(&sim.world).has(T::id()) {
        return Err(Refusal::new(code, name(sim, t)));
    }
    if !reachable(sim, actor, t) {
        return Err(Refusal::new("base:out_of_reach", name(sim, t)));
    }
    Ok(t)
}

fn grooming_min(sim: &Sim, t: Ent) -> f32 {
    t.view(&sim.world)
        .try_cloned::<&basics::Grooming>()
        .map(|g| g.min_mm)
        .unwrap_or(f32::MAX)
}

fn def_param<T>(sim: &Sim, req: &ActionRequest, key: &str) -> Option<(Ent, T)>
where
    T: ComponentId + DataComponent + Clone + ComponentType<flecs_ecs::core::Struct>,
{
    let id = param_str(req, key)?;
    let e = sim.def(id)?;
    let v = e.view(&sim.world).try_cloned::<&T>()?;
    Some((e, v))
}

fn set_looks(sim: &Sim, who: Ent, l: Looks) {
    who.view(&sim.world).set(l);
}

// ----- hair accessories ------------------------------------------------------------------------------------

/// Whether `actor` can put `item` in `who`'s hair.
pub fn check_in_hair(sim: &Sim, actor: Ent, who: Ent, item: Ent) -> Result<(), Refusal> {
    if !item.view(&sim.world).has(looks::HairAccessory::id()) {
        return Err(Refusal::new("body:not_for_hair", name(sim, item)));
    }
    if in_hair(sim, item).is_some() {
        return Err(Refusal::new("clothing:being_worn", name(sim, item)));
    }
    if !reachable(sim, actor, item) {
        return Err(Refusal::new("base:out_of_reach", name(sim, item)));
    }
    present(sim, actor, who)?;
    if basics::hair_length(sim, who, "scalp") < 20.0 {
        return Err(Refusal::new("body:hair_too_short", name(sim, who)));
    }
    Ok(())
}

pub fn put_in_hair(sim: &mut Sim, who: Ent, item: Ent) {
    item.view(&sim.world).set(InHair { by: who });
    space::put_in(sim, item, who);
}

/// Takes an accessory out of whoever's hair it is in, into `to` (the hands of whoever takes it out, or a
/// container).
pub fn take_from_hair(sim: &mut Sim, item: Ent, to: Ent) {
    let Some(h) = in_hair(sim, item) else { return };
    item.view(&sim.world).remove(InHair::id());
    space::put_in(sim, item, to);
    // A style held by what came out falls down when nothing else holds it.
    if let Some(mut l) = looks::looks(sim, h.by)
        && let Some(s) = l.hair.style
        && looks::get::<looks::HairStyle>(sim, s.style).is_some_and(|st| st.hold)
        && !looks::accessories(sim, h.by).iter().any(|a| holds(sim, *a))
    {
        l.hair.style = None;
        set_looks(sim, h.by, l);
    }
}

pub fn worn_in_hair(sim: &Sim, item: Ent) -> Option<Ent> {
    in_hair(sim, item).map(|h| h.by)
}

fn holds(sim: &Sim, item: Ent) -> bool {
    item.view(&sim.world)
        .try_cloned::<&looks::HairAccessory>()
        .is_some_and(|a| a.holds)
}

// ----- validation and effects --------------------------------------------------------------------------------

fn validate_shave(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let t = tool::<basics::Grooming>(sim, actor, req, "body:no_tool")?;
    if grooming_min(sim, t) > 3.0 {
        return Err(Refusal::new("body:no_tool", name(sim, t)));
    }
    let who = whom(sim, actor, req);
    present(sim, actor, who)?;
    let region = param_str(req, "region").unwrap_or("");
    if !basics::grows_hair(sim, who, region) {
        return Err(Refusal::new("body:no_such_hair", region.to_string()));
    }
    Ok(())
}

fn shave(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let who = whom(sim, actor, req);
    let region = param_str(req, "region").unwrap_or("").to_string();
    let min = grooming_min(sim, req.targets[0]);
    basics::cut_hair(sim, who, &region, min);
    if region == "scalp"
        && let Some(mut l) = looks::looks(sim, who)
    {
        l.hair.cut = sim.def("body:cut/shaved");
        l.hair.style = None;
        set_looks(sim, who, l);
    }
    // A razor nicks now and then, more on someone else and on shins.
    if min < 1.0 {
        let mut rng = crate::person_rng(sim, who, 0x5A7E ^ sim.now().0 as u64);
        let risk =
            if who == actor { 0.04 } else { 0.08 } * if region == "legs" { 1.5 } else { 1.0 };
        if rng.unit() < risk {
            let part = match region.as_str() {
                "face" | "scalp" => "head",
                "legs" => "left_lower_leg",
                "armpits" => "left_upper_arm",
                "pubic" => "pelvis",
                _ => "torso",
            };
            injury::injure(
                sim,
                who,
                injury::Injury {
                    part_key: part.into(),
                    mechanism: injury::Mechanism::Cut,
                    length_mm: 4.0,
                    depth_mm: 0.4,
                    by: Some(actor),
                    ..Default::default()
                },
            );
        }
    }
}

/// What a cut request comes to: the length to cut to, from what was asked.
fn cut_target(sim: &Sim, who: Ent, req: &ActionRequest) -> f32 {
    let region = param_str(req, "region").unwrap_or("scalp");
    let now = basics::hair_length(sim, who, region);
    if let Some(mm) = req.params.get("length").and_then(|v| v.as_f64()) {
        return mm as f32;
    }
    match def_param::<looks::HairCut>(sim, req, "cut") {
        Some((_, c)) => c.typical_mm.min(now),
        None => now * 0.85,
    }
}

fn validate_cut(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let t = tool::<basics::Grooming>(sim, actor, req, "body:no_tool")?;
    let who = whom(sim, actor, req);
    present(sim, actor, who)?;
    let region = param_str(req, "region").unwrap_or("scalp");
    if !matches!(region, "scalp" | "face") || !basics::grows_hair(sim, who, region) {
        return Err(Refusal::new("body:no_such_hair", region.to_string()));
    }
    let to = cut_target(sim, who, req);
    if to + 0.5 >= basics::hair_length(sim, who, region) {
        return Err(Refusal::new("body:hair_too_short", name(sim, who)));
    }
    if to < grooming_min(sim, t) {
        return Err(Refusal::new("body:no_tool", name(sim, t)));
    }
    if let Some((_, c)) = def_param::<looks::HairCut>(sim, req, "cut") {
        let texture = looks::looks(sim, who)
            .map(|l| l.hair.texture)
            .unwrap_or_default();
        if !c.textures.is_empty() && !c.textures.contains(&texture) {
            return Err(Refusal::new("body:wrong_hair", c.label));
        }
    }
    Ok(())
}

fn cut(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let who = whom(sim, actor, req);
    let region = param_str(req, "region").unwrap_or("scalp").to_string();
    let to = cut_target(sim, who, req);
    basics::cut_hair(sim, who, &region, to);
    if region == "scalp" {
        let freed = looks::accessories(sim, who);
        for a in freed {
            take_from_hair(sim, a, actor);
        }
        if let Some(mut l) = looks::looks(sim, who) {
            if let Some((c, _)) = def_param::<looks::HairCut>(sim, req, "cut") {
                l.hair.cut = Some(c);
            }
            l.hair.style = None;
            set_looks(sim, who, l);
        }
    }
}

/// The depth dye comes out at on hair of depth `on`, and whether it came out brassy.
pub fn dye_result(dye: &looks::HairDye, target_depth: u8, on: u8) -> (u8, bool) {
    match dye.kind {
        looks::DyeKind::Bleach => {
            let d = (on + dye.lift).min(10);
            (d, d < 9)
        }
        looks::DyeKind::Permanent => {
            if target_depth > on + 2 {
                (on + 2, true)
            } else {
                (target_depth, false)
            }
        }
        _ => (target_depth, false),
    }
}

fn validate_dye(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    tool::<looks::HairDye>(sim, actor, req, "body:not_dye")?;
    let who = whom(sim, actor, req);
    present(sim, actor, who)?;
    if basics::hair_length(sim, who, "scalp") < 3.0 {
        return Err(Refusal::new("body:hair_too_short", name(sim, who)));
    }
    Ok(())
}

fn dye(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let who = whom(sim, actor, req);
    let item = req.targets[0];
    let Some(d) = item.view(&sim.world).try_cloned::<&looks::HairDye>() else {
        return;
    };
    let Some(mut l) = looks::looks(sim, who) else {
        return;
    };
    let target = looks::shade(sim, d.shade).unwrap_or_default();
    let natural = looks::shade(sim, l.hair.natural).unwrap_or_default();
    let on = match (l.hair.dye, looks::dyed_lengths(sim, who, &l.hair)) {
        (Some(prev), Some(_)) if looks::dye_strength(&l.hair) > 0.5 => prev.depth,
        _ => natural.depth,
    };
    let (depth, brassy) = dye_result(&d, target.depth, on);
    l.hair.dye = Some(looks::Dye {
        shade: d.shade,
        kind: d.kind,
        at: sim.now(),
        depth,
        over: on,
        washes: 0,
        brassy,
    });
    set_looks(sim, who, l);
    sim.delete(item);
}

fn style_minutes(s: &looks::HairStyle) -> u64 {
    match s.lasts_h {
        x if x > 500.0 => 240,
        x if x >= 24.0 => 10,
        x if x <= 0.0 => 1,
        _ => 3,
    }
}

fn validate_do_hair(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let who = whom(sim, actor, req);
    present(sim, actor, who)?;
    let (_, style) = def_param::<looks::HairStyle>(sim, req, "style")
        .ok_or_else(|| Refusal::new("base:bad_request", "expects a style"))?;
    let l = looks::looks(sim, who).ok_or_else(|| Refusal::new("body:no_such_hair", "scalp"))?;
    if basics::hair_length(sim, who, "scalp") < style.min_mm {
        return Err(Refusal::new("body:hair_too_short", name(sim, who)));
    }
    if !style.textures.is_empty() && !style.textures.contains(&l.hair.texture) {
        return Err(Refusal::new("body:wrong_hair", style.label));
    }
    for &a in req.targets.iter().filter(|e| !life::is_person(sim, **e)) {
        check_in_hair(sim, actor, who, a)?;
    }
    if style.hold
        && !req.targets.iter().any(|a| holds(sim, *a))
        && !looks::accessories(sim, who).iter().any(|a| holds(sim, *a))
    {
        return Err(Refusal::new("body:nothing_to_hold_hair", style.label));
    }
    Ok(())
}

fn do_hair(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let who = whom(sim, actor, req);
    let Some((s, style)) = def_param::<looks::HairStyle>(sim, req, "style") else {
        return;
    };
    if style.min_mm <= 0.0 {
        for a in looks::accessories(sim, who) {
            take_from_hair(sim, a, actor);
        }
    } else {
        let items: Vec<Ent> = req
            .targets
            .iter()
            .copied()
            .filter(|e| !life::is_person(sim, *e))
            .collect();
        for a in items {
            put_in_hair(sim, who, a);
        }
    }
    if let Some(mut l) = looks::looks(sim, who) {
        l.hair.style = Some(looks::Styled {
            style: s,
            at: sim.now(),
            slept: false,
        });
        set_looks(sim, who, l);
    }
}

fn validate_brush(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    tool::<looks::Toothbrush>(sim, actor, req, "body:not_toothbrush")?;
    if items_near(sim, actor, |e| e.view(&sim.world).has(basics::Washer::id())).is_empty() {
        return Err(Refusal::new("body:no_sink", name(sim, actor)));
    }
    Ok(())
}

// ----- tattoos ----------------------------------------------------------------------------------------------

/// The body part a tattoo goes on, and the feature on it.
fn tattoo_site(sim: &Sim, who: Ent, req: &ActionRequest) -> Option<(String, String)> {
    if let (Some(p), Some(f)) = (param_str(req, "part"), param_str(req, "feature")) {
        return Some((p.to_string(), f.to_string()));
    }
    let motif = def_param::<looks::Motif>(sim, req, "design").map(|(_, m)| m);
    let part = req
        .refs
        .iter()
        .find(|e| e.view(&sim.world).has(bbody::BodyPart::id()))
        .and_then(|p| bbody::part_key(sim, *p));
    match (part, motif) {
        (Some(part), m) => {
            let feature = m
                .and_then(|m| m.sites.iter().find(|s| s.0 == part).map(|s| s.1.clone()))
                .or_else(|| param_str(req, "feature").map(String::from))
                .or_else(|| {
                    let p = bbody::part(sim, who, &part)?;
                    let kind = p.view(&sim.world).try_cloned::<&bbody::PartKind>()?;
                    kind.features.first().cloned()
                })
                .unwrap_or_default();
            Some((part, feature))
        }
        (None, Some(m)) => {
            let taken = looks::looks(sim, who).map(|l| l.marks).unwrap_or_default();
            m.sites
                .iter()
                .find(|s| !taken.iter().any(|x| x.part == s.0 && x.feature == s.1))
                .cloned()
        }
        _ => None,
    }
}

fn tattoo_steps(sim: &Sim, req: &ActionRequest) -> u32 {
    let size = def_param::<looks::Motif>(sim, req, "design")
        .map(|(_, m)| m.size_mm)
        .unwrap_or(50.0);
    ((size / 50.0).ceil() as u32).clamp(1, 12)
}

fn validate_tattoo(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    tool::<looks::TattooKit>(sim, actor, req, "body:no_tool")?;
    let who = whom(sim, actor, req);
    present(sim, actor, who)?;
    def_param::<looks::Motif>(sim, req, "design")
        .ok_or_else(|| Refusal::new("base:bad_request", "expects a design"))?;
    if !life::is_adult(sim, who) {
        return Err(Refusal::new("body:too_young", name(sim, who)));
    }
    if crate::condition(sim, who).is_some_and(|c| !c.conscious) {
        return Err(Refusal::new("body:unconscious", name(sim, who)));
    }
    let (part, feature) =
        tattoo_site(sim, who, req).ok_or_else(|| Refusal::new("body:no_room", name(sim, who)))?;
    if bbody::part(sim, who, &part).is_none() {
        return Err(Refusal::new("body:anatomy", part));
    }
    if crate::appear::cover(sim, actor, who).visible(&part, Some(&feature)) < 0.5 && who != actor {
        return Err(Refusal::new(
            "body:covered",
            looks::site_words(&part, &feature),
        ));
    }
    let l = looks::looks(sim, who).unwrap_or_default();
    let finished_there = |m: &Mark| {
        m.kind == MarkKind::Tattoo && m.part == part && m.feature == feature && m.done >= 1.0
    };
    if l.marks.iter().any(finished_there) {
        return Err(Refusal::new(
            "body:no_room",
            looks::site_words(&part, &feature),
        ));
    }
    Ok(())
}

fn tattoo_step(sim: &mut Sim, actor: Ent, req: &ActionRequest, step: u32) -> Step {
    let who = whom(sim, actor, req);
    let Some((motif, m)) = def_param::<looks::Motif>(sim, req, "design") else {
        return Step::Done;
    };
    let Some((part, feature)) = tattoo_site(sim, who, req) else {
        return Step::Done;
    };
    let steps = tattoo_steps(sim, req);
    let started = agency::doing(sim, actor)
        .map(|d| d.started)
        .unwrap_or(sim.now());
    let colorful = req
        .params
        .get("color")
        .and_then(|v| v.as_bool())
        .unwrap_or(m.colorful);
    // How well it comes out follows the tattooist's dexterity now; there is no tattooing skill to learn.
    let dexterity = crate::condition(sim, actor)
        .map(|c| c.dexterity)
        .unwrap_or(1.0);
    if let Some(mut l) = looks::looks(sim, who) {
        let fraction = (step + 1) as f32 / steps as f32;
        match l.marks.iter_mut().find(|x| {
            x.kind == MarkKind::Tattoo && x.part == part && x.feature == feature && x.at == started
        }) {
            Some(x) => x.done = fraction,
            None => l.marks.push(Mark {
                kind: MarkKind::Tattoo,
                def: Some(motif),
                part: part.clone(),
                feature: feature.clone(),
                size_mm: m.size_mm,
                at: started,
                colorful,
                skill: (0.35 + 0.5 * dexterity).min(0.9),
                lasting: false,
                done: fraction,
            }),
        }
        set_looks(sim, who, l);
    }
    let area = m.size_mm * m.size_mm * 0.5 / steps as f32;
    injury::injure(
        sim,
        who,
        injury::Injury {
            part_key: part,
            feature: Some(feature),
            mechanism: injury::Mechanism::Abrasion,
            length_mm: 0.0,
            depth_mm: 0.8,
            area_mm2: area,
            by: Some(actor),
            ..Default::default()
        },
    );
    if step + 1 < steps {
        Step::Continue
    } else {
        Step::Done
    }
}

// ----- registration ----------------------------------------------------------------------------------------------

fn hour(sim: &Sim) -> u32 {
    calendar::to_civil(sim.now()).hour
}

/// What someone does to keep up their looks, from how they keep them: brushing teeth morning and night,
/// and in the morning shaving what they keep shaved, doing their usual style, and redoing a grown-out cut
/// or grown-out roots when the things for it are at hand.
fn upkeep(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    let h = hour(sim);
    let morning = (6..11).contains(&h);
    if !morning && !(20..24).contains(&h) {
        return;
    }
    let Some(l) = looks::looks(sim, who) else {
        return;
    };
    let now = sim.now();
    let brush_due = (now.0 - l.mouth.brushed_at.0) as f64 / 3_600_000.0 > 9.0;
    let shave_due: Option<&String> = l.keeps.shaves.iter().find(|r| {
        let due = match r.as_str() {
            "face" => 0.8,
            "scalp" => 2.0,
            _ => 2.5,
        };
        basics::hair_length(sim, who, r) >= due
    });
    let style_due = l.keeps.style.and_then(|style| {
        let st = looks::get::<looks::HairStyle>(sim, style)?;
        let fresh = l.hair.style.is_some_and(|s| {
            s.style == style
                && !s.slept
                && (now.0 - s.at.0) as f32 / 3_600_000.0 < st.lasts_h.max(1.0)
        });
        (st.min_mm > 0.0 && !fresh).then_some((style, st))
    });
    let cut_due = l.keeps.cut.and_then(|c| {
        let cut = looks::get::<looks::HairCut>(sim, c)?;
        (basics::hair_length(sim, who, "scalp") > cut.max_mm * 1.3).then_some((c, cut))
    });
    let dye_due = l
        .keeps
        .dye
        .filter(|_| looks::dyed_lengths(sim, who, &l.hair).is_none_or(|(roots, _)| roots > 25.0));
    let morning_due =
        shave_due.is_some() || style_due.is_some() || cut_due.is_some() || dye_due.is_some();
    if !brush_due && !(morning && morning_due) {
        return;
    }
    let items = items_near(sim, who, |e| worldsim_base::access::permitted(sim, who, e));
    let grooming = |e: &Ent| e.view(&sim.world).try_cloned::<&basics::Grooming>();
    if brush_due
        && let Some(b) = items
            .iter()
            .find(|e| e.view(&sim.world).has(looks::Toothbrush::id()))
        && items
            .iter()
            .any(|e| e.view(&sim.world).has(basics::Washer::id()))
    {
        out.push(ActionRequest::new("body:brush_teeth").target(*b));
    } else if brush_due
        && let Some(here) = space::place_of(sim, who)
        && let Some(p) = crate::nearest_with(sim, here, 2, |e| {
            e.view(&sim.world).has(looks::Toothbrush::id())
                && worldsim_base::access::permitted(sim, who, e)
        })
    {
        out.push(
            ActionRequest::new("base:go")
                .target(p)
                .param("purpose", "body:brush_teeth"),
        );
    }
    if !morning {
        return;
    }
    if let Some(region) = shave_due
        && let Some(r) = items
            .iter()
            .find(|e| grooming(e).is_some_and(|g| g.min_mm < 1.0))
    {
        out.push(
            ActionRequest::new("body:shave")
                .target(*r)
                .param("region", region.as_str()),
        );
    }
    if let Some((style, st)) = style_due {
        let mut req = ActionRequest::new("body:do_hair")
            .param("style", sim.defs.name_of(style).unwrap_or_default());
        let held = looks::accessories(sim, who).iter().any(|a| holds(sim, *a));
        let tie = items
            .iter()
            .find(|a| holds(sim, **a) && in_hair(sim, **a).is_none());
        match tie {
            Some(a) if st.hold && !held => {
                req = req.target(*a);
                out.push(req);
            }
            _ if !st.hold || held => out.push(req),
            _ => {}
        }
    }
    if let Some((c, cut)) = cut_due
        && let Some(t) = items
            .iter()
            .find(|e| grooming(e).is_some_and(|g| g.min_mm <= cut.typical_mm && g.min_mm > 0.0))
    {
        out.push(
            ActionRequest::new("body:cut_hair")
                .target(*t)
                .param("cut", sim.defs.name_of(c).unwrap_or_default()),
        );
    }
    if let Some(shade) = dye_due
        && let Some(d) = items.iter().find(|e| {
            e.view(&sim.world)
                .try_cloned::<&looks::HairDye>()
                .is_some_and(|d| d.shade == shade)
        })
    {
        out.push(ActionRequest::new("body:dye_hair").target(*d));
    }
}

fn appraise(sim: &Sim, who: Ent, req: &ActionRequest) -> f64 {
    let Some(l) = looks::looks(sim, who) else {
        return 0.0;
    };
    match req.action.as_str() {
        "body:brush_teeth" => {
            let since = (sim.now().0 - l.mouth.brushed_at.0) as f64 / 3_600_000.0;
            0.25 + ((since - 9.0) / 15.0).clamp(0.0, 0.6)
        }
        "body:shave" => 0.2,
        "body:do_hair" => 0.3,
        "body:cut_hair" => 0.05,
        "body:dye_hair" => 0.05,
        "base:go" if param_str(req, "purpose") == Some("body:brush_teeth") => 0.2,
        _ => 0.0,
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    let tool_and_person = |hint: &str, names: &[&str]| {
        Form::new()
            .object(hint, names)
            .slot(Slot::new("on", &["base:Person"]).optional())
    };
    let regions = || ParamKind::Choice {
        options: REGIONS.map(String::from).to_vec(),
    };

    agency::define(
        sim,
        ActionDef::new("body:shave")
            .form(tool_and_person("razor", &["body:Grooming"]).param("region", regions(), false))
            .validate(validate_shave)
            .duration(|_, _, req, _| match param_str(req, "region") {
                Some("legs") => Duration::mins(12),
                Some("scalp") => Duration::mins(15),
                Some("armpits") => Duration::mins(3),
                _ => Duration::mins(6),
            })
            .effect(|sim, actor, req, _| {
                shave(sim, actor, req);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:cut_hair")
            .form(
                tool_and_person("scissors or clippers", &["body:Grooming"])
                    .param(
                        "cut",
                        ParamKind::Def {
                            with_any: vec!["body:HairCut".into()],
                        },
                        true,
                    )
                    .param(
                        "length",
                        ParamKind::Number {
                            unit: "mm".into(),
                            min: Some(0.0),
                            max: None,
                            default: None,
                        },
                        true,
                    )
                    .implicit(
                        "region",
                        ParamKind::Choice {
                            options: vec!["scalp".into(), "face".into()],
                        },
                    ),
            )
            .validate(validate_cut)
            .duration(|sim, actor, req, _| {
                let other = whom(sim, actor, req) != actor;
                match (param_str(req, "region"), other) {
                    (Some("face"), _) => Duration::mins(8),
                    (_, true) => Duration::mins(30),
                    _ => Duration::mins(20),
                }
            })
            .effect(|sim, actor, req, _| {
                cut(sim, actor, req);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:dye_hair")
            .form(tool_and_person("hair dye", &["body:HairDye"]))
            .validate(validate_dye)
            .duration(|sim, _, req, _| {
                match req
                    .targets
                    .first()
                    .and_then(|d| d.view(&sim.world).try_cloned::<&looks::HairDye>())
                    .map(|d| d.kind)
                {
                    Some(looks::DyeKind::Bleach) => Duration::mins(60),
                    Some(looks::DyeKind::Temporary) => Duration::mins(5),
                    Some(looks::DyeKind::Semi) => Duration::mins(35),
                    _ => Duration::mins(45),
                }
            })
            .effect(|sim, actor, req, _| {
                dye(sim, actor, req);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:do_hair")
            .form(
                Form::new()
                    .slot(Slot::new("with", &["body:HairAccessory"]).optional().many())
                    .refs(Slot::new("on", &["base:Person"]).optional())
                    .param(
                        "style",
                        ParamKind::Def {
                            with_any: vec!["body:HairStyle".into()],
                        },
                        false,
                    ),
            )
            .validate(validate_do_hair)
            .duration(|sim, _, req, _| {
                let m = def_param::<looks::HairStyle>(sim, req, "style")
                    .map(|(_, s)| style_minutes(&s))
                    .unwrap_or(2);
                Duration::mins(m)
            })
            .effect(|sim, actor, req, _| {
                do_hair(sim, actor, req);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:brush_teeth")
            .form(Form::new().object("toothbrush", &["body:Toothbrush"]))
            .validate(validate_brush)
            .duration(|_, _, _, _| Duration::secs(120))
            .effect(|sim, actor, _, _| {
                looks::brushed(sim, actor, 0.8);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:tattoo")
            .form(
                tool_and_person("tattoo machine", &["body:TattooKit"])
                    .refs(Slot::new("on", &["base:BodyPart"]).optional())
                    .param(
                        "design",
                        ParamKind::Def {
                            with_any: vec!["body:Motif".into()],
                        },
                        false,
                    )
                    .param("color", ParamKind::Flag, true)
                    .implicit("part", ParamKind::Text)
                    .implicit("feature", ParamKind::Text),
            )
            // Where it goes is settled before the first line is inked.
            .infer(|sim, actor, req| {
                let who = whom(sim, actor, req);
                if param_str(req, "part").is_none()
                    && let Some((p, f)) = tattoo_site(sim, who, req)
                {
                    *req = req.clone().param("part", p).param("feature", f);
                }
            })
            .validate(validate_tattoo)
            .duration(|sim, _, req, step| {
                let steps = tattoo_steps(sim, req);
                if step + 1 < steps {
                    Duration::mins(60)
                } else {
                    let size = def_param::<looks::Motif>(sim, req, "design")
                        .map(|(_, m)| m.size_mm)
                        .unwrap_or(50.0);
                    let rest = (size / 50.0 * 60.0) as u64 % 60;
                    Duration::mins(rest.max(30))
                }
            })
            .effect(tattoo_step),
    )?;

    // Shaving or doing anything to someone else's genitals or pubic hair is sexual.
    agency::add_sexual_classifier(sim, |sim, actor, req| match req.action.as_str() {
        "body:shave" => param_str(req, "region") == Some("pubic") && whom(sim, actor, req) != actor,
        "body:tattoo" => {
            let who = whom(sim, actor, req);
            tattoo_site(sim, who, req).is_some_and(|(p, f)| p == "genitals" || f == "groin")
        }
        _ => false,
    });

    // Sleep musses a daily style; washing the body washes the hair.
    sim.subscribe::<agency::ActionCompleted>(|sim, s| match s.request.action.as_str() {
        "needs:sleep" => looks::slept(sim, s.actor),
        "body:wash" if param_str(&s.request, "what") == Some("body") => {
            for a in looks::hair_washed(sim, s.actor) {
                take_from_hair(sim, a, s.actor);
            }
        }
        _ => {}
    });

    worldsim_base::present::add_phraser(sim, |sim, actor, req| {
        let who = whom(sim, actor, req);
        let whose = if who == actor {
            "your".to_string()
        } else {
            format!("{}'s", name(sim, who))
        };
        let words = match req.action.as_str() {
            "body:shave" => {
                let region = param_str(req, "region")?;
                let what = match region {
                    "scalp" => "head".to_string(),
                    "pubic" => "pubic hair".to_string(),
                    r => r.to_string(),
                };
                format!("shave {whose} {what}")
            }
            "body:cut_hair" => match param_str(req, "region") {
                Some("face") => format!("trim {whose} beard"),
                _ => match def_param::<looks::HairCut>(sim, req, "cut") {
                    Some((_, c)) => format!(
                        "give {} a {}",
                        if who == actor {
                            "yourself".to_string()
                        } else {
                            name(sim, who)
                        },
                        c.label
                    ),
                    None => format!("cut {whose} hair"),
                },
            },
            "body:dye_hair" => {
                let d = req
                    .targets
                    .first()?
                    .view(&sim.world)
                    .try_cloned::<&looks::HairDye>()?;
                let sh = looks::shade(sim, d.shade)?;
                if d.kind == looks::DyeKind::Bleach {
                    format!("bleach {whose} hair")
                } else {
                    format!("dye {whose} hair {}", sh.label)
                }
            }
            "body:do_hair" => {
                let (_, s) = def_param::<looks::HairStyle>(sim, req, "style")?;
                if s.min_mm <= 0.0 {
                    format!("let {whose} hair down")
                } else {
                    format!("put {whose} hair {}", s.label.trim_start_matches("worn "))
                }
            }
            "body:brush_teeth" => "brush your teeth".to_string(),
            "body:tattoo" => {
                let (_, m) = def_param::<looks::Motif>(sim, req, "design")?;
                format!(
                    "tattoo a {} on {}",
                    m.label,
                    if who == actor {
                        "yourself".to_string()
                    } else {
                        name(sim, who)
                    }
                )
            }
            _ => return None,
        };
        Some(Rich::text(words))
    });

    decide::add_proposer(sim, upkeep);
    decide::add_appraiser(sim, appraise);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dye_lifts_only_so_far() {
        let perm = looks::HairDye {
            shade: Ent::default(),
            kind: looks::DyeKind::Permanent,
            lift: 0,
        };
        assert_eq!(dye_result(&perm, 3, 5), (3, false));
        assert_eq!(dye_result(&perm, 8, 3), (5, true));
        let bleach = looks::HairDye {
            kind: looks::DyeKind::Bleach,
            lift: 4,
            ..perm.clone()
        };
        assert_eq!(dye_result(&bleach, 10, 3), (7, true));
        assert_eq!(dye_result(&bleach, 10, 6), (10, false));
    }
}
