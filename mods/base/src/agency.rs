//! Actions: everything an agent does, the same for the player and for NPCs.
//!
//! An action is requested as an [`ActionRequest`] (what to do, to whom or what, about whom or what, with
//! which parameters). What is done is a general operation (go, put, use, consume, speak …); an operation that
//! things afford in different ways is done in one of those ways, an affordance: an [`ActionDef`] made with
//! [`ActionDef::of`], defined by the mod that knows what affords it, and named by the request's `how`. What
//! affords a request is its first target, the place the actor is in, or the actor themselves
//! ([`affording`]), and the registry refuses a request whose affording thing does not afford it.
//!
//! A request refused for something an obvious step clears runs that step first, as part of the same action
//! ([`add_preparation`], [`plan`]); a step that is itself impossible refuses the request with its own
//! reason. Actions take time: each runs in one or more steps, each step with a duration, and its effects
//! happen at the end of the step. Nothing happens between events, so a long action costs one scheduled event
//! per step.
//!
//! Who decides what an agent does next is separate (see [`crate::decide`]): an agent driven from outside
//! the simulation (the player) waits for input, an NPC chooses through the decision hooks. Both then go
//! through [`act`], so the player can do exactly what NPCs can and nothing more.
//!
//! The registry enforces, for every action from every mod: the actor exists and is an agent; the action's
//! own validation; and the minor/adult invariant for anything sexual, at start and at every step.

use crate::Refusal;
use crate::invariant;
use crate::space;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::rc::Rc;
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// Something that acts.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Agent;

/// An agent driven from outside the simulation, through the protocol. When it has nothing to do the
/// simulation halts for input instead of choosing for it.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct External;

/// An external agent the simulation is waiting on.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct AwaitingInput;

/// What an agent does.
///
/// `action` is a general operation (going somewhere, putting something somewhere, using something,
/// consuming something, speaking). An operation that things afford in different ways (a sink is used to
/// wash, a bed to sleep in) takes `how`, the affordance; what the request is, as anything else matches on
/// it, is [`ActionRequest::kind`]. What affords it is the first target; the actor, when the affordance is
/// the actor's own and the request names no target; or the place the actor is in, for what a place
/// affords to whoever is in it (cooking in a kitchen).
///
/// `targets` are the participants and things acted on; `refs` are what the action is about without
/// acting on it (the subject of a remark). Every entity the action involves goes in one of the two, never
/// in `params`, because the invariant checks run over them. Actions ignore params they do not know, so a
/// proposer may label why it proposed something (`"purpose": "needs:food"`) for its own appraiser.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ActionRequest {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    #[serde(default)]
    pub targets: Vec<Ent>,
    #[serde(default)]
    pub refs: Vec<Ent>,
    #[serde(default)]
    pub params: Value,
}

impl ActionRequest {
    pub fn new(action: &str) -> Self {
        ActionRequest {
            action: action.to_string(),
            ..Default::default()
        }
    }
    /// A request to do operation `op` the way affordance `how` does it.
    pub fn afforded(op: &str, how: &str) -> Self {
        ActionRequest {
            action: op.to_string(),
            how: Some(how.to_string()),
            ..Default::default()
        }
    }
    /// A request to use something the way affordance `how` does (`base:use`).
    pub fn using(how: &str) -> Self {
        Self::afforded(crate::builtin::USE, how)
    }
    /// A request to consume something the way affordance `how` does (`base:consume`).
    pub fn consuming(how: &str) -> Self {
        Self::afforded(crate::builtin::CONSUME, how)
    }
    /// What the request is: its affordance, or the operation itself when it takes none.
    pub fn kind(&self) -> &str {
        self.how.as_deref().unwrap_or(&self.action)
    }
    pub fn target(mut self, e: Ent) -> Self {
        self.targets.push(e);
        self
    }
    pub fn about(mut self, e: Ent) -> Self {
        self.refs.push(e);
        self
    }
    pub fn param(mut self, key: &str, v: impl Into<Value>) -> Self {
        if !self.params.is_object() {
            self.params = Value::Object(Default::default());
        }
        self.params[key] = v.into();
        self
    }
    pub fn involved(&self) -> impl Iterator<Item = Ent> + '_ {
        self.targets.iter().chain(self.refs.iter()).copied()
    }
}

/// An action in progress.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Doing {
    pub request: ActionRequest,
    /// What follows in the same action: the request the actor made, after the steps it implies
    /// ([`add_preparation`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<ActionRequest>,
    pub started: Time,
    pub step: u32,
    pub step_started: Time,
    pub step_ends: Time,
    pub event: EventId,
}

pub enum Step {
    Done,
    Continue,
}

