//! Sex: drive and arousal, consent, sexual acts and their consequences.
//!
//! **Consent is participation.** A partner consents by doing `body:engage` towards the initiator, an
//! action of their own, naming the acts they agree to; stopping it (being interrupted, choosing to) is
//! withdrawing consent. `body:sex` checks at every step that each partner is still engaged with the actor
//! for that act, so it ends the moment consent does. Nobody's body can be acted on sexually by another
//! action.
//!
//! **Adults only, by construction.** Every action here is sexual, so the base registry checks the actor
//! and everyone involved against the minor/adult invariant at every step; sexual state (drive, arousal,
//! invitations, sessions, sperm) is created only at the 18th birthday or for people who are adults, and is
//! registered with the invariant's guard. In addition, a sexual action is refused while anyone in the
//! place fails the invariant check.
//!
//! **Acts are data** ([`SexAct`] on defs `body:sex/...`): how stimulating they are, what anatomy they need
//! for which role, how much they transmit each way, whether they can inseminate. Each step raises arousal,
//! exposes each partner to the other's sexually transmitted infections (less with an intact condom), adds
//! sweat; orgasm resets drive, and an ejaculation inside a uterine partner without an intact condom
//! deposits sperm ([`crate::repro::inseminate`]).

use crate::{Reproductive, getter, items_near, people_in, reachable, role};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{
    self, ActionCompleted, ActionDef, ActionFailed, ActionInterrupted, ActionRequest, Step,
};
use worldsim_base::builtin::Uttered;
use worldsim_base::form::{Form, ParamKind};
use worldsim_base::quantity::Level;
use worldsim_base::{Refusal, calendar, decide, invariant, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// A sexual act. On defs; setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SexAct {
    /// Arousal per minute at ordinary responsiveness, for the receptive and the insertive (or giving) role.
    pub receptive_arousal: f32,
    pub insertive_arousal: f32,
    /// Anatomy required of each role, if any.
    #[serde(default)]
    pub insertive: Option<Reproductive>,
    #[serde(default)]
    pub receptive: Option<Reproductive>,
    /// Transmission factor to the receptive and to the insertive partner, relative to receptive vaginal
    /// intercourse (1).
    pub to_receptive: f64,
    pub to_insertive: f64,
    #[serde(default)]
    pub insemination: bool,
    #[serde(default)]
    pub kissing: bool,
    #[serde(default)]
    pub skin: bool,
    /// Done alone.
    #[serde(default)]
    pub solo: bool,
}

/// A condom, on item kinds.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Condom;

/// Sexual disposition. Sexual state.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sexuality {
    /// 0 (none) to 1 (urgent), rising since the last orgasm.
    pub drive: Level,
    pub arousal: Level,
    /// How quickly arousal builds: around 1.
    pub responsiveness: f32,
    /// How inclined to use a condom when one is at hand: 0 to 1.
    pub condom_use: f32,
    #[serde(with = "calendar::serde_time")]
    pub last_orgasm: Time,
    /// When they last propositioned anyone.
    #[serde(default, with = "calendar::serde_time")]
    pub asked: Time,
    /// When they were last turned down.
    #[serde(default, with = "calendar::serde_time")]
    pub rebuffed: Time,
}

/// Someone proposed sex. Sexual state.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Invitation {
    pub from: Ent,
    pub acts: Vec<String>,
    #[serde(with = "calendar::serde_time")]
    pub until: Time,
}

/// A sex act under way, on its initiator. Sexual state.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Session {
    pub act: String,
    pub partners: Vec<Ent>,
    #[serde(default)]
    pub condom: Option<Ent>,
    pub condom_broke: bool,
    pub came: Vec<Ent>,
    #[serde(with = "calendar::serde_time")]
    pub started: Time,
}

/// A partner engaged with an initiator. Sexual state.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Engaged {
    pub with: Ent,
    /// The initiator's act has included them.
    pub joined: bool,
}

getter!(pub fn sexuality -> Sexuality);
getter!(pub fn invitation -> Invitation);
getter!(pub fn session -> Session);
getter!(pub fn engaged -> Engaged);

