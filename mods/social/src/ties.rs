//! Relationships: how each person sees each other person they know.
//!
//! A [`Tie`] is directed: Ann's tie to Bob is Ann's view of Bob. It holds familiarity, affection, trust,
//! respect, attraction and banter (how much the two joke with each other, which sets how a tease is read),
//! plus the bonds between them (friend, partner, family). History, shared experiences and in-jokes live in
//! the mind graph; the tie holds the running dimensions that interpretation and decisions read.
//!
//! Attraction has sexual meaning. It counts only while the guarded relation `(social:AttractedTo, other)`
//! holds, so the minor/adult invariant governs it as state: it can never point at or come from a minor.

use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_base::{invariant, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Bond {
    Friend,
    Partner,
    Spouse,
    Ex,
    Parent,
    Child,
    Sibling,
    Relative,
    Flatmate,
    Neighbour,
    Colleague,
    Classmate,
    Rival,
}

impl Bond {
    pub fn is_family(self) -> bool {
        matches!(
            self,
            Bond::Parent | Bond::Child | Bond::Sibling | Bond::Relative | Bond::Spouse
        )
    }
    pub fn is_romantic(self) -> bool {
        matches!(self, Bond::Partner | Bond::Spouse)
    }
    /// The bond as the other side sees it.
    pub fn converse(self) -> Bond {
        match self {
            Bond::Parent => Bond::Child,
            Bond::Child => Bond::Parent,
            b => b,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tie {
    pub other: Ent,
    /// 0..1: from a face seen once to someone known for a lifetime.
    #[serde(default)]
    pub familiarity: f32,
    /// -1..1.
    #[serde(default)]
    pub affection: f32,
    /// 0..1; 0.5 is no reason either way.
    #[serde(default = "half")]
    pub trust: f32,
    /// -1..1.
    #[serde(default)]
    pub respect: f32,
    /// 0..1; meaningful only while the guarded attraction relation holds.
    #[serde(default)]
    pub attraction: f32,
    /// 0..1: how much playful teasing is the norm between the two.
    #[serde(default)]
    pub banter: f32,
    /// 0..1: how sure this person is of the other's name, from being introduced, hearing them called
    /// by it, or a shared past. They use it from [`NAME_SURE`].
    #[serde(default)]
    pub name_known: f32,
    /// What this person calls the other, if not their given name.
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub bonds: Vec<Bond>,
    #[serde(default, with = "worldsim_base::calendar::serde_time")]
    pub met: Time,
    #[serde(default, with = "worldsim_base::calendar::serde_time")]
    pub last: Time,
    /// Conversations had together.
    #[serde(default)]
    pub contacts: u32,
}

/// How sure someone must be of a name to use it.
pub const NAME_SURE: f32 = 0.5;

fn half() -> f32 {
    0.5
}

impl Tie {
    pub fn new(other: Ent, now: Time) -> Self {
        Tie {
            other,
            familiarity: 0.0,
            affection: 0.0,
            trust: 0.5,
            respect: 0.0,
            attraction: 0.0,
            banter: 0.0,
            name_known: 0.0,
            nick: None,
            bonds: Vec::new(),
            met: now,
            last: now,
            contacts: 0,
        }
    }

    /// Whether they know the other's name well enough to use it.
    pub fn knows_name(&self) -> bool {
        self.name_known >= NAME_SURE
    }

    /// Familiarity at `now`: it fades without contact, more slowly the deeper it is.
    pub fn familiarity_at(&self, now: Time) -> f32 {
        let days = (now.0 - self.last.0).max(0) as f32 / 86_400_000.0;
        let half_life = 60.0 + 3000.0 * self.familiarity * self.familiarity;
        let floor = if self.bonds.iter().any(|b| b.is_family()) {
            self.familiarity * 0.8
        } else {
            0.0
        };
        (self.familiarity * 0.5f32.powf(days / half_life)).max(floor)
    }

    /// A summary of how close the tie is, 0..1, for choosing whom to talk to and how.
    pub fn closeness(&self, now: Time) -> f32 {
        let f = self.familiarity_at(now);
        (f * 0.6 + self.affection.max(0.0) * 0.4).clamp(0.0, 1.0)
    }

    /// Strength band for coarse counting.
    pub fn band(&self, now: Time) -> usize {
        match self.closeness(now) {
            c if c < 0.15 => 0,
            c if c < 0.4 => 1,
            c if c < 0.7 => 2,
            _ => 3,
        }
    }
}

/// Everyone a person knows, sorted by `other`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Ties {
    pub list: Vec<Tie>,
}

impl Ties {
    pub fn get(&self, other: Ent) -> Option<&Tie> {
        self.list
            .binary_search_by_key(&other, |t| t.other)
            .ok()
            .map(|i| &self.list[i])
    }
    pub fn get_mut(&mut self, other: Ent) -> Option<&mut Tie> {
        self.list
            .binary_search_by_key(&other, |t| t.other)
            .ok()
            .map(|i| &mut self.list[i])
    }
    pub fn entry(&mut self, other: Ent, now: Time) -> &mut Tie {
        let i = match self.list.binary_search_by_key(&other, |t| t.other) {
            Ok(i) => i,
            Err(i) => {
                self.list.insert(i, Tie::new(other, now));
                i
            }
        };
        &mut self.list[i]
    }
    pub fn remove(&mut self, other: Ent) -> Option<Tie> {
        self.list
            .binary_search_by_key(&other, |t| t.other)
            .ok()
            .map(|i| self.list.remove(i))
    }
    pub fn sort(&mut self) {
        self.list.sort_by_key(|t| t.other);
        self.list.dedup_by_key(|t| t.other);
    }
}

/// The guarded relation that must hold for attraction to count.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct AttractedTo;

/// Who a person can be attracted to, by body plan. Adults only; never set on a minor.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Orientation {
    pub plans: Vec<Ent>,
    /// 0..1: how readily attraction forms at all.
    pub drive: f32,
}

/// Terms other mods add to how attractive one person finds another (appearance from clothing, hygiene
/// from the body area). Each returns a contribution in -1..1.
pub type AttractionTerm = Rc<dyn Fn(&Sim, Ent, Ent) -> f32>;

#[derive(Default)]
pub struct AttractionTerms(pub Vec<AttractionTerm>);

pub fn add_attraction_term(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> f32 + 'static) {
    sim.res_mut::<AttractionTerms>().0.push(Rc::new(f));
}

pub fn ties(sim: &Sim, who: Ent) -> Option<Ties> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world).try_cloned::<&Ties>()
}

