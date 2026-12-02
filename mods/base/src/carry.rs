//! Carrying: how what a person has on them is held.
//!
//! Everything a person has on them is [`In`](crate::space::In) them. What another mod places on the body
//! (a worn garment, jewelry in a piercing) is that mod's: it says so with a placement source
//! ([`add_placement`]). Everything else directly in a person is [`Carried`]: in a hand, in both, over a
//! shoulder, on the back, clutched in the arms when the hands are full, or inside the body in a cavity.
//! Things in a carried bag, or in a pocket of something worn, are in that container and not carried
//! themselves.
//!
//! Invariant: every thing directly in a person that no placement source claims has a [`Carried`]. A move
//! drops a thing's [`Carried`] (an observer on containment); [`settle`] places what is unplaced and is run
//! by every reader here before it reads, and after every action, so whatever put something in a person
//! (taking, buying, undressing, any mod's code) the thing ends up somewhere real: a free hand by its load,
//! else a strap slot, else a carried bag or pocket it fits in, else the arms.
//!
//! Sizes: [`Dims`] (mm) on kinds; without it a thing is a cube of its [`Volume`](crate::matter::Volume),
//! and without either it is small. A thing's hand load comes from its size and mass ([`load`]); a person
//! has two hands of one load each, fewer when a hand cannot hold ([`add_unusable_hand`]). Actions say how
//! many free hands they need ([`set_hands`]); a request is refused `base:hands_full` when fewer are free,
//! not counting what the request itself involves.

use crate::agency::{self, ActionDef, ActionRequest, Step};
use crate::body::{self, BodyPart};
use crate::form::{Form, ParamKind};
use crate::matter::{self, Container};
use crate::perceive::{self, OnBody, Percept};
use crate::rich::{Rich, Span};
use crate::{Refusal, life, space};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use worldsim_engine::{Duration, Ent, Sim};

/// An object's size in millimetres, in any order. On kinds.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Dims {
    pub mm: [i32; 3],
}

/// What a strap or handles let a thing be carried on. On kinds (bags).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StrapOn {
    /// Handles: carried in a hand whatever its size.
    #[default]
    Hand,
    /// Over a shoulder (a handbag, a tote).
    Shoulder,
    /// On the back, or over a shoulder (a backpack).
    Back,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Strap {
    pub on: StrapOn,
}

/// The mouth of a container, in mm: the two sides of what passes through it, and how deep it is (0:
/// not limiting). Without one, a container with [`Dims`] opens across its two largest sides.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Opening {
    pub mm: [i32; 2],
    #[serde(default)]
    pub depth_mm: i32,
}

/// A body part kind with a cavity things can be put in, at one of its features (`mouth`, `vagina`,
/// `anus`). How much fits is the body area's. Putting anything into a `sexual` one is sexual. On part
/// kinds.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Cavity {
    pub feature: String,
    #[serde(default)]
    pub sexual: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum How {
    #[default]
    Left,
    Right,
    Both,
    Shoulder,
    Back,
    /// Clutched in the arms, more than the hands can hold: no hand is free.
    Arms,
    /// In a body cavity.
    Inside,
}

impl How {
    /// Whether anyone with the carrier sees it.
    pub fn visible(self) -> bool {
        self != How::Inside
    }
}

/// How a thing directly in a person is carried. `part` is the body part it rests on or in (the hand, the
/// shoulder, the head for the mouth); `feature` the cavity's feature for [`How::Inside`].
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Carried {
    pub how: How,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Ent>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feature: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn key(self) -> &'static str {
        match self {
            Side::Left => "left_hand",
            Side::Right => "right_hand",
        }
    }
    fn how(self) -> How {
        match self {
            Side::Left => How::Left,
            Side::Right => How::Right,
        }
    }
}

/// Whether another mod places `item` (which is directly in a person) itself.
pub type Placement = Rc<dyn Fn(&Sim, Ent) -> bool>;
/// Whether `who`'s hand on `side` cannot hold anything now.
pub type UnusableHand = Rc<dyn Fn(&Sim, Ent, Side) -> bool>;

#[derive(Default)]
pub struct Carry {
    placements: Vec<Placement>,
    unusable: Vec<UnusableHand>,
    hands: HashMap<String, f32>,
}

/// Adds a source of things placed on a body other than by carrying (worn garments, jewelry).
pub fn add_placement(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> bool + 'static) {
    sim.res_mut::<Carry>().placements.push(Rc::new(f));
}

/// Adds a reason a hand cannot hold anything (a broken wrist).
pub fn add_unusable_hand(sim: &mut Sim, f: impl Fn(&Sim, Ent, Side) -> bool + 'static) {
    sim.res_mut::<Carry>().unusable.push(Rc::new(f));
}

/// How many free hands `action` needs (0 to 2; fractions for what a full hand can still manage).
pub fn set_hands(sim: &mut Sim, action: &str, hands: f32) {
    sim.res_mut::<Carry>()
        .hands
        .insert(action.to_string(), hands.clamp(0.0, 2.0));
}

pub fn hands_needed(sim: &Sim, action: &str) -> f32 {
    sim.res::<Carry>().hands.get(action).copied().unwrap_or(0.0)
}

/// Whether a placement source other than carrying claims `item`.
pub fn claimed(sim: &Sim, item: Ent) -> bool {
    let list = sim.res::<Carry>().placements.clone();
    list.iter().any(|f| f(sim, item))
}

