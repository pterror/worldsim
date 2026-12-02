//! How things, verbs and refusals are presented to people, as data any mod or setting can supply.
//!
//! - [`Look`] on a kind (or a thing): its icon, colour, tags and prose description. Kinds inherit it, so a
//!   setting's groceries get the look of the food kinds they are `is_a`.
//! - [`TagDef`] on a tag def (`food:tag/vegetable`): how the tag reads and looks.
//! - [`Verb`] on a def: how an action reads to a person (`body:pee` is "pee") and its icon.
//! - [`Reason`] on a def: what a refusal code means to the person refused ("You can't reach that.").
//!
//! None of these are matched on: identity stays with ids, codes and def ids.

use crate::Refusal;
use crate::agency::ActionRequest;
use crate::rich::{Color, Rich, Span};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Look {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Color::is_empty")]
    pub color: Color,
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
    /// How doing it is said, as a verb phrase in the infinitive with `{t0}`, `{t1}` … for its targets
    /// ("get some sleep", "watch something on {t0}"); empty when the label followed by the form's slots,
    /// each with its role, reads right ("go to the park").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phrase: String,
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

/// Every verb presentation.
pub fn verbs(sim: &Sim) -> Vec<Verb> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Verb>(|_, v| out.push(v.clone()));
    out
}

/// The verb presenting what `req` is: its affordance or operation, and for an action taking a def param
/// (a speech act) the verb fixing the def it names.
pub fn verb_of(sim: &Sim, req: &ActionRequest) -> Option<Verb> {
    let kind = req.kind();
    let mut plain = None;
    let mut fixed = None;
    sim.world.each_entity::<&Verb>(|_, v| {
        if v.action != kind {
            return;
        }
        match v.with {
            None if plain.is_none() => plain = Some(v.clone()),
            Some(d) if fixed.is_none() => {
                let named = sim.defs.name_of(d);
                let given = req.params.as_object().is_some_and(|m| {
                    m.values()
                        .any(|x| x.as_str().is_some_and(|s| Some(s) == named))
                });
                if given {
                    fixed = Some(v.clone());
                }
            }
            _ => {}
        }
    });
    fixed.or(plain)
}

/// `req` as a verb phrase in the infinitive ("go to the park", "get some sleep"), from its verb's
/// presentation and its action's form, naming each entity with `name`. An entity `name` gives no words
/// for, and a slot left empty, go unsaid with the word joining them. `None` when no verb presents it.
pub fn verb_phrase(
    sim: &Sim,
    req: &ActionRequest,
    name: &mut dyn FnMut(Ent) -> Option<String>,
) -> Option<String> {
    let verb = verb_of(sim, req)?;
    if !verb.phrase.is_empty() {
        let mut words: Vec<String> = Vec::new();
        for w in verb.phrase.split(' ') {
            let slot = w
                .strip_prefix("{t")
                .and_then(|r| r.strip_suffix('}'))
                .and_then(|i| i.parse::<usize>().ok());
            match slot {
                None => words.push(w.to_string()),
                Some(i) => match req.targets.get(i).copied().and_then(&mut *name) {
                    Some(n) => words.push(n),
                    None => {
                        if words.len() > 1 {
                            words.pop();
                        }
                    }
                },
            }
        }
        return Some(words.join(" "));
    }
    let mut parts = vec![verb.label.clone()];
    let form = crate::agency::def(sim, req.kind()).and_then(|d| d.form.clone());
    let mut targets = req.targets.iter().copied();
    let mut refs = req.refs.iter().copied();
    let mut slot = |parts: &mut Vec<String>, role: &str, ents: Vec<Ent>| {
        let names: Vec<String> = ents.into_iter().filter_map(&mut *name).collect();
        if names.is_empty() {
            return;
        }
        let list = crate::rich::Rich::list(names.into_iter().map(crate::rich::Rich::text));
        let words = list.plain();
        parts.push(if role.is_empty() {
            words
        } else {
            format!("{role} {words}")
        });
    };
    match form {
        Some(f) => {
            for s in &f.targets {
                let ents: Vec<Ent> = if s.many {
                    targets.by_ref().collect()
                } else {
                    targets.next().into_iter().collect()
                };
                slot(&mut parts, &s.role, ents);
            }
            for s in &f.refs {
                let ents: Vec<Ent> = if s.many {
                    refs.by_ref().collect()
                } else {
                    refs.next().into_iter().collect()
                };
                slot(&mut parts, &s.role, ents);
            }
        }
        None => slot(&mut parts, "", targets.collect()),
    }
    Some(parts.join(" "))
}

/// A verb phrase in the progressive ("going to the park" from "go to the park"): its first word in its
/// -ing form.
pub fn progressive(vp: &str) -> String {
    let (head, rest) = vp.split_once(' ').unwrap_or((vp, ""));
    let ing = ing_form(head);
    if rest.is_empty() {
        ing
    } else {
        format!("{ing} {rest}")
    }
}

fn ing_form(verb: &str) -> String {
    const DOUBLED: &[&str] = &[
        "put", "get", "sit", "cut", "hit", "run", "shop", "chop", "stop", "set", "let", "swim",
        "dig", "jog", "nap", "rub", "grab", "plan", "drop", "skip", "tip", "wrap", "mop", "pat",
        "hug", "nod", "beg", "trim", "slip", "stir", "spit",
    ];
    if DOUBLED.contains(&verb) {
        let last = verb.chars().last().unwrap_or_default();
        return format!("{verb}{last}ing");
    }
    if let Some(stem) = verb.strip_suffix("ie") {
        return format!("{stem}ying");
    }
    if verb.len() > 2
        && verb.ends_with('e')
        && !verb.ends_with("ee")
        && !verb.ends_with("ye")
        && !verb.ends_with("oe")
    {
        return format!("{}ing", &verb[..verb.len() - 1]);
    }
    format!("{verb}ing")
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
/// say it). Returns `None` to leave it to others. It is only given requests whose actor and every entity
/// exist.
pub type Phraser = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> Option<Rich>>;

#[derive(Default)]
pub struct Phrasers(Vec<Phraser>);

/// Adds a way of wording requests. A mod words the requests whose content it understands.
pub fn add_phraser(sim: &mut Sim, f: impl Fn(&Sim, Ent, &ActionRequest) -> Option<Rich> + 'static) {
    sim.res_mut::<Phrasers>().0.push(Rc::new(f));
}

/// How `actor` would put `req` in words, from the first phraser that knows. A request naming something that
/// no longer exists (food eaten up since) is not worded.
pub fn phrase(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<Rich> {
    if !sim.is_alive(actor) || !req.involved().all(|e| sim.is_alive(e)) {
        return None;
    }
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
