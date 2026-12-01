//! Dressing, undressing and adjusting, for the player and NPCs alike.
//!
//! - `clothing:put_on` `[garment]` or `[garment, wearer]`; `mode` (`normal`, `waist`, `waist_front`,
//!   `draped`), `fastened` (default true), `pull` (mm).
//! - `clothing:take_off` `[garment]`, optionally `[garment, into]`.
//! - `clothing:change` `[garments…]` with `off`: takes off the first `off` garments (outermost first),
//!   then puts on the rest (innermost first); a wardrobe or hamper among the targets gets what comes off.
//! - `clothing:adjust` `[garment]` with `how`: `pull_down`, `pull_up` (`mm`), `restore`, `off_shoulder`
//!   and `on_shoulder` (`side`: left, right, both), `under_breasts`, `over_breasts`, `fasten`, `unfasten`
//!   (`to`: a level to undo down to), `hood_up`, `hood_down`.
//! - `clothing:insert_jewelry` `[jewelry]` or `[jewelry, wearer]` with `part` and `feature`; through
//!   whatever covers the piercing unless `through` is false. `clothing:remove_jewelry` `[jewelry]`.
//! - `clothing:look` `[person]`: a deliberate look, close and from in front (or `view`).
//!
//! Whether a garment can go on is physical: its opening must pass the head, hips, hands or feet at its
//! largest stretch; a fastening that will not close leaves it open; an inner layer cannot go on under an
//! outer one already worn over the same part. What it then does on the body is the fit's business.
//!
//! Erotic garments, and adjustments that bare someone else's breasts or genitals, are sexual: the
//! registry's invariant check then covers the wearer.

use crate::care;
use crate::figure::{Figure, Lv};
use crate::fit::{self, Flag, Spec};
use crate::kind::*;
use crate::look::{Distance, View};
use crate::wear::{self, Cause};
use flecs_ecs::prelude::*;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::form::{Form, ParamKind, Slot};
use worldsim_base::quantity::Level;
use worldsim_base::{Refusal, life, space};
use worldsim_engine::{Duration, Ent, EventId, Sim};

fn refuse(code: &str, detail: impl Into<String>) -> Refusal {
    Refusal::new(code, detail)
}

fn name(sim: &Sim, e: Ent) -> String {
    life::display_name(sim, e)
}

/// The wearer a request is about: a person among the targets after the first, or the actor.
fn wearer(sim: &Sim, actor: Ent, req: &ActionRequest) -> Ent {
    req.targets
        .iter()
        .skip(1)
        .copied()
        .find(|e| sim.is_alive(*e) && life::is_person(sim, *e))
        .unwrap_or(actor)
}

fn present(sim: &Sim, actor: Ent, who: Ent) -> Result<(), Refusal> {
    if actor == who {
        return Ok(());
    }
    if !life::is_person(sim, who) || space::place_of(sim, who) != space::place_of(sim, actor) {
        return Err(refuse("base:out_of_reach", name(sim, who)));
    }
    Ok(())
}

/// Which parts of the body a garment covers, to decide what is over what.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Region {
    upper: bool,
    lower: bool,
    feet: bool,
    hands: bool,
    head: bool,
}

impl Region {
    fn overlaps(self, o: Region) -> bool {
        (self.upper && o.upper)
            || (self.lower && o.lower)
            || (self.feet && o.feet)
            || (self.hands && o.hands)
            || (self.head && o.head)
    }
}

fn region(sim: &Sim, g: Ent) -> Region {
    let k = wear::garment(sim, g).unwrap_or_default();
    let v = g.view(&sim.world);
    let tube = v.try_cloned::<&Tube>();
    let covers = v
        .try_cloned::<&Covers>()
        .map(|c| c.spots)
        .unwrap_or_default();
    let has = |s: &str| covers.iter().any(|c| c == s);
    let legtube = v.has(LegTube::id());
    let legs = v.try_cloned::<&Legs>();
    Region {
        upper: matches!(k.hang, Hang::Shoulders | Hang::Neck | Hang::Chest),
        lower: k.hang == Hang::Waist || legs.is_some() || tube.is_some_and(|t| t.hem >= Lv::Crotch),
        feet: has("feet")
            || legtube
            || legs.is_some_and(|l| l.inseam > 700.0 && k.role == Role::Legwear),
        hands: has("hands"),
        head: has("head"),
    }
}

fn mode_of(req: &ActionRequest) -> Mode {
    match req.params.get("mode").and_then(|v| v.as_str()) {
        Some("waist") => Mode::Waist,
        Some("waist_front") => Mode::WaistFront,
        Some("draped") => Mode::Draped,
        _ => Mode::Normal,
    }
}

/// The largest circumference a loop of the garment reaches, mm, at full stretch.
fn loop_max(s: &Spec, circ: f32, band: Option<Stretch>) -> f32 {
    circ * s.sized.girth
        * (1.0 + s.set)
        * band
            .unwrap_or(s.fabric.stretch)
            .max(s.fabric.stretch)
            .max_ratio()
}

