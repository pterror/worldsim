//! What a person perceives and knows of something: the first-person view of the world, from which clients
//! show a player what their character knows and nothing else.
//!
//! [`perceive`] gives a [`Percept`] of `seen` for `observer`: how they would name it, its look (icon,
//! colour, tags), prose describing it, [`Fact`]s about it, where on a body it sits if it is worn, and how
//! much of what is inside it they know ([`Access`]). Every part comes from views registered by the mods
//! that own the state, in their own words: clothing says what someone wears as it shows from where the
//! observer stands, body what of a body shows and how one's own body feels, food how food looks and
//! smells. Nothing here is a raw component; clients that read components are omniscient.
//!
//! A fact is [`Weight::Glance`] (what one takes in at a glance, shown at once) or [`Weight::Detail`]
//! (what one sees on looking closer, shown on demand). A view that has nothing to say adds nothing:
//! absence is not a fact.

use crate::present;
use crate::rich::{Color, Rich, Span, Tone};
use crate::{life, matter, prose, space};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    #[default]
    Glance,
    Detail,
}

/// One thing perceived or known. `key` identifies it (`"needs:hunger"`) and is what anything matches on;
/// `label` presents it and may be empty when `value` reads on its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Fact {
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub value: Rich,
    #[serde(default)]
    pub weight: Weight,
    /// Where on the seen body it is, for a mark, a wound or a sensation in one place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_body: Option<OnBody>,
}

/// How much of what is inside something an observer knows. Ordered: a later variant knows more.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Nothing is inside it as far as anyone could tell (it holds nothing).
    #[default]
    None,
    /// It holds things the observer cannot see and does not know.
    Hidden,
    /// The observer knows what it holds without seeing it (their own cupboard).
    Known,
    /// The observer sees what it holds (a place they are in, an open box, a hand).
    Seen,
}

/// Where on a body a worn thing or a mark sits: a part key of the wearer's plan, and a feature of it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OnBody {
    pub part: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feature: String,
    /// Outer layers are higher.
    #[serde(default)]
    pub layer: i32,
}

/// What kind of thing among its neighbours something is to the observer, for listing things the way people
/// sort them (a wardrobe's tops apart from its trousers). `key` identifies the group; groups sharing a
/// container list in `order`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Group {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default)]
    pub order: i32,
}

/// A paragraph of description: what one takes in at a glance ([`Weight::Glance`], the first impression,
/// shown wherever the thing is) or sees only on looking closer ([`Weight::Detail`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Para {
    pub text: Rich,
    #[serde(default)]
    pub weight: Weight,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Percept {
    pub id: Ent,
    /// How the observer would name it.
    pub name: Rich,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Color::is_empty")]
    pub color: Color,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Rich>,
    /// Paragraphs describing it, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prose: Vec<Para>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub access: Access,
    /// What the observer knows is directly inside it: all of it when they see in, what they remember
    /// seeing there when they know, nothing otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<Ent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_body: Option<OnBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Group>,
}

