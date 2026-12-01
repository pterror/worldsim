//! The mind area: memory and associations, emotion and mood, personality, likes, mental health, sleep
//! and dreams, perception into memory, and generated pasts, for NPCs with inner lives.
//!
//! # One representation
//!
//! Memories, beliefs, lies, fiction, memes, slang, in-jokes and private memes are one representation
//! ([`lexicon`], [`memory`]), not several systems:
//!
//! - **Items**: anything that can be thought about. World entities, concepts, people and places that
//!   exist only in someone's past, and cultural items (a word, a phrase, a meme, a song, a work), which
//!   have a form, links to what they mean and the item they derive from.
//! - **Statements in frames**: a statement relates items; its frame says where it holds (reality, a
//!   work's fiction, a hypothetical, a dream, someone's belief or claim). Frames nest.
//! - **Traces**: a person's mind is a set of traces, each holding an experience, a statement in a frame
//!   or a cultural item, with its source (lived, told by someone, seen in a work, dreamed, generated),
//!   confidence, emotional weight, and the presentation history ACT-R base-level activation needs.
//! - **Associations** are edges of one graph over items and traces. Activation spreads over several
//!   steps, carried in proportion to learned edge strength; the fan effect lives in learning
//!   (competition), not in a spread-time penalty; co-activation creates plain links ([`activation`]).
//!
//! Mood and emotion are a separate state of the person ([`affect`]); personality ([`personality`]),
//! likes ([`likes`]) and mental health ([`health`]) sit beside them. Processes read and write the one
//! representation: perception ([`perceive`]), recall and intrusion ([`recall`]), sleep and dreams
//! ([`sleep`]), generated pasts ([`past`]), cultural spread ([`culture`]), the daily update
//! ([`routine`]) and decisions ([`decide`]).
//!
//! # Resolution
//!
//! A past coarsens and refines by chapter (`mind:chapter`, conserving each chapter's event count and
//! emotional weight). Minds join `base:population`, conserving each person's significant memories in a
//! [`archive::MindArchive`] on the place. Memory is bounded per individual ([`memory::MAX_TRACES`],
//! [`memory::MAX_EDGES`]); everyone else costs nothing until refined.
//!
//! # For other mods
//!
//! The functions and types at the crate root are the API; the modules are internal. Interpretation and
//! conversation (the social area) build on [`statement`], frames, [`add_trace`], [`told`], [`probe`],
//! [`recall`], [`activation_of`], [`salience`], [`associations`], [`belief`] and [`holds`], and register
//! with [`add_speech_reader`] so that listeners feel their own reading of what is said rather than its
//! face value. Areas that cause experiences (injury, a job lost, a meal) call [`experience`]. Anything can
//! read [`liking`], [`wellbeing`], [`personality`], [`asleep`] and [`grief`]. A mod that knows who shares a
//! past (households, kin) registers [`add_past_provider`]. Areas that spread things through coarse
//! populations record them with [`learn_coarse`] and read [`knows_coarse`] and [`prevalence`]; people
//! keep their identity across resolution changes as [`entity_key`] / [`member_key`]. Things get features
//! for liking with `mind:Features` in data; actions get reactions with `mind:Reaction`. The mind adds
//! referents (people and places known) and perception views (recognition, feelings, visible mood).

mod activation;
mod affect;
mod archive;
mod culture;
mod data;
mod decide;
mod health;
mod integrate;
mod lexicon;
mod likes;
mod memory;
mod past;
mod perceive;
mod personality;
mod recall;
mod routine;
mod sleep;
mod state;
mod views;

#[cfg(test)]
mod tests;

pub use activation::Cue;
pub use affect::{Emotion, Feel};
pub use culture::{NewItem, prevalence};
pub use health::Wellbeing;
pub use lexicon::{
    Cultural, Frame, FrameKind, Lexicon, Minutes, NodeData, NodeId, Statement, fnv, key_of,
};
pub use memory::{Source, SourceKind, TraceId, minutes};
pub use past::{
    Recounted, RecountedChapter, SharedPast, add_past_provider, invent_personality, recount,
};
pub use perceive::Encoding;
pub use personality::Personality;
pub use recall::{Recalled, Recollection, activation_of, associations, context, probe, recall};
pub use sleep::Dreamed;
pub use state::{entity_key, find_node, member_key};

