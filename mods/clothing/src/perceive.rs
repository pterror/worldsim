//! What someone perceives of another person's clothes from where they are, and what those clothes leave in
//! view of the body.
//!
//! The view (`base::perceive`) is first person: an observer in the same place sees from the vantage
//! [`wear::vantage`] gives them (direction and distance), so what shows, what is glimpsed through a gap and
//! what underwear is on view are what [`wear::sees`] finds from there. The same sighting is the body area's
//! [`Cover`]: how much of each part this observer can see, so that a wound under a sleeve stays unseen.

use crate::kind::*;
use crate::look::{self, Distance, SeenSpot, Via};
use crate::{care, wardrobe, wear};
use worldsim_base::perceive::{self, Fact};
use worldsim_base::{life, refer, space};
use worldsim_body::appear::{self, Cover};
use worldsim_engine::{Ent, Sim};

const GROUP: &str = "clothing";

fn fact(out: &mut Vec<Fact>, label: &str, value: impl Into<String>) {
    out.push(Fact {
        label: label.to_string(),
        value: serde_json::Value::String(value.into()),
        group: GROUP.to_string(),
    });
}

/// A garment as people name it: its colour and kind.
pub fn describe(sim: &Sim, g: Ent) -> String {
    let name = life::display_name(sim, g);
    match g.view(&sim.world).try_cloned::<&Look>() {
        Some(l) if !l.color.is_empty() => format!("{} {}", l.color, name),
        _ => name,
    }
}

fn spot_words(s: &str) -> String {
    s.replace('_', " ")
}

/// What `observer` sees of `seen` from where they are now: spots and underwear seen, and whether they are
/// near. `None` for someone with no fit (not dressed by this mod).
fn sighting(sim: &Sim, observer: Ent, seen: Ent) -> Option<(Vec<SeenSpot>, Vec<Ent>, Distance)> {
    let (view, distance) = wear::vantage(sim, observer, seen);
    let (spots, underwear) = wear::sees(sim, seen, view, distance)?;
    Some((spots, underwear, distance))
}

/// The body area's cover: how much of each part this observer can see past `seen`'s clothes.
fn cover(sim: &Sim, observer: Ent, seen: Ent) -> Option<Cover> {
    if observer == seen || wear::fit_of(sim, seen).is_none() {
        return None;
    }
    let (spots, _, distance) = sighting(sim, observer, seen)?;
    let genital = wear::plan(sim, seen)
        .map(|p| wear::classes(sim, p).1)
        .unwrap_or_default();
    let mut parts = Vec::with_capacity(look::spot_count() + 2);
    for i in 0..look::spot_count() {
        let id = look::spot_id(i);
        let (part, feature) = look::spot_place(i);
        let feature = if id == "genitals" {
            genital.as_str()
        } else {
            feature
        };
        let v = spots
            .iter()
            .filter(|s| s.spot == id && s.via != Via::Outline)
            .map(|s| s.amount)
            .sum::<f32>()
            .min(1.0);
        parts.push((part.to_string(), feature.to_string(), v));
        // Hands and feet are one spot each, named after the left.
        if let Some(other) = part
            .strip_prefix("left_")
            .filter(|p| *p == "hand" || *p == "foot")
        {
            parts.push((format!("right_{other}"), feature.to_string(), v));
        }
    }
    Some(Cover {
        parts,
        near: distance <= Distance::Near,
    })
}

/// Areas of a body as people speak of them, by the spots that make them up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Area {
    Chest,
    Breasts,
    Midriff,
    Back,
    Shoulders,
    Arms,
    Thighs,
    LowerLegs,
    Bottom,
    Groin,
    Feet,
}

fn area_of(spot: &str) -> Option<Area> {
    Some(match spot {
        "chest" | "cleavage" => Area::Chest,
        s if s.starts_with("upper_pole")
            || s.starts_with("areola")
            || s.starts_with("lower_pole")
            || s.starts_with("side_breast") =>
        {
            Area::Breasts
        }
        "midriff" | "navel" | "lower_belly" => Area::Midriff,
        "upper_back" | "lower_back" => Area::Back,
        s if s.starts_with("shoulder") || s.starts_with("armpit") => Area::Shoulders,
        s if s.starts_with("upper_arm") || s.starts_with("forearm") => Area::Arms,
        s if s.starts_with("thigh") => Area::Thighs,
        s if s.starts_with("knee") || s.starts_with("shin") => Area::LowerLegs,
        "hips" | "cleft" => Area::Bottom,
        s if s.starts_with("buttock") => Area::Bottom,
        "pubic" | "genitals" => Area::Groin,
        "feet" => Area::Feet,
        _ => return None,
    })
}