impl Percept {
    pub fn fact(&mut self, key: &str, label: &str, value: impl Into<Rich>, weight: Weight) {
        self.facts.push(Fact {
            key: key.to_string(),
            label: label.to_string(),
            value: value.into(),
            weight,
            on_body: None,
        });
    }
    pub fn glance(&mut self, key: &str, label: &str, value: impl Into<Rich>) {
        self.fact(key, label, value, Weight::Glance);
    }
    pub fn detail(&mut self, key: &str, label: &str, value: impl Into<Rich>) {
        self.fact(key, label, value, Weight::Detail);
    }
    /// A fact about one place on the seen body (a scar, a bruise, a piercing).
    pub fn on_body(&mut self, key: &str, label: &str, value: impl Into<Rich>, at: OnBody) {
        self.on_body_as(key, label, value, at, Weight::Glance);
    }
    /// [`Percept::on_body`] with a weight: how one looks is a glance for others and a closer look for
    /// oneself.
    pub fn on_body_as(
        &mut self,
        key: &str,
        label: &str,
        value: impl Into<Rich>,
        at: OnBody,
        weight: Weight,
    ) {
        self.facts.push(Fact {
            key: key.to_string(),
            label: label.to_string(),
            value: value.into(),
            weight,
            on_body: Some(at),
        });
    }
    /// Adds a paragraph of what one takes in at a glance.
    pub fn say(&mut self, para: impl Into<Rich>) {
        self.say_as(para, Weight::Glance);
    }
    /// Adds a paragraph of what one sees on looking closer.
    pub fn say_closer(&mut self, para: impl Into<Rich>) {
        self.say_as(para, Weight::Detail);
    }
    pub fn say_as(&mut self, para: impl Into<Rich>, weight: Weight) {
        let text = para.into();
        if !text.is_empty() {
            self.prose.push(Para { text, weight });
        }
    }
    pub fn tag(&mut self, t: Rich) {
        if !self.tags.contains(&t) {
            self.tags.push(t);
        }
    }
    pub fn has(&self, key: &str) -> bool {
        self.facts.iter().any(|f| f.key == key)
    }
}

/// Adds what `observer` perceives or knows of `seen` to the percept.
pub type View = Rc<dyn Fn(&Sim, Ent, Ent, &mut Percept)>;
/// How much of what is inside `container` `observer` knows; `None` when the source has no say.
pub type AccessSource = Rc<dyn Fn(&Sim, Ent, Ent) -> Option<Access>>;

#[derive(Default)]
pub struct Views {
    views: Vec<View>,
    access: Vec<AccessSource>,
    sight: Vec<Sight>,
}

pub fn add_view(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Percept) + 'static) {
    sim.res_mut::<Views>().views.push(Rc::new(f));
}

/// Adds a source of what people know of containers' contents. The most any source grants wins.
pub fn add_access(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> Option<Access> + 'static) {
    sim.res_mut::<Views>().access.push(Rc::new(f));
}

/// What `observer` perceives and knows of `seen`, from every registered view.
pub fn perceive(sim: &Sim, observer: Ent, seen: Ent) -> Percept {
    let mut p = Percept {
        id: seen,
        ..Default::default()
    };
    if !sim.is_alive(seen) {
        return p;
    }
    p.name = name(sim, observer, seen).text;
    p.access = access(sim, observer, seen);
    p.inside = known_contents(sim, observer, seen);
    let views = sim.res::<Views>().views.clone();
    for v in views {
        v(sim, observer, seen, &mut p);
    }
    // The first impression reads first, whichever view gave it; each kind keeps the views' order.
    p.prose.sort_by_key(|para| para.weight != Weight::Glance);
    p
}

/// How much of what is inside `container` `observer` knows.
pub fn access(sim: &Sim, observer: Ent, container: Ent) -> Access {
    if space::contents(sim, container).is_empty() {
        return Access::None;
    }
    match granted(sim, observer, container) {
        a if a >= Access::Known => a,
        a if crate::closure::remembered(sim, observer, container).is_some() => a.max(Access::Known),
        a => a,
    }
}

/// What `observer` knows is directly inside `container`: everything when they see in or another source
/// says they know it, what they remember seeing there when only memory says so, nothing otherwise.
pub fn known_contents(sim: &Sim, observer: Ent, container: Ent) -> Vec<Ent> {
    if !sim.is_alive(container) {
        return Vec::new();
    }
    if space::contents(sim, container).is_empty() {
        return Vec::new();
    }
    if granted(sim, observer, container) >= Access::Known {
        return space::contents(sim, container);
    }
    crate::closure::remembered(sim, observer, container).unwrap_or_default()
}

/// The most any source grants, before memory.
fn granted(sim: &Sim, observer: Ent, container: Ent) -> Access {
    let sources = sim.res::<Views>().access.clone();
    sources
        .iter()
        .filter_map(|s| s(sim, observer, container))
        .max()
        .unwrap_or(Access::Hidden)
}

