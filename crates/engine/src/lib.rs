//! The worldsim engine.
//!
//! The engine is zero-core: it is only
//! - the **scheduler** ([`Sim::schedule`], [`Sim::advance`]): event-driven time with no fixed step;
//! - the **data store** ([`Sim::world`], a flecs world, plus [`Names`] and [`Defs`] for stable names), which
//!   holds all simulation state and saves and restores it ([`save`]);
//! - the **mod host** ([`modhost`], [`data`]): loads mods, their code registrations and their data files;
//! - the **resolution contract** ([`resolution`]): refine/coarsen with conservation checking.
//!
//! It knows nothing about people, places or any setting. Everything else, including the base game, is
//! mods. Mods talk to the engine only through [`Sim`] and to each other through registered names,
//! resources and signals, so that a mod could later be a WASM module behind the same interface.

pub mod data;
pub mod modhost;
pub mod resolution;
pub mod save;
pub mod schedule;
pub mod store;
pub mod time;

pub use flecs_ecs;
pub use resolution::{Direction, Ledger, Plan, ResolutionError, Transition};
pub use schedule::{Clock, Event, EventId, EventKind};
pub use store::{Defs, Ent, Kind, Names};
pub use time::{Duration, Time};

use flecs_ecs::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

pub type Handler = Rc<dyn Fn(&mut Sim, Event)>;
type SignalHandler = Rc<dyn Fn(&mut Sim, &dyn Any)>;
type ReadyHook = Rc<dyn Fn(&mut Sim) -> anyhow::Result<()>>;
type ToJson = fn(&dyn Any) -> Value;

/// A request from inside the simulation for the driver to stop advancing, for example because an agent
/// controlled from outside must decide what to do. `reason` is a namespaced name chosen by the mod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Halt {
    pub reason: String,
    pub subject: u64,
}

/// How far [`Sim::advance`] runs.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Until {
    /// Run every event up to and including this instant, then set the clock to it. Halts are reported but
    /// do not stop the run.
    Time(Time),
    /// Run until an event raises a halt, or until the limit as with [`Until::Time`].
    Halt { limit: Time },
}

#[derive(Debug, Default)]
pub struct Advanced {
    pub now: Time,
    pub events: u64,
    pub halts: Vec<Halt>,
}

struct KindEntry {
    name: String,
    handler: Handler,
}

pub struct Sim {
    pub world: World,
    pub names: Names,
    pub defs: Defs,
    sched: schedule::Scheduler,
    kinds: Vec<KindEntry>,
    kind_by_name: HashMap<String, EventKind>,
    signals: HashMap<TypeId, Vec<(Rc<str>, SignalHandler)>>,
    observable: HashMap<TypeId, (String, ToJson)>,
    outbox: Option<Vec<(String, Value)>>,
    resources: HashMap<TypeId, Box<dyn Any>>,
    pub(crate) transitions: HashMap<String, resolution::Stages>,
    ready: Vec<(When, ReadyHook)>,
    /// What registration left in the world; see [`save`].
    pub(crate) registered: Option<save::Registered>,
    /// The mods loaded, as (id, version), in load order.
    pub(crate) mods: Vec<(String, String)>,
    halts: Vec<Halt>,
    /// Namespace of the mod currently registering; names it registers must start with `"<ns>:"`.
    namespace: String,
    /// Time spent per label while profiling is on; see [`Sim::set_profiling`].
    profile: RefCell<Option<BTreeMap<String, Span>>>,
}

/// Calls and total wall time recorded under one profiling label.
#[derive(Clone, Copy, Debug, Default)]
pub struct Span {
    pub calls: u64,
    pub time: std::time::Duration,
}

impl Default for Sim {
    fn default() -> Self {
        Self::new()
    }
}

impl Sim {
    pub fn new() -> Self {
        Sim {
            world: World::new(),
            names: Names::default(),
            defs: Defs::default(),
            sched: Default::default(),
            kinds: Vec::new(),
            kind_by_name: HashMap::new(),
            signals: HashMap::new(),
            observable: HashMap::new(),
            outbox: None,
            resources: HashMap::new(),
            transitions: HashMap::new(),
            ready: Vec::new(),
            registered: None,
            mods: Vec::new(),
            halts: Vec::new(),
            namespace: String::new(),
            profile: RefCell::new(None),
        }
    }

    // ----- names -------------------------------------------------------------------------------------

