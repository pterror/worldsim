//! The body as clothing sees it: landmark levels with surface positions and girths.
//!
//! A garment sits on a body at landmarks: a neckline at the base of the neck, a hem somewhere on the lower
//! pole of the breast, a waistband under a pregnant belly. Clothing therefore needs, for each landmark
//! level, how far down the body's surface it is from the base of the neck (along the front, the back and
//! the side, which differ: a belly or a bust lengthens the front) and how big around the body is there.
//! Those are tailor's measurements, not geometry: numbers at named landmarks, read from the body area's
//! `body:Measurements` and completed with tailoring proportions for the landmarks it does not measure.
//!
//! A position between two levels is a fractional level coordinate `t` (4.5 is halfway from the bust to the
//! underbust). Girth between two measured levels is taken as varying evenly, which is how a tailor grades
//! between measurements.
//!
//! How steep the surface is over a span (how quickly it stands out from the body per millimetre of
//! surface) decides whether friction can hold a tight edge resting on it. It comes from the same numbers:
//! breast projection over the arc of each pole, belly projection over half the arc of the belly.

use serde::{Deserialize, Serialize};
use worldsim_body::measure::Measurements;

pub const N: usize = 17;

/// Landmark levels, top to bottom. Below the crotch they are leg landmarks.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Lv {
    /// Base of the neck.
    #[default]
    Neck,
    /// Collarbones in front, shoulder blades' top behind.
    Collar,
    /// The armpit's level on the trunk.
    Armpit,
    /// Where breast tissue starts (top of the upper pole).
    BreastTop,
    /// The bust point: nipple level, the fullest part of the chest.
    Bust,
    /// The inframammary fold; the bra line behind.
    Underbust,
    /// Natural waist.
    Waist,
    /// The fullest part of the abdomen: the navel, or the top of a pregnant belly's curve.
    Belly,
    /// Hip bones: where low-rise waistbands sit.
    HighHip,
    /// Fullest part of the buttocks; the pubic mound in front.
    Hip,
    Crotch,
    /// Upper thigh, just below the crotch and the gluteal fold.
    Thigh,
    MidThigh,
    Knee,
    Calf,
    Ankle,
    Floor,
}

impl Lv {
    pub const ALL: [Lv; N] = [
        Lv::Neck,
        Lv::Collar,
        Lv::Armpit,
        Lv::BreastTop,
        Lv::Bust,
        Lv::Underbust,
        Lv::Waist,
        Lv::Belly,
        Lv::HighHip,
        Lv::Hip,
        Lv::Crotch,
        Lv::Thigh,
        Lv::MidThigh,
        Lv::Knee,
        Lv::Calf,
        Lv::Ankle,
        Lv::Floor,
    ];
    pub fn i(self) -> usize {
        self as usize
    }
    pub fn t(self) -> f32 {
        self as usize as f32
    }
}

/// The three surface paths positions are measured along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Chain {
    #[default]
    Front,
    Back,
    Side,
}

impl Chain {
    pub fn i(self) -> usize {
        self as usize
    }
}

/// The wearer's own left or right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn i(self) -> usize {
        self as usize
    }
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];
}

/// A face of the trunk and legs: the front, back and side, each split into the wearer's left and right
/// halves, so that one strap off one shoulder or one breast out of one cup is said directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    FrontLeft,
    FrontRight,
    BackLeft,
    BackRight,
    Left,
    Right,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::FrontLeft,
        Face::FrontRight,
        Face::BackLeft,
        Face::BackRight,
        Face::Left,
        Face::Right,
    ];
    pub fn i(self) -> usize {
        self as usize
    }
    pub fn chain(self) -> Chain {
        match self {
            Face::FrontLeft | Face::FrontRight => Chain::Front,
            Face::BackLeft | Face::BackRight => Chain::Back,
            Face::Left | Face::Right => Chain::Side,
        }
    }
    pub fn side(self) -> Side {
        match self {
            Face::FrontLeft | Face::BackLeft | Face::Left => Side::Left,
            _ => Side::Right,
        }
    }
    pub fn of(chain: Chain, side: Side) -> Face {
        match (chain, side) {
            (Chain::Front, Side::Left) => Face::FrontLeft,
            (Chain::Front, Side::Right) => Face::FrontRight,
            (Chain::Back, Side::Left) => Face::BackLeft,
            (Chain::Back, Side::Right) => Face::BackRight,
            (Chain::Side, Side::Left) => Face::Left,
            (Chain::Side, Side::Right) => Face::Right,
        }
    }
}