use flecs_ecs::prelude::*;
use memory::flags;
use state::{Kinds, Minds, minds, minds_mut, now_min};
use worldsim_base::agency::{ActionCompleted, ActionInterrupted, ActionStarted};
use worldsim_base::builtin::{Moved, Uttered};
use worldsim_base::{Appeared, Leaving, Refusal, life};
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim};

pub struct MindMod;

impl Mod for MindMod {
    fn id(&self) -> &str {
        "mind"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<Personality>("mind:Personality")?;
        sim.component::<Wellbeing>("mind:Wellbeing")?;
        sim.component::<likes::Features>("mind:Features")?;
        sim.component::<likes::Taste>("mind:Taste")?;
        sim.component::<data::Episode>("mind:Episode")?;
        sim.component::<data::CulturalItem>("mind:CulturalItem")?;
        sim.component::<data::Reaction>("mind:Reaction")?;
        sim.component::<data::Setting>("mind:Setting")?;
        sim.component::<data::Links>("mind:Links")?;
        sim.world
            .component::<likes::Features>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
        sim.observable::<Recalled>("mind:Recalled")?;
        sim.observable::<Dreamed>("mind:Dreamed")?;
        sim.insert_res(Minds::default());
        past::register(sim)?;
        archive::register(sim)?;

        let setup = sim.on_event("mind:setup", |sim, ev| past::setup(sim, Ent(ev.subject)))?;
        let intrusion = sim.on_event("mind:intrusion", |sim, ev| {
            recall::on_intrusion(sim, Ent(ev.subject), ev.id)
        })?;
        let daily = sim.on_event("mind:daily", |sim, ev| {
            routine::on_daily(sim, Ent(ev.subject), ev.id)
        })?;
        let rem = sim.on_event("mind:rem", |sim, ev| {
            sleep::on_rem(sim, Ent(ev.subject), ev.id)
        })?;
        minds_mut(sim).kinds = Some(Kinds {
            setup,
            intrusion,
            daily,
            rem,
        });

        // Set up after whatever brought the person into being has finished (a population member gets
        // its membership, which its key depends on, just after it appears).
        sim.subscribe::<Appeared>(|sim, a| {
            if life::is_person(sim, a.who) {
                let kind = minds(sim).kinds().setup;
                sim.schedule(sim.now(), kind, a.who.0, 0);
            }
        });
        sim.subscribe::<Leaving>(|sim, l| forget_person(sim, l.who));
        sim.subscribe::<ActionStarted>(|sim, s| {
            sleep::on_started(sim, s);
            perceive::on_started(sim, s);
        });
        sim.subscribe::<ActionCompleted>(|sim, s| {
            sleep::on_ended(sim, s.actor, &s.request.action, false);
            perceive::on_completed(sim, s);
        });
        sim.subscribe::<ActionInterrupted>(|sim, s| {
            perceive::on_interrupted(sim, s.actor);
            sleep::on_ended(sim, s.actor, &s.request.action, true)
        });
        sim.subscribe::<Uttered>(perceive::on_uttered);
        sim.subscribe::<Moved>(perceive::on_moved);
        decide::register(sim)?;
        integrate::register(sim);
        views::register(sim);

        sim.on_ready(|sim| {
            state::ensure_loaded(sim);
            archive::mark_fine_places(sim);
            integrate::ready(sim);
            Ok(())
        });
        Ok(())
    }
}

pub(crate) fn forget_person(sim: &mut Sim, who: Ent) {
    minds_mut(sim).seen.remove(&who);
    let Some(mut mind) = minds_mut(sim).people.remove(&who) else {
        return;
    };
    sim.cancel(mind.intrusion);
    sim.cancel(mind.daily);
    sim.cancel(mind.sleep.rem);
    let m = minds_mut(sim);
    mind.release_all(&mut m.lex);
    m.lex.unbind(who);
    past::drop_chapters(sim, &mind.chapters);
}

// ----- the API -------------------------------------------------------------------------------------------

/// The node standing for an entity (creating it if needed).
pub fn node(sim: &mut Sim, e: Ent) -> NodeId {
    state::node_of(sim, e)
}

/// The node for a concept, by namespaced name (`social:topic/football`).
pub fn concept(sim: &mut Sim, name: &str) -> NodeId {
    minds_mut(sim).lex.concept(name)
}

/// The lexicon, to read what nodes are.
pub fn lexicon(sim: &Sim) -> &Lexicon {
    &minds(sim).lex
}

