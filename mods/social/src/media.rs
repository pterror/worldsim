//! Taking in works and posting, as what copies and devices afford ([`USE`]): a book is read
//! (`social:read`), a television or a phone watched (`social:watch`), a song put on (`social:listen`), a
//! game played (`social:play`); a phone also scrolled (`social:browse`, a feed of posts and memes) and posted
//! from (`social:post`).
//!
//! Taking in a work runs in sittings of up to half an hour. Each sitting meets the beats that fall in it:
//! the person forms traces of them in the work's fiction frame and feels them, more when they care for the
//! work and less for a twist they were already told about. When the work is done, how much they liked it
//! becomes their attitude to it, which is what they recommend or pan in conversation.
//!
//! A post is a speech act addressed to nobody in particular. People who know the author meet it when they
//! browse and read it as they would hear it, without a conversation around it.

use crate::act;
use crate::culture::{self, CopyOf, Device, Media, Medium, Work};
use crate::interpret;
use crate::mindlink::{self, Emotion};
use serde_json::Value;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::rng::Rng;
use worldsim_base::{Refusal, WorldStart, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Duration, Ent, Sim};

/// Longest single sitting, in minutes.
pub const SITTING_MIN: f32 = 30.0;
/// How far back a feed reaches.
pub const FEED_DAYS: i64 = 3;

fn device(sim: &Sim, e: Ent) -> Option<Device> {
    sim.is_alive(e)
        .then(|| e.view(&sim.world).try_cloned::<&Device>())?
}

/// The ways of taking in a work, each with the media it is for.
const TAKING_IN: [(&str, &[Medium]); 4] = [
    ("social:read", &[Medium::Book]),
    ("social:watch", &[Medium::Show, Medium::Film]),
    ("social:listen", &[Medium::Song]),
    ("social:play", &[Medium::Game]),
];

/// The way a work of `medium` is taken in (`social:read` for a book), if it is.
pub fn taking_in(medium: Medium) -> Option<&'static str> {
    TAKING_IN
        .iter()
        .find(|(_, m)| m.contains(&medium))
        .map(|(id, _)| *id)
}

fn media_of(how: &str) -> &'static [Medium] {
    TAKING_IN
        .iter()
        .find(|(id, _)| *id == how)
        .map_or(&[], |(_, m)| *m)
}

/// Whether `carrier` (a copy, or a device) carries works of any of `media`.
fn carries(sim: &Sim, carrier: Ent, media: &[Medium]) -> bool {
    let v = carrier.view(&sim.world);
    if let Some(c) = v.try_cloned::<&CopyOf>() {
        return culture::work(sim, c.work).is_some_and(|w| media.contains(&w.medium));
    }
    v.try_cloned::<&Device>()
        .is_some_and(|d| d.media.iter().any(|m| media.contains(m)))
}

/// The work a request to take one in is for, and why not if it cannot be.
pub fn consumed_work(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(Ent, Work), Refusal> {
    let [carrier] = req.targets.as_slice() else {
        return Err(Refusal::new("base:bad_request", "expects [copy or device]"));
    };
    if !culture::reachable(sim, actor, *carrier) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, *carrier),
        ));
    }
    let work_ent = match carrier.view(&sim.world).try_cloned::<&CopyOf>() {
        Some(c) => c.work,
        None => *req
            .refs
            .first()
            .ok_or_else(|| Refusal::new("base:bad_request", "a device needs the work in refs"))?,
    };
    let w = culture::work(sim, work_ent)
        .ok_or_else(|| Refusal::new("social:not_a_work", format!("#{}", work_ent.0)))?;
    if req
        .how
        .as_deref()
        .is_some_and(|h| !media_of(h).contains(&w.medium))
    {
        return Err(Refusal::new("social:wrong_medium", w.title.clone()));
    }
    if !carrier.view(&sim.world).has(CopyOf::id()) {
        let d = device(sim, *carrier).ok_or_else(|| {
            Refusal::new("social:not_a_carrier", life::display_name(sim, *carrier))
        })?;
        if !d.media.contains(&w.medium) {
            return Err(Refusal::new("social:wrong_medium", w.title.clone()));
        }
    }
    if w.private && !mindlink::knows_item(sim, actor, work_ent) {
        return Err(Refusal::new("social:private", w.title.clone()));
    }
    if matches!(w.medium, Medium::InJoke | Medium::Post) {
        return Err(Refusal::new("social:not_consumable", w.title.clone()));
    }
    Ok((work_ent, w))
}

