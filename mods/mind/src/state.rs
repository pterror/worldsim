//! The mind mod's state and the operations every part of it shares: finding the node for an entity,
//! keeping statements within the minor/adult invariant, feeling, and publishing a person's state.

use crate::affect::{EMOTIONS, Emotion, Feel};
use crate::data::Catalog;
use crate::health::Wellbeing;
use crate::lexicon::{Cultural, NodeData, NodeId, Statement, fnv, key_of};
use crate::memory::{Graph, Mind, Ref, minutes};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use worldsim_base::population::Member;
use worldsim_base::{Refusal, calendar, invariant, life};
use worldsim_engine::{Ent, EventKind, Sim};

pub struct Kinds {
    pub setup: EventKind,
    pub intrusion: EventKind,
    pub daily: EventKind,
    pub rem: EventKind,
}

/// What the mind mod has from registration and data rather than as state: its event kinds and the
/// catalog read from its data. A resource.
pub struct Derived {
    pub kinds: Kinds,
    pub catalog: Rc<Catalog>,
    pub catalog_loaded: bool,
}

/// The mind mod's state: the lexicon, the culture's shared associations and every individual's mind. A
/// singleton (`mind:Minds`).
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct Minds {
    pub lex: crate::lexicon::Lexicon,
    pub shared: Graph,
    pub people: HashMap<Ent, Mind>,
    pub feelings: [NodeId; EMOTIONS],
    /// Whether the shared associations from data are in the lexicon and `shared`.
    pub shared_built: bool,
    /// What each actor's current action involves, taken when it starts: an action may consume what it
    /// acts on (eating deletes the food), and it is still remembered as what it was.
    pub seen: HashMap<Ent, crate::perceive::Seen>,
}

impl Default for Minds {
    fn default() -> Self {
        let mut lex = crate::lexicon::Lexicon::default();
        let feelings = Emotion::ALL.map(|e| lex.concept(&e.concept()));
        Minds {
            lex,
            shared: Graph::default(),
            people: HashMap::new(),
            feelings,
            shared_built: false,
            seen: HashMap::new(),
        }
    }
}

impl Minds {
    /// Approximate heap use of everything the mind mod keeps, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.lex.heap_bytes()
            + self.shared.heap_bytes()
            + self
                .people
                .values()
                .map(|m| m.heap_bytes() + std::mem::size_of::<Mind>())
                .sum::<usize>()
    }
}

pub fn minds(sim: &Sim) -> &Minds {
    sim.single::<Minds>()
}

pub fn minds_mut(sim: &mut Sim) -> &mut Minds {
    sim.single_mut::<Minds>()
}

pub fn kinds(sim: &Sim) -> &Kinds {
    &sim.res::<Derived>().kinds
}

/// The catalog read from data; empty until [`load_catalog`].
pub fn catalog(sim: &Sim) -> &Rc<Catalog> {
    &sim.res::<Derived>().catalog
}

pub fn catalog_loaded(sim: &Sim) -> bool {
    sim.res::<Derived>().catalog_loaded
}

pub fn now_min(sim: &Sim) -> crate::lexicon::Minutes {
    minutes(sim.now())
}

/// Reads the catalog from data. Runs once the world is in place, new or restored.
pub fn load_catalog(sim: &mut Sim) {
    if catalog_loaded(sim) {
        return;
    }
    let catalog = Catalog::load(sim);
    let d = sim.res_mut::<Derived>();
    d.catalog = Rc::new(catalog);
    d.catalog_loaded = true;
}

/// Reads the catalog and, in a world that does not have them yet, builds the shared associations from
/// data. Runs once, after data has loaded, or earlier when a mind is set up before then.
pub fn ensure_loaded(sim: &mut Sim) {
    load_catalog(sim);
    if minds(sim).shared_built {
        return;
    }
    let catalog = catalog(sim).clone();
    let mut sexual: Vec<String> = Vec::new();
    for d in sim.res::<worldsim_base::agency::Actions>().defs() {
        if d.sexual {
            sexual.push(d.id.clone());
        }
    }
    sim.world
        .each_entity::<&worldsim_base::builtin::SpeechAct>(|e, a| {
            if a.sexual
                && let Some(n) = sim.defs.name_of(Ent::from(e))
            {
                sexual.push(n.to_string());
            }
        });
    let links = catalog.links.clone();
    let cultural = catalog.cultural.clone();
    {
        let m = minds_mut(sim);
        m.shared_built = true;
        for s in sexual {
            let c = m.lex.concept(&s);
            m.lex.mark_sexual(c);
        }
    }
    // Cultural items first, so that links naming one find its node rather than a plain entity node.
    let nodes: Vec<NodeId> = cultural
        .iter()
        .map(|(id, ent, item)| cultural_node(sim, id, *ent, item))
        .collect();
    for ((_, _, item), node) in cultural.iter().zip(nodes) {
        let meaning: Vec<NodeId> = item.meaning.iter().map(|n| name_node(sim, n)).collect();
        let features: Vec<NodeId> = item.features.iter().map(|n| name_node(sim, n)).collect();
        let m = minds_mut(sim);
        for x in meaning.into_iter().chain(features) {
            m.shared.link(Ref::node(node), Ref::node(x), 0.3);
        }
        if !item.content.is_empty() {
            crate::culture::load_work(sim, node, item);
        }
    }
    for l in links {
        let a = name_node(sim, &l.a);
        let b = name_node(sim, &l.b);
        minds_mut(sim).shared.link(Ref::node(a), Ref::node(b), l.w);
    }
}