pub type Validate = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> Result<(), Refusal>>;
pub type StepDuration = Rc<dyn Fn(&Sim, Ent, &ActionRequest, u32) -> Duration>;
pub type Effect = Rc<dyn Fn(&mut Sim, Ent, &ActionRequest, u32) -> Step>;
pub type Hook = Rc<dyn Fn(&mut Sim, Ent, &ActionRequest)>;
pub type Interrupted = Rc<dyn Fn(&mut Sim, Ent, &ActionRequest, Duration)>;
pub type Classifier = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> bool>;
pub type Constraint = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> Result<(), Refusal>>;
pub type Pace = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> f64>;
pub type Infer = Rc<dyn Fn(&Sim, Ent, &mut ActionRequest)>;
pub type Afforder = Rc<dyn Fn(&Sim, Ent, Ent) -> bool>;
pub type Preparation = Rc<dyn Fn(&Sim, Ent, &ActionRequest, &Refusal) -> Option<ActionRequest>>;

/// What affords an affordance: what offers this way of doing an operation.
#[derive(Clone, Default)]
pub struct Afforded {
    /// The operation it is a way of doing (`base:use`, `base:consume`).
    pub op: String,
    /// Names (components or tags) of which an affording entity has at least one.
    pub by: Vec<String>,
    /// The actor affords it themselves when the request names no target (crying, relieving oneself where
    /// one stands).
    pub actor: bool,
    /// Only someone other than the actor affords it (hitting someone).
    pub others: bool,
    /// The place the actor is in affords it; the request does not name it, and its targets are free for
    /// what else it takes (cooking in a kitchen, with the ingredients as targets).
    pub here: bool,
    /// A further condition on an entity having one of the names: `(sim, actor, thing)`.
    pub when: Option<Afforder>,
    /// What affords it is used on one's person (in hand, or in a bag one has on one).
    pub in_hand: bool,
    /// Def ids of the kinds of room it is done in, the likeliest first; empty when it is done anywhere.
    pub done_in: Vec<String>,
}

impl std::fmt::Debug for Afforded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Afforded")
            .field("op", &self.op)
            .field("by", &self.by)
            .field("actor", &self.actor)
            .field("others", &self.others)
            .field("here", &self.here)
            .field("in_hand", &self.in_hand)
            .field("done_in", &self.done_in)
            .finish()
    }
}

/// The shortest step. Keeps a misbehaving action from looping at one instant.
pub const MIN_STEP: Duration = Duration::ms(100);

#[derive(Clone)]
pub struct ActionDef {
    pub id: String,
    /// Whether the action is sexual in itself. Classifiers can make a particular request sexual too.
    pub sexual: bool,
    /// Whether [`wake`] may cut it short (waiting, idling).
    pub wakeable: bool,
    /// Whether the actor is asleep while doing it: only [`rouse`] cuts it short.
    pub asleep: bool,
    /// Whether its steps last as long as the clock says (a shift, a lesson, a wait), whoever does it: pace
    /// factors do not stretch them.
    pub clock_bound: bool,
    validate: Validate,
    duration: StepDuration,
    effect: Effect,
    on_start: Option<Hook>,
    on_interrupt: Option<Interrupted>,
    infer: Option<Infer>,
    /// Set on an affordance: the operation it is a way of doing and what affords it.
    pub afforded: Option<Afforded>,
    /// The shape of its requests, for clients composing them. An affordance's first target slot is what
    /// affords it.
    pub form: Option<crate::form::Form>,
}