#[derive(Serialize, Clone, Debug)]
pub struct Orgasm {
    pub who: Ent,
    pub with: Vec<Ent>,
}

/// A sexual act ended.
#[derive(Serialize, Clone, Debug)]
pub struct Had {
    pub actor: Ent,
    pub partners: Vec<Ent>,
    pub act: String,
    pub condom: bool,
    pub condom_broke: bool,
    pub minutes: f32,
}

/// Every defined act, by def id.
struct Acts(Vec<(String, SexAct)>);

type InterestFn = std::rc::Rc<dyn Fn(&Sim, Ent, Ent) -> f64>;

/// How drawn one person is to another sexually: terms other areas add (attraction, relationship, mood).
#[derive(Default)]
struct Interests(Vec<InterestFn>);

/// Adds a term to how drawn `who` is to `other` (roughly −1 to 1 each). Proposing sex is considered only
/// towards people with total interest above 0.3, and interest raises the appeal of proposing and of
/// accepting. Called only for adults.
pub fn add_interest(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> f64 + 'static) {
    sim.res_mut::<Interests>().0.push(std::rc::Rc::new(f));
}

pub fn interest(sim: &Sim, who: Ent, other: Ent) -> f64 {
    sim.try_res::<Interests>()
        .map(|i| i.0.iter().map(|f| f(sim, who, other)).sum())
        .unwrap_or(0.0)
}

const STEP: Duration = Duration::mins(2);
const MAX_STEPS: u32 = 40;
const DRIVE_PER_HOUR: f64 = 0.3 / 24.0;
const AROUSAL_DECAY_PER_HOUR: f64 = -0.6;

fn act_def(sim: &Sim, id: &str) -> Option<SexAct> {
    sim.def(id)?.view(&sim.world).try_cloned::<&SexAct>()
}

fn param_str<'a>(req: &'a ActionRequest, key: &str) -> Option<&'a str> {
    req.params.get(key).and_then(|v| v.as_str())
}

/// The people in a request's targets (partners) and any condom.
fn split(sim: &Sim, req: &ActionRequest) -> (Vec<Ent>, Option<Ent>) {
    let mut partners = Vec::new();
    let mut condom = None;
    for &t in &req.targets {
        if life::is_person(sim, t) {
            partners.push(t);
        } else if t.view(&sim.world).has(Condom::id()) {
            condom = Some(t);
        }
    }
    (partners, condom)
}

fn acts_param(req: &ActionRequest) -> Vec<String> {
    req.params
        .get("acts")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["any".into()])
}

/// Whether `partner` is engaged with `actor` for `act`.
fn consents(sim: &Sim, partner: Ent, actor: Ent, act: &str) -> bool {
    agency::doing(sim, partner).is_some_and(|d| {
        d.request.action == "body:engage"
            && d.request.targets.first() == Some(&actor)
            && acts_param(&d.request)
                .iter()
                .any(|a| a == "any" || a == act)
    })
}

/// Roles: (insertive, receptive) for a two-person act where the actor takes `actor_role`.
fn roles(actor: Ent, partner: Ent, actor_role: &str) -> (Ent, Ent) {
    if actor_role == "receptive" {
        (partner, actor)
    } else {
        (actor, partner)
    }
}

fn validate_sex(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let act_id =
        param_str(req, "act").ok_or_else(|| Refusal::new("base:bad_request", "params.act"))?;
    let act =
        act_def(sim, act_id).ok_or_else(|| Refusal::new("body:unknown_act", act_id.to_string()))?;
    let (partners, condom) = split(sim, req);
    if act.solo != partners.is_empty() {
        return Err(Refusal::new("body:wrong_partners", act_id.to_string()));
    }
    if sexuality(sim, actor).is_none() {
        return Err(Refusal::new(
            "body:no_sexuality",
            life::display_name(sim, actor),
        ));
    }
    let here = space::place_of(sim, actor);
    let actor_role = param_str(req, "role").unwrap_or("insertive");
    for &p in &partners {
        if p == actor || space::place_of(sim, p) != here {
            return Err(Refusal::new("base:not_present", life::display_name(sim, p)));
        }
        if !consents(sim, p, actor, act_id) {
            return Err(Refusal::new("body:no_consent", life::display_name(sim, p)));
        }
        let (ins, rec) = roles(actor, p, actor_role);
        if act.insertive.is_some_and(|r| role(sim, ins) != Some(r))
            || act.receptive.is_some_and(|r| role(sim, rec) != Some(r))
        {
            return Err(Refusal::new("body:anatomy", act_id.to_string()));
        }
    }
    if let Some(c) = condom
        && !reachable(sim, actor, c)
    {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, c),
        ));
    }
    Ok(())
}

