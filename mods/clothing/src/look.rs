//! Appearance: what of a body shows, through what, and what a particular viewer sees.
//!
//! A body is described for showing by **spots**: named stretches of a face between landmarks (an
//! areola, the cleft of the buttocks, the midriff), each tied to a body part and feature from the body
//! plan. A spot shows where no garment covers it, or where everything covering it is sheer; close up,
//! thin fabric shows outlines (nipples, the edges of underwear).
//!
//! What a viewer sees depends on where they are, not on rays: a direction relative to the subject (in
//! front, to one side, diagonally in front, behind, above, below) and a distance. A direction sees some
//! faces fully and others at a glance, and sees into the gaps that face it: down a neckline hanging away
//! from someone leaning forward, into an empty cup from above, across a loose armhole from diagonally in
//! front, up a skirt from below. How far into a gap the viewer sees grows with the gap and shrinks with
//! distance; what they see there is the next layer in, or skin.
//!
//! Seeing is neutral. [`Seen`] reports what someone saw, and the mind and social areas decide what it
//! means to them; any sexual appraisal of it is theirs to make, and theirs to restrict to adults.

use crate::figure::{Chain, Face, Figure, Lv, Side};
use crate::fit::{Facing, Gap, Placed};
use crate::kind::Opacity;
use serde::{Deserialize, Serialize};
use worldsim_engine::Ent;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lateral {
    /// Across the whole face.
    Full,
    /// A strip down the midline this wide, mm.
    Central(f32),
    /// At the nipple's distance from the midline.
    Nipple,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Span {
    Levels(Lv, f32, Lv, f32),
    UpperPole,
    Areola,
    LowerPole,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Where {
    Faces(&'static [Face], Span, Lateral),
    Shoulder(Side),
    /// Along an arm from the shoulder point, between two fractions of the arm to the wrist.
    Arm(Side, f32, f32),
    /// Covered by garments naming it.
    Named(&'static str),
}

struct SpotDef {
    id: &'static str,
    part: &'static str,
    feature: &'static str,
    at: Where,
}

const FRONT: &[Face] = &[Face::FrontLeft, Face::FrontRight];
const BACK: &[Face] = &[Face::BackLeft, Face::BackRight];
const SIDES: &[Face] = &[Face::Left, Face::Right];
const FL: &[Face] = &[Face::FrontLeft];
const FR: &[Face] = &[Face::FrontRight];
const BL: &[Face] = &[Face::BackLeft];
const BR: &[Face] = &[Face::BackRight];
const L: &[Face] = &[Face::Left];
const R: &[Face] = &[Face::Right];
const LEG_L: &[Face] = &[Face::FrontLeft, Face::BackLeft, Face::Left];
const LEG_R: &[Face] = &[Face::FrontRight, Face::BackRight, Face::Right];

use Lateral::*;
use Lv::*;

const SPOTS: &[SpotDef] = &[
    SpotDef {
        id: "head",
        part: "head",
        feature: "scalp",
        at: Where::Named("head"),
    },
    SpotDef {
        id: "throat",
        part: "neck",
        feature: "throat",
        at: Where::Faces(FRONT, Span::Levels(Neck, 0.0, Collar, 0.0), Full),
    },
    SpotDef {
        id: "chest",
        part: "torso",
        feature: "chest",
        at: Where::Faces(FRONT, Span::Levels(Collar, 0.0, BreastTop, 0.0), Full),
    },
    SpotDef {
        id: "cleavage",
        part: "torso",
        feature: "chest",
        at: Where::Faces(
            FRONT,
            Span::Levels(BreastTop, 0.0, Bust, 0.0),
            Central(50.0),
        ),
    },
    SpotDef {
        id: "upper_pole_left",
        part: "left_breast",
        feature: "upper_pole",
        at: Where::Faces(FL, Span::UpperPole, Nipple),
    },
    SpotDef {
        id: "upper_pole_right",
        part: "right_breast",
        feature: "upper_pole",
        at: Where::Faces(FR, Span::UpperPole, Nipple),
    },
    SpotDef {
        id: "areola_left",
        part: "left_breast",
        feature: "areola",
        at: Where::Faces(FL, Span::Areola, Nipple),
    },
    SpotDef {
        id: "areola_right",
        part: "right_breast",
        feature: "areola",
        at: Where::Faces(FR, Span::Areola, Nipple),
    },
    SpotDef {
        id: "lower_pole_left",
        part: "left_breast",
        feature: "lower_pole",
        at: Where::Faces(FL, Span::LowerPole, Nipple),
    },
    SpotDef {
        id: "lower_pole_right",
        part: "right_breast",
        feature: "lower_pole",
        at: Where::Faces(FR, Span::LowerPole, Nipple),
    },
    SpotDef {
        id: "side_breast_left",
        part: "left_breast",
        feature: "lateral_edge",
        at: Where::Faces(L, Span::Levels(BreastTop, 0.0, Underbust, 0.0), Full),
    },
    SpotDef {
        id: "side_breast_right",
        part: "right_breast",
        feature: "lateral_edge",
        at: Where::Faces(R, Span::Levels(BreastTop, 0.0, Underbust, 0.0), Full),
    },
    SpotDef {
        id: "midriff",
        part: "torso",
        feature: "ribcage",
        at: Where::Faces(FRONT, Span::Levels(Underbust, 10.0, Waist, 0.0), Full),
    },
    SpotDef {
        id: "navel",
        part: "abdomen",
        feature: "navel",
        at: Where::Faces(FRONT, Span::Levels(Waist, 0.0, Belly, 20.0), Central(30.0)),
    },
    SpotDef {
        id: "lower_belly",
        part: "abdomen",
        feature: "lower_abdomen",
        at: Where::Faces(FRONT, Span::Levels(Belly, 20.0, HighHip, 30.0), Full),
    },
    SpotDef {
        id: "hips",
        part: "pelvis",
        feature: "hips",
        at: Where::Faces(SIDES, Span::Levels(Waist, 0.0, Hip, 0.0), Full),
    },
    SpotDef {
        id: "pubic",
        part: "pelvis",
        feature: "groin",
        at: Where::Faces(FRONT, Span::Levels(HighHip, 30.0, Hip, 0.0), Central(120.0)),
    },
    SpotDef {
        id: "genitals",
        part: "genitals",
        feature: "",
        at: Where::Faces(FRONT, Span::Levels(Hip, 0.0, Crotch, 0.0), Central(80.0)),
    },
    SpotDef {
        id: "upper_back",
        part: "torso",
        feature: "upper_back",
        at: Where::Faces(BACK, Span::Levels(Collar, 0.0, Underbust, 0.0), Full),
    },
    SpotDef {
        id: "lower_back",
        part: "torso",
        feature: "lower_back",
        at: Where::Faces(BACK, Span::Levels(Underbust, 0.0, HighHip, 0.0), Full),
    },
    SpotDef {
        id: "cleft",
        part: "pelvis",
        feature: "buttocks",
        at: Where::Faces(BACK, Span::Levels(HighHip, 0.0, Hip, 0.0), Central(40.0)),
    },
    SpotDef {
        id: "buttock_left",
        part: "pelvis",
        feature: "buttocks",
        at: Where::Faces(BL, Span::Levels(Hip, -40.0, Crotch, 20.0), Full),
    },
    SpotDef {
        id: "buttock_right",
        part: "pelvis",
        feature: "buttocks",
        at: Where::Faces(BR, Span::Levels(Hip, -40.0, Crotch, 20.0), Full),
    },
    SpotDef {
        id: "thigh_left",
        part: "left_thigh",
        feature: "upper_thigh",
        at: Where::Faces(LEG_L, Span::Levels(Thigh, 0.0, Knee, -30.0), Full),
    },
    SpotDef {
        id: "thigh_right",
        part: "right_thigh",
        feature: "upper_thigh",
        at: Where::Faces(LEG_R, Span::Levels(Thigh, 0.0, Knee, -30.0), Full),
    },
    SpotDef {
        id: "knee_left",
        part: "left_thigh",
        feature: "knee",
        at: Where::Faces(LEG_L, Span::Levels(Knee, -30.0, Knee, 30.0), Full),
    },
    SpotDef {
        id: "knee_right",
        part: "right_thigh",
        feature: "knee",
        at: Where::Faces(LEG_R, Span::Levels(Knee, -30.0, Knee, 30.0), Full),
    },
    SpotDef {
        id: "shin_left",
        part: "left_lower_leg",
        feature: "shin",
        at: Where::Faces(LEG_L, Span::Levels(Knee, 30.0, Ankle, 0.0), Full),
    },
    SpotDef {
        id: "shin_right",
        part: "right_lower_leg",
        feature: "shin",
        at: Where::Faces(LEG_R, Span::Levels(Knee, 30.0, Ankle, 0.0), Full),
    },
    SpotDef {
        id: "feet",
        part: "left_foot",
        feature: "toes",
        at: Where::Named("feet"),
    },
    SpotDef {
        id: "shoulder_left",
        part: "left_shoulder",
        feature: "top",
        at: Where::Shoulder(Side::Left),
    },
    SpotDef {
        id: "shoulder_right",
        part: "right_shoulder",
        feature: "top",
        at: Where::Shoulder(Side::Right),
    },
    SpotDef {
        id: "armpit_left",
        part: "left_upper_arm",
        feature: "armpit",
        at: Where::Faces(L, Span::Levels(Armpit, -20.0, Armpit, 25.0), Full),
    },
    SpotDef {
        id: "armpit_right",
        part: "right_upper_arm",
        feature: "armpit",
        at: Where::Faces(R, Span::Levels(Armpit, -20.0, Armpit, 25.0), Full),
    },
    SpotDef {
        id: "upper_arm_left",
        part: "left_upper_arm",
        feature: "bicep",
        at: Where::Arm(Side::Left, 0.0, 0.55),
    },
    SpotDef {
        id: "upper_arm_right",
        part: "right_upper_arm",
        feature: "bicep",
        at: Where::Arm(Side::Right, 0.0, 0.55),
    },
    SpotDef {
        id: "forearm_left",
        part: "left_forearm",
        feature: "wrist",
        at: Where::Arm(Side::Left, 0.55, 1.0),
    },
    SpotDef {
        id: "forearm_right",
        part: "right_forearm",
        feature: "wrist",
        at: Where::Arm(Side::Right, 0.55, 1.0),
    },
    SpotDef {
        id: "hands",
        part: "left_hand",
        feature: "palm",
        at: Where::Named("hands"),
    },
];

/// Number of spots; bit `i` of a spot mask is spot `i`.
pub fn spot_count() -> usize {
    SPOTS.len()
}

pub fn spot_id(i: usize) -> &'static str {
    SPOTS[i].id
}

pub fn spot_index(id: &str) -> Option<usize> {
    SPOTS.iter().position(|s| s.id == id)
}

/// The body part key and feature a spot is on (`left_breast`, `areola`); the genitals spot names no feature.
pub fn spot_place(i: usize) -> (&'static str, &'static str) {
    (SPOTS[i].part, SPOTS[i].feature)
}

/// How something is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// Bare skin in plain view.
    Bare,
    /// Through sheer fabric.
    Sheer,
    /// An outline under thin or tight fabric.
    Outline,
    /// Through a gap between a garment and the body.
    Gap,
}

/// A spot as it shows, from any ordinary direction.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Shown {
    pub spot: String,
    /// Body part key and feature (`left_breast`, `areola`).
    pub part: String,
    pub feature: String,
    /// Fraction in plain view.
    pub bare: f32,
    /// Fraction seen through sheer fabric.
    pub sheer: f32,
    /// Fraction outlined under thin fabric.
    pub outline: f32,
    /// Modesty class for this body (0 face, hands .. 5 genitals).
    pub class: u8,
    /// Came to show without the wearer meaning it to (slipping, riding up, spilling, bursting).
    #[serde(default)]
    pub unintended: bool,
}

/// What a person's clothes and body show. On people; recomputed whenever their fit changes.
#[derive(
    Serialize, Deserialize, Clone, Debug, PartialEq, Default, flecs_ecs::prelude::Component,
)]
pub struct Appearance {
    pub shown: Vec<Shown>,
    /// Garments seen from outside, outermost first.
    pub outer: Vec<Ent>,
    /// Underwear on view from outside: straps, a bra above a neckline, a waistband, through sheer fabric.
    pub underwear: Vec<Ent>,
    /// Highest modesty class in plain view.
    pub class: u8,
    /// Nothing on the trunk.
    pub bare_trunk: bool,
    /// 0 (clean) to 1 (filthy): of the outermost clothes.
    pub dirt: f32,
    pub wet: f32,
    pub damaged: bool,
}