/// Positions along the arm from the shoulder point, in mm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Arm {
    pub bicep: f32,
    pub elbow: f32,
    pub wrist: f32,
    /// Fingertips.
    pub hand: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    /// Surface distance from the base of the neck to each level, in mm, per chain.
    pub pos: [[f32; N]; 3],
    /// Around the body at each level, in mm. Below the crotch: around both legs together, as a skirt meets
    /// them.
    pub girth: [f32; N],
    /// Around one leg, below the crotch.
    pub leg: [f32; N],
    /// Steepness of the surface from each level to the next, per chain: how far it stands out (positive:
    /// widening downwards) per millimetre of surface.
    pub slope: [[f32; N]; 3],
    /// Around the chest and both upper arms at armpit level: what an off-the-shoulder neckline encircles.
    pub arms_girth: f32,
    pub head: f32,
    pub neck: f32,
    /// Around the knuckles with the thumb tucked in: what a cuff must pass.
    pub hand: f32,
    pub wrist: f32,
    pub upper_arm: f32,
    /// Around the heel and instep: what a trouser leg or sock opening must pass.
    pub foot: f32,
    pub foot_len: f32,
    pub arm: Arm,
    pub shoulder_width: f32,
    pub height: f32,
    /// Volume of each breast, ml.
    pub breast_ml: f32,
    pub areola_mm: f32,
    /// How far each nipple is from the midline, mm.
    pub nipple_offset: f32,
    /// Surface arcs of the breast: top of the tissue to the nipple, nipple to the fold.
    pub upper_arc: f32,
    pub lower_arc: f32,
    /// 0 (soft) to 1 (firm).
    pub breast_firmness: f32,
    /// 0 (firm) to 1 (soft): how readily the waist bulges around a tight band.
    pub waist_softness: f32,
    pub belly_projection: f32,
}

fn lerp(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}

