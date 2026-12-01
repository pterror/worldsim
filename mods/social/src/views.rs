//! What social adds to what a person perceives and can name: the people they have a relationship with
//! and what the conversation they are in is about, as referents; and for a person in front of them, the
//! relationship as they see it (what they call them, what they are to them, how close, trust,
//! attraction) and what that person is doing socially.

use crate::convo;
use crate::ties::{self, Bond};
use crate::word;
use worldsim_base::perceive::{self, Fact};
use worldsim_base::{life, refer};
use worldsim_engine::{Ent, Sim};

/// Most people a person's ties offer as referents, the closest first.
pub const MAX_TIES: usize = 48;

fn referents(sim: &Sim, actor: Ent, out: &mut Vec<(Ent, String)>) {
    let now = sim.now();
    if let Some(ts) = ties::ties(sim, actor) {
        let mut known: Vec<(f32, Ent)> = ts
            .list
            .iter()
            .filter(|t| (t.knows_name || !t.bonds.is_empty()) && sim.is_alive(t.other))
            .map(|t| (t.closeness(now), t.other))
            .collect();
        known.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, e) in known.into_iter().take(MAX_TIES) {
            out.push((e, "social:tie".into()));
        }
    }
    if let Some(c) = convo::conversation_of(sim, actor).and_then(|c| convo::conversation(sim, c)) {
        for (e, _) in c.salient(now) {
            out.push((e, "social:topic".into()));
        }
    }
}

fn fact(label: &str, value: String) -> Fact {
    Fact {
        label: label.into(),
        value: value.into(),
        group: "social".into(),
    }
}

/// What `other` is to the holder of a bond, in words.
fn bond_word(sim: &Sim, other: Ent, b: Bond) -> &'static str {
    let gendered =
        |she: &'static str, he: &'static str, them: &'static str| match word::pronouns(sim, other)
            .subj
            .as_str()
        {
            "she" => she,
            "he" => he,
            _ => them,
        };
    match b {
        Bond::Friend => "friend",
        Bond::Partner => "partner",
        Bond::Spouse => gendered("wife", "husband", "spouse"),
        Bond::Ex => "ex",
        Bond::Parent => gendered("mother", "father", "parent"),
        Bond::Child => gendered("daughter", "son", "child"),
        Bond::Sibling => gendered("sister", "brother", "sibling"),
        Bond::Relative => "relative",
        Bond::Flatmate => "flatmate",
        Bond::Neighbour => "neighbour",
        Bond::Colleague => "colleague",
        Bond::Classmate => "classmate",
        Bond::Rival => "rival",
    }
}

fn closeness_word(c: f32) -> &'static str {
    match c {
        c if c < 0.15 => "barely know them",
        c if c < 0.4 => "an acquaintance",
        c if c < 0.7 => "close",
        _ => "very close",
    }
}

/// How `observer` would name `e`: what they call them, or a description if they don't know their name.
fn name_or_someone(sim: &Sim, observer: Ent, e: Ent) -> String {
    if e == observer {
        return "you".into();
    }
    ties::name_for(sim, observer, e).unwrap_or_else(|| "someone".into())
}

fn view(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<Fact>) {
    if seen == observer || !life::is_person(sim, seen) || !life::is_person(sim, observer) {
        return;
    }
    let now = sim.now();
    match ties::tie(sim, observer, seen) {
        Some(t) => {
            out.push(fact(
                "name",
                match ties::name_for(sim, observer, seen) {
                    Some(n) => n,
                    None => "you don't know their name".into(),
                },
            ));
            let mut rel: Vec<String> = t
                .bonds
                .iter()
                .map(|b| format!("your {}", bond_word(sim, seen, *b)))
                .collect();
            rel.push(closeness_word(t.closeness(now)).into());
            out.push(fact("relationship", rel.join("; ")));
            if t.trust < 0.3 {
                out.push(fact("trust", "you don't trust them".into()));
            } else if t.trust > 0.8 {
                out.push(fact("trust", "you trust them".into()));
            }
            if t.affection < -0.3 {
                out.push(fact("feelings", "things are bad between you".into()));
            }
            if ties::attraction(sim, observer, seen) > 0.3 {
                out.push(fact("attraction", "you find them attractive".into()));
            }
        }
        None => out.push(fact("relationship", "you have never met".into())),
    }
    if let Some(c) = convo::conversation_of(sim, seen).and_then(|c| convo::conversation(sim, c)) {
        let others: Vec<String> = c
            .members
            .iter()
            .filter(|m| **m != seen)
            .map(|m| name_or_someone(sim, observer, *m))
            .collect();
        if !others.is_empty() {
            out.push(fact("talking with", others.join(", ")));
        }
    }
}

pub fn register(sim: &mut Sim) {
    refer::add_source(sim, referents);
    perceive::add_view(sim, view);
}
