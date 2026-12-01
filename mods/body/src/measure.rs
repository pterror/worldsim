//! Body measurements: numbers where numbers are the better model.
//!
//! Clothing reasons about fit from these without any geometry: a waistband fits if its stretched
//! circumference covers `waist_mm`, a top's length against `torso_mm`, a dress over a pregnant belly against
//! `abdomen_mm` and `belly_projection_mm`. Lengths and circumferences are in millimetres, mass in grams.
//!
//! A person's [`Frame`] holds the adult measurements they grow into (invented when they appear). Their
//! current [`Measurements`] are the frame scaled by growth for their age, plus what pregnancy, postpartum
//! recovery and lactation add ([`crate::repro::bump`]). They are written whenever they change by a
//! millimetre or more, and [`MeasurementsChanged`] is emitted so that clothing can re-check fit.

use crate::{Reproductive, getter, role};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Duration, Ent, EventId, Sim};

/// Tailoring measurements. Circumferences are taken at the landmark named in the field's doc.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Measurements {
    /// Standing height.
    pub height_mm: u32,
    /// Around the neck at its base.
    pub neck_mm: u32,
    /// Across the back from shoulder point to shoulder point.
    pub shoulder_mm: u32,
    /// Around the fullest part of the chest or bust (`torso` `chest`, over the breasts).
    pub chest_mm: u32,
    /// Around the ribcage just under the breasts (`breast` `inframammary_fold`).
    pub underbust_mm: u32,
    /// Around the natural waist, the narrowest part of the torso (`torso` `waist`).
    pub waist_mm: u32,
    /// Around the abdomen at the navel (`abdomen` `navel`); where a pregnant belly is widest.
    pub abdomen_mm: u32,
    /// Around the hips at the widest part of the buttocks (`pelvis` `hips`).
    pub hips_mm: u32,
    /// Around the upper thigh.
    pub thigh_mm: u32,
    /// Around the upper arm at the biceps.
    pub upper_arm_mm: u32,
    pub wrist_mm: u32,
    pub head_mm: u32,
    /// Shoulder point to wrist.
    pub arm_mm: u32,
    /// Crotch to floor.
    pub inseam_mm: u32,
    /// Nape to natural waist, down the back.
    pub torso_mm: u32,
    pub foot_mm: u32,
    /// How far the belly projects forward of where it sits when not pregnant.
    pub belly_projection_mm: u32,
    /// Pubic bone to the top of the uterus, over the belly; 0 when not palpable.
    pub fundal_height_mm: u32,
    pub mass_g: u32,
}

/// The adult, non-pregnant measurements a person grows into. Invented when they appear.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Frame {
    pub adult: Measurements,
    /// Mass at birth, for people born in the simulation; growth starts from it.
    #[serde(default)]
    pub birth_mass_g: Option<u32>,
    /// Pending monthly growth update while still growing.
    #[serde(default)]
    pub event: EventId,
}

getter!(pub fn measurements -> Measurements);
getter!(pub fn frame -> Frame);

/// A person's measurements changed by at least a millimetre or a few grams somewhere.
#[derive(Serialize, Clone, Debug)]
pub struct MeasurementsChanged {
    pub who: Ent,
    pub now: Measurements,
}

/// Additions to the frame from pregnancy, postpartum and lactation, in mm and g.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bump {
    pub abdomen_mm: f64,
    pub waist_mm: f64,
    pub hips_mm: f64,
    pub chest_mm: f64,
    pub underbust_mm: f64,
    pub thigh_mm: f64,
    pub projection_mm: f64,
    pub fundal_mm: f64,
    pub mass_g: f64,
}

/// Piecewise-linear lookup in an (x, y) table sorted by x, clamped at both ends.
pub(crate) fn interp(table: &[(f64, f64)], x: f64) -> f64 {
    if x <= table[0].0 {
        return table[0].1;
    }
    for w in table.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    table[table.len() - 1].1
}

