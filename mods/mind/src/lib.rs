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
//! The mind is generic cognition and depends only on base: it knows nothing of any other area. Areas
//! depend on it and tell it what their people go through. The functions and types at the crate root are
//! the API; the modules are internal.
//!
//! - **Experiences.** An area that knows something happened to someone (an injury, a job lost, a meal,
//!   a remark and how it was taken) tells the mind with [`experience`]: an [`Experience`] names what
//!   happened as a concept, who did it, what and whom it involved, how it felt, what it evokes, whether it
//!   was traumatic, sexual or social contact. [`feel`] is a feeling with no memory of it, [`learn_attitude`]
//!   a change in how someone feels about someone or something, [`grieve`] a loss, [`person_died`] a death
//!   (everyone who cared grieves). Actions are perceived by everyone present without help; the area that
//!   owns an action says how it feels with `mind:Reaction` in its data (`action`, feelings by role, cues,
//!   `taste`, `social`, `ignore`, `witness_only` when the area records the actor's own experience).
//! - **Sleep.** Sleeping is the body's. The area that owns it calls [`fell_asleep`] and [`woke`]; dreams
//!   and memory consolidation happen in between.
//! - **Reading minds.** [`liking`], [`learned_liking`], [`wellbeing`], [`emotion`], [`loneliness`],
//!   [`stress`], [`personality`] and [`grief`]. Interpretation and conversation build on [`statement`],
//!   frames, [`add_trace`], [`told`], [`probe`], [`recall`], [`activation_of`], [`salience`],
//!   [`associations`], [`belief`] and [`holds`].
//! - **Pasts and populations.** A mod that knows who shares a past (households, kin) registers
//!   [`add_past_provider`] and calls [`shared_past_changed`]. Areas that spread things through coarse
//!   populations record them with [`learn_coarse`] and read [`knows_coarse`] and [`prevalence`]; people
//!   keep their identity across resolution changes as [`entity_key`] / [`member_key`].
//! - **Character creation.** [`TRAITS`] describes the personality traits a creator offers, and
//!   [`choose_personality`] sets the ones chosen before the person appears; the rest are drawn.
//!
//! Things get features for liking with `mind:Features` in data. The mind adds referents (people and
//! places known) and perception views (recognition, feelings, visible mood).

mod activation;
mod affect;
mod archive;
mod culture;
mod data;
mod decide;
mod health;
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

pub use activation::Cue;
pub use affect::{Emotion, Feel};
pub use culture::{NewItem, prevalence};
pub use health::Wellbeing;
pub use lexicon::{
    Cultural, Frame, FrameKind, Lexicon, Minutes, NodeData, NodeId, Statement, fnv, key_of,
};
pub use memory::{Source, SourceKind, TraceId, minutes};
pub use past::{Recounted, RecountedChapter, SharedPast, add_past_provider, recount};
pub use perceive::Encoding;
pub use personality::{ChosenTraits, Personality, TRAITS, Trait};
pub use recall::{Recalled, Recollection, activation_of, associations, context, probe, recall};
pub use sleep::Dreamed;
pub use state::{entity_key, find_node, member_key};