/// Whether a garment can be got onto this body at all.
pub fn can_get_on(fig: &Figure, s: &Spec) -> Result<(), Refusal> {
    let too_small = |what: &str| Err(refuse("clothing:too_small", what.to_string()));
    match s.worn.mode {
        Mode::Waist | Mode::WaistFront | Mode::Draped => {
            if s.worn.mode != Mode::Draped && !fit::can_tie(fig, s) {
                return Err(refuse(
                    "clothing:wont_tie",
                    "the sleeves do not reach round",
                ));
            }
            return if s.sleeves.is_some() {
                Ok(())
            } else {
                Err(refuse("clothing:wont_tie", "no sleeves to tie"))
            };
        }
        Mode::Normal => {}
    }
    if let Some(sl) = &s.sleeves {
        if loop_max(s, sl.cuff, sl.cuff_band) < fig.hand {
            return too_small("the cuffs will not pass the hands");
        }
        if loop_max(s, sl.bicep, None) < fig.upper_arm * 0.98 {
            return too_small("the sleeves will not go up the arms");
        }
    }
    if let Some(lt) = &s.legtube {
        if loop_max(s, lt.top_circ, lt.band) < fig.foot {
            return too_small("it will not go over the foot");
        }
        return Ok(());
    }
    if let Some(c) = &s.covers
        && c.circ > 0.0
    {
        let need = if c.spots.iter().any(|x| x == "head") {
            fig.head
        } else if c.spots.iter().any(|x| x == "hands") {
            fig.hand
        } else if c.spots.iter().any(|x| x == "feet") {
            fig.foot
        } else {
            0.0
        };
        if loop_max(s, c.circ, c.band) < need * 0.97 {
            return too_small("too small");
        }
    }
    let Some(t) = &s.tube else { return Ok(()) };
    let open_full = s.closure.as_ref().is_some_and(|c| c.full);
    // With a fly or zip open from the top edge, the opening spreads into a V: what has to pass is the
    // closed garment at the bottom of the fastening, not the edge.
    let open_to = s
        .closure
        .as_ref()
        .filter(|c| !c.full && c.from <= t.top)
        .map(|c| c.to);
    let top_max = if open_to.is_some() {
        f32::INFINITY
    } else {
        loop_max(s, t.top_circ, t.top_band)
    };
    let largest_below = |from: Lv| {
        let mut m = 0.0f32;
        for lv in Lv::ALL {
            if lv >= from && lv <= Lv::Thigh {
                m = m.max(fig.girth[lv.i()]);
            }
        }
        m
    };
    let over_head = top_max >= fig.head;
    let hips = largest_below(Lv::Waist);
    let step_in = top_max >= hips
        && t.rings.iter().all(|r| {
            r.at < Lv::Waist
                || open_to.is_some_and(|to| r.at < to)
                || loop_max(s, r.circ, r.band) >= fig.girth[r.at.i()] * 0.98
        });
    let ok = match s.g.put_on {
        PutOn::OverHead => over_head,
        PutOn::StepIn => step_in,
        PutOn::Either => over_head || step_in,
        PutOn::Wrap => true,
        PutOn::Onto => true,
    } || open_full;
    if !ok {
        return too_small(match s.g.put_on {
            PutOn::OverHead => "the neckline will not pass the head",
            _ => "it will not go over the hips",
        });
    }
    if let Some(l) = &s.legs {
        if loop_max(s, l.hem, l.hem_band) < fig.foot && l.inseam > 400.0 {
            return too_small("the legs will not pass the feet");
        }
        if loop_max(s, l.thigh, None) < fig.leg[Lv::Thigh.i()] * 0.98 {
            return too_small("the legs will not go up the thighs");
        }
    }
    Ok(())
}

/// The garment as it would be worn by `who` with `worn`.
fn trial(sim: &Sim, who: Ent, g: Ent, worn: Worn) -> Option<(Figure, Spec, Vec<fit::Placed>)> {
    let fig = wear::figure(sim, who)?;
    let jewels = wear::jewelry_worn(sim, who);
    let mut specs: Vec<Spec> = wear::worn(sim, who)
        .into_iter()
        .filter(|e| *e != g)
        .filter_map(|e| wear::spec_with(sim, e, None, &fig, &jewels, false))
        .collect();
    let s = wear::spec_with(sim, g, Some(worn), &fig, &jewels, true)?;
    specs.push(s.clone());
    let pose = crate::posture::pose(sim, who);
    let placed = fit::solve(&fig, pose, &specs);
    Some((fig, s, placed))
}

fn next_order(sim: &Sim, who: Ent) -> u32 {
    wear::worn(sim, who)
        .into_iter()
        .filter_map(|g| wear::worn_by(sim, g))
        .map(|w| w.order + 1)
        .max()
        .unwrap_or(0)
}