fn progress(sim: &Sim, who: Ent, work: Ent) -> f32 {
    who.view(&sim.world)
        .try_cloned::<&Media>()
        .and_then(|m| m.get(work).map(|p| if p.done { 0.0 } else { p.minutes }))
        .unwrap_or(0.0)
}

fn sitting(sim: &Sim, actor: Ent, req: &ActionRequest) -> Duration {
    let Ok((we, w)) = consumed_work(sim, actor, req) else {
        return Duration::mins(1);
    };
    let left = (w.minutes() - progress(sim, actor, we)).max(0.1);
    Duration::from_secs_f64(left.min(SITTING_MIN) as f64 * 60.0)
}

/// Takes in the next stretch of a work; returns whether it is finished.
fn take_in(sim: &mut Sim, who: Ent, work_ent: Ent, w: &Work, minutes: f32) -> bool {
    let mut media = who
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    let total = w.minutes().max(0.01);
    let entry = media.entry(work_ent);
    if entry.done {
        entry.done = false;
        entry.minutes = 0.0;
        entry.beats = 0;
    }
    let from = entry.minutes / total;
    entry.minutes = (entry.minutes + minutes).min(total);
    let to = entry.minutes / total;
    let care = mindlink::taste_for(sim, who, work_ent).unwrap_or(0.0) * 0.6 + (w.quality - 0.5);
    let mut liking = entry.liking;
    let mut beats = entry.beats;
    let done = to >= 0.999;
    who.view(&sim.world).set(media.clone());
    for i in culture::beats_between(w, from, if done { 1.0 } else { to }) {
        let b = &w.beats[i];
        let spoiled = b.twist && mindlink::was_told_beat(sim, who, work_ent, w, i);
        let engagement = (0.4 + 0.6 * care.max(-0.5) + 0.3).clamp(0.05, 1.0);
        let surprise = if b.twist && !spoiled { 1.0 } else { 0.5 };
        let felt = (b.valence.abs() * engagement * surprise).min(1.0);
        mindlink::experience_beat(sim, who, work_ent, w, i, felt);
        liking += 0.15 * (care + 0.3 * surprise * engagement - if spoiled { 0.2 } else { 0.0 });
        beats = beats.saturating_add(1);
    }
    let mut media = who
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    let entry = media.entry(work_ent);
    entry.liking = liking.clamp(-1.0, 1.0);
    entry.beats = beats;
    entry.done = done;
    let final_liking = entry.liking;
    who.view(&sim.world).set(media);
    if done {
        mindlink::judge_work(sim, who, work_ent, final_liking);
        if final_liking > 0.2 {
            mindlink::feel(sim, who, Emotion::Joy, 0.3 * final_liking);
        }
    }
    done
}

/// Whether `kind` is a way of taking in a work.
pub fn taking_in_any(kind: &str) -> bool {
    TAKING_IN.iter().any(|(id, _)| *id == kind)
}