// ----- sizes and loads -----------------------------------------------------------------------------------

/// Size of what has neither [`Dims`] nor a volume: small.
const SMALL_MM: [i32; 3] = [10, 40, 60];

/// `e`'s size in mm, smallest side first.
pub fn dims(sim: &Sim, e: Ent) -> [i32; 3] {
    let mut d = match e.view(&sim.world).try_cloned::<&Dims>() {
        Some(d) => d.mm.map(|x| x.max(1)),
        None => match matter::volume_ul(sim, e) {
            v if v > 0 => [(v as f64).cbrt().round().max(1.0) as i32; 3],
            _ => SMALL_MM,
        },
    };
    d.sort_unstable();
    d
}

/// The room `e` takes up in a container, in µl: its volume, or what its size encloses.
pub fn bulk_ul(sim: &Sim, e: Ent) -> i64 {
    let own = match matter::volume_ul(sim, e) {
        v if v > 0 => v,
        _ if e.view(&sim.world).has(Dims::id()) => {
            let d = dims(sim, e);
            d.iter().map(|x| *x as i64).product()
        }
        _ => 0,
    };
    // A rigid container holds its contents within its own volume; a soft one takes their shape.
    let Some(cap) = e.view(&sim.world).try_cloned::<&Container>() else {
        return own;
    };
    let held: i64 = space::contents(sim, e)
        .iter()
        .map(|x| bulk_ul(sim, *x))
        .sum();
    own.max((own - cap.capacity_ul).max(0) + held)
}

/// Mass of `e` and everything in it, in mg.
pub fn total_mass_mg(sim: &Sim, e: Ent) -> i64 {
    let mut m = matter::mass_mg(sim, e);
    let mut stack = space::contents(sim, e);
    let mut n = 0;
    while let Some(x) = stack.pop() {
        n += 1;
        if n > 4096 {
            break;
        }
        m += matter::mass_mg(sim, x);
        stack.extend(space::contents(sim, x));
    }
    m
}

/// What `who` has on them in all, in mg: everything within them.
pub fn load_mg(sim: &Sim, who: Ent) -> i64 {
    total_mass_mg(sim, who) - matter::mass_mg(sim, who)
}

/// How much of a hand holding `item` takes: 2 for what takes both arms (heavy, or bulky both ways), 1 for
/// what fills a hand, a fraction for small things (a few fit in one hand).
pub fn load(sim: &Sim, item: Ent) -> f32 {
    let [a, b, _] = dims(sim, item);
    let litres = bulk_ul(sim, item) as f64 / 1e6;
    let kg = total_mass_mg(sim, item) as f64 / 1e6;
    let handles = item.view(&sim.world).has(Strap::id());
    if kg > 12.0 || (!handles && (litres > 40.0 || (b > 300 && a > 150))) {
        return 2.0;
    }
    if handles || kg > 2.0 || litres > 1.5 || b > 110 {
        return 1.0;
    }
    (litres / 1.5).max(kg / 2.0).clamp(0.1, 0.9) as f32
}

// ----- where things are ----------------------------------------------------------------------------------

/// How `item` is carried, if it is directly in a person and carried.
pub fn carried(sim: &Sim, item: Ent) -> Option<Carried> {
    if !sim.is_alive(item) {
        return None;
    }
    let holder = space::container(sim, item)?;
    if !life::is_person(sim, holder) {
        return None;
    }
    settle(sim, holder);
    item.view(&sim.world).try_cloned::<&Carried>()
}

/// What `who` carries directly, each with how.
pub fn held(sim: &Sim, who: Ent) -> Vec<(Ent, Carried)> {
    settle(sim, who);
    placed(sim, who)
}

/// What is carried directly as it stands, without settling: for placing things during [`settle`].
fn placed(sim: &Sim, who: Ent) -> Vec<(Ent, Carried)> {
    space::contents(sim, who)
        .into_iter()
        .filter_map(|e| e.view(&sim.world).try_cloned::<&Carried>().map(|c| (e, c)))
        .collect()
}