fn fresh_worn(sim: &Sim, who: Ent, g: Ent, mode: Mode, fastened: bool, pull: f32) -> Worn {
    let has_closure = g.view(&sim.world).has(Closure::id());
    Worn {
        by: who,
        mode,
        seat: [Seat::On; 2],
        pull,
        under_breasts: false,
        fastened: if has_closure && !fastened {
            Fasten::Open
        } else {
            Fasten::Closed
        },
        hood_up: false,
        drift: Level::default(),
        drift_event: EventId::default(),
        order: next_order(sim, who),
        strain: 0.0,
        strain_since: sim.now(),
    }
}

/// Why `g` cannot go on `who` now, if it cannot.
pub fn check_put_on(sim: &Sim, actor: Ent, who: Ent, g: Ent, mode: Mode) -> Result<(), Refusal> {
    if !wear::is_garment(sim, g) {
        return Err(refuse("clothing:not_a_garment", name(sim, g)));
    }
    if wear::worn_by(sim, g).is_some() {
        return Err(refuse("clothing:being_worn", name(sim, g)));
    }
    if !care::reachable(sim, actor, g) {
        return Err(refuse("base:out_of_reach", name(sim, g)));
    }
    present(sim, actor, who)?;
    if mode == Mode::Normal {
        let mine = region(sim, g);
        let layer = wear::garment(sim, g).map(|k| k.layer).unwrap_or(2);
        for other in wear::worn(sim, who) {
            let w = wear::worn_by(sim, other).unwrap_or_default();
            if w.mode != Mode::Normal {
                continue;
            }
            let ol = wear::garment(sim, other).map(|k| k.layer).unwrap_or(2);
            let open = other
                .view(&sim.world)
                .try_cloned::<&Closure>()
                .is_some_and(|c| c.full)
                && w.fastened == Fasten::Open;
            if ol > layer && !open && region(sim, other).overlaps(mine) {
                return Err(refuse("clothing:under_other", name(sim, other)));
            }
            // One of a kind in the same place and layer: a second cap or a second pair of briefs does not go on.
            if ol == layer
                && region(sim, other).overlaps(mine)
                && wear::garment(sim, g).map(|k| k.role)
                    == wear::garment(sim, other).map(|k| k.role)
            {
                return Err(refuse("clothing:already_wearing", name(sim, other)));
            }
        }
    }
    let worn = fresh_worn(sim, who, g, mode, true, 0.0);
    let (fig, s, placed) =
        trial(sim, who, g, worn).ok_or_else(|| refuse("clothing:no_body", name(sim, who)))?;
    can_get_on(&fig, &s)?;
    if let Some(p) = placed.iter().find(|p| p.garment == g)
        && p.flags.iter().any(|f| matches!(f, Flag::Burst(_)))
    {
        return Err(refuse("clothing:too_small", "it would split"));
    }
    Ok(())
}

/// Puts `g` on `who` now, without taking time: the effect of dressing.
pub fn put_on_now(
    sim: &mut Sim,
    actor: Ent,
    who: Ent,
    g: Ent,
    mode: Mode,
    fastened: bool,
    pull: f32,
) {
    let worn = fresh_worn(sim, who, g, mode, fastened, pull);
    space::put_in(sim, g, who);
    g.view(&sim.world).set(worn);
    let cause = if actor == who {
        Cause::Themselves
    } else {
        Cause::Other
    };
    wear::refit_with(sim, who, cause, &[g]);
    sim.emit(Dressed {
        who,
        garment: g,
        by: actor,
        on: true,
    });
}

/// Why `g` cannot come off now, if it cannot.
pub fn check_take_off(sim: &Sim, actor: Ent, g: Ent) -> Result<(), Refusal> {
    let w = wear::worn_by(sim, g).ok_or_else(|| refuse("clothing:not_worn", name(sim, g)))?;
    present(sim, actor, w.by)?;
    if wear::jewelry_worn(sim, w.by)
        .iter()
        .any(|(_, p)| p.through.contains(&g))
    {
        return Err(refuse("clothing:pinned", name(sim, g)));
    }
    if w.mode != Mode::Normal {
        return Ok(());
    }
    let mine = region(sim, g);
    let layer = wear::garment(sim, g).map(|k| k.layer).unwrap_or(2);
    let fit = wear::fit_of(sim, w.by).unwrap_or_default();
    let role = wear::garment(sim, g).map(|k| k.role);
    for other in wear::worn(sim, w.by) {
        if other == g {
            continue;
        }
        let ow = wear::worn_by(sim, other).unwrap_or_default();
        let ol = wear::garment(sim, other).map(|k| k.layer).unwrap_or(2);
        if ow.mode != Mode::Normal || ol <= layer || !region(sim, other).overlaps(mine) {
            continue;
        }
        let open = other
            .view(&sim.world)
            .try_cloned::<&Closure>()
            .is_some_and(|c| c.full)
            && ow.fastened == Fasten::Open;
        // A bra comes out from under a loose top through a sleeve.
        let loose = fit
            .placed
            .iter()
            .find(|p| p.garment == other)
            .is_some_and(|p| p.strain < -0.05);
        if open || (role == Some(Role::Bra) && loose) {
            continue;
        }
        return Err(refuse("clothing:under_other", name(sim, other)));
    }
    Ok(())
}