/// Posts by people `who` knows and public memes, not yet seen, that a feed would show now.
pub fn feed(sim: &Sim, who: Ent, limit: usize) -> Vec<Ent> {
    let now = sim.now();
    let known: Vec<(Ent, f32)> = crate::ties::ties(sim, who)
        .map(|t| {
            t.list
                .iter()
                .filter(|t| t.familiarity_at(now) > 0.12)
                .map(|t| (t.other, t.closeness(now)))
                .collect()
        })
        .unwrap_or_default();
    let seen = who
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    let mut posts: Vec<(f32, Ent)> = Vec::new();
    let mut memes: Vec<(f32, Ent)> = Vec::new();
    sim.world.each_entity::<&Work>(|e, w| {
        let e = Ent::from(e);
        if seen.get(e).is_some_and(|p| p.done) {
            return;
        }
        match w.medium {
            Medium::Post if now.0 - w.made.0 < FEED_DAYS * 86_400_000 => {
                if let Some((_, c)) = w
                    .creators
                    .first()
                    .and_then(|a| known.iter().find(|(k, _)| k == a))
                {
                    posts.push((c + 0.2 * w.virality, e));
                }
            }
            Medium::Meme if !w.private => memes.push((w.virality, e)),
            _ => {}
        }
    });
    posts.sort_by(|a, b| b.0.total_cmp(&a.0));
    memes.sort_by(|a, b| b.0.total_cmp(&a.0));
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0xFEED, who.0, now.0 as u64 / 3_600_000]);
    let mut out: Vec<Ent> = posts.iter().take(limit).map(|p| p.1).collect();
    let n_memes = (limit / 3).max(1);
    let mut pool: Vec<Ent> = memes.iter().take(n_memes * 3).map(|m| m.1).collect();
    while out.len() < limit && !pool.is_empty() {
        let i = rng.below(pool.len() as u64) as usize;
        out.push(pool.swap_remove(i));
    }
    out
}

/// Meets one feed item: reads a post as its author's act, laughs at a meme.
fn meet(sim: &mut Sim, who: Ent, item: Ent, seq: u64) {
    let Some(w) = culture::work(sim, item) else {
        return;
    };
    match (w.medium, &w.said, w.creators.first()) {
        (Medium::Post, Some(said), Some(author)) if sim.is_alive(*author) => {
            let def = said
                .get("act")
                .and_then(Value::as_str)
                .unwrap_or("social:act/assert");
            if let Ok(mut a) = act::parse(sim, *author, def, &[], &w.about, said)
                && (!act::is_sexual(sim, &a) || worldsim_base::invariant::check(sim, [who]).is_ok())
            {
                a.at = sim.now();
                let r = interpret::read(sim, &a, seq, None, who);
                interpret::apply(sim, &a, &r);
                sim.emit(r);
            }
        }
        (Medium::Meme, ..) => {
            mindlink::learn_item(sim, who, item, None);
            let humour = 0.3 + 0.5 * w.quality;
            mindlink::feel(sim, who, Emotion::Joy, humour * 0.4);
        }
        _ => {}
    }
    let mut media = who
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    let e = media.entry(item);
    e.done = true;
    who.view(&sim.world).set(media);
}