fn add_arousal(sim: &mut Sim, who: Ent, per_min: f32, minutes: f64) {
    let Some(mut s) = sexuality(sim, who) else {
        return;
    };
    let c = crate::condition(sim, who).unwrap_or_default();
    let now = sim.now();
    let damp = (1.0 - c.pain) * (1.0 - 0.5 * c.malaise) * if c.conscious { 1.0 } else { 0.0 };
    let gain = per_min as f64
        * minutes
        * s.responsiveness as f64
        * damp as f64
        * (0.6 + 0.6 * s.drive.at(now));
    s.arousal.add(now, gain);
    s.arousal.set_rate(now, AROUSAL_DECAY_PER_HOUR);
    who.view(&sim.world).set(s);
}

fn orgasm(sim: &mut Sim, who: Ent, with: Vec<Ent>) {
    let Some(mut s) = sexuality(sim, who) else {
        return;
    };
    let now = sim.now();
    s.arousal.add(now, -0.7);
    let d = s.drive.at(now);
    s.drive.add(now, -(d - 0.05).max(0.0));
    s.last_orgasm = now;
    who.view(&sim.world).set(s);
    sim.emit(Orgasm { who, with });
}

fn sex_step(sim: &mut Sim, actor: Ent, req: &ActionRequest, step: u32) -> Step {
    let act_id = param_str(req, "act").unwrap_or("").to_string();
    let Some(act) = act_def(sim, &act_id) else {
        return Step::Done;
    };
    let Some(mut sess) = session(sim, actor) else {
        return Step::Done;
    };
    let (partners, _) = split(sim, req);
    let actor_role = param_str(req, "role").unwrap_or("insertive").to_string();
    let minutes = STEP.as_secs_f64() / 60.0;
    let condom_intact = sess.condom.is_some() && !sess.condom_broke;
    for &p in &partners {
        if let Some(mut e) = engaged(sim, p)
            && !e.joined
        {
            e.joined = true;
            p.view(&sim.world).set(e);
        }
        let (ins, rec) = roles(actor, p, &actor_role);
        add_arousal(sim, rec, act.receptive_arousal, minutes);
        add_arousal(sim, ins, act.insertive_arousal, minutes);
        // A typical act is about ten minutes; each step is a share of its transmission.
        let share = minutes / 10.0;
        if act.to_receptive > 0.0 {
            crate::disease::sexual_exposure(sim, ins, rec, act.to_receptive, share, condom_intact);
        }
        if act.to_insertive > 0.0 {
            crate::disease::sexual_exposure(sim, rec, ins, act.to_insertive, share, condom_intact);
        }
        if act.kissing {
            crate::disease::contact(sim, actor, p, crate::disease::ContactKind::Kiss, minutes);
        }
        if act.skin {
            crate::disease::contact(sim, actor, p, crate::disease::ContactKind::Skin, minutes);
        }
        crate::basics::soil(sim, p, 0.01, 0.08);
    }
    if act.solo {
        add_arousal(
            sim,
            actor,
            act.insertive_arousal.max(act.receptive_arousal),
            minutes,
        );
    }
    crate::basics::soil(sim, actor, 0.01, 0.08);
    let mut everyone = vec![actor];
    everyone.extend(partners.iter().copied());
    for &who in &everyone {
        if sess.came.contains(&who) {
            continue;
        }
        let ready = sexuality(sim, who).is_some_and(|s| s.arousal.at(sim.now()) >= 1.0);
        if !ready {
            continue;
        }
        sess.came.push(who);
        let others: Vec<Ent> = everyone.iter().copied().filter(|x| *x != who).collect();
        orgasm(sim, who, others.clone());
        if role(sim, who) == Some(Reproductive::Seminal) {
            let inside = if act.insemination {
                partners
                    .iter()
                    .chain(std::iter::once(&actor))
                    .copied()
                    .find(|&o| {
                        o != who && {
                            let (ins, rec) = if who == actor {
                                roles(actor, o, &actor_role)
                            } else {
                                roles(actor, who, &actor_role)
                            };
                            ins == who && rec == o && role(sim, o) == Some(Reproductive::Uterine)
                        }
                    })
            } else {
                None
            };
            match inside {
                Some(o) if !condom_intact => crate::repro::inseminate(sim, o, who),
                _ => {
                    crate::repro::ejaculate(sim, who);
                    if sess.condom.is_none() {
                        sim.emit(crate::Soiled {
                            who,
                            what: "semen".into(),
                            amount_ml: 3.0,
                            part: Some("genitals".into()),
                        });
                    }
                }
            }
        }
    }
    actor.view(&sim.world).set(sess.clone());
    let actor_done = sess.came.contains(&actor);
    let all_done = everyone.iter().all(|w| sess.came.contains(w));
    if all_done || (actor_done && step >= 2) || step + 1 >= MAX_STEPS {
        Step::Done
    } else {
        Step::Continue
    }
}