/// Base's say on contents: what is in the place one is in, and what one has on oneself, is in plain view;
/// what other people have on them is not, unless some source says otherwise (clothing says what shows of
/// what they wear). Containers are [`crate::closure`]'s.
fn base_access(sim: &Sim, observer: Ent, container: Ent) -> Option<Access> {
    if container == observer {
        return Some(Access::Seen);
    }
    if life::is_person(sim, container) {
        return Some(Access::Hidden);
    }
    if container.view(&sim.world).has(space::Place::id()) {
        let here = space::place_of(sim, observer) == Some(container);
        return Some(if here { Access::Seen } else { Access::Hidden });
    }
    None
}

// ----- sight ---------------------------------------------------------------------------------------------

/// Whether `observer` can see `seen` now, if this source has a say: `Some(false)` to block it (eyes shut,
/// a wall), `Some(true)` to open a view the place alone would not give (a window, a one-way mirror).
pub type Sight = Rc<dyn Fn(&Sim, Ent, Ent) -> Option<bool>>;

/// Adds something that changes what people can see. Blocking wins over opening a view.
pub fn add_sight(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> Option<bool> + 'static) {
    sim.res_mut::<Views>().sight.push(Rc::new(f));
}

/// Whether `observer` can see `seen` from where they are: themselves always; otherwise whatever is in the
/// same place, as far as no source blocks it, and whatever a source opens a view of.
pub fn in_sight(sim: &Sim, observer: Ent, seen: Ent) -> bool {
    if observer == seen {
        return true;
    }
    let mut opened = false;
    for s in sim.res::<Views>().sight.clone() {
        match s(sim, observer, seen) {
            Some(false) => return false,
            Some(true) => opened = true,
            None => {}
        }
    }
    opened || space::place_of(sim, observer).is_some_and(|p| space::place_of(sim, seen) == Some(p))
}

/// Mass as a person would put it: rounded the way one estimates by hand.
fn weight_words(mg: i64) -> String {
    let g = mg as f64 / 1000.0;
    match g {
        g if g < 1.0 => "almost nothing".into(),
        g if g < 20.0 => format!("about {:.0} g", g),
        g if g < 1000.0 => format!("about {:.0} g", (g / 10.0).round() * 10.0),
        g if g < 10_000.0 => format!("about {:.1} kg", g / 1000.0),
        g => format!("about {:.0} kg", g / 1000.0),
    }
}

fn wear_words(level: f32) -> Option<(&'static str, Tone)> {
    match level {
        l if l < 0.25 => None,
        l if l < 0.5 => Some(("well used", Tone::Dim)),
        l if l < 0.8 => Some(("worn", Tone::Warn)),
        _ => Some(("worn out", Tone::Bad)),
    }
}

