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
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::Offer;
use worldsim_base::perceive::{self, OnBody, Percept};
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::{agency, body as bbody, life};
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
    crate::sleep::aware(sim, observer)
}

/// Whether `observer` can see `seen` from where they are ([`perceive::in_sight`]): nobody unaware sees
/// anything but themselves.
pub fn in_view(sim: &Sim, observer: Ent, seen: Ent) -> bool {
    perceive::in_sight(sim, observer, seen)
}

fn words(key: &str) -> String {
    key.replace('_', " ")
}

fn spot(part: &str, feature: Option<&str>) -> OnBody {
    OnBody {
        part: part.to_string(),
        feature: feature.unwrap_or_default().to_string(),
        layer: 0,
    }
}

fn decade_word(decade: i64) -> String {
    match decade {
        20 => "twenties".into(),
        30 => "thirties".into(),
        40 => "forties".into(),
        50 => "fifties".into(),
        60 => "sixties".into(),
        70 => "seventies".into(),
        80 => "eighties".into(),
        90 => "nineties".into(),
        d => format!("{d}s"),
    }
}

/// How old someone looks, as one would say it: "late thirties", "about 8". Empty for a baby, whom the
/// noun already describes.
fn apparent_age(age: f64) -> String {
    match age {
        a if a < 2.0 => String::new(),
        a if a < 13.0 => format!("about {}", a.round() as i64),
        a if a < 20.0 => if a < 16.0 {
            "early teens"
        } else {
            "late teens"
        }
        .into(),
        a => {
            let decade = (a / 10.0).floor() as i64 * 10;
            let r = a - decade as f64;
            let part = match r {
                r if r < 4.0 => "early",
                r if r < 7.0 => "mid",
                _ => "late",
            };
            format!("{part} {}", decade_word(decade))
        }
    }
}

/// Height as one would estimate it, and build, for someone grown enough for build to mean anything.
fn stature(sim: &Sim, who: Ent) -> Option<(String, Option<&'static str>)> {
    let m = measure::measurements(sim, who)?;
    let age = crate::age(sim, who).unwrap_or(30.0);
    let h = m.height_mm as f64 / 1000.0;
    let height = format!("about {:.2} m", (h * 20.0).round() / 20.0);
    let build = (age >= 16.0 && h > 0.5).then(|| {
        let bmi = m.mass_g as f64 / 1000.0 / (h * h);
        match bmi {
            x if x < 17.5 => "very thin",
            x if x < 19.5 => "slim",
            x if x < 25.0 => "of average build",
            x if x < 30.0 => "heavy-set",
            x if x < 35.0 => "large",
            _ => "very large",
        }
    });
    Some((height, build))
}

fn beard_words(mm: f32) -> &'static str {
    match mm {
        x if x < 1.0 => "clean-shaven",
        x if x < 4.0 => "stubble",
        x if x < 20.0 => "a short beard",
        _ => "a full beard",
    }
}

/// What one sees of a face's hair: a beard or its absence, for those who grow one.
fn beard(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, p: &mut Percept) -> Option<String> {
    if !basics::grows_hair(sim, who, "face")
        || !(self_view || cover.visible("head", Some("face")) > 0.3)
    {
        return None;
    }
    let face = basics::hair_length(sim, who, "face");
    if !(cover.near || self_view || face >= 4.0) {
        return None;
    }
    let words = beard_words(face);
    p.on_body_as(
        "body:beard",
        "",
        words,
        spot("head", Some("face")),
        looks_weight(self_view),
    );
    Some(words.to_string())
}