// Fractions of adult height and mass by age in years (CDC/WHO growth medians, by anatomy).
const HEIGHT_UTERINE: [(f64, f64); 11] = [
    (0.0, 0.30),
    (1.0, 0.46),
    (2.0, 0.53),
    (4.0, 0.63),
    (6.0, 0.71),
    (8.0, 0.78),
    (10.0, 0.85),
    (12.0, 0.93),
    (14.0, 0.98),
    (16.0, 0.995),
    (18.0, 1.0),
];
const HEIGHT_SEMINAL: [(f64, f64); 12] = [
    (0.0, 0.28),
    (1.0, 0.43),
    (2.0, 0.50),
    (4.0, 0.59),
    (6.0, 0.67),
    (8.0, 0.73),
    (10.0, 0.79),
    (12.0, 0.84),
    (14.0, 0.91),
    (16.0, 0.97),
    (18.0, 0.995),
    (20.0, 1.0),
];
const MASS_UTERINE: [(f64, f64); 12] = [
    (0.0, 0.055),
    (1.0, 0.15),
    (2.0, 0.19),
    (4.0, 0.25),
    (6.0, 0.31),
    (8.0, 0.40),
    (10.0, 0.52),
    (12.0, 0.66),
    (14.0, 0.80),
    (16.0, 0.90),
    (18.0, 0.96),
    (20.0, 1.0),
];
const MASS_SEMINAL: [(f64, f64); 12] = [
    (0.0, 0.045),
    (1.0, 0.13),
    (2.0, 0.16),
    (4.0, 0.21),
    (6.0, 0.27),
    (8.0, 0.33),
    (10.0, 0.42),
    (12.0, 0.52),
    (14.0, 0.68),
    (16.0, 0.82),
    (18.0, 0.92),
    (21.0, 1.0),
];
/// Breast development (thelarche to maturity) and pubertal hip widening, as a fraction of adult.
const PUBERTY_UTERINE: [(f64, f64); 4] = [(0.0, 0.0), (9.5, 0.0), (13.0, 0.6), (16.0, 1.0)];
const PUBERTY_SEMINAL: [(f64, f64); 4] = [(0.0, 0.0), (11.5, 0.0), (14.5, 0.6), (18.0, 1.0)];

/// Adult standing height in mm: mean and standard deviation, by anatomy. Heights are drawn within
/// [`HEIGHT_SDS`] standard deviations of the mean.
pub fn adult_height(role: Option<Reproductive>) -> (f64, f64) {
    if role != Some(Reproductive::Seminal) {
        (1640.0, 70.0)
    } else {
        (1770.0, 75.0)
    }
}

pub const HEIGHT_SDS: f64 = 3.5;

/// Adult body mass index: mean, standard deviation and the range drawn from.
pub const BMI: (f64, f64, [f64; 2]) = (25.5, 4.5, [17.0, 42.0]);

/// An adult size chosen rather than drawn: height in mm and body mass index.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub height_mm: Option<f64>,
    pub bmi: Option<f64>,
}

/// Samples adult measurements. Lengths scale with height; circumferences with height and build.
pub fn sample_adult(rng: &mut worldsim_base::rng::Rng, role: Option<Reproductive>) -> Measurements {
    sample_sized(rng, role, Size::default())
}

/// Samples adult measurements of a given height and build where `size` gives them; everything else is
/// drawn as [`sample_adult`] draws it, from the same stream.
pub fn sample_sized(
    rng: &mut worldsim_base::rng::Rng,
    role: Option<Reproductive>,
    size: Size,
) -> Measurements {
    let uterine = role != Some(Reproductive::Seminal);
    let (h_mean, h_sd) = adult_height(role);
    let (lo, hi) = (h_mean - HEIGHT_SDS * h_sd, h_mean + HEIGHT_SDS * h_sd);
    let h = (h_mean + h_sd * rng.normal()).clamp(lo, hi);
    let h = size.height_mm.map_or(h, |c| c.clamp(lo, hi));
    let (bmi_mean, bmi_sd, [bmi_lo, bmi_hi]) = BMI;
    let bmi = (bmi_mean + bmi_sd * rng.normal()).clamp(bmi_lo, bmi_hi);
    let bmi = size.bmi.map_or(bmi, |c| c.clamp(bmi_lo, bmi_hi));
    let hs = h / h_mean;
    let build = (bmi / 24.0).powf(0.62);
    // Bust over underbust: breast tissue, which grows with body fat as well.
    let breast = if uterine {
        (130.0 + 40.0 * rng.normal()).clamp(40.0, 320.0) * build.powf(1.3)
    } else {
        (20.0 + 15.0 * rng.normal()).clamp(0.0, 120.0) * build.powf(2.0)
    };
    let mut n = |v: f64, sd: f64| (v * (1.0 + sd * rng.normal())).max(1.0);
    let girth = |v: f64| v * hs.sqrt() * build;
    let len = |v: f64| v * hs;
    let (neck, shoulder, chest_base, waist, hips, thigh, arm, wrist, head) = if uterine {
        (
            330.0, 370.0, 800.0, 760.0, 1000.0, 560.0, 285.0, 155.0, 550.0,
        )
    } else {
        (
            390.0, 410.0, 1000.0, 880.0, 990.0, 560.0, 320.0, 175.0, 575.0,
        )
    };
    let underbust = n(girth(chest_base), 0.04);
    let mass = bmi * (h / 1000.0) * (h / 1000.0) * 1000.0;
    let (arm_len, inseam, torso, foot) = if uterine {
        (560.0, 760.0, 410.0, 240.0)
    } else {
        (610.0, 820.0, 450.0, 265.0)
    };
    let mut m = Measurements {
        height_mm: h as u32,
        neck_mm: n(girth(neck), 0.04) as u32,
        shoulder_mm: n(len(shoulder), 0.04) as u32,
        chest_mm: 0,
        underbust_mm: underbust as u32,
        waist_mm: n(girth(waist) * build.powf(0.4), 0.05) as u32,
        abdomen_mm: 0,
        hips_mm: n(girth(hips), 0.04) as u32,
        thigh_mm: n(girth(thigh), 0.05) as u32,
        upper_arm_mm: n(girth(arm), 0.05) as u32,
        wrist_mm: n(girth(wrist) / build.powf(0.5), 0.03) as u32,
        head_mm: n(head, 0.02) as u32,
        arm_mm: n(len(arm_len), 0.025) as u32,
        inseam_mm: n(len(inseam), 0.025) as u32,
        torso_mm: n(len(torso), 0.03) as u32,
        foot_mm: n(len(foot), 0.03) as u32,
        belly_projection_mm: 0,
        fundal_height_mm: 0,
        mass_g: mass as u32,
    };
    m.chest_mm = (underbust + breast) as u32;
    m.abdomen_mm = (m.waist_mm as f64 * n(1.06, 0.02)) as u32;
    m
}

