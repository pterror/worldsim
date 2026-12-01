//! Deciding what to do next: the hooks NPC decision-making uses.
//!
//! When an agent becomes idle it gets a decision event. An [`External`] agent then waits for input and the
//! simulation halts with reason [`AWAITING_INPUT`]. Any other agent chooses for itself:
//!
//! 1. every **proposer** adds candidate requests (a needs mod proposes eating when hungry, a social mod
//!    proposes greeting someone present);
//! 2. candidates the action registry would refuse are dropped;
//! 3. every **appraiser** scores every candidate, and the scores add up (hunger makes eating attractive,
//!    a dislike of the food makes it less so, a bad mood makes everything social less attractive);
//! 4. the best candidate is started, with a little noise so that equal options don't always go the same
//!    way.
//!
//! The same proposals are offered to external agents as suggestions ([`options`]), but an external agent
//! may request anything; nothing is limited to the proposals.

use crate::agency::{self, ActionRequest, AwaitingInput, External};
use crate::{WorldRng, space};
use flecs_ecs::prelude::*;
use std::rc::Rc;
use worldsim_engine::{Ent, EventKind, Sim};

pub const AWAITING_INPUT: &str = "base:awaiting_input";

pub type Proposer = Rc<dyn Fn(&Sim, Ent, &mut Vec<ActionRequest>)>;
pub type Appraiser = Rc<dyn Fn(&Sim, Ent, &ActionRequest) -> f64>;

#[derive(Default)]
pub struct Decision {
    /// Each hook with its profiling label: the registering mod and the hook's place among that mod's.
    proposers: Vec<(Rc<str>, Proposer)>,
    appraisers: Vec<(Rc<str>, Appraiser)>,
    remedies: Vec<Remedy>,
    kind: Option<EventKind>,
}

fn hook_label<T>(sim: &Sim, kind: &str, hooks: &[(Rc<str>, T)]) -> Rc<str> {
    let ns = sim.namespace();
    let prefix = format!("{kind} {ns}#");
    let n = hooks.iter().filter(|(l, _)| l.starts_with(&prefix)).count();
    format!("{prefix}{n}").into()
}

pub fn add_proposer(sim: &mut Sim, f: impl Fn(&Sim, Ent, &mut Vec<ActionRequest>) + 'static) {
    let label = hook_label(sim, "propose", &sim.res::<Decision>().proposers);
    sim.res_mut::<Decision>()
        .proposers
        .push((label, Rc::new(f)));
}

/// What would let `actor` do `blocked`, refused for `why`: a request that removes the obstacle (putting
/// down what fills one's hands), or `None`.
pub type Remedy = Rc<dyn Fn(&Sim, Ent, &ActionRequest, &crate::Refusal) -> Option<ActionRequest>>;

/// The param a remedy carries: the request it clears the way for. A remedy is worth what that request is,
/// less the bother.
pub const REMEDY_OF: &str = "remedy_of";

/// The bother of clearing the way, against what it clears the way for: a small want is not worth it.
const REMEDY_COST: f64 = 0.25;

/// Adds a way of clearing what stands in the way of a proposal: proposals refused for a reason a remedy
/// knows become the remedy, scored as what they clear the way for.
pub fn add_remedy(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest, &crate::Refusal) -> Option<ActionRequest> + 'static,
) {
    sim.res_mut::<Decision>().remedies.push(Rc::new(f));
}

/// Adds a term to every candidate's score. Return 0 for requests the appraiser has no view on.
pub fn add_appraiser(sim: &mut Sim, f: impl Fn(&Sim, Ent, &ActionRequest) -> f64 + 'static) {
    let label = hook_label(sim, "appraise", &sim.res::<Decision>().appraisers);
    sim.res_mut::<Decision>()
        .appraisers
        .push((label, Rc::new(f)));
}

/// Proposed requests for `actor` that the registry would accept now.
pub fn options(sim: &Sim, actor: Ent) -> Vec<ActionRequest> {
    let mut out = Vec::new();
    let profiling = sim.profiling();
    for (label, p) in sim.res::<Decision>().proposers.clone() {
        if profiling {
            let t = std::time::Instant::now();
            p(sim, actor, &mut out);
            sim.record_span(&label, t.elapsed());
        } else {
            p(sim, actor, &mut out);
        }
    }
    let t = profiling.then(std::time::Instant::now);
    let mut seen = Vec::with_capacity(out.len());
    let mut remedies = Vec::new();
    let fixes = sim.res::<Decision>().remedies.clone();
    out.retain(|r| {
        if seen.contains(r) {
            return false;
        }
        seen.push(r.clone());
        match agency::check(sim, actor, r) {
            Ok(_) => true,
            Err(refusal) => {
                for f in &fixes {
                    if let Some(fix) = f(sim, actor, r, &refusal) {
                        remedies.push(
                            fix.param(REMEDY_OF, serde_json::to_value(r).unwrap_or_default()),
                        );
                    }
                }
                false
            }
        }
    });
    for fix in remedies {
        if !out.contains(&fix) && agency::check(sim, actor, &fix).is_ok() {
            out.push(fix);
        }
    }
    if let Some(t) = t {
        sim.record_span("decide check", t.elapsed());
    }
    out
}

