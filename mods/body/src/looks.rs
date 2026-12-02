//! What a body looks like beyond its build: skin, eyes, hair (shade, texture, greying, hair loss, cut,
//! style, dye), freckles, moles, birthmarks, tattoos, teeth and gums, and the scalp.
//!
//! Everything here changes the way it does in life, lazily and without ticks: hair greys and thins with age
//! by closed-form curves; dye fades with each hair wash and grows out from the roots as the hair grows
//! (length lives in [`basics`]); a style holds for its hours or until slept on or washed out; freckles darken
//! in summer; birthmarks of infancy grow and fade on their schedules; tattoos heal over weeks and fade over
//! decades; plaque builds between brushings, and gums follow how much plaque they have been living with.
//!
//! The setting's vocabulary is data (`body:HairShade`, `body:EyeShade`, `body:SkinTone` with the shades
//! that go with it, `body:HairCut`, `body:HairStyle`, `body:Birthmark`, `body:Motif`). A person's own look
//! is [`Looks`], invented when they appear (inherited from their parents when born here) unless already set,
//! as a character creator does. The actions that change it are in [`crate::styling`].

use crate::{basics, getter};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::perceive::{OnBody, Percept, Weight};
use worldsim_base::quantity::Level;
use worldsim_base::rich::{Color, Pattern, Rich, Span, Tone};
use worldsim_base::rng::Rng;
use worldsim_base::{calendar, life};
use worldsim_engine::{Ent, Sim, Time};

// ----- vocabulary (data) --------------------------------------------------------------------------------

/// A hair color. `depth` is the colorist's level: 1 black to 10 lightest blonde.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HairShade {
    pub label: String,
    pub color: String,
    pub depth: u8,
    #[serde(default)]
    pub warm: bool,
    /// A color hair only has dyed (pink, blue), not a natural one.
    #[serde(default)]
    pub fashion: bool,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct EyeShade {
    pub label: String,
    pub color: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Weighted {
    pub of: Ent,
    pub weight: f32,
}

/// A skin tone, how common it is, and the natural hair and eye colors that go with it.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SkinTone {
    pub label: String,
    pub color: String,
    pub weight: f32,
    /// Mean tendency to freckle, 0 to 1.
    pub freckling: f32,
    /// Mean number of noticeable moles on an adult.
    pub moles: f32,
    pub hair: Vec<Weighted>,
    pub eyes: Vec<Weighted>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Texture {
    #[default]
    Straight,
    Wavy,
    Curly,
    Coily,
}

impl Texture {
    pub fn word(self) -> &'static str {
        match self {
            Texture::Straight => "straight",
            Texture::Wavy => "wavy",
            Texture::Curly => "curly",
            Texture::Coily => "coily",
        }
    }
}

/// A haircut: the shape hair is cut into, which holds while the hair is between `min_mm` and `max_mm`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HairCut {
    pub label: String,
    pub min_mm: f32,
    pub max_mm: f32,
    /// What it is usually cut to.
    pub typical_mm: f32,
    #[serde(default)]
    pub textures: Vec<Texture>,
    #[serde(default)]
    pub icon: String,
}

/// A way of arranging hair. `hold` styles need a hair accessory that holds; styles lasting under
/// [`DAILY_STYLE_H`] are undone by sleep and by washing the hair.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HairStyle {
    pub label: String,
    pub min_mm: f32,
    #[serde(default)]
    pub hold: bool,
    pub lasts_h: f32,
    #[serde(default)]
    pub textures: Vec<Texture>,
    #[serde(default)]
    pub icon: String,
}

pub const DAILY_STYLE_H: f32 = 48.0;

/// A kind of birthmark: how common, where, how big, and when it fades (most of infancy's do).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Birthmark {
    pub label: String,
    pub color: String,
    pub weight: f32,
    pub size_mm: [f32; 2],
    /// Age in years by which it has faded, in most people.
    #[serde(default)]
    pub fades_by: Option<f32>,
    /// Age in years it keeps growing until.
    #[serde(default)]
    pub grows: Option<f32>,
    /// `(part key, feature)` pairs it is found at.
    pub sites: Vec<(String, String)>,
}

/// A tattoo design.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Motif {
    pub label: String,
    #[serde(default)]
    pub icon: String,
    pub size_mm: f32,
    pub weight: f32,
    #[serde(default)]
    pub colorful: bool,
    pub sites: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DyeKind {
    /// Washes out in a wash or two (chalk, sprays).
    Temporary,
    /// Coats the hair and fades over a dozen or so washes; shows only on light hair.
    Semi,
    /// Lifts a couple of levels and deposits color that lasts; grows out.
    #[default]
    Permanent,
    /// Lifts the natural color by `lift` levels; dark hair goes brassy before it goes blonde.
    Bleach,
}

/// On item kinds: a hair dye.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HairDye {
    pub shade: Ent,
    pub kind: DyeKind,
    #[serde(default)]
    pub lift: u8,
}

/// On item kinds: something worn in the hair. `holds` keeps a style up (ties, pins, clips); `shows` is
/// noticed by others (a scrunchie or headband, not a plain tie under the hair).
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct HairAccessory {
    #[serde(default)]
    pub holds: bool,
    #[serde(default)]
    pub shows: bool,
}

/// An accessory in someone's hair. The item is `(base:In, by)`.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct InHair {
    pub by: Ent,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Toothbrush;

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Hairbrush;

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct TattooKit;

// ----- a person's look -----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LossPattern {
    /// From the temples and crown (androgenetic, mostly seminal anatomy).
    #[default]
    Crown,
    /// Diffuse thinning over the top.
    Diffuse,
}

/// A style as done, and when.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Styled {
    pub style: Ent,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    /// Slept on since (a daily style is then a mess).
    #[serde(default)]
    pub slept: bool,
}

/// Hair dye on the hair: the shade it came out as (`depth` achieved), when, and how many washes since.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Dye {
    pub shade: Ent,
    pub kind: DyeKind,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    pub depth: u8,
    /// The depth of the hair it went on.
    #[serde(default)]
    pub over: u8,
    #[serde(default)]
    pub washes: u16,
    /// Came out warmer than meant: lifted from darker hair than the dye could manage.
    #[serde(default)]
    pub brassy: bool,
}

/// A stretch of time something lasts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Episode {
    #[serde(with = "calendar::serde_time")]
    pub from: Time,
    #[serde(with = "calendar::serde_time")]
    pub until: Time,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HairLook {
    /// Natural color.
    pub natural: Ent,
    pub texture: Texture,
    /// Age greying starts, and the fraction of hair turning grey per year after.
    pub grey_onset: f32,
    pub grey_rate: f32,
    pub loss: LossPattern,
    /// Age hair loss starts (far beyond a lifetime for people it never happens to), and stages per decade.
    pub loss_onset: f32,
    pub loss_rate: f32,
    /// Patches of alopecia areata, each with its own course.
    #[serde(default)]
    pub patches: Vec<Episode>,
    #[serde(default)]
    pub cut: Option<Ent>,
    #[serde(default)]
    pub style: Option<Styled>,
    #[serde(default)]
    pub dye: Option<Dye>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    #[default]
    Tattoo,
    Birthmark,
    Mole,
}