/// Body hair where it is in view, on the body where it grows: "smooth", "stubbly", "hairy". Someone who
/// grows next to none there knows it of themselves; to others it is just smooth.
fn body_hair(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, p: &mut Percept) {
    if !(cover.near || self_view) || crate::age(sim, who).unwrap_or(0.0) < 13.0 {
        return;
    }
    for (region, name, part, feature) in [
        ("legs", "legs", "left_lower_leg", "shin"),
        ("armpits", "armpits", "left_upper_arm", "armpit"),
        ("chest", "chest", "torso", "chest"),
        ("pubic", "pubic hair", "pelvis", "groin"),
    ] {
        if basics::hair(sim, who, region).is_none()
            || !(self_view || cover.visible(part, Some(feature)) > 0.4)
        {
            continue;
        }
        let len = basics::hair_length(sim, who, region);
        let v = if !basics::grows_hair(sim, who, region) {
            if region == "pubic" {
                continue;
            }
            if self_view {
                format!("{name}: naturally smooth")
            } else {
                format!("{name}: smooth")
            }
        } else {
            let state = match len {
                x if x < 0.5 => "shaved smooth",
                x if x < 3.0 => "stubbly",
                x if x < 12.0 => {
                    if region == "pubic" {
                        "trimmed"
                    } else {
                        "lightly hairy"
                    }
                }
                _ => {
                    if region == "pubic" {
                        "natural"
                    } else {
                        "hairy"
                    }
                }
            };
            format!("{name}: {state}")
        };
        p.on_body_as(
            &format!("body:body_hair/{region}"),
            "",
            v,
            spot(part, Some(feature)),
            looks_weight(self_view),
        );
    }
}

/// The opening description of a person: who they look like at a glance, from what is in view.
/// `hair` are the phrases for what shows of hair, eyes and skin.
fn describe(sim: &Sim, who: Ent, self_view: bool, hair: &[String]) -> Rich {
    let pr = life::pronouns(sim, who);
    let age = crate::age(sim, who).unwrap_or(30.0);
    let stature = stature(sim, who);
    let mut s = String::new();
    if self_view {
        s.push_str(&match life::age_years(sim, who) {
            Some(y) => format!("You are {y}"),
            None => "You are".into(),
        });
        if let Some((height, build)) = &stature {
            s.push_str(&format!(", {height} tall"));
            if let Some(b) = build {
                s.push_str(&format!(" and {b}"));
            }
        }
        if !hair.is_empty() {
            s.push_str(&format!(", with {}", list(hair)));
        }
        s.push('.');
        return Rich::text(s);
    }
    let noun = life::noun(sim, who);
    let article = if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "An"
    } else {
        "A"
    };
    s.push_str(&format!("{article} {noun}"));
    let years = apparent_age(age);
    if !years.is_empty() {
        if years.starts_with("about") {
            s.push_str(&format!(" of {years}"));
        } else {
            s.push_str(&format!(" in {} {years}", pr.poss));
        }
    }
    if let Some((height, build)) = &stature
        && age >= 2.0
    {
        s.push_str(&format!(", {height} tall"));
        if let Some(b) = build {
            s.push_str(&format!(" and {b}"));
        }
    }
    if !hair.is_empty() {
        s.push_str(&format!(", with {}", list(hair)));
    }
    s.push('.');
    Rich::text(s)
}

/// Others take in how someone looks at a glance; one's own looks are known, not noticed.
fn looks_weight(self_view: bool) -> perceive::Weight {
    if self_view {
        perceive::Weight::Detail
    } else {
        perceive::Weight::Glance
    }
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn wounds(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, p: &mut Percept) {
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
            if !w.dressed {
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
            let mut value = if w.dressed {
                format!("a bandage on the {place}")
            } else {
                format!("a {what} on the {place}")
            };
            if !state.is_empty() {
                value = format!("{value}, {}", state.join(", "));
            }
            let tone = if state.contains(&"bleeding") || state.contains(&"red and swollen") {
                Tone::Bad
            } else {
                Tone::Warn
            };
            p.on_body(
                "body:wound",
                "",
                Span::new().text(value).tone(tone),
                spot(&w.part_key, w.feature.as_deref()),
            );
        }
    }
    if let Some(sc) = injury::scars(sim, who) {
        for s in &sc.list {
            let shown = self_view || cover.visible(&s.part_key, s.feature.as_deref()) > 0.3;
            if shown && (cover.near || self_view || s.length_mm >= 40.0) {
                // Scars are pink and raised for months, then fade pale and flat.
                let days = crate::days(now - s.at);
                let size = match s.length_mm {
                    x if x < 15.0 => "small ",
                    x if x > 60.0 => "long ",
                    _ => "",
                };
                let age = if days < 180.0 {
                    "pink, raised "
                } else if days > 730.0 {
                    "pale "
                } else {
                    ""
                };
                p.on_body(
                    "body:scar",
                    "",
                    format!(
                        "a {age}{size}scar on the {}",
                        crate::looks::site_words(&s.part_key, s.feature.as_deref().unwrap_or(""))
                    ),
                    spot(&s.part_key, s.feature.as_deref()),
                );
            }
        }
    }
}

