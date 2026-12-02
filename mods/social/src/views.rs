//! What social adds to what a person perceives and can name: the people they have a relationship with
//! and what the conversation they are in is about, as referents; and for a person in front of them, the
//! relationship as they see it (what they call them, what they are to them, how close, trust,
//! attraction) and what that person is doing socially.

use crate::convo;
use crate::ties::{self, Bond};
use crate::word;
use worldsim_base::perceive::{self, Percept};
use worldsim_base::rich::{Rich, Span, Tone};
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

/// How `observer` names `seen` and sees them socially: by the name they know them by (or as a stranger
/// looks), what they are to each other, and whom they are talking with.
fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if let Some(w) = crate::culture::work(sim, seen) {
        p.name = Span::new().text(w.title).em().into();
        return;
    }
    if seen == observer || !life::is_person(sim, seen) || !life::is_person(sim, observer) {
        return;
    }
    let now = sim.now();
    p.name = Rich::text(match ties::name_for(sim, observer, seen) {
        Some(n) => n,
        None => {
            let noun = life::noun(sim, seen);
            let article = if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            format!("{article} {noun}")
        }
    });
    match ties::tie(sim, observer, seen) {
        Some(t) => {
            let bonds: Vec<String> = t
                .bonds
                .iter()
                .map(|b| format!("your {}", bond_word(sim, seen, *b)))
                .collect();
            if !bonds.is_empty() {
                p.glance(
                    "social:bond",
                    "",
                    Span::new().text(bonds.join(", ")).tone(Tone::Accent),
                );
            }
            p.detail("social:closeness", "", closeness_word(t.closeness(now)));
            if t.trust < 0.3 {
                p.detail("social:trust", "", "you don't trust them");
            } else if t.trust > 0.8 {
                p.detail("social:trust", "", "you trust them");
            }
            if t.affection < -0.3 {
                p.glance(
                    "social:feelings",
                    "",
                    Span::new()
                        .text("things are bad between you")
                        .tone(Tone::Bad),
                );
            }
            if ties::attraction(sim, observer, seen) > 0.3 {
                p.detail("social:attraction", "", "you find them attractive");
            }
        }
        None => p.detail("social:closeness", "", "you have never met"),
    }
    if let Some(c) = convo::conversation_of(sim, seen).and_then(|c| convo::conversation(sim, c)) {
        let others: Vec<Rich> = c
            .members
            .iter()
            .filter(|m| **m != seen)
            .map(|m| Rich::ent(*m, name_or_someone(sim, observer, *m)))
            .collect();
        if !others.is_empty() {
            p.glance("social:talking_with", "talking with", Rich::list(others));
        }
    }
}
pub fn register(sim: &mut Sim) {
    refer::add_source(sim, referents);
    perceive::add_view(sim, view);
    // A speech act reads as what the speaker would say, in their voice.
    worldsim_base::present::add_phraser(sim, |sim, actor, req| {
        if req.kind() != "base:speak" {
            return None;
        }
        let def = req.params.get("act")?.as_str()?;
        let act = crate::act::parse(sim, actor, def, &req.targets, &req.refs, &req.params).ok()?;
        let text = crate::talk::wording(sim, &act, None, 0);
        (!text.is_empty()).then(|| Span::new().text(format!("“{text}”")).em().into())
    });
}