impl Figure {
    /// Clothing's view of a body with these measurements at this age.
    pub fn from_measurements(m: &Measurements, age_years: f32) -> Figure {
        let f = |v: u32| v as f32;
        let h = f(m.height_mm).max(300.0);
        let torso = f(m.torso_mm).max(h * 0.2);
        let chest = f(m.chest_mm);
        let under = f(m.underbust_mm).min(chest);
        let waist = f(m.waist_mm);
        let abdomen = f(m.abdomen_mm).max(waist * 0.9);
        let hips = f(m.hips_mm);
        let thigh = f(m.thigh_mm);
        let inseam = f(m.inseam_mm).max(h * 0.3);
        let proj = f(m.belly_projection_mm);
        let fundal = f(m.fundal_height_mm);

        // Breasts: the bust/underbust difference is what bra sizing reads (about one cup per 25 mm).
        let d = (chest - under).max(0.0);
        let breast_ml = 25.0 + 0.022 * d * d;
        let breast_proj = 0.5 * d;
        let upper_arc = 70.0 + 0.55 * d;
        let lower_arc = 40.0 + 0.5 * d;
        let areola_mm = 22.0 + 0.08 * d + (proj / 8.0).min(15.0);
        let nipple_offset = (0.1 * chest).max(40.0);

        // Front chain.
        let mut front = [0.0f32; N];
        let bust_point = 0.11 * h + 0.45 * d;
        let breast_top = (bust_point - upper_arc).max(0.12 * bust_point + 30.0);
        front[Lv::Collar.i()] = 0.45 * breast_top;
        front[Lv::Armpit.i()] = 0.8 * breast_top;
        front[Lv::BreastTop.i()] = breast_top;
        front[Lv::Bust.i()] = bust_point.max(breast_top + 20.0);
        front[Lv::Underbust.i()] = front[Lv::Bust.i()] + lower_arc;
        let fold_to_waist = (0.82 * torso + 0.6 * d - front[Lv::Underbust.i()]).max(0.18 * torso);
        let rise = 0.17 * h;
        let u = front[Lv::Underbust.i()];
        let base_waist = u + fold_to_waist;
        let fold_to_pubis = fold_to_waist + 0.75 * rise;
        // A pregnant belly is a bump over the lower part of the front: the surface over it is longer
        // than the same span flat by about 8p²/3L (arc of a shallow bump of projection p over base L).
        let (bump_base, extra) = if proj > 1.0 {
            let l = if fundal > 0.0 {
                fundal
            } else {
                0.5 * fold_to_pubis
            }
            .clamp(0.5 * fold_to_pubis, fold_to_pubis);
            (l, 8.0 * proj * proj / (3.0 * l))
        } else {
            (0.0, 0.0)
        };
        let bump_top = u + fold_to_pubis - bump_base;
        let stretch = |p: f32| {
            if extra <= 0.0 || p <= bump_top {
                p
            } else if p <= bump_top + bump_base {
                bump_top + (p - bump_top) * (bump_base + extra) / bump_base
            } else {
                p + extra
            }
        };
        front[Lv::Waist.i()] = stretch(base_waist);
        front[Lv::Belly.i()] = stretch(base_waist + 0.12 * rise);
        if extra > 0.0 {
            let apex = bump_top + (bump_base + extra) / 2.0;
            front[Lv::Belly.i()] = apex.max(front[Lv::Waist.i()] + 5.0);
        }
        front[Lv::HighHip.i()] = stretch(base_waist + 0.4 * rise).max(front[Lv::Belly.i()] + 5.0);
        front[Lv::Hip.i()] = stretch(base_waist + 0.75 * rise).max(front[Lv::HighHip.i()] + 5.0);
        front[Lv::Crotch.i()] = stretch(base_waist + rise).max(front[Lv::Hip.i()] + 5.0);

        // Back chain: nape to waist is the measured torso length.
        let mut back = [0.0f32; N];
        let back_rise = 0.21 * h;
        for (lv, frac) in [
            (Lv::Collar, 0.15),
            (Lv::Armpit, 0.38),
            (Lv::BreastTop, 0.42),
            (Lv::Bust, 0.55),
            (Lv::Underbust, 0.68),
            (Lv::Waist, 1.0),
        ] {
            back[lv.i()] = frac * torso;
        }
        for (lv, frac) in [
            (Lv::Belly, 0.12),
            (Lv::HighHip, 0.35),
            (Lv::Hip, 0.6),
            (Lv::Crotch, 1.0),
        ] {
            back[lv.i()] = torso + frac * back_rise;
        }

        // Side chain: over the top of the shoulder, then down the side seam.
        let mut side = [0.0f32; N];
        let shoulder_seam =
            (f(m.shoulder_mm) / 2.0 - f(m.neck_mm) / (2.0 * std::f32::consts::PI)).max(40.0);
        let armpit = shoulder_seam + 0.42 * torso;
        let side_waist = shoulder_seam + torso;
        let hip_drop = 0.12 * h;
        side[Lv::Collar.i()] = 0.5 * shoulder_seam;
        side[Lv::Armpit.i()] = armpit;
        side[Lv::BreastTop.i()] = armpit + 15.0;
        side[Lv::Bust.i()] = lerp(armpit, side_waist, 0.3);
        side[Lv::Underbust.i()] = lerp(armpit, side_waist, 0.55);
        side[Lv::Waist.i()] = side_waist;
        side[Lv::Belly.i()] = side_waist + 0.2 * hip_drop;
        side[Lv::HighHip.i()] = side_waist + 0.45 * hip_drop;
        side[Lv::Hip.i()] = side_waist + hip_drop;
        side[Lv::Crotch.i()] = side_waist + (0.155 * h).max(hip_drop + 20.0);

        // Legs, from the crotch on every chain.
        let crotch_knee = 0.43 * inseam;
        let ankle_h = 0.045 * h;
        let knee_ankle = (inseam - crotch_knee - ankle_h).max(50.0);
        let legs = [
            (Lv::Thigh, 0.035 * h),
            (Lv::MidThigh, 0.5 * crotch_knee),
            (Lv::Knee, crotch_knee),
            (Lv::Calf, crotch_knee + 0.35 * knee_ankle),
            (Lv::Ankle, inseam - ankle_h),
            (Lv::Floor, inseam),
        ];
        for chain in [&mut front, &mut back, &mut side] {
            let c = chain[Lv::Crotch.i()];
            for (lv, d) in legs {
                chain[lv.i()] = c + d;
            }
            for i in 1..N {
                chain[i] = chain[i].max(chain[i - 1] + 1.0);
            }
        }

        let upper_bust = (under + 0.25 * d).min(chest);
        let upper_arm = f(m.upper_arm_mm);
        let arms_girth = upper_bust + 1.25 * upper_arm;
        let knee = 0.62 * thigh;
        let calf = 0.64 * thigh;
        let ankle = 0.4 * thigh;
        let foot = 1.25 * f(m.foot_mm);
        let mut girth = [0.0f32; N];
        let mut leg = [0.0f32; N];
        girth[Lv::Neck.i()] = f(m.neck_mm);
        girth[Lv::Collar.i()] = 0.95 * arms_girth;
        girth[Lv::Armpit.i()] = upper_bust;
        girth[Lv::BreastTop.i()] = upper_bust;
        girth[Lv::Bust.i()] = chest;
        girth[Lv::Underbust.i()] = under;
        girth[Lv::Waist.i()] = waist.max(if proj > 1.0 {
            lerp(waist, abdomen, 0.6)
        } else {
            0.0
        });
        girth[Lv::Belly.i()] = abdomen;
        girth[Lv::HighHip.i()] = ((waist + hips) / 2.0).max(0.92 * abdomen);
        girth[Lv::Hip.i()] = hips.max(0.85 * abdomen);
        girth[Lv::Crotch.i()] = 0.97 * hips;
        for (lv, one) in [
            (Lv::Crotch, thigh),
            (Lv::Thigh, thigh),
            (Lv::MidThigh, 0.85 * thigh),
            (Lv::Knee, knee),
            (Lv::Calf, calf),
            (Lv::Ankle, ankle),
            (Lv::Floor, foot),
        ] {
            leg[lv.i()] = one;
            if lv != Lv::Crotch {
                // Legs side by side: what a skirt hem goes around.
                girth[lv.i()] = if lv == Lv::Thigh {
                    0.92 * hips
                } else {
                    2.0 * one * 0.9
                };
            }
        }

        // Steepness. Generic: radius change per mm of surface from the girth change; the front and back
        // carry the bust, belly and buttocks, which project far more than the girth alone says.
        let mut slope = [[0.0f32; N]; 3];
        let pos = [front, back, side];
        for c in 0..3 {
            for i in 0..N - 1 {
                let ds = (pos[c][i + 1] - pos[c][i]).max(1.0);
                slope[c][i] = (girth[i + 1] - girth[i]) / (2.0 * std::f32::consts::PI * ds);
            }
        }
        let fr = Chain::Front.i();
        slope[fr][Lv::BreastTop.i()] = breast_proj / upper_arc;
        slope[fr][Lv::Bust.i()] = -breast_proj / lower_arc;
        if extra > 0.0 {
            let half = ((bump_base + extra) / 2.0).max(1.0);
            let up = proj / half;
            for lv in [Lv::Underbust, Lv::Waist] {
                if front[lv.i() + 1] > bump_top {
                    slope[fr][lv.i()] = slope[fr][lv.i()].max(up);
                }
            }
            for lv in [Lv::Belly, Lv::HighHip, Lv::Hip] {
                slope[fr][lv.i()] = slope[fr][lv.i()].min(-up);
            }
        }
        let bk = Chain::Back.i();
        let buttocks = ((hips - waist) / 2.0).max(0.0);
        slope[bk][Lv::HighHip.i()] =
            buttocks / (back[Lv::Hip.i()] - back[Lv::HighHip.i()]).max(1.0);
        slope[bk][Lv::Hip.i()] = -buttocks / (back[Lv::Crotch.i()] - back[Lv::Hip.i()]).max(1.0);

        let arm_len = f(m.arm_mm);
        let wrist = f(m.wrist_mm);
        let soft = ((waist / h - 0.42) * 3.0).clamp(0.0, 1.0);
        Figure {
            pos,
            girth,
            leg,
            slope,
            arms_girth,
            head: f(m.head_mm),
            neck: f(m.neck_mm),
            hand: 1.55 * wrist,
            wrist,
            upper_arm,
            foot,
            foot_len: f(m.foot_mm),
            arm: Arm {
                bicep: 0.25 * arm_len,
                elbow: 0.55 * arm_len,
                wrist: arm_len,
                hand: arm_len + 0.11 * h,
            },
            shoulder_width: f(m.shoulder_mm),
            height: h,
            breast_ml,
            areola_mm,
            nipple_offset,
            upper_arc,
            lower_arc,
            breast_firmness: (1.0 - d / 400.0 - (age_years - 25.0).max(0.0) * 0.008)
                .clamp(0.15, 0.9),
            waist_softness: soft,
            belly_projection: proj,
        }
    }

