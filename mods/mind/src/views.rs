//! What a mind adds to what its person perceives and can name: the people and places they know of, as
//! referents, and for someone or something in front of them how they feel about it, and how a person
//! they look at visibly feels. How well one knows someone is the relationship's (social).

use crate::state::{find_node, minds};
use worldsim_base::perceive::{self, Percept};
use worldsim_base::prose;
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::space::Place;
use worldsim_base::{life, refer};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};

/// Most people and places a mind offers as referents, the most familiar first.
pub const MAX_KNOWN: usize = 48;

fn known(sim: &Sim, actor: Ent, out: &mut Vec<(Ent, String)>) {
    let m = minds(sim);
    let Some(mind) = m.people.get(&actor) else {
        return;
    };
    let mut found: Vec<(u8, Ent, bool)> = mind
        .attitudes
        .iter()
        .filter_map(|(n, a)| {
            let e = m.lex.ent_of(n)?;
            if e == actor || !sim.is_alive(e) {
                return None;
            }
            let person = life::is_person(sim, e);
            (person || e.view(&sim.world).has(Place::id())).then_some((a.exposure, e, person))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, e, person) in found.into_iter().take(MAX_KNOWN) {
        let label = if person {
            "mind:known"
        } else {
            "mind:known_place"
        };
        out.push((e, label.to_string()));
    }
}

/// How one feels about someone, at a glance.
fn feeling_word(v: f32) -> Option<&'static str> {
    Some(match v {
        v if v > 0.5 => "you are fond of them",
        v if v > 0.15 => "you like them",
        v if v < -0.5 => "you can't stand them",
        v if v < -0.15 => "you dislike them",
        _ => return None,
    })
}

/// How one feels about a thing, as a sentence naming it: "You're fond of your black sandals."
fn thing_feeling(sim: &Sim, observer: Ent, seen: Ent, v: f32) -> Option<Rich> {
    let how = match v {
        v if v > 0.5 => "you love ",
        v if v > 0.15 => "you're fond of ",
        v if v < -0.5 => "you hate ",
        v if v < -0.15 => "you don't like ",
        _ => return None,
    };
    Some(prose::sentence([
        Rich::text(how),
        Rich::text(perceive::refer_words(sim, observer, seen)),
    ]))
}

/// How a feeling shows on someone's face, when it is strong enough to show.
fn looks(sim: &Sim, seen: Ent) -> Option<&'static str> {
    let w = crate::wellbeing(sim, seen)?;
    if w.feeling_level >= 0.35 {
        return Some(match w.feeling.as_deref()? {
            "joy" => "happy",
            "sadness" => "sad",
            "anger" => "angry",
            "fear" => "frightened",
            "disgust" => "disgusted",
            "shame" => "embarrassed",
            "affection" => "warm",
            _ => return None,
        });
    }
    match w.mood {
        m if m > 0.45 => Some("cheerful"),
        m if m < -0.45 => Some("down"),
        _ => None,
    }
}

fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if seen == observer {
        own_mood(sim, seen, p);
        return;
    }
    if !minds(sim).people.contains_key(&observer) {
        return;
    }
    let person = life::is_person(sim, seen);
    if person
        && perceive::in_sight(sim, observer, seen)
        && let Some(l) = looks(sim, seen)
    {
        p.glance("mind:looks", "looks", l);
    }
    let liking = crate::liking(sim, observer, seen);
    if person {
        if let Some(w) = feeling_word(liking) {
            p.glance("mind:feeling", "", Span::new().text(w).em());
        }
    } else if let Some(s) = thing_feeling(sim, observer, seen, liking) {
        p.say_closer(s);
    }
    if person && let Some(n) = find_node(sim, seen) {
        let s = crate::salience(sim, observer, n);
        if s.activation > 0.5 && s.intensity > 0.3 {
            let w = if s.valence < -0.2 {
                "a memory of them that still hurts"
            } else if s.valence > 0.2 {
                "a fond memory of them"
            } else {
                "something about them"
            };
            p.detail("mind:on_your_mind", "on your mind", w);
        }
    }
}

pub(crate) fn register(sim: &mut Sim) {
    refer::add_source(sim, known);
    perceive::add_view(sim, view);
}

/// How someone feels in themselves, when it is strong enough to notice.
fn own_mood(sim: &Sim, who: Ent, p: &mut Percept) {
    let Some(w) = crate::wellbeing(sim, who) else {
        return;
    };
    if w.feeling_level >= 0.35
        && let Some(f) = w.feeling.as_deref()
    {
        let (text, icon, tone) = match f {
            "joy" => ("happy", "mdi:emoticon-happy", Tone::Good),
            "sadness" => ("sad", "mdi:emoticon-sad", Tone::Warn),
            "anger" => ("angry", "mdi:emoticon-angry", Tone::Bad),
            "fear" => ("frightened", "mdi:emoticon-frown", Tone::Bad),
            "disgust" => ("disgusted", "mdi:emoticon-sick", Tone::Warn),
            "shame" => ("embarrassed", "mdi:emoticon-confused", Tone::Warn),
            "affection" => ("warm towards someone", "mdi:heart-outline", Tone::Good),
            _ => ("", "", Tone::Dim),
        };
        if !text.is_empty() {
            p.glance(
                "mind:feeling",
                "",
                Span::new()
                    .icon(icon)
                    .text(text)
                    .tone(tone)
                    .gauge(w.feeling_level),
            );
            return;
        }
    }
    match w.mood {
        m if m > 0.45 => p.glance(
            "mind:mood",
            "",
            Span::new()
                .icon("mdi:emoticon-happy-outline")
                .text("in good spirits")
                .tone(Tone::Good),
        ),
        m if m < -0.45 => p.glance(
            "mind:mood",
            "",
            Span::new()
                .icon("mdi:emoticon-sad-outline")
                .text("low")
                .tone(Tone::Warn),
        ),
        _ => {}
    }
}