    fn check_ns(&self, name: &str) -> anyhow::Result<()> {
        if self.namespace.is_empty() {
            return Ok(());
        }
        match name.split_once(':') {
            Some((ns, rest)) if ns == self.namespace && !rest.is_empty() => Ok(()),
            _ => anyhow::bail!(
                "mod {:?} may only register names in its namespace, got {name:?}",
                self.namespace
            ),
        }
    }

    /// The namespace names are being registered in (the loading mod's id), or "" outside mod loading.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub(crate) fn set_namespace(&mut self, ns: &str) {
        self.namespace = ns.to_string();
    }

    /// Registers a component type under a name, with its serde form for data files and the protocol.
    pub fn component<T>(&mut self, name: &str) -> anyhow::Result<Entity>
    where
        T: ComponentId
            + DataComponent
            + ComponentType<flecs_ecs::core::Struct>
            + Serialize
            + DeserializeOwned
            + Default
            + 'static,
    {
        self.check_ns(name)?;
        Ok(Entity::new(
            self.names
                .component::<T>(&self.world, name)
                .map_err(anyhow::Error::msg)?,
        ))
    }

    /// Registers a zero-sized Rust type as a named tag.
    pub fn tag<T: ComponentId>(&mut self, name: &str) -> anyhow::Result<Entity> {
        self.check_ns(name)?;
        Ok(Entity::new(
            self.names
                .typed_tag::<T>(&self.world, name, Kind::Tag)
                .map_err(anyhow::Error::msg)?,
        ))
    }

    /// Registers a zero-sized Rust type as a named relation, used as `(R, target)` pairs.
    pub fn relation<T: ComponentId>(&mut self, name: &str) -> anyhow::Result<Entity> {
        self.check_ns(name)?;
        Ok(Entity::new(
            self.names
                .typed_tag::<T>(&self.world, name, Kind::Relation)
                .map_err(anyhow::Error::msg)?,
        ))
    }

    /// Declares a tag or relation with no Rust type. Data files use this to add vocabulary.
    pub fn runtime_id(&mut self, name: &str, kind: Kind) -> anyhow::Result<Entity> {
        self.check_ns(name)?;
        Ok(Entity::new(
            self.names
                .runtime(&self.world, name, kind)
                .map_err(anyhow::Error::msg)?,
        ))
    }

    /// The id registered under `name`. Panics if missing: a mod asking for a name it depends on is a
    /// load-order bug.
    pub fn id(&self, name: &str) -> Entity {
        Entity::new(
            self.names
                .id(name)
                .unwrap_or_else(|| panic!("no component, tag or relation named {name:?}")),
        )
    }

    /// The entity defined in data under this def id, if any.
    pub fn def(&self, name: &str) -> Option<Ent> {
        self.defs.get(name)
    }

    /// Records a stable def id for an entity created in code.
    pub fn name_def(&mut self, name: &str, e: Ent) -> anyhow::Result<()> {
        if self.defs.get(name).is_some() {
            anyhow::bail!("def {name:?} already exists");
        }
        self.defs.insert(name.to_string(), e);
        Ok(())
    }

    pub fn is_alive(&self, e: Ent) -> bool {
        e.0 != 0 && self.world.is_alive(Entity::new(e.0))
    }

    /// Deletes an entity, forgetting its def id if it had one.
    pub fn delete(&mut self, e: Ent) {
        self.defs.remove_ent(e);
        if self.world.is_alive(Entity::new(e.0)) {
            e.view(&self.world).destruct();
        }
    }

    /// Everything registered by name on an entity, in serde form.
    pub fn entity_json(&self, e: Ent) -> Value {
        let mut v = self.names.entity_json(&self.world, Entity::new(e.0));
        if let Some(def) = self.defs.name_of(e) {
            v["def"] = Value::String(def.to_string());
        }
        v["id"] = Value::from(e.0);
        v
    }

    // ----- scheduler -----------------------------------------------------------------------------------

    pub fn now(&self) -> Time {
        self.sched.now.now()
    }

    pub fn clock(&self) -> Clock {
        self.sched.now.clone()
    }

    /// Sets the clock. Only allowed before anything is scheduled, to place a new world on its timeline.
    pub fn set_now(&mut self, t: Time) -> anyhow::Result<()> {
        if self.sched.pending() > 0 {
            anyhow::bail!(
                "cannot move the clock with {} events pending",
                self.sched.pending()
            );
        }
        self.sched.now.set(t);
        Ok(())
    }

    /// Registers the handler for a named event kind.
    pub fn on_event(
        &mut self,
        name: &str,
        handler: impl Fn(&mut Sim, Event) + 'static,
    ) -> anyhow::Result<EventKind> {
        self.check_ns(name)?;
        if self.kind_by_name.contains_key(name) {
            anyhow::bail!("event kind {name:?} already has a handler");
        }
        let kind = EventKind(self.kinds.len() as u32);
        self.kinds.push(KindEntry {
            name: name.to_string(),
            handler: Rc::new(handler),
        });
        self.kind_by_name.insert(name.to_string(), kind);
        Ok(kind)
    }

    pub fn event_kind(&self, name: &str) -> Option<EventKind> {
        self.kind_by_name.get(name).copied()
    }

    pub fn event_kind_name(&self, kind: EventKind) -> &str {
        &self.kinds[kind.0 as usize].name
    }

    /// Schedules an event. Times in the past are moved to now.
    pub fn schedule(&mut self, at: Time, kind: EventKind, subject: Ent, arg: u64) -> EventId {
        self.sched.schedule(at, kind, subject, arg)
    }

    pub fn schedule_in(
        &mut self,
        after: Duration,
        kind: EventKind,
        subject: Ent,
        arg: u64,
    ) -> EventId {
        let at = self.now() + after;
        self.sched.schedule(at, kind, subject, arg)
    }

    /// Cancels a pending event. Returns whether it was still pending.
    pub fn cancel(&mut self, id: EventId) -> bool {
        self.sched.cancel(id)
    }

    pub fn is_pending(&self, id: EventId) -> bool {
        self.sched.is_pending(id)
    }

    pub fn pending_events(&self) -> usize {
        self.sched.pending()
    }

    pub fn next_event_time(&mut self) -> Option<Time> {
        self.sched.peek_time()
    }

    /// Asks the driver to stop. See [`Until::Halt`].
    pub fn halt(&mut self, reason: &str, subject: u64) {
        self.halts.push(Halt {
            reason: reason.to_string(),
            subject,
        });
    }

    fn dispatch(&mut self, ev: Event) {
        let handler = self.kinds[ev.kind.0 as usize].handler.clone();
        if self.profiling() {
            let t = std::time::Instant::now();
            handler(self, ev);
            let label = format!("event {}", self.kinds[ev.kind.0 as usize].name);
            self.record_span(&label, t.elapsed());
        } else {
            handler(self, ev);
        }
    }

    // ----- profiling -----------------------------------------------------------------------------------

    /// Starts (clearing earlier records) or stops recording wall time per event kind and labelled span.
    pub fn set_profiling(&mut self, on: bool) {
        *self.profile.get_mut() = on.then(BTreeMap::new);
    }

    pub fn profiling(&self) -> bool {
        self.profile.borrow().is_some()
    }

    /// Adds one call taking `time` under `label`; nothing while profiling is off. Spans nest: an event's
    /// time includes the spans recorded inside it.
    pub fn record_span(&self, label: &str, time: std::time::Duration) {
        if let Some(p) = self.profile.borrow_mut().as_mut() {
            let s = match p.get_mut(label) {
                Some(s) => s,
                None => p.entry(label.to_string()).or_default(),
            };
            s.calls += 1;
            s.time += time;
        }
    }

    /// Runs `f`, recording its time under `label` while profiling is on.
    pub fn timed<R>(&self, label: &str, f: impl FnOnce() -> R) -> R {
        if !self.profiling() {
            return f();
        }
        let t = std::time::Instant::now();
        let r = f();
        self.record_span(label, t.elapsed());
        r
    }

    /// The spans recorded since profiling started.
    pub fn profile(&self) -> BTreeMap<String, Span> {
        self.profile.borrow().clone().unwrap_or_default()
    }

    /// Advances the world. See [`Until`].
    pub fn advance(&mut self, until: Until) -> Advanced {
        let (limit, stop_on_halt) = match until {
            Until::Time(t) => (t, false),
            Until::Halt { limit } => (limit, true),
        };
        let mut out = Advanced::default();
        while let Some(ev) = self.sched.pop_due(limit) {
            self.dispatch(ev);
            out.events += 1;
            if stop_on_halt && !self.halts.is_empty() {
                out.halts = std::mem::take(&mut self.halts);
                out.now = self.now();
                return out;
            }
        }
        if limit > self.sched.now.now() && limit != Time::MAX {
            self.sched.now.set(limit);
        }
        out.halts = std::mem::take(&mut self.halts);
        out.now = self.now();
        out
    }

    // ----- signals -------------------------------------------------------------------------------------

    /// Subscribes to a signal type. Signals are synchronous: handlers run inside [`Sim::emit`].
    pub fn subscribe<S: 'static>(&mut self, f: impl Fn(&mut Sim, &S) + 'static) {
        let h: SignalHandler = Rc::new(move |sim, any| {
            if let Some(s) = any.downcast_ref::<S>() {
                f(sim, s)
            }
        });
        let ty = std::any::type_name::<S>();
        let label: Rc<str> = format!(
            "signal {} -> {}",
            ty.rsplit("::").next().unwrap_or(ty),
            self.namespace
        )
        .into();
        self.signals
            .entry(TypeId::of::<S>())
            .or_default()
            .push((label, h));
    }

    /// Makes a signal type visible outside the simulation (to protocol clients) under a name.
    pub fn observable<S: Serialize + 'static>(&mut self, name: &str) -> anyhow::Result<()> {
        self.check_ns(name)?;
        fn to_json<S: Serialize + 'static>(a: &dyn Any) -> Value {
            a.downcast_ref::<S>()
                .and_then(|s| serde_json::to_value(s).ok())
                .unwrap_or(Value::Null)
        }
        self.observable
            .insert(TypeId::of::<S>(), (name.to_string(), to_json::<S>));
        Ok(())
    }

    pub fn emit<S: 'static>(&mut self, signal: S) {
        let tid = TypeId::of::<S>();
        if let Some(out) = self.outbox.as_mut()
            && let Some((name, to_json)) = self.observable.get(&tid)
        {
            out.push((name.clone(), to_json(&signal)));
        }
        let Some(handlers) = self.signals.get(&tid).cloned() else {
            return;
        };
        let profiling = self.profiling();
        for (label, h) in handlers {
            if profiling {
                let t = std::time::Instant::now();
                h(self, &signal);
                self.record_span(&label, t.elapsed());
            } else {
                h(self, &signal);
            }
        }
    }

    /// Starts recording observable signals; [`Sim::drain_outbox`] returns them.
    pub fn record_signals(&mut self, on: bool) {
        self.outbox = on.then(Vec::new);
    }

    pub fn drain_outbox(&mut self) -> Vec<(String, Value)> {
        self.outbox.as_mut().map(std::mem::take).unwrap_or_default()
    }

    // ----- resources -----------------------------------------------------------------------------------

    /// Stores a mod-defined value, one per type. Mods expose registries to each other this way.
    pub fn insert_res<R: 'static>(&mut self, r: R) {
        self.resources.insert(TypeId::of::<R>(), Box::new(r));
    }
    pub fn try_res<R: 'static>(&self) -> Option<&R> {
        self.resources
            .get(&TypeId::of::<R>())
            .and_then(|b| b.downcast_ref())
    }
    pub fn res<R: 'static>(&self) -> &R {
        self.try_res()
            .unwrap_or_else(|| panic!("resource {} missing", std::any::type_name::<R>()))
    }
    pub fn res_mut<R: 'static>(&mut self) -> &mut R {
        self.resources
            .get_mut(&TypeId::of::<R>())
            .and_then(|b| b.downcast_mut())
            .unwrap_or_else(|| panic!("resource {} missing", std::any::type_name::<R>()))
    }

    // ----- resolution and lifecycle --------------------------------------------------------------------

    /// Adds a stage to a named transition. The first stage registered under a name must come from the
    /// mod owning that namespace; other mods join existing transitions.
    pub fn transition(
        &mut self,
        name: &str,
        stage: impl Transition + 'static,
    ) -> anyhow::Result<()> {
        let stages = self.transitions.get(name);
        if stages.is_none() {
            self.check_ns(name)?;
        }
        self.transitions
            .entry(name.to_string())
            .or_default()
            .0
            .push(Rc::new(stage));
        Ok(())
    }

    /// Runs `f` once the world's state is in place: after data has loaded into a new world, or after a
    /// saved world is restored. For what is derived from the state and kept outside it (indexes,
    /// catalogs read from defs); `f` must not change the state, since a restored world is already whole.
    pub fn on_ready(&mut self, f: impl Fn(&mut Sim) -> anyhow::Result<()> + 'static) {
        self.ready.push((When::Always, Rc::new(f)));
    }

    /// Runs `f` once, when a new world is built from data: setting it up (placing it on its timeline,
    /// setting up the people in it, scheduling first events). Never runs for a restored world. Hooks of
    /// both kinds run in the order they were added, which follows mod load order.
    pub fn on_new_world(&mut self, f: impl Fn(&mut Sim) -> anyhow::Result<()> + 'static) {
        self.ready.push((When::NewWorld, Rc::new(f)));
    }

    pub(crate) fn run_ready(&mut self, new_world: bool) -> anyhow::Result<()> {
        let hooks = std::mem::take(&mut self.ready);
        for (when, h) in &hooks {
            if new_world || *when == When::Always {
                h(self)?;
            }
        }
        Ok(())
    }

    // ----- world-wide state ----------------------------------------------------------------------------

    /// Registers `T` as a component under `name` and gives the world its one value of it, kept on the
    /// component's own entity (a flecs singleton). State a mod keeps for the whole world, rather than per
    /// entity, lives here, in the data store, so that it is saved with the world. `T` must never be set
    /// on any other entity: [`Sim::single`] relies on the singleton being alone in its table.
    pub fn singleton<T>(&mut self, name: &str, value: T) -> anyhow::Result<Entity>
    where
        T: ComponentId
            + DataComponent
            + ComponentType<flecs_ecs::core::Struct>
            + Serialize
            + DeserializeOwned
            + Default
            + 'static,
    {
        let id = self.component::<T>(name)?;
        self.world.set(value);
        Ok(id)
    }

    /// The world's value of a [`Sim::singleton`].
    pub fn try_single<T: ComponentId + DataComponent>(&self) -> Option<&T> {
        store::singleton_in(&self.world)
    }

    pub fn single<T: ComponentId + DataComponent>(&self) -> &T {
        self.try_single()
            .unwrap_or_else(|| panic!("singleton {} missing", std::any::type_name::<T>()))
    }

    pub fn single_mut<T: ComponentId + DataComponent>(&mut self) -> &mut T {
        let id = T::entity_id(&self.world);
        // SAFETY: as in `try_single`; `&mut self` makes this the only borrow.
        let p = unsafe { flecs_ecs::sys::ecs_get_mut_id(self.world.ptr_mut(), id, id) } as *mut T;
        if p.is_null() {
            panic!("singleton {} missing", std::any::type_name::<T>());
        }
        unsafe { &mut *p }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum When {
    Always,
    NewWorld,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn advance_until_halt_stops_after_the_halting_event() {
        let mut sim = Sim::new();
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        let k = sim
            .on_event("t:e", move |sim, ev| {
                l.borrow_mut().push(ev.subject.0);
                if ev.subject == Ent(2) {
                    sim.halt("t:input", 2);
                }
            })
            .unwrap();
        for s in 1..=3 {
            sim.schedule(Time(s as i64 * 10), k, Ent(s), 0);
        }
        let a = sim.advance(Until::Halt { limit: Time(1000) });
        assert_eq!(a.now, Time(20));
        assert_eq!(
            a.halts,
            vec![Halt {
                reason: "t:input".into(),
                subject: 2
            }]
        );
        assert_eq!(*log.borrow(), vec![1, 2]);
        let a = sim.advance(Until::Time(Time(500)));
        assert_eq!(a.now, Time(500));
        assert_eq!(*log.borrow(), vec![1, 2, 3]);
    }

    #[test]
    fn signals_reach_subscribers_and_outbox() {
        #[derive(Serialize)]
        struct Ping(u32);
        let mut sim = Sim::new();
        let got = Rc::new(RefCell::new(0));
        let g = got.clone();
        sim.subscribe::<Ping>(move |_, p| *g.borrow_mut() += p.0);
        sim.observable::<Ping>("t:Ping").unwrap();
        sim.record_signals(true);
        sim.emit(Ping(3));
        assert_eq!(*got.borrow(), 3);
        assert_eq!(
            sim.drain_outbox(),
            vec![("t:Ping".to_string(), serde_json::json!(3))]
        );
    }

    #[test]
    fn namespaces_are_enforced_while_a_mod_registers() {
        let mut sim = Sim::new();
        sim.set_namespace("a");
        assert!(sim.on_event("a:x", |_, _| {}).is_ok());
        assert!(sim.on_event("b:x", |_, _| {}).is_err());
        assert!(sim.on_event("ax", |_, _| {}).is_err());
    }
}