/// A frame. Use [`NodeId::REALITY`] for reality.
pub fn frame(sim: &mut Sim, kind: FrameKind, owner: NodeId, within: NodeId) -> NodeId {
    minds_mut(sim).lex.frame(Frame {
        kind,
        owner,
        within,
    })
}

/// What `holder` believes, inside `within` (reality for a plain belief).
pub fn belief_frame(sim: &mut Sim, holder: NodeId, within: NodeId) -> NodeId {
    frame(sim, FrameKind::Belief, holder, within)
}

/// What `claimant` claims.
pub fn claim_frame(sim: &mut Sim, claimant: NodeId) -> NodeId {
    frame(sim, FrameKind::Claim, claimant, NodeId::NONE)
}

/// A supposition, by whoever supposes it.
pub fn hypothetical_frame(sim: &mut Sim, by: NodeId) -> NodeId {
    frame(sim, FrameKind::Hypothetical, by, NodeId::NONE)
}

/// The fiction of a work.
pub fn fiction_frame(sim: &mut Sim, work: NodeId) -> NodeId {
    culture::work_frame(sim, work).unwrap_or_else(|| {
        let f = frame(sim, FrameKind::Fiction, work, NodeId::NONE);
        minds_mut(sim).lex.set_work_content(work, f);
        f
    })
}

/// Interns a statement. Refused if it is sexual and involves anyone who is not an adult individual.
pub fn statement(sim: &mut Sim, s: Statement) -> Result<NodeId, Refusal> {
    state::statement(sim, s)
}

/// Creates a cultural item (an in-joke, a private meme, new slang).
pub fn cultural(sim: &mut Sim, item: NewItem) -> NodeId {
    culture::create(sim, item)
}

/// Stores a trace in `who`'s memory: the general way to add anything to a mind. Feeling, attention,
/// confidence, source and links are in the [`Encoding`].
pub fn add_trace(sim: &mut Sim, who: Ent, enc: Encoding) -> Result<TraceId, Refusal> {
    if !minds(sim).people.contains_key(&who) {
        return Err(Refusal::new("mind:no_mind", life::display_name(sim, who)));
    }
    state::may_hold(sim, who, enc.content)?;
    let mut enc = enc;
    enc.attention = 1.0;
    perceive::encode(sim, who, enc).ok_or_else(|| Refusal::new("mind:not_encoded", "not encoded"))
}

/// `who` is told `content` by `by`, believing it with `confidence` (trust in the teller).
pub fn told(sim: &mut Sim, who: Ent, content: NodeId, by: Ent, confidence: f32) -> Option<TraceId> {
    let by = state::node_of(sim, by);
    perceive::told(sim, who, content, by, confidence)
}

/// Something happens to `who` that other areas know about (an injury, a promotion, a fine meal):
/// `what` is a concept, `about` the entities involved. Stored as a lived trace with its feeling;
/// `trauma` marks it traumatic.
pub fn experience(
    sim: &mut Sim,
    who: Ent,
    what: &str,
    about: &[Ent],
    feel: Option<Feel>,
    trauma: bool,
) -> Option<TraceId> {
    let me = state::node_of(sim, who);
    let pred = concept(sim, what);
    let nodes: Vec<NodeId> = about.iter().map(|e| state::node_of(sim, *e)).collect();
    let place = worldsim_base::space::place_of(sim, who)
        .map(|p| state::node_of(sim, p))
        .unwrap_or_default();
    let s = Statement::new(me, pred, nodes.first().copied().unwrap_or_default())
        .at(now_min(sim), place);
    let content = state::statement(sim, s).ok()?;
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = feel;
    enc.extra = nodes.iter().skip(1).copied().collect();
    enc.about = nodes;
    if trauma {
        enc.flags |= flags::TRAUMA | flags::SALIENT;
    }
    let id = perceive::encode(sim, who, enc);
    minds_mut(sim).lex.drop_if_unheld(content);
    id
}

fn view(sim: &Sim, who: Ent, id: TraceId) -> Option<Recollection> {
    let mind = minds(sim).people.get(&who)?;
    let t = mind.trace(id)?;
    Some(Recollection {
        trace: id,
        content: t.content,
        activation: t.base_level(now_min(sim)),
        source: t.source,
        confidence: t.confidence_f(),
        valence: t.valence_f(),
        intensity: t.intensity_f(),
        emotion: t.emotion(),
    })
}