impl ActionDef {
    /// An action of one one-second step with no effect, to be configured with the builder methods.
    pub fn new(id: &str) -> Self {
        ActionDef {
            id: id.to_string(),
            sexual: false,
            wakeable: false,
            asleep: false,
            clock_bound: false,
            validate: Rc::new(|_, _, _| Ok(())),
            duration: Rc::new(|_, _, _, _| Duration::secs(1)),
            effect: Rc::new(|_, _, _, _| Step::Done),
            on_start: None,
            on_interrupt: None,
            infer: None,
            afforded: None,
            form: None,
        }
    }
    /// Makes it an affordance: a way of doing operation `op` that what affords it offers. Requests name the
    /// operation as `action` and this as `how`. What affords it is set with [`ActionDef::by`],
    /// [`ActionDef::by_actor`], [`ActionDef::by_others`] and [`ActionDef::when`].
    pub fn of(mut self, op: &str) -> Self {
        self.afforded = Some(Afforded {
            op: op.to_string(),
            ..Default::default()
        });
        self
    }
    fn afforded_mut(&mut self) -> &mut Afforded {
        self.afforded
            .as_mut()
            .expect("ActionDef::of comes first: only an affordance is afforded")
    }
    /// Entities having any of these names afford it.
    pub fn by(mut self, names: &[&str]) -> Self {
        self.afforded_mut()
            .by
            .extend(names.iter().map(|s| s.to_string()));
        self
    }
    /// The actor affords it themselves when the request names no target.
    pub fn by_actor(mut self) -> Self {
        self.afforded_mut().actor = true;
        self
    }
    /// Only someone other than the actor affords it.
    pub fn by_others(mut self) -> Self {
        self.afforded_mut().others = true;
        self
    }
    /// The place the actor is in affords it, without the request naming it.
    pub fn here(mut self) -> Self {
        self.afforded_mut().here = true;
        self
    }
    /// What affords it is used on one's person: a book is read, a phone scrolled, in hand. Requested with it
    /// lying within reach, it is picked up first ([`add_preparation`]).
    pub fn in_hand(mut self) -> Self {
        self.afforded_mut().in_hand = true;
        self
    }
    /// The kinds of room (def ids) it is done in, the likeliest first: homework in one's room, at a desk in
    /// a study, at a table. Done with something one has on one somewhere else, it is done in a room of these
    /// kinds in the house or flat one is in, if it has one ([`place_to_do`]): one goes there first.
    pub fn done_in(mut self, kinds: &[&str]) -> Self {
        self.afforded_mut()
            .done_in
            .extend(kinds.iter().map(|s| s.to_string()));
        self
    }
    /// A further condition on what affords it, beyond its names: `(sim, actor, thing)`. Keep it cheap: it
    /// runs for everything a player looks at.
    pub fn when(mut self, f: impl Fn(&Sim, Ent, Ent) -> bool + 'static) -> Self {
        self.afforded_mut().when = Some(Rc::new(f));
        self
    }
    /// Fills in what a request leaves out that the actor would never state (the form's `implicit`
    /// params), from the actor's situation. It runs before validation, in [`check`] and [`act`].
    pub fn infer(mut self, f: impl Fn(&Sim, Ent, &mut ActionRequest) + 'static) -> Self {
        self.infer = Some(Rc::new(f));
        self
    }
    pub fn form(mut self, form: crate::form::Form) -> Self {
        self.form = Some(form);
        self
    }
    pub fn sexual(mut self) -> Self {
        self.sexual = true;
        self
    }
    /// Its steps run by the clock: pace factors do not stretch them.
    pub fn clock_bound(mut self) -> Self {
        self.clock_bound = true;
        self
    }
    /// The actor sleeps through it: [`wake`] leaves it be and [`rouse`] ends it.
    pub fn asleep(mut self) -> Self {
        self.asleep = true;
        self
    }
    pub fn wakeable(mut self) -> Self {
        self.wakeable = true;
        self
    }
    pub fn validate(
        mut self,
        f: impl Fn(&Sim, Ent, &ActionRequest) -> Result<(), Refusal> + 'static,
    ) -> Self {
        self.validate = Rc::new(f);
        self
    }
    /// Duration of step `n` (from 0).
    pub fn duration(
        mut self,
        f: impl Fn(&Sim, Ent, &ActionRequest, u32) -> Duration + 'static,
    ) -> Self {
        self.duration = Rc::new(f);
        self
    }
    /// What happens at the end of step `n`; return [`Step::Continue`] for another step.
    pub fn effect(
        mut self,
        f: impl Fn(&mut Sim, Ent, &ActionRequest, u32) -> Step + 'static,
    ) -> Self {
        self.effect = Rc::new(f);
        self
    }
    pub fn on_start(mut self, f: impl Fn(&mut Sim, Ent, &ActionRequest) + 'static) -> Self {
        self.on_start = Some(Rc::new(f));
        self
    }
    /// Called when the action is cut short, with the time spent in the current step.
    pub fn on_interrupt(
        mut self,
        f: impl Fn(&mut Sim, Ent, &ActionRequest, Duration) + 'static,
    ) -> Self {
        self.on_interrupt = Some(Rc::new(f));
        self
    }
}

impl std::fmt::Debug for ActionDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionDef")
            .field("id", &self.id)
            .field("sexual", &self.sexual)
            .field("wakeable", &self.wakeable)
            .field("asleep", &self.asleep)
            .field("clock_bound", &self.clock_bound)
            .finish()
    }
}

#[derive(Default)]
pub struct Actions {
    /// Operations and affordances, by id.
    defs: BTreeMap<String, Rc<ActionDef>>,
    /// Each operation's affordances, by id.
    affordances: BTreeMap<String, Vec<String>>,
    preparations: Vec<Preparation>,
    classifiers: Vec<Classifier>,
    constraints: Vec<Constraint>,
    paces: Vec<Pace>,
    pub(crate) step_kind: Option<EventKind>,
}