use flecs_ecs::prelude::*;
use memory::flags;
use state::{Kinds, Minds, minds, minds_mut, now_min};
use worldsim_base::agency::{ActionCompleted, ActionInterrupted, ActionStarted};
use worldsim_base::builtin::Moved;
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
        sim.singleton("mind:Minds", Minds::default())?;
        past::register(sim)?;
        archive::register(sim)?;

        let setup = sim.on_event("mind:setup", |sim, ev| past::setup(sim, ev.subject))?;
        let intrusion = sim.on_event("mind:intrusion", |sim, ev| {
            recall::on_intrusion(sim, ev.subject, ev.id)
        })?;
        let daily = sim.on_event("mind:daily", |sim, ev| {
            routine::on_daily(sim, ev.subject, ev.id)
        })?;
        let rem = sim.on_event("mind:rem", |sim, ev| sleep::on_rem(sim, ev.subject, ev.id))?;
        sim.insert_res(state::Derived {
            kinds: Kinds {
                setup,
                intrusion,
                daily,
                rem,
            },
            catalog: Default::default(),
            catalog_loaded: false,
        });

        // Set up after whatever brought the person into being has finished (a population member gets
        // its membership, which its key depends on, just after it appears).
        sim.subscribe::<Appeared>(|sim, a| {
            if life::is_person(sim, a.who) {
                let kind = state::kinds(sim).setup;
                sim.schedule(sim.now(), kind, a.who, 0);
            }
        });
        sim.subscribe::<Leaving>(|sim, l| forget_person(sim, l.who));
        sim.subscribe::<ActionStarted>(perceive::on_started);
        sim.subscribe::<ActionCompleted>(perceive::on_completed);
        sim.subscribe::<ActionInterrupted>(|sim, s| perceive::on_interrupted(sim, s.actor));
        sim.subscribe::<Moved>(perceive::on_moved);
        decide::register(sim)?;
        views::register(sim);

        sim.on_ready(|sim| {
            state::load_catalog(sim);
            Ok(())
        });
        sim.on_new_world(|sim| {
            state::ensure_loaded(sim);
            archive::mark_fine_places(sim);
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

/// Something a person went through, as the area that knows of it tells it: what happened, who did it,
/// what and whom it involved, and how it felt. Becomes a lived trace in their memory: the statement
/// "`by` `what` `about[0]`" (or the first cue, when it involves no entity), at the place it happened.
#[derive(Clone, Debug)]
pub struct Experience {
    /// A concept (`mind:life/got_a_job`) or an action or act id.
    pub what: String,
    /// Who did it, when not the person themselves (a remark's speaker, someone breaking a norm). How the
    /// person feels about them is conditioned by the feeling.
    pub by: Option<Ent>,
    /// What and whom it involved, the main one first. How the person feels about each is conditioned too.
    pub about: Vec<Ent>,
    /// Concepts or def ids it evokes or is bound up with (the smell of food, the norm broken).
    pub cues: Vec<String>,
    pub feel: Option<Feel>,
    /// Where it happened; where the person is, if not given.
    pub place: Option<Ent>,
    /// 0–1: how much of their attention it had. Below 1 it may go unnoticed (a witness).
    pub attention: f32,
    /// Traumatic: it stays raw, returns in nightmares and shapes avoidance.
    pub trauma: bool,
    /// Significant enough to keep through coarsening whatever its intensity.
    pub salient: bool,
    /// Sexual: never held by anyone under 18.
    pub sexual: bool,
    /// Contact with other people, which keeps loneliness at bay.
    pub social: bool,
}

impl Experience {
    pub fn new(what: &str) -> Self {
        Experience {
            what: what.to_string(),
            by: None,
            about: Vec::new(),
            cues: Vec::new(),
            feel: None,
            place: None,
            attention: 1.0,
            trauma: false,
            salient: false,
            sexual: false,
            social: false,
        }
    }
    pub fn by(mut self, e: Ent) -> Self {
        self.by = Some(e);
        self
    }
    pub fn about(mut self, e: Ent) -> Self {
        self.about.push(e);
        self
    }
    pub fn cue(mut self, concept: &str) -> Self {
        self.cues.push(concept.to_string());
        self
    }
    pub fn feel(mut self, f: Feel) -> Self {
        self.feel = Some(f);
        self
    }
    pub fn at(mut self, place: Ent) -> Self {
        self.place = Some(place);
        self
    }
    pub fn attention(mut self, a: f32) -> Self {
        self.attention = a.clamp(0.0, 1.0);
        self
    }
    pub fn trauma(mut self) -> Self {
        self.trauma = true;
        self
    }
    pub fn salient(mut self) -> Self {
        self.salient = true;
        self
    }
    pub fn sexual(mut self, sexual: bool) -> Self {
        self.sexual = sexual;
        self
    }
    pub fn social(mut self) -> Self {
        self.social = true;
        self
    }
}

/// `who` went through `e`. Returns the trace, or `None` if it was not encoded (no mind, unnoticed, or not
/// something they may hold). Social contact counts even when the moment itself is not kept.
pub fn experience(sim: &mut Sim, who: Ent, e: &Experience) -> Option<TraceId> {
    if !minds(sim).people.contains_key(&who) {
        return None;
    }
    if e.social {
        perceive::social_contact(sim, who);
    }
    let subj = state::node_of(sim, e.by.unwrap_or(who));
    let pred = concept(sim, &e.what);
    if e.sexual {
        minds_mut(sim).lex.mark_sexual(pred);
    }
    let about: Vec<NodeId> = e.about.iter().map(|x| state::node_of(sim, *x)).collect();
    let cues: Vec<NodeId> = e.cues.iter().map(|c| state::name_node(sim, c)).collect();
    let obj = about.first().or(cues.first()).copied().unwrap_or_default();
    let place = e
        .place
        .or_else(|| worldsim_base::space::place_of(sim, who))
        .map(|p| state::node_of(sim, p))
        .unwrap_or_default();
    let s = Statement::new(subj, pred, obj).at(now_min(sim), place);
    let content = state::statement(sim, s).ok()?;
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = e.feel;
    enc.attention = e.attention;
    enc.extra = about
        .iter()
        .chain(&cues)
        .copied()
        .filter(|n| *n != obj)
        .collect();
    enc.about =
        e.by.filter(|b| *b != who)
            .map(|_| subj)
            .into_iter()
            .chain(about)
            .collect();
    if e.trauma {
        enc.flags |= flags::TRAUMA | flags::SALIENT;
    }
    if e.salient {
        enc.flags |= flags::SALIENT;
    }
    let id = perceive::encode(sim, who, enc);
    minds_mut(sim).lex.drop_if_unheld(content);
    id
}

/// `who` comes to like (`value` 1) or dislike (-1) `toward`, by `rate` (0–1): a child born to them, an
/// attacker.
pub fn learn_attitude(sim: &mut Sim, who: Ent, toward: Ent, value: f32, rate: f32) {
    if !minds(sim).people.contains_key(&who) {
        return;
    }
    let n = state::node_of(sim, toward);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.attitudes.learn(n, value, rate);
    }
}

/// `who` fell asleep.
pub fn fell_asleep(sim: &mut Sim, who: Ent) {
    sleep::fell_asleep(sim, who);
}

/// `who` woke; `roused` when the sleep was cut short rather than slept out. A sleep of two hours or more
/// consolidates the day's memories.
pub fn woke(sim: &mut Sim, who: Ent, roused: bool) {
    sleep::woke(sim, who, roused);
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

/// How strongly `who` feels `e` now, 0–1.
pub fn emotion(sim: &Sim, who: Ent, e: Emotion) -> f32 {
    minds(sim)
        .people
        .get(&who)
        .map(|m| m.affect.emotion(e, now_min(sim)))
        .unwrap_or(0.0)
}

/// How lonely `who` is now, 0–1: time since their last contact with people, felt more by extraverts.
pub fn loneliness(sim: &Sim, who: Ent) -> f32 {
    minds(sim)
        .people
        .get(&who)
        .map(|m| routine::loneliness(m, now_min(sim)))
        .unwrap_or(0.0)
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

/// What `who` has learned to think of `thing`, -1 to 1: their attitude towards it and its kind, likes
/// learned for its features, and familiarity, without innate taste (for an area that has its own palate,
/// such as food's).
pub fn learned_liking(sim: &Sim, who: Ent, thing: Ent) -> f32 {
    let m = minds(sim);
    let Some(mind) = m.people.get(&who) else {
        return 0.0;
    };
    let mut v = 0.0;
    let mut n = 0.0;
    for node in [
        find_node(sim, thing),
        state::kind_of(sim, thing).and_then(|k| find_node(sim, k)),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(a) = mind.attitudes.get(node) {
            v += a.value_f() + a.familiarity();
            n += 1.0;
        }
    }
    if let Some(f) = sim
        .is_alive(thing)
        .then(|| thing.view(&sim.world).try_cloned::<&likes::Features>())
        .flatten()
    {
        for name in &f.list {
            if let Some(a) = m.lex.find_concept(name).and_then(|c| mind.attitudes.get(c)) {
                v += 0.6 * a.value_f();
                n += 0.6;
            }
        }
    }
    if n > 0.0 {
        (v / n).clamp(-1.0, 1.0)
    } else {
        0.0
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
/// much they liked and knew them; the dead person's own mind ends. Called by the area that owns death,
/// before the person is removed. (Who learns of a death later, and how, is for conversation; this covers
/// the people close enough to be told at once.)
pub fn person_died(sim: &mut Sim, dead: Ent) {
    mourn(sim, dead);
    forget_person(sim, dead);
}

fn mourn(sim: &mut Sim, dead: Ent) {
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

/// Tells the mind that the people `who` shares a past with ([`add_past_provider`]) may have changed: an
/// area that only learns of a relationship after the person's mind was set up (a person refined from a
/// population, whose household is known only once refining has finished) calls this so the mind holds
/// that past as if it had been there from the start. Pasts already held are left as they are.
pub fn shared_past_changed(sim: &mut Sim, who: Ent) {
    past::update_shared(sim, who);
}

/// Sets the personality traits a character creator chose for `who`, who has not yet appeared; the
/// traits left unchosen are drawn as they would have been. Nothing chosen leaves it all to be drawn.
pub fn choose_personality(sim: &mut Sim, who: Ent, chosen: &ChosenTraits) {
    if chosen.is_empty() {
        return;
    }
    let drawn = past::invent_personality(sim, who);
    who.view(&sim.world).set(chosen.over(drawn));
}
