//! What a character creator chose about a body that is otherwise invented when a person appears.
//!
//! [`Chosen`] on a person before they appear constrains the body's generation: the frame is drawn at the
//! chosen height and build, the scalp hair at the chosen length, and the look keeps every chosen colour,
//! cut, style, dye and mark while everything left unchosen is drawn exactly as for anyone else, from the
//! same streams. It is removed once the body has been set up.
//!
//! A character creator offers what [`offer`] and [`plan_offer`] list, checks what it is asked for with
//! [`check`] and sets it on the person with [`choose`] before they appear.

use crate::basics::Hair;
use crate::looks::{
    self, Birthmark, EyeShade, HairCut, HairShade, HairStyle, Mark, MarkKind, Motif, SkinTone,
    Texture,
};
use crate::measure::{self, Size, height_fraction};
use crate::{Reproductive, getter};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use worldsim_base::life;
use worldsim_base::rng::Rng;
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

// ----- character creation --------------------------------------------------------------------------------

/// Scalp hair lengths offered, in mm; each reads as the body describes hair of that length.
const HAIR_MM: [f32; 7] = [1.0, 8.0, 40.0, 110.0, 220.0, 420.0, 650.0];

/// Adult builds by body mass index, as people would put them.
const BUILDS: [(f64, &str); 7] = [
    (17.5, "very slight"),
    (19.5, "slight"),
    (22.0, "slim"),
    (25.0, "average"),
    (28.5, "solid"),
    (33.0, "heavy"),
    (38.0, "very heavy"),
];

/// Tendencies to freckle, as they show on a young adult in summer.
const FRECKLES: [(f32, &str); 4] = [
    (0.0, "none"),
    (0.22, "a few"),
    (0.42, "freckled"),
    (0.75, "lots"),
];

const TEXTURES: [Texture; 4] = [
    Texture::Straight,
    Texture::Wavy,
    Texture::Curly,
    Texture::Coily,
];

fn def_name(sim: &Sim, e: Ent) -> Value {
    json!(sim.defs.name_of(e))
}

fn sites(sites: &[(String, String)]) -> Vec<Value> {
    sites
        .iter()
        .map(|(part, feature)| json!({"part": part, "feature": feature, "label": looks::site_words(part, feature)}))
        .collect()
}

/// What the body offers a creator about a body plan: its anatomy, adult height (mean, sd, bounds, in mm)
/// and how much of it a child has at each age.
pub fn plan_offer(sim: &Sim, plan: Ent) -> Value {
    let role = crate::plan_role(sim, plan);
    let (mean, sd) = measure::adult_height(role);
    let growth: Vec<Value> = (0..=21)
        .map(|a| json!([a, height_fraction(role, a as f64)]))
        .collect();
    json!({
        "anatomy": match role { Some(Reproductive::Seminal) => "seminal", _ => "uterine" },
        "height": {
            "mean_mm": mean,
            "sd_mm": sd,
            "min_mm": mean - measure::HEIGHT_SDS * sd,
            "max_mm": mean + measure::HEIGHT_SDS * sd,
        },
        "growth": growth,
    })
}

