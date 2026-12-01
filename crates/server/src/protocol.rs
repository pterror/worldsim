//! The client protocol: JSON messages, one per WebSocket text frame.
//!
//! See `docs/architecture.md` for the message reference. This module is transport-free: it turns a
//! client's message into replies and pushes, so it can be tested and reused over other transports.

use flecs_ecs::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{calendar, decide, form, perceive, population, refer};
use worldsim_engine::modhost::Manifest;
use worldsim_engine::{Duration, Ent, Sim, Time, Until};

pub const PROTOCOL_VERSION: u32 = 1;

/// Upper bound for one `advance`, so a client cannot stall the server for an unbounded time.
pub const MAX_ADVANCE: Duration = Duration::days(30);

pub type ConnId = u64;

/// An entity named by numeric id or by def id.
#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum EntArg {
    Id(u64),
    Def(String),
}

#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Hello {
        #[serde(default)]
        protocol: Option<u32>,
    },
    Time,
    Get {
        entities: Vec<EntArg>,
    },
    Query {
        #[serde(default)]
        with: Vec<String>,
        #[serde(default, rename = "in")]
        within: Option<EntArg>,
    },
    Control {
        entity: EntArg,
    },
    Release,
    Options,
    Referents,
    Perceive {
        entities: Vec<EntArg>,
    },
    Choices {
        source: String,
    },
    Act {
        request: ActionRequest,
        #[serde(default)]
        interrupt: bool,
    },
    Check {
        request: ActionRequest,
    },
    Advance {
        until: AdvanceUntil,
        #[serde(default)]
        ms: Option<u64>,
    },
    Watch {
        entities: Vec<EntArg>,
    },
    Unwatch {
        entities: Vec<EntArg>,
    },
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdvanceUntil {
    /// Until an agent controlled by a client must act, or `ms` has passed.
    Input,
    /// Exactly `ms`, whatever happens.
    Time,
}

#[derive(Default)]
struct Session {
    controls: Option<Ent>,
    watching: BTreeSet<Ent>,
    last_sent: HashMap<Ent, Value>,
}

pub struct Server {
    pub sim: Sim,
    mods: Vec<Manifest>,
    sessions: BTreeMap<ConnId, Session>,
}

/// Messages to send: (connection, JSON text).
pub type Outgoing = Vec<(ConnId, String)>;

fn time_json(t: Time) -> Value {
    json!({ "ms": t.0, "iso": calendar::format(t) })
}

impl Server {
    pub fn new(mut sim: Sim, mods: Vec<Manifest>) -> Self {
        sim.record_signals(true);
        sim.drain_outbox();
        Server {
            sim,
            mods,
            sessions: BTreeMap::new(),
        }
    }

    pub fn connect(&mut self, conn: ConnId) {
        self.sessions.insert(conn, Session::default());
    }

    /// Releases whatever the connection controlled, handing it back to the simulation.
    pub fn disconnect(&mut self, conn: ConnId) {
        if let Some(s) = self.sessions.remove(&conn)
            && let Some(e) = s.controls
        {
            self.release(e);
        }
    }

    fn release(&mut self, e: Ent) {
        if self.sim.is_alive(e) {
            decide::set_external(&mut self.sim, e, false);
            population::update_resolution(&mut self.sim);
        }
    }

    fn ent(&self, a: &EntArg) -> Result<Ent, String> {
        let e = match a {
            EntArg::Id(id) => Ent(*id),
            EntArg::Def(name) => self
                .sim
                .def(name)
                .ok_or_else(|| format!("unknown def {name:?}"))?,
        };
        if e.is_none() || !self.sim.is_alive(e) {
            return Err(format!("no entity {a:?}"));
        }
        Ok(e)
    }