/// Takes `g` off its wearer now and puts it in `into` (or the actor's hands, or the floor).
pub fn take_off_now(sim: &mut Sim, actor: Ent, g: Ent, into: Option<Ent>) {
    let Some(w) = wear::worn_by(sim, g) else {
        return;
    };
    sim.cancel(w.drift_event);
    g.view(&sim.world).remove(Worn::id());
    let dest = into
        .or_else(|| (actor != w.by).then_some(actor))
        .or_else(|| space::place_of(sim, w.by))
        .unwrap_or(w.by);
    space::put_in(sim, g, dest);
    care::update_rates(sim, g);
    let cause = if actor == w.by {
        Cause::Themselves
    } else {
        Cause::Other
    };
    wear::refit(sim, w.by, cause);
    sim.emit(Dressed {
        who: w.by,
        garment: g,
        by: actor,
        on: false,
    });
}

/// Someone put on or took off a garment.
#[derive(serde::Serialize, Clone, Debug)]
pub struct Dressed {
    pub who: Ent,
    pub garment: Ent,
    pub by: Ent,
    pub on: bool,
}

fn erotic(sim: &Sim, g: Ent) -> bool {
    wear::garment(sim, g).is_some_and(|k| k.erotic)
}

fn into_of(sim: &Sim, req: &ActionRequest) -> Option<Ent> {
    req.targets.iter().copied().find(|e| {
        sim.is_alive(*e)
            && !wear::is_garment(sim, *e)
            && !life::is_person(sim, *e)
            && (e.view(&sim.world).has(Wardrobe::id())
                || e.view(&sim.world).has(Hamper::id())
                || e.view(&sim.world)
                    .has(worldsim_base::matter::Container::id()))
    })
}

/// The steps of a change still to do: of the first `off` targets, those still worn come off (outermost
/// first); of the garments after them, those not yet worn go on (innermost first).
pub fn change_steps(sim: &Sim, actor: Ent, req: &ActionRequest) -> Vec<(Ent, bool)> {
    let n = req.params.get("off").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let n = n.min(req.targets.len());
    let mut off: Vec<Ent> = req.targets[..n]
        .iter()
        .copied()
        .filter(|g| wear::worn_by(sim, *g).is_some_and(|w| w.by == actor))
        .collect();
    let mut on: Vec<Ent> = req.targets[n..]
        .iter()
        .copied()
        .filter(|g| wear::is_garment(sim, *g) && wear::worn_by(sim, *g).is_none())
        .collect();
    let layer = |g: &Ent| wear::garment(sim, *g).map(|k| k.layer).unwrap_or(2);
    off.sort_by_key(|g| std::cmp::Reverse(layer(g)));
    on.sort_by_key(layer);
    off.into_iter()
        .map(|g| (g, false))
        .chain(on.into_iter().map(|g| (g, true)))
        .collect()
}

