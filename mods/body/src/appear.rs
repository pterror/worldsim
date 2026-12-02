//! What someone can see, hear and smell of a body from where they are, written as a description: how old
//! they look, height, build and figure, hair, face, marks and grooming; and as facts, wounds and dressings,
//! pallor, signs of illness, pain, intoxication and pregnancy, and how they smell.
//!
//! This is a perception view (`base::perceive`): first person, for an observer in the same place. What
//! covers the body is not the body's to know, so whatever covers it (clothes) installs a [`Cover`] source;
//! what shapes it as seen (a padded bra, shapewear) installs a [`Shaping`] source;
//! a mark on a part shows only as far as the sources leave that part in view of this observer. Signs that
//! show through clothes (a limp, a pregnant belly past its first months, being drunk) need no view of the
//! skin. Someone always perceives their own body.

use crate::{Condition, basics, injury, measure};
use flecs_ecs::prelude::*;
use std::rc::Rc;
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::Offer;
use worldsim_base::perceive::{self, OnBody, Percept};
use worldsim_base::prose::{self, Who};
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

/// How what someone wears changes the shape others see, and they see in a mirror: a padded or push-up bra,
/// a minimiser, shapewear. What it does is summed over everything that does it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaping {
    /// Cup sizes the bust looks bigger (positive) or smaller (negative) than it is.
    pub bust_cups: f32,
    /// How far the breasts are lifted and pushed together, 0 to 1.
    pub lift: f32,
    /// How much smaller round the waist looks, mm.
    pub waist_mm: f32,
    /// What does it.
    pub by: Vec<Ent>,
}

/// Says how what `seen` wears shapes them as `observer` sees them; `None` when the source has nothing to
/// say.
pub type ShapingSource = Rc<dyn Fn(&Sim, Ent, Ent) -> Option<Shaping>>;

#[derive(Default)]
pub struct ShapingSources(Vec<ShapingSource>);

pub fn add_shaping(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> Option<Shaping> + 'static) {
    sim.res_mut::<ShapingSources>().0.push(Rc::new(f));
}

/// Everything shaping `seen` as `observer` sees them, summed.
pub fn shaping(sim: &Sim, observer: Ent, seen: Ent) -> Shaping {
    let mut out = Shaping::default();
    for s in sim.res::<ShapingSources>().0.clone() {
        if let Some(x) = s(sim, observer, seen) {
            out.bust_cups += x.bust_cups;
            out.lift = out.lift.max(x.lift);
            out.waist_mm += x.waist_mm;
            out.by.extend(x.by);
        }
    }
    out
}

/// Bust over underbust per cup size, mm: what bra sizing reads.
const CUP_MM: f32 = 25.0;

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

/// How tall someone looks for their age and body, in a word, when it stands out.
fn height_word(sim: &Sim, who: Ent, m: &measure::Measurements, age: f64) -> Option<&'static str> {
    if age < 2.0 {
        return None;
    }
    let role = crate::role(sim, who);
    let (mean, sd) = measure::adult_height(role);
    let f = measure::height_fraction(role, age);
    let z = (m.height_mm as f64 - mean * f) / (sd * f);
    match z {
        z if z < -1.8 => Some("very short"),
        z if z < -0.9 => Some("short"),
        z if z > 1.8 => Some("very tall"),
        z if z > 0.9 => Some("tall"),
        _ => None,
    }
}

/// Body mass index from measurements.
fn bmi(m: &measure::Measurements) -> f64 {
    let h = m.height_mm as f64 / 1000.0;
    if h < 0.3 {
        return 22.0;
    }
    m.mass_g as f64 / 1000.0 / (h * h)
}

/// Build in a word, for someone grown enough for it to mean anything, when it is not average.
fn build_word(m: &measure::Measurements, age: f64) -> Option<&'static str> {
    if age < 16.0 {
        return None;
    }
    match bmi(m) {
        x if x < 17.5 => Some("very thin"),
        x if x < 20.5 => Some("slim"),
        x if x < 27.5 => None,
        x if x < 32.0 => Some("heavy-set"),
        x if x < 37.0 => Some("large"),
        _ => Some("very large"),
    }
}

