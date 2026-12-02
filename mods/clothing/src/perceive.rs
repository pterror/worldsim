//! What someone perceives of clothes: of another person's from where they are, of their own, and of a
//! garment or piece of jewelry itself; and what clothes leave in view of the body.
//!
//! The view (`base::perceive`) is first person: an observer in the same place sees from the vantage
//! [`wear::vantage`] gives them (direction and distance), so what shows, what is glimpsed through a gap and
//! what underwear is on view are what [`wear::sees`] finds from there. The same sighting is the body area's
//! [`Cover`]: how much of each part this observer can see, so that a wound under a sleeve stays unseen.
//! A garment's percept says where on its wearer it sits ([`OnBody`]), so clients can lay out what someone
//! wears by the body rather than by slots.

use crate::kind::*;
use crate::look::{self, Distance, SeenSpot, Via};
use crate::{care, wardrobe, warmth, wear};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::{self, Offer, PRIMARY};
use worldsim_base::perceive::{self, OnBody, Percept};
use worldsim_base::rich::{Color, Rich, Span, Tone};
use worldsim_base::{life, present, refer, space};
use worldsim_body::appear::{self, Cover};
use worldsim_engine::{Ent, Sim};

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

/// How garments of a role, jewelry of a kind and colours by name are presented. On one def in data
/// (`clothing:presentation`); read whenever a garment is perceived.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Presentation {
    /// What garments and jewelry are sorted into, in the order an outfit is named.
    #[serde(default)]
    pub groups: Vec<GroupLook>,
    /// The group of every piece of jewelry.
    #[serde(default)]
    pub jewelry_group: String,
    #[serde(default)]
    pub roles: Vec<RoleLook>,
    #[serde(default)]
    pub jewelry: Vec<JewelryLook>,
    #[serde(default)]
    pub colors: Vec<ColorLook>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GroupLook {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub icon: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RoleLook {
    pub role: Role,
    pub icon: String,
    /// A tag def ([`worldsim_base::present::TagDef`]).
    #[serde(default)]
    pub tag: Option<Ent>,
    /// A [`GroupLook::key`].
    #[serde(default)]
    pub group: String,
}

impl Presentation {
    fn group(&self, key: &str) -> Option<perceive::Group> {
        let i = self.groups.iter().position(|g| g.key == key)?;
        let g = &self.groups[i];
        Some(perceive::Group {
            key: format!("clothing:{}", g.key),
            label: g.label.clone(),
            icon: g.icon.clone(),
            order: i as i32,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JewelryLook {
    pub kind: JewelryKind,
    pub icon: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ColorLook {
    pub name: String,
    /// One CSS colour, or several in a pattern (heather grey's flecks).
    pub css: Color,
}

fn presentation(sim: &Sim) -> Option<Presentation> {
    let mut found = None;
    sim.world.each_entity::<&Presentation>(|_, p| {
        if found.is_none() {
            found = Some(p.clone());
        }
    });
    found
}

/// A garment or piece of jewelry as people name it: its colour and kind.
pub fn describe(sim: &Sim, g: Ent) -> String {
    let name = life::display_name(sim, g);
    match g.view(&sim.world).try_cloned::<&Look>() {
        Some(l) if !l.color.is_empty() => format!("{} {}", l.color, name),
        _ => name,
    }
}

/// A garment or piece of jewelry by its colour and kind ("red coat").
fn namer(sim: &Sim, _observer: Ent, seen: Ent, n: &mut perceive::Naming) {
    if wear::garment(sim, seen).is_none() && !seen.view(&sim.world).has(Jewelry::id()) {
        return;
    }
    let d = describe(sim, seen);
    n.text = Rich::text(d.clone());
    n.noun = d;
}

/// People are told apart by what they have on that shows, outermost first: "in the red coat".
fn features(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<perceive::Feature>) {
    if seen == observer || !life::is_person(sim, seen) || !appear::in_view(sim, observer, seen) {
        return;
    }
    let Some(app) = wear::appearance(sim, seen) else {
        return;
    };
    for (i, g) in app.outer.iter().take(4).enumerate() {
        let d = describe(sim, *g);
        out.push(perceive::Feature {
            key: "clothing:wearing".into(),
            value: d.clone(),
            words: format!("in the {d}"),
            attach: perceive::Attach::Post,
            rank: 10 + i as u8,
        });
    }
}

/// Where a garment sits on its wearer, by what it hangs from.
fn anchor(g: &Garment) -> &'static str {
    match g.role {
        Role::Footwear => return "left_foot",
        Role::Handwear => return "left_hand",
        Role::Headwear => return "head",
        Role::Legwear => return "left_thigh",
        _ => {}
    }
    match g.hang {
        Hang::Shoulders | Hang::Chest => "torso",
        Hang::Neck | Hang::Throat => "neck",
        Hang::Waist => "pelvis",
        Hang::Leg => "left_thigh",
        Hang::Head => "head",
        Hang::Feet => "left_foot",
        Hang::Hands => "left_hand",
    }
}

/// A garment or a piece of jewelry, as anyone who can see it perceives it: colour, icon, tags, where it
/// sits on whoever wears it, and its state.
fn thing_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    let garment = wear::garment(sim, seen);
    let jewelry = seen.view(&sim.world).try_cloned::<&Jewelry>();
    if garment.is_none() && jewelry.is_none() {
        return;
    }
    let pres = presentation(sim).unwrap_or_default();
    if let Some(l) = seen.view(&sim.world).try_cloned::<&Look>()
        && !l.color.is_empty()
        && let Some(c) = pres.colors.iter().find(|c| c.name == l.color)
    {
        p.color = c.css.clone();
    }
    if let Some(g) = &garment {
        if let Some(r) = pres.roles.iter().find(|r| r.role == g.role) {
            if p.icon.is_empty() {
                p.icon = r.icon.clone();
            }
            if let Some(t) = r.tag.and_then(|t| present::tag(sim, t)) {
                p.tag(t);
            }
            p.group = pres.group(&r.group);
        }
        let wearer = space::container(sim, seen).filter(|w| wear::worn(sim, *w).contains(&seen));
        if let Some(w) = wearer {
            let layer = wear::fit_of(sim, w)
                .and_then(|f| f.placed.into_iter().find(|x| x.garment == seen))
                .map(|x| x.layer as i32)
                .unwrap_or(g.layer as i32);
            p.on_body = Some(OnBody {
                part: anchor(g).to_string(),
                feature: String::new(),
                layer,
            });
            if let Some(fit) = wear::fit_of(sim, w)
                && let Some(placed) = fit.placed.iter().find(|x| x.garment == seen)
            {
                let what: Vec<&str> = placed.flags.iter().filter_map(mishap).collect();
                if !what.is_empty() && (w == observer || appear::in_view(sim, observer, w)) {
                    p.glance(
                        "clothing:mishap",
                        "",
                        Span::new().text(what.join(", ")).tone(Tone::Warn),
                    );
                }
                if w == observer && placed.discomfort > 0.4 {
                    p.glance(
                        "clothing:discomfort",
                        "",
                        Span::new()
                            .text(if placed.discomfort > 0.75 {
                                "unbearable"
                            } else {
                                "uncomfortable"
                            })
                            .tone(Tone::Warn)
                            .gauge(placed.discomfort),
                    );
                }
            }
        }
    }
    if let Some(j) = &jewelry {
        if let Some(l) = pres.jewelry.iter().find(|l| l.kind == j.kind)
            && p.icon.is_empty()
        {
            p.icon = l.icon.clone();
        }
        p.group = pres.group(&pres.jewelry_group);
        if let Some(inp) = seen.view(&sim.world).try_cloned::<&WornJewelry>() {
            p.on_body = Some(OnBody {
                part: inp.at.part.clone(),
                feature: inp.at.feature.clone(),
                layer: 0,
            });
            p.glance("clothing:in", "", jewelry_place(j.kind, &inp.at));
            if j.kind == JewelryKind::Band
                && let Some(g) = crate::jewelry::girth_at(sim, inp.by, &inp.at)
                && g * 1.08 > crate::jewelry::size_mm(sim, seen, j) * 1.03
            {
                p.glance("clothing:tight", "", "too tight to get off");
            }
        }
    }
    let c = care::care(sim, seen);
    let now = sim.now();
    let mut state = Vec::new();
    if c.dirt.at(now) > 0.5 {
        state.push("dirty");
    }
    if c.wet.at(now) > 0.3 {
        state.push("wet");
    }
    if !c.damage.is_empty() {
        if c.damage.iter().any(|d| d.kind != DamageKind::Stain) {
            state.push("torn");
        }
        if c.damage.iter().any(|d| d.kind == DamageKind::Stain) {
            state.push("stained");
        }
    }
    if !state.is_empty() {
        p.glance(
            "clothing:state",
            "",
            Span::new().text(state.join(", ")).tone(Tone::Warn),
        );
    }
    if let Some(m) = seen
        .view(&sim.world)
        .target(worldsim_base::matter::MadeOf::id(), 0)
    {
        p.detail(
            "clothing:fabric",
            "made of",
            life::display_name(sim, Ent::from(m)),
        );
    }
}

/// How warm a place's air feels to stand in, and what people there dress for.
fn place_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if !seen.view(&sim.world).has(space::Place::id())
        || space::place_of(sim, observer) != Some(seen)
    {
        return;
    }
    let c = warmth::ambient_c(sim, seen);
    let air = match c {
        c if c < 5.0 => "cold",
        c if c < 14.0 => "chilly",
        c if c < 19.0 => "cool",
        c if c < 25.0 => "comfortable",
        c if c < 30.0 => "warm",
        _ => "hot",
    };
    p.detail("clothing:air", "the air", air);
    let code = crate::norms::dress_code(sim, seen);
    let what = match code.occasion {
        Occasion::Day => "everyday clothes",
        Occasion::Work => "work clothes",
        Occasion::School => "school clothes",
        Occasion::Sleep => "nightwear",
        Occasion::Swim => "swimwear",
        Occasion::Sport => "sportswear",
        Occasion::Formal => "formal dress",
        Occasion::Lounge => "whatever is comfortable",
        Occasion::Intimate => "as little as one likes",
    };
    p.detail("clothing:dress", "people wear", what);
}

/// What `observer` perceives of `seen`'s clothes; for themselves, also how warm they feel.
/// The colour someone reads as from across a room: that of the outermost garment over their torso, else of
/// any outermost garment.
fn person_color(sim: &Sim, who: Ent) -> Option<Color> {
    let app = wear::appearance(sim, who)?;
    let pres = presentation(sim)?;
    let over_torso = |g: &Ent| {
        wear::garment(sim, *g).is_some_and(|k| matches!(k.hang, Hang::Shoulders | Hang::Chest))
    };
    let g = app.outer.iter().find(|g| over_torso(g)).or(app.outer.first())?;
    let l = g.view(&sim.world).try_cloned::<&Look>()?;
    pres.colors.iter().find(|c| c.name == l.color).map(|c| c.css.clone())
}

pub fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if !life::is_person(sim, seen) {
        thing_view(sim, observer, seen, p);
        place_view(sim, observer, seen, p);
        return;
    }
    if !appear::in_view(sim, observer, seen) {
        return;
    }
    if let Some(c) = person_color(sim, seen) {
        p.color = c;
    }
    let worn = wear::worn(sim, seen);
    if observer == seen {
        if let Some(w) = warmth::warmth(sim, seen) {
            let (text, tone) = match w {
                w if w <= -2.0 => ("freezing", Tone::Bad),
                w if w <= -1.0 => ("cold", Tone::Warn),
                w if w <= -0.5 => ("a little chilly", Tone::Dim),
                w if w >= 2.0 => ("sweltering", Tone::Bad),
                w if w >= 1.0 => ("hot", Tone::Warn),
                w if w >= 0.5 => ("a little warm", Tone::Dim),
                _ => ("", Tone::Dim),
            };
            if !text.is_empty() {
                p.glance(
                    "clothing:warmth",
                    "",
                    Span::new()
                        .icon(if w < 0.0 {
                            "mdi:snowflake"
                        } else {
                            "mdi:white-balance-sunny"
                        })
                        .text(text)
                        .tone(tone)
                        .gauge((w.abs() / 3.0) as f32),
                );
            }
        }
        if worn.is_empty() {
            p.glance("clothing:dressed", "", "naked");
        }
        return;
    }
    let Some(app) = wear::appearance(sim, seen) else {
        if worn.is_empty() {
            p.glance("clothing:dressed", "", "naked");
        }
        return;
    };
    if !worn.is_empty() {
        p.glance(
            "clothing:wearing",
            "wearing",
            Rich::list(
                app.outer
                    .iter()
                    .map(|g| perceive::reference(sim, observer, *g)),
            ),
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
        p.glance(
            "clothing:dressed",
            "",
            Span::new().text("naked").tone(Tone::Accent),
        );
    } else if only_underwear {
        p.glance(
            "clothing:dressed",
            "",
            Span::new().text("in underwear only").tone(Tone::Accent),
        );
    }
    let bare = summary(&spots, Via::Bare, 0.3, child, breasts, worn.is_empty());
    if !bare.is_empty() {
        p.glance("clothing:showing", "showing", bare.join(", "));
    }
    // Finer sightings are for someone close, and never itemised on a child.
    if distance <= Distance::Near && !child {
        for (via, key, label, at_least) in [
            (Via::Sheer, "clothing:sheer", "through sheer fabric", 0.2),
            (Via::Outline, "clothing:outlined", "outlined", 0.3),
            (Via::Gap, "clothing:glimpsed", "glimpsed", 0.05),
        ] {
            let seen_here = summary(&spots, via, at_least, child, breasts, false);
            if !seen_here.is_empty() {
                p.detail(key, label, seen_here.join(", "));
            }
        }
    }
    if !only_underwear && !underwear.is_empty() {
        p.glance(
            "clothing:underwear_showing",
            "underwear showing",
            Rich::list(
                underwear
                    .iter()
                    .map(|g| perceive::reference(sim, observer, *g)),
            ),
        );
    }
    if let Some(fit) = wear::fit_of(sim, seen) {
        for pl in &fit.placed {
            if !app.outer.contains(&pl.garment) && !underwear.contains(&pl.garment) {
                continue;
            }
            let what: Vec<&str> = pl.flags.iter().filter_map(mishap).collect();
            if !what.is_empty() {
                p.glance(
                    "clothing:out_of_place",
                    "",
                    Rich::seq([
                        perceive::reference(sim, observer, pl.garment),
                        Rich::text(" "),
                        Span::new().text(what.join(", ")).tone(Tone::Warn).into(),
                    ]),
                );
            }
        }
    }
    let mut state = Vec::new();
    if app.dirt > 0.5 {
        state.push("dirty");
    }
    if app.wet > 0.3 {
        state.push("wet");
    }
    if app.damaged {
        state.push("torn");
    }
    if !state.is_empty() {
        p.glance("clothing:state", "clothes", state.join(", "));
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
            p.detail("clothing:stains", "stained with", stains.join(", "));
        }
    }
    let bare = cover(sim, observer, seen);
    for (j, pi) in wear::jewelry_worn(sim, seen) {
        let kind = jewelry_kind(sim, j);
        let shown = if kind.pierces() {
            pi.at.part == "head"
                || spots.iter().any(|s| {
                    s.part == pi.at.part && s.feature == pi.at.feature && s.via != Via::Outline
                })
        } else {
            bare.as_ref()
                .is_none_or(|c| c.visible(&pi.at.part, Some(&pi.at.feature)) > 0.3)
        };
        if shown && distance <= Distance::Near {
            p.on_body(
                "clothing:jewelry",
                "",
                Rich::seq([
                    perceive::reference(sim, observer, j),
                    Rich::text(format!(" {}", jewelry_place(kind, &pi.at))),
                ]),
                OnBody {
                    part: pi.at.part.clone(),
                    feature: pi.at.feature.clone(),
                    layer: 0,
                },
            );
        }
    }
}

/// What a click on clothes does: put on what one is not wearing, take off what one is.
fn offers(sim: &Sim, actor: Ent, thing: Ent, out: &mut Vec<Offer>) {
    if wear::is_garment(sim, thing) {
        if wear::worn(sim, actor).contains(&thing) {
            out.push(Offer::new(
                ActionRequest::new("clothing:take_off").target(thing),
                PRIMARY,
            ));
        } else if space::container(sim, thing)
            .is_none_or(|c| !life::is_person(sim, c) || c == actor)
        {
            out.push(Offer::new(
                ActionRequest::new("clothing:put_on").target(thing),
                PRIMARY,
            ));
        }
    } else if let Some(w) = crate::jewelry::worn_jewelry(sim, thing) {
        if w.by == actor {
            out.push(Offer::new(
                ActionRequest::new("clothing:take_off").target(thing),
                PRIMARY,
            ));
        }
    } else if let Some(by) = worldsim_body::styling::worn_in_hair(sim, thing) {
        if by == actor {
            out.push(Offer::new(
                ActionRequest::new("clothing:take_off").target(thing),
                PRIMARY,
            ));
        }
    } else if (thing.view(&sim.world).has(Jewelry::id())
        || thing
            .view(&sim.world)
            .has(worldsim_body::looks::HairAccessory::id()))
        && space::container(sim, thing).is_none_or(|c| !life::is_person(sim, c) || c == actor)
    {
        out.push(Offer::new(
            ActionRequest::new("clothing:put_on").target(thing),
            PRIMARY,
        ));
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Presentation>("clothing:Presentation")?;
    perceive::add_namer(sim, namer);
    perceive::add_features(sim, features);
    perceive::add_view(sim, view);
    interact::add_offers(sim, offers);
    worldsim_body::appear::add_cover(sim, cover);
    // What the actor has on, and what shows of what the people with them have on, so that it reads as worn
    // rather than held. What others wear under their clothes is not the actor's to name.
    refer::add_source(sim, |sim, actor, out| {
        for g in wear::worn(sim, actor) {
            out.push((g, "clothing:worn".to_string()));
        }
        for (j, _) in wear::jewelry_worn(sim, actor) {
            out.push((j, "clothing:worn".to_string()));
        }
        for who in wear::others_present(sim, actor) {
            let Some(app) = wear::appearance(sim, who) else {
                continue;
            };
            for g in app.outer.iter().chain(app.underwear.iter()) {
                out.push((*g, "clothing:worn".to_string()));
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
    Ok(())
}

fn jewelry_kind(sim: &Sim, j: Ent) -> JewelryKind {
    j.view(&sim.world)
        .try_cloned::<&Jewelry>()
        .map(|k| k.kind)
        .unwrap_or_default()
}

/// Where a piece of jewelry is, as one would say it: "in the left ear", "on the left ring finger".
fn jewelry_place(kind: JewelryKind, at: &Spot) -> String {
    let side = if at.part.starts_with("left") {
        "left "
    } else if at.part.starts_with("right") {
        "right "
    } else {
        ""
    };
    let feature = at.feature.replace('_', " ");
    match kind {
        JewelryKind::Band => format!("on the {side}{feature}"),
        JewelryKind::Chain | JewelryKind::Bangle => match at.feature.as_str() {
            "throat" | "nape" => "round the neck".to_string(),
            _ => format!("round the {side}{feature}"),
        },
        _ => match (at.part.as_str(), at.feature.as_str()) {
            ("head", "ears") => "in the ears".to_string(),
            (_, "nipple") => format!("in the {side}nipple"),
            _ => format!("in the {}", feature),
        },
    }
}