/// A thing's make, amount, wear, specifications and where it came from, as far as one can tell by looking.
fn thing_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    let v = seen.view(&sim.world);
    let plural = life::plural_name(sim, seen);
    let (it, its_is) = if plural {
        ("they", "they're")
    } else {
        ("it", "it's")
    };
    let mut closer: Vec<Rich> = Vec::new();
    if let Some(m) = v.try_cloned::<&matter::Make>() {
        let make = if m.model.is_empty() {
            m.brand
        } else {
            format!("{} {}", m.brand, m.model)
        };
        let make = if plural {
            make
        } else {
            prose::with_article(&make)
        };
        closer.push(prose::sentence([Rich::text(format!("{its_is} {make}"))]));
    }
    let mg = matter::mass_mg(sim, seen);
    match matter::measure(sim, seen) {
        Some(m) if mg > 0 => {
            let mut span = Span::new()
                .text(matter::amount_words(&m, mg))
                .tone(Tone::Dim);
            if let Some(pack) = matter::pack_words(&m) {
                span = span.tip(pack);
            }
            p.glance("base:amount", "", span);
        }
        _ if mg > 0 => closer.push(prose::sentence([Rich::text(format!(
            "{it} {} {}",
            prose::agree("weigh", plural),
            weight_words(mg)
        ))])),
        _ => {}
    }
    if let Some(w) = v.try_cloned::<&matter::Wear>()
        && let Some((words, tone)) = wear_words(w.level)
    {
        p.glance("base:wear", "", Span::new().text(words).tone(tone));
    }
    // Shut is how cupboards and fridges are left; one notices one standing open. The key says which it is.
    if let Some(c) = crate::closure::closure(sim, seen) {
        p.fact(
            if c.open { "base:open" } else { "base:closed" },
            "",
            Span::new()
                .text(if c.open { "open" } else { "closed" })
                .icon(if c.open {
                    "mdi:door-open"
                } else {
                    "mdi:door-closed"
                })
                .tone(Tone::Dim),
            if c.open {
                Weight::Glance
            } else {
                Weight::Detail
            },
        );
    }
    if let Some(o) = v.try_cloned::<&matter::Origin>() {
        closer.extend(origin_words(sim, observer, seen, &o));
    }
    p.say_closer(prose::paragraph(closer));
    // What a buyer reads on the label or the box, line by line.
    if let Some(s) = v.try_cloned::<&matter::Specs>() {
        for l in s.lines {
            p.detail("base:spec", &l.label, l.value);
        }
    }
}

/// Where a thing came from, as the observer would put it: "Left over from Sunday, Maria's cooking." and
/// what went into it.
fn origin_words(sim: &Sim, observer: Ent, seen: Ent, o: &matter::Origin) -> Vec<Rich> {
    let mut parts: Vec<Rich> = Vec::new();
    let mut head = o.how.clone();
    if sim.is_alive(o.of) && !seen.view(&sim.world).has((flecs::IsA::ID, o.of.0)) {
        head = format!("{head} {}", life::display_name(sim, o.of));
    }
    parts.push(Rich::text(format!(
        "{head} {}",
        crate::calendar::spoken_day(o.when, sim.now())
    )));
    if o.by == observer {
        parts.push(Rich::text("by you"));
    } else if sim.is_alive(o.by)
        && let n = name(sim, observer, o.by)
        && n.noun.is_empty()
    {
        parts.push(Rich::seq([Rich::text("by "), Rich::ent(o.by, n.text)]));
    }
    if sim.is_alive(o.at) && space::is_place(sim, o.at) {
        parts.push(Rich::seq([
            Rich::text("at "),
            reference(sim, observer, o.at),
        ]));
    }
    let mut out = vec![prose::sentence([Rich::join(parts, " ")])];
    let from: Vec<Rich> = o
        .from
        .iter()
        .filter(|k| sim.is_alive(**k))
        .map(|k| Rich::text(life::display_name(sim, *k)))
        .collect();
    if !from.is_empty() {
        out.push(prose::sentence([
            Rich::text("made with "),
            Rich::list(from),
        ]));
    }
    out
}

/// Whether a name already refers on its own, taking no article ("Millbrook Park", "the High Street").
fn is_proper(text: &str) -> bool {
    text.starts_with("the ") || text.chars().next().is_some_and(char::is_uppercase)
}

/// Things by their names, body parts by where they are on the body.
fn base_namer(sim: &Sim, _observer: Ent, seen: Ent, n: &mut Naming) {
    let text = match crate::body::part_key(sim, seen) {
        Some(key) => key.replace('_', " "),
        None => life::display_name(sim, seen),
    };
    n.noun = if is_proper(&text) {
        String::new()
    } else {
        text.clone()
    };
    n.text = Rich::text(text);
}