/// What shows `via` this way, at least `at_least` of a spot, in plain words: whole stretches of the body
/// rather than landmarks. A child's chest is a chest; a body without developed breasts has none to show.
fn summary(
    spots: &[SeenSpot],
    via: Via,
    at_least: f32,
    child: bool,
    breasts: bool,
    naked: bool,
) -> Vec<String> {
    let mut areas: Vec<Area> = spots
        .iter()
        .filter(|s| s.via == via && s.amount >= at_least)
        .filter_map(|s| area_of(&s.spot))
        .map(|a| {
            if a == Area::Breasts && !breasts {
                Area::Chest
            } else {
                a
            }
        })
        .collect();
    areas.sort_by_key(|a| *a as u8);
    areas.dedup();
    let has = |a: Area| areas.contains(&a);
    if naked && via == Via::Bare {
        return Vec::new();
    }
    // Whole phrases, then single areas (which get "bare" when bare).
    let mut out: Vec<String> = Vec::new();
    let mut parts: Vec<&str> = Vec::new();
    let upper = has(Area::Chest) && has(Area::Midriff) && has(Area::Back);
    let lower = has(Area::Groin) && has(Area::Bottom);
    if upper && via == Via::Bare {
        out.push(
            if breasts && has(Area::Breasts) {
                "topless"
            } else {
                "bare from the waist up"
            }
            .into(),
        );
    } else {
        for (a, w) in [
            (Area::Chest, "chest"),
            (Area::Midriff, "midriff"),
            (Area::Back, "back"),
        ] {
            if has(a) {
                parts.push(w);
            }
        }
        if has(Area::Breasts) {
            parts.push("breasts");
        }
    }
    if lower && via == Via::Bare {
        out.push("naked from the waist down".into());
    } else if !child {
        if has(Area::Bottom) {
            parts.push("bottom");
        }
        if has(Area::Groin) {
            parts.push("groin");
        }
    } else if has(Area::Bottom) || has(Area::Groin) {
        out.push("partly undressed below".into());
    }
    if has(Area::Shoulders) && !upper {
        parts.push("shoulders");
    }
    if has(Area::Arms) {
        parts.push("arms");
    }
    match (has(Area::Thighs), has(Area::LowerLegs)) {
        (true, true) => parts.push("legs"),
        (true, false) => parts.push("thighs"),
        (false, true) => parts.push("lower legs"),
        _ => {}
    }
    if has(Area::Feet) {
        parts.push("feet");
    }
    let bare = if via == Via::Bare { "bare " } else { "" };
    out.extend(parts.into_iter().map(|p| format!("{bare}{p}")));
    out
}
fn mishap(f: &crate::fit::Flag) -> Option<&'static str> {
    use crate::fit::Flag::*;
    Some(match f {
        Slipped => "slipped",
        Fallen => "fallen down",
        RidesUp => "riding up",
        Spill => "spilling out",
        Burst(_) => "split",
        Gaping => "gaping",
        OffShoulder(_) => "off the shoulder",
        UnderBelly => "under the belly",
        CantClose => "won't close",
        _ => return None,
    })
}