/// The node of a data-defined cultural item.
pub fn cultural_node(
    sim: &mut Sim,
    def: &str,
    ent: Ent,
    item: &crate::data::CulturalItem,
) -> NodeId {
    if let Some(n) = minds(sim).lex.node_of_ent(ent) {
        return n;
    }
    let kind = minds_mut(sim).lex.concept(&item.kind);
    let meaning: Vec<NodeId> = item.meaning.iter().map(|n| name_node(sim, n)).collect();
    let derived_from = if item.derived_from.is_empty() {
        NodeId::NONE
    } else {
        name_node(sim, &item.derived_from)
    };
    let m = minds_mut(sim);
    let node = m.lex.cultural(
        Cultural {
            kind,
            form: item.form.clone(),
            meaning,
            derived_from,
            content: NodeId::NONE,
        },
        Some(fnv(def.as_bytes())),
    );
    m.lex.alias(ent, node);
    node
}

/// A name from data: a def id stands for that entity, anything else is a concept.
pub fn name_node(sim: &mut Sim, name: &str) -> NodeId {
    match sim.def(name) {
        Some(e) => node_of(sim, e),
        None => minds_mut(sim).lex.concept(name),
    }
}

fn stable(sim: &Sim, e: Ent) -> u64 {
    match sim.defs.name_of(e) {
        Some(n) => fnv(n.as_bytes()),
        None => e.0,
    }
}

/// What makes an entity the same across resolution changes. People folded into a population and
/// refined again keep their key: it is built from the population, cohort and slot, as their name and
/// birthday are.
pub fn entity_key(sim: &Sim, e: Ent) -> u64 {
    if let Some(n) = sim.defs.name_of(e) {
        return fnv(n.as_bytes());
    }
    if !sim.is_alive(e) {
        return key_of(&[0x1D1D, e.0]);
    }
    let v = e.view(&sim.world);
    if let Some(m) = v.try_cloned::<&Member>() {
        let plan = v
            .try_cloned::<&worldsim_base::body::Body>()
            .map(|b| stable(sim, b.plan))
            .unwrap_or(0);
        let year = life::born(sim, e)
            .map(|b| calendar::to_civil(b).year as u64)
            .unwrap_or(0);
        return key_of(&[stable(sim, m.population), plan, year, m.slot as u64]);
    }
    key_of(&[0x1D1D, e.0])
}

/// The key the member in `slot` of a coarse population's cohort (`plan`, `born_year`) has once refined:
/// what [`entity_key`] gives them then.
pub fn member_key(sim: &Sim, scope: Ent, plan: Ent, born_year: i32, slot: u32) -> u64 {
    key_of(&[
        stable(sim, scope),
        stable(sim, plan),
        born_year as u64,
        slot as u64,
    ])
}

/// The kind an instance was made from (`town:item/sandwich` for a sandwich from the fridge).
pub fn kind_of(sim: &Sim, e: Ent) -> Option<Ent> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world)
        .target(flecs::IsA::ID, 0)
        .map(Ent::from)
        .filter(|k| sim.defs.name_of(*k).is_some())
}

/// The node standing for an entity. People and defined things are themselves; an instance with no def
/// of its own is remembered as its kind ("a sandwich"), which is how people remember most objects and
/// keeps memory from filling with one node per sandwich.
pub fn node_of(sim: &mut Sim, e: Ent) -> NodeId {
    if let Some(n) = minds(sim).lex.node_of_ent(e) {
        return n;
    }
    if sim.is_alive(e)
        && !life::is_person(sim, e)
        && sim.defs.name_of(e).is_none()
        && let Some(kind) = kind_of(sim, e)
    {
        return node_of(sim, kind);
    }
    let key = entity_key(sim, e);
    minds_mut(sim).lex.entity(key, e)
}

/// The node for an entity without creating one.
pub fn find_node(sim: &Sim, e: Ent) -> Option<NodeId> {
    let m = minds(sim);
    m.lex.node_of_ent(e).or_else(|| {
        if sim.is_alive(e) && !life::is_person(sim, e) && sim.defs.name_of(e).is_none() {
            kind_of(sim, e).and_then(|k| m.lex.node_of_ent(k))
        } else {
            None
        }
    })
}

