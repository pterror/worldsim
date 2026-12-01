//! What someone can see, hear and smell of a body from where they are: build and age, hair, wounds,
//! dressings and scars, pallor, signs of illness, pain, intoxication and pregnancy, and how they smell.
//!
//! This is a perception view (`base::perceive`): first person, for an observer in the same place. What
//! covers the body is not the body's to know, so whatever covers it (clothes) installs a [`Cover`] source;
//! a mark on a part shows only as far as the sources leave that part in view of this observer. Signs that
//! show through clothes (a limp, a pregnant belly past its first months, being drunk) need no view of the
//! skin. Someone always perceives their own body.

use crate::{Condition, basics, injury, measure};
use flecs_ecs::prelude::*;
use std::rc::Rc;
use worldsim_base::perceive::{self, Fact};
use worldsim_base::{agency, body as bbody, life, space};
use worldsim_engine::{Ent, Sim};

/// What of a body an observer can see past what covers it, from where they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cover {
    /// Fraction in view (0 to 1) by part key and feature; a part or feature not listed is in plain view.
    pub parts: Vec<(String, String, f32)>,
    /// Within conversation distance: close enough for small marks and for smell.
    pub near: bool,
}

impl Cover {
    /// How much of `part` (at `feature`, if known) is in view: the feature's own entry, else the mean over
    /// the part's entries, else all of it.
    pub fn visible(&self, part: &str, feature: Option<&str>) -> f32 {
        if let Some(f) = feature
            && let Some((_, _, v)) = self.parts.iter().find(|(p, x, _)| p == part && x == f)
        {
            return *v;
        }
        let (sum, n) = self
            .parts
            .iter()
            .filter(|(p, _, _)| p == part)
            .fold((0.0, 0), |(s, n), (_, _, v)| (s + v, n + 1));
        if n == 0 { 1.0 } else { sum / n as f32 }
    }
}

/// Says what `observer` can see of `seen`'s body past what covers it; `None` when the source has nothing
/// to say (nothing worn).
pub type CoverSource = Rc<dyn Fn(&Sim, Ent, Ent) -> Option<Cover>>;

#[derive(Default)]
pub struct CoverSources(Vec<CoverSource>);

pub fn add_cover(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> Option<Cover> + 'static) {
    sim.res_mut::<CoverSources>().0.push(Rc::new(f));
}

/// Everything covering `seen` as `observer` sees it, combined: a part is in view as far as every source
/// leaves it in view.
pub fn cover(sim: &Sim, observer: Ent, seen: Ent) -> Cover {
    let mut out = Cover {
        parts: Vec::new(),
        near: false,
    };
    let mut any = false;
    for s in sim.res::<CoverSources>().0.clone() {
        let Some(c) = s(sim, observer, seen) else {
            continue;
        };
        any = true;
        out.near |= c.near;
        for (p, f, v) in c.parts {
            match out.parts.iter_mut().find(|(q, g, _)| *q == p && *g == f) {
                Some(e) => e.2 = e.2.min(v),
                None => out.parts.push((p, f, v)),
            }
        }
    }
    if !any {
        // Nothing worn and nobody to say where the observer stands: across the room unless they are dealing
        // with each other.
        let engaged =
            |a: Ent, b: Ent| agency::doing(sim, a).is_some_and(|d| d.request.targets.contains(&b));
        out.near = engaged(observer, seen) || engaged(seen, observer);
    }
    out
}

/// Whether `observer` perceives anything at all of what is in front of them now.
pub fn can_perceive(sim: &Sim, observer: Ent) -> bool {
    if crate::is_dead(sim, observer) {
        return false;
    }
    if agency::doing(sim, observer).is_some_and(|d| d.request.action == "needs:sleep") {
        return false;
    }
    crate::condition(sim, observer).is_none_or(|c| c.conscious)
}

/// Whether `observer` can see `seen` from where they are: themselves, or someone in the same place.
pub fn in_view(sim: &Sim, observer: Ent, seen: Ent) -> bool {
    observer == seen
        || (can_perceive(sim, observer)
            && space::place_of(sim, observer)
                .is_some_and(|p| space::place_of(sim, seen) == Some(p)))
}