fn end_session(sim: &mut Sim, actor: Ent, minutes: f32) {
    let Some(sess) = session(sim, actor) else {
        return;
    };
    actor.view(&sim.world).remove(Session::id());
    if let Some(c) = sess.condom
        && sim.is_alive(c)
    {
        crate::injury::use_up(sim, c);
    }
    for &p in &sess.partners {
        crate::basics::mark_hands(sim, p);
        agency::wake(sim, p);
    }
    crate::basics::mark_hands(sim, actor);
    sim.emit(Had {
        actor,
        partners: sess.partners.clone(),
        act: sess.act.clone(),
        condom: sess.condom.is_some(),
        condom_broke: sess.condom_broke,
        minutes,
    });
}

fn engage_step(sim: &mut Sim, who: Ent, req: &ActionRequest, step: u32) -> Step {
    let with = req.targets[0];
    let Some(e) = engaged(sim, who) else {
        return Step::Done;
    };
    let included = session(sim, with).is_some_and(|s| s.partners.contains(&who));
    if included {
        return Step::Continue;
    }
    // Waiting for the initiator to begin, for a while; once the act has ended, so does this.
    if !e.joined && step < 10 {
        Step::Continue
    } else {
        Step::Done
    }
}

pub(crate) fn setup(sim: &mut Sim, who: Ent) {
    if !life::is_adult(sim, who) || sexuality(sim, who).is_some() || crate::is_dead(sim, who) {
        return;
    }
    let now = sim.now();
    let mut keyed = crate::person_rng(sim, who, 5);
    let rng = &mut keyed;
    // Desire builds more slowly with age past the mid-thirties.
    let age = crate::age(sim, who).unwrap_or(30.0);
    let aging = (1.0 - 0.018 * (age - 35.0).max(0.0)).clamp(0.25, 1.0);
    let rate = DRIVE_PER_HOUR * (0.4 + 1.2 * rng.unit()) * aging;
    let drive = rng.unit() * 0.6;
    let responsiveness = (1.0 + 0.25 * rng.normal()).clamp(0.4, 1.8) as f32;
    let condom_use = rng.unit() as f32;
    who.view(&sim.world).set(Sexuality {
        drive: Level::new(drive, rate, now, 0.0, 1.0),
        arousal: Level::new(0.0, AROUSAL_DECAY_PER_HOUR, now, 0.0, 1.2),
        responsiveness,
        condom_use,
        last_orgasm: crate::before(now, crate::from_days(drive / rate.max(1e-9) / 24.0)),
        asked: Time::default(),
        rebuffed: Time::default(),
    });
}

pub(crate) fn stop(sim: &mut Sim, who: Ent) {
    if session(sim, who).is_some() {
        who.view(&sim.world).remove(Session::id());
    }
}


/// Hours after propositioning anyone before asking again, if nothing came of it.
const ASK_AGAIN_H: f64 = 4.0;
/// Hours after being turned down before asking anyone again.
const REBUFFED_H: f64 = 36.0;