fn condition(sim: &Sim, who: Ent, c: &Condition, cover: &Cover, self_view: bool, p: &mut Percept) {
    let bad = |t: &str| Rich::from(Span::new().text(t).tone(Tone::Bad));
    let warn = |t: &str| Rich::from(Span::new().text(t).tone(Tone::Warn));
    if crate::is_dead(sim, who) {
        p.glance("body:state", "", bad("dead"));
        return;
    }
    if !c.conscious {
        p.glance("body:state", "", bad("unconscious"));
    }
    if c.blood_loss > 0.3 {
        p.glance("body:colour", "", bad("deathly pale"));
    } else if c.blood_loss > 0.15 || c.symptom("vomiting") > 0.5 {
        p.glance("body:colour", "", warn("pale"));
    } else if c.temperature_c > 38.3 {
        p.glance(
            "body:colour",
            "",
            warn(if self_view {
                "feverish"
            } else {
                "flushed and feverish"
            }),
        );
    }
    if c.conscious {
        if c.in_labor {
            p.glance("body:state", "", bad("in labor"));
        }
        let pain = Span::new().icon("mdi:lightning-bolt").gauge(c.pain);
        if c.pain > 0.75 {
            p.glance(
                "body:pain",
                "",
                pain.text(if self_view {
                    "in agony"
                } else {
                    "doubled over in pain"
                })
                .tone(Tone::Bad),
            );
        } else if c.pain > 0.45 {
            p.glance(
                "body:pain",
                "",
                pain.text(if self_view {
                    "in pain"
                } else {
                    "wincing in pain"
                })
                .tone(Tone::Warn),
            );
        } else if self_view && c.pain > 0.15 {
            p.glance("body:pain", "", pain.text("aching"));
        }
        if c.mobility < 0.12 {
            p.glance("body:moving", "", bad("cannot walk"));
        } else if c.mobility < 0.85 {
            p.glance(
                "body:moving",
                "",
                warn(if c.intoxication > 0.2 {
                    "unsteady on their feet"
                } else {
                    "limping"
                }),
            );
        }
        if c.dexterity < 0.6 && c.intoxication < 0.2 {
            p.glance("body:hands", "", warn("clumsy with their hands"));
        }
        let drunk = match c.intoxication {
            x if x > 0.55 => Some("very drunk"),
            x if x > 0.3 => Some(if self_view {
                "drunk"
            } else {
                "drunk, slurring"
            }),
            x if x > 0.12 && (cover.near || self_view) => Some("tipsy"),
            _ => None,
        };
        if let Some(d) = drunk {
            p.glance("body:intoxicated", "", warn(d));
        }
        if c.euphoria > 0.5 && (cover.near || self_view) {
            p.glance("body:euphoria", "", "giddy");
        }
        if c.malaise > 0.55 {
            p.glance(
                "body:malaise",
                "",
                warn(if self_view {
                    "unwell and exhausted"
                } else {
                    "exhausted and unwell"
                }),
            );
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
            p.glance(&format!("body:sign/{name}"), "", warn(text));
        }
    }
    if c.symptom("rash") > 0.3 {
        let skin = ["torso", "left_forearm", "left_upper_arm", "left_thigh"]
            .iter()
            .map(|p| cover.visible(p, None))
            .fold(0.0, f32::max);
        if self_view || skin > 0.3 {
            p.glance("body:sign/rash", "", warn("a rash"));
        }
    }
    // Clothes hide a bump only until it is well along.
    if let Some(m) = measure::measurements(sim, who) {
        let bump = m.belly_projection_mm as f32;
        let bare = cover.visible("abdomen", None);
        let shows = self_view || bump > 70.0 || (bump > 25.0 && bare > 0.5);
        if shows && bump > 25.0 {
            p.glance(
                "body:belly",
                "",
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
            p.glance(
                "body:dirt",
                "",
                warn(if self_view { "you feel grimy" } else { "grimy" }),
            );
        }
        if b.sweat.at(now) > 0.5 && (cover.near || self_view) {
            p.glance(
                "body:sweat",
                "",
                if self_view { "you're sweaty" } else { "sweaty" },
            );
        }
    }
    if !self_view {
        let noticeable = if cover.near { 0.3 } else { 0.65 };
        if c.odor > noticeable {
            p.glance(
                "body:odor",
                "",
                if c.odor > 0.65 {
                    "smells strongly of sweat"
                } else {
                    "smells of sweat"
                },
            );
        }
        if cover.near {
            for s in crate::pharma::smells(sim, who) {
                p.glance("body:smell", "", format!("smells of {s}"));
            }
        }
    }
}

/// What someone feels of their own body that nobody else sees: needing the toilet, arousal.
fn felt(sim: &Sim, who: Ent, p: &mut Percept) {
    let now = sim.now();
    if let Some(b) = basics::basics(sim, who) {
        let bladder = (b.bladder_ml.at(now) / basics::BLADDER_CAPACITY_ML) as f32;
        let bowel = (b.bowel_g.at(now) / basics::BOWEL_CAPACITY_G) as f32;
        for (key, frac, mild, strong) in [
            (
                "body:bladder",
                bladder,
                "you need to pee",
                "you're bursting for a pee",
            ),
            (
                "body:bowel",
                bowel,
                "you need to poop",
                "you badly need to poop",
            ),
        ] {
            let need = Span::new().icon("mdi:toilet").gauge(frac);
            if frac >= 0.75 {
                p.glance(key, "", need.text(strong).tone(Tone::Bad));
            } else if frac >= 0.45 {
                p.glance(key, "", need.text(mild).tone(Tone::Warn));
            }
        }
    }
    if life::is_adult(sim, who)
        && let Some(s) = crate::sex::sexuality(sim, who)
    {
        let a = s.arousal.at(now) as f32;
        if a >= 0.35 {
            p.glance(
                "body:arousal",
                "",
                Span::new()
                    .icon("mdi:heart")
                    .text(if a >= 0.7 { "very aroused" } else { "aroused" })
                    .gauge(a),
            );
        }
    }
}

/// What `observer` perceives of `seen`'s body; for themselves, also how it feels.
pub fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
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
        let years = apparent_age(crate::age(sim, seen).unwrap_or(30.0));
        p.detail(
            "body:age",
            "",
            if years.is_empty() {
                life::noun(sim, seen)
            } else {
                years
            },
        );
    }
    let visible = |part: &str, feature: Option<&str>| cover.visible(part, feature);
    let mut opening = crate::looks::view(sim, seen, self_view, cover.near, &visible, p);
    if opening.is_empty() && (self_view || cover.visible("head", Some("scalp")) > 0.4) {
        opening.push(scalp_words(basics::hair_length(sim, seen, "scalp")).to_string());
    }
    if let Some(b) = beard(sim, seen, &cover, self_view, p) {
        opening.insert(opening.len().min(1), b);
    }
    p.say(describe(sim, seen, self_view, &opening));
    body_hair(sim, seen, &cover, self_view, p);
    if self_view {
        felt(sim, seen, p);
    }
    wounds(sim, seen, &cover, self_view, p);
    condition(sim, seen, &c, &cover, self_view, p);
    p.say(distinguishing(sim, seen, self_view, p));
}