/// The shape of a grown body as one sees it, shaped by what is worn: the bust, the waist, the hips, the
/// shoulders, a belly. Each a phrase ("a full bust", "wide hips"); `curvy` when the whole reads so.
struct Shape {
    curvy: bool,
    parts: Vec<&'static str>,
}

fn shape(sim: &Sim, who: Ent, m: &measure::Measurements, shaping: &Shaping) -> Shape {
    let mut parts = Vec::new();
    let seminal = crate::role(sim, who) == Some(crate::Reproductive::Seminal);
    let h = m.height_mm.max(1) as f32;
    let pregnant = m.belly_projection_mm > 25;
    let shoulders = m.shoulder_mm as f32 / h / if seminal { 0.2316 } else { 0.2256 };
    let mut narrow_waist = false;
    let mut full = false;
    if !seminal {
        let d = (m.chest_mm as f32 - m.underbust_mm as f32).max(0.0) + CUP_MM * shaping.bust_cups;
        let bust = match d {
            d if d < 80.0 => Some("a small bust"),
            d if d < 150.0 => None,
            d if d < 210.0 => Some("a full bust"),
            d if d < 270.0 => Some("a large bust"),
            _ => Some("a very large bust"),
        };
        full = d >= 150.0;
        parts.extend(bust);
        if !pregnant {
            let waist = (m.waist_mm as f32 - shaping.waist_mm).max(1.0);
            let r = waist / m.hips_mm.max(1) as f32;
            if r < 0.70 {
                narrow_waist = true;
                parts.push("a narrow waist");
            } else if r > 0.86 {
                parts.push("not much of a waist");
            }
        }
        let hips = m.hips_mm as f32 / m.underbust_mm.max(1) as f32;
        if hips > 1.38 {
            parts.push("wide hips");
        } else if hips < 1.12 {
            parts.push("narrow hips");
        }
    }
    if shoulders > 1.06 {
        parts.push("broad shoulders");
    } else if shoulders < 0.94 && seminal {
        parts.push("narrow shoulders");
    }
    if !pregnant {
        let b = bmi(m);
        if seminal && b > 29.0 {
            parts.push(prose::pick(&[who.0, 0xBE11], &["a paunch", "a belly"]));
        } else if !seminal && b > 31.0 {
            parts.push("a round belly");
        }
    }
    let curvy = !seminal && narrow_waist && (full || parts.contains(&"wide hips"));
    Shape { curvy, parts }
}

/// What the wearer knows their clothes do to their shape: "Your push-up bra lifts your bust into a deep
/// cleavage and makes it look a size bigger."
fn shaping_sentence(sim: &Sim, who: Ent, s: &Shaping) -> Option<Rich> {
    if s.by.is_empty() {
        return None;
    }
    let mut does: Vec<String> = Vec::new();
    if s.lift >= 0.4 {
        does.push("lifts your bust into a deep cleavage".into());
    }
    let cups = s.bust_cups.round() as i32;
    if cups != 0 {
        let size = match cups.abs() {
            1 => "a size".to_string(),
            2 => "two sizes".to_string(),
            n => format!("{n} sizes"),
        };
        let it = if does.is_empty() { "your bust" } else { "it" };
        let way = if cups > 0 { "bigger" } else { "smaller" };
        does.push(format!("makes {it} look {size} {way}"));
    }
    if s.waist_mm >= 15.0 {
        does.push("pulls your waist in".into());
    }
    if does.is_empty() {
        return None;
    }
    let plural = s.by.len() > 1 || s.by.iter().any(|g| life::plural_name(sim, *g));
    let by: Vec<Rich> =
        s.by.iter()
            .map(|g| Rich::seq([Rich::text("your "), perceive::reference(sim, who, *g)]))
            .collect();
    let does: Vec<String> = does
        .into_iter()
        .map(|d| match d.split_once(' ') {
            Some((verb, rest)) if !plural => format!("{verb} {rest}"),
            Some((verb, rest)) => format!("{} {rest}", verb.trim_end_matches('s')),
            None => d,
        })
        .collect();
    let does: Vec<Rich> = does.into_iter().map(Rich::text).collect();
    Some(prose::sentence([
        Rich::list(by),
        Rich::text(" "),
        Rich::list(does),
    ]))
}