/// Whose something is, as the observer would say it ("your", "the woman's"), when it is on or in a person
/// or is part of their body.
fn holder_words(sim: &Sim, observer: Ent, seen: Ent) -> Option<(Ent, String)> {
    let mut at = match seen.view(&sim.world).try_cloned::<&crate::body::BodyPart>() {
        Some(bp) => bp.owner,
        None => space::container(sim, seen)?,
    };
    for _ in 0..8 {
        if at == observer {
            return Some((at, "your".into()));
        }
        if life::is_person(sim, at) {
            let n = name(sim, observer, at);
            let who = if n.noun.is_empty() {
                n.text.plain()
            } else {
                format!("the {}", n.noun)
            };
            let poss = if who.ends_with('s') {
                format!("{who}'")
            } else {
                format!("{who}'s")
            };
            return Some((at, poss));
        }
        if space::is_place(sim, at) {
            return None;
        }
        at = space::container(sim, at)?;
    }
    None
}

/// What tells things apart as base knows them: whose they are, what place a place is part of, and
/// whether a thing stands open.
fn base_features(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<Feature>) {
    if space::is_place(sim, seen) {
        if let Some(parent) = space::container(sim, seen)
            && space::container(sim, parent).is_some()
        {
            let n = name(sim, observer, parent);
            out.push(Feature {
                key: "base:within".into(),
                value: parent.0.to_string(),
                words: if n.noun.is_empty() {
                    format!("at {}", n.text.plain())
                } else {
                    format!("in the {}", n.noun)
                },
                attach: Attach::Post,
                rank: 30,
            });
        }
        return;
    }
    if life::is_person(sim, seen) {
        return;
    }
    if let Some((holder, words)) = holder_words(sim, observer, seen) {
        out.push(Feature {
            key: "base:whose".into(),
            value: holder.0.to_string(),
            words,
            attach: Attach::Det,
            rank: 5,
        });
    }
    if let Some(c) = crate::closure::closure(sim, seen) {
        let w = if c.open { "open" } else { "closed" };
        out.push(Feature {
            key: "base:closure".into(),
            value: w.into(),
            words: w.into(),
            attach: Attach::Pre,
            rank: 40,
        });
    }
}

/// [`refer`] as words to go in a sentence: a thing named by what it is takes "the" ("the sandwich").
pub fn refer_words(sim: &Sim, observer: Ent, seen: Ent) -> String {
    if seen == observer {
        return "you".into();
    }
    let n = name(sim, observer, seen);
    let r = refer(sim, observer, seen).plain();
    if !n.noun.is_empty() && r == n.noun {
        format!("the {r}")
    } else {
        r
    }
}

/// What `observer` sees someone in the same place doing, naming only what of it is in view: "eating the
/// sandwich", "heading for the hall" (where they are going beyond that is not something one sees).
/// Speaking is social's to show.
fn doing_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if seen == observer || !life::is_person(sim, seen) {
        return;
    }
    if !in_sight(sim, observer, seen) {
        return;
    }
    let here = space::place_of(sim, observer);
    let Some(d) = crate::agency::doing(sim, seen) else {
        return;
    };
    let req = &d.request;
    if req.action == "base:speak" {
        return;
    }
    let in_view = |e: Ent| in_sight(sim, observer, e) || space::is_within(sim, e, seen);
    let words = if req.kind() == "base:go" {
        let next = req
            .targets
            .first()
            .and_then(|to| space::route(sim, here?, *to))
            .and_then(|legs| legs.first().map(|l| l.0));
        match next {
            Some(n) => format!("heading for {}", refer_words(sim, observer, n)),
            None => "walking".into(),
        }
    } else {
        let Some(vp) = present::verb_phrase(sim, req, &mut |e| {
            in_view(e).then(|| refer_words(sim, observer, e))
        }) else {
            return;
        };
        present::progressive(&vp)
    };
    p.glance("base:doing", "", Span::new().text(words).tone(Tone::Dim));
}

/// The colour of the nearest kind of `place` that gives one: what kind of place it is (a home, a shop, a
/// street, a green), for a place that gives no colour of its own.
fn kind_color(sim: &Sim, place: Ent) -> Option<Color> {
    let mut kind = space::kind_of(sim, place);
    for _ in 0..8 {
        let k = kind?;
        if let Some(c) = present::look(sim, k)
            .map(|l| l.color)
            .filter(|c| !c.is_empty())
        {
            return Some(c);
        }
        kind = space::kind_of(sim, k);
    }
    None
}