/// What `observer` perceives of `seen`'s clothes.
pub fn view(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<Fact>) {
    if !life::is_person(sim, seen) || !appear::in_view(sim, observer, seen) {
        return;
    }
    let worn = wear::worn(sim, seen);
    if observer == seen {
        if worn.is_empty() {
            fact(out, "wearing", "nothing");
        } else {
            fact(
                out,
                "wearing",
                worn.iter()
                    .map(|g| describe(sim, *g))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        return;
    }
    let Some(app) = wear::appearance(sim, seen) else {
        if worn.is_empty() {
            fact(out, "wearing", "nothing");
        }
        return;
    };
    if worn.is_empty() {
        fact(out, "wearing", "nothing");
    } else {
        fact(
            out,
            "wearing",
            app.outer
                .iter()
                .map(|g| describe(sim, *g))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    let Some((spots, underwear, distance)) = sighting(sim, observer, seen) else {
        return;
    };
    let child = life::age_years(sim, seen).is_some_and(|a| a < 13);
    let breasts = !child && wear::figure(sim, seen).is_some_and(|f| f.breast_ml > 150.0);
    let only_underwear = !worn.is_empty()
        && worn
            .iter()
            .all(|g| wear::garment(sim, *g).is_some_and(|k| look::is_underwear(k.role)));
    if worn.is_empty() {
        fact(out, "dressed", "naked");
    } else if only_underwear {
        fact(out, "dressed", "in underwear only");
    }
    let bare = summary(&spots, Via::Bare, 0.3, child, breasts, worn.is_empty());
    if !bare.is_empty() {
        fact(out, "showing", bare.join(", "));
    }
    // Finer sightings are for someone close, and never itemised on a child.
    if distance <= Distance::Near && !child {
        for (via, label, at_least) in [
            (Via::Sheer, "through sheer fabric", 0.2),
            (Via::Outline, "outlined", 0.3),
            (Via::Gap, "glimpsed", 0.05),
        ] {
            let seen_here = summary(&spots, via, at_least, child, breasts, false);
            if !seen_here.is_empty() {
                fact(out, label, seen_here.join(", "));
            }
        }
    }
    if !only_underwear {
        let under: Vec<String> = underwear.iter().map(|g| describe(sim, *g)).collect();
        if !under.is_empty() {
            fact(out, "underwear showing", under.join(", "));
        }
    }
    if let Some(fit) = wear::fit_of(sim, seen) {
        for p in &fit.placed {
            if !app.outer.contains(&p.garment) && !underwear.contains(&p.garment) {
                continue;
            }
            let what: Vec<&str> = p.flags.iter().filter_map(mishap).collect();
            if !what.is_empty() {
                fact(
                    out,
                    "out of place",
                    format!("{}: {}", describe(sim, p.garment), what.join(", ")),
                );
            }
        }
    }
    if app.dirt > 0.5 {
        fact(out, "clothes", "dirty");
    }
    if app.wet > 0.3 {
        fact(out, "clothes", "wet");
    }
    if app.damaged {
        fact(out, "clothes", "torn");
    }
    if distance <= Distance::Room {
        let mut stains: Vec<String> = app
            .outer
            .iter()
            .flat_map(|g| {
                care::care(sim, *g)
                    .damage
                    .into_iter()
                    .filter(|d| d.kind == DamageKind::Stain)
                    .map(|d| d.what)
            })
            .filter(|w| !w.is_empty())
            .map(|w| spot_words(&w))
            .collect();
        stains.sort();
        stains.dedup();
        if !stains.is_empty() {
            fact(out, "stained with", stains.join(", "));
        }
    }
    for (j, p) in wear::jewelry_worn(sim, seen) {
        let shown = p.hole.part == "head"
            || spots.iter().any(|s| {
                s.part == p.hole.part && s.feature == p.hole.feature && s.via != Via::Outline
            });
        if shown && distance <= Distance::Near {
            fact(
                out,
                "jewelry",
                format!(
                    "{} in the {} {}",
                    describe(sim, j),
                    spot_words(&p.hole.part),
                    p.hole.feature
                ),
            );
        }
    }
}

pub(crate) fn register(sim: &mut Sim) {
    perceive::add_view(sim, view);
    worldsim_body::appear::add_cover(sim, cover);
    // What the actor and the people with them have on, so that it reads as worn rather than held.
    refer::add_source(sim, |sim, actor, out| {
        for who in std::iter::once(actor).chain(wear::others_present(sim, actor)) {
            for g in wear::worn(sim, who) {
                out.push((g, "clothing:worn".to_string()));
            }
            for (j, _) in wear::jewelry_worn(sim, who) {
                out.push((j, "clothing:worn".to_string()));
            }
        }
    });
    // People know the clothes they keep at home, wherever they are.
    refer::add_source(sim, |sim, actor, out| {
        let Some(w) = wardrobe::closet(sim, actor) else {
            return;
        };
        if space::place_of(sim, w) == space::place_of(sim, actor) {
            return;
        }
        for g in space::contents(sim, w) {
            if wear::is_garment(sim, g) {
                out.push((g, "clothing:own".to_string()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(id: &str, via: Via) -> SeenSpot {
        SeenSpot {
            spot: id.into(),
            part: String::new(),
            feature: String::new(),
            amount: 1.0,
            via,
            class: 1,
        }
    }

    #[test]
    fn bare_areas_read_as_people_say_them() {
        let top: Vec<SeenSpot> = [
            "chest",
            "areola_left",
            "midriff",
            "upper_back",
            "lower_back",
            "thigh_left",
            "shin_left",
            "feet",
        ]
        .iter()
        .map(|s| spot(s, Via::Bare))
        .collect();
        assert_eq!(
            summary(&top, Via::Bare, 0.3, true, false, false),
            ["bare from the waist up", "bare legs", "bare feet"]
        );
        assert_eq!(
            summary(&top, Via::Bare, 0.3, false, true, false),
            ["topless", "bare legs", "bare feet"]
        );
        let one = [spot("side_breast_left", Via::Bare)];
        assert_eq!(
            summary(&one, Via::Bare, 0.3, true, false, false),
            ["bare chest"]
        );
    }
}