/// The fraction of adult height someone of this anatomy has at `age_years`.
pub fn height_fraction(role: Option<Reproductive>, age_years: f64) -> f64 {
    if role != Some(Reproductive::Seminal) {
        interp(&HEIGHT_UTERINE, age_years)
    } else {
        interp(&HEIGHT_SEMINAL, age_years)
    }
}

/// The frame scaled for age, plus a bump.
pub fn compute(
    frame: &Frame,
    role: Option<Reproductive>,
    age_years: f64,
    bump: Bump,
) -> Measurements {
    let uterine = role != Some(Reproductive::Seminal);
    let (hf, mf, pf) = if uterine {
        (
            interp(&HEIGHT_UTERINE, age_years),
            interp(&MASS_UTERINE, age_years),
            interp(&PUBERTY_UTERINE, age_years),
        )
    } else {
        (
            interp(&HEIGHT_SEMINAL, age_years),
            interp(&MASS_SEMINAL, age_years),
            interp(&PUBERTY_SEMINAL, age_years),
        )
    };
    let a = frame.adult;
    let mass_adult = a.mass_g as f64;
    // How heavy someone is for their height as an adult is mostly put on in adulthood: a child is built like
    // other children of their height, and grows into their adult build as they grow up.
    let h_m = a.height_mm as f64 / 1000.0;
    let typical = if uterine { 22.0 } else { 23.0 } * h_m * h_m * 1000.0;
    let mf = mf * (typical / mass_adult.max(1.0)).powf(1.0 - mf);
    let mut mass = mass_adult * mf;
    if let Some(b) = frame.birth_mass_g {
        // A birth weight above or below the median fades out over the first years.
        let median = mass_adult
            * interp(
                if uterine {
                    &MASS_UTERINE
                } else {
                    &MASS_SEMINAL
                },
                0.0,
            );
        let fade = (-age_years / 1.5).exp();
        mass *= 1.0 + (b as f64 / median - 1.0) * fade;
    }
    let gf = (mf / hf).sqrt();
    let l = |v: u32| v as f64 * hf;
    let g = |v: u32| v as f64 * gf;
    let breast = (a.chest_mm as f64 - a.underbust_mm as f64).max(0.0) * pf;
    let child_hips = a.waist_mm as f64 * 1.05;
    let hips = child_hips + (a.hips_mm as f64 - child_hips) * pf;
    let r = |v: f64| v.max(0.0).round() as u32;
    let underbust = g(a.underbust_mm) + bump.underbust_mm;
    Measurements {
        height_mm: r(l(a.height_mm)),
        neck_mm: r(g(a.neck_mm)),
        shoulder_mm: r(l(a.shoulder_mm)),
        chest_mm: r(underbust + breast * gf.max(0.8) + bump.chest_mm),
        underbust_mm: r(underbust),
        waist_mm: r(g(a.waist_mm) + bump.waist_mm),
        abdomen_mm: r(g(a.abdomen_mm) + bump.abdomen_mm),
        hips_mm: r(hips * gf + bump.hips_mm),
        thigh_mm: r(g(a.thigh_mm) + bump.thigh_mm),
        upper_arm_mm: r(g(a.upper_arm_mm)),
        wrist_mm: r(g(a.wrist_mm)),
        head_mm: r(a.head_mm as f64
            * (0.63
                + 0.37
                    * interp(
                        &[(0.0, 0.0), (2.0, 0.75), (10.0, 0.95), (16.0, 1.0)],
                        age_years,
                    ))),
        arm_mm: r(l(a.arm_mm)),
        inseam_mm: r(l(a.inseam_mm) * (0.85 + 0.15 * hf)),
        torso_mm: r(l(a.torso_mm)),
        foot_mm: r(l(a.foot_mm)),
        belly_projection_mm: r(bump.projection_mm),
        fundal_height_mm: r(bump.fundal_mm),
        mass_g: r(mass + bump.mass_g),
    }
}