pub fn tie(sim: &Sim, a: Ent, b: Ent) -> Option<Tie> {
    ties(sim, a)?.get(b).cloned()
}

/// Changes `a`'s tie to `b` through `f`, creating it if needed. Writes nothing for non-people.
pub fn with_tie<R>(sim: &mut Sim, a: Ent, b: Ent, f: impl FnOnce(&mut Tie) -> R) -> Option<R> {
    if a == b || !sim.is_alive(a) || !sim.is_alive(b) || !life::is_person(sim, a) {
        return None;
    }
    let now = sim.now();
    let mut ts = ties(sim, a).unwrap_or_default();
    let t = ts.entry(b, now);
    // Fold the fade since the last contact into the stored value before changing it.
    t.familiarity = t.familiarity_at(now);
    let r = f(t);
    clamp(t);
    a.view(&sim.world).set(ts);
    Some(r)
}

fn clamp(t: &mut Tie) {
    t.familiarity = t.familiarity.clamp(0.0, 1.0);
    t.affection = t.affection.clamp(-1.0, 1.0);
    t.trust = t.trust.clamp(0.0, 1.0);
    t.respect = t.respect.clamp(-1.0, 1.0);
    t.attraction = t.attraction.clamp(0.0, 1.0);
    t.banter = t.banter.clamp(0.0, 1.0);
}

/// A change to a tie, as fractions of the remaining room in each direction so that values saturate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Nudge {
    pub familiarity: f32,
    pub affection: f32,
    pub trust: f32,
    pub respect: f32,
    pub banter: f32,
    pub attraction: f32,
}

fn toward(v: f32, by: f32, lo: f32, hi: f32) -> f32 {
    if by >= 0.0 {
        v + by * (hi - v)
    } else {
        v + by * (v - lo)
    }
}

/// Applies a nudge to `a`'s view of `b`. Attraction changes only where the invariant allows it.
pub fn nudge(sim: &mut Sim, a: Ent, b: Ent, n: Nudge) {
    let attraction_ok = n.attraction != 0.0 && may_be_attracted(sim, a, b);
    let now = sim.now();
    let became = with_tie(sim, a, b, |t| {
        t.familiarity = toward(t.familiarity, n.familiarity, 0.0, 1.0);
        // Positive sentiment override: a slight from family, a partner or a friend is read charitably
        // and weighs less than the same from anyone else.
        let close = t
            .bonds
            .iter()
            .any(|b| b.is_family() || b.is_romantic() || *b == Bond::Friend);
        let affection = if n.affection < 0.0 && close {
            0.4 * n.affection
        } else {
            n.affection
        };
        t.affection = toward(t.affection, affection, -1.0, 1.0);
        t.trust = toward(t.trust, n.trust, 0.0, 1.0);
        t.respect = toward(t.respect, n.respect, -1.0, 1.0);
        t.banter = toward(t.banter, n.banter, 0.0, 1.0);
        if attraction_ok {
            t.attraction = toward(t.attraction, n.attraction, 0.0, 1.0);
        }
        t.last = now;
        t.attraction
    });
    if attraction_ok && let Some(level) = became {
        set_attracted(sim, a, b, level > 0.05);
    }
}

