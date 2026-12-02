//! What people choose to say and do socially: decision proposers and appraisers.
//!
//! Proposals are acts composed from the same act space the player has. Replies come from what the person
//! made of what they heard (their reading, not the speaker's intent), so a misunderstanding carries on
//! into the conversation. Initiatives come from relationships and from what is on the person's mind:
//! news worth telling, someone to tease or flirt with, an in-joke the moment calls for, a work they loved.

use crate::act::{Compose, Force, Key, Prop, Term, Wh};
use crate::convo;
use crate::culture::{self, CopyOf, Device, Media, Medium};
use crate::interpret::{Heard, Reading};
use crate::mindlink;
use crate::ties::{self, Bond};
use crate::word::{self, Domain, Quality, Reaction, Voice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, decide, life, space};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Duration, Ent, Sim, Time};

/// How long a reading stays worth replying to.
pub const REPLY_WINDOW: Duration = Duration::mins(2);
/// How long after the last word a conversation is still worth staying to listen to.
pub const LISTEN_WINDOW: Duration = Duration::mins(2);
/// Most people considered for an initiative at one decision.
const PARTNERS: usize = 4;

/// Something a person agreed to do for or with someone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Commitment {
    pub request: ActionRequest,
    pub to: Ent,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub until: Time,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Commitments {
    pub list: Vec<Commitment>,
}

/// Utterances a person has already answered, so they do not answer twice.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Replied {
    pub ids: Vec<u64>,
}

fn tagged(mut req: ActionRequest, purpose: &str, re: Option<u64>) -> ActionRequest {
    if !req.params.is_object() {
        req.params = json!({});
    }
    req.params["purpose"] = Value::String(purpose.into());
    if let Some(r) = re {
        req.params["reply_to"] = json!(r);
    }
    req
}

fn voice(sim: &Sim, who: Ent) -> Voice {
    who.view(&sim.world)
        .try_cloned::<&Voice>()
        .unwrap_or_default()
}

/// The expression `who` would use for a reaction of about this intensity, if they have one.
pub fn pick_expr(sim: &Sim, who: Ent, reaction: Reaction, intensity: f32) -> Option<Ent> {
    let v = voice(sim, who);
    let mut best: Option<(f32, Ent)> = None;
    for u in &v.uses {
        if let Some(x) = word::reaction_expression(sim, u.expr, reaction) {
            let s = u.w - (x.intensity - intensity).abs() * 0.8;
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, u.expr));
            }
        }
    }
    best.map(|b| b.1)
}

fn qualities(sim: &Sim) -> Vec<(String, Quality)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Quality>(|e, q| {
        if let Some(n) = sim.defs.name_of(Ent::from(e)) {
            out.push((n.to_string(), q.clone()));
        }
    });
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn pick_quality(sim: &Sim, rng: &mut Rng, want: impl Fn(&Quality) -> bool) -> Option<String> {
    let qs: Vec<(String, Quality)> = qualities(sim)
        .into_iter()
        .filter(|(_, q)| want(q))
        .collect();
    rng.pick(&qs).map(|(n, _)| n.clone())
}

fn reaction_to(c: Compose, r: &Reading) -> Compose {
    c.re(r.utterance, false)
}