fn changed(a: &Measurements, b: &Measurements) -> bool {
    let fa = [
        a.height_mm,
        a.neck_mm,
        a.shoulder_mm,
        a.chest_mm,
        a.underbust_mm,
        a.waist_mm,
        a.abdomen_mm,
        a.hips_mm,
        a.thigh_mm,
        a.upper_arm_mm,
        a.wrist_mm,
        a.head_mm,
        a.arm_mm,
        a.inseam_mm,
        a.torso_mm,
        a.foot_mm,
        a.belly_projection_mm,
        a.fundal_height_mm,
    ];
    let fb = [
        b.height_mm,
        b.neck_mm,
        b.shoulder_mm,
        b.chest_mm,
        b.underbust_mm,
        b.waist_mm,
        b.abdomen_mm,
        b.hips_mm,
        b.thigh_mm,
        b.upper_arm_mm,
        b.wrist_mm,
        b.head_mm,
        b.arm_mm,
        b.inseam_mm,
        b.torso_mm,
        b.foot_mm,
        b.belly_projection_mm,
        b.fundal_height_mm,
    ];
    fa.iter().zip(fb.iter()).any(|(x, y)| x != y) || a.mass_g.abs_diff(b.mass_g) >= 50
}

/// Measurements of `who` right now, from the frame, age and reproductive state.
pub fn current(sim: &Sim, who: Ent) -> Option<Measurements> {
    let f = frame(sim, who)?;
    let age = crate::age(sim, who).unwrap_or(30.0);
    Some(compute(
        &f,
        role(sim, who),
        age,
        crate::repro::bump(sim, who, sim.now()),
    ))
}

/// Re-derives the person's measurements and writes them if they changed.
pub fn update(sim: &mut Sim, who: Ent) {
    let Some(now) = current(sim, who) else { return };
    let old = measurements(sim, who);
    if old.is_none_or(|o| changed(&o, &now)) {
        who.view(&sim.world).set(now);
        sim.emit(MeasurementsChanged { who, now });
    }
}

struct GrowKind(worldsim_engine::EventKind);

fn schedule_growth(sim: &mut Sim, who: Ent) {
    let Some(mut f) = frame(sim, who) else { return };
    sim.cancel(f.event);
    let age = crate::age(sim, who).unwrap_or(30.0);
    f.event = if age < 21.0 {
        let step = if age < 2.0 {
            Duration::days(7)
        } else {
            Duration::days(30)
        };
        let kind = sim.res::<GrowKind>().0;
        sim.schedule_in(step, kind, who.0, 0)
    } else {
        EventId::default()
    };
    who.view(&sim.world).set(f);
}

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if frame(sim, who).is_none() {
        let r = role(sim, who);
        let size = crate::chosen::size(sim, who, r);
        let adult = sample_sized(&mut crate::person_rng(sim, who, 1), r, size);
        who.view(&sim.world).set(Frame {
            adult,
            birth_mass_g: None,
            event: EventId::default(),
        });
    }
    schedule_growth(sim, who);
    update(sim, who);
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if let Some(f) = frame(sim, who) {
        sim.cancel(f.event);
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Measurements>("body:Measurements")?;
    sim.component::<Frame>("body:Frame")?;
    sim.observable::<MeasurementsChanged>("body:MeasurementsChanged")?;
    let kind = sim.on_event("body:grow", |sim, ev| {
        let who = Ent(ev.subject);
        if frame(sim, who).is_some_and(|f| f.event == ev.id) {
            update(sim, who);
            schedule_growth(sim, who);
        }
    })?;
    sim.insert_res(GrowKind(kind));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldsim_base::rng::Rng;

    #[test]
    fn adults_are_plausible_and_children_smaller() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let a = sample_adult(&mut rng, Some(Reproductive::Uterine));
            assert!((1350..1950).contains(&a.height_mm), "{a:?}");
            assert!(a.chest_mm >= a.underbust_mm);
            assert!((550..1500).contains(&a.waist_mm), "{a:?}");
            let f = Frame {
                adult: a,
                ..Default::default()
            };
            let child = compute(&f, Some(Reproductive::Uterine), 6.0, Bump::default());
            assert!(child.height_mm < a.height_mm * 3 / 4);
            assert!(child.mass_g < a.mass_g / 2);
            let baby = compute(&f, Some(Reproductive::Uterine), 0.0, Bump::default());
            assert!((350..650).contains(&baby.height_mm), "{baby:?}");
        }
    }
}