/// Everything else the body offers a creator, as data with labels: builds, hair lengths and textures, skin,
/// hair and eye colours, cuts, styles, freckling, birthmarks and tattoo motifs with where they go.
pub fn offer(sim: &Sim) -> Map<String, Value> {
    let (bmi_mean, bmi_sd, [bmi_lo, bmi_hi]) = measure::BMI;
    let catalog = |label: &str, color: &str, e: Ent| json!({"id": e.0, "def": def_name(sim, e), "label": label, "color": color});
    let skin: Vec<Value> = looks::catalog::<SkinTone>(sim)
        .iter()
        .map(|(e, t)| catalog(&t.label, &t.color, *e))
        .collect();
    let hair: Vec<Value> = looks::catalog::<HairShade>(sim)
        .iter()
        .map(|(e, s)| {
            let mut v = catalog(&s.label, &s.color, *e);
            v["depth"] = json!(s.depth);
            v["fashion"] = json!(s.fashion);
            v
        })
        .collect();
    let eyes: Vec<Value> = looks::catalog::<EyeShade>(sim)
        .iter()
        .filter(|(e, _)| sim.defs.name_of(*e) != Some("body:eyes/newborn"))
        .map(|(e, s)| catalog(&s.label, &s.color, *e))
        .collect();
    let cuts: Vec<Value> = looks::catalog::<HairCut>(sim)
        .iter()
        .map(|(e, c)| json!({"id": e.0, "def": def_name(sim, *e), "label": c.label, "icon": c.icon, "min_mm": c.min_mm, "max_mm": c.max_mm, "typical_mm": c.typical_mm, "textures": c.textures}))
        .collect();
    let styles: Vec<Value> = looks::catalog::<HairStyle>(sim)
        .iter()
        .map(|(e, s)| json!({"id": e.0, "def": def_name(sim, *e), "label": s.label, "icon": s.icon, "min_mm": s.min_mm, "hold": s.hold, "textures": s.textures}))
        .collect();
    let motifs: Vec<Value> = looks::catalog::<Motif>(sim)
        .iter()
        .map(|(e, m)| json!({"id": e.0, "def": def_name(sim, *e), "label": m.label, "icon": m.icon, "colorful": m.colorful, "sites": sites(&m.sites)}))
        .collect();
    let birthmarks: Vec<Value> = looks::catalog::<Birthmark>(sim)
        .iter()
        .map(|(e, b)| json!({"id": e.0, "def": def_name(sim, *e), "label": b.label, "color": b.color, "sites": sites(&b.sites)}))
        .collect();
    let v = json!({
        "build": {
            "mean": bmi_mean, "sd": bmi_sd, "min": bmi_lo, "max": bmi_hi,
            "words": BUILDS.iter().map(|(b, w)| json!({"bmi": b, "label": w})).collect::<Vec<_>>(),
        },
        "hair_lengths": HAIR_MM.iter().map(|mm| json!({"mm": mm, "label": looks::length_words(*mm)})).collect::<Vec<_>>(),
        "textures": TEXTURES.iter().map(|t| json!({"id": t, "label": t.word()})).collect::<Vec<_>>(),
        "skin": skin,
        "hair": hair,
        "eyes": eyes,
        "cuts": cuts,
        "styles": styles,
        "freckles": FRECKLES.iter().map(|(v, w)| json!({"value": v, "label": w})).collect::<Vec<_>>(),
        "birthmarks": birthmarks,
        "motifs": motifs,
    });
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// What a creator asks of a body, with entities already resolved. Everything left out is invented.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// Standing height now, mm.
    pub height_mm: Option<f64>,
    /// Adult body mass index.
    pub bmi: Option<f64>,
    /// Scalp hair length now, mm.
    pub hair_mm: Option<f32>,
    pub skin: Option<Ent>,
    /// Natural hair shade.
    pub hair: Option<Ent>,
    /// One iris colour, or left and right.
    pub eyes: Option<Vec<Ent>>,
    pub texture: Option<Texture>,
    pub cut: Option<Ent>,
    pub style: Option<Ent>,
    /// A dye kept: `Some(None)` keeps the hair its natural colour.
    pub dye: Option<Option<Ent>>,
    pub freckling: Option<f32>,
    pub birthmarks: Option<Vec<Placed>>,
    pub tattoos: Option<Vec<Placed>>,
}

fn of_kind<T: ComponentId>(sim: &Sim, e: Ent, what: &str) -> Result<Ent, String> {
    if !sim.is_alive(e) || !e.view(&sim.world).has(T::id()) {
        return Err(format!("{} is not a {what}", def_name(sim, e)));
    }
    Ok(e)
}

fn placed(
    sim: &Sim,
    list: &[Placed],
    sites_of: impl Fn(Ent) -> Option<Vec<(String, String)>>,
    what: &str,
) -> Result<Vec<Placed>, String> {
    let mut out: Vec<Placed> = Vec::new();
    for p in list {
        let sites =
            sites_of(p.def).ok_or_else(|| format!("{} is not a {what}", def_name(sim, p.def)))?;
        if !sites.iter().any(|(a, b)| *a == p.part && *b == p.feature) {
            return Err(format!(
                "a {what} of that kind is not found at {} {}",
                p.part, p.feature
            ));
        }
        if out
            .iter()
            .any(|o| o.part == p.part && o.feature == p.feature)
        {
            return Err(format!("two marks at {} {}", p.part, p.feature));
        }
        out.push(p.clone());
    }
    Ok(out)
}