/// Replies to one reading.
fn replies(sim: &Sim, me: Ent, r: &Reading, rng: &mut Rng) -> Vec<Compose> {
    let s = r.speaker;
    let p = mindlink::traits(sim, me);
    let tie = ties::tie(sim, me, s);
    let affection = tie.as_ref().map(|t| t.affection).unwrap_or(0.0);
    let banter = tie.as_ref().map(|t| t.banter).unwrap_or(0.0);
    let attraction = ties::attraction(sim, me, s);
    let mut out = Vec::new();
    if r.confused {
        out.push(reaction_to(Compose::new("social:act/ask").to(s), r).key(Key::Sincere));
        return out;
    }
    let laugh = |c: Compose, intensity: f32| match pick_expr(sim, me, Reaction::Laugh, intensity) {
        Some(x) => c.expr(x).intensity(intensity),
        None => c.intensity(intensity),
    };
    match r.force {
        // A greeting or farewell is returned once; one that is itself a return closes the exchange.
        Force::Greet | Force::Farewell => {
            let returned = turn_of(sim, me, r.utterance)
                .and_then(|t| t.act(sim))
                .is_some_and(|a| a.re.is_some());
            if !returned {
                let def = if r.force == Force::Greet {
                    "social:act/greet"
                } else {
                    "social:act/farewell"
                };
                out.push(reaction_to(Compose::new(def).to(s), r));
            }
        }
        Force::Ask => {
            if let Some(turn) = turn_of(sim, me, r.utterance)
                && let Some(act) = turn.act(sim)
                && let Some(prop) = act.prop.clone()
            {
                out.push(answer(sim, me, s, &act, prop, r, rng));
            } else {
                out.push(
                    reaction_to(Compose::new("social:act/backchannel").to(s), r).key(Key::Sincere),
                );
            }
        }
        Force::Request | Force::Propose | Force::Offer => {
            let deed = turn_of(sim, me, r.utterance)
                .and_then(|t| t.act(sim))
                .and_then(|a| {
                    a.deed.map(|d| ActionRequest {
                        action: d.action,
                        how: d.how,
                        targets: d
                            .targets
                            .iter()
                            .filter_map(|i| a.refs.get(*i as usize).copied())
                            .collect(),
                        refs: Vec::new(),
                        params: d.params,
                    })
                });
            let willing = match &deed {
                Some(d) => {
                    agency::check(sim, me, d).is_ok()
                        && decide::appraise(sim, me, d) as f32
                            + 0.6 * affection
                            + 0.2 * p.agreeableness
                            > -0.1
                }
                None => affection + 0.2 * p.agreeableness > -0.1,
            };
            let force = if willing {
                "social:act/accept"
            } else {
                "social:act/refuse"
            };
            out.push(reaction_to(Compose::new(force).to(s), r));
        }
        Force::Compliment | Force::Thank | Force::Comfort => {
            if r.key == Key::Sarcastic || r.warmth < -0.1 {
                out.push(reaction_to(Compose::new("social:act/complain").to(s), r).key(Key::Angry));
            } else if r.force == Force::Thank {
                out.push(reaction_to(Compose::new("social:act/backchannel").to(s), r));
            } else {
                let mut c = reaction_to(Compose::new("social:act/thank").to(s), r);
                if r.key == Key::Flirty && attraction > 0.25 {
                    c = c.key(Key::Flirty);
                }
                out.push(c);
            }
        }
        Force::Insult | Force::Threaten => match r.key {
            Key::Playful => {
                out.push(laugh(
                    reaction_to(Compose::new("social:act/react").to(s), r),
                    0.5,
                ));
                // A tease is returned once; a tease that was itself the return is laughed off.
                let returned = turn_of(sim, me, r.utterance)
                    .and_then(|t| t.act(sim))
                    .is_some_and(|a| a.re.is_some());
                if banter > 0.2
                    && !returned
                    && let Some(q) = pick_quality(sim, rng, teasing)
                {
                    out.push(
                        reaction_to(Compose::new("social:act/insult").to(s), r)
                            .quality(&q)
                            .key(Key::Playful),
                    );
                }
            }
            _ if p.agreeableness < -0.2 => {
                let mut c = reaction_to(Compose::new("social:act/insult").to(s), r).key(Key::Angry);
                if let Some(q) = pick_quality(sim, rng, |q| q.valence < -0.3 && !q.sexual) {
                    c = c.quality(&q);
                }
                out.push(c);
            }
            _ if p.neuroticism > 0.4 => {
                out.push(reaction_to(Compose::new("social:act/silence").to(s), r))
            }
            _ => out.push(reaction_to(Compose::new("social:act/disagree").to(s), r)),
        },
        Force::Joke | Force::Quote => {
            if r.amusement > 0.25 {
                out.push(laugh(
                    reaction_to(Compose::new("social:act/react").to(s), r),
                    r.amusement,
                ));
            } else {
                let c = reaction_to(Compose::new("social:act/react").to(s), r);
                out.push(match pick_expr(sim, me, Reaction::Groan, 0.3) {
                    Some(x) => c.expr(x),
                    None => c.intensity(0.2),
                });
            }
        }
        Force::React
            if r.target_speaker == Some(me)
                && !r
                    .target
                    .and_then(|t| turn_of(sim, me, t))
                    .is_some_and(|t| matches!(t.force, Force::React | Force::Backchannel)) =>
        {
            if r.warmth < -0.3 {
                let mut c = Compose::new("social:act/ask").to(s);
                let them = c.r(s);
                let prop = Prop::new("social:pred/laugh_at", them, Some(Term::Gap(Wh::What)));
                c = c.prop(prop).key(Key::Angry);
                out.push(reaction_to(c, r));
            } else if r.warmth > 0.1
                && !already_answered(sim, me, r.target)
                && turn_of(sim, me, r.utterance)
                    .and_then(|t| t.act(sim))
                    .and_then(|a| a.expr)
                    .and_then(|x| word::expression(sim, x))
                    .is_some_and(|x| x.reaction == Some(Reaction::Laugh))
            {
                // Laughing along is laughing at the same thing, once.
                let c = Compose::new("social:act/react")
                    .to(s)
                    .re(r.target.unwrap_or(r.utterance), false);
                out.push(laugh(c, 0.4));
            }
        }
        Force::Assert | Force::Exclaim | Force::Complain => {
            match r.belief {
                Some(b) if b < -0.2 => {
                    out.push(reaction_to(Compose::new("social:act/disagree").to(s), r))
                }
                _ => {}
            }
            if let Some(turn) = turn_of(sim, me, r.utterance) {
                if turn.stakes_for(s) > 0.3 && r.key.literal() {
                    out.push(
                        reaction_to(Compose::new("social:act/comfort").to(s), r).key(Key::Tender),
                    );
                } else if r.belief.is_some_and(|b| b > 0.3) {
                    let reaction = if turn.stakes.iter().any(|(_, x)| *x > 0.4) {
                        Reaction::Gasp
                    } else {
                        Reaction::Yes
                    };
                    let c = reaction_to(Compose::new("social:act/react").to(s), r);
                    out.push(match pick_expr(sim, me, reaction, 0.5) {
                        Some(x) => c.expr(x),
                        None => reaction_to(Compose::new("social:act/backchannel").to(s), r),
                    });
                }
            }
            if r.amusement > 0.3 {
                out.push(laugh(
                    reaction_to(Compose::new("social:act/react").to(s), r),
                    r.amusement,
                ));
            }
        }
        Force::Apologize => {
            let force = if affection > -0.3 {
                "social:act/accept"
            } else {
                "social:act/refuse"
            };
            out.push(reaction_to(Compose::new(force).to(s), r));
        }
        Force::Recommend => out.push(reaction_to(Compose::new("social:act/thank").to(s), r)),
        Force::Call => out.push(reaction_to(Compose::new("social:act/backchannel").to(s), r)),
        // Unanswered once, one calls for attention; a call that goes unanswered too is let go, and so is
        // a silence the asker excuses (the other was busy, asleep or gone).
        Force::Silence
            if r.listener == me
                && r.warmth < -0.1
                && !r
                    .target
                    .and_then(|t| turn_of(sim, me, t))
                    .is_some_and(|t| t.force == Force::Call) =>
        {
            let key = if r.warmth < -0.45 {
                Key::Angry
            } else {
                Key::Sincere
            };
            out.push(Compose::new("social:act/call").to(s).key(key));
        }
        // Yes when they want it and want them, as the body has it.
        Force::Proposition => {
            let yes = worldsim_body::sex::desire(sim, me) - 0.55
                + worldsim_body::sex::interest(sim, me, s)
                > 0.15;
            let force = if yes {
                "social:act/accept"
            } else {
                "social:act/refuse"
            };
            out.push(reaction_to(Compose::new(force).to(s), r));
        }
        _ => {}
    }
    if r.key == Key::Flirty
        && r.addressed
        && !matches!(r.force, Force::Compliment | Force::Proposition)
    {
        if attraction > 0.25 {
            let mut c =
                reaction_to(Compose::new("social:act/compliment").to(s), r).key(Key::Flirty);
            if let Some(q) =
                pick_quality(sim, rng, |q| q.valence > 0.3 && q.domain == Domain::Looks)
            {
                c = c.quality(&q);
            }
            out.push(c);
        } else {
            out.push(reaction_to(Compose::new("social:act/backchannel").to(s), r).cue(0.1));
        }
    }
    out
}