fn words(key: &str) -> String {
    key.replace('_', " ")
}

const GROUP: &str = "body";

fn fact(out: &mut Vec<Fact>, label: &str, value: impl Into<String>) {
    out.push(Fact {
        label: label.to_string(),
        value: serde_json::Value::String(value.into()),
        group: GROUP.to_string(),
    });
}

fn build(sim: &Sim, who: Ent, out: &mut Vec<Fact>) {
    let Some(m) = measure::measurements(sim, who) else {
        return;
    };
    let age = crate::age(sim, who).unwrap_or(30.0);
    let h = m.height_mm as f64 / 1000.0;
    fact(
        out,
        "height",
        format!("about {:.2} m", (h * 20.0).round() / 20.0),
    );
    if age >= 16.0 && h > 0.5 {
        let bmi = m.mass_g as f64 / 1000.0 / (h * h);
        let b = match bmi {
            x if x < 17.5 => "very thin",
            x if x < 19.5 => "slim",
            x if x < 25.0 => "average build",
            x if x < 30.0 => "heavy-set",
            x if x < 35.0 => "large",
            _ => "very large",
        };
        fact(out, "build", b);
    }
    let looks = if age < 2.0 {
        "a baby".to_string()
    } else if age < 18.0 {
        format!("about {}", age.round() as i64)
    } else {
        format!("about {}", ((age / 5.0).round() * 5.0) as i64)
    };
    fact(out, "looks", looks);
}

fn hair(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, out: &mut Vec<Fact>) {
    let seen = |part: &str, feature: Option<&str>| self_view || cover.visible(part, feature) > 0.4;
    if seen("head", Some("scalp")) {
        let scalp = basics::hair_length(sim, who, "scalp");
        let h = match scalp {
            x if x < 2.0 => "shaved",
            x if x < 15.0 => "cropped",
            x if x < 70.0 => "short",
            x if x < 150.0 => "chin-length",
            x if x < 300.0 => "shoulder-length",
            x if x < 550.0 => "long",
            _ => "very long",
        };
        fact(out, "hair", h);
    }
    if basics::basics(sim, who).is_some_and(|b| b.hair.iter().any(|h| h.region == "face"))
        && crate::age(sim, who).unwrap_or(0.0) >= 15.0
    {
        let face = basics::hair_length(sim, who, "face");
        let f = match face {
            x if x < 1.0 => "clean-shaven",
            x if x < 4.0 => "stubble",
            x if x < 20.0 => "short beard",
            _ => "full beard",
        };
        if cover.near || self_view || face >= 4.0 {
            fact(out, "face", f);
        }
    }
    if !(cover.near || self_view) {
        return;
    }
    for (region, part, feature) in [
        ("legs", "left_lower_leg", Some("shin")),
        ("armpits", "left_upper_arm", Some("armpit")),
        ("pubic", "pelvis", Some("groin")),
    ] {
        if crate::age(sim, who).unwrap_or(0.0) < 13.0 || !seen(part, feature) {
            continue;
        }
        let mm = basics::hair_length(sim, who, region);
        let v = match mm {
            x if x < 0.5 => "shaved",
            x if x < 3.0 => "stubbly",
            x if x < 12.0 => "short",
            _ => "unshaved",
        };
        fact(out, &format!("{} hair", words(region)), v);
    }
}