/// `who`'s trace holding exactly `content`, if any: whether they know a word, a meme, a fact.
pub fn holds(sim: &Sim, who: Ent, content: NodeId) -> Option<Recollection> {
    let mind = minds(sim).people.get(&who)?;
    let id = mind
        .traces()
        .filter(|(_, t)| t.content == content)
        .max_by_key(|(_, t)| t.confidence)
        .map(|(id, _)| id)?;
    view(sim, who, id)
}

/// `who`'s traces about `node`: holding it, or a statement involving it. Most active first.
pub fn traces_about(sim: &Sim, who: Ent, node: NodeId, limit: usize) -> Vec<Recollection> {
    let m = minds(sim);
    let Some(mind) = m.people.get(&who) else {
        return Vec::new();
    };
    let now = now_min(sim);
    let mut v: Vec<(f64, TraceId)> = mind
        .traces()
        .filter(|(_, t)| {
            t.content == node
                || m.lex
                    .statement_of(t.content)
                    .is_some_and(|s| s.parts().any(|p| p == node))
        })
        .map(|(id, t)| (t.base_level(now), id))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter()
        .take(limit)
        .filter_map(|(_, id)| view(sim, who, id))
        .collect()
}

/// How far `who` holds a statement true in its frame, from -1 (sure it is false) to 1 (sure it is true),
/// ignoring when and where: `None` if they have no trace either way. Contradicting traces (the same
/// relation negated) count against it, each by its confidence.
pub fn belief(sim: &Sim, who: Ent, s: &Statement) -> Option<f32> {
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let mut best: Option<f32> = None;
    for (_, t) in mind.traces() {
        let Some(x) = m.lex.statement_of(t.content) else {
            continue;
        };
        if x.subj == s.subj && x.pred == s.pred && x.obj == s.obj && x.frame == s.frame {
            let sign = if x.negated == s.negated { 1.0 } else { -1.0 };
            let c = sign * t.confidence_f();
            if best.is_none_or(|b| c.abs() > b.abs()) {
                best = Some(c);
            }
        }
    }
    best
}

/// Feels something now (an area's direct effect on emotion, without a memory of it).
pub fn feel(sim: &mut Sim, who: Ent, f: Feel) -> f32 {
    state::feel(sim, who, f)
}

pub fn personality(sim: &Sim, who: Ent) -> Option<Personality> {
    minds(sim).people.get(&who).map(|m| m.personality)
}

pub fn wellbeing(sim: &Sim, who: Ent) -> Option<Wellbeing> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world).try_cloned::<&Wellbeing>()
}

/// Acute stress, 0–1, for areas whose processes it affects (sleep, appetite, illness).
pub fn stress(sim: &Sim, who: Ent) -> f32 {
    minds(sim)
        .people
        .get(&who)
        .map(|m| m.health.stress(now_min(sim)))
        .unwrap_or(0.0)
}

fn liking_parts(sim: &Sim, who: Ent, node: Option<NodeId>, features: &[String]) -> Option<f32> {
    let m = minds(sim);
    let mind = m.people.get(&who)?;
    let mut sum = 0.0;
    let mut weight = 0.0;
    let mut familiarity = 0.0;
    if let Some(n) = node
        && let Some(a) = mind.attitudes.get(n)
    {
        if a.value != 0 {
            sum += a.value_f();
            weight += 1.0;
        }
        familiarity = a.familiarity();
    }
    for f in features {
        if let Some(n) = m.lex.find_concept(f)
            && let Some(a) = mind.attitudes.get(n)
            && a.value != 0
        {
            sum += 0.6 * a.value_f();
            weight += 0.6;
        }
    }
    let v = if weight > 0.0 { sum / weight } else { 0.0 } + familiarity;
    Some(v)
}