/// Things `who` can get at on their person: what they carry, and what is in their bags and pockets; not
/// what they wear, nor what is inside their body.
pub fn at_hand(sim: &Sim, who: Ent) -> Vec<Ent> {
    settle(sim, who);
    let mut out = Vec::new();
    let mut frontier: Vec<Ent> = space::contents(sim, who);
    for depth in 0..4 {
        let mut next = Vec::new();
        for e in frontier {
            let v = e.view(&sim.world);
            if depth == 0 {
                if v.try_cloned::<&Carried>()
                    .is_some_and(|c| c.how == How::Inside)
                {
                    continue;
                }
                if claimed(sim, e) {
                    next.extend(space::contents(sim, e));
                    continue;
                }
            }
            out.push(e);
            next.extend(space::contents(sim, e));
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    out
}

/// Whether `actor` has `item` on them to handle: within them and not worn (held, in a bag or pocket, or
/// inside their body).
pub fn has_on_them(sim: &Sim, actor: Ent, item: Ent) -> bool {
    space::is_within(sim, item, actor) && !claimed(sim, item)
}

/// Tag on kinds made to be put inside one's own body for its care, not for sex (a tampon).
pub const BODY_CARE: &str = "base:BodyCare";

/// Whether `actor` can reach `thing` to use it: on them, or where they are and not on someone else.
pub fn within_reach(sim: &Sim, actor: Ent, thing: Ent) -> bool {
    if space::is_within(sim, thing, actor) {
        return true;
    }
    space::place_of(sim, thing).is_some()
        && space::place_of(sim, thing) == space::place_of(sim, actor)
        && carrier(sim, thing).is_none()
}

/// The person `item` is inside of, through containers, if any.
pub fn carrier(sim: &Sim, item: Ent) -> Option<Ent> {
    if !sim.is_alive(item) {
        return None;
    }
    let mut c = space::container(sim, item);
    for _ in 0..16 {
        let x = c?;
        if life::is_person(sim, x) {
            return Some(x);
        }
        if x.view(&sim.world).has(space::Place::id()) {
            return None;
        }
        c = space::container(sim, x);
    }
    None
}

// ----- hands ---------------------------------------------------------------------------------------------

/// What `who`'s hands hold: whether each can hold at all, how full each is (0 to 1), and whether things are
/// clutched in the arms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hands {
    pub usable: [bool; 2],
    pub used: [f32; 2],
    pub arms: bool,
}

impl Hands {
    fn i(side: Side) -> usize {
        match side {
            Side::Left => 0,
            Side::Right => 1,
        }
    }
    pub fn capacity(&self) -> f32 {
        self.usable.iter().filter(|u| **u).count() as f32
    }
    /// Free hands, in hand loads.
    pub fn free(&self) -> f32 {
        if self.arms {
            return 0.0;
        }
        [Side::Left, Side::Right]
            .iter()
            .filter(|s| self.usable[Self::i(**s)])
            .map(|s| (1.0 - self.used[Self::i(*s)]).max(0.0))
            .sum()
    }
    /// Hands free to work with: a hand holding no more than a small thing or two between its fingers still
    /// works.
    pub fn working(&self) -> f32 {
        if self.arms {
            return 0.0;
        }
        [0, 1]
            .iter()
            .filter(|i| self.usable[**i])
            .map(|i| {
                if self.used[*i] <= PALMED + EPS {
                    1.0
                } else {
                    (1.0 - self.used[*i]).max(0.0)
                }
            })
            .sum()
    }
    /// How full the hands are: 0 empty, 1 full, more with things in the arms.
    pub fn fullness(&self) -> f32 {
        let cap = self.capacity();
        if self.arms {
            return 1.25;
        }
        if cap <= 0.0 {
            return 0.0;
        }
        1.0 - self.free() / cap
    }
}

pub fn hand_usable(sim: &Sim, who: Ent, side: Side) -> bool {
    if body::part(sim, who, side.key()).is_none() {
        return false;
    }
    let list = sim.res::<Carry>().unusable.clone();
    !list.iter().any(|f| f(sim, who, side))
}

/// `who`'s hands, not counting what is in `except`.
pub fn hands(sim: &Sim, who: Ent, except: &[Ent]) -> Hands {
    settle(sim, who);
    hands_now(sim, who, except)
}

fn hands_now(sim: &Sim, who: Ent, except: &[Ent]) -> Hands {
    let mut h = Hands {
        usable: [
            hand_usable(sim, who, Side::Left),
            hand_usable(sim, who, Side::Right),
        ],
        ..Default::default()
    };
    for (e, c) in placed(sim, who) {
        if except.contains(&e) {
            continue;
        }
        let l = load(sim, e).min(1.0);
        match c.how {
            How::Left => h.used[0] += l,
            How::Right => h.used[1] += l,
            How::Both => {
                h.used[0] += 1.0;
                h.used[1] += 1.0;
            }
            How::Arms => h.arms = true,
            _ => {}
        }
    }
    h
}

/// Free hands of `who`, not counting what is in `except`.
pub fn free_hands(sim: &Sim, who: Ent, except: &[Ent]) -> f32 {
    hands(sim, who, except).free()
}

const EPS: f32 = 1e-3;
/// What a hand can hold and still work, in hand loads.
const PALMED: f32 = 0.25;

fn hand_for(sim: &Sim, who: Ent, item: Ent) -> Option<Carried> {
    let h = hands_now(sim, who, &[item]);
    if h.arms {
        return None;
    }
    let l = load(sim, item);
    let part = |s: Side| body::part(sim, who, s.key());
    let open = |s: Side| h.usable[Hands::i(s)] && h.used[Hands::i(s)] <= PALMED + EPS;
    if l >= 2.0 {
        return (open(Side::Left) && open(Side::Right)).then(|| Carried {
            how: How::Both,
            part: part(Side::Right),
            feature: String::new(),
        });
    }
    let side = if l >= 1.0 {
        [Side::Right, Side::Left].into_iter().find(|s| open(*s))
    } else {
        let fits = |s: Side| h.usable[Hands::i(s)] && h.used[Hands::i(s)] + l <= 1.0 + EPS;
        // Small things go with small things already in a hand, keeping the other free.
        [Side::Right, Side::Left]
            .into_iter()
            .find(|s| fits(*s) && h.used[Hands::i(*s)] > EPS)
            .or_else(|| [Side::Right, Side::Left].into_iter().find(|s| fits(*s)))
    }?;
    Some(Carried {
        how: side.how(),
        part: part(side),
        feature: String::new(),
    })
}

fn strap_for(sim: &Sim, who: Ent, item: Ent) -> Option<Carried> {
    let on = item.view(&sim.world).try_cloned::<&Strap>()?.on;
    if on == StrapOn::Hand {
        return None;
    }
    if on == StrapOn::Back
        && !placed(sim, who)
            .iter()
            .any(|(e, c)| *e != item && c.how == How::Back)
    {
        return Some(Carried {
            how: How::Back,
            part: body::part(sim, who, "torso"),
            feature: "upper_back".into(),
        });
    }
    shoulder_for(sim, who, item)
}

/// A free shoulder for `item`'s strap.
fn shoulder_for(sim: &Sim, who: Ent, item: Ent) -> Option<Carried> {
    let taken = placed(sim, who);
    ["left_shoulder", "right_shoulder"]
        .into_iter()
        .find_map(|k| {
            let p = body::part(sim, who, k)?;
            let free = !taken
                .iter()
                .any(|(e, c)| *e != item && c.how == How::Shoulder && c.part == Some(p));
            free.then(|| Carried {
                how: How::Shoulder,
                part: Some(p),
                feature: String::new(),
            })
        })
}

/// Where on `who` `item` would be carried now: a strap slot for a bag made for one, else a free hand by
/// its load, else a strap slot for anything with a strap.
pub fn slot_for(sim: &Sim, who: Ent, item: Ent) -> Option<Carried> {
    strap_for(sim, who, item).or_else(|| hand_for(sim, who, item))
}

/// A container `who` carries (a bag, a pocket) that `item` fits in, other than `item`'s own container:
/// the smallest that takes it.
pub fn stow_for(sim: &Sim, who: Ent, item: Ent) -> Option<Ent> {
    let current = space::container(sim, item);
    let mut best: Option<(i64, Ent)> = None;
    let mut frontier = space::contents(sim, who);
    for _ in 0..3 {
        let mut next = Vec::new();
        for c in frontier {
            if c == item || space::is_within(sim, c, item) {
                continue;
            }
            let v = c.view(&sim.world);
            if v.try_cloned::<&Carried>()
                .is_some_and(|k| k.how == How::Inside)
            {
                continue;
            }
            next.extend(space::contents(sim, c));
            let Some(cap) = v.try_cloned::<&Container>() else {
                continue;
            };
            if Some(c) == current || fits_in(sim, item, c).is_err() {
                continue;
            }
            if best.is_none_or(|(b, _)| cap.capacity_ul < b) {
                best = Some((cap.capacity_ul, c));
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    best.map(|(_, c)| c)
}

/// Whether `item` fits into container `into`: room by volume, and through its opening by size.
pub fn fits_in(sim: &Sim, item: Ent, into: Ent) -> Result<(), Refusal> {
    let cap = into
        .view(&sim.world)
        .try_cloned::<&Container>()
        .ok_or_else(|| Refusal::new("base:not_a_container", life::display_name(sim, into)))?;
    if into == item || space::is_within(sim, into, item) {
        return Err(Refusal::new(
            "base:bad_request",
            "a thing cannot go inside itself",
        ));
    }
    let [a, b, c] = dims(sim, item);
    let (mouth, depth) = match into.view(&sim.world).try_cloned::<&Opening>() {
        Some(o) => {
            let mut m = o.mm;
            m.sort_unstable();
            (Some(m), o.depth_mm)
        }
        None if into.view(&sim.world).has(Dims::id()) => {
            let d = dims(sim, into);
            (Some([d[1], d[2]]), 0)
        }
        None => (None, 0),
    };
    if let Some([o0, o1]) = mouth {
        let slack = |x: i32| x as f64 * 1.1;
        let deep = if depth > 0 {
            depth as f64 * 1.5
        } else {
            o1 as f64 * 1.5
        };
        if a as f64 > slack(o0) || b as f64 > slack(o1) || c as f64 > deep.max(slack(o1)) {
            return Err(Refusal::new("base:wont_fit", life::display_name(sim, into)));
        }
    }
    let used: i64 = space::contents(sim, into)
        .iter()
        .filter(|e| **e != item)
        .map(|e| bulk_ul(sim, *e))
        .sum();
    if used + bulk_ul(sim, item) > cap.capacity_ul {
        return Err(Refusal::new("base:no_room", life::display_name(sim, into)));
    }
    Ok(())
}

// ----- placing -------------------------------------------------------------------------------------------

/// Where something went on a person.
#[derive(Clone, Debug, PartialEq)]
pub enum Kept {
    Carried(Carried),
    Stowed(Ent),
    Arms,
}

fn set_carried(sim: &Sim, item: Ent, c: Carried) {
    item.view(&sim.world).set(c);
}

/// Puts `item` on `who`: in a free hand (or a strap slot), else in a bag or pocket of theirs it fits in.
/// `None` (and `item` left where it was) when neither has room.
pub fn keep(sim: &Sim, who: Ent, item: Ent) -> Option<Kept> {
    settle(sim, who);
    if let Some(c) = slot_for(sim, who, item) {
        space::put_in(sim, item, who);
        set_carried(sim, item, c.clone());
        return Some(Kept::Carried(c));
    }
    let bag = stow_for(sim, who, item)?;
    space::put_in(sim, item, bag);
    Some(Kept::Stowed(bag))
}

/// Gives `item` to `who` however it can be carried: like [`keep`], and clutched in the arms when there is
/// no room anywhere else.
pub fn receive(sim: &Sim, who: Ent, item: Ent) -> Kept {
    if let Some(k) = keep(sim, who, item) {
        return k;
    }
    space::put_in(sim, item, who);
    set_carried(sim, item, arms());
    Kept::Arms
}

fn arms() -> Carried {
    Carried {
        how: How::Arms,
        part: None,
        feature: String::new(),
    }
}

/// Makes the invariant hold for `who`: what a placement source claims is not carried, and everything else
/// directly in them is.
pub fn settle(sim: &Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    let contents = space::contents(sim, who);
    let unplaced = |e: &Ent| {
        let v = e.view(&sim.world);
        v.has(Carried::id()) == claimed(sim, *e)
    };
    if !contents.iter().any(unplaced) {
        return;
    }
    for item in contents {
        let v = item.view(&sim.world);
        if claimed(sim, item) {
            v.remove(Carried::id());
            continue;
        }
        if v.has(Carried::id()) || v.has(space::Place::id()) {
            continue;
        }
        if let Some(c) = slot_for(sim, who, item) {
            set_carried(sim, item, c);
        } else if let Some(bag) = stow_for(sim, who, item) {
            space::put_in(sim, item, bag);
        } else {
            set_carried(sim, item, arms());
        }
    }
}

/// Puts `item` in the cavity of body part `part`: in its owner, carried inside.
pub fn put_inside(sim: &Sim, item: Ent, part: Ent) {
    let Some(bp) = part.view(&sim.world).try_cloned::<&BodyPart>() else {
        return;
    };
    let Some(cav) = part.view(&sim.world).try_cloned::<&Cavity>() else {
        return;
    };
    space::put_in(sim, item, bp.owner);
    set_carried(
        sim,
        item,
        Carried {
            how: How::Inside,
            part: Some(part),
            feature: cav.feature,
        },
    );
}

/// The body part with a cavity `e` is, with its owner and cavity.
pub fn cavity_of(sim: &Sim, e: Ent) -> Option<(Ent, Cavity)> {
    if !sim.is_alive(e) {
        return None;
    }
    let v = e.view(&sim.world);
    let cav = v.try_cloned::<&Cavity>()?;
    let bp = v.try_cloned::<&BodyPart>()?;
    Some((bp.owner, cav))
}

/// What is inside `who`'s cavity at `part`.
pub fn inside(sim: &Sim, who: Ent, part: Ent) -> Vec<Ent> {
    held(sim, who)
        .into_iter()
        .filter(|(_, c)| c.how == How::Inside && c.part == Some(part))
        .map(|(e, _)| e)
        .collect()
}

// ----- the hands constraint and pace ---------------------------------------------------------------------

/// The request's entities and the containers holding them on the actor: a bag one eats from is not in the
/// way of eating.
fn involved_closure(sim: &Sim, actor: Ent, req: &ActionRequest) -> Vec<Ent> {
    let mut out = Vec::new();
    for e in req.involved() {
        let mut cur = Some(e);
        for _ in 0..8 {
            let Some(x) = cur else { break };
            if x == actor || out.contains(&x) {
                break;
            }
            out.push(x);
            cur = space::container(sim, x);
        }
    }
    out
}

fn hands_constraint(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let need = hands_needed(sim, req.kind());
    if need <= 0.0 || !life::is_person(sim, actor) {
        return Ok(());
    }
    let except = involved_closure(sim, actor, req);
    let h = hands(sim, actor, &except);
    let need = need.min(h.capacity());
    if h.working() + EPS < need {
        return Err(Refusal::new(
            "base:hands_full",
            format!("needs {need} free hands"),
        ));
    }
    Ok(())
}

/// Heavy loads slow walking, and an armful more.
fn pace(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    if req.kind() != "base:go" || !life::is_person(sim, actor) {
        return 1.0;
    }
    let kg = load_mg(sim, actor) as f64 / 1e6;
    let heavy = 1.0 + (kg - 6.0).max(0.0) / 30.0;
    let arms = if hands(sim, actor, &[]).arms {
        1.15
    } else {
        1.0
    };
    (heavy * arms).min(2.5)
}

// ----- perception ----------------------------------------------------------------------------------------

fn possessive(sim: &Sim, observer: Ent, owner: Ent) -> String {
    if observer == owner {
        "your".into()
    } else {
        life::pronouns(sim, owner).poss
    }
}

/// Where a carried thing is, as the observer would say it: "in your left hand", "over her shoulder".
pub fn where_words(sim: &Sim, observer: Ent, owner: Ent, c: &Carried) -> String {
    let poss = possessive(sim, observer, owner);
    let side = || {
        c.part
            .and_then(|p| body::part_key(sim, p))
            .and_then(|k| k.split('_').next().map(str::to_string))
            .filter(|s| s == "left" || s == "right")
    };
    match c.how {
        How::Left => format!("in {poss} left hand"),
        How::Right => format!("in {poss} right hand"),
        How::Both => format!("in both {poss} hands"),
        How::Shoulder => match side() {
            Some(s) => format!("over {poss} {s} shoulder"),
            None => format!("over {poss} shoulder"),
        },
        How::Back => format!("on {poss} back"),
        How::Arms => format!("in {poss} arms"),
        How::Inside => format!("in {poss} {}", c.feature.replace('_', " ")),
    }
}

/// Where on the body a carried thing is, for laying it out: the part it rests on (a hand, a shoulder, the
/// back of the torso, a cavity's part) and feature.
pub fn on_body(sim: &Sim, owner: Ent, c: &Carried) -> Option<OnBody> {
    let (part, feature) = match c.how {
        How::Left => (Side::Left.key().to_string(), "palm".to_string()),
        How::Right | How::Both => (Side::Right.key().to_string(), "palm".to_string()),
        How::Arms => ("torso".to_string(), "chest".to_string()),
        How::Back => ("torso".to_string(), "upper_back".to_string()),
        How::Shoulder | How::Inside => (body::part_key(sim, c.part?)?, c.feature.clone()),
    };
    body::part(sim, owner, &part)?;
    Some(OnBody {
        part,
        feature,
        layer: 100,
    })
}

fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if life::is_person(sim, seen) {
        if !perceive::in_sight(sim, observer, seen) {
            return;
        }
        let mut shown = Vec::new();
        let mut within = Vec::new();
        for (e, c) in held(sim, seen) {
            let item = Rich::seq([
                perceive::reference(sim, observer, e),
                Rich::text(format!(" {}", where_words(sim, observer, seen, &c))),
            ]);
            if c.how.visible() {
                shown.push(item);
            } else if observer == seen {
                within.push(item);
            }
        }
        if !shown.is_empty() {
            p.glance("base:carrying", "carrying", Rich::list(shown));
        }
        if !within.is_empty() {
            p.glance("base:inside", "inside you", Rich::list(within));
        }
        if observer == seen {
            let h = hands(sim, seen, &[]);
            if h.arms || (h.capacity() > 0.0 && h.free() <= EPS) {
                let text = if h.arms {
                    "your arms are full"
                } else {
                    "your hands are full"
                };
                p.glance(
                    "base:hands_full",
                    "",
                    Span::new().text(text).tone(crate::rich::Tone::Warn),
                );
            }
        }
        return;
    }
    let Some(c) = carried(sim, seen) else {
        return;
    };
    let Some(owner) = space::container(sim, seen) else {
        return;
    };
    if !c.how.visible() && observer != owner {
        return;
    }
    if let Some(at) = on_body(sim, owner, &c) {
        p.on_body = Some(at);
    }
    p.glance(
        "base:carried",
        "",
        Rich::text(where_words(sim, observer, owner, &c)),
    );
}

/// One knows what is in the bags and pockets one carries.
fn access(sim: &Sim, observer: Ent, container: Ent) -> Option<perceive::Access> {
    (container != observer && space::is_within(sim, container, observer))
        .then_some(perceive::Access::Known)
}

/// What the people one is with hold in their hands and carry on their shoulders and backs.
fn held_by_others(sim: &Sim, actor: Ent, out: &mut Vec<(Ent, String)>) {
    let Some(here) = space::place_of(sim, actor) else {
        return;
    };
    for p in space::contents(sim, here) {
        if p == actor || !life::is_person(sim, p) {
            continue;
        }
        for (e, c) in held(sim, p) {
            if c.how.visible() {
                out.push((e, "base:held".to_string()));
            }
        }
    }
}

// ----- decisions -----------------------------------------------------------------------------------------

/// Something set down for a moment to have one's hands free, to be picked up again once what it was set
/// down for (`for_action`) is done. On the thing.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SetDown {
    pub by: Ent,
    #[serde(with = "crate::calendar::serde_time")]
    pub at: worldsim_engine::Time,
    pub for_action: String,
    /// What it was set down for has been done.
    #[serde(default)]
    pub done: bool,
}

pub const SET_DOWN: &str = "base:set_down";
pub const PICK_UP: &str = "base:pick_up";

/// How long something set down waits for what it was set down for before its owner thinks of picking it
/// up anyway.
const SET_DOWN_FOR: Duration = Duration::mins(10);

/// The param on setting something down to free one's hands: the kind of request it frees them for.
const SET_DOWN_FOR_KIND: &str = "for";

/// What clears full hands for a request, as a step it implies: into a bag one carries if it fits, else
/// down where one is, the biggest thing in the way first.
fn free_hands_for(
    sim: &Sim,
    actor: Ent,
    blocked: &ActionRequest,
    why: &Refusal,
) -> Option<ActionRequest> {
    // Setting one thing down to take up another only swaps what fills the hands.
    // Freeing the hands to free the hands goes nowhere.
    let freeing = matches!(
        blocked.params.get("purpose").and_then(|p| p.as_str()),
        Some(TIDY | SET_DOWN | PICK_UP)
    );
    if why.code != "base:hands_full" || blocked.kind() == "base:take" || freeing {
        return None;
    }
    let except = involved_closure(sim, actor, blocked);
    let (item, _) = held(sim, actor)
        .into_iter()
        .filter(|(e, c)| {
            matches!(c.how, How::Left | How::Right | How::Both | How::Arms) && !except.contains(e)
        })
        .map(|(e, _)| (e, load(sim, e)))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))?;
    let stow = stow_for(sim, actor, item)
        .map(|bag| {
            ActionRequest::new("base:put")
                .target(item)
                .target(bag)
                .param("purpose", SET_DOWN)
        })
        .filter(|r| agency::check(sim, actor, r).is_ok());
    Some(stow.unwrap_or_else(|| {
        ActionRequest::new("base:put")
            .target(item)
            .param("purpose", SET_DOWN)
            .param(SET_DOWN_FOR_KIND, blocked.kind())
    }))
}

