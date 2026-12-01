//! What a character creator chose about a body that is otherwise invented when a person appears.
//!
//! [`Chosen`] on a person before they appear constrains the body's generation: the frame is drawn at the
//! chosen height and build, the scalp hair at the chosen length, and the look keeps every chosen colour,
//! cut, style, dye and mark while everything left unchosen is drawn exactly as for anyone else, from the
//! same streams. It is removed once the body has been set up.

use crate::basics::Hair;
use crate::looks::{Birthmark, Mark, MarkKind, Motif, Texture};
use crate::measure::{Size, height_fraction};
use crate::{Reproductive, getter};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Ent, Sim, Time};

const YEAR_MS: f64 = 365.2425 * 86_400_000.0;

/// A birthmark kind or tattoo motif (`def`) at a place on the body.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Placed {
    pub def: Ent,
    pub part: String,
    pub feature: String,
}

/// A hair dye kept: `shade` none keeps the hair its natural colour.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct DyeChoice {
    pub shade: Option<Ent>,
}

/// Choices for a body about to appear. Every field left `None` is invented.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Chosen {
    /// Standing height now, in mm (the adult frame is what someone of this age grows into from it).
    pub height_mm: Option<f64>,
    /// Adult body mass index.
    pub bmi: Option<f64>,
    /// Scalp hair length now, in mm.
    pub scalp_mm: Option<f32>,
    pub skin: Option<Ent>,
    /// Natural hair shade.
    pub hair: Option<Ent>,
    /// Left and right iris.
    pub eyes: Option<[Ent; 2]>,
    pub texture: Option<Texture>,
    pub cut: Option<Ent>,
    pub style: Option<Ent>,
    pub dye: Option<DyeChoice>,
    /// Tendency to freckle, 0 to 1.
    pub freckling: Option<f32>,
    /// The birthmarks they have, replacing any drawn.
    pub birthmarks: Option<Vec<Placed>>,
    /// The tattoos they have, replacing any drawn.
    pub tattoos: Option<Vec<Placed>>,
}

getter!(fn get -> Chosen);

/// What was chosen for `who` (nothing, for anyone not made by a creator).
pub fn chosen(sim: &Sim, who: Ent) -> Chosen {
    get(sim, who).unwrap_or_default()
}

/// The adult size `who`'s frame is drawn at: a chosen height now, scaled up by how much of their adult
/// height someone of their age has.
pub(crate) fn size(sim: &Sim, who: Ent, role: Option<Reproductive>) -> Size {
    let c = chosen(sim, who);
    let age = crate::age(sim, who).unwrap_or(30.0);
    Size {
        height_mm: c.height_mm.map(|h| h / height_fraction(role, age).max(0.1)),
        bmi: c.bmi,
    }
}

/// Cuts the scalp hair to the chosen length.
pub(crate) fn scalp(sim: &Sim, who: Ent, hair: &mut [Hair]) {
    let Some(mm) = chosen(sim, who).scalp_mm else {
        return;
    };
    let now = sim.now();
    if let Some(h) = hair.iter_mut().find(|h| h.region == "scalp") {
        h.cut_mm = mm.clamp(0.0, h.max_mm);
        h.cut_at = now;
    }
}

/// Replaces drawn birthmarks and tattoos with the chosen ones.
pub(crate) fn marks(sim: &Sim, c: &Chosen, born: Time, now: Time, marks: &mut Vec<Mark>) {
    if let Some(list) = &c.birthmarks {
        marks.retain(|m| m.kind != MarkKind::Birthmark);
        for p in list {
            let Some(kind) = crate::looks::get::<Birthmark>(sim, p.def) else {
                continue;
            };
            marks.push(Mark {
                kind: MarkKind::Birthmark,
                def: Some(p.def),
                part: p.part.clone(),
                feature: p.feature.clone(),
                size_mm: (kind.size_mm[0] + kind.size_mm[1]) / 2.0,
                at: born,
                colorful: false,
                skill: 1.0,
                lasting: true,
                done: 1.0,
            });
        }
    }
    if let Some(list) = &c.tattoos {
        marks.retain(|m| m.kind != MarkKind::Tattoo);
        // Had done a year ago, or at eighteen if that was less than a year ago: healed either way.
        let adult = Time(born.0 + (18.0 * YEAR_MS) as i64);
        let at = Time((now.0 - YEAR_MS as i64).max(adult.0)).min(now);
        for p in list {
            let Some(m) = crate::looks::get::<Motif>(sim, p.def) else {
                continue;
            };
            marks.push(Mark {
                kind: MarkKind::Tattoo,
                def: Some(p.def),
                part: p.part.clone(),
                feature: p.feature.clone(),
                size_mm: m.size_mm,
                at,
                colorful: m.colorful,
                skill: 0.9,
                lasting: false,
                done: 1.0,
            });
        }
    }
}

/// The choices have been used: the body is set up.
pub(crate) fn done(sim: &Sim, who: Ent) {
    if sim.is_alive(who) {
        who.view(&sim.world).remove(Chosen::id());
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Chosen>("body:Chosen")?;
    Ok(())
}
