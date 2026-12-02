//! What happens when someone says something: the utterance joins a conversation, is worded in the
//! speaker's voice, and every person who can hear it reads it in their own way. Readings change feelings,
//! beliefs and ties; owed replies are tracked so that silence is read too; words spread as people pick up
//! each other's ways of talking; and a moment a group laughs at together can become an in-joke.

use crate::act::{self, Act, Force, Key};
use crate::convo::{self, Expect, Turn};
use crate::culture::{InJoke, Medium, Work};
use crate::interpret::{self, HEARD_LEN, Heard, Reading};
use crate::mindlink::{self, Emotion};
use crate::ties::{self, Nudge, TieNamer};
use crate::word::{self, Expression, Reaction, Register, Voice};
use serde::{Deserialize, Serialize};
use worldsim_base::builtin::Uttered;
use worldsim_base::{Problem, WorldStart, agency, life, space};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, EventKind, Sim, Time};

/// Something said, as worded. Observable: this is what a client shows.
#[derive(Serialize, Clone, Debug)]
pub struct Said {
    pub id: u64,
    pub speaker: Ent,
    pub to: Vec<Ent>,
    pub text: String,
    pub act: String,
    pub force: Force,
    pub place: Option<Ent>,
    pub conversation: Ent,
    pub re: Option<u64>,
    pub at: Time,
}

/// A new in-joke was born.
#[derive(Serialize, Clone, Debug)]
pub struct Coined {
    pub item: Ent,
    pub form: String,
    pub group: Vec<Ent>,
}

pub struct Kinds {
    pub reply_due: EventKind,
    pub conv_idle: EventKind,
}

/// The id of the last utterance. A singleton.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
pub struct Seq(pub u64);

fn voice(sim: &Sim, who: Ent) -> Voice {
    if !sim.is_alive(who) {
        return Voice::default();
    }
    who.view(&sim.world)
        .try_cloned::<&Voice>()
        .unwrap_or_default()
}

fn seed(sim: &Sim) -> u64 {
    sim.world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0)
}

/// Wording of an act as `speaker` would put it, in a conversation (for pronouns).
pub fn wording(sim: &Sim, act: &Act, conv: Option<Ent>, id: u64) -> String {
    wording_naming(sim, act, conv, id).0
}

/// [`wording`], with the people it names by name.
fn wording_naming(sim: &Sim, act: &Act, conv: Option<Ent>, id: u64) -> (String, Vec<Ent>) {
    let recent = conv
        .and_then(|c| convo::conversation(sim, c))
        .map(|c| c.recent_mentions())
        .unwrap_or_default();
    let v = voice(sim, act.speaker);
    let s = worldsim_base::rng::Rng::keyed(seed(sim), &[0x7E47, id]).next_u64();
    word::word_naming(sim, act, &v, &recent, &TieNamer, s)
}

/// People who can hear something said in `place`, other than the speaker. Someone asleep hears it only
/// when it is said to them, which wakes them.
fn hearers(sim: &Sim, place: Ent, speaker: Ent, to: &[Ent]) -> Vec<Ent> {
    space::contents(sim, place)
        .into_iter()
        .filter(|e| *e != speaker && life::is_person(sim, *e))
        .filter(|e| to.contains(e) || !worldsim_body::sleep::asleep(sim, *e))
        .collect()
}