/// Picking up again what one set down here.
fn propose_pick_up(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    for (e, _) in set_down_here(sim, who) {
        out.push(
            ActionRequest::new("base:take")
                .target(e)
                .param("purpose", PICK_UP),
        );
    }
}

/// What `who` set down where they are and wants back now (what it was set down for is done, or it has
/// waited long enough), each with whether that is done, if they could take it up again now.
fn set_down_here(sim: &Sim, who: Ent) -> Vec<(Ent, bool)> {
    let Some(here) = space::place_of(sim, who) else {
        return Vec::new();
    };
    let now = sim.now();
    space::contents(sim, here)
        .into_iter()
        .filter_map(|e| {
            let s = e.view(&sim.world).try_cloned::<&SetDown>()?;
            (s.by == who
                && (s.done || s.at + SET_DOWN_FOR <= now)
                && agency::check(sim, who, &ActionRequest::new("base:take").target(e)).is_ok())
            .then_some((e, s.done))
        })
        .collect()
}

/// What picking up again what one set down, once what it was set down for is done, is worth.
const PICK_UP_VALUE: f64 = 1.0;

/// Picking up what one set down comes right after what it was set down for; otherwise once nothing more
/// pressing is. What one has just put down to free one's hands is not taken straight back up for anything
/// else, and nobody walks off without what they set down and want back.
fn appraise_pick_up(sim: &Sim, who: Ent, req: &ActionRequest) -> f64 {
    if req.kind() == "base:go" {
        return if set_down_here(sim, who).is_empty() {
            0.0
        } else {
            -PICK_UP_VALUE
        };
    }
    let set_down = req
        .targets
        .first()
        .filter(|_| req.kind() == "base:take")
        .and_then(|e| e.view(&sim.world).try_cloned::<&SetDown>())
        .filter(|s| s.by == who);
    let Some(s) = set_down else {
        return 0.0;
    };
    if req.params.get("purpose").and_then(|p| p.as_str()) == Some(PICK_UP) {
        return if s.done { PICK_UP_VALUE } else { 0.2 };
    }
    if !s.done && sim.now() < s.at + SET_DOWN_FOR {
        return -0.5;
    }
    0.0
}