/// How much `who` likes `thing`, -1 to 1: learned attitude towards it and its kind, innate taste for its
/// features, likes learned for those features, and familiarity, blunted by depression. 0 when they have
/// no view.
pub fn liking(sim: &Sim, who: Ent, thing: Ent) -> f32 {
    let Some(mind) = minds(sim).people.get(&who) else {
        return 0.0;
    };
    let depression = mind.health.depression;
    let features = if sim.is_alive(thing) {
        thing
            .view(&sim.world)
            .try_cloned::<&likes::Features>()
            .map(|f| f.list)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let own = liking_parts(sim, who, find_node(sim, thing), &features).unwrap_or(0.0);
    let kind = state::kind_of(sim, thing)
        .and_then(|k| liking_parts(sim, who, find_node(sim, k), &[]))
        .unwrap_or(0.0);
    let innate = perceive::taste(sim, who, thing);
    let mut v = own + 0.7 * kind;
    if let Some(t) = innate {
        v = 0.6 * t + 0.6 * v;
    }
    let v = v.clamp(-1.0, 1.0);
    if v > 0.0 {
        v * (1.0 - 0.6 * depression)
    } else {
        v
    }
}

/// How much `who` likes something that is not an entity (a song, a word, a feature such as
/// `mind:taste/spicy`).
pub fn liking_node(sim: &Sim, who: Ent, node: NodeId) -> f32 {
    let Some(mind) = minds(sim).people.get(&who) else {
        return 0.0;
    };
    let depression = mind.health.depression;
    let v = liking_parts(sim, who, Some(node), &[])
        .unwrap_or(0.0)
        .clamp(-1.0, 1.0);
    if v > 0.0 {
        v * (1.0 - 0.6 * depression)
    } else {
        v
    }
}

/// What `who` likes most (positive) and least (negative), strongest first.
pub fn top_likes(sim: &Sim, who: Ent, n: usize) -> Vec<(NodeId, f32)> {
    let Some(mind) = minds(sim).people.get(&who) else {
        return Vec::new();
    };
    let mut v: Vec<(NodeId, f32)> = mind
        .attitudes
        .iter()
        .filter(|(_, a)| a.value != 0)
        .map(|(n, a)| (n, a.value_f()))
        .collect();
    v.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    v.truncate(n);
    v
}

/// Starts or deepens grief in `who` for `lost`, at `intensity` (0–1).
pub fn grieve(sim: &mut Sim, who: Ent, lost: NodeId, intensity: f32) {
    let now = now_min(sim);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.health.bereave(lost, intensity, now, now);
        let sadness = minds(sim).feelings[Emotion::Sadness as usize];
        let m = minds_mut(sim).people.get_mut(&who).expect("mind");
        m.graph.link(
            memory::Ref::node(lost),
            memory::Ref::node(sadness),
            0.3 + 0.4 * intensity,
        );
    }
    state::feel(sim, who, Feel::new(Emotion::Sadness, intensity));
}

/// How much `who` grieves `lost` now, 0–1.
pub fn grief(sim: &Sim, who: Ent, lost: NodeId) -> f32 {
    minds(sim)
        .people
        .get(&who)
        .map(|m| m.health.grief_for(lost, now_min(sim)))
        .unwrap_or(0.0)
}

/// Someone died. Those present witness it; everyone who held them dear grieves in proportion to how
/// much they liked and knew them. Call before the person is removed. (Who learns of a death later, and
/// how, is for conversation; this covers the people close enough to be told at once.)
pub fn person_died(sim: &mut Sim, dead: Ent) {
    let lost = state::node_of(sim, dead);
    let died = concept(sim, "mind:life/died");
    let place = worldsim_base::space::place_of(sim, dead);
    let at = now_min(sim);
    let place_node = place.map(|p| state::node_of(sim, p)).unwrap_or_default();
    let content = state::statement(
        sim,
        Statement::new(lost, died, NodeId::NONE).at(at, place_node),
    )
    .ok();
    let people: Vec<(Ent, f32, bool)> = {
        let m = minds(sim);
        m.people
            .iter()
            .filter(|(e, _)| **e != dead)
            .filter_map(|(e, mind)| {
                let a = mind.attitudes.get(lost)?;
                let closeness = (a.value_f().max(0.0) * 0.7 + 3.0 * a.familiarity()).min(1.0);
                let present = place.is_some() && worldsim_base::space::place_of(sim, *e) == place;
                (closeness > 0.15 || present).then_some((*e, closeness, present))
            })
            .collect()
    };
    for (who, closeness, present) in people {
        if let Some(c) = content {
            let mut enc = Encoding::new(c, Source::LIVED);
            enc.feel = Some(Feel::new(Emotion::Sadness, 0.3 + 0.7 * closeness));
            if present {
                enc.flags |= flags::SALIENT;
                if closeness > 0.5 {
                    enc.flags |= flags::TRAUMA;
                }
            }
            perceive::encode(sim, who, enc);
        }
        if closeness > 0.15 {
            grieve(sim, who, lost, closeness);
        }
    }
    if let Some(c) = content {
        minds_mut(sim).lex.drop_if_unheld(c);
    }
}