pub fn register(sim: &mut Sim) -> anyhow::Result<()> {
    for (id, media) in TAKING_IN {
        let mut def = ActionDef::new(id)
            .of(USE)
            .by(&["social:Device", "social:CopyOf"]);
        // A book is read in hand; a screen or a speaker is watched or heard where it stands.
        if media.contains(&Medium::Book) {
            def = def.in_hand();
        }
        agency::define(
            sim,
            def.when(move |sim, _, carrier| carries(sim, carrier, media))
                .form(
                    worldsim_base::form::Form::new()
                        .object("copy or device", &["social:Device", "social:CopyOf"])
                        .refs(
                            worldsim_base::form::Slot::object("what", &["social:Work"]).optional(),
                        ),
                )
                .wakeable()
                .validate(|sim, actor, req| consumed_work(sim, actor, req).map(|_| ()))
                .duration(|sim, actor, req, _| sitting(sim, actor, req))
                .effect(|sim, actor, req, _| {
                    let Ok((we, w)) = consumed_work(sim, actor, req) else {
                        return Step::Done;
                    };
                    let d = sitting(sim, actor, req);
                    if take_in(sim, actor, we, &w, d.as_secs_f64() as f32 / 60.0) {
                        Step::Done
                    } else {
                        Step::Continue
                    }
                })
                .on_interrupt(|sim, actor, req, elapsed| {
                    if let Ok((we, w)) = consumed_work(sim, actor, req) {
                        take_in(sim, actor, we, &w, elapsed.as_secs_f64() as f32 / 60.0);
                    }
                }),
        )?;
    }
    agency::define(
        sim,
        ActionDef::new("social:browse")
            .of(USE)
            .by(&["social:Device"])
            .in_hand()
            .when(|sim, _, d| carries(sim, d, &[Medium::Post]))
            .form(worldsim_base::form::Form::new().object("phone", &["social:Device"]))
            .wakeable()
            .validate(|sim, actor, req| {
                let [d] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [device]"));
                };
                let dev = device(sim, *d).ok_or_else(|| {
                    Refusal::new("social:not_a_carrier", life::display_name(sim, *d))
                })?;
                if !dev.media.contains(&Medium::Post) {
                    return Err(Refusal::new("social:wrong_medium", "no feed"));
                }
                if !culture::reachable(sim, actor, *d) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, *d),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(10))
            .effect(|sim, actor, _, _| {
                for (i, item) in feed(sim, actor, 6).into_iter().enumerate() {
                    let seq = (sim.now().0 as u64) << 8 | i as u64;
                    meet(sim, actor, item, seq);
                }
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("social:post")
            .of(USE)
            .by(&["social:Device"])
            .in_hand()
            .when(|sim, _, d| carries(sim, d, &[Medium::Post]))
            .form(
                worldsim_base::form::Form::new()
                    .target("on", &["social:Device"])
                    .param(
                        "act",
                        worldsim_base::form::ParamKind::Def {
                            with_any: vec!["base:SpeechAct".into()],
                        },
                        false,
                    ),
            )
            .validate(|sim, actor, req| {
                let [d] = req.targets.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects [device]"));
                };
                if !device(sim, *d).is_some_and(|x| x.media.contains(&Medium::Post)) {
                    return Err(Refusal::new("social:wrong_medium", "cannot post from it"));
                }
                if !culture::reachable(sim, actor, *d) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, *d),
                    ));
                }
                let def = req
                    .params
                    .get("act")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Refusal::new("base:bad_request", "post needs params.act"))?;
                act::parse(sim, actor, def, &[], &req.refs, &req.params).map(|_| ())
            })
            .duration(|_, _, _, _| Duration::mins(3))
            .effect(|sim, actor, req, _| {
                let def = req
                    .params
                    .get("act")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let Ok(mut a) = act::parse(sim, actor, def, &[], &req.refs, &req.params) else {
                    return Step::Done;
                };
                a.at = sim.now();
                let id = sim.now().0 as u64;
                let text = crate::talk::wording(sim, &a, None, id);
                let virality = 0.3 + 0.4 * a.intensity;
                let e = culture::make_work(
                    sim,
                    Work {
                        title: text,
                        medium: Medium::Post,
                        creators: vec![actor],
                        about: req.refs.clone(),
                        said: Some(req.params.clone()),
                        virality,
                        completed: true,
                        ..Default::default()
                    },
                );
                mindlink::learn_item(sim, actor, e, None);
                Step::Done
            }),
    )?;
    agency::add_sexual_classifier(sim, |sim, actor, req| match req.kind() {
        k if taking_in_any(k) => consumed_work(sim, actor, req).is_ok_and(|(_, w)| w.sexual),
        "social:post" => req
            .params
            .get("act")
            .and_then(Value::as_str)
            .and_then(|d| act::parse(sim, actor, d, &[], &req.refs, &req.params).ok())
            .is_some_and(|a| act::is_sexual(sim, &a)),
        _ => false,
    });
    Ok(())
}

/// Most posts a feed shows.
const FEED_SHOWN: usize = 30;
/// Most works of one medium a device lists.
const LIBRARY_SHOWN: usize = 40;