/// Whether someone is in a state to be asked at all: awake, not unwell or in pain, not in the middle of
/// something (anything but waiting or idling).
fn open_to_asking(sim: &Sim, who: Ent) -> bool {
    let c = crate::condition(sim, who).unwrap_or_default();
    if !c.conscious || c.malaise > 0.35 || c.pain > 0.35 || c.nausea > 0.3 {
        return false;
    }
    agency::doing(sim, who).is_none_or(|d| d.request.action == "base:wait")
}

/// How likely `other` seems to welcome `asker`'s proposition, as the asker reads them: their own desire
/// and their interest in the asker, from about −0.6 to 0.6.
fn receptive(sim: &Sim, other: Ent, asker: Ent) -> f64 {
    0.8 * (drive(sim, other) - 0.5) + 0.3 * interest(sim, other, asker).clamp(-1.0, 1.0)
}
/// Drive now, with the cycle's mid-cycle rise.
pub fn drive(sim: &Sim, who: Ent) -> f64 {
    let Some(s) = sexuality(sim, who) else {
        return 0.0;
    };
    let now = sim.now();
    let mid = crate::repro::cycle(sim, who)
        .filter(|c| c.ovulated || now < c.ovulation)
        .map(|c| {
            let days = crate::days(if now > c.ovulation {
                now - c.ovulation
            } else {
                c.ovulation - now
            });
            0.15 * (-(days / 2.0).powi(2)).exp()
        })
        .unwrap_or(0.0);
    (s.drive.at(now) + mid).min(1.0)
}

fn arousal(sim: &Sim, who: Ent) -> f64 {
    sexuality(sim, who)
        .map(|s| s.arousal.at(sim.now()))
        .unwrap_or(0.0)
}

