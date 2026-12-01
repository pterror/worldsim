//! What a mind adds to what its person perceives and can name: the people and places they know of, as
//! referents, and for someone or something in front of them whether they recognise it, how they feel
//! about it, and how a person they look at visibly feels.

use crate::state::{find_node, minds};
use worldsim_base::perceive::{self, Fact};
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
        let label = if person { "mind:known" } else { "mind:known_place" };
        out.push((e, label.to_string()));
    }
}

fn fact(label: &str, value: &str) -> Fact {
    Fact {
        label: label.into(),
        value: value.into(),
        group: "mind".into(),
    }
}

fn recognition(exposure: u8) -> &'static str {
    match exposure {
        0 => "a stranger",
        1..=2 => "someone you have seen before",
        3..=5 => "a familiar face",
        _ => "someone you know well",
    }
}

fn feeling_word(v: f32, person: bool) -> Option<&'static str> {
    Some(match (v, person) {
        (v, true) if v > 0.5 => "you are fond of them",
        (v, true) if v > 0.15 => "you like them",
        (v, true) if v < -0.5 => "you can't stand them",
        (v, true) if v < -0.15 => "you dislike them",
        (v, false) if v > 0.5 => "you love it",
        (v, false) if v > 0.15 => "you like it",
        (v, false) if v < -0.5 => "you hate it",
        (v, false) if v < -0.15 => "you dislike it",
        _ => return None,
    })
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

fn view(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<Fact>) {
    // How someone looks to the observer, whom they recognise: not how one knows oneself.
    if seen == observer {
        return;
    }
    let m = minds(sim);
    let Some(mind) = m.people.get(&observer) else {
        return;
    };
    let person = life::is_person(sim, seen);
    let attitude = find_node(sim, seen).and_then(|n| mind.attitudes.get(n));
    if person {
        out.push(fact(
            "recognised",
            recognition(attitude.map(|a| a.exposure).unwrap_or(0)),
        ));
        if let Some(l) = looks(sim, seen) {
            out.push(fact("looks", l));
        }
    }
    if let Some(w) = feeling_word(crate::liking(sim, observer, seen), person) {
        out.push(fact("feeling", w));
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
            out.push(fact("on your mind", w));
        }
    }
}

pub(crate) fn register(sim: &mut Sim) {
    refer::add_source(sim, known);
    perceive::add_view(sim, view);
}