fn base_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if let Some(l) = present::look(sim, seen) {
        p.icon = l.icon;
        p.color = l.color;
        for t in l.tags {
            if let Some(r) = present::tag(sim, t) {
                p.tag(r);
            }
        }
        for para in l.prose {
            p.say(para);
        }
    }
    if p.color.is_empty() && space::is_place(sim, seen) {
        p.color = kind_color(sim, seen).unwrap_or_default();
    }
    if !space::is_place(sim, seen) && !life::is_person(sim, seen) {
        thing_view(sim, observer, seen, p);
    }
}

// ----- naming and referring ------------------------------------------------------------------------------

/// How an observer names something on its own, before telling it apart from anything around it: by a name
/// they know ("Hannah", "Millbrook Park") or by what it is ("a woman", "hall").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Naming {
    pub text: Rich,
    /// What it is, as a singular common noun with no article ("woman", "hall"), when `text` is not a
    /// name of its own; empty when it is.
    pub noun: String,
}

/// Where a [`Feature`]'s words go in a description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attach {
    /// In place of the article: "your", "Sam's".
    Det,
    /// Before the noun: "upstairs", "open".
    Pre,
    /// After the noun: "in the red coat", "with grey hair".
    Post,
}

/// Something about a thing, as the observer perceives or knows it, that can tell it apart from others of
/// its kind. Two things share a feature when its `key` and `value` match.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub key: String,
    pub value: String,
    pub words: String,
    pub attach: Attach,
    /// How readily people reach for it: lower first ("in the red coat" before "in her forties").
    pub rank: u8,
}

pub type Namer = Rc<dyn Fn(&Sim, Ent, Ent, &mut Naming)>;
pub type FeatureSource = Rc<dyn Fn(&Sim, Ent, Ent, &mut Vec<Feature>)>;

#[derive(Default)]
pub struct Namers {
    namers: Vec<Namer>,
    features: Vec<FeatureSource>,
}

/// Adds a way of naming things: a later namer may rename what an earlier one named.
pub fn add_namer(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Naming) + 'static) {
    sim.res_mut::<Namers>().namers.push(Rc::new(f));
}

/// Adds a source of features that tell things apart, from what the mod knows the observer perceives or
/// knows of them.
pub fn add_features(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Vec<Feature>) + 'static) {
    sim.res_mut::<Namers>().features.push(Rc::new(f));
}

/// How `observer` names `seen` on its own.
pub fn name(sim: &Sim, observer: Ent, seen: Ent) -> Naming {
    let mut n = Naming::default();
    if !sim.is_alive(seen) {
        return n;
    }
    for f in sim.res::<Namers>().namers.clone() {
        f(sim, observer, seen, &mut n);
    }
    n
}

/// What tells `seen` apart, to `observer`, the most telling first.
pub fn features(sim: &Sim, observer: Ent, seen: Ent) -> Vec<Feature> {
    let mut out = Vec::new();
    if !sim.is_alive(seen) {
        return out;
    }
    for f in sim.res::<Namers>().features.clone() {
        f(sim, observer, seen, &mut out);
    }
    out.sort_by_key(|f| f.rank);
    out
}

/// What `observer` perceives or knows of around them, which a reference must tell things apart from:
/// everything they can refer to, and where they are.
pub fn surroundings(sim: &Sim, observer: Ent) -> Vec<Ent> {
    let mut out: Vec<Ent> = crate::refer::referents(sim, observer)
        .into_iter()
        .map(|(e, _)| e)
        .collect();
    if let Some(here) = space::place_of(sim, observer) {
        out.push(here);
    }
    out
}