/// A mark on the skin at a place on the body.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mark {
    pub kind: MarkKind,
    /// The motif (tattoo) or birthmark kind.
    #[serde(default)]
    pub def: Option<Ent>,
    pub part: String,
    pub feature: String,
    pub size_mm: f32,
    /// When it was made, or birth for what one is born with.
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    #[serde(default)]
    pub colorful: bool,
    /// How well a tattoo was done, 0 (a wobbly homemade one) to 1.
    #[serde(default = "one")]
    pub skill: f32,
    /// A birthmark that stays for life though most of its kind fade.
    #[serde(default)]
    pub lasting: bool,
    /// How much of a tattoo is done, 0 to 1: one stopped early is an unfinished outline.
    #[serde(default = "one")]
    pub done: f32,
}

fn one() -> f32 {
    1.0
}

/// Teeth and gums. `plaque` builds between brushings (0 clean to 1); `gums` is inflammation (gingivitis)
/// as of `gums_at`, following the plaque with a time constant of days.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Mouth {
    pub plaque: Level,
    pub gums: f32,
    #[serde(with = "calendar::serde_time")]
    pub gums_at: Time,
    /// Hardened plaque, 0 to 1; only a dentist removes it.
    pub tartar: f32,
    /// Staining, 0 to 1 (coffee, tea, smoking, tartar).
    pub stain: f32,
    pub decayed: u8,
    pub missing: u8,
    pub fillings: u8,
    #[serde(with = "calendar::serde_time")]
    pub brushed_at: Time,
}

/// Dandruff: how prone the scalp is to flaking (0 to 1), and when the hair was last washed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Scalp {
    pub flaking: f32,
    #[serde(with = "calendar::serde_time")]
    pub washed_at: Time,
}

/// How someone keeps their looks, which their routines follow.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Keeps {
    /// The cut they have redone when it grows out.
    #[serde(default)]
    pub cut: Option<Ent>,
    /// How they do their hair most days.
    #[serde(default)]
    pub style: Option<Ent>,
    /// The color they keep their hair dyed.
    #[serde(default)]
    pub dye: Option<Ent>,
    /// Regions they keep shaved.
    #[serde(default)]
    pub shaves: Vec<String>,
    /// Beard length they trim to, mm.
    #[serde(default)]
    pub beard_mm: Option<f32>,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Looks {
    pub skin: Ent,
    /// Left and right iris; they differ only with heterochromia.
    pub eyes: [Ent; 2],
    pub hair: HairLook,
    pub freckling: f32,
    /// Noticeable moles they will have as an adult.
    pub moles: f32,
    #[serde(default)]
    pub marks: Vec<Mark>,
    pub mouth: Mouth,
    pub scalp: Scalp,
    #[serde(default)]
    pub keeps: Keeps,
}

getter!(pub fn looks -> Looks);

/// A component of `e`, if alive and it has one.
pub fn get<T: ComponentId + DataComponent + Clone + ComponentType<flecs_ecs::core::Struct>>(
    sim: &Sim,
    e: Ent,
) -> Option<T> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&T>()
}

pub fn shade(sim: &Sim, e: Ent) -> Option<HairShade> {
    get::<HairShade>(sim, e)
}

/// Every def with a component of type `T`, with its value, in a stable order.
pub fn catalog<T: ComponentId + DataComponent + Clone + ComponentType<flecs_ecs::core::Struct>>(
    sim: &Sim,
) -> Vec<(Ent, T)> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(T::id())
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    let mut out: Vec<(Ent, T)> = out
        .into_iter()
        .filter_map(|e| get::<T>(sim, e).map(|v| (e, v)))
        .collect();
    out.sort_by(|a, b| {
        sim.defs
            .name_of(a.0)
            .unwrap_or("")
            .cmp(sim.defs.name_of(b.0).unwrap_or(""))
    });
    out
}

fn pick_weighted<T>(rng: &mut Rng, items: &[T], weight: impl Fn(&T) -> f32) -> Option<usize> {
    let total: f32 = items.iter().map(&weight).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = rng.unit() as f32 * total;
    for (i, it) in items.iter().enumerate() {
        x -= weight(it);
        if x <= 0.0 {
            return Some(i);
        }
    }
    Some(items.len() - 1)
}

const DAY_MS: i64 = 86_400_000;

fn age_at(sim: &Sim, who: Ent, t: Time) -> f32 {
    crate::age_at(sim, who, t).unwrap_or(30.0) as f32
}

fn years_later(born: Time, years: f32) -> Time {
    Time(born.0 + (years as f64 * 365.2425 * DAY_MS as f64) as i64)
}

// ----- generation ----------------------------------------------------------------------------------------

/// The heritage someone's skin, natural hair and eyes come from: their family's, so that relatives look
/// related, with some drawn on their own.
fn heritage_rng(sim: &Sim, who: Ent, own: &mut Rng) -> Rng {
    let seed = sim
        .world
        .try_cloned::<&worldsim_base::WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let family = who
        .view(&sim.world)
        .try_cloned::<&life::PersonName>()
        .map(|n| n.family)
        .unwrap_or_default();
    if family.is_empty() || own.unit() < 0.25 {
        return Rng::keyed(seed, &[own.next_u64(), 0x5C1]);
    }
    let key = family.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    Rng::keyed(seed, &[key, 0x5C1])
}

/// Draws natural coloring for a skin tone.
fn coloring(sim: &Sim, rng: &mut Rng, skin: Ent) -> (Ent, Ent) {
    let tone = get::<SkinTone>(sim, skin).unwrap_or_default();
    let hair = pick_weighted(rng, &tone.hair, |w| w.weight)
        .map(|i| tone.hair[i].of)
        .unwrap_or_default();
    let eyes = pick_weighted(rng, &tone.eyes, |w| w.weight)
        .map(|i| tone.eyes[i].of)
        .unwrap_or_default();
    (hair, eyes)
}

fn texture_for(rng: &mut Rng, skin_depth: f32) -> Texture {
    // Coily and curly hair are more common the darker the skin tone in this setting's mix.
    let x = rng.unit() as f32;
    let coily = 0.75 * skin_depth.powf(2.0);
    let curly = coily + 0.12 + 0.1 * skin_depth;
    let wavy = curly + 0.3;
    if x < coily {
        Texture::Coily
    } else if x < curly {
        Texture::Curly
    } else if x < wavy {
        Texture::Wavy
    } else {
        Texture::Straight
    }
}