/// Beard words, for a face that grows one.
fn beard_words(mm: f32) -> Option<&'static str> {
    match mm {
        x if x < 1.0 => None,
        x if x < 4.0 => Some("stubble"),
        x if x < 20.0 => Some("a short beard"),
        _ => Some("a full beard"),
    }
}

/// What one sees of a face's hair, for those who grow one: stubble only up close.
fn beard(sim: &Sim, who: Ent, cover: &Cover, self_view: bool) -> Option<&'static str> {
    if !basics::grows_hair(sim, who, "face")
        || !(self_view || cover.visible("head", Some("face")) > 0.3)
    {
        return None;
    }
    let face = basics::hair_length(sim, who, "face");
    if !(cover.near || self_view || face >= 4.0) {
        return None;
    }
    beard_words(face)
}

/// Body hair where it is in view and grows, a clause for each way it is kept: "her legs and armpits are
/// stubbly".
fn body_hair(sim: &Sim, who: Ent, cover: &Cover, self_view: bool, w: &Who) -> Vec<String> {
    let mut out = Vec::new();
    let mut groups: Vec<(&str, Vec<(&str, bool)>)> = Vec::new();
    if !(cover.near || self_view) || crate::age(sim, who).unwrap_or(0.0) < 13.0 {
        return out;
    }
    for (region, name, plural, part, feature) in [
        ("legs", "legs", true, "left_lower_leg", "shin"),
        ("armpits", "armpits", true, "left_upper_arm", "armpit"),
        ("chest", "chest", false, "torso", "chest"),
        ("pubic", "pubic hair", false, "pelvis", "groin"),
    ] {
        if basics::hair(sim, who, region).is_none()
            || !basics::grows_hair(sim, who, region)
            || !(self_view || cover.visible(part, Some(feature)) > 0.4)
        {
            continue;
        }
        let len = basics::hair_length(sim, who, region);
        let pubic = region == "pubic";
        let state = match len {
            x if x < 0.5 => "shaved smooth",
            x if x < 3.0 => "stubbly",
            x if x < 12.0 && pubic => "trimmed",
            x if x < 12.0 => "lightly hairy",
            _ if pubic => "left natural",
            _ => "hairy",
        };
        match groups.iter_mut().find(|(s, _)| *s == state) {
            Some((_, names)) => names.push((name, plural)),
            None => groups.push((state, vec![(name, plural)])),
        }
    }
    for (state, names) in groups {
        let plural = names.len() > 1 || names[0].1;
        let words: Vec<&str> = names.iter().map(|(n, _)| *n).collect();
        let list = match words.as_slice() {
            [a] => a.to_string(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => continue,
        };
        out.push(format!(
            "{} {list} {} {state}",
            w.poss,
            if plural { "are" } else { "is" }
        ));
    }
    out
}

/// What scalp hair looks like when nothing more is known of it.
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

/// The first impression: who they look like at a glance (age, height, build and hair), then what they
/// have: a beard, skin, and their figure as what they wear shapes it.
fn impression(sim: &Sim, observer: Ent, who: Ent, w: &Who, look: &Look) -> Rich {
    let age = crate::age(sim, who).unwrap_or(30.0);
    let m = measure::measurements(sim, who);
    let height = m.as_ref().and_then(|m| height_word(sim, who, m, age));
    let build = m.as_ref().and_then(|m| build_word(m, age));
    let with = match &look.hair {
        Some(h) => Rich::seq([Rich::text(", with "), h.clone()]),
        None => Rich::default(),
    };
    let mut sentences = Vec::new();
    if w.you {
        let mut s = vec![Rich::text("you're ")];
        if let Some(y) = life::age_years(sim, who) {
            s.push(Rich::text(format!("{y}, ")));
        }
        if let Some(m) = &m {
            s.push(Rich::text(format!(
                "{:.2} m tall",
                m.height_mm as f64 / 1000.0
            )));
        }
        if let Some(b) = build {
            s.push(Rich::text(format!(" and {b}")));
        }
        s.push(with);
        sentences.push(prose::sentence(s));
    } else {
        let noun = life::noun(sim, who);
        let years = apparent_age(age);
        let years = if years.is_empty() {
            String::new()
        } else if years.starts_with("about") {
            format!(" of {years}")
        } else {
            format!(" in {} {years}", w.poss)
        };
        let looks: Vec<&str> = [height, build].into_iter().flatten().collect();
        let lead = if looks.is_empty() {
            prose::with_article(&format!("{noun}{years}"))
        } else if *prose::pick(&[who.0, observer.0, 0x1A], &[true, true, false]) {
            let adj = looks.join(", ");
            format!("{} {adj} {noun}{years}", prose::article(&adj))
        } else {
            format!(
                "{}, {}",
                prose::with_article(&format!("{noun}{years}")),
                looks.join(" and ")
            )
        };
        sentences.push(prose::sentence([Rich::text(lead), with]));
    }
    let mut has: Vec<Rich> = Vec::new();
    match look.seen.hair_loss {
        Some(crate::looks::Loss::Hairline(l)) => has.push(Rich::text(l)),
        Some(l) => sentences.push(prose::sentence([Rich::text(loss_clause(w, l))])),
        None => {}
    }
    has.extend(look.beard.map(Rich::text));
    has.extend(look.skin.clone());
    let mut curves: Vec<Rich> = Vec::new();
    if let Some(m) = &m
        && life::is_adult(sim, who)
    {
        let apparent = if w.you {
            Shaping::default()
        } else {
            shaping(sim, observer, who)
        };
        let s = shape(sim, who, m, &apparent);
        let mut parts: Vec<Rich> = s.parts.iter().map(|p| Rich::text(*p)).collect();
        if !w.you && apparent.lift >= 0.4 && look.chest_bare {
            parts.push(Rich::text("a deep cleavage on show"));
        }
        if s.curvy {
            has.push(Rich::text("a curvy figure"));
            curves = parts;
        } else {
            has.extend(parts);
        }
    }
    if !has.is_empty() {
        let mut s = vec![Rich::text(format!("{} ", w.has())), Rich::list(has)];
        if !curves.is_empty() {
            s.push(Rich::text(", with "));
            s.push(Rich::list(curves));
        }
        sentences.push(prose::sentence(s));
    }
    if w.you && life::is_adult(sim, who) {
        sentences.extend(shaping_sentence(sim, who, &shaping(sim, observer, who)));
    }
    prose::paragraph(sentences)
}

/// What a look at the face shows: eyes, freckles, moles, teeth.
fn face(w: &Who, look: &Look) -> Rich {
    let mut sentences = Vec::new();
    let mut has: Vec<Rich> = Vec::new();
    if let Some(e) = &look.seen.eyes {
        has.push(e.clone());
    }
    if let Some(f) = look.seen.freckles {
        has.push(Rich::text(f));
    }
    if let Some(m) = look.seen.moles {
        has.push(Rich::text(m));
    }
    if !has.is_empty() {
        sentences.push(prose::sentence([
            Rich::text(format!("{} ", w.has())),
            Rich::list(has),
        ]));
    }
    if !look.seen.teeth.is_empty() {
        let what: Vec<Rich> = look.seen.teeth.iter().map(|t| Rich::text(*t)).collect();
        sentences.push(prose::sentence([
            Rich::text(format!(
                "when {} {} you notice ",
                w.subj,
                prose::agree("smile", w.plural)
            )),
            Rich::list(what),
        ]));
    }
    if !look.seen.mouth_felt.is_empty() {
        sentences.push(prose::sentence([Rich::text(
            look.seen.mouth_felt.join(", and "),
        )]));
    }
    prose::paragraph(sentences)
}

/// Marks on the body and how it is kept: tattoos, birthmarks, scars, roots grown out, dandruff, body hair.
fn marks_and_grooming(sim: &Sim, who: Ent, w: &Who, look: &Look, cover: &Cover) -> Rich {
    let mut sentences = Vec::new();
    let marks: Vec<Rich> = look
        .seen
        .marks
        .iter()
        .chain(look.scars.iter())
        .map(|(m, site)| Rich::seq([m.clone(), Rich::text(format!(" on {} {site}", w.poss))]))
        .collect();
    if !marks.is_empty() {
        sentences.push(prose::sentence([
            Rich::text(format!("{} ", w.has())),
            Rich::list(marks),
        ]));
    }
    if let Some(r) = &look.seen.roots {
        sentences.push(prose::sentence([
            Rich::text(format!("{} roots are growing out: ", w.poss)),
            r.clone(),
        ]));
    }
    if look.seen.hair_patches {
        sentences.push(prose::sentence([Span::new()
            .text(format!("there are round bald patches in {} hair", w.poss))
            .tone(Tone::Warn)
            .into()]));
    }
    if look.seen.dandruff {
        sentences.push(prose::sentence([Rich::text(if w.you {
            "your scalp is itchy and flaking".to_string()
        } else {
            format!("there are flakes of dandruff in {} hair", w.poss)
        })]));
    }
    let hair = body_hair(sim, who, cover, w.you, w);
    if !hair.is_empty() {
        sentences.push(prose::sentence([Rich::list(
            hair.into_iter().map(Rich::text),
        )]));
    }
    prose::paragraph(sentences)
}

/// What is to be said of someone's looks, gathered once.
struct Look {
    seen: crate::looks::Seen,
    hair: Option<Rich>,
    beard: Option<&'static str>,
    skin: Option<Rich>,
    scars: Vec<(Rich, String)>,
    chest_bare: bool,
}

fn scars(sim: &Sim, who: Ent, cover: &Cover, self_view: bool) -> Vec<(Rich, String)> {
    let now = sim.now();
    let mut out = Vec::new();
    let Some(sc) = injury::scars(sim, who) else {
        return out;
    };
    for s in &sc.list {
        let shown = self_view || cover.visible(&s.part_key, s.feature.as_deref()) > 0.3;
        if !(shown && (cover.near || self_view || s.length_mm >= 40.0)) {
            continue;
        }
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
        out.push((
            Rich::text(prose::with_article(&format!("{age}{size}scar"))),
            crate::looks::site_words(&s.part_key, s.feature.as_deref().unwrap_or("")),
        ));
    }
    out
}

/// Hair loss as a clause about someone: "her hair is thinning on top", "he's balding".
fn loss_clause(w: &Who, loss: crate::looks::Loss) -> String {
    use crate::looks::Loss;
    match loss {
        Loss::Hairline(l) => format!("{} {l}", w.has()),
        Loss::Thinning(l) => format!("{} hair is {l}", w.poss),
        Loss::Bald(l) => format!("{} {l}", w.is_short()),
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
    let w = Who::of(sim, observer, seen);
    let visible = |part: &str, feature: Option<&str>| cover.visible(part, feature);
    let seen_looks = crate::looks::view(sim, seen, self_view, cover.near, &visible);
    let hair = seen_looks.hair.clone().or_else(|| {
        (self_view || cover.visible("head", Some("scalp")) > 0.4)
            .then(|| Rich::text(scalp_words(basics::hair_length(sim, seen, "scalp"))))
    });
    let look = Look {
        hair,
        beard: beard(sim, seen, &cover, self_view),
        skin: seen_looks.skin.clone(),
        scars: scars(sim, seen, &cover, self_view),
        chest_bare: cover.visible("torso", Some("chest")) > 0.3,
        seen: seen_looks,
    };
    p.say(impression(sim, observer, seen, &w, &look));
    p.say_closer(face(&w, &look));
    p.say_closer(marks_and_grooming(sim, seen, &w, &look, &cover));
    if look.seen.bad_breath {
        p.glance("body:breath", "", "bad breath");
    }
    if self_view {
        felt(sim, seen, p);
    }
    wounds(sim, seen, &cover, self_view, p);
    condition(sim, seen, &c, &cover, self_view, p);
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
    let look = crate::looks::view(sim, seen, false, cover.near, &visible);
    if let Some(hair) = look.hair_words {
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
    sim.insert_res(ShapingSources::default());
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