    /// Handles one message from `conn`. Returns the pushes it caused, then the reply to `conn`, last.
    pub fn handle_text(&mut self, conn: ConnId, text: &str) -> Outgoing {
        let raw: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                return vec![(
                    conn,
                    json!({"type": "error", "message": format!("invalid JSON: {e}")}).to_string(),
                )];
            }
        };
        let id = raw.get("id").cloned().unwrap_or(Value::Null);
        let parsed = self
            .sim
            .defs
            .resolving("", || serde_json::from_value::<Request>(raw));
        let mut out = Vec::new();
        let reply = match parsed {
            Err(e) => Err(format!("invalid request: {e}")),
            Ok(req) => self.handle(conn, req, &mut out),
        };
        let mut msg = match reply {
            Ok(v) => v,
            Err(message) => json!({"type": "error", "message": message}),
        };
        if !id.is_null() {
            msg["id"] = id;
        }
        // Pushes first, so that by the time a client reads the reply it has seen what led to it.
        out.push((conn, msg.to_string()));
        out
    }

    fn session(&mut self, conn: ConnId) -> &mut Session {
        self.sessions.entry(conn).or_default()
    }

    fn controlled(&mut self, conn: ConnId) -> Result<Ent, String> {
        self.session(conn)
            .controls
            .ok_or_else(|| "this connection controls no agent; send `control` first".to_string())
    }

    fn handle(&mut self, conn: ConnId, req: Request, out: &mut Outgoing) -> Result<Value, String> {
        match req {
            Request::Hello { protocol } => {
                if let Some(p) = protocol
                    && p != PROTOCOL_VERSION
                {
                    return Err(format!(
                        "server speaks protocol {PROTOCOL_VERSION}, client asked for {p}"
                    ));
                }
                let names: Vec<Value> = self
                    .sim
                    .names
                    .iter()
                    .map(|i| json!({"name": i.name, "kind": i.kind}))
                    .collect();
                let actions: Vec<Value> = self
                    .sim
                    .res::<agency::Actions>()
                    .defs()
                    .map(|d| json!({"id": d.id, "sexual": d.sexual, "wakeable": d.wakeable, "form": d.form}))
                    .collect();
                let mods: Vec<Value> = self
                    .mods
                    .iter()
                    .map(|m| json!({"id": m.id, "version": m.version}))
                    .collect();
                Ok(json!({
                    "type": "welcome",
                    "protocol": PROTOCOL_VERSION,
                    "time": time_json(self.sim.now()),
                    "mods": mods,
                    "names": names,
                    "actions": actions,
                    "kinds": self.sim.res::<form::Kinds>().0,
                }))
            }
            Request::Time => Ok(json!({"type": "time", "time": time_json(self.sim.now())})),
            Request::Get { entities } => {
                let mut list = Vec::new();
                for a in &entities {
                    list.push(self.sim.entity_json(self.ent(a)?));
                }
                Ok(json!({"type": "entities", "entities": list}))
            }
            Request::Query { with, within } => {
                let mut ids = Vec::new();
                for name in &with {
                    ids.push(
                        self.sim
                            .names
                            .id(name)
                            .ok_or_else(|| format!("unknown name {name:?}"))?,
                    );
                }
                let within = within.map(|a| self.ent(&a)).transpose()?;
                if ids.is_empty() && within.is_none() {
                    return Err("query needs `with` or `in`".into());
                }
                let in_rel = self.sim.id("base:In");
                let mut q = self.sim.world.query::<()>();
                for id in &ids {
                    q.with(*id);
                }
                if let Some(c) = within {
                    q.with((in_rel, c.0));
                }
                let mut found = Vec::new();
                q.build().each_entity(|e, _| found.push(*e.id()));
                Ok(json!({"type": "matches", "entities": found}))
            }
            Request::Control { entity } => {
                let e = self.ent(&entity)?;
                if !e.view(&self.sim.world).has(self.sim.id("base:Agent")) {
                    return Err("not an agent".into());
                }
                if self
                    .sessions
                    .iter()
                    .any(|(c, s)| *c != conn && s.controls == Some(e))
                {
                    return Err("another connection controls that agent".into());
                }
                if let Some(prev) = self.session(conn).controls.replace(e)
                    && prev != e
                {
                    self.release(prev);
                }
                decide::set_external(&mut self.sim, e, true);
                population::update_resolution(&mut self.sim);
                self.session(conn).watching.insert(e);
                self.flush(out);
                Ok(json!({"type": "controlling", "entity": e.0}))
            }
            Request::Release => {
                if let Some(e) = self.session(conn).controls.take() {
                    self.release(e);
                }
                self.flush(out);
                Ok(json!({"type": "released"}))
            }
            Request::Options => {
                let e = self.controlled(conn)?;
                Ok(
                    json!({"type": "options", "actor": e.0, "options": decide::options(&self.sim, e)}),
                )
            }
            Request::Referents => {
                let e = self.controlled(conn)?;
                let list: Vec<Value> = refer::labelled_referents(&self.sim, e)
                    .into_iter()
                    .map(|(r, labels)| json!({"source": labels[0], "labels": labels, "entity": self.sim.entity_json(r)}))
                    .collect();
                Ok(json!({"type": "referents", "actor": e.0, "referents": list}))
            }
            Request::Perceive { entities } => {
                let e = self.controlled(conn)?;
                let mut list = Vec::new();
                for a in &entities {
                    let seen = self.ent(a)?;
                    list.push(
                        json!({"id": seen.0, "facts": perceive::perceive(&self.sim, e, seen)}),
                    );
                }
                Ok(json!({"type": "perceived", "actor": e.0, "entities": list}))
            }
            Request::Choices { source } => {
                let e = self.controlled(conn)?;
                let list = form::choices(&self.sim, &source, e)
                    .ok_or_else(|| format!("unknown choices source {source:?}"))?;
                Ok(json!({"type": "choices", "source": source, "choices": list}))
            }
            Request::Check { request } => {
                let e = self.controlled(conn)?;
                Ok(match agency::check(&self.sim, e, &request) {
                    Ok(_) => json!({"type": "checked", "ok": true}),
                    Err(r) => {
                        json!({"type": "checked", "ok": false, "code": r.code, "detail": r.detail})
                    }
                })
            }
            Request::Act { request, interrupt } => {
                let e = self.controlled(conn)?;
                if let Err(r) = agency::check(&self.sim, e, &request) {
                    return Ok(json!({"type": "refused", "code": r.code, "detail": r.detail}));
                }
                if interrupt {
                    agency::interrupt(&mut self.sim, e);
                }
                let result = agency::act(&mut self.sim, e, request);
                self.flush(out);
                Ok(match result {
                    Ok(()) => json!({"type": "accepted"}),
                    Err(r) => json!({"type": "refused", "code": r.code, "detail": r.detail}),
                })
            }
            Request::Advance { until, ms } => {
                let span = Duration(ms.unwrap_or(match until {
                    AdvanceUntil::Input => MAX_ADVANCE.0,
                    AdvanceUntil::Time => 0,
                }));
                if span > MAX_ADVANCE {
                    return Err(format!("advance at most {} ms at a time", MAX_ADVANCE.0));
                }
                let waiting = decide::awaiting(&self.sim);
                let result = if until == AdvanceUntil::Input && !waiting.is_empty() {
                    worldsim_engine::Advanced {
                        now: self.sim.now(),
                        ..Default::default()
                    }
                } else {
                    let limit = self.sim.now() + span;
                    self.sim.advance(match until {
                        AdvanceUntil::Input => Until::Halt { limit },
                        AdvanceUntil::Time => Until::Time(limit),
                    })
                };
                self.flush(out);
                let awaiting: Vec<u64> = decide::awaiting(&self.sim)
                    .into_iter()
                    .map(|e| e.0)
                    .collect();
                Ok(json!({
                    "type": "advanced",
                    "time": time_json(result.now),
                    "events": result.events,
                    "halts": result.halts,
                    "awaiting": awaiting,
                }))
            }
            Request::Watch { entities } => {
                let mut list = Vec::new();
                for a in &entities {
                    list.push(self.ent(a)?);
                }
                let s = self.session(conn);
                s.watching.extend(list);
                self.flush(out);
                Ok(
                    json!({"type": "watching", "entities": self.session(conn).watching.iter().map(|e| e.0).collect::<Vec<_>>()}),
                )
            }
            Request::Unwatch { entities } => {
                // Not `self.ent`: an entity that no longer exists can still be unwatched.
                let ids: Vec<Ent> = entities
                    .iter()
                    .filter_map(|a| match a {
                        EntArg::Id(id) => Some(Ent(*id)),
                        EntArg::Def(name) => self.sim.def(name),
                    })
                    .collect();
                let s = self.sessions.entry(conn).or_default();
                for e in ids {
                    s.watching.remove(&e);
                    s.last_sent.remove(&e);
                }
                Ok(
                    json!({"type": "watching", "entities": s.watching.iter().map(|e| e.0).collect::<Vec<_>>()}),
                )
            }
        }
    }

    /// Pushes recorded signals to every connection, and changed watched entities to their watchers.
    pub fn flush(&mut self, out: &mut Outgoing) {
        let signals = self.sim.drain_outbox();
        let now = time_json(self.sim.now());
        if !signals.is_empty() {
            let items: Vec<Value> = signals
                .into_iter()
                .map(|(name, data)| json!({"signal": name, "data": data}))
                .collect();
            let msg = json!({"type": "signals", "time": now, "signals": items}).to_string();
            for &c in self.sessions.keys() {
                out.push((c, msg.clone()));
            }
        }
        for (&c, s) in self.sessions.iter_mut() {
            let mut changed = Vec::new();
            let mut gone = Vec::new();
            for &e in &s.watching {
                if !self.sim.is_alive(e) {
                    gone.push(e);
                    continue;
                }
                let v = self.sim.entity_json(e);
                if s.last_sent.get(&e) != Some(&v) {
                    s.last_sent.insert(e, v.clone());
                    changed.push(v);
                }
            }
            for e in &gone {
                s.watching.remove(e);
                s.last_sent.remove(e);
            }
            if !changed.is_empty() || !gone.is_empty() {
                let gone: Vec<u64> = gone.iter().map(|e| e.0).collect();
                out.push((
                    c,
                    json!({"type": "changes", "time": now, "entities": changed, "gone": gone})
                        .to_string(),
                ));
            }
        }
    }
}