/// People are told apart by how they look: their hair, and how old they look.
fn features(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<perceive::Feature>) {
    if seen == observer
        || !life::is_person(sim, seen)
        || !seen.view(&sim.world).has(bbody::Body::id())
        || !in_view(sim, observer, seen)
    {
        return;
    }
    let cover = cover(sim, observer, seen);
    let visible = |part: &str, feature: Option<&str>| cover.visible(part, feature);
    let mut scratch = Percept::default();
    let opening = crate::looks::view(sim, seen, false, cover.near, &visible, &mut scratch);
    if scratch.has("body:hair")
        && let Some(hair) = opening.first()
    {
        out.push(perceive::Feature {
            key: "body:hair".into(),
            value: hair.clone(),
            words: format!("with {hair}"),
            attach: perceive::Attach::Post,
            rank: 20,
        });
    }
    let age = crate::age(sim, seen).unwrap_or(30.0);
    let band = match age {
        a if a < 18.0 => None,
        a if a < 30.0 => Some("young"),
        a if a < 50.0 => None,
        a if a < 70.0 => Some("older"),
        _ => Some("elderly"),
    };
    if let Some(b) = band {
        out.push(perceive::Feature {
            key: "body:age".into(),
            value: b.into(),
            words: b.into(),
            attach: perceive::Attach::Pre,
            rank: 30,
        });
    }
}