fn wounds(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, out: &mut Vec<Fact>) {
    let now = sim.now();
    if let Some(ws) = injury::wounds(sim, who) {
        for w in ws.list.iter().filter(|w| !w.internal) {
            let shown = self_view || cover.visible(&w.part_key, w.feature.as_deref()) > 0.3;
            if !shown {
                continue;
            }
            let small = w.length_mm.max(w.area_mm2.sqrt()) < 25.0;
            if small && !cover.near && !self_view {
                continue;
            }
            let days = crate::days(now - w.at);
            let what = match w.mechanism {
                injury::Mechanism::Contusion if days < 2.0 => "fresh bruise",
                injury::Mechanism::Contusion if days < 6.0 => "purple bruise",
                injury::Mechanism::Contusion => "yellowing bruise",
                injury::Mechanism::Cut => {
                    if small {
                        "small cut"
                    } else {
                        "cut"
                    }
                }
                injury::Mechanism::Puncture => "puncture wound",
                injury::Mechanism::Abrasion => "graze",
                injury::Mechanism::Burn => "burn",
                injury::Mechanism::Fracture => "swelling",
                injury::Mechanism::Bite => "bite",
                injury::Mechanism::Tear => "tear",
                injury::Mechanism::Obstetric => continue,
            };
            let mut state = Vec::new();
            if w.dressed {
                state.push("bandaged");
            } else {
                if injury::bleed_rate(w, now) > 0.05 {
                    state.push("bleeding");
                }
                if w.closed {
                    state.push("stitched");
                }
                if w.bacteria > 5.0 {
                    state.push("red and swollen");
                }
                if w.healed > 0.6 {
                    state.push("healing");
                }
            }
            if w.splinted {
                state.push("splinted");
            }
            let place = match &w.feature {
                Some(f) => format!("{} ({})", words(&w.part_key), words(f)),
                None => words(&w.part_key),
            };
            let value = if w.dressed {
                format!("a bandage on the {place}")
            } else {
                format!("a {what} on the {place}")
            };
            let value = if state.is_empty() || (w.dressed && state.len() == 1) {
                value
            } else {
                format!(
                    "{value}, {}",
                    state
                        .iter()
                        .filter(|s| **s != "bandaged")
                        .copied()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            fact(out, "wound", value);
        }
    }
    if let Some(sc) = injury::scars(sim, who) {
        for s in &sc.list {
            let shown = self_view || cover.visible(&s.part_key, s.feature.as_deref()) > 0.3;
            if shown && (cover.near || self_view || s.length_mm >= 40.0) {
                fact(out, "scar", format!("a scar on the {}", words(&s.part_key)));
            }
        }
    }
}

fn condition(
    sim: &Sim,
    who: Ent,
    c: &Condition,
    cover: &Cover,
    self_view: bool,
    out: &mut Vec<Fact>,
) {
    if crate::is_dead(sim, who) {
        fact(out, "state", "dead");
        return;
    }
    if !c.conscious {
        fact(out, "state", "unconscious");
    }
    if c.blood_loss > 0.3 {
        fact(out, "colour", "deathly pale");
    } else if c.blood_loss > 0.15 || c.symptom("vomiting") > 0.5 {
        fact(out, "colour", "pale");
    } else if c.temperature_c > 38.3 {
        fact(out, "colour", "flushed and feverish");
    }
    if c.conscious {
        if c.in_labor {
            fact(out, "state", "in labour");
        }
        let pain = if c.pain > 0.75 {
            Some("doubled over in pain")
        } else if c.pain > 0.45 {
            Some("wincing in pain")
        } else {
            None
        };
        if let Some(p) = pain {
            fact(out, "pain", p);
        }
        if c.mobility < 0.12 {
            fact(out, "moving", "cannot walk");
        } else if c.mobility < 0.85 {
            fact(
                out,
                "moving",
                if c.intoxication > 0.2 {
                    "unsteady on their feet"
                } else {
                    "limping"
                },
            );
        }
        if c.dexterity < 0.6 && c.intoxication < 0.2 {
            fact(out, "hands", "clumsy with their hands");
        }
        let drunk = match c.intoxication {
            x if x > 0.55 => Some("very drunk"),
            x if x > 0.3 => Some("drunk, slurring"),
            x if x > 0.12 && (cover.near || self_view) => Some("tipsy"),
            _ => None,
        };
        if let Some(d) = drunk {
            fact(out, "intoxicated", d);
        }
        if c.euphoria > 0.5 && (cover.near || self_view) {
            fact(out, "mood", "giddy");
        }
        if c.malaise > 0.55 {
            fact(out, "looks", "exhausted and unwell");
        }
    }
    let signs: &[(&str, f32, &str, bool)] = &[
        ("cough", 0.3, "coughing", false),
        ("sneezing", 0.3, "sneezing", false),
        ("runny_nose", 0.3, "runny nose", true),
        ("vomiting", 0.5, "being sick", false),
        ("wheezing", 0.3, "wheezing", false),
        ("shortness_of_breath", 0.4, "short of breath", false),
        ("tremor", 0.3, "trembling", true),
        ("jittery", 0.3, "jittery", true),
        ("sweating", 0.4, "sweating", true),
    ];
    for (name, at, text, close) in signs {
        if c.symptom(name) > *at && (!close || cover.near || self_view) {
            fact(out, "sign", *text);
        }
    }
    if c.symptom("rash") > 0.3 {
        let skin = ["torso", "left_forearm", "left_upper_arm", "left_thigh"]
            .iter()
            .map(|p| cover.visible(p, None))
            .fold(0.0, f32::max);
        if self_view || skin > 0.3 {
            fact(out, "sign", "a rash");
        }
    }
    // Clothes hide a bump only until it is well along.
    if let Some(m) = measure::measurements(sim, who) {
        let bump = m.belly_projection_mm as f32;
        let bare = cover.visible("abdomen", None);
        let shows = self_view || bump > 70.0 || (bump > 25.0 && bare > 0.5);
        if shows && bump > 25.0 {
            fact(
                out,
                "belly",
                if bump > 140.0 {
                    "heavily pregnant"
                } else if bump > 70.0 {
                    "visibly pregnant"
                } else {
                    "a small bump"
                },
            );
        }
    }
    if let Some(b) = basics::basics(sim, who) {
        let now = sim.now();
        let face = self_view || cover.visible("head", Some("face")) > 0.3;
        if face && b.dirt.at(now) > 0.5 {
            fact(out, "skin", "grimy");
        }
        if b.sweat.at(now) > 0.5 && (cover.near || self_view) {
            fact(out, "skin", "sweaty");
        }
    }
    if !self_view {
        let noticeable = if cover.near { 0.3 } else { 0.65 };
        if c.odor > noticeable {
            fact(
                out,
                "smell",
                if c.odor > 0.65 {
                    "smells strongly of sweat"
                } else {
                    "smells of sweat"
                },
            );
        }
        if cover.near {
            for s in crate::pharma::smells(sim, who) {
                fact(out, "smell", format!("smells of {s}"));
            }
        }
    }
}

/// What `observer` perceives of `seen`'s body.
pub fn view(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<Fact>) {
    if !life::is_person(sim, seen)
        || !sim.is_alive(seen)
        || !seen.view(&sim.world).has(bbody::Body::id())
    {
        return;
    }
    if !in_view(sim, observer, seen) {
        return;
    }
    let self_view = observer == seen;
    let cover = if self_view {
        Cover {
            parts: Vec::new(),
            near: true,
        }
    } else {
        cover(sim, observer, seen)
    };
    let c = crate::condition(sim, seen).unwrap_or_default();
    if !self_view {
        build(sim, seen, out);
    }
    hair(sim, seen, &cover, self_view, out);
    wounds(sim, seen, &cover, self_view, out);
    condition(sim, seen, &c, &cover, self_view, out);
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(CoverSources::default());
    perceive::add_view(sim, view);
    // An agent can refer to the parts of their own body (what hurts, what a remark is about).
    worldsim_base::refer::add_source(sim, |sim, actor, out| {
        if let Some(b) = actor.view(&sim.world).try_cloned::<&bbody::Body>() {
            out.extend(b.parts.into_iter().map(|p| (p, "body:own".to_string())));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_falls_back_from_feature_to_part_to_plain_view() {
        let c = Cover {
            parts: vec![
                ("torso".into(), "chest".into(), 1.0),
                ("torso".into(), "upper_back".into(), 0.0),
            ],
            near: false,
        };
        assert_eq!(c.visible("torso", Some("chest")), 1.0);
        assert_eq!(c.visible("torso", Some("upper_back")), 0.0);
        assert_eq!(c.visible("torso", None), 0.5);
        assert_eq!(c.visible("left_hand", None), 1.0);
    }
}