/// Sexual acts are refused while anyone present fails the invariant check: no minor is ever present.
fn nobody_underage_present(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    if !agency::is_sexual(sim, actor, req) {
        return Ok(());
    }
    let Some(here) = space::place_of(sim, actor) else {
        return Ok(());
    };
    invariant::check(sim, people_in(sim, here))
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<SexAct>("body:SexAct")?;
    sim.tag::<Condom>("body:Condom")?;
    sim.world
        .component::<Condom>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    for id in [
        sim.component::<Sexuality>("body:Sexuality")?,
        sim.component::<Invitation>("body:Invitation")?,
        sim.component::<Session>("body:Session")?,
        sim.component::<Engaged>("body:Engaged")?,
    ] {
        invariant::guard_component(sim, id);
    }
    sim.observable::<Orgasm>("body:Orgasm")?;
    sim.observable::<Had>("body:Had")?;
    sim.insert_res(Acts(Vec::new()));
    sim.insert_res(Interests::default());
    sim.on_ready(|sim| {
        let mut acts: Vec<(String, SexAct)> = sim
            .defs
            .iter()
            .filter_map(|(n, _)| act_def(sim, n).map(|a| (n.to_string(), a)))
            .collect();
        acts.sort_by(|a, b| a.0.cmp(&b.0));
        sim.insert_res(Acts(acts));
        Ok(())
    });
    agency::add_constraint(sim, nobody_underage_present);

    agency::define(
        sim,
        ActionDef::new("body:engage")
            .form(Form::new().target("with", &["base:Person"]))
            .sexual()
            .validate(|sim, actor, req| {
                let [with] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [partner]"));
                };
                if *with == actor || !life::is_person(sim, *with) {
                    return Err(Refusal::new("base:bad_request", "engage with someone else"));
                }
                if space::place_of(sim, *with) != space::place_of(sim, actor) {
                    return Err(Refusal::new(
                        "base:not_present",
                        life::display_name(sim, *with),
                    ));
                }
                if sexuality(sim, actor).is_none() {
                    return Err(Refusal::new(
                        "body:no_sexuality",
                        life::display_name(sim, actor),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(1))
            .on_start(|sim, actor, req| {
                let with = req.targets[0];
                actor.view(&sim.world).set(Engaged {
                    with,
                    joined: false,
                });
                if invitation(sim, actor).is_some_and(|i| i.from == with) {
                    actor.view(&sim.world).remove(Invitation::id());
                }
                agency::wake(sim, with);
            })
            .effect(engage_step),
    )?;
    agency::define(
        sim,
        ActionDef::new("body:sex")
            .form(
                Form::new()
                    .target("with", &["base:Person"])
                    .param(
                        "act",
                        ParamKind::Def {
                            with_any: vec!["body:SexAct".into()],
                        },
                        false,
                    )
                    .param(
                        "role",
                        ParamKind::Choice {
                            options: vec!["insertive".into(), "receptive".into()],
                        },
                        true,
                    ),
            )
            .sexual()
            .validate(validate_sex)
            .duration(|_, _, _, _| STEP)
            .on_start(|sim, actor, req| {
                let (partners, condom) = split(sim, req);
                let broke = condom.is_some() && crate::rng(sim).unit() < 0.015;
                let now = sim.now();
                actor.view(&sim.world).set(Session {
                    act: param_str(req, "act").unwrap_or("").to_string(),
                    partners,
                    condom,
                    condom_broke: broke,
                    came: Vec::new(),
                    started: now,
                });
            })
            .effect(sex_step),
    )?;
    let finish = |sim: &mut Sim, actor: Ent, action: &str| {
        let now = sim.now();
        match action {
            "body:sex" => {
                let minutes = session(sim, actor)
                    .map(|s| crate::hours(now - s.started) as f32 * 60.0)
                    .unwrap_or(0.0);
                end_session(sim, actor, minutes);
            }
            "body:engage" if engaged(sim, actor).is_some() => {
                actor.view(&sim.world).remove(Engaged::id());
            }
            _ => {}
        }
    };
    sim.subscribe::<ActionCompleted>(move |sim, s| finish(sim, s.actor, &s.request.action));
    sim.subscribe::<ActionInterrupted>(move |sim, s| finish(sim, s.actor, &s.request.action));
    sim.subscribe::<ActionFailed>(move |sim, s| finish(sim, s.actor, &s.request.action));

    sim.subscribe::<Uttered>(|sim, u| {
        let now = sim.now();
        // Turned down by someone they asked.
        if u.act == "base:act/refuse"
            && invitation(sim, u.speaker).is_some_and(|i| u.to.contains(&i.from))
        {
            for &to in &u.to {
                if let Some(mut s) = sexuality(sim, to) {
                    s.rebuffed = now;
                    to.view(&sim.world).set(s);
                }
            }
            u.speaker.view(&sim.world).remove(Invitation::id());
            return;
        }
        let flirt = u.act == "base:act/flirt";
        if u.act != "base:act/proposition" && !flirt {
            return;
        }
        if !flirt
            && let Some(mut s) = sexuality(sim, u.speaker)
        {
            s.asked = now;
            u.speaker.view(&sim.world).set(s);
        }
        let acts: Vec<String> = u
            .params
            .get("acts")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_else(|| vec!["any".into()]);
        for &to in &u.to {
            // Speaking a sexual act passed the invariant for everyone addressed, so they are adults.
            if sexuality(sim, to).is_none() {
                continue;
            }
            add_arousal(sim, to, if flirt { 0.05 } else { 0.1 }, 1.0);
            if !flirt {
                to.view(&sim.world).set(Invitation {
                    from: u.speaker,
                    acts: acts.clone(),
                    until: now + Duration::mins(15),
                });
            }
        }
    });

    decide::add_proposer(sim, |sim, who, out| {
        if sexuality(sim, who).is_none() || session(sim, who).is_some() {
            return;
        }
        let Some(here) = space::place_of(sim, who) else {
            return;
        };
        let now = sim.now();
        let present: Vec<Ent> = people_in(sim, here)
            .into_iter()
            .filter(|p| *p != who)
            .collect();
        if let Some(inv) = invitation(sim, who)
            && inv.until > now
            && present.contains(&inv.from)
        {
            out.push(
                ActionRequest::new("body:engage")
                    .target(inv.from)
                    .param("acts", serde_json::json!(inv.acts)),
            );
            out.push(
                ActionRequest::new("base:speak")
                    .target(inv.from)
                    .param("act", "base:act/refuse")
                    .param("purpose", "body:decline"),
            );
        }
        // Partners engaged with me: the acts we could do.
        let partners: Vec<Ent> = present
            .iter()
            .copied()
            .filter(|p| engaged(sim, *p).is_some_and(|e| e.with == who))
            .collect();
        let condoms = if partners.is_empty() {
            Vec::new()
        } else {
            items_near(sim, who, |e| e.view(&sim.world).has(Condom::id()))
        };
        let acts = &sim.res::<Acts>().0;
        for &p in &partners {
            for (id, a) in acts.iter().filter(|(_, a)| !a.solo) {
                for r in ["insertive", "receptive"] {
                    let base = ActionRequest::new("body:sex")
                        .target(p)
                        .param("act", id.as_str())
                        .param("role", r);
                    if validate_sex(sim, who, &base).is_err() {
                        continue;
                    }
                    if (a.insemination || a.to_receptive >= 0.5)
                        && let Some(c) = condoms.first()
                    {
                        out.push(base.clone().target(*c));
                    }
                    out.push(base);
                }
            }
        }
        let d = drive(sim, who);
        let s = sexuality(sim, who).unwrap_or_default();
        // Having asked lately, or been turned down, people wait before asking again.
        let waited = crate::hours(now - s.asked) >= ASK_AGAIN_H && crate::hours(now - s.rebuffed) >= REBUFFED_H;
        // Nobody asks with a child in the room.
        let child_here = present.iter().any(|p| !life::is_adult(sim, *p));
        if d >= 0.6 && waited && !child_here {
            // Only towards people this person is drawn to; without anyone registering interest, nobody.
            let mut drawn: Vec<(f64, Ent)> = present
                .iter()
                .filter(|p| sexuality(sim, **p).is_some() && open_to_asking(sim, **p))
                .map(|p| (interest(sim, who, *p), *p))
                .filter(|(i, _)| *i > 0.3)
                .collect();
            drawn.sort_by(|a, b| b.0.total_cmp(&a.0));
            for &(_, p) in drawn.iter().take(2) {
                {
                    out.push(
                        ActionRequest::new("base:speak")
                            .target(p)
                            .param("act", "base:act/proposition")
                            .param("purpose", "body:proposition"),
                    );
                }
            }
            if present.is_empty() {
                for (id, _) in acts.iter().filter(|(_, a)| a.solo) {
                    out.push(ActionRequest::new("body:sex").param("act", id.as_str()));
                }
            }
        }
    });
    decide::add_appraiser(sim, |sim, who, req| {
        let base = || {
            let c = crate::condition(sim, who).unwrap_or_default();
            drive(sim, who) * 0.6 + arousal(sim, who) * 0.5
                - c.malaise as f64
                - c.pain as f64
                - c.odor as f64 * 0.2
        };
        match req.action.as_str() {
            "base:speak" => match req.params.get("purpose").and_then(|p| p.as_str()) {
                Some("body:proposition") => {
                    base() - 1.1
                        + req
                            .targets
                            .first()
                            .map(|p| interest(sim, who, *p))
                            .unwrap_or(0.0)
                        + req.targets.first().map(|p| receptive(sim, *p, who)).unwrap_or(0.0)
                }
                Some("body:decline") => 0.15,
                _ => 0.0,
            },
            "body:engage" => {
                base() - 0.55
                    + req
                        .targets
                        .first()
                        .map(|p| interest(sim, who, *p))
                        .unwrap_or(0.0)
            }
            "body:sex" => {
                let (partners, condom) = split(sim, req);
                if partners.is_empty() {
                    return base() * 1.2 - 0.75;
                }
                let s = sexuality(sim, who).unwrap_or_default();
                let act = param_str(req, "act")
                    .and_then(|a| act_def(sim, a))
                    .unwrap_or_default();
                let pleasure = (act.receptive_arousal.max(act.insertive_arousal) as f64) * 2.0;
                let protect = if condom.is_some() {
                    s.condom_use as f64 * 0.8 - 0.1
                } else {
                    0.0
                };
                0.9 + base() + pleasure + protect
            }
            _ => 0.0,
        }
    });
    Ok(())
}
