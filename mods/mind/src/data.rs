//! Setting content the mind reads from data, and the catalog built from it at load.
//!
//! - `mind:Episode` on a def: a kind of life event a generated past can contain.
//! - `mind:CulturalItem` on a def: a song, show, meme, phrase or bit of slang of its time, with how it
//!   spread.
//! - `mind:Reaction` on a speech act def, or on any def naming an action: how the actor, the target and
//!   witnesses feel about it, and what it evokes.
//! - `mind:Setting` on places: what kind of setting a generated past may use them as.
//! - `mind:Links` on any def: associations the whole culture shares (the smell of sunscreen and summer).
//! - `mind:Taste` on a def and `mind:Features` on kinds: see [`crate::likes`].
//!
//! Names in these components are concept names (`mind:smell/sunscreen`) or def ids
//! (`town:place/park`); a name that is a def id stands for that entity.

use crate::affect::Feel;
use crate::likes::Taste;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use worldsim_engine::{Ent, Sim};

fn one() -> f32 {
    1.0
}

/// A kind of life event for generated pasts.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Episode {
    /// The concept for what happened (`mind:life/learned_to_swim`).
    pub what: String,
    /// Ages in years between which it can happen.
    pub ages: [f32; 2],
    /// Chance that a life contains it, once old enough.
    #[serde(default = "one")]
    pub chance: f32,
    /// Roles of the people involved (`mind:role/grandparent`); the first is the statement's object.
    #[serde(default)]
    pub with: Vec<String>,
    /// Kind of setting (`home`, `school`, `outdoors`); see [`Setting`].
    #[serde(default)]
    pub setting: String,
    /// Concepts and items it is bound up with: smells, songs, objects.
    #[serde(default)]
    pub cues: Vec<String>,
    pub feel: Option<Feel>,
    /// Times a recurring experience happened over the age range (Sunday dinners), 0 for a one-off.
    #[serde(default)]
    pub recurring: u16,
    /// Chance it left a trauma.
    #[serde(default)]
    pub trauma: f32,
    /// The first person in `with` dies in it.
    #[serde(default)]
    pub loss: bool,
    /// Times a year it is retold or thought back on.
    #[serde(default)]
    pub retold: f32,
    /// Only one episode of the same group happens in a life (one wedding to a first spouse).
    #[serde(default)]
    pub group: String,
    /// Features it makes liked (positive) or disliked (negative): `[["mind:taste/home_cooking", 0.6]]`.
    #[serde(default)]
    pub likes: Vec<(String, f32)>,
    /// How the person recounts it, in the second person. An episode without it is left out of a
    /// recounted past ([`crate::past::recount`]).
    #[serde(default)]
    pub told: Vec<ToldPart>,
}

/// Part of how an episode is recounted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum ToldPart {
    Words(String),
    /// Someone in it by role: `as` (what they are to the person, "your dad") then their name, unless
    /// `name` is false (a stranger).
    Role {
        role: String,
        #[serde(rename = "as")]
        what: String,
        #[serde(default = "yes")]
        name: bool,
    },
}

fn yes() -> bool {
    true
}

/// A cultural item of its time.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CulturalItem {
    /// `mind:culture/song`, `mind:culture/slang`, `mind:culture/meme`, `mind:culture/work`, ...
    pub kind: String,
    pub form: String,
    /// Year it appeared.
    pub year: i32,
    /// Share of the people in `ages` at its peak who come to know it.
    #[serde(default = "one")]
    pub reach: f32,
    /// Years for it to spread to half its reach.
    #[serde(default = "one")]
    pub spread_years: f32,
    /// Ages at which people pick it up when it appears; younger and older people mostly don't.
    #[serde(default = "all_ages")]
    pub ages: [f32; 2],
    /// How people who picked it up feel about it, -1 to 1.
    #[serde(default)]
    pub valence: f32,
    /// What it means or refers to.
    #[serde(default)]
    pub meaning: Vec<String>,
    /// The def of the item it derives from.
    #[serde(default)]
    pub derived_from: String,
    /// Features for liking (`mind:genre/pop`).
    #[serde(default)]
    pub features: Vec<String>,
    /// For a work: statements true in its fiction, as `[subject, predicate, object]` names.
    #[serde(default)]
    pub content: Vec<[String; 3]>,
}

fn all_ages() -> [f32; 2] {
    [0.0, 200.0]
}