/// How dark a skin tone is among the setting's tones, 0 (lightest) to 1.
fn skin_depth(sim: &Sim, skin: Ent) -> f32 {
    let tones = catalog::<SkinTone>(sim);
    let lum = |c: &str| {
        let v = u32::from_str_radix(c.trim_start_matches('#'), 16).unwrap_or(0x888888);
        let (r, g, b) = ((v >> 16) & 255, (v >> 8) & 255, v & 255);
        (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
    };
    let max = tones
        .iter()
        .map(|(_, t)| lum(&t.color))
        .fold(0.0f32, f32::max);
    let min = tones
        .iter()
        .map(|(_, t)| lum(&t.color))
        .fold(1.0f32, f32::min);
    let me = get::<SkinTone>(sim, skin)
        .map(|t| lum(&t.color))
        .unwrap_or(max);
    if max <= min {
        0.0
    } else {
        (max - me) / (max - min)
    }
}

/// Invents a look for `who`: from their parents if given, else from their family's heritage.
pub fn generate(sim: &Sim, who: Ent, parents: &[Ent]) -> Option<Looks> {
    let born = life::born(sim, who)?;
    let now = sim.now();
    let mut rng = crate::person_rng(sim, who, 11);
    let chosen = crate::chosen::chosen(sim, who);
    let uterine = crate::role(sim, who) != Some(crate::Reproductive::Seminal);
    let parent_looks: Vec<Looks> = parents.iter().filter_map(|p| looks(sim, *p)).collect();
    let tones = catalog::<SkinTone>(sim);
    let (skin, hair_natural, eye) = if let [a, rest @ ..] = parent_looks.as_slice() {
        let b = rest.first().unwrap_or(a);
        let from = |r: &mut Rng| if r.unit() < 0.5 { a } else { b };
        let skin = from(&mut rng).skin;
        let hair = from(&mut rng).hair.natural;
        let eye = from(&mut rng).eyes[0];
        (skin, hair, eye)
    } else {
        let mut h = heritage_rng(sim, who, &mut rng);
        let skin = pick_weighted(&mut h, &tones, |t| t.1.weight)
            .map(|i| tones[i].0)
            .unwrap_or_default();
        let skin = chosen.skin.unwrap_or(skin);
        let (hair, eye) = coloring(sim, &mut rng, skin);
        (skin, hair, eye)
    };
    let skin = chosen.skin.unwrap_or(skin);
    let hair_natural = chosen.hair.unwrap_or(hair_natural);
    let eye = chosen.eyes.map_or(eye, |e| e[0]);
    let tone = get::<SkinTone>(sim, skin).unwrap_or_default();
    let depth = skin_depth(sim, skin);
    let eye2 = if rng.unit() < 0.006 {
        coloring(sim, &mut rng, skin).1
    } else {
        eye
    };
    let eye2 = chosen.eyes.map_or(eye2, |e| e[1]);
    let texture = match parent_looks.first() {
        Some(p) if rng.unit() < 0.7 => p.hair.texture,
        _ => texture_for(&mut rng, depth),
    };
    let texture = chosen.texture.unwrap_or(texture);
    let grey_onset = (34.0 + 6.0 * rng.normal() as f32).clamp(18.0, 60.0);
    let grey_rate = (0.035 + 0.012 * rng.normal() as f32).clamp(0.01, 0.08);
    let (loss, loss_onset, loss_rate) = if uterine {
        if rng.unit() < 0.35 {
            (
                LossPattern::Diffuse,
                (52.0 + 9.0 * rng.normal() as f32).max(30.0),
                0.4 + 0.3 * rng.unit() as f32,
            )
        } else {
            (LossPattern::Diffuse, 500.0, 0.0)
        }
    } else if rng.unit() < 0.8 {
        (
            LossPattern::Crown,
            (30.0 + 9.0 * rng.normal() as f32).max(17.0),
            0.6 + 1.4 * rng.unit() as f32,
        )
    } else {
        (LossPattern::Crown, 500.0, 0.0)
    };
    let mut patches = Vec::new();
    if rng.unit() < 0.02 {
        let mut at = 5.0 + rng.unit() as f32 * 50.0;
        for _ in 0..(1 + rng.below(3)) {
            let months = 3.0 + rng.unit() as f32 * 12.0;
            patches.push(Episode {
                from: years_later(born, at),
                until: years_later(born, at + months / 12.0),
            });
            at += months / 12.0 + 1.0 + rng.unit() as f32 * 10.0;
        }
    }
    let freckling = (tone.freckling * (0.4 + 1.2 * rng.unit() as f32)
        + if get::<HairShade>(sim, hair_natural).is_some_and(|s| s.warm) {
            0.3
        } else {
            0.0
        })
    .clamp(0.0, 1.0);
    let freckling = chosen.freckling.unwrap_or(freckling);
    let moles = (tone.moles * (0.3 + 1.4 * rng.unit() as f32)).max(0.0);
    let mut marks = Vec::new();
    for (bm, kind) in catalog::<Birthmark>(sim) {
        if rng.unit() as f32 >= kind.weight {
            continue;
        }
        let Some(site) = rng.pick(&kind.sites).cloned() else {
            continue;
        };
        let size = kind.size_mm[0] + rng.unit() as f32 * (kind.size_mm[1] - kind.size_mm[0]);
        marks.push(Mark {
            kind: MarkKind::Birthmark,
            def: Some(bm),
            part: site.0,
            feature: site.1,
            size_mm: size,
            at: born,
            colorful: false,
            skill: 1.0,
            lasting: rng.unit() < 0.1,
            done: 1.0,
        });
    }
    if rng.unit() < 0.08 {
        marks.push(Mark {
            kind: MarkKind::Mole,
            def: None,
            part: "head".into(),
            feature: "face".into(),
            size_mm: 3.0 + rng.unit() as f32 * 3.0,
            at: years_later(born, 4.0 + rng.unit() as f32 * 20.0),
            colorful: false,
            skill: 1.0,
            lasting: false,
            done: 1.0,
        });
    }
    let age = age_at(sim, who, now);
    // Tattoos already had, for adults: about a third, more among the young.
    if age >= 18.0 {
        let p = if age < 45.0 { 0.35 } else { 0.18 };
        if rng.unit() < p {
            let motifs = catalog::<Motif>(sim);
            let n = 1 + (rng.unit() * rng.unit() * 4.0) as usize;
            for _ in 0..n {
                let Some(i) = pick_weighted(&mut rng, &motifs, |m| m.1.weight) else {
                    break;
                };
                let (motif, m) = &motifs[i];
                let Some(site) = rng.pick(&m.sites).cloned() else {
                    continue;
                };
                if marks
                    .iter()
                    .any(|x| x.part == site.0 && x.feature == site.1)
                {
                    continue;
                }
                let got = 18.0 + rng.unit() as f32 * (age - 18.0);
                marks.push(Mark {
                    kind: MarkKind::Tattoo,
                    def: Some(*motif),
                    part: site.0,
                    feature: site.1,
                    size_mm: m.size_mm * (0.7 + 0.6 * rng.unit() as f32),
                    at: years_later(born, got),
                    colorful: m.colorful && rng.unit() < 0.7,
                    skill: if rng.unit() < 0.1 {
                        0.25
                    } else {
                        0.7 + 0.3 * rng.unit() as f32
                    },
                    lasting: false,
                    done: 1.0,
                });
            }
        }
    }
    crate::chosen::marks(sim, &chosen, born, now, &mut marks);
    let scalp_mm = basics::hair_length(sim, who, "scalp");
    let cuts = catalog::<HairCut>(sim);
    let fits_cut = |c: &HairCut| {
        scalp_mm >= c.min_mm
            && scalp_mm <= c.max_mm
            && (c.textures.is_empty() || c.textures.contains(&texture))
    };
    let cut = {
        let ok: Vec<_> = cuts.iter().filter(|(_, c)| fits_cut(c)).collect();
        rng.pick(&ok).map(|(e, _)| *e)
    };
    let cut = chosen.cut.or(cut);
    let styles = catalog::<HairStyle>(sim);
    let style_ok = |s: &HairStyle| {
        scalp_mm >= s.min_mm && (s.textures.is_empty() || s.textures.contains(&texture))
    };
    let usual_style = {
        let ok: Vec<_> = styles
            .iter()
            .filter(|(_, s)| style_ok(s) && (s.lasts_h < 100.0 || rng.unit() < 0.3))
            .collect();
        let loose = styles
            .iter()
            .find(|(_, s)| s.min_mm == 0.0)
            .map(|(e, _)| *e);
        if rng.unit() < 0.45 || ok.is_empty() {
            loose
        } else {
            rng.pick(&ok).map(|(e, _)| *e)
        }
    };
    let usual_style = chosen.style.or(usual_style);
    let natural_depth = get::<HairShade>(sim, hair_natural)
        .map(|s| s.depth)
        .unwrap_or(4);
    let greying_now = grey_fraction(age, grey_onset, grey_rate);
    let dye_keep = if age >= 15.0 {
        let p = if uterine { 0.18 } else { 0.03 } + if greying_now > 0.3 { 0.3 } else { 0.0 };
        if rng.unit() < p {
            let shades = catalog::<HairShade>(sim);
            let natural: Vec<_> = shades
                .iter()
                .filter(|(_, s)| !s.fashion && (s.depth as i32 - natural_depth as i32).abs() <= 2)
                .collect();
            let fashion: Vec<_> = shades.iter().filter(|(_, s)| s.fashion).collect();
            let pool = if age < 35.0 && rng.unit() < 0.25 {
                fashion
            } else {
                natural
            };
            rng.pick(&pool).map(|(e, _)| *e)
        } else {
            None
        }
    } else {
        None
    };
    let dye_keep = chosen.dye.map_or(dye_keep, |d| d.shade);
    let dye = dye_keep.and_then(|s| {
        let sh = get::<HairShade>(sim, s)?;
        let days = 3.0 + rng.unit() * 60.0;
        Some(Dye {
            shade: s,
            kind: if sh.fashion {
                DyeKind::Semi
            } else {
                DyeKind::Permanent
            },
            at: Time(now.0 - (days * DAY_MS as f64) as i64),
            depth: sh.depth,
            over: natural_depth,
            washes: (days / 2.5) as u16,
            brassy: false,
        })
    });
    let shaves: Vec<String> = ["face", "legs", "armpits", "pubic", "chest", "scalp"]
        .into_iter()
        .filter(|r| {
            basics::hair(sim, who, r).is_some_and(|h| h.cut_mm < 2.0)
                && basics::grows_hair(sim, who, r)
        })
        .map(String::from)
        .collect();
    let beard_mm = basics::hair(sim, who, "face")
        .filter(|h| h.cut_mm >= 2.0 && basics::grows_hair(sim, who, "face"))
        .map(|h| h.cut_mm);
    let brushes = (0.75 + 0.2 * rng.normal()).clamp(0.1, 1.0) as f32;
    let plaque = (1.0 - brushes) * 0.6;
    let gum = (plaque * 1.2 + 0.1 * rng.normal() as f32).clamp(0.0, 1.0);
    let adult_years = (age - 12.0).max(0.0);
    let decay_p = (1.0 - brushes) * 0.06 * adult_years.min(40.0);
    let decayed = (decay_p * rng.unit() as f32 * 0.4).round() as u8;
    let fillings = (adult_years * 0.12 * (0.3 + rng.unit() as f32)).round() as u8;
    let missing = if age > 40.0 {
        ((age - 40.0) / 12.0 * rng.unit() as f32 * (1.5 - brushes)).round() as u8
    } else {
        0
    };
    let flaking = (0.25 * rng.normal().abs() as f32).min(1.0);
    Some(Looks {
        skin,
        eyes: [eye, eye2],
        hair: HairLook {
            natural: hair_natural,
            texture,
            grey_onset,
            grey_rate,
            loss,
            loss_onset,
            loss_rate,
            patches,
            cut,
            style: usual_style
                .filter(|_| rng.unit() < 0.7 || chosen.style.is_some())
                .map(|s| Styled {
                    style: s,
                    at: Time(now.0 - (rng.unit() * 6.0 * 3_600_000.0) as i64),
                    slept: false,
                }),
            dye,
        },
        freckling,
        moles,
        marks,
        mouth: Mouth {
            plaque: Level::new(plaque as f64, PLAQUE_PER_HOUR, now, 0.0, 1.0),
            gums: gum,
            gums_at: now,
            tartar: ((1.0 - brushes) * adult_years / 30.0).clamp(0.0, 1.0),
            stain: (0.2 * rng.unit() as f32 + adult_years / 120.0).clamp(0.0, 1.0),
            decayed,
            missing,
            fillings,
            brushed_at: Time(now.0 - (rng.unit() * 14.0 * 3_600_000.0) as i64),
        },
        scalp: Scalp {
            flaking,
            washed_at: Time(now.0 - (rng.unit() * 2.0 * DAY_MS as f64) as i64),
        },
        keeps: Keeps {
            cut,
            style: usual_style,
            dye: dye_keep,
            shaves,
            beard_mm,
        },
    })
}

/// Gives `who` a look if they have none: from their parents if born here, else invented.
pub fn setup(sim: &mut Sim, who: Ent, parents: &[Ent]) {
    if looks(sim, who).is_some() {
        return;
    }
    let Some(l) = generate(sim, who, parents) else {
        return;
    };
    let held_up = l
        .hair
        .style
        .and_then(|s| get::<HairStyle>(sim, s.style))
        .is_some_and(|s| s.hold);
    who.view(&sim.world).set(l);
    // Whoever wears their hair up has something holding it.
    if held_up && let Some(kind) = sim.def("body:item/hair_tie") {
        let tie: Ent = sim.world.entity().is_a(kind.0).into();
        tie.view(&sim.world).add(Invented::id());
        tie.view(&sim.world).set(InHair { by: who });
        worldsim_base::space::put_in(sim, tie, who);
    }
}

/// Things invented along with a person's look, forgotten with them when they are folded back into a
/// population.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Invented;

fn forget(sim: &mut Sim, who: Ent) {
    for a in accessories(sim, who) {
        if a.view(&sim.world).has(Invented::id()) {
            sim.delete(a);
        }
    }
}

// ----- change over time ----------------------------------------------------------------------------------

/// Plaque builds to its worst in about two days without brushing.
pub const PLAQUE_PER_HOUR: f64 = 1.0 / 48.0;
const GUM_DAYS: f64 = 5.0;

pub fn grey_fraction(age: f32, onset: f32, rate: f32) -> f32 {
    ((age - onset) * rate).clamp(0.0, 1.0)
}

/// Hair loss stage now: 0 none to 7 (crown) or 3 (diffuse).
pub fn loss_stage(h: &HairLook, age: f32) -> f32 {
    let max = match h.loss {
        LossPattern::Crown => 7.0,
        LossPattern::Diffuse => 3.0,
    };
    ((age - h.loss_onset) / 10.0 * h.loss_rate).clamp(0.0, max)
}

/// Gum inflammation now: relaxed from its last value towards what the mean plaque since implies.
pub fn gums_now(m: &Mouth, now: Time) -> f32 {
    let dt_h = ((now.0 - m.gums_at.0) as f64 / 3_600_000.0).max(0.0);
    if dt_h <= 0.0 {
        return m.gums;
    }
    let p0 = m.plaque.at(m.gums_at);
    let p1 = m.plaque.at(now);
    let mean = (p0 + p1) / 2.0;
    let target = ((mean - 0.25) / 0.6).clamp(0.0, 1.0) + 0.2 * m.tartar as f64;
    let k = (-(dt_h / 24.0) / GUM_DAYS).exp();
    (target + (m.gums as f64 - target) * k).clamp(0.0, 1.0) as f32
}

/// Brushing: most plaque gone, gums brought up to date, and perhaps a new cavity from what was lived with.
pub(crate) fn brushed(sim: &mut Sim, who: Ent, thoroughness: f64) {
    let Some(mut l) = looks(sim, who) else { return };
    let now = sim.now();
    let m = &mut l.mouth;
    m.gums = gums_now(m, now);
    m.gums_at = now;
    let before = m.plaque.at(now);
    let days = ((now.0 - m.brushed_at.0) as f64 / DAY_MS as f64).max(0.0);
    // About one new cavity per 15 years of mediocre brushing; more with worse.
    let risk = (before * days / 365.0 / 6.0).min(0.5);
    let mut rng = crate::person_rng(sim, who, 0x700 + (now.0 as u64 / 3_600_000));
    if rng.unit() < risk {
        m.decayed = m.decayed.saturating_add(1);
    }
    m.tartar = (m.tartar + (before as f32 - 0.6).max(0.0) * days as f32 * 0.002).min(1.0);
    m.plaque.add(now, -before * thoroughness);
    m.brushed_at = now;
    who.view(&sim.world).set(l);
}

/// The hair was washed: daily styles come down, dye loses a wash's worth, the scalp is clean.
pub(crate) fn hair_washed(sim: &mut Sim, who: Ent) -> Vec<Ent> {
    let Some(mut l) = looks(sim, who) else {
        return Vec::new();
    };
    let now = sim.now();
    l.scalp.washed_at = now;
    if let Some(d) = l.hair.dye.as_mut() {
        d.washes = d.washes.saturating_add(1);
    }
    if dye_strength(&l.hair) <= 0.03 {
        l.hair.dye = None;
    }
    let mut freed = Vec::new();
    if let Some(s) = l.hair.style
        && get::<HairStyle>(sim, s.style).is_some_and(|x| x.lasts_h < DAILY_STYLE_H)
    {
        l.hair.style = None;
        freed = accessories(sim, who);
    }
    who.view(&sim.world).set(l);
    freed
}

/// Slept on: a daily style is now a mess.
pub(crate) fn slept(sim: &mut Sim, who: Ent) {
    let Some(mut l) = looks(sim, who) else { return };
    if let Some(s) = l.hair.style.as_mut()
        && get::<HairStyle>(sim, s.style).is_some_and(|x| x.lasts_h < DAILY_STYLE_H)
    {
        s.slept = true;
        who.view(&sim.world).set(l);
    }
}

/// How much of a dye's color is left, 0 to 1.
pub fn dye_strength(h: &HairLook) -> f32 {
    let Some(d) = h.dye else { return 0.0 };
    let half = match d.kind {
        DyeKind::Temporary => 0.7,
        DyeKind::Semi => 9.0,
        DyeKind::Permanent => 70.0,
        DyeKind::Bleach => return 1.0,
    };
    0.5f32.powf(d.washes as f32 / half)
}

/// The accessories in `who`'s hair.
pub fn accessories(sim: &Sim, who: Ent) -> Vec<Ent> {
    worldsim_base::space::contents(sim, who)
        .into_iter()
        .filter(|e| get::<InHair>(sim, *e).is_some_and(|h| h.by == who))
        .collect()
}

/// Lengths of hair on the scalp now: what has grown since the dye (natural color), and the dyed length
/// beyond it. `None` when not dyed or the dye has grown or been cut out.
pub fn dyed_lengths(sim: &Sim, who: Ent, h: &HairLook) -> Option<(f32, f32)> {
    let d = h.dye?;
    let len = basics::hair_length(sim, who, "scalp");
    let roots = basics::grown_since(sim, who, "scalp", d.at).min(len);
    let dyed = len - roots;
    (dyed > 3.0).then_some((roots, dyed))
}

// ----- how it reads ----------------------------------------------------------------------------------------

/// `words` with the first `color_word` in it in `color`, or all of it if it does not name it.
fn colored(words: &str, color_word: &str, color: impl Into<Color>) -> Rich {
    let color = color.into();
    let paint = |t: &str| -> Rich { Span::new().text(t.to_string()).color(color.clone()).into() };
    match words.find(color_word).filter(|_| !color_word.is_empty()) {
        Some(i) => Rich::seq([
            Rich::text(&words[..i]),
            paint(color_word),
            Rich::text(&words[i + color_word.len()..]),
        ]),
        None => paint(words),
    }
}

/// A length of scalp hair in words: "shoulder-length".
pub fn length_words(mm: f32) -> &'static str {
    match mm {
        x if x < 2.0 => "shaved",
        x if x < 15.0 => "cropped",
        x if x < 70.0 => "short",
        x if x < 150.0 => "chin-length",
        x if x < 300.0 => "shoulder-length",
        x if x < 550.0 => "long",
        _ => "very long",
    }
}