pub fn on_uttered(sim: &mut Sim, u: &Uttered) {
    let act = match act::from_uttered(sim, u) {
        Ok(a) => a,
        Err(r) => {
            sim.emit(Problem {
                what: format!("unreadable speech act {}: {r}", u.act),
            });
            return;
        }
    };
    let Some(place) = u.place else { return };
    let kinds = (sim.res::<Kinds>().reply_due, sim.res::<Kinds>().conv_idle);
    let c = convo::join_for(sim, act.speaker, &act.to, place);
    let since = convo::conversation(sim, c).and_then(|cv| cv.last_turn().map(|t| t.at));
    let id = {
        let s = sim.single_mut::<Seq>();
        s.0 += 1;
        s.0
    };
    let (text, named) = wording_naming(sim, &act, Some(c), id);
    let stakes = interpret::stakes(sim, &act);
    let mut listeners = hearers(sim, place, act.speaker, &act.to);
    // As with memory, nobody under 18 takes in anything sexual, even overheard.
    if act::is_sexual(sim, &act) {
        listeners.retain(|l| worldsim_base::invariant::check(sim, [*l]).is_ok());
    }
    let conv = convo::conversation(sim, c).expect("joined");
    let readings: Vec<Reading> = listeners
        .iter()
        .map(|l| interpret::read(sim, &act, id, Some(&conv), *l))
        .collect();
    answered(sim, c, &act);
    let turn = Turn {
        id,
        speaker: act.speaker,
        to: act.to.clone(),
        refs: act.refs.clone(),
        def: act.def.clone(),
        params: u.params.clone(),
        force: act.force,
        key: act.key,
        at: act.at,
        text: text.clone(),
        stakes,
        heard: readings
            .iter()
            .filter(|r| !r.missed)
            .map(|r| r.listener)
            .collect(),
        taken: readings
            .iter()
            .filter(|r| !r.missed)
            .map(|r| (r.listener, r.key, r.warmth))
            .collect(),
    };
    let topics = act.topics();
    convo::record(sim, c, turn, &topics, kinds.1);
    sim.emit(Said {
        id,
        speaker: act.speaker,
        to: act.to.clone(),
        text,
        act: act.def.clone(),
        force: act.force,
        place: Some(place),
        conversation: c,
        re: act.re,
        at: act.at,
    });
    for to in &act.to {
        ties::meet(sim, act.speaker, *to);
    }
    share_time(sim, &act, &readings, c, since);
    learn_names(sim, &act, &readings, &named, place);
    if act.deceive
        && let Some(p) = &act.prop
    {
        for to in &act.to {
            mindlink::remember_lie(sim, act.speaker, *to, p, &act);
        }
    }
    for r in &readings {
        interpret::apply(sim, &act, r);
        if let Some(m) = interpret::misread(&act, id, r) {
            sim.emit(m);
        }
        sim.emit(r.clone());
        if !r.missed {
            accommodate(sim, &act, r);
            hear_of(sim, &act, r);
            let mut h = r
                .listener
                .view(&sim.world)
                .try_cloned::<&Heard>()
                .unwrap_or_default();
            h.readings.push(r.clone());
            if h.readings.len() > HEARD_LEN {
                h.readings.remove(0);
            }
            r.listener.view(&sim.world).set(h);
        }
    }
    mindlink::remember_said(sim, &act, &readings);
    let answered_turn = act
        .re
        .and_then(|re| convo::conversation(sim, c).and_then(|cv| cv.turn(re).cloned()))
        .filter(|t| t.to.contains(&act.speaker));
    crate::effects::apply(sim, &act, &readings, answered_turn.as_ref());
    crate::intent::heard(sim, &act, &readings, answered_turn.as_ref());
    if act.force == Force::Accept
        && let Some(turn) = &answered_turn
    {
        crate::behave::on_accepted(sim, act.speaker, turn);
    }
    // Returning a greeting, an apology or a call answers it; it is not owed an answer in turn.
    let returned =
        act.re.is_some() && matches!(act.force, Force::Greet | Force::Apologize | Force::Call);
    if act.force.expects_reply() && !returned {
        expect_replies(sim, c, id, &act, kinds.0);
    }
    coin(sim, &act, &readings, place);
}

/// The speaker's act settles replies they owed.
fn answered(sim: &mut Sim, c: Ent, act: &Act) {
    let Some(mut conv) = convo::conversation(sim, c) else {
        return;
    };
    let mut cancel = Vec::new();
    conv.expects.retain(|x| {
        let settles =
            x.from == act.speaker && (act.re == Some(x.turn) || act.to.contains(&x.asker));
        if settles {
            cancel.push(x.event);
        }
        !settles
    });
    for e in cancel {
        sim.cancel(e);
    }
    c.view(&sim.world).set(conv);
}

