//! How things, verbs and refusals are presented to people, as data any mod or setting can supply.
//!
//! - [`Look`] on a kind (or a thing): its icon, colour, tags and prose description. Kinds inherit it, so a
//!   setting's groceries get the look of the food kinds they are `is_a`.
//! - [`TagDef`] on a tag def (`food:tag/vegetable`): how the tag reads and looks.
//! - [`Verb`] on a def: how an action reads to a person (`body:pee` is "pee"), its icon, the group of
//!   verbs it belongs to (a def with [`TagDef`]) and how prominent it is among them.
//! - [`Reason`] on a def: what a refusal code means to the person refused ("You can't reach that.").
//!
//! None of these are matched on: identity stays with ids, codes and def ids.

use crate::Refusal;
use crate::agency::ActionRequest;
use crate::rich::{Rich, Span};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Look {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    /// Tag defs, each with [`TagDef`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Ent>,
    /// Paragraphs describing it, for whoever looks at it closely.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prose: Vec<Rich>,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TagDef {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Verb {
    /// The action id.
    pub action: String,
    /// For an action taking a def param (a speech act for `base:speak`): the def this verb fixes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<Ent>,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// A def with [`TagDef`] naming the group of verbs this belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Ent>,
    /// How prominent it is in its group: higher first. Everyday verbs are high, rare ones low.
    #[serde(default)]
    pub rank: i32,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Reason {
    pub code: String,
    /// In the second person, as the refused person would be told.
    pub say: String,
}

/// The look of `e`, its own or its kind's.
pub fn look(sim: &Sim, e: Ent) -> Option<Look> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Look>()
}

/// A tag def as a rendered tag.
pub fn tag(sim: &Sim, def: Ent) -> Option<Rich> {
    let t = def.view(&sim.world).try_cloned::<&TagDef>()?;
    Some(
        Span::new()
            .tag()
            .text(t.label)
            .icon(t.icon)
            .color(t.color)
            .into(),
    )
}

/// Every verb presentation, with the group's own presentation resolved.
pub fn verbs(sim: &Sim) -> Vec<(Verb, Option<TagDef>)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Verb>(|_, v| out.push(v.clone()));
    out.into_iter()
        .map(|v| {
            let g = v
                .group
                .filter(|g| sim.is_alive(*g))
                .and_then(|g| g.view(&sim.world).try_cloned::<&TagDef>());
            (v, g)
        })
        .collect()
}

/// What a refusal means to the person refused, if any mod says.
pub fn explain(sim: &Sim, r: &Refusal) -> Option<String> {
    if !r.say.is_empty() {
        return Some(r.say.clone());
    }
    let mut found = None;
    sim.world.each_entity::<&Reason>(|_, x| {
        if found.is_none() && x.code == r.code {
            found = Some(x.say.clone());
        }
    });
    found
}

/// Words a request as the actor would put it, if this phraser knows how (a speech act as the speaker would
/// say it). Returns `None` to leave it to others.
pub type Phraser = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> Option<Rich>>;

#[derive(Default)]
pub struct Phrasers(Vec<Phraser>);

/// Adds a way of wording requests. A mod words the requests whose content it understands.
pub fn add_phraser(sim: &mut Sim, f: impl Fn(&Sim, Ent, &ActionRequest) -> Option<Rich> + 'static) {
    sim.res_mut::<Phrasers>().0.push(Rc::new(f));
}

/// How `actor` would put `req` in words, from the first phraser that knows.
pub fn phrase(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<Rich> {
    let list = sim.res::<Phrasers>().0.clone();
    list.iter().find_map(|f| f(sim, actor, req))
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Look>("base:Look")?;
    sim.insert_res(Phrasers::default());
    sim.world
        .component::<Look>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.component::<TagDef>("base:TagDef")?;
    sim.component::<Verb>("base:Verb")?;
    sim.component::<Reason>("base:Reason")?;
    Ok(())
}
