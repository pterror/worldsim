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
use crate::rich::{Rich, Span, Tone};
use crate::{life, matter, space};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Percept {
    pub id: Ent,
    /// How the observer would name it.
    pub name: Rich,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Rich>,
    /// Paragraphs describing it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prose: Vec<Rich>,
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
    /// Adds a paragraph of description.
    pub fn say(&mut self, para: impl Into<Rich>) {
        let p = para.into();
        if !p.is_empty() {
            self.prose.push(p);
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
    p.access = access(sim, observer, seen);
    p.inside = known_contents(sim, observer, seen);
    let views = sim.res::<Views>().views.clone();
    for v in views {
        v(sim, observer, seen, &mut p);
    }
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
    if let Some(m) = v.try_cloned::<&matter::Make>() {
        let make = if m.model.is_empty() {
            m.brand
        } else {
            format!("{} {}", m.brand, m.model)
        };
        p.detail("base:make", "make", make);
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
        _ if mg > 0 => p.detail("base:weight", "weight", weight_words(mg)),
        _ => {}
    }
    if let Some(w) = v.try_cloned::<&matter::Wear>()
        && let Some((words, tone)) = wear_words(w.level)
    {
        p.glance("base:wear", "", Span::new().text(words).tone(tone));
    }
    // Shut is how cupboards and fridges are left; one notices one standing open.
    if let Some(c) = crate::closure::closure(sim, seen) {
        p.fact(
            "base:closure",
            "",
            Span::new()
                .text(if c.open { "open" } else { "closed" })
                .icon(if c.open {
                    "mdi:door-open"
                } else {
                    "mdi:door-closed"
                })
                .tone(Tone::Dim),
            if c.open { Weight::Glance } else { Weight::Detail },
        );
    }
    if let Some(s) = v.try_cloned::<&matter::Specs>() {
        for l in s.lines {
            p.detail("base:spec", &l.label, l.value);
        }
    }
    if let Some(o) = v.try_cloned::<&matter::Origin>() {
        origin_view(sim, observer, &o, p);
    }
}

/// Where a thing came from, as the observer would put it: "left over from Sunday, Maria's cooking".
fn origin_view(sim: &Sim, observer: Ent, o: &matter::Origin, p: &mut Percept) {
    let mut parts: Vec<Rich> = Vec::new();
    let mut head = o.how.clone();
    if sim.is_alive(o.of) && !p.id.view(&sim.world).has((flecs::IsA::ID, o.of.0)) {
        head = format!("{head} {}", life::display_name(sim, o.of));
    }
    parts.push(Rich::text(format!(
        "{head} {}",
        crate::calendar::spoken_day(o.when, sim.now())
    )));
    if sim.is_alive(o.by) {
        let who = if o.by == observer {
            Rich::text("by you")
        } else {
            Rich::seq([
                Rich::text("by "),
                Rich::ent(o.by, life::display_name(sim, o.by)),
            ])
        };
        parts.push(who);
    }
    if sim.is_alive(o.at) && space::is_place(sim, o.at) {
        parts.push(Rich::seq([
            Rich::text("at "),
            Rich::ent(o.at, life::display_name(sim, o.at)),
        ]));
    }
    p.detail("base:origin", "", Rich::join(parts, " "));
    let from: Vec<Rich> = o
        .from
        .iter()
        .filter(|k| sim.is_alive(**k))
        .map(|k| Rich::text(life::display_name(sim, *k)))
        .collect();
    if !from.is_empty() {
        p.detail("base:made_of", "made with", Rich::list(from));
    }
}

fn base_view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    p.name = Rich::text(life::display_name(sim, seen));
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
    if !space::is_place(sim, seen) && !life::is_person(sim, seen) {
        thing_view(sim, observer, seen, p);
    }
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
    add_view(sim, base_view);
    add_access(sim, base_access);
    add_access(sim, crate::closure::access);
}