fn turn_of(sim: &Sim, me: Ent, id: u64) -> Option<convo::Turn> {
    let c = convo::conversation_of(sim, me)?;
    convo::conversation(sim, c)?.turn(id).cloned()
}

/// An answer to a question, from what the person believes. They may lie when the truth costs them and
/// they do not trust the asker.
fn answer(
    sim: &Sim,
    me: Ent,
    asker: Ent,
    q: &crate::act::Act,
    prop: Prop,
    r: &Reading,
    rng: &mut Rng,
) -> Compose {
    let mut c = Compose::new("social:act/assert")
        .to(asker)
        .re(r.utterance, false);
    let about_me = q.ref_ent(&prop.subj) == Some(me);
    let copula = crate::word::predicate(sim, &prop.pred).is_some_and(|p| p.copula);
    // "How are you?" is answered from how one feels, not from memory.
    if about_me && copula && matches!(prop.obj, Some(Term::Gap(_)) | Some(Term::Lex(_))) {
        let (mood, arousal) = mindlink::mood(sim, me);
        let word = if mood > 0.35 {
            "social:adj/happy"
        } else if mood < -0.3 {
            "social:adj/sad"
        } else if arousal < 0.15 {
            "social:adj/tired"
        } else {
            "social:adj/okay"
        };
        let me_t = c.r(me);
        return c.prop(Prop::new(&prop.pred, me_t, Some(Term::Lex(word.into()))));
    }
    // "Do you like X?" is answered from liking.
    if about_me
        && matches!(
            prop.pred.as_str(),
            "social:pred/like" | "social:pred/love" | "social:pred/hate"
        )
        && let Some(thing) = prop.obj.as_ref().and_then(|o| q.ref_ent(o))
        && let Some(liking) = mindlink::taste_for(sim, me, thing)
    {
        let me_t = c.r(me);
        let it = c.r(thing);
        let p = Prop::new("social:pred/like", me_t, Some(it)).negated(liking < 0.0);
        return c.prop(p).intensity(liking.abs().min(1.0));
    }
    // Re-root the proposition's refs in the reply.
    let remap = |t: &Term, c: &mut Compose| -> Term {
        match q.ref_ent(t) {
            Some(e) => c.r(e),
            None => t.clone(),
        }
    };
    if prop.gap().is_some() {
        match mindlink::fill_gap(sim, me, &prop, q) {
            Some(e) => {
                let subj = if matches!(prop.subj, Term::Gap(_)) {
                    c.r(e)
                } else {
                    remap(&prop.subj, &mut c)
                };
                let obj = match &prop.obj {
                    Some(Term::Gap(_)) => Some(c.r(e)),
                    Some(o) => Some(remap(o, &mut c)),
                    None => None,
                };
                let mut p = Prop::new(&prop.pred, subj, obj).tense(prop.tense);
                p.frame = prop.frame.clone();
                return c.prop(p);
            }
            None => {
                let me_t = c.r(me);
                let p = Prop::new("social:pred/know", me_t, None).negated(true);
                return c.prop(p);
            }
        }
    }
    let subj = remap(&prop.subj, &mut c);
    let obj = prop.obj.as_ref().map(|o| remap(o, &mut c));
    let mut p = Prop::new(&prop.pred, subj, obj).tense(prop.tense);
    p.frame = prop.frame.clone();
    match mindlink::belief(sim, me, &prop, q) {
        Some(b) if b.abs() > 0.2 => {
            let truth_neg = (b < 0.0) != prop.neg;
            let cost = crate::interpret::stakes(sim, q)
                .iter()
                .find(|(e, _)| *e == me)
                .map(|x| x.1)
                .unwrap_or(0.0);
            let trust = ties::tie(sim, me, asker).map(|t| t.trust).unwrap_or(0.5);
            let honesty = 0.5 + 0.25 * mindlink::traits(sim, me).agreeableness;
            let lie = cost > 0.3 && rng.unit() as f32 > honesty + trust * 0.5 - cost * 0.4;
            p.neg = if lie { !truth_neg } else { truth_neg };
            c = c.prop(p);
            if lie {
                c = c.deceive();
            }
            c
        }
        _ => {
            let me_t = c.r(me);
            c.prop(Prop::new("social:pred/know", me_t, None).negated(true))
        }
    }
}