impl Actions {
    /// An operation or an affordance.
    pub fn get(&self, id: &str) -> Option<Rc<ActionDef>> {
        self.defs.get(id).cloned()
    }
    /// The definition a request runs: its affordance, or its operation.
    pub fn for_request(&self, req: &ActionRequest) -> Option<Rc<ActionDef>> {
        self.get(req.kind())
    }
    /// The affordances of operation `op`.
    pub fn affordances(&self, op: &str) -> impl Iterator<Item = Rc<ActionDef>> + '_ {
        self.affordances
            .get(op)
            .into_iter()
            .flatten()
            .filter_map(|id| self.get(id))
    }
    /// Whether operation `op` is done in ways things afford, so that its requests take `how`.
    pub fn is_afforded_op(&self, op: &str) -> bool {
        self.affordances.contains_key(op)
    }
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.defs.keys().map(String::as_str)
    }
    pub fn defs(&self) -> impl Iterator<Item = &ActionDef> {
        self.defs.values().map(|d| &**d)
    }
}

/// The definition of an operation or affordance.
pub fn def(sim: &Sim, id: &str) -> Option<Rc<ActionDef>> {
    sim.res::<Actions>().get(id)
}

/// Registers an operation, or an affordance of one ([`ActionDef::of`]). Its id must be in the registering
/// mod's namespace; an affordance's operation must be defined first.
pub fn define(sim: &mut Sim, def: ActionDef) -> anyhow::Result<()> {
    let ns = sim.namespace();
    if !ns.is_empty() && !def.id.starts_with(&format!("{ns}:")) {
        anyhow::bail!(
            "mod {ns:?} may only define actions in its namespace, got {:?}",
            def.id
        );
    }
    let actions = sim.res_mut::<Actions>();
    if actions.defs.contains_key(&def.id) {
        anyhow::bail!("action {:?} defined twice", def.id);
    }
    if let Some(a) = &def.afforded {
        if actions.defs.get(&a.op).is_none_or(|o| o.afforded.is_some()) {
            anyhow::bail!("affordance {:?} of unknown operation {:?}", def.id, a.op);
        }
        actions
            .affordances
            .entry(a.op.clone())
            .or_default()
            .push(def.id.clone());
    }
    actions.defs.insert(def.id.clone(), Rc::new(def));
    Ok(())
}

/// Adds a step that a refused request implies: something obviously part of doing it that clears what
/// refused it (taking off a garment to put it away, picking up what is to be put somewhere). The step runs
/// first, as part of the same action, for the player and NPCs alike; when the step is itself impossible,
/// the request is refused for the step's reason, which says what is in the way. Return `None` for
/// refusals the step does not clear.
pub fn add_preparation(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest, &Refusal) -> Option<ActionRequest> + 'static,
) {
    sim.res_mut::<Actions>().preparations.push(Rc::new(f));
}

/// Whether `thing` affords `def` to `actor`: it has one of the affordance's names and meets its condition
/// (and, for what a place affords whoever is in it, the actor is there).
pub fn affords(sim: &Sim, actor: Ent, thing: Ent, def: &ActionDef) -> bool {
    let Some(a) = &def.afforded else {
        return false;
    };
    if !sim.is_alive(thing)
        || (a.others && thing == actor)
        || (a.here && space::place_of(sim, actor) != Some(thing))
    {
        return false;
    }
    let v = thing.view(&sim.world);
    let named =
        a.by.iter()
            .any(|n| sim.names.id(n).is_some_and(|id| v.has(Entity::new(id))));
    named && a.when.as_ref().is_none_or(|w| w(sim, actor, thing))
}

/// The affordances `thing` offers `actor`, of every operation.
pub fn afforded_by(sim: &Sim, actor: Ent, thing: Ent) -> Vec<Rc<ActionDef>> {
    sim.res::<Actions>()
        .defs
        .values()
        .filter(|d| affords(sim, actor, thing, d))
        .cloned()
        .collect()
}

/// What the place `actor` is in affords whoever is there (cooking in a kitchen).
pub fn here(sim: &Sim, actor: Ent) -> Vec<Rc<ActionDef>> {
    let Some(place) = space::place_of(sim, actor) else {
        return Vec::new();
    };
    sim.res::<Actions>()
        .defs
        .values()
        .filter(|d| d.afforded.as_ref().is_some_and(|a| a.here) && affords(sim, actor, place, d))
        .cloned()
        .collect()
}