fn grey_words(g: f32) -> Option<&'static str> {
    match g {
        x if x < 0.04 => None,
        x if x < 0.15 => Some("a few grey hairs"),
        x if x < 0.45 => Some("greying"),
        x if x < 0.75 => Some("salt-and-pepper"),
        x if x < 0.97 => Some("grey"),
        _ => Some("white"),
    }
}

fn loss_words(h: &HairLook, stage: f32) -> Option<&'static str> {
    match h.loss {
        LossPattern::Crown => match stage {
            x if x < 1.5 => None,
            x if x < 2.5 => Some("a slightly receding hairline"),
            x if x < 3.5 => Some("a receding hairline"),
            x if x < 4.5 => Some("thinning on top"),
            x if x < 5.5 => Some("balding"),
            x if x < 6.5 => Some("bald on top"),
            _ => Some("bald but for the sides and back"),
        },
        LossPattern::Diffuse => match stage {
            x if x < 0.8 => None,
            x if x < 1.8 => Some("slightly thinning on top"),
            x if x < 2.6 => Some("thinning on top"),
            _ => Some("very thin on top"),
        },
    }
}

/// What grey hair looks like, and white.
const GREY_HAIR: &str = "#b9b7b3";
const WHITE_HAIR: &str = "#e4e2dc";