pub const TIDY: &str = "base:tidy";

/// Freeing one's hands: a bag onto its strap, small things into a bag or pocket.
fn propose(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    if !life::is_person(sim, who) {
        return;
    }
    let h = hands(sim, who, &[]);
    if h.fullness() <= EPS {
        return;
    }
    for (e, c) in held(sim, who) {
        if !matches!(c.how, How::Left | How::Right | How::Both | How::Arms) {
            continue;
        }
        if let Some(s) = strap_for(sim, who, e) {
            let how = if s.how == How::Back {
                "back"
            } else {
                "shoulder"
            };
            out.push(
                ActionRequest::new("base:hold")
                    .target(e)
                    .param("how", how)
                    .param("purpose", TIDY),
            );
        } else if let Some(bag) = stow_for(sim, who, e) {
            out.push(
                ActionRequest::new("base:put")
                    .target(e)
                    .target(bag)
                    .param("purpose", TIDY),
            );
        }
    }
}

/// Fuller hands make freeing them more worth doing.
fn appraise(sim: &Sim, who: Ent, req: &ActionRequest) -> f64 {
    if req.params.get("purpose").and_then(|p| p.as_str()) != Some(TIDY) {
        return 0.0;
    }
    0.15 + 0.45 * hands(sim, who, &[]).fullness() as f64
}