/// Whether `a` can hold attraction to `b` at all: both adults by the invariant, and `b` within `a`'s
/// orientation.
pub fn may_be_attracted(sim: &Sim, a: Ent, b: Ent) -> bool {
    if invariant::check(sim, [a, b]).is_err() {
        return false;
    }
    let Some(o) = orientation(sim, a) else {
        return false;
    };
    let plan = b
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()
        .map(|bd| bd.plan);
    plan.is_some_and(|p| o.plans.contains(&p))
}

fn set_attracted(sim: &mut Sim, a: Ent, b: Ent, on: bool) {
    let v = a.view(&sim.world);
    let has = v.has((AttractedTo::id(), b.0));
    if on && !has {
        v.add((AttractedTo::id(), b.0));
    } else if !on && has {
        v.remove((AttractedTo::id(), b.0));
    }
}

/// `a`'s attraction to `b`, 0 unless the guarded relation holds.
pub fn attraction(sim: &Sim, a: Ent, b: Ent) -> f32 {
    if !sim.is_alive(a) || !sim.is_alive(b) || !a.view(&sim.world).has((AttractedTo::id(), b.0)) {
        return 0.0;
    }
    tie(sim, a, b).map(|t| t.attraction).unwrap_or(0.0)
}

/// How attractive `a` finds `b` on first sight: orientation, personal taste, and other mods' terms.
pub fn first_impression(sim: &Sim, a: Ent, b: Ent, taste: f32) -> f32 {
    if !may_be_attracted(sim, a, b) {
        return 0.0;
    }
    let drive = orientation(sim, a).map(|o| o.drive).unwrap_or(0.0);
    let terms: f32 = sim
        .res::<AttractionTerms>()
        .0
        .clone()
        .iter()
        .map(|f| f(sim, a, b))
        .sum();
    (drive * (taste + terms * 0.5)).clamp(0.0, 1.0)
}

/// How drawn `a` is to `b` sexually, as the relationship makes it (roughly -1..1), for the body area's
/// propositions and consent: attraction counts more the better they know each other, a partner's
/// affection draws, dislike and distrust put off, and family is out of the question. 0 unless both are
/// adults by the invariant.
pub fn sexual_interest(sim: &Sim, a: Ent, b: Ent) -> f64 {
    if invariant::check(sim, [a, b]).is_err() {
        return 0.0;
    }
    let Some(t) = tie(sim, a, b) else {
        return 0.0;
    };
    if t.bonds.iter().any(|x| x.is_family() && *x != Bond::Spouse) {
        return -1.0;
    }
    let fam = t.familiarity_at(sim.now());
    let romantic = t.bonds.iter().any(|x| x.is_romantic());
    let attraction = attraction(sim, a, b);
    let mut i = attraction * (0.3 + 0.7 * fam);
    if romantic {
        i += 0.2 + 0.3 * t.affection.max(0.0);
    }
    if t.bonds.contains(&Bond::Ex) {
        i -= 0.2;
    }
    i -= 0.5 * (-t.affection).max(0.0) + 0.4 * (0.5 - t.trust).max(0.0);
    i as f64
}

/// Records that two people met, creating ties both ways if needed.
pub fn meet(sim: &mut Sim, a: Ent, b: Ent) {
    for (x, y) in [(a, b), (b, a)] {
        let first = tie(sim, x, y).is_none();
        with_tie(sim, x, y, |t| {
            t.familiarity = t.familiarity.max(0.02);
        });
        if first && may_be_attracted(sim, x, y) {
            let seed = sim
                .world
                .try_cloned::<&worldsim_base::WorldStart>()
                .map(|w| w.seed)
                .unwrap_or(0);
            let keys = [
                0x7A57E,
                crate::mindlink::person_key(sim, x),
                crate::mindlink::person_key(sim, y),
            ];
            let taste = worldsim_base::rng::Rng::keyed(seed, &keys).unit() as f32 * 1.4 - 0.5;
            let level = first_impression(sim, x, y, taste);
            if level > 0.05 {
                with_tie(sim, x, y, |t| t.attraction = level);
                set_attracted(sim, x, y, true);
            }
        }
    }
}