/// What marks the body, in a sentence: tattoos, birthmarks, scars, a beauty mark.
fn distinguishing(sim: &Sim, who: Ent, self_view: bool, p: &Percept) -> Rich {
    let marks: Vec<String> = p
        .facts
        .iter()
        .filter(|f| {
            matches!(
                f.key.as_str(),
                "body:tattoo" | "body:birthmark" | "body:mole" | "body:scar" | "body:hair_patches"
            )
        })
        .map(|f| f.value.plain())
        .collect();
    if marks.is_empty() {
        return Rich::text("");
    }
    let subject = if self_view {
        "You have".to_string()
    } else {
        let pr = life::pronouns(sim, who);
        let mut s = pr.subj.clone();
        if let Some(c) = s.get_mut(0..1) {
            c.make_ascii_uppercase();
        }
        format!("{s} {}", if pr.plural { "have" } else { "has" })
    };
    Rich::text(format!("{subject} {}.", list(&marks)))
}

fn scalp_words(mm: f32) -> &'static str {
    match mm {
        x if x < 2.0 => "a shaved head",
        x if x < 15.0 => "cropped hair",
        x if x < 70.0 => "short hair",
        x if x < 150.0 => "chin-length hair",
        x if x < 300.0 => "shoulder-length hair",
        x if x < 550.0 => "long hair",
        _ => "very long hair",
    }
}

/// What a toilet, a basin or a medicine is for. The more urgent need at a toilet comes first.
fn offers(sim: &Sim, actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    let v = thing.view(&sim.world);
    if v.has(basics::Toilet::id()) {
        let now = sim.now();
        let (bladder, bowel) = basics::basics(sim, actor)
            .map(|b| {
                (
                    (b.bladder_ml.at(now) / basics::BLADDER_CAPACITY_ML) as f32,
                    (b.bowel_g.at(now) / basics::BOWEL_CAPACITY_G) as f32,
                )
            })
            .unwrap_or_default();
        let primary = worldsim_base::interact::PRIMARY;
        out.push(Offer::new(
            ActionRequest::using("body:pee").target(thing),
            primary + bladder,
        ));
        out.push(Offer::new(
            ActionRequest::using("body:poop").target(thing),
            primary - 0.5 + bowel,
        ));
    }
    if v.has(basics::Washer::id()) {
        out.push(Offer::new(
            ActionRequest::using("body:wash").target(thing),
            6.0,
        ));
    }
    if v.has(crate::pharma::Drug::id()) {
        out.push(Offer::new(
            ActionRequest::consuming("body:consume").target(thing),
            6.0,
        ));
    }
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(CoverSources::default());
    perceive::add_features(sim, features);
    perceive::add_sight(sim, |sim, observer, seen| {
        (observer != seen && !can_perceive(sim, observer)).then_some(false)
    });
    perceive::add_view(sim, view);
    worldsim_base::interact::add_offers(sim, offers);
    // An agent can refer to the parts of their own body (what hurts, what a remark is about).
    worldsim_base::refer::add_source(sim, |sim, actor, out| {
        if let Some(b) = actor.view(&sim.world).try_cloned::<&bbody::Body>() {
            out.extend(b.parts.into_iter().map(|p| (p, "body:own".to_string())));
        }
    });
}