fn expect_replies(sim: &mut Sim, c: Ent, id: u64, act: &Act, kind: EventKind) {
    let Some(mut conv) = convo::conversation(sim, c) else {
        return;
    };
    for to in &act.to {
        let at = sim.now() + convo::REPLY_WAIT;
        let event = sim.schedule(at, kind, c, id);
        conv.expects.push(Expect {
            turn: id,
            from: *to,
            asker: act.speaker,
            event,
        });
    }
    c.view(&sim.world).set(conv);
}

/// A reply did not come: the asker reads the silence.
pub fn on_reply_due(sim: &mut Sim, c: Ent, turn: u64, ev: worldsim_engine::EventId) {
    let Some(mut conv) = convo::conversation(sim, c) else {
        return;
    };
    let Some(pos) = conv
        .expects
        .iter()
        .position(|x| x.event == ev && x.turn == turn)
    else {
        return;
    };
    let x = conv.expects.remove(pos);
    c.view(&sim.world).set(conv.clone());
    if !sim.is_alive(x.asker) || !sim.is_alive(x.from) {
        return;
    }
    let present = space::place_of(sim, x.from) == space::place_of(sim, x.asker);
    // Someone busy with something they cannot put down is excused; someone idle or chatting is not.
    let excused = !present
        || worldsim_body::sleep::asleep(sim, x.from)
        || agency::doing(sim, x.from).is_some_and(|d| {
            let def = sim.res::<agency::Actions>().get(d.request.kind());
            def.is_some_and(|d| !d.wakeable) && d.request.kind() != "base:speak"
        });
    let stakes = conv
        .turn(turn)
        .map(|t| t.stakes_for(x.asker))
        .unwrap_or(0.0);
    let warmth = if excused { -0.05 } else { -0.3 - 0.4 * stakes };
    let r = Reading {
        utterance: turn,
        listener: x.asker,
        speaker: x.from,
        force: Force::Silence,
        key: if excused { Key::Sincere } else { Key::Mocking },
        target: Some(turn),
        target_speaker: Some(x.asker),
        warmth,
        amusement: 0.0,
        belief: None,
        confused: false,
        missed: false,
        addressed: true,
        at: sim.now(),
    };
    if !excused {
        mindlink::feel(sim, x.asker, Emotion::Sadness, -warmth * 0.5);
        ties::nudge(
            sim,
            x.asker,
            x.from,
            Nudge {
                affection: 0.1 * warmth,
                ..Default::default()
            },
        );
    }
    sim.emit(r.clone());
    let mut h = x
        .asker
        .view(&sim.world)
        .try_cloned::<&Heard>()
        .unwrap_or_default();
    h.readings.push(r);
    if h.readings.len() > HEARD_LEN {
        h.readings.remove(0);
    }
    x.asker.view(&sim.world).set(h);
    agency::wake(sim, x.asker);
}

/// Hearing an expression from someone one likes makes one more likely to use it; hearing one not known
/// teaches it, more readily when the context made its meaning clear.
fn accommodate(sim: &mut Sim, act: &Act, r: &Reading) {
    let Some(expr) = act.expr else { return };
    let listener = r.listener;
    let knew = mindlink::knows_item(sim, listener, expr);
    if !knew {
        let p = if r.confused { 0.35 } else { 0.8 };
        let u =
            worldsim_base::rng::Rng::keyed(seed(sim), &[0xACC0, r.utterance, listener.0]).unit();
        if u < p {
            mindlink::learn_item(sim, listener, expr, Some(act.speaker));
        } else {
            return;
        }
    }
    let t = ties::tie(sim, listener, act.speaker)
        .unwrap_or_else(|| ties::Tie::new(act.speaker, sim.now()));
    let pull = (0.04 + 0.1 * t.affection.max(0.0) + 0.06 * t.banter) * (0.5 + 0.5 * t.familiarity);
    if pull <= 0.0 || !sim.is_alive(listener) {
        return;
    }
    let Some(mut v) = listener.view(&sim.world).try_cloned::<&Voice>() else {
        return;
    };
    // Nobody adopts a register far from their own, and vulgar words only as far as they swear already.
    let x = word::expression(sim, expr).unwrap_or_default();
    let fit = match (x.register, v.register()) {
        (Register::Online, Register::Formal) | (Register::Formal, Register::Online) => 0.2,
        (a, b) if a == b => 1.0,
        _ => 0.6,
    };
    let vulgar = if x.vulgar {
        1.0 - 0.6 * (1.0 - v.profanity)
    } else {
        1.0
    };
    v.reinforce(expr, pull * fit * vulgar);
    listener.view(&sim.world).set(v);
}