/// Hair color as it reads: words, its color (dye, faded as it has, with the roots grown out under it, or
/// natural flecked with grey), and a dye washed out to a tint over the hair beneath.
struct HairColor {
    words: String,
    color: Color,
    tint: Option<String>,
}

/// Natural hair with a `grey` fraction of grey strands, as its color.
fn natural_color(natural: &HairShade, grey: f32) -> Color {
    match grey {
        g if g >= 0.97 => Color::from(WHITE_HAIR),
        g if g >= 0.15 => Color::mixed(
            Pattern::Flecked,
            [(natural.color.clone(), 1.0 - g), (GREY_HAIR.to_string(), g)],
        ),
        _ => Color::from(&natural.color),
    }
}

/// Roots grown out under a dye as one names them, and their color: grey once most of what grows is.
fn roots_shade(natural: &HairShade, grey: f32) -> (String, String) {
    if grey > 0.45 {
        ("grey".into(), GREY_HAIR.into())
    } else {
        (natural.label.clone(), natural.color.clone())
    }
}

/// `roots_seen`: whether the roots grown out under a dye are noticed, so that they are in its color.
fn color_now(sim: &Sim, who: Ent, h: &HairLook, age: f32, roots_seen: bool) -> HairColor {
    let natural = get::<HairShade>(sim, h.natural).unwrap_or_default();
    let grey = grey_fraction(age, h.grey_onset, h.grey_rate);
    if let (Some(d), Some((roots, dyed))) = (h.dye, dyed_lengths(sim, who, h)) {
        let banded = |dye: &str| {
            let roots = if roots_seen { roots } else { 0.0 };
            Color::mixed(
                Pattern::Banded,
                [
                    (roots_shade(&natural, grey).1, roots),
                    (dye.to_string(), dyed),
                ],
            )
        };
        let sh = get::<HairShade>(sim, d.shade).unwrap_or_default();
        let strength = dye_strength(h);
        // A fashion shade over hair darker than it barely shows: a tint.
        let under = if d.over > 0 { d.over } else { natural.depth };
        let shows_on = if sh.fashion && under + 1 < sh.depth && d.kind != DyeKind::Bleach {
            0.35
        } else {
            1.0
        };
        let s = strength * shows_on;
        let mut label = if d.brassy {
            if d.depth <= 6 {
                "brassy orange".to_string()
            } else {
                "yellowish blonde".to_string()
            }
        } else {
            sh.label.clone()
        };
        if s < 0.25 {
            let beneath = if under > natural.depth + 1 {
                "bleached".to_string()
            } else {
                natural.label.clone()
            };
            return HairColor {
                words: beneath,
                color: banded(&sh.color),
                tint: Some(format!("a washed-out {label} tint")),
            };
        }
        if s < 0.55 {
            label = format!("faded {label}");
        }
        return HairColor {
            words: label,
            color: banded(&sh.color),
            tint: None,
        };
    }
    let label = match grey {
        g if g >= 0.45 => grey_words(g).unwrap_or_default().to_string(),
        g if g >= 0.15 => format!("greying {}", natural.label),
        _ => natural.label.clone(),
    };
    HairColor {
        words: label,
        color: natural_color(&natural, grey),
        tint: None,
    }
}