    /// Position of level coordinate `t` along a chain, mm.
    pub fn at(&self, chain: Chain, t: f32) -> f32 {
        interp(&self.pos[chain.i()], t)
    }

    pub fn lv(&self, chain: Chain, lv: Lv) -> f32 {
        self.pos[chain.i()][lv.i()]
    }

    /// Girth around the body at `t`.
    pub fn girth_at(&self, t: f32) -> f32 {
        interp(&self.girth, t)
    }

    /// Girth of one leg at `t` (below the crotch).
    pub fn leg_at(&self, t: f32) -> f32 {
        interp(&self.leg, t.max(Lv::Crotch.t()))
    }

    /// Level coordinate of a position along a chain.
    pub fn t_of(&self, chain: Chain, mm: f32) -> f32 {
        let p = &self.pos[chain.i()];
        if mm <= p[0] {
            return 0.0;
        }
        for i in 0..N - 1 {
            if mm <= p[i + 1] {
                return i as f32 + (mm - p[i]) / (p[i + 1] - p[i]).max(1e-3);
            }
        }
        (N - 1) as f32
    }

    /// Steepness of the surface at `t` on a chain (positive: widening downwards).
    pub fn slope_at(&self, chain: Chain, t: f32) -> f32 {
        let i = (t.max(0.0) as usize).min(N - 2);
        self.slope[chain.i()][i]
    }