/// A description of `seen` that tells it apart from `others` (things the observer would name the same
/// way), with as few features as do it ("the woman in the red coat", "the upstairs hall", "Sam Okafor"):
/// each feature is used if it rules out something not yet ruled out. `None` when nothing tells them
/// apart.
pub fn describe_among(
    sim: &Sim,
    observer: Ent,
    seen: Ent,
    naming: &Naming,
    others: &[Ent],
) -> Option<String> {
    let mine = features(sim, observer, seen);
    if mine.is_empty() {
        return None;
    }
    let mut left: Vec<Vec<Feature>> = others
        .iter()
        .filter(|o| **o != seen)
        .map(|o| features(sim, observer, *o))
        .collect();
    let shares =
        |fs: &[Feature], f: &Feature| fs.iter().any(|g| g.key == f.key && g.value == f.value);
    let mut chosen: Vec<&Feature> = Vec::new();
    for f in &mine {
        if left.is_empty() {
            break;
        }
        if f.attach == Attach::Det && chosen.iter().any(|c| c.attach == Attach::Det) {
            continue;
        }
        if left.iter().any(|o| !shares(o, f)) {
            left.retain(|o| shares(o, f));
            chosen.push(f);
        }
    }
    if chosen.is_empty() {
        return None;
    }
    let words = |a: Attach| -> Vec<&str> {
        chosen
            .iter()
            .filter(|f| f.attach == a)
            .map(|f| f.words.as_str())
            .collect()
    };
    let mut parts: Vec<&str> = Vec::new();
    if naming.noun.is_empty() {
        let text = naming.text.plain();
        let mut out = vec![text.as_str()];
        out.extend(words(Attach::Post));
        return Some(out.join(" "));
    }
    let det = words(Attach::Det);
    parts.push(det.first().copied().unwrap_or("the"));
    parts.extend(words(Attach::Pre));
    parts.push(&naming.noun);
    parts.extend(words(Attach::Post));
    Some(parts.join(" "))
}

/// How `observer` refers to `seen` here and now: its name, or a description telling it apart from what
/// else around them they would name the same way.
pub fn refer(sim: &Sim, observer: Ent, seen: Ent) -> Rich {
    let n = name(sim, observer, seen);
    let key = n.text.plain();
    let others: Vec<Ent> = surroundings(sim, observer)
        .into_iter()
        .filter(|e| *e != seen && name(sim, observer, *e).text.plain() == key)
        .collect();
    if others.is_empty() {
        return n.text;
    }
    describe_among(sim, observer, seen, &n, &others)
        .map(Rich::text)
        .unwrap_or(n.text)
}

/// Percepts of `seen`, each named as `observer` would refer to it among everything around them and the
/// others asked about ([`refer`]).
pub fn perceive_all(sim: &Sim, observer: Ent, seen: &[Ent]) -> Vec<Percept> {
    let mut by_name: HashMap<String, Vec<Ent>> = HashMap::new();
    let mut all: Vec<Ent> = surroundings(sim, observer);
    all.extend_from_slice(seen);
    let mut done = HashSet::new();
    for e in all {
        if done.insert(e) && sim.is_alive(e) {
            by_name
                .entry(name(sim, observer, e).text.plain())
                .or_default()
                .push(e);
        }
    }
    seen.iter()
        .map(|&e| {
            let mut p = perceive(sim, observer, e);
            let n = name(sim, observer, e);
            if let Some(others) = by_name.get(&n.text.plain())
                && others.len() > 1
                && let Some(d) = describe_among(sim, observer, e, &n, others)
            {
                p.name = Rich::text(d);
            }
            p
        })
        .collect()
}

/// `seen` as a reference: its name, look and tags as one rich value naming it.
pub fn reference(sim: &Sim, observer: Ent, seen: Ent) -> Rich {
    let p = perceive(sim, observer, seen);
    Span::new()
        .of(p.name)
        .ent(seen)
        .icon(p.icon)
        .color(p.color)
        .into()
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Views::default());
    sim.insert_res(Namers::default());
    add_namer(sim, base_namer);
    add_features(sim, base_features);
    add_view(sim, base_view);
    add_view(sim, doing_view);
    add_access(sim, base_access);
    add_access(sim, crate::closure::access);
}