/// The hair on someone's head in words: "shoulder-length wavy auburn hair in a ponytail".
pub fn hair_phrase(sim: &Sim, who: Ent, l: &Looks) -> String {
    let age = age_at(sim, who, sim.now());
    let h = &l.hair;
    let len = basics::hair_length(sim, who, "scalp");
    let stage = loss_stage(h, age);
    if len < 2.0 {
        return "a shaved head".into();
    }
    if h.loss == LossPattern::Crown && stage >= 6.5 {
        return "a bald head with hair at the sides".into();
    }
    let HairColor {
        words: color, tint, ..
    } = color_now(sim, who, h, age, false);
    let mut s = String::new();
    let cut = h
        .cut
        .and_then(|c| get::<HairCut>(sim, c))
        .filter(|c| len >= c.min_mm * 0.8);
    s.push_str(&format!(
        "{} {} {color} hair",
        length_words(len),
        h.texture.word()
    ));
    if let Some(t) = tint {
        s.push_str(&format!(" with {t}"));
    }
    match &cut {
        Some(c) if len <= c.max_mm => s.push_str(&format!(", a {}", c.label)),
        Some(c) if len <= c.max_mm * 1.8 => s.push_str(&format!(", a grown-out {}", c.label)),
        _ => {}
    }
    if let Some(st) = h.style
        && let Some(style) = get::<HairStyle>(sim, st.style)
        && style.min_mm > 0.0
        && len >= style.min_mm * 0.9
    {
        let hours = (sim.now().0 - st.at.0) as f32 / 3_600_000.0;
        let messy = st.slept || (style.lasts_h > 0.0 && hours > style.lasts_h);
        s.push_str(&format!(", {}", style.label));
        if messy {
            s.push_str(", coming loose");
        }
    }
    s
}

fn freckle_words(sim: &Sim, who: Ent, l: &Looks) -> Option<&'static str> {
    let age = age_at(sim, who, sim.now());
    let civil = calendar::to_civil(sim.now());
    // Freckles darken with summer sun and fade over winter.
    let season =
        0.75 + 0.25 * ((civil.month as f32 - 1.0 - 3.5) / 6.0 * std::f32::consts::PI).sin();
    let by_age = (age / 6.0).clamp(0.0, 1.0) * if age > 45.0 { 0.7 } else { 1.0 };
    match l.freckling * season * by_age {
        x if x < 0.12 => None,
        x if x < 0.3 => Some("a few freckles"),
        x if x < 0.55 => Some("freckles"),
        _ => Some("lots of freckles"),
    }
}

fn eye_shade(sim: &Sim, who: Ent, e: Ent) -> EyeShade {
    let age = age_at(sim, who, sim.now());
    let shade = get::<EyeShade>(sim, e).unwrap_or_default();
    let dark = shade.label.contains("brown");
    if age < 0.75
        && !dark
        && let Some(n) = sim
            .def("body:eyes/newborn")
            .and_then(|n| get::<EyeShade>(sim, n))
    {
        return n;
    }
    shade
}

/// Eyes in words, each color in its color: "green eyes", or each eye's color with heterochromia.
fn eyes_rich(sim: &Sim, who: Ent, l: &Looks) -> (Rich, String) {
    let a = eye_shade(sim, who, l.eyes[0]);
    let b = eye_shade(sim, who, l.eyes[1]);
    if a == b {
        let words = format!("{} eyes", a.label);
        (colored(&words, &a.label, &a.color), words)
    } else {
        let words = format!("one {} eye and one {}", a.label, b.label);
        (
            Rich::seq([
                Rich::text("one "),
                colored(&a.label, &a.label, &a.color),
                Rich::text(" eye and one "),
                colored(&b.label, &b.label, &b.color),
            ]),
            words,
        )
    }
}

fn part_words(part: &str) -> String {
    let (side, rest) = if let Some(r) = part.strip_prefix("left_") {
        ("left ", r)
    } else if let Some(r) = part.strip_prefix("right_") {
        ("right ", r)
    } else {
        ("", part)
    };
    format!("{side}{}", rest.replace('_', " "))
}