/// Whether `who` has a mind yet (it is set up just after they appear).
pub fn has_mind(sim: &Sim, who: Ent) -> bool {
    minds(sim).people.contains_key(&who)
}

/// Sets up `who`'s mind now if it is not set up yet.
pub fn ensure_mind(sim: &mut Sim, who: Ent) {
    past::setup(sim, who);
}

/// Number of traces `who` holds.
pub fn trace_count(sim: &Sim, who: Ent) -> usize {
    minds(sim)
        .people
        .get(&who)
        .map(|m| m.trace_count())
        .unwrap_or(0)
}

/// Approximate heap use of the mind area, in bytes.
pub fn memory_bytes(sim: &Sim) -> usize {
    minds(sim).heap_bytes()
}

/// The time a trace was last presented, for clients showing memories.
pub fn last_presented(sim: &Sim, who: Ent, id: TraceId) -> Option<worldsim_engine::Time> {
    minds(sim)
        .people
        .get(&who)?
        .trace(id)
        .map(|t| memory::time_of(t.last))
}

/// How something weighs in someone's mind now: the feeling of their strongest memory of it, and how
/// readily it comes to mind (0–1), from that memory's own activation and what the moment spreads to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Salience {
    pub valence: f32,
    pub intensity: f32,
    pub activation: f32,
}

/// How `node` weighs in `who`'s mind now. All zero when they hold nothing about it.
pub fn salience(sim: &Sim, who: Ent, node: NodeId) -> Salience {
    let traces = traces_about(sim, who, node, 8);
    let Some(strongest) = traces
        .iter()
        .max_by(|a, b| a.intensity.total_cmp(&b.intensity))
    else {
        return Salience::default();
    };
    let base = activation::retrieval_probability(strongest.activation, activation::RECALL_THRESHOLD)
        as f32;
    let spread = activation_of(sim, who, node, &[], true);
    Salience {
        valence: strongest.valence,
        intensity: strongest.intensity,
        activation: (base + spread).clamp(0.0, 1.0),
    }
}

/// Whether `e` is a cultural item defined in data (`mind:CulturalItem`), which people may know from
/// their generated pasts.
pub fn is_cultural_item(sim: &Sim, e: Ent) -> bool {
    sim.is_alive(e) && e.view(&sim.world).has(data::CulturalItem::id())
}

/// Registers an area that interprets what is said for those who hear it. For an utterance any reader
/// returns true for, listeners and witnesses remember it without the speech act's face-value
/// `mind:Reaction` feeling; the reader adds each listener's own reading (with [`add_trace`] and
/// [`feel`]). The speaker's own feeling still comes from the reaction.
pub fn add_speech_reader(sim: &mut Sim, f: impl Fn(&Sim, &Uttered) -> bool + 'static) {
    minds_mut(sim).speech_readers.push(std::rc::Rc::new(f));
}

/// Whether the member with `key`, born in `born_year`, of the coarse population on `scope` holds
/// `item`: what refining them now would give them.
pub fn knows_coarse(sim: &Sim, scope: Ent, key: u64, born_year: i32, item: NodeId) -> bool {
    culture::member_knows(sim, scope, key, born_year, item)
}

/// The member with `key` of the coarse population on `scope` comes to hold `item`, told by `from` (a
/// node, or none for something met first hand). Kept in the place's archive, so it counts in
/// [`prevalence`] and is in their mind when they are refined. Returns whether it was new to them; false
/// when the place's people are individuals (use [`told`] or [`add_trace`] for them).
pub fn learn_coarse(sim: &mut Sim, scope: Ent, key: u64, item: NodeId, from: NodeId) -> bool {
    let source = if from.is_none() {
        Source::LIVED
    } else {
        Source {
            kind: SourceKind::Told,
            from,
        }
    };
    archive::learn(sim, scope, key, item, source)
}

/// Whether `who` is asleep now (from falling asleep to waking, however that ends).
pub fn asleep(sim: &Sim, who: Ent) -> bool {
    minds(sim)
        .people
        .get(&who)
        .is_some_and(|m| m.sleep.since.is_some())
}

/// Tells the mind that the people `who` shares a past with ([`add_past_provider`]) may have changed: an
/// area that only learns of a relationship after the person's mind was set up (a person refined from a
/// population, whose household is known only once refining has finished) calls this so the mind holds
/// that past as if it had been there from the start. Pasts already held are left as they are.
pub fn shared_past_changed(sim: &mut Sim, who: Ent) {
    past::update_shared(sim, who);
}