/// The next step of a change that can be done now. Steps that cannot (a garment that will not go on) are
/// passed over, so a change does what it can.
pub fn next_change(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<(Ent, bool)> {
    change_steps(sim, actor, req).into_iter().find(|(g, on)| {
        if *on {
            check_put_on(sim, actor, actor, *g, Mode::Normal).is_ok()
        } else {
            check_take_off(sim, actor, *g).is_ok()
        }
    })
}

/// Where a garment taken off in a change goes: dirty ones to a hamper given, clean ones to a wardrobe
/// given, otherwise any container given, otherwise down where the person is.
fn put_where(sim: &Sim, req: &ActionRequest, g: Ent) -> Option<Ent> {
    let given: Vec<Ent> = req
        .targets
        .iter()
        .copied()
        .filter(|e| sim.is_alive(*e) && !wear::is_garment(sim, *e))
        .collect();
    let hamper = given
        .iter()
        .copied()
        .find(|e| e.view(&sim.world).has(Hamper::id()));
    let wardrobe = given
        .iter()
        .copied()
        .find(|e| e.view(&sim.world).has(Wardrobe::id()));
    if care::is_clean(sim, g) {
        wardrobe.or(hamper)
    } else {
        hamper.or(wardrobe)
    }
    .or_else(|| into_of(sim, req))
}

fn side_param(req: &ActionRequest) -> Vec<usize> {
    match req.params.get("side").and_then(|v| v.as_str()) {
        Some("left") => vec![0],
        Some("right") => vec![1],
        _ => vec![0, 1],
    }
}

fn level_param(req: &ActionRequest, key: &str) -> Option<Lv> {
    let s = req.params.get(key)?.as_str()?;
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

fn validate_adjust(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let g = *req
        .targets
        .first()
        .ok_or_else(|| refuse("base:bad_request", "expects [garment]"))?;
    let w = wear::worn_by(sim, g).ok_or_else(|| refuse("clothing:not_worn", name(sim, g)))?;
    present(sim, actor, w.by)?;
    let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
    let k = wear::garment(sim, g).unwrap_or_default();
    let fig = wear::figure(sim, w.by).ok_or_else(|| refuse("clothing:no_body", name(sim, w.by)))?;
    let spec = wear::spec_with(sim, g, None, &fig, &[], true)
        .ok_or_else(|| refuse("clothing:not_a_garment", name(sim, g)))?;
    let tube = spec.tube.clone();
    match how {
        "pull_down" | "pull_up" | "restore" | "over_breasts" => Ok(()),
        "off_shoulder" | "on_shoulder" => {
            if !matches!(k.hang, Hang::Shoulders) || tube.is_none() {
                return Err(refuse("clothing:no_shoulders", name(sim, g)));
            }
            if how == "off_shoulder" {
                let t = tube.expect("checked");
                let max = loop_max(&spec, t.top_circ, t.top_band);
                let both = side_param(req).len() == 2;
                let need = if both {
                    fig.arms_girth
                } else {
                    (fig.neck + fig.arms_girth) / 2.0
                };
                let open = spec.closure.as_ref().is_some_and(|c| c.from <= t.top)
                    && w.fastened != Fasten::Closed;
                if max < need && !open {
                    return Err(refuse(
                        "clothing:too_small",
                        "the neckline will not go over the shoulder",
                    ));
                }
            }
            Ok(())
        }
        "under_breasts" => {
            let t = tube.ok_or_else(|| refuse("clothing:no_chest", name(sim, g)))?;
            if !matches!(k.hang, Hang::Shoulders | Hang::Neck | Hang::Chest) {
                return Err(refuse("clothing:no_chest", name(sim, g)));
            }
            let passes = spec.cups.is_some()
                || loop_max(&spec, t.top_circ, t.top_band) >= fig.girth[Lv::Bust.i()]
                || (spec.closure.as_ref().is_some_and(|c| c.full) && w.fastened == Fasten::Open);
            if !passes {
                return Err(refuse(
                    "clothing:too_small",
                    "the neckline will not go down past the breasts",
                ));
            }
            Ok(())
        }
        "fasten" => {
            if spec.closure.is_none() {
                return Err(refuse("clothing:no_fastening", name(sim, g)));
            }
            let mut wn = w.clone();
            wn.fastened = Fasten::Closed;
            let (_, _, placed) = trial(sim, w.by, g, wn)
                .ok_or_else(|| refuse("clothing:no_body", name(sim, w.by)))?;
            if placed.iter().any(|p| {
                p.garment == g
                    && (p.has(Flag::CantClose)
                        || p.flags.iter().any(|f| matches!(f, Flag::Burst(_))))
            }) {
                return Err(refuse("clothing:wont_close", name(sim, g)));
            }
            Ok(())
        }
        "unfasten" => {
            if spec.closure.is_none() {
                return Err(refuse("clothing:no_fastening", name(sim, g)));
            }
            Ok(())
        }
        "hood_up" | "hood_down" => {
            if spec.hood.is_none() {
                return Err(refuse("clothing:no_hood", name(sim, g)));
            }
            Ok(())
        }
        other => Err(refuse(
            "base:bad_request",
            format!("unknown adjustment {other:?}"),
        )),
    }
}

fn apply_adjust(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let g = req.targets[0];
    let Some(mut w) = wear::worn_by(sim, g) else {
        return;
    };
    let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
    let mm = req
        .params
        .get("mm")
        .and_then(|v| v.as_f64())
        .map(|v| v as f32);
    match how {
        "pull_down" => w.pull = w.pull.max(0.0) + mm.unwrap_or(150.0),
        "pull_up" => w.pull = w.pull.min(0.0) - mm.unwrap_or(100.0),
        "restore" => {
            w.pull = 0.0;
            w.under_breasts = false;
            w.seat = [Seat::On; 2];
        }
        "off_shoulder" => {
            for i in side_param(req) {
                w.seat[i] = Seat::Off;
            }
        }
        "on_shoulder" => {
            for i in side_param(req) {
                w.seat[i] = Seat::On;
            }
        }
        "under_breasts" => w.under_breasts = true,
        "over_breasts" => w.under_breasts = false,
        "fasten" => w.fastened = Fasten::Closed,
        "unfasten" => {
            w.fastened = level_param(req, "to")
                .map(Fasten::Down)
                .unwrap_or(Fasten::Open)
        }
        "hood_up" => w.hood_up = true,
        "hood_down" => w.hood_up = false,
        _ => return,
    }
    let who = w.by;
    g.view(&sim.world).set(w);
    if matches!(how, "pull_down" | "pull_up" | "restore") {
        wear::reset_creep(sim, g);
    }
    let cause = if actor == who {
        Cause::Themselves
    } else {
        Cause::Other
    };
    wear::refit_with(sim, who, cause, &[g]);
}

/// Garments covering a piercing on `who`, innermost first.
pub fn covering_hole(sim: &Sim, who: Ent, hole: &Hole) -> Vec<Ent> {
    let Some(fig) = wear::figure(sim, who) else {
        return Vec::new();
    };
    let Some((faces, at)) = wear::hole_position(&fig, hole) else {
        return Vec::new();
    };
    let Some(fit) = wear::fit_of(sim, who) else {
        return Vec::new();
    };
    fit.placed
        .iter()
        .filter(|p| {
            faces
                .iter()
                .any(|f| p.cover[f.i()].is_some_and(|(a, b)| at >= a && at <= b))
        })
        .map(|p| p.garment)
        .collect()
}

fn hole_param(req: &ActionRequest) -> Option<Hole> {
    Some(Hole {
        part: req.params.get("part")?.as_str()?.to_string(),
        feature: req.params.get("feature")?.as_str()?.to_string(),
    })
}

fn validate_jewelry(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let j = *req
        .targets
        .first()
        .ok_or_else(|| refuse("base:bad_request", "expects [jewelry]"))?;
    let jw = j
        .view(&sim.world)
        .try_cloned::<&Jewelry>()
        .ok_or_else(|| refuse("clothing:not_jewelry", name(sim, j)))?;
    if j.view(&sim.world).has(InPiercing::id()) {
        return Err(refuse("clothing:being_worn", name(sim, j)));
    }
    if !care::reachable(sim, actor, j) {
        return Err(refuse("base:out_of_reach", name(sim, j)));
    }
    let who = wearer(sim, actor, req);
    present(sim, actor, who)?;
    let hole =
        hole_param(req).ok_or_else(|| refuse("base:bad_request", "expects part and feature"))?;
    let holes = who
        .view(&sim.world)
        .try_cloned::<&Piercings>()
        .unwrap_or_default();
    if !holes.holes.contains(&hole) {
        return Err(refuse(
            "clothing:no_piercing",
            format!("{} {}", hole.part, hole.feature),
        ));
    }
    if wear::jewelry_worn(sim, who)
        .iter()
        .any(|(_, p)| p.hole == hole)
    {
        return Err(refuse(
            "clothing:piercing_in_use",
            format!("{} {}", hole.part, hole.feature),
        ));
    }
    let through = covering_hole(sim, who, &hole);
    let allow = req
        .params
        .get("through")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if !through.is_empty() && !allow {
        return Err(refuse("clothing:covered", name(sim, through[0])));
    }
    let mut thickness = 0.0;
    for g in &through {
        let f = wear::fabric(sim, *g).unwrap_or_default();
        if f.gsm > 350.0 || f.opacity == Opacity::Dense {
            return Err(refuse("clothing:too_thick", name(sim, *g)));
        }
        thickness += (f.gsm / 150.0).max(0.5);
    }
    if thickness > jw.reach_mm / 2.0 {
        return Err(refuse(
            "clothing:too_thick",
            "too many layers for the jewelry to reach through",
        ));
    }
    Ok(())
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.observable::<Dressed>("clothing:Dressed")?;

    // What someone wears stays on them until taken off.
    agency::add_constraint(sim, |sim, _, req| {
        if !matches!(
            req.action.as_str(),
            "base:take"
                | "base:put"
                | "base:drop"
                | "clothing:wash"
                | "clothing:dry"
                | "clothing:put_away"
                | "clothing:hand_wash"
                | "clothing:mend"
        ) {
            return Ok(());
        }
        for t in &req.targets {
            if wear::worn_by(sim, *t).is_some() || t.view(&sim.world).has(InPiercing::id()) {
                return Err(refuse("clothing:being_worn", name(sim, *t)));
            }
        }
        Ok(())
    });

    // Sexual: erotic garments, baring someone else's breasts, and jewelry in someone's genitals or
    // another person's nipples.
    agency::add_sexual_classifier(sim, |sim, actor, req| match req.action.as_str() {
        "clothing:put_on" | "clothing:take_off" | "clothing:change" => {
            req.targets.iter().any(|g| erotic(sim, *g))
        }
        "clothing:adjust" => {
            let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
            let g = req.targets.first().copied();
            let other = g
                .and_then(|g| wear::worn_by(sim, g))
                .is_some_and(|w| w.by != actor);
            g.is_some_and(|g| erotic(sim, g)) || (other && how == "under_breasts")
        }
        "clothing:insert_jewelry" | "clothing:remove_jewelry" => {
            let part = req
                .params
                .get("part")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let held = req
                .targets
                .first()
                .and_then(|j| j.view(&sim.world).try_cloned::<&InPiercing>());
            let part = held.as_ref().map(|h| h.hole.part.clone()).unwrap_or(part);
            let who = held
                .map(|h| h.by)
                .unwrap_or_else(|| wearer(sim, actor, req));
            part == "genitals" || (part.ends_with("breast") && who != actor)
        }
        _ => false,
    });

    let garment = || Slot::new("garment", &["clothing:Garment"]);
    let person = || Slot::new("wearer", &["base:Person"]).optional();

    agency::define(
        sim,
        ActionDef::new("clothing:put_on")
            .form(
                Form::new()
                    .slot(garment())
                    .slot(person())
                    .param(
                        "mode",
                        ParamKind::Choice {
                            options: vec![
                                "normal".into(),
                                "waist".into(),
                                "waist_front".into(),
                                "draped".into(),
                            ],
                        },
                        true,
                    )
                    .param("fastened", ParamKind::Flag, true)
                    .param(
                        "pull",
                        ParamKind::Number {
                            unit: "mm".into(),
                            min: Some(-300.0),
                            max: Some(400.0),
                            default: Some(0.0),
                        },
                        true,
                    ),
            )
            .validate(|sim, actor, req| {
                let g = *req
                    .targets
                    .first()
                    .ok_or_else(|| refuse("base:bad_request", "expects [garment]"))?;
                check_put_on(sim, actor, wearer(sim, actor, req), g, mode_of(req))
            })
            .duration(|sim, actor, req, _| {
                wear::dressing_time(sim, actor, wearer(sim, actor, req), req.targets[0])
            })
            .effect(|sim, actor, req, _| {
                let fastened = req
                    .params
                    .get("fastened")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let pull = req
                    .params
                    .get("pull")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as f32;
                put_on_now(
                    sim,
                    actor,
                    wearer(sim, actor, req),
                    req.targets[0],
                    mode_of(req),
                    fastened,
                    pull,
                );
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:take_off")
            .form(
                Form::new().slot(garment()).slot(
                    Slot::new(
                        "into",
                        &["clothing:Wardrobe", "clothing:Hamper", "base:Container"],
                    )
                    .optional(),
                ),
            )
            .validate(|sim, actor, req| {
                let g = *req
                    .targets
                    .first()
                    .ok_or_else(|| refuse("base:bad_request", "expects [garment]"))?;
                check_take_off(sim, actor, g)?;
                if let Some(into) = into_of(sim, req)
                    && !care::reachable(sim, actor, into)
                {
                    return Err(refuse("base:out_of_reach", name(sim, into)));
                }
                Ok(())
            })
            .duration(|sim, actor, req, _| {
                let g = req.targets[0];
                let who = wear::worn_by(sim, g).map(|w| w.by).unwrap_or(actor);
                scaled(wear::dressing_time(sim, actor, who, g), 0.6)
            })
            .effect(|sim, actor, req, _| {
                take_off_now(sim, actor, req.targets[0], into_of(sim, req));
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:change")
            .form(
                Form::new()
                    .slot(
                        Slot::new(
                            "garments",
                            &["clothing:Garment", "clothing:Wardrobe", "clothing:Hamper"],
                        )
                        .many(),
                    )
                    .param(
                        "off",
                        ParamKind::Number {
                            unit: String::new(),
                            min: Some(0.0),
                            max: None,
                            default: Some(0.0),
                        },
                        true,
                    ),
            )
            .validate(|sim, actor, req| {
                let steps = change_steps(sim, actor, req);
                let Some((g, on)) = steps.first().copied() else {
                    return Err(refuse("base:bad_request", "expects garments"));
                };
                if next_change(sim, actor, req).is_some() {
                    return Ok(());
                }
                if on {
                    check_put_on(sim, actor, actor, g, Mode::Normal)
                } else {
                    check_take_off(sim, actor, g)
                }
            })
            .duration(|sim, actor, req, _| {
                next_change(sim, actor, req)
                    .map(|(g, on)| {
                        scaled(
                            wear::dressing_time(sim, actor, actor, g),
                            if on { 1.0 } else { 0.6 },
                        )
                    })
                    .unwrap_or(Duration::secs(1))
            })
            .effect(|sim, actor, req, _| {
                let Some((g, on)) = next_change(sim, actor, req) else {
                    return Step::Done;
                };
                if on {
                    put_on_now(sim, actor, actor, g, Mode::Normal, true, 0.0);
                } else {
                    let dest = put_where(sim, req, g);
                    take_off_now(sim, actor, g, dest);
                }
                if next_change(sim, actor, req).is_some() {
                    Step::Continue
                } else {
                    Step::Done
                }
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:adjust")
            .form(
                Form::new()
                    .slot(garment())
                    .param(
                        "how",
                        ParamKind::Choice {
                            options: [
                                "pull_down",
                                "pull_up",
                                "restore",
                                "off_shoulder",
                                "on_shoulder",
                                "under_breasts",
                                "over_breasts",
                                "fasten",
                                "unfasten",
                                "hood_up",
                                "hood_down",
                            ]
                            .iter()
                            .map(|s| s.to_string())
                            .collect(),
                        },
                        false,
                    )
                    .param(
                        "side",
                        ParamKind::Choice {
                            options: vec!["left".into(), "right".into(), "both".into()],
                        },
                        true,
                    )
                    .param(
                        "mm",
                        ParamKind::Number {
                            unit: "mm".into(),
                            min: Some(0.0),
                            max: Some(400.0),
                            default: None,
                        },
                        true,
                    )
                    .param("to", ParamKind::Text, true),
            )
            .validate(validate_adjust)
            .duration(
                |_, _, req, _| match req.params.get("how").and_then(|v| v.as_str()) {
                    Some("fasten" | "unfasten") => Duration::secs(15),
                    Some("under_breasts" | "off_shoulder") => Duration::secs(6),
                    _ => Duration::secs(3),
                },
            )
            .effect(|sim, actor, req, _| {
                apply_adjust(sim, actor, req);
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:insert_jewelry")
            .form(
                Form::new()
                    .target("jewelry", &["clothing:Jewelry"])
                    .slot(person())
                    .param("part", ParamKind::Text, false)
                    .param("feature", ParamKind::Text, false)
                    .param("through", ParamKind::Flag, true),
            )
            .validate(validate_jewelry)
            .duration(|_, _, _, _| Duration::secs(45))
            .effect(|sim, actor, req, _| {
                let j = req.targets[0];
                let who = wearer(sim, actor, req);
                let Some(hole) = hole_param(req) else {
                    return Step::Done;
                };
                let through = covering_hole(sim, who, &hole);
                for g in &through {
                    let mut c = care::care(sim, *g);
                    let (face, at) = (crate::figure::Face::FrontLeft, Lv::Bust);
                    c.damage.push(Damage {
                        kind: DamageKind::Pinhole,
                        face,
                        at,
                        size_mm: 1.0,
                        what: String::new(),
                    });
                    g.view(&sim.world).set(c);
                }
                space::put_in(sim, j, who);
                j.view(&sim.world).set(InPiercing {
                    by: who,
                    hole,
                    through,
                });
                let cause = if actor == who {
                    Cause::Themselves
                } else {
                    Cause::Other
                };
                wear::refit(sim, who, cause);
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:remove_jewelry")
            .form(Form::new().target("jewelry", &["clothing:InPiercing"]))
            .validate(|sim, actor, req| {
                let j = *req
                    .targets
                    .first()
                    .ok_or_else(|| refuse("base:bad_request", "expects [jewelry]"))?;
                let p = j
                    .view(&sim.world)
                    .try_cloned::<&InPiercing>()
                    .ok_or_else(|| refuse("clothing:not_worn", name(sim, j)))?;
                present(sim, actor, p.by)
            })
            .duration(|_, _, _, _| Duration::secs(25))
            .effect(|sim, actor, req, _| {
                let j = req.targets[0];
                let Some(p) = j.view(&sim.world).try_cloned::<&InPiercing>() else {
                    return Step::Done;
                };
                j.view(&sim.world).remove(InPiercing::id());
                space::put_in(sim, j, actor);
                let cause = if actor == p.by {
                    Cause::Themselves
                } else {
                    Cause::Other
                };
                wear::refit(sim, p.by, cause);
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:look")
            .form(
                Form::new().target("at", &["base:Person"]).param(
                    "view",
                    ParamKind::Choice {
                        options: [
                            "front",
                            "front_left",
                            "front_right",
                            "left",
                            "right",
                            "back",
                            "back_left",
                            "back_right",
                            "above",
                            "below",
                        ]
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    },
                    true,
                ),
            )
            .validate(|sim, actor, req| {
                let [who] = req.targets.as_slice() else {
                    return Err(refuse("base:bad_request", "expects [person]"));
                };
                if *who == actor {
                    return Err(refuse(
                        "base:bad_request",
                        "cannot look at oneself this way",
                    ));
                }
                present(sim, actor, *who)
            })
            .duration(|_, _, _, _| Duration::secs(4))
            .effect(|sim, actor, req, _| {
                let who = req.targets[0];
                let view = req
                    .params
                    .get("view")
                    .and_then(|v| serde_json::from_value::<View>(v.clone()).ok())
                    .unwrap_or(View::Front);
                wear::glance_from(sim, actor, who, view, Distance::Close);
                Step::Done
            }),
    )?;
    Ok(())
}

/// Puts a garment straight onto someone without an action, for setting up worlds and tests.
pub fn dress(sim: &mut Sim, who: Ent, g: Ent) {
    put_on_now(sim, who, who, g, Mode::Normal, true, 0.0);
}

fn scaled(d: Duration, k: f64) -> Duration {
    Duration::from_secs_f64(d.as_secs_f64() * k)
}