/// What `me` would praise or tease `other` about today: an opinion held for the day, not drawn afresh at
/// every turn, so that saying it once has said it. `about` keeps each kind of opinion apart (1 a tease, 2 a
/// compliment, 3 a flirt).
fn opinion(sim: &Sim, me: Ent, other: Ent, about: u64) -> Rng {
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let day = sim.now().0.div_euclid(86_400_000) as u64;
    Rng::keyed(seed, &[0x0B1A, about, me.0, other.0, day])
}

/// Initiatives towards one person present.
fn initiatives(
    sim: &Sim,
    me: Ent,
    other: Ent,
    rng: &mut Rng,
    out: &mut Vec<(Compose, &'static str)>,
) {
    let now = sim.now();
    let tie = ties::tie(sim, me, other);
    let fam = tie.as_ref().map(|t| t.familiarity_at(now)).unwrap_or(0.0);
    let affection = tie.as_ref().map(|t| t.affection).unwrap_or(0.0);
    let banter = tie.as_ref().map(|t| t.banter).unwrap_or(0.0);
    let since = tie.as_ref().map(|t| now.0 - t.last.0).unwrap_or(i64::MAX);
    let in_conv = convo::conversation_of(sim, me)
        .is_some_and(|c| convo::conversation(sim, c).is_some_and(|c| c.members.contains(&other)));
    if !in_conv && since > 3 * 3_600_000 {
        out.push((Compose::new("social:act/greet").to(other), "social:greet"));
    }
    if worldsim_society::household::means_to_ask_to_live(sim, me).contains(&other) {
        out.push((
            Compose::new("social:act/invite_to_live").to(other),
            "social:invite_to_live",
        ));
    }
    if may_proposition(sim, me, other) {
        out.push((
            Compose::new("social:act/proposition").to(other),
            "social:proposition",
        ));
    }
    if !in_conv {
        return;
    }
    if fam < 0.1 && tie.as_ref().is_none_or(|t| !t.knows_name()) {
        out.push((
            Compose::new("social:act/greet").to(other).about(me),
            "social:introduce",
        ));
    }
    if let Some((prop, refs, about)) = mindlink::tellable(sim, me, other) {
        let mut c = Compose::new("social:act/assert").to(other);
        let mut map = std::collections::HashMap::new();
        for (i, e) in refs.iter().enumerate() {
            map.insert(i as u8, c.idx(*e));
        }
        let prop = remap_prop(&prop, &map);
        c = c.prop(prop);
        if about.is_some_and(|a| a != other && a != me) && affection > 0.3 {
            c = c.confide();
        }
        out.push((c, "social:tell"));
    }
    if (banter > 0.25 || (affection > 0.4 && fam > 0.4))
        && let Some(q) = pick_quality(sim, &mut opinion(sim, me, other, 1), teasing)
    {
        out.push((
            Compose::new("social:act/insult")
                .to(other)
                .quality(&q)
                .key(Key::Playful)
                .cue(0.4 + 0.4 * rng.unit() as f32),
            "social:tease",
        ));
    }
    if fam > 0.2 && rng.unit() < 0.5 {
        let mut c = Compose::new("social:act/ask").to(other);
        let you = c.r(other);
        c = c.prop(Prop::new("social:pred/be", you, Some(Term::Gap(Wh::How))));
        out.push((c, "social:ask"));
    }
    if let Some(t) = convo::conversation_of(sim, me)
        .and_then(|c| convo::conversation(sim, c))
        .and_then(|c| {
            c.salient(sim.now())
                .into_iter()
                .map(|t| t.0)
                .find(|e| *e != other && *e != me)
        })
    {
        let mut c = Compose::new("social:act/ask").to(other);
        let you = c.r(other);
        let it = c.r(t);
        c = c.prop(Prop::new("social:pred/like", you, Some(it)));
        out.push((c, "social:ask"));
    }
    if affection > 0.2
        && let Some(q) = pick_quality(sim, &mut opinion(sim, me, other, 2), |q| {
            q.valence > 0.3 && !q.sexual && !matches!(q.domain, Domain::Mood | Domain::Taste)
        })
    {
        out.push((
            Compose::new("social:act/compliment").to(other).quality(&q),
            "social:compliment",
        ));
    }
    let attraction = ties::attraction(sim, me, other);
    if attraction > 0.35
        && ties::may_be_attracted(sim, me, other)
        && let Some(q) = pick_quality(sim, &mut opinion(sim, me, other, 3), |q| {
            q.valence > 0.3 && q.domain == Domain::Looks
        })
    {
        out.push((
            Compose::new("social:act/compliment")
                .to(other)
                .quality(&q)
                .key(Key::Flirty)
                .cue(0.3 + 0.5 * attraction),
            "social:flirt",
        ));
    }
    for item in mindlink::shared_in_jokes(sim, me, other) {
        out.push((
            Compose::new("social:act/quote")
                .to(other)
                .item(item)
                .key(Key::Playful),
            "social:in_joke",
        ));
    }
    if let Some(md) = me.view(&sim.world).try_cloned::<&Media>() {
        let theirs = other
            .view(&sim.world)
            .try_cloned::<&Media>()
            .unwrap_or_default();
        if let Some(p) = md
            .progress
            .iter()
            .filter(|p| p.done && p.liking > 0.4 && !theirs.get(p.work).is_some_and(|q| q.done))
            .filter(|p| {
                culture::work(sim, p.work).is_some_and(|w| !w.private && w.medium != Medium::Post)
            })
            .max_by(|a, b| a.liking.total_cmp(&b.liking))
        {
            out.push((
                Compose::new("social:act/recommend")
                    .to(other)
                    .item(p.work)
                    .intensity(p.liking),
                "social:recommend",
            ));
        }
    }
    if mindlink::mood(sim, me).0 > 0.1 && rng.unit() < 0.3 {
        let topic = convo::conversation_of(sim, me)
            .and_then(|c| convo::conversation(sim, c))
            .and_then(|c| {
                c.salient(now)
                    .into_iter()
                    .map(|t| t.0)
                    .find(|e| !life::is_person(sim, *e))
            });
        if let Some(t) = topic {
            out.push((
                Compose::new("social:act/joke")
                    .to(other)
                    .about(t)
                    .key(Key::Playful),
                "social:joke",
            ));
        }
    }
}

/// Hours after propositioning anyone before asking again, if nothing came of it.
const ASK_AGAIN_H: f64 = 4.0;
/// Hours after being turned down before asking anyone again.
const REBUFFED_H: f64 = 36.0;

/// Whether `me` would think of propositioning `other` now: they want sex, have waited since last asking
/// or being turned down, no child is in the room, and `other` is someone they are drawn to who is in a
/// state to be asked.
fn may_proposition(sim: &Sim, me: Ent, other: Ent) -> bool {
    use worldsim_body::sex;
    if sex::drive(sim, me) < 0.6
        || !sex::available(sim, other)
        || sex::interest(sim, me, other) <= 0.3
    {
        return false;
    }
    let now = sim.now();
    let hours = |t: Time| (now.0 - t.0) as f64 / 3_600_000.0;
    let a = crate::effects::advances(sim, me);
    if hours(a.asked) < ASK_AGAIN_H || hours(a.rebuffed) < REBUFFED_H {
        return false;
    }
    space::place_of(sim, me).is_some_and(|here| {
        space::contents(sim, here)
            .into_iter()
            .filter(|p| life::is_person(sim, *p))
            .all(|p| life::is_adult(sim, p))
    })
}

/// How well an act fits how the speaker feels: anger makes a real insult likelier, shame an apology, joy
/// and affection thanks and compliments, joy a joke.
fn mood_fit(sim: &Sim, me: Ent, req: &ActionRequest) -> f64 {
    if req.kind() != "base:speak" {
        return 0.0;
    }
    let Some(def) = req.params.get("act").and_then(Value::as_str) else {
        return 0.0;
    };
    let Ok(af) = crate::act::act_force(sim, def) else {
        return 0.0;
    };
    let key = req
        .params
        .get("key")
        .and_then(|k| serde_json::from_value::<Key>(k.clone()).ok())
        .or(af.key)
        .unwrap_or_default();
    let p = mindlink::traits(sim, me);
    let emo = |e: mindlink::Emotion| mindlink::emotion(sim, me, e);
    let liking = if req.targets.is_empty() {
        0.0
    } else {
        req.targets
            .iter()
            .map(|t| mindlink::liking(sim, me, *t))
            .sum::<f32>()
            / req.targets.len() as f32
    };
    use mindlink::Emotion as E;
    let fit = match af.force {
        Force::Insult if key != Key::Playful => {
            0.7 * emo(E::Anger) - 0.1 * p.agreeableness - 0.5 - 0.3 * liking
        }
        Force::Apologize => 0.6 * emo(E::Shame) - 0.2,
        Force::Thank | Force::Compliment => {
            0.25 * emo(E::Joy) + 0.2 * emo(E::Affection) + 0.05 * p.agreeableness
        }
        Force::Joke => 0.2 * emo(E::Joy) + 0.05 * p.extraversion - 0.25 * emo(E::Sadness),
        Force::Greet => 0.05 * p.extraversion,
        _ => 0.0,
    };
    fit as f64
}

fn remap_prop(p: &Prop, map: &std::collections::HashMap<u8, u8>) -> Prop {
    let t = |t: &Term| -> Term {
        match t {
            Term::Ref(i) => Term::Ref(*map.get(i).unwrap_or(i)),
            Term::Prop(inner) => Term::Prop(Box::new(remap_prop(inner, map))),
            other => other.clone(),
        }
    };
    let mut out = Prop::new(&p.pred, t(&p.subj), p.obj.as_ref().map(t)).tense(p.tense);
    out.neg = p.neg;
    out.frame = match &p.frame {
        crate::act::Frame::Work(w) => crate::act::Frame::Work(t(w)),
        crate::act::Frame::Dream(d) => crate::act::Frame::Dream(t(d)),
        f => f.clone(),
    };
    out
}

/// Works within reach: copies here or held, and works playable on devices here or held.
fn media_options(sim: &Sim, me: Ent, out: &mut Vec<ActionRequest>) {
    let Some(here) = space::place_of(sim, me) else {
        return;
    };
    let mut carriers: Vec<Ent> = worldsim_base::carry::at_hand(sim, me);
    carriers.extend(space::contents(sim, here));
    let md = me
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    for c in carriers {
        let v = c.view(&sim.world);
        if let Some(copy) = v.try_cloned::<&CopyOf>() {
            if let Some(how) =
                culture::work(sim, copy.work).and_then(|w| crate::media::taking_in(w.medium))
            {
                out.push(
                    ActionRequest::using(how)
                        .target(c)
                        .param("purpose", "social:media"),
                );
            }
        } else if let Some(d) = v.try_cloned::<&Device>() {
            if d.media.contains(&Medium::Post) {
                out.push(
                    ActionRequest::using("social:browse")
                        .target(c)
                        .param("purpose", "social:media"),
                );
            }
            // A work in progress first, else one heard of.
            let mut picks: Vec<Ent> = md
                .progress
                .iter()
                .filter(|p| !p.done)
                .map(|p| p.work)
                .collect();
            picks.extend(
                mindlink::works_known(sim, me)
                    .into_iter()
                    .filter(|w| !md.get(*w).is_some_and(|p| p.done)),
            );
            for w in picks.into_iter().take(3) {
                let how = culture::work(sim, w)
                    .filter(|wk| d.media.contains(&wk.medium))
                    .and_then(|wk| crate::media::taking_in(wk.medium));
                if let Some(how) = how {
                    out.push(
                        ActionRequest::using(how)
                            .target(c)
                            .about(w)
                            .param("purpose", "social:media"),
                    );
                }
            }
        }
    }
}

pub fn register(sim: &mut Sim) {
    decide::add_proposer(sim, |sim, me, out| {
        if !life::is_person(sim, me) {
            return;
        }
        let seed = sim
            .world
            .try_cloned::<&WorldStart>()
            .map(|w| w.seed)
            .unwrap_or(0);
        let mut rng = Rng::keyed(seed, &[0xBE4A, me.0, sim.now().0 as u64]);
        let now = sim.now();
        let replied = me
            .view(&sim.world)
            .try_cloned::<&Replied>()
            .unwrap_or_default();
        if let Some(h) = me.view(&sim.world).try_cloned::<&Heard>() {
            for r in h.readings.iter().rev().take(3) {
                if now.0 - r.at.0 > REPLY_WINDOW.0 as i64 || replied.ids.contains(&r.utterance) {
                    continue;
                }
                if !(r.addressed || r.target_speaker == Some(me))
                    || r.speaker == me
                    || !sim.is_alive(r.speaker)
                {
                    continue;
                }
                for c in replies(sim, me, r, &mut rng) {
                    out.push(tagged(c.request(), "social:reply", Some(r.utterance)));
                }
            }
        }
        if let Some(cs) = me.view(&sim.world).try_cloned::<&Commitments>() {
            for c in cs.list.iter().filter(|c| c.until > now) {
                out.push(tagged(c.request.clone(), "social:promise", None));
            }
        }
        let Some(here) = space::place_of(sim, me) else {
            return;
        };
        let mut others: Vec<(f32, Ent)> = space::contents(sim, here)
            .into_iter()
            .filter(|e| {
                *e != me && life::is_person(sim, *e) && !worldsim_body::sleep::asleep(sim, *e)
            })
            .map(|e| {
                let c = ties::tie(sim, me, e)
                    .map(|t| t.closeness(now))
                    .unwrap_or(0.0);
                (c, e)
            })
            .collect();
        others.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut inits = Vec::new();
        for (_, o) in others.into_iter().take(PARTNERS) {
            initiatives(sim, me, o, &mut rng, &mut inits);
        }
        // Nobody brings up the same thing with the same person twice in one conversation.
        let said = convo::conversation_of(sim, me)
            .and_then(|c| convo::conversation(sim, c))
            .map(|c| c.said)
            .unwrap_or_default();
        for (c, purpose) in inits {
            let req = c.request();
            if said.contains(&convo::Saying::new(
                me,
                &req.targets,
                &req.refs,
                &req.params,
            )) {
                continue;
            }
            out.push(tagged(req, purpose, None));
        }
        // Listening is staying for a conversation that is still going: a wait that being addressed cuts
        // short. Once it has gone quiet there is nothing to listen to.
        if convo::conversation_of(sim, me)
            .and_then(|c| convo::conversation(sim, c))
            .is_some_and(|c| now.0 - c.last.0 < LISTEN_WINDOW.0 as i64)
        {
            out.push(
                ActionRequest::new("base:wait")
                    .param("minutes", LISTEN_WINDOW.0 / 60_000)
                    .param("purpose", "social:listen"),
            );
        }
        media_options(sim, me, out);
    });

    decide::add_appraiser(sim, mood_fit);
    decide::add_appraiser(sim, |sim, me, req| {
        let Some(purpose) = req.params.get("purpose").and_then(Value::as_str) else {
            return 0.0;
        };
        if !purpose.starts_with("social:") {
            return 0.0;
        }
        // How much someone wants company at all is the mind.s view of every `base:speak` (loneliness, mood,
        // liking); these terms are about which act fits the moment.
        let p = mindlink::traits(sim, me);
        let (mood, _) = mindlink::mood(sim, me);
        let joy = mindlink::emotion(sim, me, mindlink::Emotion::Joy);
        let now = sim.now();
        let to = req.targets.first().copied();
        let tie = to.and_then(|t| ties::tie(sim, me, t));
        let close = tie.as_ref().map(|t| t.closeness(now)).unwrap_or(0.0);
        let affection = tie.as_ref().map(|t| t.affection).unwrap_or(0.0);
        // Whoever spoke last leaves the floor to the others for a while.
        let holds_floor = convo::conversation_of(sim, me)
            .and_then(|c| convo::conversation(sim, c))
            .and_then(|c| {
                c.last_turn()
                    .map(|t| t.speaker == me && now.0 - t.at.0 < 30_000)
            })
            .unwrap_or(false);
        // Saying the same kind of thing again and again wears thin, and so does a long conversation.
        let conv = convo::conversation_of(sim, me).and_then(|c| convo::conversation(sim, c));
        let def = req
            .params
            .get("act")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let repeats = conv
            .as_ref()
            .map(|c| {
                c.log
                    .iter()
                    .rev()
                    .take(8)
                    .filter(|t| t.speaker == me && t.def == def)
                    .count()
            })
            .unwrap_or(0) as f32;
        let fatigue = conv
            .as_ref()
            .map(|c| ((now.0 - c.started.0) as f32 / 60_000.0 * 0.015).min(0.5))
            .unwrap_or(0.0);
        let floor = if holds_floor { -0.45 } else { 0.0 } - 0.2 * repeats - fatigue;
        let family = tie
            .as_ref()
            .is_some_and(|t| t.bonds.iter().any(|b| b.is_family() || *b == Bond::Partner));
        let score: f32 = match purpose {
            "social:reply" => 0.9 + 0.1 * p.agreeableness + 0.2 * close - 0.25 * repeats,
            "social:promise" => 0.7,
            "social:listen" => 0.05 + 0.15 * p.extraversion.max(0.0),
            "social:greet" => {
                let stranger = if tie.is_none() { 0.3 } else { 0.0 };
                0.2 + 0.3 * close + if family { 0.1 } else { 0.0 } - stranger + floor
            }
            "social:introduce" => 0.15 + floor,
            "social:ask" => -0.05 + 0.25 * close + 0.1 * p.agreeableness + floor,
            "social:tell" => 0.1 + 0.3 * close + floor,
            "social:tease" => {
                // A tease is a spice: once it has been had in a conversation, it wears thin fast.
                let teased = conv
                    .as_ref()
                    .map(|c| {
                        c.log
                            .iter()
                            .filter(|t| t.speaker == me && t.def == def && t.to == req.targets)
                            .count()
                    })
                    .unwrap_or(0) as f32;
                -0.1 + 0.3 * tie.as_ref().map(|t| t.banter).unwrap_or(0.0) + 0.2 * mood
                    - 0.4 * teased
                    + floor
            }
            "social:compliment" => -0.15 + 0.3 * affection + 0.1 * p.agreeableness + floor,
            "social:flirt" => {
                let a = to.map(|t| ties::attraction(sim, me, t)).unwrap_or(0.0);
                -0.2 + 0.5 * a + 0.1 * p.extraversion - if family { 1.0 } else { 0.0 } + floor
            }
            "social:proposition" => match to {
                Some(t) => {
                    use worldsim_body::sex;
                    (sex::desire(sim, me) - 1.1
                        + sex::interest(sim, me, t)
                        + sex::receptive(sim, t, me)) as f32
                }
                None => 0.0,
            },
            "social:invite_to_live" => 0.45,
            "social:in_joke" => 0.3 * close + 0.2 * mood + 0.3 * joy + floor,
            "social:recommend" => -0.05 + 0.2 * close + floor,
            "social:joke" => -0.15 + 0.15 * p.extraversion + 0.2 * mood + 0.3 * joy + floor,
            "social:media" => {
                let work = req.refs.first().copied().or_else(|| {
                    req.targets
                        .first()
                        .and_then(|t| t.view(&sim.world).try_cloned::<&CopyOf>().map(|c| c.work))
                });
                let taste = work
                    .and_then(|w| mindlink::taste_for(sim, me, w))
                    .unwrap_or(0.0);
                // Turning to a book or a screen in the middle of a conversation is a snub.
                let talking = convo::conversation_of(sim, me).is_some_and(|c| {
                    convo::conversation(sim, c).is_some_and(|c| now.0 - c.last.0 < 120_000)
                });
                0.05 + 0.25 * taste - 0.1 * p.extraversion - if talking { 0.35 } else { 0.0 }
            }
            _ => 0.0,
        };
        score as f64
    });
}

/// Bookkeeping after an act: replies are marked, promises kept, agreements recorded.
pub fn on_started(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let answered: Vec<u64> = ["reply_to", "re"]
        .iter()
        .filter_map(|k| req.params.get(*k).and_then(Value::as_u64))
        .collect();
    if !answered.is_empty() {
        let mut rp = actor
            .view(&sim.world)
            .try_cloned::<&Replied>()
            .unwrap_or_default();
        rp.ids.extend(answered);
        if rp.ids.len() > 16 {
            let excess = rp.ids.len() - 16;
            rp.ids.drain(..excess);
        }
        actor.view(&sim.world).set(rp);
    }
    if let Some(mut cs) = actor.view(&sim.world).try_cloned::<&Commitments>() {
        let before = cs.list.len();
        cs.list
            .retain(|c| !(c.request.kind() == req.kind() && c.request.targets == req.targets));
        let now = sim.now();
        cs.list.retain(|c| c.until > now);
        if cs.list.len() != before {
            actor.view(&sim.world).set(cs);
        }
    }
}

/// Someone accepted a request or proposal: they now intend to do it.
pub fn on_accepted(sim: &mut Sim, who: Ent, request_turn: &convo::Turn) {
    let Some(a) = request_turn.act(sim) else {
        return;
    };
    let Some(d) = a.deed else { return };
    let req = ActionRequest {
        action: d.action,
        how: d.how,
        targets: d
            .targets
            .iter()
            .filter_map(|i| a.refs.get(*i as usize).copied())
            .collect(),
        refs: Vec::new(),
        params: d.params,
    };
    let until = sim.now() + Duration::hours(4);
    let mut cs = who
        .view(&sim.world)
        .try_cloned::<&Commitments>()
        .unwrap_or_default();
    cs.list.push(Commitment {
        request: req,
        to: a.speaker,
        until,
    });
    who.view(&sim.world).set(cs);
}

/// A quality fit for teasing a friend: mildly unflattering, about who they are rather than how they feel.
fn teasing(q: &Quality) -> bool {
    q.valence < 0.0
        && q.valence > -0.6
        && !q.sexual
        && q.domain != Domain::Mood
        && q.domain != Domain::Taste
}

fn already_answered(sim: &Sim, me: Ent, turn: Option<u64>) -> bool {
    turn.is_some_and(|t| {
        me.view(&sim.world)
            .try_cloned::<&Replied>()
            .is_some_and(|r| r.ids.contains(&t))
    })
}