fn inherit<T: ComponentId>(sim: &Sim) {
    sim.world
        .component::<T>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Dims>("base:Dims")?;
    sim.component::<Strap>("base:Strap")?;
    sim.component::<Opening>("base:Opening")?;
    sim.component::<Cavity>("base:Cavity")?;
    sim.component::<Carried>("base:Carried")?;
    sim.component::<SetDown>("base:SetDown")?;
    inherit::<Dims>(sim);
    inherit::<Strap>(sim);
    inherit::<Opening>(sim);
    inherit::<Cavity>(sim);
    sim.insert_res(Carry::default());

    // A thing that moves is no longer carried the way it was; `settle` places it anew.
    sim.world
        .observer::<flecs::OnAdd, ()>()
        .with((space::In::id(), flecs::Wildcard::ID))
        .each_iter(|it, i, _| {
            let e = it.entity(i);
            if e.has(Carried::id()) {
                e.remove(Carried::id());
            }
            if e.has(SetDown::id()) {
                e.remove(SetDown::id());
            }
        });

    agency::add_constraint(sim, hands_constraint);
    agency::add_pace(sim, pace);
    // Putting something into a sexual cavity is sexual, unless it is someone putting into their own body
    // what is made to go there for its care (a tampon).
    agency::add_sexual_classifier(sim, |sim, actor, req| {
        let care = req.targets.first().is_some_and(|i| {
            sim.is_alive(*i)
                && sim
                    .names
                    .id(BODY_CARE)
                    .is_some_and(|id| i.view(&sim.world).has(Entity::new(id)))
        });
        req.kind() == "base:put"
            && req
                .targets
                .get(1)
                .and_then(|e| cavity_of(sim, *e))
                .is_some_and(|(owner, c)| c.sexual && !(care && owner == actor))
    });
    perceive::add_view(sim, view);
    perceive::add_access(sim, access);
    crate::refer::add_source(sim, held_by_others);
    crate::decide::add_proposer(sim, propose);
    crate::decide::add_appraiser(sim, appraise);
    agency::add_preparation(sim, free_hands_for);
    crate::decide::add_proposer(sim, propose_pick_up);
    crate::decide::add_appraiser(sim, appraise_pick_up);
    sim.subscribe::<agency::ActionCompleted>(|sim, s| {
        settle(sim, s.actor);
        if s.request.kind() == "base:put"
            && s.request.targets.len() == 1
            && s.request.params.get("purpose").and_then(|p| p.as_str()) == Some(SET_DOWN)
            && let Some(&item) = s.request.targets.first()
            && sim.is_alive(item)
        {
            let at = sim.now();
            let for_action = s
                .request
                .params
                .get(SET_DOWN_FOR_KIND)
                .and_then(|a| a.as_str())
                .unwrap_or_default()
                .to_string();
            item.view(&sim.world).set(SetDown {
                by: s.actor,
                at,
                for_action,
                done: false,
            });
        } else if let Some(here) = space::place_of(sim, s.actor) {
            for e in space::contents(sim, here) {
                if let Some(mut d) = e.view(&sim.world).try_cloned::<&SetDown>()
                    && d.by == s.actor
                    && !d.done
                    && d.for_action == s.request.kind()
                {
                    d.done = true;
                    e.view(&sim.world).set(d);
                }
            }
        }
        for e in s.request.involved().filter(|e| sim.is_alive(*e)) {
            if let Some(p) = carrier(sim, e).or(life::is_person(sim, e).then_some(e)) {
                settle(sim, p);
            }
        }
    });
    sim.subscribe::<crate::Appeared>(|sim, a| settle(sim, a.who));

    agency::define(
        sim,
        ActionDef::new("base:hold")
            .form(
                Form::new().object("item", &["base:Item"]).param(
                    "how",
                    ParamKind::Choice {
                        options: ["left", "right", "both", "shoulder", "back"]
                            .map(String::from)
                            .to_vec(),
                    },
                    true,
                ),
            )
            .validate(|sim, actor, req| hold_as(sim, actor, req).map(|_| ()))
            .duration(|sim, actor, req, _| {
                let direct = req
                    .targets
                    .first()
                    .is_some_and(|i| space::container(sim, *i) == Some(actor));
                Duration::secs(if direct { 2 } else { 4 })
            })
            .effect(|sim, actor, req, _| {
                if let Ok(c) = hold_as(sim, actor, req) {
                    space::put_in(sim, req.targets[0], actor);
                    set_carried(sim, req.targets[0], c);
                }
                Step::Done
            }),
    )?;
    Ok(())
}

