//! Dressing, undressing and adjusting, for the player and NPCs alike.
//!
//! - `clothing:put_on` `[garment]` or `[garment, wearer]`; `mode` (`normal`, `waist`, `waist_front`,
//!   `draped`), `fastened` (default true), `pull` (mm). The same for jewelry (see [`crate::jewelry`]; refs
//!   `[body part]` says where) and for something in the hair (`body:HairAccessory`).
//! - `clothing:take_off` `[garment]`, optionally `[garment, into]`; the same for jewelry and hair things.
//! - `clothing:change` `[garments…]` with `off`: takes off the first `off` garments (outermost first),
//!   then puts on the rest (innermost first); a wardrobe or hamper among the targets gets what comes off.
//! - `clothing:adjust` `[garment]` with `how`: `pull_down`, `pull_up` (`mm`), `restore`, `off_shoulder`
//!   and `on_shoulder` (`side`: left, right, both), `under_breasts`, `over_breasts`, `fasten`, `unfasten`
//!   (`to`: a level to undo down to), `hood_up`, `hood_down`.
//! - `clothing:look` `[person]`: a deliberate look, close and from in front (or `view`).
//!
//! Whether a garment can go on is physical: its opening must pass the head, hips, hands or feet at its
//! largest stretch; a fastening that will not close leaves it open. Whether one can go on under what is
//! already worn over the same part, or come off from under it, is physical too, and the same either way:
//! one way of getting it on or off (opened, pulled down, pulled up) must lead through openings every
//! garment over it leaves, with room under all of them at once for what has to move there; and it takes
//! longer the more awkward that is. What it then does on the body is the fit's business.
//!
//! Erotic garments, and adjustments that bare someone else's breasts or genitals, are sexual: the
//! registry's invariant check then covers the wearer.

use crate::care;
use crate::figure::{Figure, Lv};
use crate::fit::{self, Flag, Spec};
use crate::jewelry;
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

/// Refused because `others`, worn by `who`, are over what is to go on or come off: says what is in the
/// way, in the order they would come off.
fn in_the_way(sim: &Sim, actor: Ent, who: Ent, others: &[Ent]) -> Refusal {
    let whose = if who == actor { "your" } else { "their" };
    let names: Vec<String> = others
        .iter()
        .map(|o| crate::perceive::describe(sim, *o))
        .collect();
    let list = match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    refuse("clothing:under_other", &list)
        .say(format!("You'd have to take off {whose} {list} first."))
}