    /// The first level coordinate at or below `from` where the body is wider than `circ`, scanning down
    /// to `until`; `None` if it never is. `leg` scans one leg's girth instead of the whole body's.
    pub fn first_wider(&self, from: f32, until: f32, circ: f32, leg: bool) -> Option<f32> {
        let g = |t: f32| {
            if leg {
                self.leg_at(t)
            } else {
                self.girth_at(t)
            }
        };
        if g(from) > circ {
            return Some(from);
        }
        let mut t = from;
        while t < until {
            let next = (t.floor() + 1.0).min(until);
            let (g0, g1) = (g(t), g(next));
            if g1 > circ {
                // Girth varies evenly between levels: find where it reaches `circ`.
                let f = if (g1 - g0).abs() < 1e-3 {
                    0.0
                } else {
                    (circ - g0) / (g1 - g0)
                };
                return Some(t + (next - t) * f.clamp(0.0, 1.0));
            }
            t = next;
        }
        None
    }

    /// Where the areola starts and ends on the front chain, mm.
    pub fn areola_span(&self) -> (f32, f32) {
        let b = self.lv(Chain::Front, Lv::Bust);
        (b - self.areola_mm / 2.0, b + self.areola_mm / 2.0)
    }
}

fn interp(v: &[f32; N], t: f32) -> f32 {
    let t = t.clamp(0.0, (N - 1) as f32);
    let i = (t as usize).min(N - 2);
    lerp(v[i], v[i + 1], t - i as f32)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn woman() -> Measurements {
        Measurements {
            height_mm: 1650,
            neck_mm: 330,
            shoulder_mm: 370,
            chest_mm: 930,
            underbust_mm: 790,
            waist_mm: 730,
            abdomen_mm: 780,
            hips_mm: 1000,
            thigh_mm: 560,
            upper_arm_mm: 285,
            wrist_mm: 155,
            head_mm: 550,
            arm_mm: 560,
            inseam_mm: 760,
            torso_mm: 410,
            foot_mm: 240,
            belly_projection_mm: 0,
            fundal_height_mm: 0,
            mass_g: 62000,
        }
    }

    pub fn pregnant() -> Measurements {
        Measurements {
            chest_mm: 1010,
            underbust_mm: 830,
            waist_mm: 960,
            abdomen_mm: 1080,
            hips_mm: 1060,
            belly_projection_mm: 170,
            fundal_height_mm: 340,
            mass_g: 74000,
            ..woman()
        }
    }

    #[test]
    fn levels_are_ordered_on_every_chain() {
        for m in [woman(), pregnant()] {
            let fig = Figure::from_measurements(&m, 30.0);
            for chain in &fig.pos {
                for i in 1..N {
                    assert!(chain[i] > chain[i - 1], "level {i}: {chain:?}");
                }
            }
        }
    }

    #[test]
    fn a_belly_lengthens_the_front_and_steepens_its_top() {
        let flat = Figure::from_measurements(&woman(), 30.0);
        let big = Figure::from_measurements(&pregnant(), 30.0);
        let span = |f: &Figure| f.lv(Chain::Front, Lv::Crotch) - f.lv(Chain::Front, Lv::Underbust);
        assert!(
            span(&big) > span(&flat) + 100.0,
            "{} vs {}",
            span(&big),
            span(&flat)
        );
        // The back barely changes.
        let back = |f: &Figure| f.lv(Chain::Back, Lv::Crotch);
        assert!((back(&big) - back(&flat)).abs() < 1.0);
        let t = Lv::Waist.t() + 0.5;
        assert!(
            big.slope_at(Chain::Front, t) > 0.45,
            "{}",
            big.slope_at(Chain::Front, t)
        );
        assert!(flat.slope_at(Chain::Front, t) < 0.3);
    }

    #[test]
    fn first_wider_finds_where_a_hem_stops_on_the_breast() {
        let fig = Figure::from_measurements(&woman(), 30.0);
        let t = fig
            .first_wider(Lv::Armpit.t(), Lv::Waist.t(), 880.0, false)
            .unwrap();
        assert!(t > Lv::BreastTop.t() && t < Lv::Bust.t(), "{t}");
        assert!(
            fig.first_wider(Lv::Armpit.t(), Lv::Waist.t(), 940.0, false)
                .is_none()
        );
    }
}
