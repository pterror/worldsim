//! Fit: where each worn garment ends up on a body, and what that does.
//!
//! There is no fit state. Each garment is placed by the same operation, and every outcome the clothing
//! cases name falls out of it:
//!
//! 1. **Anchor.** The garment's top edge goes where it hangs from: the base of the neck less the neckline's
//!    drop, the upper arm for an off-the-shoulder side, the chest for a strapless top, the waist for a
//!    waistband. Raised arms lift what hangs from the shoulders.
//! 2. **Grip of an edge that holds itself up** (strapless tops, waistbands, an off-both-shoulders
//!    neckline, stockings). A band looser than the body slides down until it rests on a level as wide as it
//!    is, unless it is only slightly loose and friction holds it. A band too small to close where it is
//!    meant to sits lower where the body is narrower (a waistband under a pregnant belly), or stays open
//!    if it has a fastening, or bursts.
//! 3. **Length.** Lower edges hang their garment length below the top edge, measured over the body's
//!    surface, so a belly or a bust uses length up. Widthwise strain shortens knits. Pulling a hem down
//!    adds at most what the fabric stretches lengthwise.
//! 4. **Passing.** An edge cannot go below a level the body is wider than it stretches to: a crop top's
//!    hem stops partway up the breast, a top pulled over a belly stops where the belly outgrows it.
//! 5. **Holding.** A tight edge on a slope is pushed towards where the body is narrower; friction holds it
//!    if the slope is gentle enough. A hem on the steep top of a pregnant belly rides up; on a gentle one
//!    it stays. Edges held only just creep while the wearer moves (see [`Drift`]).
//! 6. **The breasts.** Breast volume against cup capacity, or a tube's strain across the bust, gives
//!    overflow through whichever edge is least constrained (out of the top under a low neckline, out of
//!    the hem under a high one), tissue pressed in by a tight edge, an underwire on breast tissue, or an
//!    empty cup standing away from the breast.
//! 7. **Fastenings and seams.** Strain past what a fastening takes makes buttons gape, then a closure or
//!    seam burst; one that will not close stays open.
//! 8. **Openings.** Cut-outs, open cups, open fronts, holes and burst seams leave parts of a face open;
//!    necklines, armholes, empty cups, loose waistbands and hems are gaps a viewer can look into from the
//!    right direction (see [`crate::look`]).
//!
//! Numbers are used for lengths and girths. Slopes and strains are numbers derived from them, judged
//! against friction and stretch thresholds. Hand-modelled where generality would need physics: how far a
//! loose neckline hangs away when leaning, how raised arms lift a top, how bending lengthens the back.

use crate::figure::{Chain, Face, Figure, Lv, N, Side};
use crate::kind::*;
use crate::posture::{Pose, Posture};
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_engine::Ent;

/// Everything about one worn garment the solver needs.
#[derive(Clone, Debug)]
pub struct Spec {
    pub e: Ent,
    /// Just put on or adjusted: settles where it can rather than straining where it was.
    pub fresh: bool,
    pub g: Garment,
    pub tube: Option<Tube>,
    pub legs: Option<Legs>,
    pub legtube: Option<LegTube>,
    pub shoulders: Option<Shoulders>,
    pub sleeves: Option<Sleeves>,
    pub cups: Option<Cups>,
    pub closure: Option<Closure>,
    pub cuts: Vec<Cut>,
    pub covers: Option<Covers>,
    pub hood: Option<Hood>,
    pub fabric: Fabric,
    pub sized: Sized,
    pub set: f32,
    pub wet: f32,
    pub damage: Vec<Damage>,
    pub worn: Worn,
    /// How far its loose edge has crept, mm.
    pub drift_mm: f32,
    pub light: bool,
    pub mass_g: f32,
    /// The reference body of the plan it is cut for.
    pub reference: Rc<Figure>,
    /// Where jewelry through it pins it to the body: face and position on that face's chain.
    pub pins: Vec<(Face, f32)>,
}

/// A part of a face a garment leaves open. `center`: only a strip this wide down the midline (an open
/// front).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub face: Face,
    pub from: f32,
    pub to: f32,
    #[serde(default)]
    pub center: Option<f32>,
}

/// Which way an opening between a garment and the body faces, in the wearer's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Facing {
    Up,
    /// Forward and up: a neckline hanging away from someone leaning towards you.
    Forward,
    Down,
    Side,
    /// Up behind: a waistband gaping at the back.
    BackUp,
}

/// An opening between a garment and what is under it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub face: Face,
    /// Where the opening edge is on the face's chain, mm.
    pub at: f32,
    /// How far the garment stands away from the body there, mm.
    pub size: f32,
    pub facing: Facing,
    /// Whether looking in shows what is below `at` (a neckline) or above it (a hem).
    pub down: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Top,
    Hem,
}

/// An edge creeping by itself while the wearer moves.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Drift {
    pub edge: Edge,
    /// Down (+1) or up (-1).
    pub dir: f32,
    /// mm per hour at the wearer's current motion.
    pub rate: f32,
    /// Total creep at which it stops, mm.
    pub limit: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "flag", content = "at")]
