//! The shape of an action's requests, for whoever composes them (a client, a tool).
//!
//! A form is descriptive only: it says which targets, refs and params an action takes so that a client
//! can offer every request the action accepts, and pick candidates of the right kind. Whether a request
//! is valid is still decided by the action's own validation alone.
//!
//! A form is also a component (`base:Form`): on a def that an action takes as a `def` param (a speech act
//! for `base:speak`) it adds the slots that choice brings, so `tell` can take a statement while `greet`
//! takes nothing more. Params whose values come from the actor's situation or mind (statements they
//! hold, frames they know) are `pick` params, filled from a named [`Choices`] source a mod registers.
//!
//! Structured content (a proposition with terms that are entities, words or further propositions) is
//! described with `record`, `one_of`, `list` and `ref` params, and with named kinds ([`add_kind`]) where it
//! nests. Entities stay out of params: a `ref` param's value is the index of its entity in the request's
//! refs, where the composer puts it.

use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Form {
    /// Positional targets. A slot marked `many` takes every further target.
    #[serde(default)]
    pub targets: Vec<Slot>,
    /// What the action is about, if it takes refs: slots in order, each taking the next refs that fit it
    /// (a recipe, then whom it is for). Data may write one slot or a list.
    #[serde(
        default,
        deserialize_with = "one_or_many",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub refs: Vec<Slot>,
    #[serde(default)]
    pub params: Vec<Param>,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Slot>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(Slot),
        Many(Vec<Slot>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Slot {
    /// The word that connects the slot to the verb when the act is read as a sentence ("to", "into", "for");
    /// empty for what the verb acts on directly. For presenting only; never matched on.
    pub role: String,
    /// What fits the slot, for asking for it ("food", "recipe"). For presenting only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    /// Names (components or tags) of which a fitting entity has at least one. Empty: any entity.
    #[serde(default)]
    pub with_any: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub many: bool,
    /// The actor may fill it themselves (cooking for oneself), though what they can refer to leaves them
    /// out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub actor: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Param {
    pub key: String,
    #[serde(flatten)]
    pub kind: ParamKind,
    #[serde(default)]
    pub optional: bool,
    /// Something a person would never state when doing it (how much of a meal a dish is, how many
    /// servings when cooking for named people): the action infers it when it is left out
    /// ([`crate::agency::ActionDef::infer`]), so clients do not ask for it. Implies `optional`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub implicit: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamKind {
    Number {
        #[serde(default)]
        unit: String,
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
        #[serde(default)]
        default: Option<f64>,
    },
    Text,
    Flag,
    /// A moment on the world's clock, in ms since 1970 UTC.
    Time,
    Choice {
        options: Vec<String>,
    },
    /// The def id of an entity having at least one of these names (a speech act def for
    /// `base:SpeechAct`).
    Def {
        with_any: Vec<String>,
    },
    /// A value from the named choices source (`"mind:statements"`), as offered to the actor.
    Pick {
        source: String,
        #[serde(default)]
        many: bool,
    },
    /// An entity having at least one of these names (any entity if empty), added to the request's refs;
    /// the value is its index there.
    Ref {
        #[serde(default)]
        with_any: Vec<String>,
    },
    /// An object with these fields.
    Record {
        fields: Vec<Param>,
    },
    /// Exactly one of these, written as `{key: value}`. (Bare words are a `choice`.)
    OneOf {
        variants: Vec<Param>,
    },
    /// Any number of values of one kind, as an array.
    List {
        item: Box<ParamKind>,
    },
    /// A kind registered under this name with [`add_kind`], so that structures can nest.
    Named {
        name: String,
    },
}

/// Named param kinds, by name.
#[derive(Default)]
pub struct Kinds(pub BTreeMap<String, ParamKind>);

/// Registers a named param kind. Its name must be in the registering mod's namespace.
pub fn add_kind(sim: &mut Sim, name: &str, kind: ParamKind) -> anyhow::Result<()> {
    let ns = sim.namespace();
    if !ns.is_empty() && !name.starts_with(&format!("{ns}:")) {
        anyhow::bail!("mod {ns:?} may only add kinds in its namespace, got {name:?}");
    }
    let k = sim.res_mut::<Kinds>();
    if k.0.contains_key(name) {
        anyhow::bail!("kind {name:?} added twice");
    }
    k.0.insert(name.to_string(), kind);
    Ok(())
}

impl Form {
    pub fn new() -> Self {
        Form::default()
    }
    /// Adds a target slot for what the verb acts on directly: no connecting word, `hint` says what fits.
    pub fn object(mut self, hint: &str, with_any: &[&str]) -> Self {
        self.targets.push(Slot::object(hint, with_any));
        self
    }
    pub fn target(mut self, role: &str, with_any: &[&str]) -> Self {
        self.targets.push(Slot::new(role, with_any));
        self
    }
    pub fn slot(mut self, slot: Slot) -> Self {
        self.targets.push(slot);
        self
    }
    /// Adds a refs slot after any already there.
    pub fn refs(mut self, slot: Slot) -> Self {
        self.refs.push(slot);
        self
    }
    pub fn param(mut self, key: &str, kind: ParamKind, optional: bool) -> Self {
        self.params.push(Param {
            key: key.to_string(),
            kind,
            optional,
            implicit: false,
        });
        self
    }
    /// Adds a param the action infers when it is left out.
    pub fn implicit(mut self, key: &str, kind: ParamKind) -> Self {
        self.params.push(Param {
            key: key.to_string(),
            kind,
            optional: true,
            implicit: true,
        });
        self
    }
}

impl Slot {
    pub fn new(role: &str, with_any: &[&str]) -> Self {
        Slot {
            role: role.to_string(),
            hint: String::new(),
            with_any: with_any.iter().map(|s| s.to_string()).collect(),
            optional: false,
            many: false,
            actor: false,
        }
    }
    /// A slot for what the verb acts on directly, with `hint` saying what fits.
    pub fn object(hint: &str, with_any: &[&str]) -> Self {
        let mut s = Slot::new("", with_any);
        s.hint = hint.to_string();
        s
    }
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
    pub fn many(mut self) -> Self {
        self.many = true;
        self
    }
    /// The actor may fill it themselves.
    pub fn or_actor(mut self) -> Self {
        self.actor = true;
        self
    }
}

/// One value a `pick` param can take.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Choice {
    pub value: Value,
    /// How to present it ("Wei is kind"); never matched on.
    pub label: String,
    /// A heading to group it under, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

pub type ChoiceSource = Rc<dyn Fn(&Sim, Ent) -> Vec<Choice>>;

/// Named sources of choices for `pick` params, registered by the mods that own the values.
#[derive(Default)]
pub struct Choices {
    sources: BTreeMap<String, ChoiceSource>,
}

/// Registers a choices source. Its name must be in the registering mod's namespace.
pub fn add_choices(
    sim: &mut Sim,
    name: &str,
    f: impl Fn(&Sim, Ent) -> Vec<Choice> + 'static,
) -> anyhow::Result<()> {
    let ns = sim.namespace();
    if !ns.is_empty() && !name.starts_with(&format!("{ns}:")) {
        anyhow::bail!("mod {ns:?} may only add choices in its namespace, got {name:?}");
    }
    let c = sim.res_mut::<Choices>();
    if c.sources.contains_key(name) {
        anyhow::bail!("choices {name:?} added twice");
    }
    c.sources.insert(name.to_string(), Rc::new(f));
    Ok(())
}

/// What `actor` may choose from source `name`; `None` if no such source exists.
pub fn choices(sim: &Sim, name: &str, actor: Ent) -> Option<Vec<Choice>> {
    let f = sim.res::<Choices>().sources.get(name).cloned()?;
    Some(f(sim, actor))
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Form>("base:Form")?;
    sim.world
        .component::<Form>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.insert_res(Choices::default());
    sim.insert_res(Kinds::default());
    Ok(())
}