pub fn appraise(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    if let Some(blocked) = req
        .params
        .get(REMEDY_OF)
        .and_then(|v| serde_json::from_value::<ActionRequest>(v.clone()).ok())
    {
        return appraise(sim, actor, &blocked) - REMEDY_COST;
    }
    let d = sim.res::<Decision>();
    if !sim.profiling() {
        return d.appraisers.iter().map(|(_, a)| a(sim, actor, req)).sum();
    }
    d.appraisers
        .iter()
        .map(|(label, a)| {
            let t = std::time::Instant::now();
            let v = a(sim, actor, req);
            sim.record_span(label, t.elapsed());
            v
        })
        .sum()
}

/// Schedules a decision for `actor` now.
pub fn idle(sim: &mut Sim, actor: Ent) {
    if !sim.world.is_alive(Entity::new(actor.0)) {
        return;
    }
    let kind = sim.res::<Decision>().kind.expect("base registered");
    sim.schedule(sim.now(), kind, actor.0, 0);
}

/// External agents the simulation is waiting on.
pub fn awaiting(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(AwaitingInput::id())
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

/// Hands an agent to an outside controller, or back to the simulation.
pub fn set_external(sim: &mut Sim, actor: Ent, external: bool) {
    let v = actor.view(&sim.world);
    if external {
        // An agent someone is playing is an individual for good: it leaves any population, so coarsening
        // never folds it away.
        v.remove(crate::population::Member::id());
        v.add(External::id());
    } else {
        v.remove(External::id());
        v.remove(AwaitingInput::id());
    }
    if !agency::is_busy(sim, actor) {
        idle(sim, actor);
    }
}

fn on_decide(sim: &mut Sim, actor: Ent) {
    if !sim.world.is_alive(Entity::new(actor.0)) || agency::is_busy(sim, actor) {
        return;
    }
    let v = actor.view(&sim.world);
    if v.has(External::id()) {
        v.add(AwaitingInput::id());
        sim.halt(AWAITING_INPUT, actor.0);
        return;
    }
    let chosen = best(sim, actor)
        .map(|(_, r)| r)
        .unwrap_or_else(|| ActionRequest::new("base:wait").param("minutes", 30));
    if agency::act(sim, actor, chosen).is_err() {
        // An idle NPC with nothing scheduled would never decide again.
        let _ = agency::act(
            sim,
            actor,
            ActionRequest::new("base:wait").param("minutes", 30),
        );
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.insert_res(Decision::default());
    let kind = sim.on_event("base:decide", |sim, ev| on_decide(sim, Ent(ev.subject)))?;
    sim.res_mut::<Decision>().kind = Some(kind);
    // Waiting and walking to a neighbouring place are always options.
    add_proposer(sim, |_, _, out| {
        out.push(ActionRequest::new("base:wait").param("minutes", 30))
    });
    add_proposer(sim, |sim, actor, out| {
        if let Some(here) = space::place_of(sim, actor) {
            for ex in space::exits(sim, here) {
                out.push(ActionRequest::new("base:go").target(ex.to));
            }
        }
    });
    // Walking costs effort, so nobody walks without a reason that outweighs it.
    add_appraiser(sim, |sim, actor, req| {
        if req.action != "base:go" {
            return 0.0;
        }
        let metres: f32 = space::place_of(sim, actor)
            .zip(req.targets.first())
            .and_then(|(here, to)| space::route(sim, here, *to))
            .map(|legs| legs.iter().map(|(_, d)| d).sum())
            .unwrap_or(0.0);
        -0.1 - metres as f64 / 2000.0
    });
    Ok(())
}

/// The best-scoring proposal for `actor` now, with a little noise so that equal options don't always go the
/// same way.
fn best(sim: &mut Sim, actor: Ent) -> Option<(f64, ActionRequest)> {
    let mut best: Option<(f64, ActionRequest)> = None;
    for req in options(sim, actor) {
        let noise = sim.res_mut::<WorldRng>().0.unit() * 0.05;
        let score = appraise(sim, actor, &req) + noise;
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, req));
        }
    }
    best
}
/// Whether someone doing `current` would rather carry on than take up anything proposed now. A player is
/// judged the same way, so they are interrupted when an NPC in their place would stop (being spoken to), not
/// for every small change.
pub(crate) fn would_carry_on(sim: &mut Sim, actor: Ent, current: &ActionRequest) -> bool {
    match best(sim, actor) {
        None => true,
        Some((score, req)) => req == *current || appraise(sim, actor, current) >= score,
    }
}
