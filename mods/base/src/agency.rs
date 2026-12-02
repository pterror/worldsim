//! Actions: everything an agent does, the same for the player and for NPCs.
//!
//! An action is requested as an [`ActionRequest`] (what to do, to whom or what, about whom or what, with
//! which parameters) and defined by an [`ActionDef`] that any mod can register. Actions take time: each
//! runs in one or more steps, each step with a duration, and its effects happen at the end of the step.
//! Nothing happens between events, so a long action costs one scheduled event per step.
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
/// `targets` are the participants and things acted on; `refs` are what the action is about without
/// acting on it (the subject of a remark). Every entity the action involves goes in one of the two, never
/// in `params`, because the invariant checks run over them. Actions ignore params they do not know, so a
/// proposer may label why it proposed something (`"purpose": "needs:food"`) for its own appraiser.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ActionRequest {
    pub action: String,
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
    /// The shape of its requests, for clients composing them.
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
            form: None,
        }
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
    defs: BTreeMap<String, Rc<ActionDef>>,
    classifiers: Vec<Classifier>,
    constraints: Vec<Constraint>,
    paces: Vec<Pace>,
    pub(crate) step_kind: Option<EventKind>,
}

impl Actions {
    pub fn get(&self, id: &str) -> Option<Rc<ActionDef>> {
        self.defs.get(id).cloned()
    }
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.defs.keys().map(String::as_str)
    }
    pub fn defs(&self) -> impl Iterator<Item = &ActionDef> {
        self.defs.values().map(|d| &**d)
    }
}

/// Registers an action. Its id must be in the registering mod's namespace.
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
    actions.defs.insert(def.id.clone(), Rc::new(def));
    Ok(())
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

/// Whether the actor sleeps through `action` ([`ActionDef::asleep`]).
pub fn sleeps_through(sim: &Sim, action: &str) -> bool {
    sim.res::<Actions>().get(action).is_some_and(|d| d.asleep)
}

pub fn is_sexual(sim: &Sim, actor: Ent, req: &ActionRequest) -> bool {
    let actions = sim.res::<Actions>();
    actions.get(&req.action).is_some_and(|d| d.sexual)
        || actions.classifiers.iter().any(|c| c(sim, actor, req))
}

/// Everything the registry requires of a request, without starting it.
pub fn check(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<Rc<ActionDef>, Refusal> {
    prepare(sim, actor, req).map(|(def, _)| def)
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
    let def = sim
        .res::<Actions>()
        .get(&req.action)
        .ok_or_else(|| Refusal::new("base:unknown_action", req.action.clone()))?;
    for e in req.involved() {
        if !sim.world.is_alive(Entity::new(e.0)) {
            return Err(Refusal::new("base:no_such_entity", format!("#{}", e.0)));
        }
    }
    let mut req = req.clone();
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
    if let Some(f) = sim
        .res::<Actions>()
        .get(&req.action)
        .and_then(|d| d.infer.clone())
    {
        f(sim, actor, &mut req);
    }
    req
}

/// Starts an action. Refused if the actor is busy; call [`interrupt`] first to switch.
pub fn act(sim: &mut Sim, actor: Ent, req: ActionRequest) -> Result<(), Refusal> {
    let (def, req) = prepare(sim, actor, &req)?;
    if is_busy(sim, actor) {
        return Err(Refusal::new("base:busy", "already doing something"));
    }
    actor.view(&sim.world).remove(AwaitingInput::id());
    let now = sim.now();
    schedule_step(sim, actor, req.clone(), &def, 0, now);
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
    def: &ActionDef,
    step: u32,
    started: Time,
) {
    let factor = if def.clock_bound {
        1.0
    } else {
        pace(sim, actor, &request)
    };
    let d = Duration::from_secs_f64((def.duration)(sim, actor, &request, step).as_secs_f64() * factor)
        .max(MIN_STEP);
    let kind = sim.res::<Actions>().step_kind.expect("base registered");
    let now = sim.now();
    let event = sim.schedule_in(d, kind, actor.0, step as u64);
    actor.view(&sim.world).set(Doing {
        request,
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
    let def = match check(sim, actor, &req) {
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
            schedule_step(sim, actor, req, &def, step + 1, doing.started);
        }
        _ => {
            if sim.world.is_alive(Entity::new(actor.0)) {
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
    if let Some(def) = sim.res::<Actions>().get(&doing.request.action)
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
                .get(&d.request.action)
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
        on_step(sim, Ent(ev.subject), ev.arg as u32)
    })?;
    sim.res_mut::<Actions>().step_kind = Some(kind);
    sim.observable::<ActionStarted>("base:ActionStarted")?;
    sim.observable::<ActionCompleted>("base:ActionCompleted")?;
    sim.observable::<ActionFailed>("base:ActionFailed")?;
    sim.observable::<ActionInterrupted>("base:ActionInterrupted")?;
    Ok(())
}
