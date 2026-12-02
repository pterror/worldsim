//! The general operations every agent has from the base mod: waiting, walking, taking and putting things
//! somewhere, using and consuming things (in the ways the things afford, [`USE`] and [`CONSUME`]), and
//! speaking.

use crate::agency::{ActionDef, ActionRequest, Step, define, rouse};
use crate::carry;
use crate::form::{Form, ParamKind, Slot};
use crate::matter::{CARRY_LIMIT_MG, is_item};
use crate::space::{self, Place, place_of, put_in, route};
use crate::{Refusal, life};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// Walking speed in metres per second.
pub const WALK_SPEED_M_S: f64 = 1.4;

/// Using something the way it affords: a sink to wash, a bed to sleep in, a television to watch something.
/// Its ways are affordances other mods define ([`crate::agency::ActionDef::of`]).
pub const USE: &str = "base:use";
/// Taking something into the body the way it affords: eating food, taking a pill, drinking.
pub const CONSUME: &str = "base:consume";

fn one_target(req: &ActionRequest) -> Result<Ent, Refusal> {
    match req.targets.as_slice() {
        [t] => Ok(*t),
        _ => Err(Refusal::new(
            "base:bad_request",
            "expects exactly one target",
        )),
    }
}

/// Moved from one place to another.
#[derive(Serialize, Clone, Debug)]
pub struct Moved {
    pub who: Ent,
    pub from: Option<Ent>,
    pub to: Ent,
    pub at: Time,
}

/// Something said. The act is what is real; wording is generated from it by whoever presents it.
#[derive(Serialize, Clone, Debug)]
pub struct Uttered {
    pub speaker: Ent,
    /// Def id of the speech act.
    pub act: String,
    /// Who it is addressed to.
    pub to: Vec<Ent>,
    /// What it is about.
    pub about: Vec<Ent>,
    /// The act's content beyond who and what it is about.
    pub params: serde_json::Value,
    pub place: Option<Ent>,
    pub at: Time,
}

/// On a speech act def. Base is only the carrier of utterances and defines no acts; the mod that reads
/// speech defines them as data.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SpeechAct {
    /// Sexual in itself (flirting, propositioning). Content can also make an act sexual through a
    /// classifier.
    #[serde(default)]
    pub sexual: bool,
    /// Typical time taken, in seconds.
    pub seconds: f32,
}

fn speech_act(sim: &Sim, req: &ActionRequest) -> Result<(String, SpeechAct), Refusal> {
    let id = req
        .params
        .get("act")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Refusal::new("base:bad_request", "speak needs params.act"))?;
    let e = sim
        .def(id)
        .ok_or_else(|| Refusal::new("base:unknown_speech_act", id))?;
    let act = e
        .view(&sim.world)
        .try_cloned::<&SpeechAct>()
        .ok_or_else(|| Refusal::new("base:unknown_speech_act", id))?;
    Ok((id.to_string(), act))
}

/// Checks that mods giving speech acts structured content add to `base:speak`'s validation: a request
/// whose content one of them cannot read is refused.
#[derive(Default)]
pub struct SpeechValidators(pub Vec<crate::agency::Validate>);

/// Adds a check on every `base:speak` request.
pub fn add_speech_validator(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest) -> Result<(), Refusal> + 'static,
) {
    sim.res_mut::<SpeechValidators>()
        .0
        .push(std::rc::Rc::new(f));
}

/// What a wait for someone (or, with nobody named, for anyone) waits for them to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitEvent {
    /// Come to where the waiter is.
    Arrive,
    /// Leave where the waiter is.
    Leave,
    /// Stop what they are doing, however it ends.
    Done,
}

impl WaitEvent {
    pub const ALL: [WaitEvent; 3] = [WaitEvent::Arrive, WaitEvent::Leave, WaitEvent::Done];

    /// The word the wait's `until_they` param takes, as it reads after "until they".
    pub fn word(self) -> &'static str {
        match self {
            WaitEvent::Arrive => "arrive",
            WaitEvent::Leave => "leave",
            WaitEvent::Done => "are done",
        }
    }

    fn of(req: &ActionRequest) -> Option<WaitEvent> {
        let w = req.params.get("until_they")?.as_str()?;
        Self::ALL.into_iter().find(|e| e.word() == w)
    }
}