/// The affordances the actor offers themselves with no target (crying, reminiscing).
pub fn own(sim: &Sim) -> Vec<Rc<ActionDef>> {
    sim.res::<Actions>()
        .defs
        .values()
        .filter(|d| d.afforded.as_ref().is_some_and(|a| a.actor))
        .cloned()
        .collect()
}

/// What affords a request of affordance `def`: the place the actor is in, for what a place affords;
/// otherwise its first target, or the actor when it names none.
pub fn affording(sim: &Sim, actor: Ent, def: &ActionDef, req: &ActionRequest) -> Option<Ent> {
    let a = def.afforded.as_ref()?;
    if a.here {
        return space::place_of(sim, actor);
    }
    match req.targets.first() {
        Some(&t) => Some(t),
        None => a.actor.then_some(actor),
    }
}

/// Where `actor` would go to do `req` because where they are does not suit it ([`ActionDef::done_in`]): a
/// room of the house or flat they are in ([`space::unit_of`]) of the kinds it is done in, the likeliest kind
/// first, among those they may enter, as placement rules choose for them (their own room). `None` when
/// where they are suits it, when it is done anywhere, when what affords it is not on them, or when no room
/// there suits it.
pub fn place_to_do(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<Ent> {
    let def = sim.res::<Actions>().for_request(req)?;
    let thing = affording(sim, actor, &def, req)?;
    suited_elsewhere(sim, actor, def.afforded.as_ref()?, thing)
}

fn suited_elsewhere(sim: &Sim, actor: Ent, a: &Afforded, thing: Ent) -> Option<Ent> {
    if a.done_in.is_empty() || !space::is_within(sim, thing, actor) {
        return None;
    }
    let here = space::place_of(sim, actor)?;
    let kinds: Vec<Ent> = a.done_in.iter().filter_map(|k| sim.def(k)).collect();
    if kinds.iter().any(|k| space::is_kind(sim, here, *k)) {
        return None;
    }
    let rooms = space::rooms(sim, space::unit_of(sim, here));
    kinds.iter().find_map(|k| {
        let fit: Vec<Ent> = rooms
            .iter()
            .copied()
            .filter(|r| space::is_kind(sim, *r, *k) && crate::access::permitted(sim, actor, *r))
            .collect();
        space::choose_room(sim, actor, &fit)
    })
}

/// Adds a classifier that can mark a request as sexual, for actions whose sexual nature depends on their
/// content (a remark is sexual if what it says is). Classifiers only ever add: a request is sexual if its
/// definition or any classifier says so.
pub fn add_sexual_classifier(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest) -> bool + 'static,
) {
    sim.res_mut::<Actions>().classifiers.push(Rc::new(f));
}

/// Adds a constraint on what an agent can do at all, whatever the action: an unconscious person does
/// nothing, someone with a broken leg does not walk. It runs in [`check`] for every request, at start and
/// at every step boundary, after the action's own validation.
pub fn add_constraint(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest) -> Result<(), Refusal> + 'static,
) {
    sim.res_mut::<Actions>().constraints.push(Rc::new(f));
}

/// Adds a factor on how long each step of an action takes for its actor (an injured leg makes walking
/// slower). Factors multiply; 1.0 means no effect. A step's duration is fixed when the step starts.
pub fn add_pace(sim: &mut Sim, f: impl Fn(&Sim, Ent, &ActionRequest) -> f64 + 'static) {
    sim.res_mut::<Actions>().paces.push(Rc::new(f));
}

/// The product of every pace factor for this request; non-positive or non-finite factors are ignored.
pub fn pace(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    sim.res::<Actions>()
        .paces
        .iter()
        .map(|p| p(sim, actor, req))
        .filter(|f| f.is_finite() && *f > 0.0)
        .product()
}

/// Whether the actor sleeps through what `kind` names ([`ActionDef::asleep`]): an operation or an
/// affordance, as [`ActionRequest::kind`] gives it.
pub fn sleeps_through(sim: &Sim, kind: &str) -> bool {
    sim.res::<Actions>().get(kind).is_some_and(|d| d.asleep)
}

pub fn is_sexual(sim: &Sim, actor: Ent, req: &ActionRequest) -> bool {
    let actions = sim.res::<Actions>();
    actions.for_request(req).is_some_and(|d| d.sexual)
        || actions.classifiers.iter().any(|c| c(sim, actor, req))
}