/// Where a viewer is relative to the subject, in the subject's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Front,
    FrontLeft,
    FrontRight,
    Left,
    Right,
    Back,
    BackLeft,
    BackRight,
    /// Looking down on them: they sit, lie or bend and the viewer stands.
    Above,
    /// Looking up at them: the viewer sits or lies and they stand close.
    Below,
}

impl View {
    pub const AROUND: [View; 8] = [
        View::Front,
        View::FrontLeft,
        View::FrontRight,
        View::Left,
        View::Right,
        View::Back,
        View::BackLeft,
        View::BackRight,
    ];
    /// How much of each face this direction sees.
    fn sees(self, f: Face) -> f32 {
        use Face::*;
        match (self, f) {
            (View::Front, FrontLeft | FrontRight) => 1.0,
            (View::Front, Left | Right) => 0.3,
            (View::FrontLeft, FrontLeft | Left) => 1.0,
            (View::FrontLeft, FrontRight) => 0.5,
            (View::FrontRight, FrontRight | Right) => 1.0,
            (View::FrontRight, FrontLeft) => 0.5,
            (View::Left, Left) => 1.0,
            (View::Left, FrontLeft | BackLeft) => 0.4,
            (View::Right, Right) => 1.0,
            (View::Right, FrontRight | BackRight) => 0.4,
            (View::Back, BackLeft | BackRight) => 1.0,
            (View::Back, Left | Right) => 0.3,
            (View::BackLeft, BackLeft | Left) => 1.0,
            (View::BackLeft, BackRight) => 0.5,
            (View::BackRight, BackRight | Right) => 1.0,
            (View::BackRight, BackLeft) => 0.5,
            (View::Above, FrontLeft | FrontRight) => 0.6,
            (View::Above, Left | Right | BackLeft | BackRight) => 0.3,
            (View::Below, FrontLeft | FrontRight) => 0.7,
            (View::Below, Left | Right) => 0.4,
            _ => 0.0,
        }
    }
    /// How directly this direction looks into a gap facing `facing` on `face`.
    fn into(self, facing: Facing, face: Face) -> f32 {
        let toward = self.sees(face);
        match facing {
            Facing::Up => match self {
                View::Above => 1.0,
                _ => 0.0,
            },
            Facing::Forward => match self {
                View::Above => 1.0,
                View::Front => 1.0,
                View::FrontLeft | View::FrontRight => 0.6 * toward.max(0.5),
                _ => 0.0,
            },
            Facing::Down => match self {
                View::Below => 1.0,
                _ => 0.0,
            },
            Facing::Side => match self {
                View::Left | View::Right => toward,
                View::FrontLeft | View::FrontRight | View::BackLeft | View::BackRight => {
                    0.8 * toward
                }
                View::Above => 0.3,
                _ => 0.0,
            },
            Facing::BackUp => match self {
                View::Above => 0.8,
                View::Back | View::BackLeft | View::BackRight => 0.5,
                _ => 0.0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Distance {
    /// Within reach.
    Close,
    /// Conversation distance.
    Near,
    /// Across a room.
    Room,
    /// Across a street or a park.
    Far,
}

impl Distance {
    fn into_gap(self) -> f32 {
        match self {
            Distance::Close => 1.0,
            Distance::Near => 0.8,
            Distance::Room => 0.4,
            Distance::Far => 0.0,
        }
    }
}

/// Something a viewer saw.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SeenSpot {
    pub spot: String,
    pub part: String,
    pub feature: String,
    pub amount: f32,
    pub via: Via,
    pub class: u8,
}

/// Classes of each spot for a body, from its plan's `clothing:Modesty`.
pub type Classes = Vec<u8>;

/// Where a spot is on a face of this body, mm along the face's chain.
fn resolve(fig: &Figure, d: &SpotDef, face: Face) -> Option<(f32, f32)> {
    let c = face.chain();
    match d.at {
        Where::Faces(_, span, _) => Some(match span {
            Span::Levels(a, ao, b, bo) => (fig.lv(c, a) + ao, fig.lv(c, b) + bo),
            Span::Areola => fig.areola_span(),
            Span::UpperPole => (fig.lv(c, BreastTop), fig.areola_span().0),
            Span::LowerPole => (fig.areola_span().1, fig.lv(c, Underbust)),
        }),
        _ => None,
    }
}

const SAMPLES: usize = 6;

/// One sample point of a spot on a face.
#[derive(Clone, Copy, Debug)]
struct Sample {
    /// The outermost covering garment, as an index into the fit.
    outer: Option<usize>,
    /// The most opaque covering layer's opacity, which decides how much shows through.
    opacity: Option<Opacity>,
}

fn lateral_hit(lat: Lateral, center: Option<f32>, fig: &Figure) -> bool {
    match center {
        None => true,
        Some(w) => match lat {
            Full => true,
            Central(_) => true,
            Nipple => w / 2.0 >= fig.nipple_offset - fig.areola_mm / 2.0,
        },
    }
}

/// Whether garment `p` covers point `x` of a spot on face `f`.
fn covers(p: &Placed, f: Face, x: f32, lat: Lateral, fig: &Figure) -> bool {
    let Some((a, b)) = p.cover[f.i()] else {
        return false;
    };
    if x < a || x > b {
        return false;
    }
    !p.holes
        .iter()
        .any(|h| h.face == f && x >= h.from && x <= h.to && lateral_hit(lat, h.center, fig))
}

fn samples(
    fit: &[Placed],
    fig: &Figure,
    f: Face,
    span: (f32, f32),
    lat: Lateral,
    below_layer: u8,
) -> [Sample; SAMPLES] {
    let mut out = [Sample {
        outer: None,
        opacity: None,
    }; SAMPLES];
    for (k, o) in out.iter_mut().enumerate() {
        let x = span.0 + (span.1 - span.0) * (k as f32 + 0.5) / SAMPLES as f32;
        for (i, p) in fit.iter().enumerate() {
            if p.layer >= below_layer || !covers(p, f, x, lat, fig) {
                continue;
            }
            if o.outer.is_none_or(|j| fit[j].layer <= p.layer) {
                o.outer = Some(i);
            }
            o.opacity = Some(o.opacity.map_or(p.opacity, |q| q.max(p.opacity)));
        }
    }
    out
}

fn arm_covered(fit: &[Placed], side: Side, from: f32, to: f32, fig: &Figure) -> f32 {
    let reach = fit.iter().map(|p| p.sleeves[side.i()]).fold(0.0, f32::max);
    let (a, b) = (from * fig.arm.wrist, to * fig.arm.wrist);
    ((reach - a) / (b - a).max(1.0)).clamp(0.0, 1.0)
}

/// Genital feature names come from the body's own plan.
pub fn genital_feature(features: &[String]) -> String {
    for f in ["labia", "shaft"] {
        if features.iter().any(|x| x == f) {
            return f.to_string();
        }
    }
    features.first().cloned().unwrap_or_default()
}

/// Garments that are underwear, whose showing is something people notice.
pub fn is_underwear(role: crate::kind::Role) -> bool {
    use crate::kind::Role::*;
    matches!(role, Bra | Underpants | Undershirt | Nappy)
}

/// What shows of a body in these clothes. `classes` per spot index; `genital` is the genital feature.
pub fn appearance(
    fig: &Figure,
    fit: &[Placed],
    classes: &Classes,
    genital: &str,
) -> (Appearance, Vec<usize>) {
    let mut app = Appearance::default();
    let mut idx = Vec::new();
    for (si, d) in SPOTS.iter().enumerate() {
        let class = classes.get(si).copied().unwrap_or(0);
        let (mut bare, mut sheer, mut outline, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        match d.at {
            Where::Faces(faces, _, lat) => {
                for &f in faces {
                    let Some(span) = resolve(fig, d, f) else {
                        continue;
                    };
                    for s in samples(fit, fig, f, span, lat, u8::MAX) {
                        n += 1.0;
                        match s.opacity {
                            None => bare += 1.0,
                            Some(Opacity::Sheer) => sheer += 1.0,
                            Some(Opacity::Thin) => outline += 1.0,
                            _ => {}
                        }
                    }
                }
            }
            Where::Shoulder(side) => {
                n = 1.0;
                if !fit.iter().any(|p| p.shoulders[side.i()]) {
                    bare = 1.0;
                }
            }
            Where::Arm(side, a, b) => {
                n = 1.0;
                bare = 1.0 - arm_covered(fit, side, a, b, fig);
            }
            Where::Named(name) => {
                n = 1.0;
                if !fit.iter().any(|p| p.spots.iter().any(|s| s == name)) {
                    bare = 1.0;
                }
            }
        }
        if n == 0.0 {
            continue;
        }
        let (bare, sheer, outline) = (bare / n, sheer / n, outline / n);
        if bare + sheer + outline > 0.01 {
            app.shown.push(Shown {
                spot: d.id.to_string(),
                part: d.part.to_string(),
                feature: if d.id == "genitals" {
                    genital.to_string()
                } else {
                    d.feature.to_string()
                },
                bare,
                sheer,
                outline,
                class,
                unintended: false,
            });
            idx.push(si);
            if bare > 0.15 {
                app.class = app.class.max(class);
            }
        }
    }
    let mut outer: Vec<(u8, Ent)> = Vec::new();
    for f in Face::ALL {
        for d in SPOTS {
            let Where::Faces(faces, _, lat) = d.at else {
                continue;
            };
            if !faces.contains(&f) {
                continue;
            }
            let Some(span) = resolve(fig, d, f) else {
                continue;
            };
            for s in samples(fit, fig, f, span, lat, u8::MAX) {
                if let Some(i) = s.outer {
                    let p = &fit[i];
                    if !outer.iter().any(|(_, e)| *e == p.garment) {
                        outer.push((p.layer, p.garment));
                    }
                }
            }
        }
    }
    outer.sort_by_key(|o| std::cmp::Reverse(o.0));
    let under = |e: Ent| fit.iter().any(|p| p.garment == e && is_underwear(p.role));
    for (_, e) in &outer {
        app.outer.push(*e);
        if under(*e) {
            app.underwear.push(*e);
        }
    }
    // Straps of underwear outside a strapless or sleeveless garment.
    for p in fit {
        if p.shoulders.iter().all(|s| !s) && p.role == crate::kind::Role::Bra {
            let covered_shoulder = fit
                .iter()
                .any(|q| q.layer > 1 && q.shoulders.iter().any(|s| *s));
            if !covered_shoulder && !app.underwear.contains(&p.garment) {
                app.underwear.push(p.garment);
            }
        }
    }
    // Underwear showing through sheer outer layers.
    for p in fit {
        if p.layer <= 1 {
            continue;
        }
        if p.opacity == Opacity::Sheer {
            for q in fit {
                if is_underwear(q.role)
                    && !app.underwear.contains(&q.garment)
                    && q.cover.iter().any(|c| c.is_some())
                {
                    app.underwear.push(q.garment);
                }
            }
        }
    }
    let trunk_spots = ["chest", "midriff", "lower_back", "upper_back"];
    app.bare_trunk = trunk_spots
        .iter()
        .all(|id| app.shown.iter().any(|s| s.spot == *id && s.bare > 0.9));
    (app, idx)
}

/// What a viewer in direction `view` at `distance` sees of a body.
pub fn sees(
    fig: &Figure,
    fit: &[Placed],
    app: &Appearance,
    view: View,
    distance: Distance,
) -> (Vec<SeenSpot>, Vec<Ent>) {
    let mut out: Vec<SeenSpot> = Vec::new();
    let mut garments = Vec::new();
    let detail = |spot: &str| match distance {
        Distance::Far => {
            !matches!(spot, s if s.starts_with("areola") || s == "navel" || s == "cleft")
        }
        _ => true,
    };
    for s in &app.shown {
        let Some(si) = spot_index(&s.spot) else {
            continue;
        };
        let w = match SPOTS[si].at {
            Where::Faces(faces, ..) => faces.iter().map(|f| view.sees(*f)).fold(0.0, f32::max),
            Where::Shoulder(side) => match (view, side) {
                (View::Back | View::Front | View::Above, _) => 1.0,
                (View::Left | View::FrontLeft | View::BackLeft, Side::Left) => 1.0,
                (View::Right | View::FrontRight | View::BackRight, Side::Right) => 1.0,
                _ => 0.3,
            },
            _ => 1.0,
        };
        if w <= 0.0 || !detail(&s.spot) {
            continue;
        }
        let mut push = |amount: f32, via: Via| {
            if amount > 0.02 {
                out.push(SeenSpot {
                    spot: s.spot.clone(),
                    part: s.part.clone(),
                    feature: s.feature.clone(),
                    amount,
                    via,
                    class: s.class,
                });
            }
        };
        push(s.bare * w, Via::Bare);
        if distance <= Distance::Room {
            push(s.sheer * w, Via::Sheer);
        }
        if distance <= Distance::Near {
            push(s.outline * w, Via::Outline);
        }
    }
    for p in fit {
        for g in &p.gaps {
            let k = view.into(g.facing, g.face) * distance.into_gap();
            if k <= 0.0 {
                continue;
            }
            // A gap under an outer layer is out of sight.
            let probe = if g.down { g.at + 5.0 } else { g.at - 5.0 };
            if fit
                .iter()
                .any(|q| q.layer > p.layer && covers(q, g.face, probe, Full, fig))
            {
                continue;
            }
            // How far in a look reaches grows with the gap; at a shallow angle (down a neckline from in
            // front of someone leaning over) it reaches furthest.
            let reach = match g.facing {
                Facing::Forward => 3.0,
                Facing::Up | Facing::Down => 2.5,
                Facing::Side | Facing::BackUp => 2.0,
            };
            let depth = g.size * k * reach;
            if depth < 10.0 {
                continue;
            }
            looked_into(fig, fit, p, g, depth, view, &mut out, &mut garments);
        }
    }
    for e in &app.underwear {
        if !garments.contains(e) {
            garments.push(*e);
        }
    }
    (out, garments)
}

/// What shows inside a gap of garment `p`, `depth` mm in.
#[allow(clippy::too_many_arguments)]
fn looked_into(
    fig: &Figure,
    fit: &[Placed],
    p: &Placed,
    g: &Gap,
    depth: f32,
    view: View,
    out: &mut Vec<SeenSpot>,
    garments: &mut Vec<Ent>,
) {
    let range = if g.down {
        (g.at, g.at + depth)
    } else {
        (g.at - depth, g.at)
    };
    let diagonal = matches!(view, View::FrontLeft | View::FrontRight) && g.facing == Facing::Side;
    for d in SPOTS {
        let Where::Faces(faces, _, lat) = d.at else {
            continue;
        };
        let mut faces_here: Vec<Face> = faces.iter().copied().filter(|f| *f == g.face).collect();
        // Through an armhole from diagonally in front, the view crosses to the front of that breast.
        if diagonal
            && faces.contains(&Face::of(Chain::Front, g.face.side()))
            && d.id.contains(match g.face.side() {
                Side::Left => "_left",
                Side::Right => "_right",
            })
        {
            faces_here.push(Face::of(Chain::Front, g.face.side()));
        }
        for f in faces_here {
            let Some(span) = resolve(fig, d, f) else {
                continue;
            };
            let (a, b) = if f == g.face {
                (span.0.max(range.0), span.1.min(range.1))
            } else {
                // Across to the front of the breast, if the armhole opens beside it: from the top of the
                // breast as far as the view reaches past the side.
                let reach = (depth - 40.0).max(0.0) * 2.0;
                if g.at < fig.lv(Chain::Side, BreastTop) || reach <= 0.0 {
                    continue;
                }
                let start = fig.lv(Chain::Front, BreastTop);
                (span.0.max(start), span.1.min(start + reach))
            };
            if b <= a {
                continue;
            }
            let frac = (b - a) / (span.1 - span.0).max(1.0);
            let inner = samples(fit, fig, f, (a, b), lat, p.layer);
            let n = inner.len() as f32;
            let skin = inner.iter().filter(|s| s.outer.is_none()).count() as f32 / n;
            for s in inner.iter() {
                if let Some(i) = s.outer
                    && !garments.contains(&fit[i].garment)
                {
                    garments.push(fit[i].garment);
                }
            }
            if skin * frac > 0.02 {
                out.push(SeenSpot {
                    spot: d.id.to_string(),
                    part: d.part.to_string(),
                    feature: d.feature.to_string(),
                    amount: skin * frac,
                    via: Via::Gap,
                    class: 0,
                });
            }
        }
    }
}

/// Fills in the classes of seen spots (gap sightings do not know them) from the body's classes.
pub fn classify(seen: &mut [SeenSpot], classes: &Classes, genital: &str) {
    for s in seen.iter_mut() {
        if let Some(i) = spot_index(&s.spot) {
            s.class = classes.get(i).copied().unwrap_or(0);
            if s.spot == "genitals" {
                s.feature = genital.to_string();
            }
        }
    }
}

/// A spot mask for comparing what was seen before.
pub fn mask(seen: &[SeenSpot]) -> u64 {
    seen.iter()
        .filter(|s| s.amount > 0.05)
        .filter_map(|s| spot_index(&s.spot))
        .fold(0u64, |m, i| m | (1 << i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figure::tests::woman;
    use crate::fit::{Flag, Placed};
    use crate::kind::Role;

    fn placed(layer: u8, cover: [Option<(f32, f32)>; 6]) -> Placed {
        Placed {
            garment: Ent(layer as u64 + 10),
            layer,
            role: Role::Top,
            cover,
            holes: vec![],
            shoulders: [true; 2],
            sleeves: [100.0; 2],
            spots: vec!["feet".into()],
            gaps: vec![],
            opacity: Opacity::Opaque,
            strain: 0.0,
            flags: vec![] as Vec<Flag>,
            spill: [0.0; 2],
            spill_edge: [None; 2],
            drift: None,
            clo: 0.1,
            discomfort: 0.0,
        }
    }

    fn classes() -> Classes {
        SPOTS
            .iter()
            .map(|s| {
                if s.id.starts_with("areola") {
                    4
                } else if s.id == "genitals" {
                    5
                } else {
                    1
                }
            })
            .collect()
    }

    #[test]
    fn a_hem_on_the_lower_pole_shows_underboob_but_not_areola() {
        let fig = Figure::from_measurements(&woman(), 30.0);
        let (_, b) = fig.areola_span();
        let hem = b + 20.0;
        let mut cover = [None; 6];
        for f in Face::ALL {
            cover[f.i()] = Some((
                0.0,
                if f.chain() == Chain::Front {
                    hem
                } else {
                    2000.0
                },
            ));
        }
        let fit = vec![placed(2, cover)];
        let (app, _) = appearance(&fig, &fit, &classes(), "labia");
        let lower = app
            .shown
            .iter()
            .find(|s| s.spot == "lower_pole_left")
            .unwrap();
        assert!(lower.bare > 0.2 && lower.bare < 1.0, "{lower:?}");
        assert!(!app.shown.iter().any(|s| s.spot.starts_with("areola")));
    }

    #[test]
    fn a_neckline_gap_shows_whatever_is_next_in() {
        let fig = Figure::from_measurements(&woman(), 30.0);
        let mut cover = [None; 6];
        for f in Face::ALL {
            cover[f.i()] = Some((120.0, 900.0));
        }
        let mut top = placed(2, cover);
        top.gaps.push(Gap {
            face: Face::FrontLeft,
            at: 120.0,
            size: 70.0,
            facing: Facing::Forward,
            down: true,
        });
        let fit = vec![top.clone()];
        let (app, _) = appearance(&fig, &fit, &classes(), "labia");
        let (seen, _) = sees(&fig, &fit, &app, View::Front, Distance::Near);
        assert!(
            seen.iter()
                .any(|s| s.spot == "areola_left" && s.via == Via::Gap),
            "{seen:?}"
        );
        // With a bra underneath, the bra is what is seen there.
        let mut bra_cover = [None; 6];
        for f in Face::ALL {
            bra_cover[f.i()] = Some((
                fig.lv(f.chain(), Lv::BreastTop) + 30.0,
                fig.lv(f.chain(), Lv::Underbust) + 30.0,
            ));
        }
        let bra = placed(1, bra_cover);
        let fit = vec![bra.clone(), top];
        let (app, _) = appearance(&fig, &fit, &classes(), "labia");
        let (seen, garments) = sees(&fig, &fit, &app, View::Front, Distance::Near);
        assert!(!seen.iter().any(|s| s.spot == "areola_left"), "{seen:?}");
        assert!(garments.contains(&bra.garment));
        // From behind nothing of it shows.
        let (seen, _) = sees(&fig, &fit, &app, View::Back, Distance::Near);
        assert!(!seen.iter().any(|s| s.via == Via::Gap));
    }
}