/// A joke that lands with two or more people about something they were talking about can become an
/// in-joke: a phrase pointing at the moment, known to whoever was there and laughed.
fn coin(sim: &mut Sim, act: &Act, readings: &[Reading], place: Ent) {
    let funny: Vec<&Reading> = readings.iter().filter(|r| r.amusement > 0.55).collect();
    if funny.len() < 2 || !(matches!(act.force, Force::Joke) || act.key == Key::Playful) {
        return;
    }
    let Some(&focus) = act
        .topics()
        .iter()
        .find(|t| !life::is_person(sim, **t))
        .or(act.topics().first())
    else {
        return;
    };
    // Not every funny moment sticks.
    let u = worldsim_base::rng::Rng::keyed(seed(sim), &[0xC014, readings[0].utterance]).unit();
    let mean: f32 = funny.iter().map(|r| r.amusement).sum::<f32>() / funny.len() as f32;
    if u > (mean as f64 - 0.4) * 1.2 {
        return;
    }
    let form = {
        let v = voice(sim, act.speaker);
        let mut r = word::Realiser {
            sim,
            act,
            voice: &v,
            recent: &[],
            namer: &TieNamer,
            rng: worldsim_base::rng::Rng::new(0),
            named: Vec::new(),
        };
        let np = r.np(focus, word::Case::Obj);
        if np.starts_with("the ") || np.starts_with('"') {
            np
        } else {
            format!("the {np} thing")
        }
    };
    let mut group: Vec<Ent> = funny.iter().map(|r| r.listener).collect();
    group.push(act.speaker);
    let now = sim.now();
    let item = crate::culture::make_work(
        sim,
        Work {
            title: form.clone(),
            medium: Medium::InJoke,
            private: true,
            virality: 0.3,
            about: act.topics(),
            completed: true,
            ..Default::default()
        },
    );
    item.view(&sim.world)
        .set(Expression {
            form: form.clone(),
            reaction: Some(Reaction::Laugh),
            intensity: 0.6,
            register: Register::Casual,
            vulgar: false,
            cohort: None,
            common: false,
        })
        .set(InJoke {
            origin: convo::conversations_at(sim, place)
                .into_iter()
                .find_map(|c| {
                    convo::conversation(sim, c)
                        .and_then(|cv| cv.last_turn().map(|t| t.text.clone()))
                })
                .unwrap_or_default(),
            group: group.clone(),
            coined: now,
        });
    mindlink::coin(sim, item, &act.topics(), &group);
    for g in &group {
        if let Some(mut v) = g.view(&sim.world).try_cloned::<&Voice>() {
            v.reinforce(item, 0.3);
            g.view(&sim.world).set(v);
        }
        for h in &group {
            if g != h {
                ties::nudge(
                    sim,
                    *g,
                    *h,
                    Nudge {
                        affection: 0.05,
                        banter: 0.08,
                        ..Default::default()
                    },
                );
            }
        }
    }
    sim.emit(Coined { item, form, group });
}

