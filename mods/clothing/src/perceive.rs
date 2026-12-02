//! What someone perceives of clothes, written as a description: of another person's from where they are
//! (what they wear, what shows, how it sits, and up close what shows through it, stains and jewelry), of
//! their own (how it sits and feels), and of a garment or piece of jewelry itself; what clothes leave in view
//! of the body, and how they change the shape one sees ([`Shaping`]).
//!
//! The view (`base::perceive`) is first person: an observer in the same place sees from the vantage
//! [`wear::vantage`] gives them (direction and distance), so what shows, what is glimpsed through a gap and
//! what underwear is on view are what [`wear::sees`] finds from there. The same sighting is the body area's
//! [`Cover`]: how much of each part this observer can see, so that a wound under a sleeve stays unseen.
//! A garment's percept says where on its wearer it sits ([`OnBody`]), so clients can lay out what someone
//! wears by the body rather than by slots.

use crate::figure::Lv;
use crate::fit::{Edge, Flag, Placed};
use crate::kind::*;
use crate::look::{self, Distance, SeenSpot, Via};
use crate::{care, wardrobe, warmth, wear};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::ActionRequest;
use worldsim_base::interact::{self, Offer, PRIMARY};
use worldsim_base::perceive::{self, OnBody, Percept};
use worldsim_base::prose::{self, Who};
use worldsim_base::rich::{Color, Rich, Span, Tone};
use worldsim_base::{life, present, refer, space};
use worldsim_body::appear::{self, Cover, Shaping};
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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Area {
    Chest,
    Cleavage,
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

impl Area {
    fn words(self) -> (&'static str, bool) {
        match self {
            Area::Chest => ("chest", false),
            Area::Cleavage => ("cleavage", false),
            Area::Breasts => ("breasts", true),
            Area::Midriff => ("midriff", false),
            Area::Back => ("back", false),
            Area::Shoulders => ("shoulders", true),
            Area::Arms => ("arms", true),
            Area::Thighs => ("thighs", true),
            Area::LowerLegs => ("lower legs", true),
            Area::Bottom => ("bottom", false),
            Area::Groin => ("crotch", false),
            Area::Feet => ("feet", true),
        }
    }
}

fn area_of(spot: &str) -> Option<Area> {
    Some(match spot {
        "chest" => Area::Chest,
        "cleavage" => Area::Cleavage,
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

/// The areas showing `via` this way, at least `at_least` of a spot. A child's chest is a chest, and a body
/// without developed breasts has no breasts or cleavage to show.
fn areas(spots: &[SeenSpot], via: Via, at_least: f32, breasts: bool) -> Vec<Area> {
    let mut out: Vec<Area> = spots
        .iter()
        .filter(|s| s.via == via && s.amount >= at_least)
        .filter_map(|s| area_of(&s.spot))
        .map(|a| match a {
            Area::Breasts | Area::Cleavage if !breasts => Area::Chest,
            a => a,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `areas` in words after someone's possessive: "her midriff and thighs", and whether that takes "are".
fn area_list(w: &Who, areas: &[Area]) -> (String, bool) {
    let breasts = areas.contains(&Area::Breasts);
    let areas: Vec<Area> = areas
        .iter()
        .copied()
        .filter(|a| !(breasts && *a == Area::Cleavage))
        .collect();
    let words: Vec<&str> = areas.iter().map(|a| a.words().0).collect();
    let plural = areas.len() > 1 || areas.first().is_some_and(|a| a.words().1);
    let list = match words.as_slice() {
        [] => String::new(),
        [a] => a.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    (format!("{} {list}", w.poss), plural)
}

/// What shows bare that anyone would notice, as sentences: "She's topless.", "Her midriff and thighs are
/// bare." Arms, lower legs and an open neck are what clothes leave bare every day, and go unsaid.
fn bare_sentences(
    sim: &Sim,
    seen: Ent,
    w: &Who,
    spots: &[SeenSpot],
    child: bool,
    breasts: bool,
) -> Vec<Rich> {
    let a = areas(spots, Via::Bare, 0.3, breasts);
    let has = |x: Area| a.contains(&x);
    let mut out = Vec::new();
    let upper = (has(Area::Chest) || has(Area::Breasts)) && has(Area::Midriff) && has(Area::Back);
    let lower = has(Area::Groin) && has(Area::Bottom);
    let mut said: Vec<Area> = vec![Area::Chest, Area::Arms, Area::LowerLegs, Area::Feet];
    if upper {
        let how = if breasts && has(Area::Breasts) {
            "topless"
        } else {
            "bare from the waist up"
        };
        out.push(prose::sentence([Rich::text(format!(
            "{} {how}",
            w.is_short()
        ))]));
        said.extend([
            Area::Breasts,
            Area::Cleavage,
            Area::Midriff,
            Area::Back,
            Area::Shoulders,
        ]);
    }
    if lower {
        let how = if child {
            "partly undressed"
        } else {
            "naked from the waist down"
        };
        out.push(prose::sentence([Rich::text(format!(
            "{} {how}",
            w.is_short()
        ))]));
        said.extend([Area::Groin, Area::Bottom, Area::Thighs]);
    } else if child && (has(Area::Groin) || has(Area::Bottom)) {
        out.push(prose::sentence([Rich::text(format!(
            "{} partly undressed",
            w.is_short()
        ))]));
        said.extend([Area::Groin, Area::Bottom]);
    }
    if has(Area::Cleavage) && !said.contains(&Area::Cleavage) && !has(Area::Breasts) {
        out.push(prose::sentence([Rich::text(format!(
            "{} showing some cleavage",
            w.is_short()
        ))]));
    }
    said.push(Area::Cleavage);
    let rest: Vec<Area> = a.iter().copied().filter(|x| !said.contains(x)).collect();
    if !rest.is_empty() {
        let (list, plural) = area_list(w, &rest);
        out.push(prose::sentence([Rich::text(format!(
            "{list} {} bare",
            if plural { "are" } else { "is" }
        ))]));
    }
    let shod = wear::worn(sim, seen)
        .iter()
        .any(|g| wear::garment(sim, *g).is_some_and(|k| k.role == Role::Footwear));
    if has(Area::Feet) && !shod {
        out.push(prose::sentence([Rich::text(format!(
            "{} barefoot",
            w.is_short()
        ))]));
    }
    out
}

/// A level of the body as one names it.
fn level_words(lv: Lv) -> &'static str {
    match lv {
        Lv::Neck => "neck",
        Lv::Collar => "collarbones",
        Lv::Armpit => "armpits",
        Lv::BreastTop | Lv::Bust => "bust",
        Lv::Underbust => "ribs",
        Lv::Waist => "waist",
        Lv::Belly => "belly",
        Lv::HighHip | Lv::Hip => "hips",
        Lv::Crotch => "crotch",
        Lv::Thigh | Lv::MidThigh => "thighs",
        Lv::Knee => "knees",
        Lv::Calf => "calves",
        Lv::Ankle | Lv::Floor => "ankles",
    }
}

/// A garment as the subject and the object of sentences about how it sits: "her jeans" (or "it" in its
/// own description), with whether it takes plural verbs.
pub struct Named {
    pub subj: Rich,
    pub obj: Rich,
    pub plural: bool,
}

impl Named {
    /// A garment named by `observer`, with its wearer's possessive: "her [jeans]".
    fn worn(sim: &Sim, observer: Ent, g: Ent, w: &Who) -> Named {
        let r = Rich::seq([
            Rich::text(format!("{} ", w.poss)),
            perceive::reference(sim, observer, g),
        ]);
        Named {
            subj: r.clone(),
            obj: r,
            plural: life::plural_name(sim, g),
        }
    }
    /// A garment in its own description: "it", "they".
    fn itself(sim: &Sim, g: Ent) -> Named {
        let plural = life::plural_name(sim, g);
        Named {
            subj: Rich::text(if plural { "they" } else { "it" }),
            obj: Rich::text(if plural { "them" } else { "it" }),
            plural,
        }
    }
}

/// How a worn garment sits on `w`, in sentences, as someone sees it: slid down, riding up, off a shoulder,
/// pulling open, split, spilled out of. `own` adds what only the wearer feels (digging in, an underwire,
/// tight in the crotch, how uncomfortable it is).
fn fit_sentences(g: &Garment, pl: &Placed, n: &Named, w: &Who, own: bool) -> Vec<Rich> {
    let v = |verb: &str| prose::agree(verb, n.plural);
    let poss = &w.poss;
    let mut does: Vec<String> = Vec::new();
    let mut spill: Option<&str> = None;
    let mut hood = false;
    for f in &pl.flags {
        match f {
            Flag::Fallen => {
                does.push(if g.hang == Hang::Waist {
                    format!("{} fallen down round {poss} ankles", v("have"))
                } else {
                    format!("{} fallen down", v("have"))
                });
            }
            Flag::Slipped => {
                does.push(match g.hang {
                    Hang::Waist => format!("{} slid down {poss} hips", v("have")),
                    Hang::Chest => format!("{} slipped down {poss} chest", v("have")),
                    Hang::Leg => format!("{} slipped down {poss} legs", v("have")),
                    Hang::Shoulders | Hang::Neck => {
                        format!("{} slipped down {poss} arms", v("have"))
                    }
                    _ => format!("{} slipped down", v("have")),
                });
            }
            Flag::LowBack => does.push(format!("{} slipped down at the back", v("have"))),
            Flag::RidesUp => does.push(if matches!(g.role, Role::Dress | Role::Bottom) {
                format!("{} riding up {poss} thighs", v("keep"))
            } else {
                format!("{} riding up", v("keep"))
            }),
            Flag::OffShoulder(side) => does.push(format!(
                "{} off {poss} {} shoulder",
                v("sit"),
                if *side == crate::figure::Side::Left {
                    "left"
                } else {
                    "right"
                }
            )),
            Flag::UnderBreasts => {
                does.push(format!("{} pulled down under {poss} breasts", v("be")))
            }
            Flag::UnderBelly => does.push(format!(
                "{} under {poss} belly, too small to close over it",
                v("sit")
            )),
            Flag::CantClose => does.push(format!(
                "{} too tight to fasten, and {} open",
                v("be"),
                v("hang")
            )),
            Flag::Gaping => does.push(format!("{} pulling open between the buttons", v("be"))),
            Flag::Straining => does.push(format!("{} straining at the seams", v("be"))),
            Flag::Burst(lv) => does.push(format!(
                "{} split at the {}",
                v("have"),
                level_words(*lv).trim_end_matches('s')
            )),
            Flag::Stuck(lv) => {
                does.push(format!("won't come down past {poss} {}", level_words(*lv)))
            }
            Flag::Tied => does.push(format!("{} tied round {poss} waist", v("be"))),
            Flag::Draped => does.push(format!("{} draped over {poss} shoulders", v("be"))),
            Flag::EmptyCups => does.push(format!("{} too big in the cups", v("be"))),
            Flag::CupsTooSmall if !pl.has(Flag::Spill) => {
                does.push(format!("{} too small in the cups", v("be")))
            }
            Flag::Spill => {
                let edge = pl.spill_edge.iter().flatten().next().copied();
                let how = match edge {
                    Some(Edge::Hem) => "out from under",
                    _ => "out over the top of",
                };
                spill = Some(how);
            }
            Flag::HoodUp if !own => hood = true,
            Flag::DigsIn(lv) if own => {
                let there = pl
                    .flags
                    .iter()
                    .any(|f| matches!(f, Flag::Stuck(s) if level_words(*s) == level_words(*lv)));
                does.push(if there {
                    format!("{} in there", v("dig"))
                } else {
                    format!("{} into {poss} {}", v("dig"), level_words(*lv))
                })
            }
            Flag::WirePress if own => does.push(format!(
                "{} underwires pressing into {poss} breasts",
                v("have")
            )),
            Flag::CrotchTight if own => does.push(format!("{} tight in the crotch", v("be"))),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if !does.is_empty() {
        out.push(prose::sentence([
            n.subj.clone(),
            Rich::text(" "),
            Rich::list(does.into_iter().map(Rich::text)),
        ]));
    }
    if let Some(how) = spill {
        let obj = if out.is_empty() {
            n.obj.clone()
        } else {
            Rich::text(if n.plural { "them" } else { "it" })
        };
        out.push(prose::sentence([
            Rich::text(format!("{} spilling {how} ", w.is_short())),
            obj,
        ]));
    }
    if hood {
        out.push(prose::sentence([Rich::text(format!(
            "{} the hood up",
            w.has()
        ))]));
    }
    if own && pl.discomfort > 0.4 {
        let how = if pl.discomfort > 0.75 {
            "unbearable"
        } else {
            "uncomfortable"
        };
        if out.is_empty() {
            out.push(prose::sentence([
                n.subj.clone(),
                Rich::text(format!(" {} {how}", v("be"))),
            ]));
        } else {
            let it = if n.plural { "they're" } else { "it's" };
            out.push(prose::sentence([Rich::text(format!("{it} {how}"))]));
        }
    }
    out
}

/// What `seen` wears does to their shape, as anyone sees it.
fn shaping(sim: &Sim, _observer: Ent, seen: Ent) -> Option<Shaping> {
    let mut out: Option<Shaping> = None;
    for g in wear::worn(sim, seen) {
        let Some(s) = g.view(&sim.world).try_cloned::<&Shapes>() else {
            continue;
        };
        let o = out.get_or_insert_with(Shaping::default);
        o.bust_cups += s.bust_cups;
        o.lift = o.lift.max(s.lift);
        o.waist_mm += s.waist_mm;
        o.by.push(g);
    }
    out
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
/// sits on whoever wears it, how it sits there, and its state.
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
                && (w == observer || appear::in_view(sim, observer, w))
            {
                let who = Who::of(sim, observer, w);
                let said = fit_sentences(g, placed, &Named::itself(sim, seen), &who, w == observer);
                if !said.is_empty() {
                    p.glance(
                        "clothing:fit",
                        "",
                        Span::new().of(prose::paragraph(said)).tone(Tone::Warn),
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
            p.glance("clothing:in", "", jewelry_place(j.kind, &inp.at, "the"));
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
    if c.damage.iter().any(|d| d.kind != DamageKind::Stain) {
        state.push("torn");
    }
    if c.damage.iter().any(|d| d.kind == DamageKind::Stain) {
        state.push("stained");
    }
    if !state.is_empty() {
        p.glance(
            "clothing:state",
            "",
            Span::new()
                .of(Rich::list(state.into_iter().map(Rich::text)))
                .tone(Tone::Warn),
        );
    }
    if let Some(m) = seen
        .view(&sim.world)
        .target(worldsim_base::matter::MadeOf::id(), 0)
    {
        let plural = life::plural_name(sim, seen);
        p.say_closer(prose::sentence([Rich::text(format!(
            "{} made of {}",
            if plural { "they're" } else { "it's" },
            life::display_name(sim, Ent::from(m))
        ))]));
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
        Occasion::Intimate => "as little as they like",
    };
    p.say_closer(prose::paragraph([
        prose::sentence([Rich::text(format!("the air is {air}"))]),
        prose::sentence([Rich::text(format!("people here wear {what}"))]),
    ]));
}

/// The colour someone reads as from across a room: that of the outermost garment over their torso, else of
/// any outermost garment.
fn person_color(sim: &Sim, who: Ent) -> Option<Color> {
    let app = wear::appearance(sim, who)?;
    let pres = presentation(sim)?;
    let over_torso = |g: &Ent| {
        wear::garment(sim, *g).is_some_and(|k| matches!(k.hang, Hang::Shoulders | Hang::Chest))
    };
    let g = app
        .outer
        .iter()
        .find(|g| over_torso(g))
        .or(app.outer.first())?;
    let l = g.view(&sim.world).try_cloned::<&Look>()?;
    pres.colors
        .iter()
        .find(|c| c.name == l.color)
        .map(|c| c.css.clone())
}

/// Garments as one lists what someone has on: "a red coat, a black dress and black sandals".
fn outfit_list(sim: &Sim, observer: Ent, gs: &[Ent]) -> Rich {
    Rich::list(gs.iter().map(|g| {
        let r = perceive::reference(sim, observer, *g);
        if life::plural_name(sim, *g) {
            r
        } else {
            let name = perceive::name(sim, observer, *g).text.plain();
            Rich::seq([Rich::text(format!("{} ", prose::article(&name))), r])
        }
    }))
}

/// What `observer` perceives of `seen`'s clothes, in words: for themselves, how warm they feel and how
/// their clothes sit; for anyone else, what they have on, what shows, how it sits and, up close, what
/// shows through it, stains and jewelry.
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
    let w = Who::of(sim, observer, seen);
    if observer == seen {
        own_view(sim, seen, &worn, &w, p);
        return;
    }
    let naked = || {
        prose::sentence([Span::new()
            .text(format!("{} naked", w.is_short()))
            .tone(Tone::Accent)
            .into()])
    };
    let Some(app) = wear::appearance(sim, seen) else {
        if worn.is_empty() {
            p.say(naked());
        }
        return;
    };
    let Some((spots, underwear, distance)) = sighting(sim, observer, seen) else {
        return;
    };
    let child = life::age_years(sim, seen).is_some_and(|a| a < 13);
    let breasts = !child && wear::figure(sim, seen).is_some_and(|f| f.breast_ml > 150.0);
    let only_underwear = !worn.is_empty()
        && worn
            .iter()
            .all(|g| wear::garment(sim, *g).is_some_and(|k| look::is_underwear(k.role)));
    let dressed: Vec<Ent> = app
        .outer
        .iter()
        .copied()
        .filter(|g| wear::garment(sim, *g).is_none_or(|k| !look::is_underwear(k.role)))
        .collect();
    let only_underwear = only_underwear || dressed.is_empty();
    let mut first: Vec<Rich> = Vec::new();
    if worn.is_empty() {
        first.push(naked());
    } else if only_underwear {
        first.push(prose::sentence([
            Span::new()
                .text(format!("{} in just {} underwear: ", w.is_short(), w.poss))
                .tone(Tone::Accent)
                .into(),
            outfit_list(sim, observer, &app.outer),
        ]));
    } else {
        first.push(prose::sentence([
            Rich::text(format!("{} wearing ", w.is_short())),
            outfit_list(sim, observer, &dressed),
        ]));
    }
    if !worn.is_empty() {
        first.extend(bare_sentences(sim, seen, &w, &spots, child, breasts));
    }
    // Underwear outermost where it shows (a bra above a tank top) is showing, not what they are wearing.
    let underwear: Vec<Ent> = app
        .outer
        .iter()
        .filter(|g| !dressed.contains(g))
        .chain(underwear.iter().filter(|g| !app.outer.contains(g)))
        .copied()
        .collect();
    if !only_underwear && !underwear.is_empty() {
        let plural = underwear.len() > 1 || underwear.iter().any(|g| life::plural_name(sim, *g));
        first.push(prose::sentence([
            Rich::text(format!("{} ", w.poss)),
            Rich::list(
                underwear
                    .iter()
                    .map(|g| perceive::reference(sim, observer, *g)),
            ),
            Rich::text(format!(" {} showing", if plural { "are" } else { "is" })),
        ]));
    }
    // One piece of underwear just said to be showing is "it" in what follows about how it sits.
    let just_named = (!only_underwear && underwear.len() == 1).then(|| underwear[0]);
    if let Some(fit) = wear::fit_of(sim, seen) {
        let mut placed: Vec<&Placed> = fit
            .placed
            .iter()
            .filter(|pl| app.outer.contains(&pl.garment) || underwear.contains(&pl.garment))
            .collect();
        placed.sort_by_key(|pl| Some(pl.garment) != just_named);
        for pl in placed {
            let Some(g) = wear::garment(sim, pl.garment) else {
                continue;
            };
            let n = if Some(pl.garment) == just_named {
                Named::itself(sim, pl.garment)
            } else {
                Named::worn(sim, observer, pl.garment, &w)
            };
            first.extend(fit_sentences(&g, pl, &n, &w, false));
        }
    }
    let mut state = Vec::new();
    if app.wet > 0.3 {
        state.push("wet");
    }
    if app.dirt > 0.5 {
        state.push("dirty");
    }
    if app.damaged {
        state.push("torn");
    }
    if !state.is_empty() {
        first.push(prose::sentence([Rich::text(format!(
            "{} clothes are {}",
            w.poss,
            match state.as_slice() {
                [a] => a.to_string(),
                [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                [] => String::new(),
            }
        ))]));
    }
    p.say(prose::paragraph(first));

    // Finer sightings are for someone close, and never itemised on a child.
    let mut closer: Vec<Rich> = Vec::new();
    if distance <= Distance::Near && !child {
        let (sheer, outlined, glimpsed) = (
            areas(&spots, Via::Sheer, 0.2, breasts),
            areas(&spots, Via::Outline, 0.3, breasts),
            areas(&spots, Via::Gap, 0.05, breasts),
        );
        if !sheer.is_empty() {
            let (list, plural) = area_list(&w, &sheer);
            closer.push(prose::sentence([Rich::text(format!(
                "{list} {} through sheer fabric",
                if plural { "show" } else { "shows" }
            ))]));
        }
        if !outlined.is_empty() {
            let (list, _) = area_list(&w, &outlined);
            closer.push(prose::sentence([Rich::text(format!(
                "the outline of {list} shows through {} clothes",
                w.poss
            ))]));
        }
        if !glimpsed.is_empty() {
            let (list, _) = area_list(&w, &glimpsed);
            closer.push(prose::sentence([Rich::text(format!(
                "you catch a glimpse of {list}"
            ))]));
        }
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
            closer.push(prose::sentence([
                Rich::text(format!("{} clothes are stained with ", w.poss)),
                Rich::list(stains.into_iter().map(Rich::text)),
            ]));
        }
    }
    let bare = cover(sim, observer, seen);
    let mut jewels: Vec<Rich> = Vec::new();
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
            jewels.push(Rich::seq([
                outfit_list(sim, observer, &[j]),
                Rich::text(format!(" {}", jewelry_place(kind, &pi.at, &w.poss))),
            ]));
        }
    }
    if !jewels.is_empty() {
        closer.push(prose::sentence([
            Rich::text(format!("{} ", w.does("wear"))),
            Rich::list(jewels),
        ]));
    }
    p.say_closer(prose::paragraph(closer));
}

/// One's own clothes: how warm one is, being naked, and how what one wears sits and feels.
fn own_view(sim: &Sim, who: Ent, worn: &[Ent], w: &Who, p: &mut Percept) {
    if let Some(warm) = warmth::warmth(sim, who) {
        let (text, tone) = match warm {
            x if x <= -2.0 => ("freezing", Tone::Bad),
            x if x <= -1.0 => ("cold", Tone::Warn),
            x if x <= -0.5 => ("a little chilly", Tone::Dim),
            x if x >= 2.0 => ("sweltering", Tone::Bad),
            x if x >= 1.0 => ("hot", Tone::Warn),
            x if x >= 0.5 => ("a little warm", Tone::Dim),
            _ => ("", Tone::Dim),
        };
        if !text.is_empty() {
            p.glance(
                "clothing:warmth",
                "",
                Span::new()
                    .icon(if warm < 0.0 {
                        "mdi:snowflake"
                    } else {
                        "mdi:white-balance-sunny"
                    })
                    .text(text)
                    .tone(tone)
                    .gauge((warm.abs() / 3.0) as f32),
            );
        }
    }
    if worn.is_empty() {
        p.glance("clothing:dressed", "", "naked");
        return;
    }
    let Some(fit) = wear::fit_of(sim, who) else {
        return;
    };
    let mut said = Vec::new();
    for pl in &fit.placed {
        let Some(g) = wear::garment(sim, pl.garment) else {
            continue;
        };
        let n = Named::worn(sim, who, pl.garment, w);
        said.extend(fit_sentences(&g, pl, &n, w, true));
    }
    p.say(prose::paragraph(said));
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
    worldsim_body::appear::add_shaping(sim, shaping);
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

/// Where a piece of jewelry is, as one would say it, with `poss` for whose body: "in the left ear", "on
/// her left ring finger".
fn jewelry_place(kind: JewelryKind, at: &Spot, poss: &str) -> String {
    let side = if at.part.starts_with("left") {
        "left "
    } else if at.part.starts_with("right") {
        "right "
    } else {
        ""
    };
    let feature = at.feature.replace('_', " ");
    match kind {
        JewelryKind::Band => format!("on {poss} {side}{feature}"),
        JewelryKind::Chain | JewelryKind::Bangle => match at.feature.as_str() {
            "throat" | "nape" => format!("round {poss} neck"),
            _ => format!("round {poss} {side}{feature}"),
        },
        _ => match (at.part.as_str(), at.feature.as_str()) {
            ("head", "ears") => format!("in {poss} ears"),
            (_, "nipple") => format!("in {poss} {side}nipple"),
            _ => format!("in {poss} {feature}"),
        },
    }
}