/// How people react to an action or speech act. On a speech act def it applies to that act; elsewhere
/// it applies to the action named in `action`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Reaction {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub actor: Option<Feel>,
    #[serde(default)]
    pub target: Option<Feel>,
    #[serde(default)]
    pub witness: Option<Feel>,
    /// Concepts it evokes (eating evokes the smell of food).
    #[serde(default)]
    pub cues: Vec<String>,
    /// The actor tastes the target: their innate taste for its features is what they feel.
    #[serde(default)]
    pub taste: bool,
    /// Not worth remembering (waiting).
    #[serde(default)]
    pub ignore: bool,
    /// The action is sleeping: dreams happen during it, memory consolidates at its end.
    #[serde(default)]
    pub sleep: bool,
    /// The action is social contact for the actor and targets.
    #[serde(default)]
    pub social: bool,
    /// The actor's own experience is recorded by the mod that knows how it felt (food records a meal
    /// with the liking its palate gave it); only others present encode it from here.
    #[serde(default)]
    pub witness_only: bool,
}

/// What a generated past may use a place as.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Setting {
    pub kinds: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Link {
    pub a: String,
    pub b: String,
    /// Share of `a`'s outflow towards `b` (and back), 0–1.
    pub w: f32,
}

/// Associations shared by the culture.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Links {
    pub list: Vec<Link>,
}

/// Everything above, gathered once after data has loaded.
#[derive(Default)]
pub struct Catalog {
    pub seed: u64,
    /// By def id, sorted so generation is independent of load order.
    pub episodes: Vec<(String, Episode)>,
    pub cultural: Vec<(String, Ent, CulturalItem)>,
    pub reactions: HashMap<String, Reaction>,
    pub tastes: HashMap<String, Taste>,
    /// Places by setting kind, sorted by def id.
    pub settings: HashMap<String, Vec<Ent>>,
    pub links: Vec<Link>,
    /// Given names, for labelling people who exist only in a past.
    pub names: Vec<String>,
    pub family_names: Vec<String>,
}

impl Catalog {
    pub fn load(sim: &Sim) -> Catalog {
        let mut c = Catalog {
            seed: sim
                .world
                .try_cloned::<&worldsim_base::WorldStart>()
                .map(|w| w.seed)
                .unwrap_or(0),
            ..Default::default()
        };
        let name = |e: Ent| sim.defs.name_of(e).map(str::to_string);
        sim.world.each_entity::<&Episode>(|e, ep| {
            if let Some(n) = name(Ent::from(e)) {
                c.episodes.push((n, ep.clone()));
            }
        });
        c.episodes.sort_by(|a, b| a.0.cmp(&b.0));
        sim.world.each_entity::<&CulturalItem>(|e, item| {
            if let Some(n) = name(Ent::from(e)) {
                c.cultural.push((n, Ent::from(e), item.clone()));
            }
        });
        c.cultural.sort_by(|a, b| a.0.cmp(&b.0));
        sim.world.each_entity::<&Reaction>(|e, r| {
            let key = if r.action.is_empty() {
                name(Ent::from(e))
            } else {
                Some(r.action.clone())
            };
            if let Some(k) = key {
                c.reactions.insert(k, r.clone());
            }
        });
        sim.world.each_entity::<&Taste>(|_, t| {
            c.tastes.insert(t.feature.clone(), t.clone());
        });
        sim.world.each_entity::<&Setting>(|e, s| {
            for k in &s.kinds {
                c.settings.entry(k.clone()).or_default().push(Ent::from(e));
            }
        });
        for places in c.settings.values_mut() {
            places.sort_by_key(|p| sim.defs.name_of(*p).map(str::to_string));
        }
        sim.world
            .each_entity::<&Links>(|_, l| c.links.extend(l.list.iter().cloned()));
        c.links.sort_by(|a, b| (&a.a, &a.b).cmp(&(&b.a, &b.b)));
        if let Some(pool) = sim
            .world
            .try_cloned::<&worldsim_base::population::NamePool>()
        {
            for g in pool.given {
                c.names.extend(g.names);
            }
            c.family_names = pool.family;
        }
        c
    }

    pub fn reaction(&self, action: &str) -> Option<&Reaction> {
        self.reactions.get(action)
    }

    pub fn is_sleep(&self, action: &str) -> bool {
        self.reaction(action).is_some_and(|r| r.sleep)
    }
}