/// Refused because `who` already wears `g`, which was asked to go on them.
fn already_wearing(sim: &Sim, actor: Ent, who: Ent, g: Ent) -> Refusal {
    let n = crate::perceive::describe(sim, g);
    let say = if who == actor {
        format!("You're already wearing your {n}.")
    } else {
        format!("They're already wearing their {n}.")
    };
    refuse("clothing:already_wearing", &n).say(say)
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

/// Whether jewelry is to go through the fabric over its piercing; otherwise it goes in under it.
fn through_of(req: &ActionRequest) -> bool {
    req.params
        .get("through")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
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
    let Some(pass) = passes(fig, s) else {
        return Ok(());
    };
    let open_full = s.closure.as_ref().is_some_and(|c| c.full);
    let ok = match s.g.put_on {
        PutOn::OverHead => pass.over_head,
        PutOn::StepIn => pass.step_in,
        PutOn::Either => pass.over_head || pass.step_in,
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

/// Which ways the part of a garment round the trunk passes this body at full stretch, as it is fastened.
struct Passes {
    /// Through the top edge over the head.
    over_head: bool,
    /// Through the top edge and every ring below the waist over the hips: stepped into or out of.
    step_in: bool,
}

/// How a garment's trunk part passes the body; `None` for a garment without one.
fn passes(fig: &Figure, s: &Spec) -> Option<Passes> {
    let t = s.tube.as_ref()?;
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
    let hips = Lv::ALL
        .iter()
        .filter(|lv| **lv >= Lv::Waist && **lv <= Lv::Thigh)
        .map(|lv| fig.girth[lv.i()])
        .fold(0.0f32, f32::max);
    Some(Passes {
        over_head: top_max >= fig.head,
        step_in: top_max >= hips
            && t.rings.iter().all(|r| {
                r.at < Lv::Waist
                    || open_to.is_some_and(|to| r.at < to)
                    || loop_max(s, r.circ, r.band) >= fig.girth[r.at.i()] * 0.98
            }),
    })
}

/// How much more than the upper arm's girth a sleeve must pass for the arm to be drawn back into it, the
/// elbow bent: about a quarter.
const ARM_DRAWN_IN: f32 = 1.25;

/// Whether a garment goes round the upper body.
fn is_up(s: &Spec) -> bool {
    matches!(s.g.hang, Hang::Shoulders | Hang::Neck | Hang::Chest)
}

/// The girth a layer of fabric `mm` thick adds to what goes round it, mm.
fn bulk(mm: f32) -> f32 {
    2.0 * std::f32::consts::PI * mm
}

/// How awkward it is to get `need` mm of body and fabric through a loop reaching `max` mm at full
/// stretch: 1 with room to spare, nearly 2 when it only just passes; `None` when it does not pass.
fn squeeze(need: f32, max: f32) -> Option<f32> {
    (max >= need).then(|| 1.0 + (need / max.max(1.0)).clamp(0.0, 1.0).powi(2))
}

/// Whether both arms can be drawn back out of the sleeves of `stack` (innermost first) into the body of
/// the innermost sleeved one, from under which `inner` is to come, and how awkward that is (the sum of
/// every [`squeeze`] on the way). The bent arm goes back up the innermost sleeve, so that sleeve, and
/// every sleeve round it over the sleeves inside, must pass it; and round the chest that layer and every
/// one over it must stretch far enough to hold the arm beside the body, over the thickness of what is
/// under each.
fn arms_drawn_in(fig: &Figure, inner: &Spec, stack: &[&Spec]) -> Option<f32> {
    let Some(first) = stack.iter().position(|s| is_up(s) && s.sleeves.is_some()) else {
        return Some(0.0);
    };
    let mut under_mm = inner.fabric.thickness_mm();
    let mut sleeves_mm = 0.0;
    let mut one_arm = 0.0;
    for (i, s) in stack.iter().enumerate().filter(|(_, s)| is_up(s)) {
        if i >= first {
            if let Some(sl) = &s.sleeves {
                one_arm += squeeze(
                    fig.upper_arm * ARM_DRAWN_IN + bulk(sleeves_mm),
                    loop_max(s, sl.bicep, None),
                )?;
                sleeves_mm += s.fabric.thickness_mm();
            }
            let t = s.tube.as_ref()?;
            one_arm += t
                .rings
                .iter()
                .filter(|r| r.at >= Lv::Armpit && r.at <= Lv::Waist)
                .filter_map(|r| {
                    squeeze(
                        fig.girth[r.at.i()] + fig.upper_arm + bulk(under_mm),
                        loop_max(s, r.circ, r.band),
                    )
                })
                .min_by(f32::total_cmp)?;
        }
        under_mm += s.fabric.thickness_mm();
    }
    Some(2.0 * one_arm)
}

/// Whether `inner` can come off from under `stack`, the garments worn over it and closed (innermost first),
/// while they stay on, or go on under them, the same way in reverse; and if it can, how awkward the least
/// awkward way is (0 with nothing over it): one for each garment it is drawn out from under, and what
/// drawing the arms back in takes ([`arms_drawn_in`]). One way must get it through every one of them at
/// once:
///
/// - Opened all the way (a bra's hooks, a shirt's buttons), it is a strip held only by what loops round
///   the arms and the neck; once those are free, it is drawn out at each one's hem or through its armhole.
/// - Pulled down over the hips (underpants, tights, a stocking rolled down), it goes out at the hem of
///   things that leave the legs free (a skirt, a dress), with its own arm and neck loops freed first.
/// - Pulled up over the head, it goes out from under things that cover only the lower body (a top tucked
///   into trousers), as long as it has no legs held there.
///
/// Loops round an arm come free when nothing over them has sleeves (a strap slides down the arm and out of
/// the armholes; a sleeve is outside them), or when the arm can be drawn back out of the sleeves over it
/// and out of a strap. A sleeve inside a sleeve does not come free.
fn slips_out_under(fig: &Figure, inner: &Spec, stack: &[&Spec]) -> Option<f32> {
    if stack.is_empty() {
        return Some(0.0);
    }
    // An open hem below: a garment round the trunk with no legs closing it under the crotch.
    let open_below = |s: &Spec| s.tube.is_some() && s.legs.is_none();
    let armholes = |s: &Spec| is_up(s) && s.sleeves.is_none();
    let any_up = stack.iter().any(|s| is_up(s));
    let straps = inner.g.hang == Hang::Shoulders
        && inner
            .shoulders
            .as_ref()
            .is_none_or(|s| matches!(s.straps, Straps::Thin | Straps::Wide));
    let sleeved = stack.iter().any(|s| is_up(s) && s.sleeves.is_some());
    let arms = if !sleeved || (inner.sleeves.is_none() && !straps) {
        Some(0.0)
    } else if inner.sleeves.is_none() {
        arms_drawn_in(fig, inner, stack)
    } else {
        None
    };
    let arms_free = arms.is_some();
    let opens = inner.closure.as_ref().filter(|c| c.full);
    let neck_free = inner.g.hang != Hang::Neck || !any_up;
    let pass = passes(fig, inner);

    let unwrapped = opens.is_some()
        && arms_free
        && (neck_free || opens.is_some_and(|c| c.from == Lv::Neck))
        && stack.iter().all(|s| open_below(s) || armholes(s));
    let pulled_down = (pass.as_ref().is_some_and(|p| p.step_in) || inner.legtube.is_some())
        && stack.iter().all(|s| open_below(s))
        && arms_free
        && neck_free;
    let pulled_up = !any_up
        && inner.legs.is_none()
        && (pass.as_ref().is_some_and(|p| p.over_head) || opens.is_some());
    let layers = stack.len() as f32;
    let with_arms = layers + arms.unwrap_or(0.0);
    [
        unwrapped.then_some(with_arms),
        pulled_down.then_some(with_arms),
        pulled_up.then_some(layers),
    ]
    .into_iter()
    .flatten()
    .min_by(f32::total_cmp)
}

/// What `who` wears over `g` that holds it in: garments over the same part of the body, worn as they are
/// meant to be and not standing open, that the fit stacks over it (a higher layer, or the same layer put
/// on later); innermost first. `g` need not be worn yet: it would go on over everything of its layer.
fn over(sim: &Sim, who: Ent, g: Ent) -> Vec<Ent> {
    let mine = region(sim, g);
    let layer = wear::garment(sim, g).map(|k| k.layer).unwrap_or(2);
    let order = wear::worn_by(sim, g).map(|w| w.order).unwrap_or(u32::MAX);
    let mut out: Vec<(u8, u32, Ent)> = wear::worn(sim, who)
        .into_iter()
        .filter(|o| *o != g)
        .filter_map(|o| {
            let w = wear::worn_by(sim, o)?;
            let ol = wear::garment(sim, o).map(|k| k.layer).unwrap_or(2);
            let open = o
                .view(&sim.world)
                .try_cloned::<&Closure>()
                .is_some_and(|c| c.full)
                && w.fastened == Fasten::Open;
            (w.mode == Mode::Normal
                && (ol, w.order) > (layer, order)
                && !open
                && region(sim, o).overlaps(mine))
            .then_some((ol, w.order, o))
        })
        .collect();
    out.sort_by_key(|(l, order, _)| (*l, *order));
    out.into_iter().map(|(_, _, o)| o).collect()
}

/// Layers over a garment beyond which finding the fewest to take off is not worth trying each choice.
const MOST_LAYERS_WEIGHED: usize = 12;

/// Whether `inner` (as `spec`) can come off from under, or go on under, what `who` wears over it (`stack`,
/// innermost first); if not, what would have to come off first: the fewest garments whose going lets it
/// through, the outermost of equally few.
fn through_layers(
    sim: &Sim,
    actor: Ent,
    who: Ent,
    fig: &Figure,
    spec: &Spec,
    stack: &[Ent],
) -> Result<(), Refusal> {
    let jewels = wear::jewelry_worn(sim, who);
    let specs: Option<Vec<Spec>> = stack
        .iter()
        .map(|e| wear::spec_with(sim, *e, None, fig, &jewels, false))
        .collect();
    let Some(specs) = specs else {
        return Err(in_the_way(
            sim,
            actor,
            who,
            &outermost_first(stack, u32::MAX),
        ));
    };
    if slips_out_under(fig, spec, &specs.iter().collect::<Vec<_>>()).is_some() {
        return Ok(());
    }
    if specs.len() > MOST_LAYERS_WEIGHED {
        return Err(in_the_way(
            sim,
            actor,
            who,
            &outermost_first(stack, u32::MAX),
        ));
    }
    let left = |off: u32| -> Vec<&Spec> {
        specs
            .iter()
            .enumerate()
            .filter(|(i, _)| off & (1 << i) == 0)
            .map(|(_, s)| s)
            .collect()
    };
    let all = (1u32 << specs.len()) - 1;
    // With as many bits set, a larger mask has the outer garment of the first that differ.
    let off = (1..all)
        .filter(|off| slips_out_under(fig, spec, &left(*off)).is_some())
        .min_by_key(|off| (off.count_ones(), std::cmp::Reverse(*off)))
        .unwrap_or(all);
    Err(in_the_way(sim, actor, who, &outermost_first(stack, off)))
}

/// The garments of `stack` (innermost first) whose bits are set in `mask`, outermost first.
fn outermost_first(stack: &[Ent], mask: u32) -> Vec<Ent> {
    stack
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, _)| *i >= 32 || mask & (1 << i) != 0)
        .map(|(_, e)| *e)
        .collect()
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
    let worn = fresh_worn(sim, who, g, mode, true, 0.0);
    let (fig, s, placed) =
        trial(sim, who, g, worn).ok_or_else(|| refuse("clothing:no_body", name(sim, who)))?;
    can_get_on(&fig, &s)?;
    if mode == Mode::Normal {
        through_layers(sim, actor, who, &fig, &s, &over(sim, who, g))?;
    }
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
    check_pinned(sim, actor, g)?;
    if w.mode != Mode::Normal {
        return Ok(());
    }
    let stack = over(sim, w.by, g);
    if stack.is_empty() {
        return Ok(());
    }
    let jewels = wear::jewelry_worn(sim, w.by);
    let fig = wear::figure(sim, w.by);
    let Some((fig, spec)) = fig.and_then(|f| {
        let s = wear::spec_with(sim, g, None, &f, &jewels, false)?;
        Some((f, s))
    }) else {
        return Err(in_the_way(
            sim,
            actor,
            w.by,
            &outermost_first(&stack, u32::MAX),
        ));
    };
    through_layers(sim, actor, w.by, &fig, &spec, &stack)
}

/// Refuses taking `g` off while jewelry goes through it.
fn check_pinned(sim: &Sim, actor: Ent, g: Ent) -> Result<(), Refusal> {
    let Some(j) = jewelry::pinning(sim, g).first().copied() else {
        return Ok(());
    };
    let whose = if wear::worn_by(sim, g).is_some_and(|w| w.by == actor) {
        "your"
    } else {
        "their"
    };
    Err(refuse("clothing:pinned", name(sim, g)).say(format!(
        "You'd have to take out {whose} {} first: it goes through it.",
        name(sim, j)
    )))
}

/// Takes `g` off its wearer now and puts it in `into` (or the actor's hands, or the floor).
pub fn take_off_now(sim: &mut Sim, actor: Ent, g: Ent, into: Option<Ent>) {
    let Some(w) = wear::worn_by(sim, g) else {
        return;
    };
    sim.cancel(w.drift_event);
    jewelry::unpin(sim, w.by, g);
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

/// What kind of worn thing something is, for putting it on and taking it off.
enum Wearable {
    Garment,
    Jewelry,
    Hair,
    /// A pad, worn in one's underwear.
    Pad,
    Not,
}

impl Wearable {
    fn of(sim: &Sim, e: Ent) -> Wearable {
        let v = e.view(&sim.world);
        if wear::is_garment(sim, e) {
            Wearable::Garment
        } else if v.has(Jewelry::id()) {
            Wearable::Jewelry
        } else if v.has(worldsim_body::looks::HairAccessory::id()) {
            Wearable::Hair
        } else if worldsim_body::repro::is_pad(sim, e) {
            Wearable::Pad
        } else {
            Wearable::Not
        }
    }
}

/// Whether `who` wears something `actor` could take off: a garment, jewelry, something in their hair or a
/// pad.
fn worn_by_whom(sim: &Sim, e: Ent) -> Option<Ent> {
    wear::worn_by(sim, e)
        .map(|w| w.by)
        .or_else(|| jewelry::worn_jewelry(sim, e).map(|j| j.by))
        .or_else(|| worldsim_body::styling::worn_in_hair(sim, e))
        .or_else(|| worldsim_body::repro::pad_worn_by(sim, e))
}

/// A pad stays in underwear: `who` must be wearing knickers to put one on.
fn check_pad(sim: &Sim, actor: Ent, who: Ent, pad: Ent) -> Result<(), Refusal> {
    worldsim_body::repro::check_pad(sim, actor, who, pad)?;
    let knickers = wear::worn(sim, who)
        .into_iter()
        .any(|g| wear::garment(sim, g).is_some_and(|k| k.role == Role::Underpants));
    if !knickers {
        return Err(refuse("clothing:no_underwear", name(sim, who)));
    }
    Ok(())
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
pub fn covering_hole(sim: &Sim, who: Ent, hole: &Spot) -> Vec<Ent> {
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

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.observable::<Dressed>("clothing:Dressed")?;

    // What someone wears stays on them until taken off.
    agency::add_constraint(sim, |sim, _, req| {
        if !matches!(
            req.kind(),
            "base:take"
                | "base:put"
                | "clothing:wash"
                | "clothing:dry"
                | "clothing:hand_wash"
                | "clothing:mend"
        ) {
            return Ok(());
        }
        // What base:put moves is its first target; the second is where it goes (a worn garment's pocket).
        let moved = if req.kind() == "base:put" {
            &req.targets[..req.targets.len().min(1)]
        } else {
            &req.targets[..]
        };
        for t in moved {
            if worn_by_whom(sim, *t).is_some() {
                return Err(refuse("clothing:being_worn", name(sim, *t)));
            }
        }
        Ok(())
    });
    // Doing something with what one is wearing (putting it away, washing it) takes it off first, as part
    // of doing it. Taking off what someone else wears is not implied.
    agency::add_preparation(sim, |sim, actor, req, why| {
        if !matches!(why.code.as_str(), "clothing:being_worn" | "base:not_held") {
            return None;
        }
        let moved = if matches!(req.kind(), "base:put" | "base:take") {
            &req.targets[..req.targets.len().min(1)]
        } else {
            &req.targets[..]
        };
        let worn = moved
            .iter()
            .copied()
            .find(|t| worn_by_whom(sim, *t) == Some(actor))?;
        Some(ActionRequest::new("clothing:take_off").target(worn))
    });
    // Taking off one's own garment takes out the jewelry through it first.
    agency::add_preparation(sim, |sim, actor, req, why| {
        if why.code != "clothing:pinned" {
            return None;
        }
        let off: Vec<Ent> = match req.kind() {
            "clothing:take_off" => req.targets.first().copied().into_iter().collect(),
            "clothing:change" => change_steps(sim, actor, req)
                .into_iter()
                .filter(|(_, on)| !on)
                .map(|(g, _)| g)
                .collect(),
            _ => return None,
        };
        let j = off
            .into_iter()
            .filter(|g| wear::worn_by(sim, *g).is_some_and(|w| w.by == actor))
            .find_map(|g| jewelry::pinning(sim, g).first().copied())?;
        Some(ActionRequest::new("clothing:take_off").target(j))
    });

    // Sexual: erotic garments, baring someone else's breasts, and jewelry at someone's genitals or in another
    // person's nipples.
    agency::add_sexual_classifier(sim, |sim, actor, req| match req.kind() {
        "clothing:put_on" | "clothing:take_off" | "clothing:change" => {
            req.targets.iter().any(|g| erotic(sim, *g)) || jewelry::sexual(sim, actor, req)
        }
        "clothing:adjust" => {
            let how = req.params.get("how").and_then(|v| v.as_str()).unwrap_or("");
            let g = req.targets.first().copied();
            let other = g
                .and_then(|g| wear::worn_by(sim, g))
                .is_some_and(|w| w.by != actor);
            g.is_some_and(|g| erotic(sim, g)) || (other && how == "under_breasts")
        }
        "clothing:pierce" => jewelry::sexual(sim, actor, req),
        _ => false,
    });

    let wearable = || {
        Slot::object(
            "clothes or jewelry",
            &["clothing:Garment", "clothing:Jewelry", "body:HairAccessory"],
        )
    };
    let person = || Slot::new("on", &["base:Person"]).optional();
    let garment = || Slot::object("garment", &["clothing:Garment"]);

    // Putting on anything worn: a garment, jewelry (in a piercing, on a finger, round the neck), or something
    // in the hair. Where jewelry goes is inferred unless the request names a body part.
    agency::define(
        sim,
        ActionDef::new("clothing:put_on")
            .form(
                Form::new()
                    .slot(wearable())
                    .slot(person())
                    .refs(Slot::new("in", &["base:BodyPart"]).optional())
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
                    )
                    .param("through", ParamKind::Flag, true)
                    .implicit("part", ParamKind::Text)
                    .implicit("feature", ParamKind::Text),
            )
            .infer(|sim, actor, req| {
                let who = wearer(sim, actor, req);
                jewelry::infer_spot(sim, who, req);
            })
            .validate(|sim, actor, req| {
                let g = *req
                    .targets
                    .first()
                    .ok_or_else(|| refuse("base:bad_request", "expects [garment]"))?;
                let who = wearer(sim, actor, req);
                present(sim, actor, who)?;
                if worn_by_whom(sim, g) == Some(who) {
                    return Err(already_wearing(sim, actor, who, g));
                }
                match Wearable::of(sim, g) {
                    Wearable::Garment => check_put_on(sim, actor, who, g, mode_of(req)),
                    Wearable::Jewelry => jewelry::check_on(
                        sim,
                        actor,
                        who,
                        g,
                        jewelry::spot_param(req).as_ref(),
                        through_of(req),
                    ),
                    Wearable::Hair => worldsim_body::styling::check_in_hair(sim, actor, who, g),
                    Wearable::Pad => check_pad(sim, actor, who, g),
                    Wearable::Not => Err(refuse("clothing:not_garment", name(sim, g))),
                }
            })
            .duration(|sim, actor, req, _| {
                let g = req.targets[0];
                match Wearable::of(sim, g) {
                    Wearable::Garment => {
                        garment_time(sim, actor, wearer(sim, actor, req), g, Some(mode_of(req)))
                    }
                    Wearable::Jewelry => {
                        let pierced = jewelry::jewelry(sim, g).is_some_and(|j| j.kind.pierces());
                        Duration::secs(if pierced { 45 } else { 12 })
                    }
                    _ => Duration::secs(20),
                }
            })
            .effect(|sim, actor, req, _| {
                let g = req.targets[0];
                let who = wearer(sim, actor, req);
                match Wearable::of(sim, g) {
                    Wearable::Garment => {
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
                        put_on_now(sim, actor, who, g, mode_of(req), fastened, pull);
                    }
                    Wearable::Jewelry => {
                        if let Some(spot) = jewelry::spot_param(req) {
                            jewelry::put_on(sim, actor, who, g, spot, through_of(req));
                        }
                    }
                    Wearable::Hair => worldsim_body::styling::put_in_hair(sim, who, g),
                    Wearable::Pad => worldsim_body::repro::wear_pad(sim, who, g),
                    Wearable::Not => {}
                }
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("clothing:take_off")
            .form(
                Form::new()
                    .slot(Slot::object(
                        "what you're wearing",
                        &[
                            "clothing:Worn",
                            "clothing:WornJewelry",
                            "body:InHair",
                            "body:Absorbing",
                        ],
                    ))
                    .slot(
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
                if jewelry::worn_jewelry(sim, g).is_some() {
                    jewelry::check_off(sim, actor, g)?;
                } else if let Some(by) = worldsim_body::styling::worn_in_hair(sim, g) {
                    present(sim, actor, by)?;
                } else if let Some(by) = worldsim_body::repro::pad_worn_by(sim, g) {
                    if by != actor {
                        return Err(refuse("body:only_oneself", name(sim, by)));
                    }
                } else {
                    check_take_off(sim, actor, g)?;
                }
                if let Some(into) = into_of(sim, req)
                    && !care::reachable(sim, actor, into)
                {
                    return Err(refuse("base:out_of_reach", name(sim, into)));
                }
                Ok(())
            })
            .duration(|sim, actor, req, _| {
                let g = req.targets[0];
                if jewelry::worn_jewelry(sim, g).is_some() {
                    return Duration::secs(20);
                }
                if worldsim_body::styling::worn_in_hair(sim, g).is_some() {
                    return Duration::secs(10);
                }
                if worldsim_body::repro::pad_worn_by(sim, g).is_some() {
                    return Duration::secs(40);
                }
                let who = wear::worn_by(sim, g).map(|w| w.by).unwrap_or(actor);
                garment_time(sim, actor, who, g, None)
            })
            .effect(|sim, actor, req, _| {
                let g = req.targets[0];
                let into = into_of(sim, req);
                if jewelry::worn_jewelry(sim, g).is_some() {
                    jewelry::take_off(sim, actor, g, into);
                } else if worldsim_body::styling::worn_in_hair(sim, g).is_some() {
                    worldsim_body::styling::take_from_hair(sim, g, into.unwrap_or(actor));
                } else if worldsim_body::repro::pad_worn_by(sim, g).is_some() {
                    worldsim_body::repro::remove_pad(sim, g);
                } else {
                    take_off_now(sim, actor, g, into);
                }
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
                for (off, _) in steps.iter().filter(|(_, on)| !on) {
                    check_pinned(sim, actor, *off)?;
                }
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
                    .map(|(g, on)| garment_time(sim, actor, actor, g, on.then_some(Mode::Normal)))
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

/// What each unit of awkwardness ([`slips_out_under`]) adds to a garment's time, as a share of the time it
/// takes with nothing over it.
const AWKWARD_SHARE: f32 = 0.5;

/// How long `actor` takes to put `g` on `who` worn as `on`, or with `None` to take it off them: the
/// garment's own dressing time, longer the more awkward it is to work through what is worn over it.
fn garment_time(sim: &Sim, actor: Ent, who: Ent, g: Ent, on: Option<Mode>) -> Duration {
    let own = scaled(
        wear::dressing_time(sim, actor, who, g),
        if on.is_some() { 1.0 } else { 0.6 },
    );
    scaled(
        own,
        (1.0 + AWKWARD_SHARE * awkwardness(sim, who, g, on)) as f64,
    )
}

/// How awkward it is to get `g` on `who` worn as `on` (or off them, with `None`) under what they wear over
/// it, as [`slips_out_under`] counts it; 0 when nothing is in the way or it is not worn normally.
fn awkwardness(sim: &Sim, who: Ent, g: Ent, on: Option<Mode>) -> f32 {
    let worn = match on {
        Some(mode) => fresh_worn(sim, who, g, mode, true, 0.0),
        None => match wear::worn_by(sim, g) {
            Some(w) => w,
            None => return 0.0,
        },
    };
    if worn.mode != Mode::Normal {
        return 0.0;
    }
    let Some(fig) = wear::figure(sim, who) else {
        return 0.0;
    };
    let jewels = wear::jewelry_worn(sim, who);
    let Some(spec) = wear::spec_with(sim, g, Some(worn), &fig, &jewels, on.is_some()) else {
        return 0.0;
    };
    let stack: Option<Vec<Spec>> = over(sim, who, g)
        .into_iter()
        .map(|e| wear::spec_with(sim, e, None, &fig, &jewels, false))
        .collect();
    stack
        .and_then(|s| slips_out_under(&fig, &spec, &s.iter().collect::<Vec<_>>()))
        .unwrap_or(0.0)
}

fn scaled(d: Duration, k: f64) -> Duration {
    Duration::from_secs_f64(d.as_secs_f64() * k)
}