pub enum Flag {
    /// The fastening would not close; worn open.
    CantClose,
    Unfastened,
    /// Buttons pulled apart between the buttons.
    Gaping,
    /// Closed under more strain than it should take.
    Straining,
    /// A closure or seam gave way here.
    Burst(Lv),
    DigsIn(Lv),
    WirePress,
    CupsTooSmall,
    EmptyCups,
    /// A waistband sitting under the belly because it will not close over it.
    UnderBelly,
    /// A waistband pulled down at the back.
    LowBack,
    CrotchTight,
    /// Slid down from where it was put.
    Slipped,
    /// Fallen right down.
    Fallen,
    /// Looser than the body but held by friction.
    FrictionHeld,
    /// A hem pushed up by the body's shape.
    RidesUp,
    /// Could not come down past this level.
    Stuck(Lv),
    Sheer,
    Pinned,
    Tied,
    Draped,
    /// Narrow at the hem: shortens a stride.
    Restricts,
    OffShoulder(Side),
    UnderBreasts,
    /// Breast tissue pushed out past an edge.
    Spill,
    HoodUp,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Placed {
    pub garment: Ent,
    pub layer: u8,
    pub role: Role,
    /// What it covers of each face (indexed by [`Face::i`]): from and to, mm along the face's chain.
    pub cover: [Option<(f32, f32)>; 6],
    pub holes: Vec<Span>,
    /// Whether the top of each shoulder is covered.
    pub shoulders: [bool; 2],
    /// How far down each arm a sleeve covers, mm from the shoulder point.
    pub sleeves: [f32; 2],
    /// Named spots it covers besides faces (feet, head, hands, throat).
    pub spots: Vec<String>,
    pub gaps: Vec<Gap>,
    pub opacity: Opacity,
    /// Largest strain on it: 0 relaxed, 1 at the fabric's limit; negative when loose.
    pub strain: f32,
    pub flags: Vec<Flag>,
    /// mm of each breast pushed out past an edge, and through which edge.
    pub spill: [f32; 2],
    pub spill_edge: [Option<Edge>; 2],
    pub drift: Option<Drift>,
    /// Insulation it gives as worn, clo.
    pub clo: f32,
    /// 0 (unnoticed) to 1 (unbearable).
    pub discomfort: f32,
}

impl Placed {
    fn new(s: &Spec) -> Placed {
        Placed {
            garment: s.e,
            layer: s.g.layer,
            role: s.g.role,
            cover: [None; 6],
            holes: Vec::new(),
            shoulders: [false; 2],
            sleeves: [0.0; 2],
            spots: Vec::new(),
            gaps: Vec::new(),
            opacity: s.fabric.opacity,
            strain: 0.0,
            flags: Vec::new(),
            spill: [0.0; 2],
            spill_edge: [None; 2],
            drift: None,
            clo: s.g.clo,
            discomfort: 0.0,
        }
    }
    pub fn has(&self, f: Flag) -> bool {
        self.flags.contains(&f)
    }
    fn flag(&mut self, f: Flag) {
        if !self.flags.contains(&f) {
            self.flags.push(f);
        }
    }
}

/// Strain of a band of relaxed size `c` that stretches to `cmax`, around a body of girth `g`: 0 when it
/// just fits, 1 at its limit, above 1 past it; negative when loose, as a fraction of its size.
pub fn strain(g: f32, c: f32, cmax: f32) -> f32 {
    if g <= c {
        (g - c) / c.max(1.0)
    } else {
        (g - c) / (cmax - c).max(1.0)
    }
}

/// A band looser than the body by no more than this is held by friction alone (with enough friction).
const HOLD_SLACK: f32 = 0.96;
const HOLD_FRICTION: f32 = 0.42;
/// Elastic edges grip better than plain fabric.
const BAND_GRIP: f32 = 1.3;
/// Strain beyond which tissue bulges round a band and the band is felt.
const DIG_STRAIN: f32 = 0.6;
/// Strain past a fastening's or seam's limit at which it gives way.
const BURST_STRAIN: f32 = 1.15;

/// The body as posed: bending forward lengthens the back below the waist, sitting less so.
pub fn posed(fig: &Figure, posture: Posture) -> Figure {
    let k = match posture {
        Posture::Bending => 0.15,
        Posture::Sitting => 0.08,
        Posture::Leaning => 0.04,
        _ => return fig.clone(),
    };
    let mut f = fig.clone();
    let b = Chain::Back.i();
    let rise = fig.pos[b][Lv::Crotch.i()] - fig.pos[b][Lv::Waist.i()];
    let ext = k * rise;
    for i in Lv::Waist.i()..N {
        let frac = ((fig.pos[b][i] - fig.pos[b][Lv::Waist.i()]) / rise.max(1.0)).min(1.0);
        f.pos[b][i] += ext * frac;
    }
    f
}

/// Places every worn garment on a body. `specs` in any order; results in layer order, inside first.
pub fn solve(fig: &Figure, pose: Pose, specs: &[Spec]) -> Vec<Placed> {
    let body = posed(fig, pose.posture);
    let mut order: Vec<&Spec> = specs.iter().collect();
    order.sort_by_key(|s| (s.g.layer, s.worn.order));
    order.into_iter().map(|s| place(&body, pose, s)).collect()
}

fn place(fig: &Figure, pose: Pose, s: &Spec) -> Placed {
    let mut p = Placed::new(s);
    match s.worn.mode {
        Mode::Waist | Mode::WaistFront | Mode::Draped => tied(fig, s, &mut p),
        Mode::Normal => {
            if s.tube.is_some() {
                tube(fig, pose, s, &mut p);
            } else if s.legtube.is_some() {
                legtube(fig, s, &mut p);
            }
            if let Some(c) = &s.covers {
                p.spots.extend(c.spots.iter().cloned());
            }
        }
    }
    pins(s, &mut p);
    finish(s, &mut p);
    p
}

/// One loop of a garment: where it is on the reference body and how big it is on this one.
#[derive(Clone, Copy, Debug)]
struct Loop {
    lv: Lv,
    /// Garment length from the top edge, per chain, mm.
    dist: [f32; 3],
    c: f32,
    cmax: f32,
    band: bool,
    /// Not a closed loop: unfastened, or its seam burst.
    open: bool,
}

fn chains() -> [Chain; 3] {
    [Chain::Front, Chain::Back, Chain::Side]
}

fn top_drop(t: &Tube, c: Chain) -> f32 {
    match c {
        Chain::Front => t.drop,
        Chain::Back => t.back_drop,
        Chain::Side => t.side_drop,
    }
}

/// Whether the fastening is open over reference level `lv`.
fn unfastened_at(s: &Spec, lv: Lv) -> bool {
    let Some(cl) = &s.closure else { return false };
    let within = lv >= cl.from && lv <= cl.to;
    match s.worn.fastened {
        Fasten::Closed => false,
        Fasten::Open => cl.full || within,
        Fasten::Down(to) => within && lv <= to,
    }
}

fn loops(s: &Spec, t: &Tube) -> Vec<Loop> {
    let r = &s.reference;
    let len = s.sized.length;
    let gm = s.sized.girth * (1.0 + s.set);
    let top_ref = |c: Chain| r.lv(c, t.top) + top_drop(t, c);
    let burst = |lv: Lv| {
        s.damage
            .iter()
            .any(|d| d.kind == DamageKind::Burst && d.at == lv)
    };
    let mk = |lv: Lv, off: f32, extra_back: f32, circ: f32, band: Option<Stretch>, first: bool| {
        let mut dist = [0.0; 3];
        if !first {
            for c in chains() {
                let extra = if c == Chain::Back { extra_back } else { 0.0 };
                dist[c.i()] = ((r.lv(c, lv) + off + extra - top_ref(c)) * len).max(0.0);
            }
        }
        let c = circ * gm;
        let stretch = band.unwrap_or(s.fabric.stretch).max(s.fabric.stretch);
        Loop {
            lv,
            dist,
            c,
            cmax: c * stretch.max_ratio(),
            band: band.is_some(),
            open: unfastened_at(s, lv) || burst(lv),
        }
    };
    let mut v = vec![mk(t.top, 0.0, 0.0, t.top_circ, t.top_band, true)];
    for ring in &t.rings {
        v.push(mk(ring.at, ring.off, 0.0, ring.circ, ring.band, false));
    }
    v.push(mk(
        t.hem,
        t.hem_off,
        t.back_hem_extra,
        t.hem_circ,
        t.hem_band,
        false,
    ));
    for i in 1..v.len() {
        for c in 0..3 {
            v[i].dist[c] = v[i].dist[c].max(v[i - 1].dist[c]);
        }
    }
    v
}

/// Where a tight band at `t` settles: pushed towards where the body is narrower while the surface is
/// steeper than friction holds. A band resting in a crease (narrowing towards it from both sides) stays.
fn settle_tight(
    fig: &Figure,
    chain: Chain,
    mut t: f32,
    c: f32,
    mu: f32,
    up: bool,
    down: bool,
) -> f32 {
    let slope = |i: isize| fig.slope[chain.i()][i.clamp(0, N as isize - 2) as usize];
    for _ in 0..80 {
        if fig.girth_at(t) <= c {
            break;
        }
        let r = t.round();
        let (above, below) = if (t - r).abs() < 0.026 {
            t = r;
            (slope(r as isize - 1), slope(r as isize))
        } else {
            let s = slope(t.floor() as isize);
            (s, s)
        };
        if up && above > mu && t > 0.0 {
            t = (t - 0.05).max(0.0);
        } else if down && below < -mu && t < (N - 1) as f32 {
            t += 0.05;
        } else {
            break;
        }
    }
    t
}

fn shift_to(fig: &Figure, top: &mut [f32; 6], from_t: f32, to_t: f32) {
    for f in Face::ALL {
        let c = f.chain();
        let t = fig.t_of(c, top[f.i()]) + (to_t - from_t);
        top[f.i()] = fig.at(c, t.max(0.0));
    }
}

fn mu(s: &Spec, band: bool) -> f32 {
    s.fabric.friction * if band { BAND_GRIP } else { 1.0 }
}

fn tube(fig: &Figure, pose: Pose, s: &Spec, p: &mut Placed) {
    let t = s.tube.as_ref().expect("tube");
    let len = s.sized.length;
    let mut ls = loops(s, t);
    let bifurcated = s.legs.is_some();
    let lstretch = s.fabric.length_stretch().max_ratio();
    let straps = s
        .shoulders
        .as_ref()
        .map(|sh| sh.straps)
        .unwrap_or(Straps::Wide);
    let armhole_drop = s
        .shoulders
        .as_ref()
        .map(|sh| sh.armhole_drop)
        .unwrap_or(0.0)
        * len;
    let hangs_from_shoulders =
        matches!(s.g.hang, Hang::Shoulders | Hang::Neck) && straps != Straps::None;

    // 1. Anchor.
    let mut top = [0.0f32; 6];
    for f in Face::ALL {
        let c = f.chain();
        top[f.i()] = match (c, s.g.hang) {
            (Chain::Side, Hang::Shoulders | Hang::Neck) if straps != Straps::None => {
                if s.sleeves.is_some() || (straps == Straps::Wide && s.g.hang == Hang::Shoulders) {
                    0.0
                } else {
                    fig.lv(Chain::Side, Lv::Armpit) + armhole_drop
                }
            }
            _ => fig.lv(c, t.top) + top_drop(t, c) * len,
        };
    }
    let mut off = [false; 2];
    if hangs_from_shoulders {
        for side in Side::BOTH {
            if s.worn.seat[side.i()] == Seat::Off {
                off[side.i()] = true;
                p.flag(Flag::OffShoulder(side));
                for c in [Chain::Front, Chain::Back] {
                    let f = Face::of(c, side);
                    top[f.i()] = top[f.i()].max(fig.lv(c, Lv::Armpit) - 10.0);
                }
                let f = Face::of(Chain::Side, side);
                top[f.i()] = (fig.lv(Chain::Side, Lv::Armpit) - 40.0).max(0.0);
            }
        }
        if pose.posture == Posture::ArmsRaised {
            let lift = match (&s.sleeves, straps) {
                (Some(sl), _) => {
                    let ease = sl.bicep * s.sized.girth - fig.upper_arm;
                    if ease < 40.0 { 70.0 } else { 45.0 }
                }
                (None, Straps::Wide) => 45.0,
                (None, _) => 20.0,
            };
            for v in top.iter_mut() {
                *v = (*v - lift).max(0.0);
            }
        }
    }
    if s.worn.under_breasts {
        p.flag(Flag::UnderBreasts);
        for f in [Face::FrontLeft, Face::FrontRight, Face::Left, Face::Right] {
            top[f.i()] = top[f.i()].max(fig.lv(f.chain(), Lv::Underbust) + 5.0);
        }
    }

    // 2. Grip of a self-supporting top edge.
    let self_held = matches!(s.g.hang, Hang::Chest | Hang::Waist)
        || (off[0] && off[1])
        || straps == Straps::None;
    if self_held && !ls[0].open {
        let t0 = fig.t_of(Chain::Front, top[Face::FrontLeft.i()]);
        let around_arms = off[0] && off[1] && t0 < Lv::Armpit.t() + 0.5;
        let g0 = if around_arms {
            fig.arms_girth
        } else {
            fig.girth_at(t0)
        };
        let l0 = ls[0];
        let st = strain(g0, l0.c, l0.cmax);
        let mut t_new = t0;
        if around_arms {
            // Round the upper arms, which hold a tight band; a loose one comes off them onto the trunk.
            let held = st >= 0.0
                || (g0 >= l0.c * HOLD_SLACK && mu(s, l0.band) >= HOLD_FRICTION && s.mass_g < 600.0);
            if st < 0.0 && held {
                p.flag(Flag::FrictionHeld);
            } else if !held {
                match fig.first_wider(Lv::Armpit.t(), Lv::Floor.t(), l0.c, false) {
                    Some(tr) => {
                        t_new = tr;
                        p.flag(Flag::Slipped);
                    }
                    None => {
                        t_new = Lv::Floor.t() - 0.2;
                        p.flag(Flag::Fallen);
                    }
                }
            }
        } else if st > 1.0 && s.g.hang == Hang::Waist && s.fresh {
            // Too small to close where it belongs: lower down if the body is narrower there.
            let mut best = None;
            let mut tt = t0;
            while tt <= Lv::Hip.t() {
                if fig.girth_at(tt) <= l0.cmax * 0.98 {
                    best = Some(tt);
                    break;
                }
                tt += 0.1;
            }
            match best {
                Some(b) => {
                    t_new = b;
                    p.flag(Flag::UnderBelly);
                }
                None if s.closure.is_some() => {
                    p.flag(Flag::CantClose);
                    ls[0].open = true;
                }
                None => p.flag(Flag::Burst(l0.lv)),
            }
        } else if st < 0.0 {
            let held =
                g0 >= l0.c * HOLD_SLACK && mu(s, l0.band) >= HOLD_FRICTION && s.mass_g < 600.0;
            if held {
                p.flag(Flag::FrictionHeld);
                p.drift = Some(Drift {
                    edge: Edge::Top,
                    dir: 1.0,
                    rate: 40.0 * pose.motion.creep() * (s.mass_g / 200.0).clamp(0.5, 3.0),
                    limit: 0.0,
                });
            } else {
                let until = if bifurcated {
                    Lv::Knee.t()
                } else {
                    Lv::Floor.t()
                };
                match fig.first_wider(t0, until, l0.c, false) {
                    Some(tr) => {
                        t_new = tr;
                        p.flag(Flag::Slipped);
                    }
                    None => {
                        t_new = if bifurcated {
                            Lv::Ankle.t()
                        } else {
                            Lv::Floor.t() - 0.2
                        };
                        p.flag(Flag::Fallen);
                    }
                }
            }
        } else if st > 0.0 {
            let tt = settle_tight(fig, Chain::Front, t0, l0.c, mu(s, l0.band), false, true);
            if tt > t0 + 0.01 {
                t_new = tt;
                p.flag(Flag::Slipped);
            }
        }
        if (t_new - t0).abs() > 1e-3 {
            shift_to(fig, &mut top, t0, t_new);
        }
    }

    // Creep already accumulated on a top edge held only by friction.
    if s.drift_mm > 0.0 && p.has(Flag::FrictionHeld) {
        for v in top.iter_mut() {
            *v += s.drift_mm;
        }
    }

    // A crotch seam shorter than the body's rise pulls the waistband down.
    if bifurcated {
        let crotch = ls.last().copied().expect("hem");
        for f in Face::ALL {
            let c = f.chain();
            let need = fig.lv(c, Lv::Crotch) - top[f.i()];
            let have = crotch.dist[c.i()] * lstretch;
            if need > have {
                top[f.i()] = fig.lv(c, Lv::Crotch) - have;
                if c == Chain::Back {
                    p.flag(Flag::LowBack);
                } else if c == Chain::Front && fig.belly_projection > 20.0 {
                    p.flag(Flag::UnderBelly);
                }
            }
            if need > crotch.dist[c.i()] * 1.02 {
                p.flag(Flag::CrotchTight);
            }
        }
    }

    // 3-4. Length and passing.
    let n = ls.len();
    let mut pos = vec![[0.0f32; 6]; n];
    pos[0] = top;
    let hem_dist = ls[n - 1].dist;
    for i in 1..n {
        for f in Face::ALL {
            let c = f.chain().i();
            let t_here = fig.t_of(f.chain(), top[f.i()] + ls[i].dist[c]);
            let st = strain(fig.girth_at(t_here), ls[i].c, ls[i].cmax).clamp(0.0, 1.0);
            let lenfac = 1.0 - s.fabric.poisson() * st * (ls[i].cmax / ls[i].c - 1.0);
            let mut d = ls[i].dist[c] * lenfac;
            let frac = if hem_dist[c] > 0.0 {
                ls[i].dist[c] / hem_dist[c]
            } else {
                0.0
            };
            if s.worn.pull > 0.0 {
                d += s.worn.pull.min(hem_dist[c] * (lstretch - 1.0)) * frac;
            } else if s.worn.pull < 0.0 {
                d -= (-s.worn.pull).min(hem_dist[c] * 0.7) * frac;
            }
            pos[i][f.i()] = top[f.i()] + d.max(0.0);
        }
    }
    if pose.posture == Posture::Sitting && !bifurcated {
        let hem = &mut pos[n - 1];
        for f in Face::ALL {
            let hip = fig.lv(f.chain(), Lv::Hip);
            if hem[f.i()] > hip {
                let k = if f.chain() == Chain::Front { 0.3 } else { 0.1 };
                hem[f.i()] -= k * (hem[f.i()] - hip);
            }
        }
    }
    // Only what is pulled down from above has to pass the body going down; what is stepped into or
    // held up by its own band came up from below.
    if !bifurcated && matches!(s.g.hang, Hang::Shoulders | Hang::Neck) {
        for i in 1..n {
            if ls[i].open {
                continue;
            }
            // Below the arms: above them the garment hangs from the shoulders rather than encircling them.
            let t_top = fig
                .t_of(Chain::Front, pos[0][Face::FrontLeft.i()])
                .max(Lv::Armpit.t());
            let t_i = fig.t_of(Chain::Front, pos[i][Face::FrontLeft.i()]);
            if let Some(tb) = fig.first_wider(t_top, t_i, ls[i].cmax, false)
                && tb < t_i - 1e-3
            {
                p.flag(Flag::Stuck(Lv::ALL[(tb.floor() as usize).min(N - 1)]));
                for f in Face::ALL {
                    pos[i][f.i()] = pos[i][f.i()].min(fig.at(f.chain(), tb));
                }
                for j in i + 1..n {
                    for f in Face::ALL {
                        let c = f.chain().i();
                        let most = pos[i][f.i()] + (ls[j].dist[c] - ls[i].dist[c]) * lstretch;
                        pos[j][f.i()] = pos[j][f.i()].min(most).max(pos[i][f.i()]);
                    }
                }
            }
        }
    }

    // 5. Holding: a tight hem on a slope rides up; creep it has done already is applied.
    let hem_i = n - 1;
    if !bifurcated && !ls[hem_i].open && s.g.hang != Hang::Waist {
        let h = ls[hem_i];
        let m = mu(s, h.band);
        let mut ts = [0.0f32; 2];
        for (k, c) in [Chain::Front, Chain::Back].into_iter().enumerate() {
            let face = Face::of(c, Side::Left);
            let t0 = fig.t_of(c, pos[hem_i][face.i()]);
            let t1 = settle_tight(fig, c, t0, h.c, m, true, false);
            ts[k] = t1;
            if t1 < t0 - 0.01 {
                p.flag(Flag::RidesUp);
                for side in Side::BOTH {
                    let f = Face::of(c, side);
                    pos[hem_i][f.i()] = fig.at(c, t1);
                }
            } else if fig.girth_at(t0) > h.c {
                let slope = fig.slope_at(c, t0);
                let margin = slope / m;
                if (0.75..1.0).contains(&margin) && p.drift.is_none() {
                    p.drift = Some(Drift {
                        edge: Edge::Hem,
                        dir: -1.0,
                        rate: 120.0 * (margin - 0.75) / 0.25 * pose.motion.creep(),
                        limit: 0.0,
                    });
                }
            }
        }
        let side_t = (ts[0] + ts[1]) / 2.0;
        if p.has(Flag::RidesUp) {
            for side in Side::BOTH {
                let f = Face::of(Chain::Side, side);
                pos[hem_i][f.i()] = pos[hem_i][f.i()].min(fig.at(Chain::Side, side_t));
            }
        }
        if s.drift_mm > 0.0 && p.drift.is_some_and(|d| d.edge == Edge::Hem) {
            for f in Face::ALL {
                pos[hem_i][f.i()] = (pos[hem_i][f.i()] - s.drift_mm).max(pos[0][f.i()]);
            }
        }
    }

    // Cups set where the front edge is; the band below them is what holds.
    if let Some(cups) = &s.cups
        && !s.worn.under_breasts
    {
        for f in [Face::FrontLeft, Face::FrontRight] {
            top[f.i()] = fig.lv(Chain::Front, Lv::Bust) - cups.top * len;
            pos[0][f.i()] = top[f.i()];
        }
    }

    // Coverage.
    let mut bottom = pos[hem_i];
    if let Some(legs) = &s.legs {
        for f in Face::ALL {
            let c = f.chain();
            let crotch = pos[hem_i][f.i()].max(fig.lv(c, Lv::Crotch));
            let side_cut = if c == Chain::Side {
                legs.cut * len
            } else {
                0.0
            };
            bottom[f.i()] = if legs.inseam > 0.0 {
                crotch + legs.inseam * len
            } else {
                crotch - side_cut
            };
        }
    }
    for f in Face::ALL {
        if bottom[f.i()] > top[f.i()] {
            p.cover[f.i()] = Some((top[f.i()], bottom[f.i()]));
        }
    }

    // Strain on every loop where it ended up.
    let mut max_strain = f32::MIN;
    for (i, l) in ls.iter().enumerate() {
        if l.open {
            continue;
        }
        let t_at = if i == 0 && s.cups.is_some() {
            fig.t_of(Chain::Front, fig.lv(Chain::Front, t.top) + t.drop * len)
        } else {
            fig.t_of(Chain::Front, pos[i][Face::FrontLeft.i()])
        };
        let g = if i == 0 && off[0] && off[1] && t_at < Lv::Armpit.t() + 0.5 {
            fig.arms_girth
        } else if bifurcated && i == hem_i {
            0.0
        } else {
            fig.girth_at(t_at)
        };
        if i == 0 && hangs_from_shoulders && !(off[0] && off[1]) {
            continue;
        }
        let st = strain(g, l.c, l.cmax);
        let in_closure = s
            .closure
            .as_ref()
            .is_some_and(|cl| l.lv >= cl.from && l.lv <= cl.to);
        if in_closure && s.fresh && st > 1.0 {
            // Being fastened now: it will not close, rather than closing and bursting.
            p.flag(Flag::CantClose);
            continue;
        }
        max_strain = max_strain.max(st);
        if st > BURST_STRAIN {
            p.flag(Flag::Burst(l.lv));
        } else if st > 1.0 && in_closure {
            p.flag(Flag::Straining);
        } else if st > 0.8
            && in_closure
            && s.closure
                .as_ref()
                .is_some_and(|c| c.kind == Fastener::Buttons)
        {
            p.flag(Flag::Gaping);
            let at = pos[i][Face::FrontLeft.i()];
            let w = (st - 0.8) * 100.0;
            for f in [Face::FrontLeft, Face::FrontRight] {
                p.holes.push(Span {
                    face: f,
                    from: at - 15.0,
                    to: at + 15.0,
                    center: Some(w),
                });
            }
        }
        if st > DIG_STRAIN {
            let lv = Lv::ALL[(t_at.round() as usize).min(N - 1)];
            let soft = match lv {
                Lv::BreastTop | Lv::Bust => 1.0 - fig.breast_firmness,
                Lv::Underbust | Lv::Waist | Lv::Belly | Lv::HighHip => fig.waist_softness.max(0.25),
                Lv::Thigh | Lv::MidThigh => 0.5,
                _ => 0.15,
            };
            if soft >= 0.25 {
                p.flag(Flag::DigsIn(lv));
                p.discomfort += 0.25 * ((st - DIG_STRAIN) / (1.0 - DIG_STRAIN)).min(1.5);
            }
        }
    }
    p.strain = if max_strain == f32::MIN {
        0.0
    } else {
        max_strain
    };

    // 6. The breasts.
    breasts(fig, s, &ls, &pos, p);

    // 7-8. Openings.
    openings(fig, pose, s, &ls, &pos, p);

    // Shoulders and arms.
    if hangs_from_shoulders {
        for side in Side::BOTH {
            p.shoulders[side.i()] = !off[side.i()]
                && (s.sleeves.is_some() || (straps == Straps::Wide && s.g.hang == Hang::Shoulders));
            if let Some(sl) = &s.sleeves {
                let mut l = sl.len * len;
                if off[side.i()] {
                    l = (l - 40.0).max(0.0);
                }
                if pose.posture == Posture::ArmsRaised {
                    l = (l - 40.0).max(0.0);
                }
                p.sleeves[side.i()] = l;
            }
        }
    }
    if s.worn.hood_up && s.hood.is_some() {
        p.flag(Flag::HoodUp);
        p.spots.push("head".into());
    }
    if !bifurcated {
        let hem_t = fig.t_of(Chain::Side, bottom[Face::Left.i()]);
        if hem_t > Lv::MidThigh.t()
            && !ls[hem_i].open
            && ls[hem_i].cmax < fig.girth[Lv::Knee.i()] * 1.25
        {
            p.flag(Flag::Restricts);
        }
    }
}

fn breasts(fig: &Figure, s: &Spec, ls: &[Loop], pos: &[[f32; 6]], p: &mut Placed) {
    let bust = fig.lv(Chain::Front, Lv::Bust);
    let under = fig.lv(Chain::Front, Lv::Underbust);
    let top_front = pos[0][Face::FrontLeft.i()];
    let hem_front = pos[ls.len() - 1][Face::FrontLeft.i()];
    if top_front >= under
        || hem_front <= fig.lv(Chain::Front, Lv::BreastTop)
        || s.worn.under_breasts
    {
        return;
    }
    let vol = fig.breast_ml;
    let margin_top = fig.lv(Chain::Front, Lv::BreastTop) - top_front;
    let margin_bottom = hem_front - under;
    let (excess, edge) = if let Some(cups) = &s.cups {
        let cap = cups.ml * s.sized.cup;
        let cap_max = cap
            * if cups.rigid {
                1.05
            } else {
                s.fabric.stretch.max_ratio().min(1.3)
            };
        if cups.wire && vol > cap * 1.08 {
            p.flag(Flag::WirePress);
            p.discomfort += 0.3;
        }
        if vol > cap_max {
            p.flag(Flag::CupsTooSmall);
        }
        let ratio = vol / cap.max(1.0);
        if ratio < 1.0 / 1.3 && (cups.rigid || ratio < 1.0 / 1.6) {
            p.flag(Flag::EmptyCups);
            let size = if cups.rigid { 50.0 } else { 20.0 } * (1.0 - ratio);
            for side in Side::BOTH {
                let f = Face::of(Chain::Front, side);
                p.gaps.push(Gap {
                    face: f,
                    at: pos[0][f.i()],
                    size,
                    facing: Facing::Up,
                    down: true,
                });
            }
        }
        // A cup's own top edge is its least constrained opening.
        (
            (vol - cap_max).max(0.0) / vol,
            if margin_top > 40.0 {
                Edge::Hem
            } else {
                Edge::Top
            },
        )
    } else {
        let t_bust = Lv::Bust.t();
        let ring = ls
            .iter()
            .enumerate()
            .filter(|(i, l)| !l.open && (pos[*i][Face::FrontLeft.i()] - bust).abs() < 60.0)
            .map(|(_, l)| *l)
            .next()
            .or_else(|| {
                // No loop at the bust: interpolate the garment's size there from its neighbours.
                let i = pos.iter().position(|q| q[Face::FrontLeft.i()] > bust)?;
                if i == 0 {
                    return None;
                }
                let (a, b) = (ls[i - 1], ls[i]);
                let (pa, pb) = (pos[i - 1][Face::FrontLeft.i()], pos[i][Face::FrontLeft.i()]);
                let f = ((bust - pa) / (pb - pa).max(1.0)).clamp(0.0, 1.0);
                Some(Loop {
                    c: a.c + (b.c - a.c) * f,
                    cmax: a.cmax + (b.cmax - a.cmax) * f,
                    ..b
                })
            });
        let Some(ring) = ring else { return };
        let st = strain(fig.girth_at(t_bust), ring.c, ring.cmax);
        let e = ((st - DIG_STRAIN) * 0.5).max(0.0);
        if margin_top > 60.0 && margin_bottom > 60.0 {
            // Held in on both sides: flattened, not spilling.
            (0.0, Edge::Top)
        } else {
            (
                e,
                if margin_top <= margin_bottom {
                    Edge::Top
                } else {
                    Edge::Hem
                },
            )
        }
    };
    if excess > 0.0 {
        let mm = excess
            * if edge == Edge::Top {
                fig.upper_arc
            } else {
                fig.lower_arc
            };
        p.flag(Flag::Spill);
        for side in Side::BOTH {
            p.spill[side.i()] = mm;
            p.spill_edge[side.i()] = Some(edge);
            let f = Face::of(Chain::Front, side);
            if let Some((a, b)) = p.cover[f.i()].as_mut() {
                match edge {
                    Edge::Top => *a += mm,
                    Edge::Hem => *b = (*b - mm).max(*a),
                }
            }
        }
        p.discomfort += 0.1 + excess;
    }
    // A tight edge across breast tissue presses into it.
    let t_top = fig.t_of(Chain::Front, top_front);
    if t_top > Lv::BreastTop.t() - 0.1 && t_top < Lv::Bust.t() && !ls[0].open {
        let st = strain(fig.girth_at(t_top), ls[0].c, ls[0].cmax);
        if st > DIG_STRAIN && fig.breast_firmness < 0.75 {
            p.flag(Flag::DigsIn(Lv::BreastTop));
        }
    }
}

fn openings(fig: &Figure, pose: Pose, s: &Spec, ls: &[Loop], pos: &[[f32; 6]], p: &mut Placed) {
    let len = s.sized.length;
    for cut in &s.cuts {
        for &f in &cut.faces {
            let c = f.chain();
            p.holes.push(Span {
                face: f,
                from: fig.lv(c, cut.from) + cut.from_off * len,
                to: fig.lv(c, cut.to) + cut.to_off * len,
                center: None,
            });
        }
    }
    if let Some(cups) = &s.cups
        && cups.open
        && !s.worn.under_breasts
    {
        let (a, b) = fig.areola_span();
        for f in [Face::FrontLeft, Face::FrontRight] {
            p.holes.push(Span {
                face: f,
                from: a - 5.0,
                to: b + 5.0,
                center: None,
            });
        }
    }
    for d in &s.damage {
        let size = match d.kind {
            DamageKind::Stain | DamageKind::Pinhole | DamageKind::Button => continue,
            _ => d.size_mm,
        };
        let at = fig.lv(d.face.chain(), d.at);
        p.holes.push(Span {
            face: d.face,
            from: at - size / 2.0,
            to: at + size / 2.0,
            center: None,
        });
        if d.kind == DamageKind::Burst {
            for f in [Face::Left, Face::Right] {
                let at = fig.lv(Chain::Side, d.at);
                p.holes.push(Span {
                    face: f,
                    from: at - size / 2.0,
                    to: at + size / 2.0,
                    center: None,
                });
            }
        }
    }

    // Ease over the bust: how loosely the garment hangs there.
    let bust = fig.lv(Chain::Front, Lv::Bust);
    let ease = ls
        .iter()
        .enumerate()
        .filter(|(i, _)| pos[*i][Face::FrontLeft.i()] >= bust - 80.0)
        .map(|(_, l)| l.c - fig.girth_at(Lv::Bust.t()))
        .next()
        .unwrap_or(0.0);
    let loose = ease.max(0.0);

    // Fastenings left open.
    if let Some(cl) = &s.closure
        && s.worn.fastened != Fasten::Closed
    {
        let end = match s.worn.fastened {
            Fasten::Down(lv) => lv.min(cl.to),
            _ => cl.to,
        };
        let w = match (cl.full, s.worn.fastened) {
            (true, Fasten::Open) => (60.0 + loose / 2.0).min(320.0),
            (_, Fasten::Down(_)) => 40.0 + loose / 4.0,
            _ => 60.0,
        };
        let faces = match cl.chain {
            Chain::Back => [Face::BackLeft, Face::BackRight],
            _ => [Face::FrontLeft, Face::FrontRight],
        };
        for f in faces {
            let to = if cl.full && s.worn.fastened == Fasten::Open {
                p.cover[f.i()].map(|c| c.1).unwrap_or(0.0)
            } else {
                fig.lv(f.chain(), end)
            };
            p.holes.push(Span {
                face: f,
                from: pos[0][f.i()],
                to,
                center: Some(w),
            });
        }
        p.flag(Flag::Unfastened);
    }

    // The neckline hangs away from the chest when leaning.
    if matches!(s.g.hang, Hang::Shoulders | Hang::Neck | Hang::Chest) && !s.worn.under_breasts {
        let below_collar =
            (pos[0][Face::FrontLeft.i()] - fig.lv(Chain::Front, Lv::Collar)).max(0.0);
        let slack_top = if s.g.hang == Hang::Chest {
            (-strain(
                fig.girth_at(fig.t_of(Chain::Front, pos[0][0])),
                ls[0].c,
                ls[0].cmax,
            ))
            .max(0.0)
                * ls[0].c
                * 0.4
        } else {
            0.0
        };
        let (k, facing) = match pose.posture {
            Posture::Standing | Posture::Sitting => (0.1, Facing::Up),
            Posture::Leaning => (0.5, Facing::Forward),
            Posture::Bending => (0.8, Facing::Forward),
            Posture::ArmsRaised => (0.05, Facing::Up),
            Posture::Lying => (0.05, Facing::Up),
        };
        let lean = matches!(facing, Facing::Forward);
        let size = (k * loose
            + if lean {
                0.3 * below_collar
            } else {
                0.05 * below_collar
            }
            + slack_top)
            .min(250.0);
        if size > 5.0 {
            for side in Side::BOTH {
                let f = Face::of(Chain::Front, side);
                p.gaps.push(Gap {
                    face: f,
                    at: pos[0][f.i()],
                    size,
                    facing,
                    down: true,
                });
            }
        }
    }

    // Armholes of sleeveless garments: open on the side of the trunk, and a gap to look into.
    if let Some(sh) = &s.shoulders
        && s.sleeves.is_none()
        && sh.straps == Straps::Wide
        && s.g.hang == Hang::Shoulders
    {
        let armpit = fig.lv(Chain::Side, Lv::Armpit);
        for f in [Face::Left, Face::Right] {
            p.holes.push(Span {
                face: f,
                from: armpit - 40.0,
                to: armpit + sh.armhole_drop * len,
                center: None,
            });
        }
    }
    if let Some(sh) = &s.shoulders
        && s.sleeves.is_none()
        && sh.straps != Straps::None
    {
        let raised = if pose.posture == Posture::ArmsRaised {
            40.0
        } else {
            0.0
        };
        let leaning = if matches!(pose.posture, Posture::Leaning | Posture::Bending) {
            loose / 6.0
        } else {
            0.0
        };
        let size = sh.armhole_drop * len * 0.5 + loose / 8.0 + raised + leaning;
        if size > 5.0 {
            for f in [Face::Left, Face::Right] {
                p.gaps.push(Gap {
                    face: f,
                    at: fig.lv(Chain::Side, Lv::Armpit) + sh.armhole_drop * len,
                    size,
                    facing: Facing::Side,
                    down: true,
                });
            }
        }
    }

    // Waistbands gaping at the back when bending or sitting.
    if s.g.hang == Hang::Waist
        && matches!(
            pose.posture,
            Posture::Bending | Posture::Sitting | Posture::Leaning
        )
    {
        let top_back = pos[0][Face::BackLeft.i()];
        let g = fig.girth_at(fig.t_of(Chain::Back, top_back));
        let slack = (ls[0].c - g).max(0.0);
        let bend = match pose.posture {
            Posture::Bending => 30.0,
            Posture::Sitting => 15.0,
            _ => 8.0,
        };
        let size = slack / 4.0 + bend;
        for f in [Face::BackLeft, Face::BackRight] {
            p.gaps.push(Gap {
                face: f,
                at: pos[0][f.i()],
                size,
                facing: Facing::BackUp,
                down: true,
            });
        }
    }

    // Hems open below: skirts, dresses, and the legs of shorts.
    let hem_i = ls.len() - 1;
    if s.legs.is_none() {
        let hem_front = pos[hem_i][Face::FrontLeft.i()];
        let t_hem = fig.t_of(Chain::Front, hem_front);
        if t_hem >= Lv::Crotch.t() - 0.3 {
            let flare = ((ls[hem_i].c - fig.girth_at(t_hem)) / std::f32::consts::PI).max(0.0);
            let (facing, size) = if pose.posture == Posture::Sitting {
                (Facing::Forward, flare * 0.5 + 40.0)
            } else {
                (Facing::Down, flare)
            };
            for f in [Face::FrontLeft, Face::FrontRight] {
                p.gaps.push(Gap {
                    face: f,
                    at: pos[hem_i][f.i()],
                    size,
                    facing,
                    down: false,
                });
            }
        }
    } else if let Some(legs) = &s.legs {
        let leg_hem = legs.hem * s.sized.girth;
        for side in Side::BOTH {
            let f = Face::of(Chain::Front, side);
            let Some((_, bottom)) = p.cover[f.i()] else {
                continue;
            };
            let t = fig.t_of(Chain::Front, bottom);
            let open = ((leg_hem - fig.leg_at(t)) / std::f32::consts::PI).max(0.0);
            if open > 8.0 && t < Lv::Knee.t() {
                let (facing, size) = if pose.posture == Posture::Sitting {
                    (Facing::Forward, open * 0.6)
                } else {
                    (Facing::Down, open)
                };
                p.gaps.push(Gap {
                    face: f,
                    at: bottom,
                    size,
                    facing,
                    down: false,
                });
            }
        }
    }
}

fn legtube(fig: &Figure, s: &Spec, p: &mut Placed) {
    let lt = s.legtube.as_ref().expect("legtube");
    let c = lt.top_circ * s.sized.girth * (1.0 + s.set);
    let cmax = c * lt
        .band
        .unwrap_or(s.fabric.stretch)
        .max(s.fabric.stretch)
        .max_ratio();
    let mut t = fig.t_of(
        Chain::Side,
        fig.lv(Chain::Side, lt.top) + lt.top_off * s.sized.length,
    );
    let g = fig.leg_at(t);
    let st = strain(g, c, cmax);
    p.strain = st;
    let grip = lt.grip || (lt.band.is_some() && st > 0.05);
    if st < 0.0 && !grip {
        let held = g >= c * HOLD_SLACK && s.fabric.friction >= HOLD_FRICTION;
        if !held {
            t = fig
                .first_wider(t, Lv::Floor.t(), c, true)
                .unwrap_or(Lv::Ankle.t());
            p.flag(Flag::Slipped);
        }
    } else if st > DIG_STRAIN {
        p.flag(Flag::DigsIn(Lv::ALL[(t.round() as usize).min(N - 1)]));
        p.discomfort += 0.15;
    }
    let t = t + s.drift_mm / 100.0;
    for f in Face::ALL {
        let ch = f.chain();
        p.cover[f.i()] = Some((fig.at(ch, t.min(Lv::Floor.t())), fig.lv(ch, Lv::Floor)));
    }
    p.spots.push("feet".into());
}

fn tied(fig: &Figure, s: &Spec, p: &mut Placed) {
    let Some(t) = &s.tube else { return };
    let ls = loops(s, t);
    let length = ls.last().map(|l| l.dist[Chain::Back.i()]).unwrap_or(0.0);
    match s.worn.mode {
        Mode::Draped => {
            p.flag(Flag::Draped);
            for f in [Face::BackLeft, Face::BackRight] {
                p.cover[f.i()] = Some((0.0, length));
            }
            p.shoulders = [true, true];
            p.clo = s.g.clo * 0.4;
        }
        _ => {
            p.flag(Flag::Tied);
            let faces = if s.worn.mode == Mode::WaistFront {
                [Face::FrontLeft, Face::FrontRight]
            } else {
                [Face::BackLeft, Face::BackRight]
            };
            for f in faces {
                let at = fig.lv(f.chain(), Lv::Waist);
                p.cover[f.i()] = Some((at, at + length));
            }
            for f in [Face::Left, Face::Right] {
                let at = fig.lv(Chain::Side, Lv::Waist);
                p.cover[f.i()] = Some((at, at + 0.5 * length));
            }
            p.clo = s.g.clo * 0.25;
        }
    }
}

/// The knot needed to tie a garment's sleeves round the waist: both sleeves together must reach round
/// the body there plus this much, mm.
pub const KNOT_MM: f32 = 200.0;

/// Whether a garment's sleeves reach round the waist (or over the shoulders) to tie.
pub fn can_tie(fig: &Figure, s: &Spec) -> bool {
    let Some(sl) = &s.sleeves else { return false };
    let reach = 2.0 * sl.len * s.sized.length * s.fabric.length_stretch().max_ratio();
    let girth = fig.girth[Lv::Waist.i()].max(fig.girth[Lv::HighHip.i()] * 0.95);
    reach >= girth / 2.0 + KNOT_MM
}

fn pins(s: &Spec, p: &mut Placed) {
    if s.pins.is_empty() {
        return;
    }
    p.flag(Flag::Pinned);
    p.drift = None;
    for &(f, at) in &s.pins {
        let cover = p.cover[f.i()].get_or_insert((at - 5.0, at + 5.0));
        cover.0 = cover.0.min(at - 5.0);
        cover.1 = cover.1.max(at + 5.0);
    }
    p.flags
        .retain(|f| !matches!(f, Flag::Slipped | Flag::Fallen | Flag::RidesUp));
}

fn finish(s: &Spec, p: &mut Placed) {
    let mut drop = 0u8;
    if p.strain > 0.5 && s.fabric.stretch >= Stretch::Moderate {
        drop += 1;
    }
    if s.wet > 0.6 && s.fabric.wets_sheer {
        drop += if s.light { 2 } else { 1 };
    }
    p.opacity = s.fabric.opacity.lower(drop);
    if p.opacity == Opacity::Sheer {
        p.flag(Flag::Sheer);
    }
    let full = match s.worn.mode {
        Mode::Normal => {
            let mut k = 1.0;
            if p.has(Flag::Fallen) {
                k *= 0.3;
            }
            if s.worn.under_breasts {
                k *= 0.8;
            }
            if s.worn.fastened != Fasten::Closed && s.closure.as_ref().is_some_and(|c| c.full) {
                k *= 0.6;
            }
            k
        }
        _ => 1.0,
    };
    p.clo = p.clo * full * (1.0 - 0.6 * s.wet.clamp(0.0, 1.0));
    if let Some(h) = &s.hood
        && s.worn.hood_up
    {
        p.clo += h.clo;
    }
    if s.g.layer <= 2 {
        p.discomfort += s.fabric.itch * 0.3;
    }
    p.discomfort += 0.3 * s.wet;
    p.discomfort = p.discomfort.min(1.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figure::tests::{pregnant, woman};
    use crate::posture::Motion;
    use worldsim_body::measure::Measurements;

    fn fabric(stretch: Stretch, friction: f32) -> Fabric {
        Fabric {
            stretch,
            stretch_length: None,
            recovery: Grade::Fair,
            friction,
            gsm: 160.0,
            opacity: Opacity::Opaque,
            wets_sheer: true,
            dry_hours: 3.0,
            strength: Grade::Fair,
            wear_per_wash: 0.005,
            shrink_hot: 0.03,
            itch: 0.0,
        }
    }

    fn reference() -> Rc<Figure> {
        Rc::new(Figure::from_measurements(&woman(), 30.0))
    }

    pub(crate) fn spec(g: Garment, tube: Tube, f: Fabric) -> Spec {
        Spec {
            e: Ent(1),
            fresh: true,
            g,
            tube: Some(tube),
            legs: None,
            legtube: None,
            shoulders: Some(Shoulders {
                straps: Straps::Wide,
                armhole_drop: 20.0,
            }),
            sleeves: Some(Sleeves {
                len: 180.0,
                bicep: 320.0,
                cuff: 320.0,
                cuff_band: None,
            }),
            cups: None,
            closure: None,
            cuts: vec![],
            covers: None,
            hood: None,
            fabric: f,
            sized: Sized::default(),
            set: 0.0,
            wet: 0.0,
            damage: vec![],
            worn: Worn::default(),
            drift_mm: 0.0,
            light: false,
            mass_g: 150.0,
            reference: reference(),
            pins: vec![],
        }
    }

    fn top(g_hang: Hang) -> Garment {
        Garment {
            hang: g_hang,
            layer: 2,
            role: Role::Top,
            fits: Ent(0),
            clo: 0.1,
            dress_s: 20.0,
            put_on: PutOn::OverHead,
            erotic: false,
            maternity: false,
        }
    }

    fn tee(hem: Lv, hem_circ: f32, stretch: Stretch) -> Spec {
        spec(
            top(Hang::Shoulders),
            Tube {
                top: Lv::Neck,
                drop: 20.0,
                back_drop: 10.0,
                top_circ: 560.0,
                rings: vec![Ring {
                    at: Lv::Bust,
                    off: 0.0,
                    circ: 960.0,
                    band: None,
                }],
                hem,
                hem_off: 0.0,
                hem_circ,
                ..Default::default()
            },
            fabric(stretch, 0.45),
        )
    }

    fn still() -> Pose {
        Pose {
            posture: Posture::Standing,
            motion: Motion::Still,
        }
    }

    fn fig(m: Measurements) -> Figure {
        Figure::from_measurements(&m, 30.0)
    }

    #[test]
    fn a_tee_covers_from_neckline_to_hip() {
        let f = fig(woman());
        let p = &solve(&f, still(), &[tee(Lv::HighHip, 980.0, Stretch::Moderate)])[0];
        let (a, b) = p.cover[Face::FrontLeft.i()].unwrap();
        assert!((a - 20.0).abs() < 1.0, "{a}");
        assert!((b - f.lv(Chain::Front, Lv::HighHip)).abs() < 15.0, "{b}");
        assert!(p.flags.is_empty(), "{:?}", p.flags);
    }

    #[test]
    fn a_crop_top_too_narrow_stops_partway_up_the_breast() {
        let f = fig(woman());
        let mut s = tee(Lv::Waist, 840.0, Stretch::Slight);
        s.tube.as_mut().unwrap().rings.clear();
        s.worn.pull = 200.0;
        let p = &solve(&f, still(), &[s])[0];
        let b = p.cover[Face::FrontLeft.i()].unwrap().1;
        assert!(
            b > f.lv(Chain::Front, Lv::BreastTop) && b < f.lv(Chain::Front, Lv::Bust),
            "{b}"
        );
        assert!(p.flags.iter().any(|x| matches!(x, Flag::Stuck(_))));
    }

    #[test]
    fn a_hem_pulled_over_a_steep_belly_rides_up_but_holds_on_a_grippy_fabric() {
        let f = fig(pregnant());
        let mut s = tee(Lv::HighHip, 900.0, Stretch::High);
        s.tube.as_mut().unwrap().rings.clear();
        s.worn.pull = 150.0;
        let p = &solve(&f, still(), std::slice::from_ref(&s))[0];
        assert!(p.has(Flag::RidesUp), "{:?}", p.flags);
        let front = p.cover[Face::FrontLeft.i()].unwrap().1;
        assert!(front <= f.lv(Chain::Front, Lv::Belly) + 1.0, "{front}");
        s.fabric.friction = 0.9;
        let p = &solve(&f, still(), &[s])[0];
        assert!(!p.has(Flag::RidesUp), "{:?}", p.flags);
    }

    #[test]
    fn a_strapless_top_too_big_slips_until_the_bust_holds_it() {
        let f = fig(woman());
        let mut s = spec(
            top(Hang::Chest),
            Tube {
                top: Lv::BreastTop,
                top_circ: 900.0,
                hem: Lv::Underbust,
                hem_off: 40.0,
                hem_circ: 900.0,
                ..Default::default()
            },
            fabric(Stretch::Slight, 0.3),
        );
        s.shoulders = Some(Shoulders {
            straps: Straps::None,
            armhole_drop: 0.0,
        });
        s.sleeves = None;
        let p = &solve(&f, still(), std::slice::from_ref(&s))[0];
        assert!(p.has(Flag::Slipped), "{:?}", p.flags);
        let a = p.cover[Face::FrontLeft.i()].unwrap().0;
        assert!(
            a > f.lv(Chain::Front, Lv::BreastTop) && a < f.lv(Chain::Front, Lv::Bust),
            "{a}"
        );
        // Barely too big and grippy: friction holds.
        s.tube.as_mut().unwrap().top_circ = 850.0;
        s.fabric.friction = 0.6;
        let p = &solve(&f, still(), &[s])[0];
        assert!(p.has(Flag::FrictionHeld), "{:?}", p.flags);
    }

    #[test]
    fn small_cups_spill_out_the_top_and_large_ones_stand_empty() {
        let f = fig(woman());
        let mut s = spec(
            Garment {
                role: Role::Bra,
                layer: 1,
                ..top(Hang::Shoulders)
            },
            Tube {
                top: Lv::Underbust,
                top_circ: 760.0,
                top_band: Some(Stretch::Moderate),
                hem: Lv::Underbust,
                hem_off: 30.0,
                hem_circ: 760.0,
                ..Default::default()
            },
            fabric(Stretch::Slight, 0.5),
        );
        s.shoulders = Some(Shoulders {
            straps: Straps::Thin,
            armhole_drop: 40.0,
        });
        s.sleeves = None;
        s.cups = Some(Cups {
            ml: f.breast_ml * 0.6,
            rigid: true,
            wire: true,
            top: 40.0,
            open: false,
        });
        let p = &solve(&f, still(), std::slice::from_ref(&s))[0];
        assert!(
            p.has(Flag::Spill) && p.has(Flag::WirePress),
            "{:?}",
            p.flags
        );
        assert_eq!(p.spill_edge[0], Some(Edge::Top));
        s.cups = Some(Cups {
            ml: f.breast_ml * 2.0,
            rigid: true,
            wire: true,
            top: 40.0,
            open: false,
        });
        let p = &solve(&f, still(), &[s])[0];
        assert!(p.has(Flag::EmptyCups));
        assert!(
            p.gaps
                .iter()
                .any(|g| g.facing == Facing::Up && g.size > 15.0)
        );
    }

    #[test]
    fn jeans_that_will_not_close_over_a_belly_sit_under_it() {
        let f = fig(pregnant());
        let mut s = spec(
            Garment {
                hang: Hang::Waist,
                role: Role::Bottom,
                ..top(Hang::Waist)
            },
            Tube {
                top: Lv::Waist,
                top_circ: 760.0,
                rings: vec![Ring {
                    at: Lv::Hip,
                    off: 0.0,
                    circ: 1020.0,
                    band: None,
                }],
                hem: Lv::Crotch,
                hem_circ: 1000.0,
                ..Default::default()
            },
            fabric(Stretch::Slight, 0.5),
        );
        s.legs = Some(Legs {
            inseam: 760.0,
            thigh: 600.0,
            hem: 380.0,
            hem_band: None,
            cut: 0.0,
        });
        s.shoulders = None;
        s.sleeves = None;
        s.closure = Some(Closure {
            kind: Fastener::Buttons,
            chain: Chain::Front,
            from: Lv::Waist,
            to: Lv::HighHip,
            full: false,
        });
        let p = &solve(&f, still(), &[s])[0];
        assert!(
            p.has(Flag::UnderBelly) || p.has(Flag::CantClose),
            "{:?}",
            p.flags
        );
    }

    #[test]
    fn bending_pulls_a_low_waistband_down_at_the_back() {
        let f = fig(woman());
        let mut s = spec(
            Garment {
                hang: Hang::Waist,
                role: Role::Bottom,
                ..top(Hang::Waist)
            },
            Tube {
                top: Lv::HighHip,
                top_circ: 880.0,
                rings: vec![Ring {
                    at: Lv::Hip,
                    off: 0.0,
                    circ: 1010.0,
                    band: None,
                }],
                hem: Lv::Crotch,
                hem_circ: 1000.0,
                ..Default::default()
            },
            fabric(Stretch::Slight, 0.5),
        );
        s.legs = Some(Legs {
            inseam: 760.0,
            thigh: 600.0,
            hem: 380.0,
            hem_band: None,
            cut: 0.0,
        });
        s.shoulders = None;
        s.sleeves = None;
        let stand = &solve(&f, still(), std::slice::from_ref(&s))[0];
        let bend = &solve(
            &f,
            Pose {
                posture: Posture::Bending,
                motion: Motion::Active,
            },
            &[s],
        )[0];
        let back = |p: &Placed| p.cover[Face::BackLeft.i()].unwrap().0;
        let bent = posed(&f, Posture::Bending);
        let rel = |p: &Placed, fig: &Figure| fig.t_of(Chain::Back, back(p));
        assert!(
            rel(bend, &bent) > rel(stand, &f) + 0.05,
            "{} {}",
            rel(bend, &bent),
            rel(stand, &f)
        );
        assert!(bend.gaps.iter().any(|g| g.facing == Facing::BackUp));
    }
}