/// Where on the body, as one would say it: "left wrist", "lower back", "face".
pub fn site_words(part: &str, feature: &str) -> String {
    let side = if part.starts_with("left_") {
        "left "
    } else if part.starts_with("right_") {
        "right "
    } else {
        ""
    };
    match feature {
        "" => part_words(part),
        "wrist" | "elbow" | "ankle" | "calf" | "shin" | "knee" | "bicep" | "palm" | "fingers"
        | "toes" | "heel" => format!("{side}{}", feature.replace('_', " ")),
        "upper_thigh" | "inner_thigh" => format!("{side}{}", feature.replace('_', " ")),
        "top" | "point" => format!("{side}shoulder"),
        f => f.replace('_', " "),
    }
}

/// A mark as it reads now, or `None` once faded away.
fn mark_words(sim: &Sim, who: Ent, m: &Mark) -> Option<(String, String, Tone)> {
    let now = sim.now();
    let age = age_at(sim, who, now);
    let where_ = site_words(&m.part, &m.feature);
    match m.kind {
        MarkKind::Tattoo => {
            let motif = m.def.and_then(|d| get::<Motif>(sim, d)).unwrap_or_default();
            let days = (now.0 - m.at.0) as f32 / DAY_MS as f32;
            let years = days / 365.25;
            let size = match m.size_mm {
                x if x < 30.0 => "tiny ",
                x if x < 60.0 => "small ",
                x if x < 140.0 => "",
                _ => "large ",
            };
            let mut words = format!("{size}{} tattoo", motif.label);
            if m.colorful {
                words = format!("{size}colorful {} tattoo", motif.label);
            }
            if m.skill < 0.45 {
                words = format!("wobbly homemade {words}");
            }
            if m.done < 1.0 {
                words = format!("unfinished {words}, only partly inked");
            }
            let (state, tone) = if days < 3.0 {
                ("fresh and raw, ", Tone::Warn)
            } else if days < 28.0 {
                ("healing, ", Tone::Dim)
            } else if years > (if m.colorful { 12.0 } else { 20.0 }) {
                ("faded ", Tone::Dim)
            } else {
                ("", Tone::Accent)
            };
            Some((
                with_article(&format!("{state}{words} on the {where_}")),
                motif.icon,
                tone,
            ))
        }
        MarkKind::Birthmark => {
            let kind = m
                .def
                .and_then(|d| get::<Birthmark>(sim, d))
                .unwrap_or_default();
            if let Some(f) = kind.fades_by
                && !m.lasting
                && age > f
            {
                return None;
            }
            let grown = match kind.grows {
                Some(g) if age < g => 0.4 + 0.6 * age / g,
                _ => 1.0,
            };
            let faded = match kind.fades_by {
                Some(f) if !m.lasting => {
                    let from = kind.grows.unwrap_or(0.0);
                    1.0 - ((age - from) / (f - from)).clamp(0.0, 0.85)
                }
                _ => 1.0,
            };
            let size = m.size_mm * grown;
            let adj = match (size, faded) {
                (_, f) if f < 0.4 => "faint ",
                (s, _) if s < 15.0 => "small ",
                (s, _) if s > 50.0 => "large ",
                _ => "",
            };
            Some((
                with_article(&format!("{adj}{} on the {where_}", kind.label)),
                "mdi:circle-medium".into(),
                Tone::Dim,
            ))
        }
        MarkKind::Mole => {
            if m.at > now {
                return None;
            }
            let what = if m.part == "head" && m.feature == "face" {
                "a beauty mark"
            } else {
                "a mole"
            };
            Some((
                format!("{what} on the {where_}"),
                "mdi:circle-small".into(),
                Tone::Dim,
            ))
        }
    }
}

fn spot(part: &str, feature: &str) -> OnBody {
    OnBody {
        part: part.to_string(),
        feature: feature.to_string(),
        layer: 0,
    }
}