/// Checks what a creator asks of the body of someone of `plan` aged `age` against itself and the catalogs,
/// and settles what it implies (a cut gives unchosen hair a length and texture it suits, drawn from
/// `rng`). The result is for [`choose`].
pub fn check(
    sim: &Sim,
    plan: Ent,
    age: u32,
    req: &Request,
    rng: &mut Rng,
) -> Result<Chosen, String> {
    let role = crate::plan_role(sim, plan);
    let adult = age as i64 >= life::ADULT_AGE_YEARS;
    let cut = req
        .cut
        .map(|e| of_kind::<HairCut>(sim, e, "haircut"))
        .transpose()?;
    let style = req
        .style
        .map(|e| of_kind::<HairStyle>(sim, e, "hairstyle"))
        .transpose()?;
    let mut scalp_mm = req.hair_mm;
    let mut texture = req.texture;
    let mut suits =
        |textures: &[Texture], label: &str, texture: &mut Option<Texture>| match *texture {
            Some(t) if !textures.is_empty() && !textures.contains(&t) => {
                Err(format!("{} hair is not worn as {label}", t.word()))
            }
            None if !textures.is_empty() => {
                *texture = rng.pick(textures).copied();
                Ok(())
            }
            _ => Ok(()),
        };
    if let Some(c) = cut.and_then(|e| e.view(&sim.world).try_cloned::<&HairCut>()) {
        match scalp_mm {
            None => scalp_mm = Some(c.typical_mm),
            Some(mm) if mm < c.min_mm || mm > c.max_mm => {
                return Err(format!("hair {mm} mm long cannot be cut as {}", c.label));
            }
            _ => {}
        }
        suits(&c.textures, &c.label, &mut texture)?;
    }
    if let Some(s) = style.and_then(|e| e.view(&sim.world).try_cloned::<&HairStyle>()) {
        match scalp_mm {
            None if s.min_mm > 0.0 => scalp_mm = Some(s.min_mm * 1.5),
            Some(mm) if mm < s.min_mm => {
                return Err(format!("hair {mm} mm long is too short for {}", s.label));
            }
            _ => {}
        }
        suits(&s.textures, &s.label, &mut texture)?;
    }
    let eyes = match &req.eyes {
        None => None,
        Some(list) => {
            let ids = list
                .iter()
                .map(|e| of_kind::<EyeShade>(sim, *e, "eye colour"))
                .collect::<Result<Vec<_>, _>>()?;
            match ids.as_slice() {
                [one] => Some([*one, *one]),
                [l, r] => Some([*l, *r]),
                _ => return Err("eyes are one colour or two".into()),
            }
        }
    };
    let dye = match req.dye {
        None => None,
        Some(shade) => Some(DyeChoice {
            shade: shade
                .map(|e| of_kind::<HairShade>(sim, e, "hair colour"))
                .transpose()?,
        }),
    };
    let birthmarks = req
        .birthmarks
        .as_ref()
        .map(|l| {
            placed(
                sim,
                l,
                |d| looks::get::<Birthmark>(sim, d).map(|b| b.sites),
                "birthmark",
            )
        })
        .transpose()?;
    let tattoos = req
        .tattoos
        .as_ref()
        .map(|l| {
            placed(
                sim,
                l,
                |d| looks::get::<Motif>(sim, d).map(|m| m.sites),
                "tattoo",
            )
        })
        .transpose()?;
    if !adult && tattoos.as_ref().is_some_and(|t| !t.is_empty()) {
        return Err("tattoos are for adults".into());
    }
    if let (Some(b), Some(t)) = (&birthmarks, &tattoos)
        && let Some(x) = t
            .iter()
            .find(|t| b.iter().any(|b| b.part == t.part && b.feature == t.feature))
    {
        return Err(format!(
            "a birthmark and a tattoo at {} {}",
            x.part, x.feature
        ));
    }
    if let Some(h) = req.height_mm {
        let (mean, sd) = measure::adult_height(role);
        let f = height_fraction(role, age as f64);
        let (lo, hi) = (
            (mean - measure::HEIGHT_SDS * sd) * f,
            (mean + measure::HEIGHT_SDS * sd) * f,
        );
        if h < lo - 1.0 || h > hi + 1.0 {
            return Err(format!("at {age}, heights run from {lo:.0} to {hi:.0} mm"));
        }
    }
    let (_, _, [bmi_lo, bmi_hi]) = measure::BMI;
    if let Some(b) = req.bmi
        && !(bmi_lo..=bmi_hi).contains(&b)
    {
        return Err(format!("builds run from {bmi_lo} to {bmi_hi}"));
    }
    Ok(Chosen {
        height_mm: req.height_mm,
        bmi: req.bmi,
        scalp_mm,
        skin: req
            .skin
            .map(|e| of_kind::<SkinTone>(sim, e, "skin tone"))
            .transpose()?,
        hair: req
            .hair
            .map(|e| of_kind::<HairShade>(sim, e, "hair colour"))
            .transpose()?,
        eyes,
        texture,
        cut,
        style,
        dye,
        freckling: req.freckling.map(|f| f.clamp(0.0, 1.0)),
        birthmarks,
        tattoos,
    })
}

/// Sets what was chosen for `who`'s body, who has not yet appeared; the body keeps it when it generates.
pub fn choose(sim: &Sim, who: Ent, chosen: Chosen) {
    who.view(&sim.world).set(chosen);
}