/// The most time between two turns of a conversation that counts as time spent together, in minutes.
const TURN_GAP_MIN: f32 = 5.0;
/// What a remark made into silence counts for, in minutes.
const REMARK_MIN: f32 = 0.25;

/// A conversation is time spent together: the time since its last turn, up to a few minutes, between the
/// speaker and each member who heard; someone who only overheard it shares a quarter of it.
fn share_time(sim: &mut Sim, act: &Act, readings: &[Reading], c: Ent, since: Option<Time>) {
    let minutes = since
        .map(|t| ((act.at.0 - t.0) as f32 / 60_000.0).clamp(REMARK_MIN, TURN_GAP_MIN))
        .unwrap_or(REMARK_MIN);
    let members = convo::conversation(sim, c)
        .map(|cv| cv.members)
        .unwrap_or_default();
    for r in readings.iter().filter(|r| !r.missed) {
        let m = if members.contains(&r.listener) {
            minutes
        } else {
            minutes * 0.25
        };
        ties::shared_time(sim, r.listener, act.speaker, m);
        ties::shared_time(sim, act.speaker, r.listener, m);
    }
}

/// How sure one is of a name on hearing someone give it as their own.
const OWN_NAME: f32 = 0.8;
/// How sure one is of a name on hearing someone called by it once.
const CALLED: f32 = 0.35;

/// Everyone who heard a name said learns it, for whoever it names that they can see there.
fn learn_names(sim: &mut Sim, act: &Act, readings: &[Reading], named: &[Ent], place: Ent) {
    for r in readings.iter().filter(|r| !r.missed) {
        for &e in named {
            if e == r.listener
                || !life::is_person(sim, e)
                || space::place_of(sim, e) != Some(place)
            {
                continue;
            }
            let sure = if e == act.speaker { OWN_NAME } else { CALLED };
            ties::learn_name(sim, r.listener, e, sure);
        }
    }
}

/// Someone left a place: they leave its conversations.
pub fn on_moved(sim: &mut Sim, who: Ent, from: Option<Ent>) {
    let Some(from) = from else { return };
    for c in convo::conversations_at(sim, from) {
        convo::leave(sim, c, who);
    }
}

/// Someone stops existing as an individual. A population member being coarsened has had their ties
/// kept by the transition already; anything left points at someone gone for good, and is dropped (what
/// people remember of them is in their minds).
pub fn on_leaving(sim: &mut Sim, who: Ent) {
    if let Some(place) = space::place_of(sim, who) {
        for c in convo::conversations_at(sim, place) {
            convo::leave(sim, c, who);
        }
    }
    let mut holders = Vec::new();
    sim.world.each_entity::<&ties::Ties>(|e, ts| {
        if ts.get(who).is_some() {
            holders.push(Ent::from(e));
        }
    });
    for h in holders {
        if let Some(mut ts) = ties::ties(sim, h) {
            ts.remove(who);
            h.view(&sim.world).set(ts);
        }
        if h.view(&sim.world).has((ties::AttractedTo::id(), who.0)) {
            h.view(&sim.world).remove((ties::AttractedTo::id(), who.0));
        }
    }
}

/// Hearing a work recommended, quoted or talked about is how one comes to know of it. An in-joke quoted
/// to someone outside the group can leak this way: they keep the phrase, if not what it pointed at.
fn hear_of(sim: &mut Sim, act: &Act, r: &Reading) {
    let mut items: Vec<Ent> = act.item.into_iter().collect();
    items.extend(
        act.topics()
            .into_iter()
            .filter(|t| crate::culture::work(sim, *t).is_some()),
    );
    for item in items {
        if mindlink::knows_item(sim, r.listener, item) {
            continue;
        }
        let p = if r.confused { 0.3 } else { 0.9 };
        let u =
            worldsim_base::rng::Rng::keyed(seed(sim), &[0x4EA2, r.utterance, r.listener.0, item.0])
                .unit();
        if u < p {
            mindlink::learn_item(sim, r.listener, item, Some(act.speaker));
        }
    }
}