/// Minutes of time spent together that take a tie from no familiarity to about two thirds of full: some
/// fifty hours of talk.
const FAMILIARITY_MINUTES: f32 = 3000.0;

/// `a` spent `minutes` with `b` (in conversation): familiarity grows with time shared, not with how
/// many things were said.
pub fn shared_time(sim: &mut Sim, a: Ent, b: Ent, minutes: f32) {
    let now = sim.now();
    with_tie(sim, a, b, |t| {
        t.familiarity += (1.0 - t.familiarity) * (1.0 - (-minutes / FAMILIARITY_MINUTES).exp());
        t.last = now;
    });
}

/// `a` heard `b`'s name with this sureness (0..1): being told it by them, hearing them called by it.
/// Each hearing adds to how sure they are.
pub fn learn_name(sim: &mut Sim, a: Ent, b: Ent, sureness: f32) {
    with_tie(sim, a, b, |t| {
        t.name_known = 1.0 - (1.0 - t.name_known) * (1.0 - sureness.clamp(0.0, 1.0));
    });
}

/// Adds a bond both ways (`b` is `a`'s `bond`; `a` is `b`'s converse).
pub fn bond(sim: &mut Sim, a: Ent, b: Ent, bond: Bond) {
    with_tie(sim, a, b, |t| {
        if !t.bonds.contains(&bond) {
            t.bonds.push(bond);
        }
        t.name_known = 1.0;
    });
    with_tie(sim, b, a, |t| {
        let c = bond.converse();
        if !t.bonds.contains(&c) {
            t.bonds.push(c);
        }
        t.name_known = 1.0;
    });
}

/// How `speaker` refers to `e` by name, if they know it.
pub fn name_for(sim: &Sim, speaker: Ent, e: Ent) -> Option<String> {
    if !life::is_person(sim, e) {
        let n = e
            .view(&sim.world)
            .try_cloned::<&worldsim_base::life::PersonName>()?;
        return Some(n.given);
    }
    let t = tie(sim, speaker, e);
    if let Some(n) = t.as_ref().and_then(|t| t.nick.clone()) {
        return Some(n);
    }
    let known = t.as_ref().is_some_and(Tie::knows_name);
    if !known {
        return None;
    }
    let n = e
        .view(&sim.world)
        .try_cloned::<&worldsim_base::life::PersonName>()?;
    if t.as_ref().is_some_and(|t| t.bonds.contains(&Bond::Parent)) {
        match crate::word::pronouns(sim, e).subj.as_str() {
            "she" => return Some("Mom".into()),
            "he" => return Some("Dad".into()),
            _ => {}
        }
    }
    Some(n.given)
}

pub struct TieNamer;

impl crate::word::Namer for TieNamer {
    fn name_for(&self, sim: &Sim, speaker: Ent, e: Ent) -> Option<String> {
        name_for(sim, speaker, e)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OrientationShare {
    /// Body plans attracted to; empty for no one.
    pub to: Vec<Ent>,
    pub share: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OrientationsOf {
    pub plan: Ent,
    pub shares: Vec<OrientationShare>,
}

/// How orientations are distributed, by body plan. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Orientations {
    pub list: Vec<OrientationsOf>,
}

/// An adult's orientation: set on them, or drawn from the setting's distribution by who they are. Nobody
/// under 18 has one.
pub fn orientation(sim: &Sim, who: Ent) -> Option<Orientation> {
    if !life::is_adult(sim, who) {
        return None;
    }
    if let Some(o) = who.view(&sim.world).try_cloned::<&Orientation>() {
        return Some(o);
    }
    let plan = who
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()?
        .plan;
    let dist = sim.world.try_cloned::<&Orientations>()?;
    let of = dist.list.iter().find(|o| o.plan == plan)?;
    let seed = sim
        .world
        .try_cloned::<&worldsim_base::WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng =
        worldsim_base::rng::Rng::keyed(seed, &[0x0_0A1E, crate::mindlink::person_key(sim, who)]);
    let total: f32 = of.shares.iter().map(|s| s.share).sum();
    let mut x = rng.unit() as f32 * total;
    let mut plans = Vec::new();
    for s in &of.shares {
        x -= s.share;
        if x <= 0.0 {
            plans = s.to.clone();
            break;
        }
    }
    Some(Orientation {
        plans,
        drive: 0.3 + 0.7 * rng.unit() as f32,
    })
}