/// What a device that carries works shows `viewer`: the posts of people they know, newest first, on one
/// that has a feed; and the works of each medium it plays that they could take in on it, those they know
/// of first, each choosing to take it in on the device.
fn screen(sim: &Sim, viewer: Ent, d: Ent, out: &mut Vec<worldsim_base::screen::Section>) {
    use worldsim_base::rich::Rich;
    use worldsim_base::screen::{Entry, Section};
    let Some(dev) = device(sim, d) else {
        return;
    };
    let now = sim.now();
    let seen = viewer
        .view(&sim.world)
        .try_cloned::<&Media>()
        .unwrap_or_default();
    if dev.media.contains(&Medium::Post) {
        let known: Vec<Ent> = crate::ties::ties(sim, viewer)
            .map(|t| {
                t.list
                    .iter()
                    .filter(|t| t.familiarity_at(now) > 0.12)
                    .map(|t| t.other)
                    .collect()
            })
            .unwrap_or_default();
        let mut posts: Vec<(Ent, Work)> = Vec::new();
        sim.world.each_entity::<&Work>(|e, w| {
            let author = w.creators.first().copied();
            if w.medium == Medium::Post
                && now.0 - w.made.0 < FEED_DAYS * 86_400_000
                && author.is_some_and(|a| a == viewer || known.contains(&a))
            {
                posts.push((Ent::from(e), w.clone()));
            }
        });
        posts.sort_by(|a, b| b.1.made.cmp(&a.1.made).then(a.0.cmp(&b.0)));
        out.push(Section {
            key: "social:feed".into(),
            label: "Feed".into(),
            icon: "mdi:newspaper-variant-outline".into(),
            how: Some("social:browse".into()),
            entries: posts
                .into_iter()
                .take(FEED_SHOWN)
                .map(|(e, w)| Entry {
                    text: Rich::text(w.title.clone()),
                    by: w.creators.first().copied(),
                    at: Some(w.made),
                    note: None,
                    request: None,
                    seen: w.creators.first() == Some(&viewer)
                        || seen.get(e).is_some_and(|p| p.done),
                })
                .collect(),
        });
    }
    for (how, media) in TAKING_IN {
        let plays: Vec<Medium> = media
            .iter()
            .copied()
            .filter(|m| dev.media.contains(m))
            .collect();
        if plays.is_empty() {
            continue;
        }
        let mut works: Vec<(bool, Ent, Work)> = Vec::new();
        sim.world.each_entity::<&Work>(|e, w| {
            let e = Ent::from(e);
            if !plays.contains(&w.medium) || !w.completed {
                return;
            }
            let knows = mindlink::knows_item(sim, viewer, e);
            if w.private && !knows {
                return;
            }
            if w.sexual && worldsim_base::invariant::check(sim, [viewer]).is_err() {
                return;
            }
            works.push((knows, e, w.clone()));
        });
        if works.is_empty() {
            continue;
        }
        works.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.title.cmp(&b.2.title)));
        let label = match plays[0] {
            Medium::Song => "Music",
            Medium::Game => "Games",
            Medium::Book => "Books",
            _ => "Shows and films",
        };
        out.push(Section {
            key: format!("social:library/{how}"),
            label: label.into(),
            icon: String::new(),
            how: Some(how.into()),
            entries: works
                .into_iter()
                .take(LIBRARY_SHOWN)
                .map(|(_, e, w)| {
                    let p = seen.get(e);
                    let note = match p {
                        Some(p) if p.done => Some("seen it".to_string()),
                        Some(p) if p.minutes > 0.0 => Some(format!(
                            "{}% through",
                            ((p.minutes / w.minutes()) * 100.0).round().clamp(1.0, 99.0)
                        )),
                        _ => (w.year > 0).then(|| w.year.to_string()),
                    };
                    Entry {
                        text: Rich::text(w.title.clone()),
                        by: None,
                        at: None,
                        note: note.map(Rich::text),
                        request: Some(ActionRequest::using(how).target(d).about(e)),
                        seen: p.is_some_and(|p| p.done),
                    }
                })
                .collect(),
        });
    }
}

pub fn register_screen(sim: &mut Sim) {
    worldsim_base::screen::add_source(sim, screen);
}