/// The longest a wait for something to happen lasts when no time is given.
pub const WAIT_FOR_EVENT_MAX: Duration = Duration::hours(12);

fn with_param(params: &serde_json::Value, key: &str, v: serde_json::Value) -> serde_json::Value {
    let mut p = match params {
        serde_json::Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    p.insert(key.into(), v);
    serde_json::Value::Object(p)
}

fn wait_until(req: &ActionRequest) -> Option<Time> {
    req.params.get("until")?.as_i64().map(Time)
}

fn validate_wait(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    if let Some(m) = req.params.get("minutes")
        && !m.as_f64().is_some_and(|m| m > 0.0)
    {
        return Err(Refusal::new("base:bad_request", "minutes must be positive"));
    }
    if req.params.get("until").is_some() {
        match wait_until(req) {
            Some(t) if t > sim.now() => {}
            Some(_) => {
                return Err(Refusal::new(
                    "base:time_passed",
                    "until is not later than now",
                ));
            }
            None => {
                return Err(Refusal::new(
                    "base:bad_request",
                    "until must be a time in ms",
                ));
            }
        }
    }
    if req.params.get("until_they").is_some() && WaitEvent::of(req).is_none() {
        return Err(Refusal::new(
            "base:bad_request",
            "until_they is not a wait event",
        ));
    }
    let who = match req.targets.as_slice() {
        [] => None,
        [w] if life::is_person(sim, *w) && *w != actor => Some(*w),
        _ => {
            return Err(Refusal::new(
                "base:bad_request",
                "waits for one other person",
            ));
        }
    };
    let here = place_of(sim, actor);
    let is_here = |w: Ent| here.is_some() && place_of(sim, w) == here;
    match (WaitEvent::of(req), who) {
        (Some(WaitEvent::Arrive), Some(w)) if is_here(w) => Err(Refusal::new(
            "base:already_here",
            life::display_name(sim, w),
        )),
        (Some(WaitEvent::Leave), Some(w)) if !is_here(w) => {
            Err(Refusal::new("base:not_present", life::display_name(sim, w)))
        }
        (Some(WaitEvent::Done), None) => Err(Refusal::new(
            "base:bad_request",
            "waiting for someone to be done names them",
        )),
        (Some(WaitEvent::Done), Some(w)) if !crate::agency::is_busy(sim, w) => {
            Err(Refusal::new("base:not_busy", life::display_name(sim, w)))
        }
        _ => Ok(()),
    }
}

/// How long a wait lasts at most: the time given (as minutes, or until a moment; the sooner if both), else
/// [`WAIT_FOR_EVENT_MAX`] for a wait for something to happen, else half an hour.
fn wait_span(sim: &Sim, req: &ActionRequest) -> Duration {
    let minutes = req
        .params
        .get("minutes")
        .and_then(|m| m.as_f64())
        .map(|m| Duration::from_secs_f64(m * 60.0));
    let until = wait_until(req).map(|t| t.since(sim.now()));
    match (minutes, until) {
        (Some(a), Some(b)) => a.min(b),
        (Some(d), None) | (None, Some(d)) => d,
        (None, None) if WaitEvent::of(req).is_some() => WAIT_FOR_EVENT_MAX,
        (None, None) => Duration::mins(30),
    }
}

/// Ends the waits for something to happen whose event `happened` says has happened, as waits that ran their
/// course. `happened` gets the waiter, whom they wait for (if anyone) and what for.
fn end_waits(sim: &mut Sim, happened: impl Fn(&Sim, Ent, Option<Ent>, WaitEvent) -> bool) {
    let mut done = Vec::new();
    sim.world.each_entity::<&crate::agency::Doing>(|e, d| {
        if d.request.action == "base:wait"
            && let Some(event) = WaitEvent::of(&d.request)
        {
            done.push((Ent::from(e), d.request.targets.first().copied(), event));
        }
    });
    for (actor, wanted, event) in done {
        if happened(sim, actor, wanted, event) {
            crate::agency::finish_step(sim, actor);
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<SpeechAct>("base:SpeechAct")?;
    sim.insert_res(SpeechValidators::default());
    sim.observable::<Moved>("base:Moved")?;
    sim.observable::<Uttered>("base:Uttered")?;

    define(
        sim,
        ActionDef::new("base:wait")
            .form(
                Form::new()
                    .slot(Slot::new("for", &["base:Person"]).optional())
                    .param(
                        "minutes",
                        ParamKind::Number {
                            unit: "min".into(),
                            min: Some(0.0),
                            max: None,
                            default: Some(30.0),
                        },
                        true,
                    )
                    .param("until", ParamKind::Time, true)
                    .param(
                        "until_they",
                        ParamKind::Choice {
                            options: WaitEvent::ALL.iter().map(|e| e.word().into()).collect(),
                        },
                        true,
                    ),
            )
            .wakeable()
            .clock_bound()
            .infer(|sim, actor, req| {
                if req.params.get("until_they").is_none()
                    && let Some(&who) = req.targets.first()
                {
                    let here = place_of(sim, actor).is_some_and(|p| place_of(sim, who) == Some(p));
                    let e = if here {
                        WaitEvent::Done
                    } else {
                        WaitEvent::Arrive
                    };
                    req.params = with_param(&req.params, "until_they", e.word().into());
                }
            })
            .validate(validate_wait)
            .duration(|sim, _, req, _| wait_span(sim, req)),
    )?;
    sim.subscribe::<Moved>(|sim, m| {
        let (who, from, to) = (m.who, m.from, m.to);
        end_waits(sim, |sim, actor, wanted, event| {
            if who == actor || wanted.is_some_and(|w| w != who) {
                return false;
            }
            let Some(here) = place_of(sim, actor) else {
                return false;
            };
            match event {
                WaitEvent::Arrive => to == here && from != Some(here),
                WaitEvent::Leave => from == Some(here) && to != here,
                WaitEvent::Done => false,
            }
        });
    });
    fn ended(sim: &mut Sim, who: Ent) {
        end_waits(sim, |_, _, wanted, event| {
            event == WaitEvent::Done && wanted == Some(who)
        });
    }
    sim.subscribe::<crate::agency::ActionCompleted>(|sim, s| ended(sim, s.actor));
    sim.subscribe::<crate::agency::ActionInterrupted>(|sim, s| ended(sim, s.actor));
    sim.subscribe::<crate::agency::ActionFailed>(|sim, s| ended(sim, s.actor));

    // Walking goes place by place along the shortest route, so the walker is somewhere real at every
    // moment and can meet people on the way. The route is recomputed at every leg.
    define(
        sim,
        ActionDef::new("base:go")
            .form(Form::new().target("to", &["base:Place"]))
            .validate(|sim, actor, req| {
                let to = one_target(req)?;
                if !to.view(&sim.world).has(Place::id()) {
                    return Err(Refusal::new(
                        "base:not_a_place",
                        life::display_name(sim, to),
                    ));
                }
                let here = place_of(sim, actor)
                    .ok_or_else(|| Refusal::new("base:nowhere", "actor is not in a place"))?;
                if space::arrives(sim, here, to) {
                    return Err(Refusal::new(
                        "base:already_there",
                        life::display_name(sim, to),
                    ));
                }
                route(sim, here, to)
                    .map(|_| ())
                    .ok_or_else(|| Refusal::new("base:no_route", life::display_name(sim, to)))
            })
            .duration(|sim, actor, req, _| {
                let leg = place_of(sim, actor)
                    .zip(req.targets.first())
                    .and_then(|(here, to)| route(sim, here, *to));
                let metres = leg.and_then(|l| l.first().map(|(_, d)| *d)).unwrap_or(0.0);
                Duration::from_secs_f64(metres as f64 / WALK_SPEED_M_S)
            })
            .effect(|sim, actor, req, _| {
                let to = req.targets[0];
                let Some(here) = place_of(sim, actor) else {
                    return Step::Done;
                };
                let Some((next, _)) = route(sim, here, to).and_then(|r| r.first().copied()) else {
                    return Step::Done;
                };
                put_in(sim, actor, next);
                let at = sim.now();
                sim.emit(Moved {
                    who: actor,
                    from: Some(here),
                    to: next,
                    at,
                });
                if space::arrives(sim, next, to) {
                    Step::Done
                } else {
                    Step::Continue
                }
            }),
    )?;

    define(
        sim,
        ActionDef::new("base:take")
            .form(Form::new().object("item", &["base:Item"]))
            .validate(|sim, actor, req| {
                let item = one_target(req)?;
                if !is_item(sim, item) {
                    return Err(Refusal::new(
                        "base:not_an_item",
                        life::display_name(sim, item),
                    ));
                }
                let own = space::is_within(sim, item, actor);
                // Out of one's own bag, pocket or body is fine; what one already holds, or wears, is not.
                let loose_inside =
                    carry::carried(sim, item).is_some_and(|c| c.how == carry::How::Inside);
                if own
                    && (carry::claimed(sim, item)
                        || (space::container(sim, item) == Some(actor) && !loose_inside))
                {
                    return Err(Refusal::new(
                        "base:already_held",
                        life::display_name(sim, item),
                    ));
                }
                if !own {
                    if place_of(sim, item) != place_of(sim, actor) {
                        return Err(Refusal::new(
                            "base:out_of_reach",
                            life::display_name(sim, item),
                        ));
                    }
                    // Taking from someone is a social act between people, not this one.
                    if let Some(holder) = carry::carrier(sim, item) {
                        return Err(Refusal::new(
                            "base:held_by_someone",
                            life::display_name(sim, holder),
                        ));
                    }
                    if carry::load_mg(sim, actor) + carry::total_mass_mg(sim, item) > CARRY_LIMIT_MG
                    {
                        return Err(Refusal::new(
                            "base:too_heavy",
                            life::display_name(sim, item),
                        ));
                    }
                }
                if carry::slot_for(sim, actor, item).is_none()
                    && carry::stow_for(sim, actor, item).is_none()
                {
                    return Err(Refusal::new(
                        "base:hands_full",
                        life::display_name(sim, item),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::secs(3))
            .effect(|sim, actor, req, _| {
                carry::receive(sim, actor, req.targets[0]);
                Step::Done
            }),
    )?;

    // Putting something somewhere: down where one is, or into a container or a body cavity. What one has
    // not got on them is picked up first, as part of putting it there.
    define(
        sim,
        ActionDef::new("base:put")
            .form(
                Form::new()
                    .object("item", &["base:Item"])
                    .slot(Slot::new("into", &["base:Container", "base:Cavity"]).optional()),
            )
            // Whose body a cavity is in is involved, so the minor/adult invariant reaches them.
            .infer(|sim, _, req| {
                if let Some((owner, _)) = req.targets.get(1).and_then(|e| carry::cavity_of(sim, *e))
                    && !req.refs.contains(&owner)
                {
                    req.refs.push(owner);
                }
            })
            .validate(|sim, actor, req| {
                let (item, into) = match req.targets.as_slice() {
                    [item] => (item, None),
                    [item, into] => (item, Some(*into)),
                    _ => {
                        return Err(Refusal::new(
                            "base:bad_request",
                            "expects [item] or [item, where]",
                        ));
                    }
                };
                if !carry::has_on_them(sim, actor, *item) {
                    return Err(Refusal::new(
                        "base:not_held",
                        life::display_name(sim, *item),
                    ));
                }
                let Some(into) = into else {
                    return place_of(sim, actor)
                        .map(|_| ())
                        .ok_or_else(|| Refusal::new("base:nowhere", "actor is not in a place"));
                };
                if into == *item || space::is_within(sim, into, *item) {
                    return Err(Refusal::new(
                        "base:bad_request",
                        "cannot put something into itself",
                    ));
                }
                let cavity = carry::cavity_of(sim, into);
                let at = cavity.as_ref().map_or(into, |(owner, _)| *owner);
                if place_of(sim, at) != place_of(sim, actor) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, at),
                    ));
                }
                // How much a body cavity takes is the body area's to judge.
                if cavity.is_some() {
                    return Ok(());
                }
                carry::fits_in(sim, *item, into)
            })
            .duration(|sim, actor, req, _| {
                let from_hand = req
                    .targets
                    .first()
                    .is_some_and(|i| space::container(sim, *i) == Some(actor));
                Duration::secs(match (req.targets.len(), from_hand) {
                    (1, _) => 2,
                    (_, true) => 3,
                    _ => 5,
                })
            })
            .effect(|sim, actor, req, _| {
                let item = req.targets[0];
                match req.targets.get(1) {
                    None => {
                        if let Some(here) = place_of(sim, actor) {
                            put_in(sim, item, here);
                        }
                    }
                    Some(&into) if carry::cavity_of(sim, into).is_some() => {
                        carry::put_inside(sim, item, into)
                    }
                    Some(&into) => put_in(sim, item, into),
                }
                Step::Done
            }),
    )?;
    // Something within reach that one has not got on them is picked up to be put somewhere, or to be used
    // in hand.
    crate::agency::add_preparation(sim, |sim, actor, req, why| {
        if why.code != "base:not_held" {
            return None;
        }
        let in_hand = || {
            sim.res::<crate::agency::Actions>()
                .for_request(req)
                .is_some_and(|d| d.afforded.as_ref().is_some_and(|a| a.in_hand))
        };
        if req.kind() != "base:put" && !in_hand() {
            return None;
        }
        let item = *req.targets.first()?;
        (space::container(sim, item) != Some(actor) && carry::within_reach(sim, actor, item))
            .then(|| ActionRequest::new("base:take").target(item))
    });
    // What is done with something one has on one, somewhere that does not suit it, is done in a room that
    // does.
    crate::agency::add_preparation(sim, |sim, actor, req, why| {
        if why.code != "base:not_suited" {
            return None;
        }
        crate::agency::place_to_do(sim, actor, req)
            .map(|to| ActionRequest::new("base:go").target(to))
    });

    // Using and consuming are done in the ways things afford; the affordances are defined by the mods that
    // know the things.
    define(
        sim,
        ActionDef::new(USE).form(Form::new().object("thing", &[])),
    )?;
    define(
        sim,
        ActionDef::new(CONSUME).form(Form::new().object("thing", &[])),
    )?;

    // Speaking: a structured speech act addressed to people present. Anyone addressed is woken, so they
    // can respond.
    define(
        sim,
        ActionDef::new("base:speak")
            .form(
                Form::new()
                    .slot(Slot::new("to", &["base:Person"]).optional().many())
                    .refs(Slot::new("about", &[]).optional().many())
                    .param(
                        "act",
                        ParamKind::Def {
                            with_any: vec!["base:SpeechAct".into()],
                        },
                        false,
                    ),
            )
            .wakeable()
            .validate(|sim, actor, req| {
                speech_act(sim, req)?;
                let here = place_of(sim, actor);
                for &to in &req.targets {
                    if to == actor || place_of(sim, to) != here {
                        return Err(Refusal::new(
                            "base:not_present",
                            life::display_name(sim, to),
                        ));
                    }
                }
                for check in sim.res::<SpeechValidators>().0.clone() {
                    check(sim, actor, req)?;
                }
                Ok(())
            })
            .duration(|sim, _, req, _| {
                speech_act(sim, req)
                    .map(|(_, a)| Duration::from_secs_f64(a.seconds as f64))
                    .unwrap_or(Duration::secs(2))
            })
            .effect(|sim, actor, req, _| {
                let Ok((act, _)) = speech_act(sim, req) else {
                    return Step::Done;
                };
                let place = place_of(sim, actor);
                let at = sim.now();
                let params = req.params.clone();
                sim.emit(Uttered {
                    speaker: actor,
                    act,
                    to: req.targets.clone(),
                    about: req.refs.clone(),
                    params,
                    place,
                    at,
                });
                for &to in &req.targets {
                    rouse(sim, to);
                }
                Step::Done
            }),
    )?;
    crate::agency::add_sexual_classifier(sim, |sim, _, req| {
        req.kind() == "base:speak" && speech_act(sim, req).is_ok_and(|(_, a)| a.sexual)
    });
    Ok(())
}