/// How the observer sees `seen`'s look, past what covers them (`visible(part, feature)` is how much is in
/// view, `near` whether close enough for small things). Adds facts where they are on the body, and returns
/// the phrases the description opens with (hair, eyes, skin).
pub fn view(
    sim: &Sim,
    seen: Ent,
    self_view: bool,
    near: bool,
    visible: &dyn Fn(&str, Option<&str>) -> f32,
    p: &mut Percept,
) -> Vec<String> {
    let Some(l) = looks(sim, seen) else {
        return Vec::new();
    };
    let now = sim.now();
    let age = age_at(sim, seen, now);
    let mut opening = Vec::new();
    let shows =
        |part: &str, feature: Option<&str>, need: f32| self_view || visible(part, feature) > need;
    // Others take in how someone looks at a glance; one's own looks are known, not noticed.
    let looks_weight = if self_view {
        Weight::Detail
    } else {
        Weight::Glance
    };

    // Hair: what shows of it with a hat or hood on is the hair below it.
    if shows("head", Some("scalp"), 0.4) || basics::hair_length(sim, seen, "scalp") > 150.0 {
        let words = hair_phrase(sim, seen, &l);
        let roots = dyed_lengths(sim, seen, &l.hair)
            .map(|(roots, _)| roots)
            .filter(|roots| *roots >= 6.0 && (near || self_view || *roots >= 20.0));
        let HairColor {
            words: color,
            color: shade,
            ..
        } = color_now(sim, seen, &l.hair, age, roots.is_some());
        let mut value = vec![colored(&words, &color, shade)];
        if let Some(roots) = roots {
            let natural = get::<HairShade>(sim, l.hair.natural).unwrap_or_default();
            let grey = grey_fraction(age, l.hair.grey_onset, l.hair.grey_rate);
            let (root_color, _) = roots_shade(&natural, grey);
            let cm = (roots / 10.0).round().max(1.0);
            value.push(Rich::text(", with "));
            value.push(
                Span::new()
                    .text(format!("{cm:.0} cm of {root_color} roots"))
                    .tone(Tone::Dim)
                    .into(),
            );
        }
        let stage = loss_stage(&l.hair, age);
        if let Some(w) = loss_words(&l.hair, stage) {
            value.push(Rich::text(format!("; {w}")));
        }
        p.on_body_as(
            "body:hair",
            "",
            Rich::seq(value),
            spot("head", "scalp"),
            looks_weight,
        );
        opening.push(words);
    }
    if l.hair
        .patches
        .iter()
        .any(|e| now >= e.from && now < e.until)
        && shows("head", Some("scalp"), 0.4)
    {
        p.on_body(
            "body:hair_patches",
            "",
            Span::new()
                .text("round bald patches in the hair")
                .tone(Tone::Warn),
            spot("head", "scalp"),
        );
    }
    let hours_unwashed = (now.0 - l.scalp.washed_at.0) as f32 / 3_600_000.0;
    let flakes = l.scalp.flaking * (hours_unwashed / 72.0).clamp(0.0, 1.5);
    if flakes > 0.25 && (near || self_view) && shows("head", Some("scalp"), 0.4) {
        p.on_body(
            "body:dandruff",
            "",
            if self_view {
                "your scalp is itchy and flaking"
            } else {
                "dandruff"
            },
            spot("head", "scalp"),
        );
    }

    let face = shows("head", Some("face"), 0.3);
    if face && (near || self_view) {
        let (rich, words) = eyes_rich(sim, seen, &l);
        p.on_body_as("body:eyes", "", rich, spot("head", "eyes"), looks_weight);
        opening.push(words);
    }
    let tone = get::<SkinTone>(sim, l.skin).unwrap_or_default();
    let freckles = freckle_words(sim, seen, &l).filter(|_| face && (near || self_view));
    let skin_words = match freckles {
        Some(f) => format!("{} skin with {f}", tone.label),
        None => format!("{} skin", tone.label),
    };
    p.detail(
        "body:skin",
        "skin",
        colored(&skin_words, &tone.label, &tone.color),
    );
    opening.push(skin_words);
    if let Some(f) = freckles {
        p.on_body_as("body:freckles", "", f, spot("head", "face"), looks_weight);
    }
    if age >= 6.0 && (near || self_view) {
        let n = l.moles * (age / 30.0).clamp(0.0, 1.0) * if age > 65.0 { 0.8 } else { 1.0 };
        let words = match n {
            x if x < 1.0 => None,
            x if x < 4.0 => Some("a few moles"),
            x if x < 10.0 => Some("a scattering of moles"),
            _ => Some("many moles"),
        };
        if let Some(w) = words {
            p.detail("body:moles", "", w);
        }
    }

    for m in &l.marks {
        let small = m.size_mm < 25.0;
        if !shows(&m.part, Some(&m.feature), 0.3) || (small && !near && !self_view) {
            continue;
        }
        let Some((words, icon, tone)) = mark_words(sim, seen, m) else {
            continue;
        };
        let key = match m.kind {
            MarkKind::Tattoo => "body:tattoo",
            MarkKind::Birthmark => "body:birthmark",
            MarkKind::Mole => "body:mole",
        };
        let mut s = Span::new().text(words).tone(tone);
        if !icon.is_empty() {
            s = s.icon(icon);
        }
        p.on_body_as(key, "", s, spot(&m.part, &m.feature), looks_weight);
    }

    // Teeth and gums show when someone talks or smiles; their own they feel.
    let gums = gums_now(&l.mouth, now);
    if self_view {
        let mut said = Vec::new();
        if gums > 0.55 {
            said.push("your gums are sore and bleed when you brush");
        } else if gums > 0.3 {
            said.push("your gums bleed a little when you brush");
        }
        if l.mouth.decayed > 0 {
            said.push(if l.mouth.decayed > 1 {
                "a few of your teeth have holes"
            } else {
                "one of your teeth has a hole in it"
            });
        }
        if l.mouth.plaque.at(now) > 0.6 {
            said.push("your teeth feel furry");
        }
        if !said.is_empty() {
            p.on_body(
                "body:mouth",
                "",
                Span::new().text(said.join("; ")).tone(if gums > 0.55 {
                    Tone::Warn
                } else {
                    Tone::Dim
                }),
                spot("head", "mouth"),
            );
        }
    } else if near && face && age >= 3.0 {
        let mut said = Vec::new();
        if l.mouth.missing > 0 {
            said.push(if l.mouth.missing > 2 {
                "several missing teeth"
            } else {
                "a missing tooth"
            });
        }
        if l.mouth.stain + l.mouth.tartar * 0.5 > 0.55 {
            said.push("stained teeth");
        }
        if gums > 0.6 {
            said.push("red, puffy gums");
        }
        if l.mouth.decayed > 2 {
            said.push("decaying teeth");
        }
        if !said.is_empty() {
            p.on_body("body:mouth", "", said.join(", "), spot("head", "mouth"));
        }
        if l.mouth.plaque.at(now) > 0.7 || gums > 0.65 {
            p.glance("body:breath", "", "bad breath");
        }
    }
    opening
}

/// What a hair accessory or the like is to the person whose hair it is in: where it sits.
pub(crate) fn item_view(sim: &Sim, _observer: Ent, seen: Ent, p: &mut Percept) {
    if let Some(h) = get::<InHair>(sim, seen)
        && sim.is_alive(h.by)
    {
        p.on_body = Some(OnBody {
            part: "head".into(),
            feature: "scalp".into(),
            layer: 1,
        });
        p.glance("body:in_hair", "", "in the hair");
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<HairShade>("body:HairShade")?;
    sim.component::<EyeShade>("body:EyeShade")?;
    sim.component::<SkinTone>("body:SkinTone")?;
    sim.component::<HairCut>("body:HairCut")?;
    sim.component::<HairStyle>("body:HairStyle")?;
    sim.component::<Birthmark>("body:Birthmark")?;
    sim.component::<Motif>("body:Motif")?;
    sim.component::<HairDye>("body:HairDye")?;
    sim.component::<HairAccessory>("body:HairAccessory")?;
    sim.component::<InHair>("body:InHair")?;
    sim.component::<Looks>("body:Looks")?;
    sim.tag::<Toothbrush>("body:Toothbrush")?;
    sim.tag::<Hairbrush>("body:Hairbrush")?;
    sim.tag::<TattooKit>("body:TattooKit")?;
    sim.tag::<Invented>("body:Invented")?;
    sim.subscribe::<worldsim_base::Leaving>(|sim, l| forget(sim, l.who));
    // The vocabulary's labels are what people call these things wherever they are named.
    sim.on_new_world(|sim| {
        let mut named: Vec<(Ent, String)> = Vec::new();
        named.extend(
            catalog::<HairShade>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(
            catalog::<EyeShade>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(
            catalog::<SkinTone>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(
            catalog::<HairCut>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(
            catalog::<HairStyle>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(
            catalog::<Birthmark>(sim)
                .into_iter()
                .map(|(e, v)| (e, v.label)),
        );
        named.extend(catalog::<Motif>(sim).into_iter().map(|(e, v)| (e, v.label)));
        for (e, label) in named {
            if !e.view(&sim.world).has(life::Name::id()) {
                e.view(&sim.world).set(life::Name { text: label });
            }
        }
        Ok(())
    });
    for c in [
        sim.world.component::<HairDye>().id(),
        sim.world.component::<HairAccessory>().id(),
        sim.world.component::<Toothbrush>().id(),
        sim.world.component::<Hairbrush>().id(),
        sim.world.component::<TattooKit>().id(),
    ] {
        sim.world
            .entity_from_id(c)
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    }
    // What is in someone's hair is worn there, not carried.
    worldsim_base::carry::add_placement(sim, |sim, e| e.view(&sim.world).has(InHair::id()));
    worldsim_base::perceive::add_view(sim, item_view);
    // Accessories in the hair of anyone present that others would notice; one's own, always.
    worldsim_base::refer::add_source(sim, |sim, actor, out| {
        let Some(here) = worldsim_base::space::place_of(sim, actor) else {
            return;
        };
        for who in crate::people_in(sim, here) {
            for a in accessories(sim, who) {
                let shows = get::<HairAccessory>(sim, a).is_some_and(|x| x.shows);
                if who == actor || shows {
                    out.push((a, "body:in_hair".to_string()));
                }
            }
        }
    });
    Ok(())
}

/// "a" or "an" before a phrase, by how it starts.
fn with_article(phrase: &str) -> String {
    let article = if phrase.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{article} {phrase}")
}