/// Everything the registry requires of a request, without starting it: it can be done now, or the steps
/// it implies can (it is checked again when its turn comes).
pub fn check(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<Rc<ActionDef>, Refusal> {
    plan(sim, actor, req)?;
    resolve(sim, &completed(sim, actor, req.clone()))
}

/// How many implied steps deep a request may go.
const MAX_PREPARATION: usize = 3;

/// What doing `req` takes: the steps it implies, then `req`, each with what it infers filled in. Refused
/// when `req` cannot be done and nothing it implies clears the way, or when what it implies cannot be done
/// (for that step's reason, which says what is in the way).
pub fn plan(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<Vec<ActionRequest>, Refusal> {
    plan_at(sim, actor, req, 0)
}

fn plan_at(
    sim: &Sim,
    actor: Ent,
    req: &ActionRequest,
    depth: usize,
) -> Result<Vec<ActionRequest>, Refusal> {
    let why = match prepare(sim, actor, req) {
        Ok((_, req)) => return Ok(vec![req]),
        Err(r) => r,
    };
    if depth >= MAX_PREPARATION || !involved_alive(sim, actor, req) {
        return Err(why);
    }
    let preparations = sim.res::<Actions>().preparations.clone();
    for p in preparations {
        let Some(step) = p(sim, actor, req, &why) else {
            continue;
        };
        if step == *req {
            continue;
        }
        let mut steps = plan_at(sim, actor, &step, depth + 1)?;
        steps.push(completed(sim, actor, req.clone()));
        return Ok(steps);
    }
    Err(why)
}

fn involved_alive(sim: &Sim, actor: Ent, req: &ActionRequest) -> bool {
    sim.is_alive(actor) && req.involved().all(|e| sim.is_alive(e))
}

/// The definition `req` runs, with `how` as it stands.
fn resolve(sim: &Sim, req: &ActionRequest) -> Result<Rc<ActionDef>, Refusal> {
    let actions = sim.res::<Actions>();
    let op = actions
        .get(&req.action)
        .filter(|d| d.afforded.is_none())
        .ok_or_else(|| Refusal::new("base:unknown_action", req.action.clone()))?;
    match &req.how {
        None if actions.is_afforded_op(&req.action) => {
            Err(Refusal::new("base:how", req.action.clone()))
        }
        None => Ok(op),
        Some(how) => actions
            .get(how)
            .filter(|d| d.afforded.as_ref().is_some_and(|a| a.op == req.action))
            .ok_or_else(|| Refusal::new("base:unknown_action", how.clone())),
    }
}

/// Whether what `req` names as affording it does so for `actor`, and a thing is within their reach.
fn check_afforded(
    sim: &Sim,
    actor: Ent,
    def: &ActionDef,
    req: &ActionRequest,
) -> Result<(), Refusal> {
    let Some(a) = &def.afforded else {
        return Ok(());
    };
    let Some(thing) = affording(sim, actor, def, req) else {
        return Err(Refusal::new(
            if a.here {
                "base:nowhere"
            } else {
                "base:bad_request"
            },
            format!("{} needs what affords it", def.id),
        ));
    };
    if a.actor && !a.here && req.targets.is_empty() {
        return Ok(());
    }
    if !affords(sim, actor, thing, def) {
        return Err(Refusal::new(
            if a.here {
                "base:not_here"
            } else {
                "base:not_afforded"
            },
            format!("{} by {}", def.id, crate::life::display_name(sim, thing)),
        ));
    }
    // Places and people are where they are; the affordance says where one must be to use them.
    let v = thing.view(&sim.world);
    if !v.has(space::Place::id())
        && !crate::life::is_person(sim, thing)
        && !crate::carry::within_reach(sim, actor, thing)
    {
        return Err(Refusal::new(
            "base:out_of_reach",
            crate::life::display_name(sim, thing),
        ));
    }
    if a.in_hand && !space::is_within(sim, thing, actor) {
        return Err(Refusal::new(
            "base:not_held",
            crate::life::display_name(sim, thing),
        ));
    }
    if let Some(to) = suited_elsewhere(sim, actor, a, thing) {
        return Err(Refusal::new(
            "base:not_suited",
            format!("{} in {}", def.id, crate::life::display_name(sim, to)),
        ));
    }
    Ok(())
}

/// Checks `req` and returns it with what its action infers filled in. Nothing of the request reaches the
/// action (its inference included) until the actor and everything the request names are known to exist.
fn prepare(
    sim: &Sim,
    actor: Ent,
    req: &ActionRequest,
) -> Result<(Rc<ActionDef>, ActionRequest), Refusal> {
    if !sim.world.is_alive(Entity::new(actor.0)) || !actor.view(&sim.world).has(Agent::id()) {
        return Err(Refusal::new("base:not_an_agent", format!("#{}", actor.0)));
    }
    for e in req.involved() {
        if !sim.world.is_alive(Entity::new(e.0)) {
            return Err(Refusal::new("base:no_such_entity", format!("#{}", e.0)));
        }
    }
    let mut req = req.clone();
    let def = resolve(sim, &req)?;
    check_afforded(sim, actor, &def, &req)?;
    if let Some(f) = &def.infer {
        f(sim, actor, &mut req);
    }
    if is_sexual(sim, actor, &req) {
        invariant::check(sim, std::iter::once(actor).chain(req.involved()))?;
    }
    (def.validate)(sim, actor, &req)?;
    for c in &sim.res::<Actions>().constraints {
        c(sim, actor, &req)?;
    }
    Ok((def, req))
}

pub fn doing(sim: &Sim, actor: Ent) -> Option<Doing> {
    if !sim.world.is_alive(Entity::new(actor.0)) {
        return None;
    }
    actor.view(&sim.world).try_cloned::<&Doing>()
}

pub fn is_busy(sim: &Sim, actor: Ent) -> bool {
    sim.world.is_alive(Entity::new(actor.0)) && actor.view(&sim.world).has(Doing::id())
}

/// The request with what it leaves out inferred by its action ([`ActionDef::infer`]).
pub fn completed(sim: &Sim, actor: Ent, mut req: ActionRequest) -> ActionRequest {
    if !involved_alive(sim, actor, &req) {
        return req;
    }
    if let Some(f) = sim
        .res::<Actions>()
        .for_request(&req)
        .and_then(|d| d.infer.clone())
    {
        f(sim, actor, &mut req);
    }
    req
}

/// Starts an action, with the steps it implies first. Refused if the actor is busy; call [`interrupt`]
/// first to switch.
pub fn act(sim: &mut Sim, actor: Ent, req: ActionRequest) -> Result<(), Refusal> {
    let mut steps = plan(sim, actor, &req)?;
    if is_busy(sim, actor) {
        return Err(Refusal::new("base:busy", "already doing something"));
    }
    actor.view(&sim.world).remove(AwaitingInput::id());
    let first = steps.remove(0);
    start(sim, actor, first, steps)
}

/// Starts one step of an action, `then` the rest.
fn start(
    sim: &mut Sim,
    actor: Ent,
    req: ActionRequest,
    then: Vec<ActionRequest>,
) -> Result<(), Refusal> {
    let (def, req) = prepare(sim, actor, &req)?;
    let now = sim.now();
    schedule_step(sim, actor, req.clone(), then, &def, 0, now);
    sim.emit(ActionStarted {
        actor,
        request: req.clone(),
        place: space::place_of(sim, actor),
        at: now,
    });
    if let Some(f) = &def.on_start {
        f(sim, actor, &req);
    }
    Ok(())
}

fn schedule_step(
    sim: &mut Sim,
    actor: Ent,
    request: ActionRequest,
    then: Vec<ActionRequest>,
    def: &ActionDef,
    step: u32,
    started: Time,
) {
    let factor = if def.clock_bound {
        1.0
    } else {
        pace(sim, actor, &request)
    };
    let d =
        Duration::from_secs_f64((def.duration)(sim, actor, &request, step).as_secs_f64() * factor)
            .max(MIN_STEP);
    let kind = sim.res::<Actions>().step_kind.expect("base registered");
    let now = sim.now();
    let event = sim.schedule_in(d, kind, actor, step as u64);
    actor.view(&sim.world).set(Doing {
        request,
        then,
        started,
        step,
        step_started: now,
        step_ends: now + d,
        event,
    });
}

pub(crate) fn on_step(sim: &mut Sim, actor: Ent, step: u32) {
    let Some(doing) = doing(sim, actor) else {
        return;
    };
    if doing.step != step {
        return;
    }
    let req = doing.request;
    let def = match prepare(sim, actor, &req).map(|(d, _)| d) {
        Ok(def) => def,
        Err(refusal) => {
            actor.view(&sim.world).remove(Doing::id());
            sim.emit(ActionFailed {
                actor,
                request: req,
                refusal,
            });
            crate::decide::idle(sim, actor);
            return;
        }
    };
    match (def.effect)(sim, actor, &req, step) {
        Step::Continue if sim.world.is_alive(Entity::new(actor.0)) => {
            schedule_step(sim, actor, req, doing.then, &def, step + 1, doing.started);
        }
        _ => {
            let alive = sim.world.is_alive(Entity::new(actor.0));
            if alive {
                actor.view(&sim.world).remove(Doing::id());
            }
            let place = space::place_of(sim, actor);
            let now = sim.now();
            sim.emit(ActionCompleted {
                actor,
                request: req,
                place,
                at: now,
            });
            // The next step is planned again as it now stands: what the last step left may imply more.
            let mut then = doing.then;
            if alive && !then.is_empty() && !is_busy(sim, actor) {
                let next = then.remove(0);
                let started = plan(sim, actor, &next).and_then(|mut steps| {
                    let first = steps.remove(0);
                    steps.extend(then);
                    start(sim, actor, first, steps)
                });
                match started {
                    Ok(()) => return,
                    Err(refusal) => sim.emit(ActionFailed {
                        actor,
                        request: next,
                        refusal,
                    }),
                }
            }
            crate::decide::idle(sim, actor);
        }
    }
}

/// Cuts the actor's current action short. Returns whether there was one. The actor is left idle; the
/// caller decides what happens next.
pub fn interrupt(sim: &mut Sim, actor: Ent) -> bool {
    let Some(doing) = doing(sim, actor) else {
        return false;
    };
    sim.cancel(doing.event);
    actor.view(&sim.world).remove(Doing::id());
    let elapsed = sim.now() - doing.step_started;
    if let Some(def) = sim.res::<Actions>().for_request(&doing.request)
        && let Some(f) = &def.on_interrupt
    {
        f(sim, actor, &doing.request, elapsed);
    }
    sim.emit(ActionInterrupted {
        actor,
        request: doing.request,
        after: elapsed,
    });
    true
}

/// Ends the actor's current step now, as though its time were up: its effect runs and the action goes on
/// or completes as it would have then. Returns whether there was one.
pub fn finish_step(sim: &mut Sim, actor: Ent) -> bool {
    let Some(mut d) = doing(sim, actor) else {
        return false;
    };
    sim.cancel(d.event);
    let kind = sim.res::<Actions>().step_kind.expect("base registered");
    d.event = sim.schedule_in(Duration::ZERO, kind, actor, d.step as u64);
    d.step_ends = sim.now();
    actor.view(&sim.world).set(d);
    true
}

/// Gives an agent the chance to reconsider: if it is idle, or doing something wakeable and not asleep, it
/// decides again now. Mods call this when something happens that an agent may want to respond to (a need
/// becoming pressing, food being ready). It does not wake a sleeper; see [`rouse`].
pub fn wake(sim: &mut Sim, actor: Ent) {
    reconsider(sim, actor, false);
}

/// Like [`wake`], and also wakes a sleeper: for what wakes people (being spoken to, an alarm, pain, an urgent
/// bladder, cold).
pub fn rouse(sim: &mut Sim, actor: Ent) {
    reconsider(sim, actor, true);
}

fn reconsider(sim: &mut Sim, actor: Ent, rouse: bool) {
    match doing(sim, actor) {
        Some(d) => {
            let (asleep, wakeable) = sim
                .res::<Actions>()
                .for_request(&d.request)
                .map_or((false, false), |def| (def.asleep, def.wakeable));
            // A sleeper roused is awake whatever comes next; someone merely given the chance to reconsider
            // stops only for something they would rather do.
            let cut = if asleep {
                rouse
            } else {
                wakeable && !crate::decide::would_carry_on(sim, actor, &d.request)
            };
            if cut {
                interrupt(sim, actor);
                crate::decide::idle(sim, actor);
            }
        }
        None => crate::decide::idle(sim, actor),
    }
}

// ----- signals ---------------------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
pub struct ActionStarted {
    pub actor: Ent,
    pub request: ActionRequest,
    pub place: Option<Ent>,
    pub at: Time,
}

#[derive(Serialize, Clone, Debug)]
pub struct ActionCompleted {
    pub actor: Ent,
    pub request: ActionRequest,
    pub place: Option<Ent>,
    pub at: Time,
}

#[derive(Serialize, Clone, Debug)]
pub struct ActionFailed {
    pub actor: Ent,
    pub request: ActionRequest,
    pub refusal: Refusal,
}

#[derive(Serialize, Clone, Debug)]
pub struct ActionInterrupted {
    pub actor: Ent,
    pub request: ActionRequest,
    pub after: Duration,
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.tag::<Agent>("base:Agent")?;
    sim.tag::<External>("base:External")?;
    sim.tag::<AwaitingInput>("base:AwaitingInput")?;
    sim.component::<Doing>("base:Doing")?;
    sim.insert_res(Actions::default());
    let kind = sim.on_event("base:step", |sim, ev| {
        on_step(sim, ev.subject, ev.arg as u32)
    })?;
    sim.res_mut::<Actions>().step_kind = Some(kind);
    sim.observable::<ActionStarted>("base:ActionStarted")?;
    sim.observable::<ActionCompleted>("base:ActionCompleted")?;
    sim.observable::<ActionFailed>("base:ActionFailed")?;
    sim.observable::<ActionInterrupted>("base:ActionInterrupted")?;
    Ok(())
}