/// How `base:hold` would carry its item: as `params.how` says, or in the other hand when it says nothing.
fn hold_as(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<Carried, Refusal> {
    let [item] = req.targets.as_slice() else {
        return Err(Refusal::new("base:bad_request", "expects [item]"));
    };
    let item = *item;
    if !has_on_them(sim, actor, item) {
        return Err(Refusal::new("base:not_held", life::display_name(sim, item)));
    }
    let now = carried(sim, item);
    let want = match req.params.get("how").and_then(|v| v.as_str()) {
        Some(w) => w.to_string(),
        None => match now.as_ref().map(|c| c.how) {
            Some(How::Left) => "right".into(),
            Some(How::Right) => "left".into(),
            _ => "right".into(),
        },
    };
    let full = || Refusal::new("base:hands_full", life::display_name(sim, item));
    let h = hands(sim, actor, &[item]);
    let l = load(sim, item);
    let hand = |side: Side| -> Result<Carried, Refusal> {
        let i = Hands::i(side);
        let room = if l >= 1.0 {
            h.used[i] <= EPS
        } else {
            h.used[i] + l <= 1.0 + EPS
        };
        if !h.usable[i] || h.arms || !room || l >= 2.0 {
            return Err(full());
        }
        Ok(Carried {
            how: side.how(),
            part: body::part(sim, actor, side.key()),
            feature: String::new(),
        })
    };
    let strap = || item.view(&sim.world).try_cloned::<&Strap>().map(|s| s.on);
    let c = match want.as_str() {
        "left" => hand(Side::Left)?,
        "right" => hand(Side::Right)?,
        "both" => {
            if h.arms || !h.usable.iter().all(|u| *u) || h.used.iter().any(|u| *u > EPS) {
                return Err(full());
            }
            Carried {
                how: How::Both,
                part: body::part(sim, actor, Side::Right.key()),
                feature: String::new(),
            }
        }
        "shoulder" | "back" => {
            let fits = match strap() {
                Some(StrapOn::Back) => true,
                Some(StrapOn::Shoulder) => want == "shoulder",
                _ => false,
            };
            if !fits {
                return Err(Refusal::new("base:no_strap", life::display_name(sim, item)));
            }
            let slot = strap_for(sim, actor, item)
                .filter(|s| (s.how == How::Back) == (want == "back"))
                .or_else(|| {
                    // A backpack can go over one shoulder when asked to.
                    (want == "shoulder")
                        .then(|| shoulder_for(sim, actor, item))
                        .flatten()
                });
            slot.ok_or_else(|| Refusal::new("base:no_room", life::display_name(sim, item)))?
        }
        _ => {
            return Err(Refusal::new(
                "base:bad_request",
                "how: left, right, both, shoulder or back",
            ));
        }
    };
    if now.as_ref() == Some(&c) {
        return Err(Refusal::new(
            "base:already_held",
            life::display_name(sim, item),
        ));
    }
    Ok(c)
}