/// Fails unless every entity a node refers to may be involved in something sexual now. Fail-closed:
/// people who exist only in minds, or are not individuals now, cannot be.
fn check_node(sim: &Sim, n: NodeId) -> Result<(), Refusal> {
    let lex = &minds(sim).lex;
    match lex.get(n) {
        NodeData::Entity { ent, .. } if ent.is_none() => Err(Refusal::new(
            "base:age_unknown",
            "someone who is not an individual now",
        )),
        NodeData::Entity { ent, .. } => invariant::check(sim, [*ent]),
        NodeData::Abstract { .. } => Err(Refusal::new(
            "base:age_unknown",
            "someone who exists only in a memory",
        )),
        _ => Ok(()),
    }
}

/// Interns a statement, refusing a sexual one that would involve a minor or anyone whose age cannot be
/// checked. The statement is not held; holding it is what traces do.
pub fn statement(sim: &mut Sim, s: Statement) -> Result<NodeId, Refusal> {
    if minds(sim).lex.is_sexual(s.pred) {
        check_node(sim, s.subj)?;
        check_node(sim, s.obj)?;
        for f in minds(sim).lex.frame_chain(s.frame) {
            if !f.owner.is_none() && f.kind == crate::lexicon::FrameKind::Dream {
                check_node(sim, f.owner)?;
            }
        }
    }
    Ok(minds_mut(sim).lex.statement(s))
}

/// Whether `who` may hold `content`: nobody under 18 holds anything sexual.
pub fn may_hold(sim: &Sim, who: Ent, content: NodeId) -> Result<(), Refusal> {
    let lex = &minds(sim).lex;
    if let Some(s) = lex.statement_of(content)
        && lex.is_sexual(s.pred)
    {
        invariant::check(sim, [who])?;
    }
    Ok(())
}

pub fn mood_base(mind: &Mind, now: crate::lexicon::Minutes) -> f32 {
    (mind.personality.mood_baseline() + mind.health.mood_shift(now)).clamp(-1.0, 1.0)
}

pub fn arousal_base(mind: &Mind, now: crate::lexicon::Minutes) -> f32 {
    (mind.personality.arousal_baseline() + 0.25 * mind.health.anxiety(&mind.personality, now))
        .clamp(0.0, 1.0)
}

/// Feels something: the emotion, scaled by personality, with what negative feeling does to stress and
/// fear to anxiety. Returns the intensity actually felt.
pub fn feel_in(mind: &mut Mind, f: Feel, now: crate::lexicon::Minutes) -> f32 {
    let negative = f.emotion.valence() < 0.0;
    let react = if negative {
        mind.personality.negative_reactivity()
    } else {
        mind.personality.positive_reactivity()
    };
    let i = (f.intensity * react).clamp(0.0, 1.0);
    if i <= 0.0 {
        return 0.0;
    }
    let mb = mood_base(mind, now);
    let ab = arousal_base(mind, now);
    mind.affect.feel(f.emotion, i, now, mb, ab);
    if negative {
        mind.day.negative += i;
        if f.emotion != Emotion::Sadness || i > 0.5 {
            mind.health.add_stress(now, 0.25 * i);
        }
        if f.emotion == Emotion::Fear {
            let p = mind.personality;
            mind.health.add_anxiety(&p, now, 0.3 * i);
        }
    } else {
        mind.day.positive += i;
    }
    i
}

pub fn feel(sim: &mut Sim, who: Ent, f: Feel) -> f32 {
    let now = now_min(sim);
    let i = match minds_mut(sim).people.get_mut(&who) {
        Some(m) => feel_in(m, f, now),
        None => return 0.0,
    };
    sync(sim, who);
    i
}

/// Publishes a person's state as [`Wellbeing`].
pub fn sync(sim: &mut Sim, who: Ent) {
    let now = now_min(sim);
    let Some(m) = minds(sim).people.get(&who) else {
        return;
    };
    let dominant = m.affect.dominant(now, 0.15);
    let w = Wellbeing {
        mood: m.affect.mood(now, mood_base(m, now)),
        arousal: m.affect.arousal(now, arousal_base(m, now)),
        feeling: dominant.map(|(e, _)| e.name().to_string()),
        feeling_level: dominant.map(|(_, v)| v).unwrap_or(0.0),
        stress: m.health.stress(now),
        anxiety: m.health.anxiety(&m.personality, now),
        depression: m.health.depression,
        grief: m.health.grief_level(now),
        trauma: m.health.trauma,
    };
    if sim.is_alive(who) {
        who.view(&sim.world).set(w);
    }
}
