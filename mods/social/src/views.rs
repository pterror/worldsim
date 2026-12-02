//! What social adds to what a person perceives and can name: the people they have a relationship with
//! and what the conversation they are in is about, as referents; and for a person in front of them, the
//! relationship as they see it (what they call them, what they are to them, how close, trust,
//! attraction) and what that person is doing socially.

use crate::convo;
use crate::ties::{self, Bond};
use crate::word;
use worldsim_base::perceive::{self, Percept};
use worldsim_base::rich::{Rich, Span, Tone};
use worldsim_base::{agency, life, refer};
use worldsim_engine::{Ent, Sim};

/// Most people a person's ties offer as referents, the closest first.
pub const MAX_TIES: usize = 48;

fn referents(sim: &Sim, actor: Ent, out: &mut Vec<(Ent, String)>) {
    let now = sim.now();
    if let Some(ts) = ties::ties(sim, actor) {
        let mut known: Vec<(f32, Ent)> = ts
            .list
            .iter()
            .filter(|t| (t.knows_name() || !t.bonds.is_empty()) && sim.is_alive(t.other))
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

/// How well one knows someone, from the time and history shared.
fn familiarity_word(f: f32) -> &'static str {
    match f {
        f if f < 0.05 => "you have only just met",
        f if f < 0.15 => "you barely know them",
        f if f < 0.4 => "you know them a little",
        f if f < 0.7 => "you know them well",
        _ => "you know them very well",
    }
}

/// How `observer` would name `e`: what they call them, or a description if they don't know their name.
fn name_or_someone(sim: &Sim, observer: Ent, e: Ent) -> Rich {
    if e == observer {
        return "you".into();
    }
    perceive::refer(sim, observer, e)
}

/// A work by its title; a person by the name the observer knows them by, or as a stranger looks ("a
/// woman").
fn namer(sim: &Sim, observer: Ent, seen: Ent, n: &mut perceive::Naming) {
    if let Some(w) = crate::culture::work(sim, seen) {
        n.text = Span::new().text(w.title).em().into();
        n.noun = String::new();
        return;
    }
    if seen == observer || !life::is_person(sim, seen) {
        return;
    }
    match ties::name_for(sim, observer, seen) {
        Some(name) => {
            n.text = Rich::text(name);
            n.noun = String::new();
        }
        None => {
            let noun = life::noun(sim, seen);
            let article = if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            n.text = Rich::text(format!("{article} {noun}"));
            n.noun = noun;
        }
    }
}

/// People known by the same name are told apart by their family names, when the observer knows them.
fn features(sim: &Sim, observer: Ent, seen: Ent, out: &mut Vec<perceive::Feature>) {
    if seen == observer || !life::is_person(sim, seen) {
        return;
    }
    if !ties::tie(sim, observer, seen).is_some_and(|t| t.knows_name()) {
        return;
    }
    if let Some(n) = seen.view(&sim.world).try_cloned::<&life::PersonName>()
        && !n.family.is_empty()
    {
        out.push(perceive::Feature {
            key: "social:family_name".into(),
            value: n.family.clone(),
            words: n.family,
            attach: perceive::Attach::Post,
            rank: 1,
        });
    }
}

/// What `observer` sees of `seen` socially: what they are to each other, how well they know each other,
/// a name they are not sure of, and whom they are talking with.
fn view(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    if seen == observer || !life::is_person(sim, seen) || !life::is_person(sim, observer) {
        return;
    }
    let now = sim.now();
    match ties::tie(sim, observer, seen) {
        Some(t) => {
            if !t.knows_name()
                && t.name_known > 0.0
                && let Some(n) = seen.view(&sim.world).try_cloned::<&life::PersonName>()
            {
                p.glance(
                    "social:name",
                    "",
                    Span::new()
                        .text(format!(
                            "you've heard {} called {}",
                            word::pronouns(sim, seen).obj,
                            n.given
                        ))
                        .tone(Tone::Dim),
                );
            } else if t.knows_name() && t.name_known < 0.8 && t.nick.is_none() {
                p.detail("social:name", "", "you think that's their name");
            }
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
            p.detail(
                "social:familiarity",
                "",
                familiarity_word(t.familiarity_at(now)),
            );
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
        None => p.detail("social:familiarity", "", "you have never met"),
    }
    told(sim, observer, seen, p);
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
    perceive::add_namer(sim, namer);
    perceive::add_features(sim, features);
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

/// What `seen` told `observer` they would do: while they can be seen doing it, that they said so; before,
/// that they said they would.
fn told(sim: &Sim, observer: Ent, seen: Ent, p: &mut Percept) {
    let Some(i) = crate::intent::told(sim, observer, seen) else {
        return;
    };
    let Some(vp) = worldsim_base::present::verb_phrase(sim, &i.deed, &mut |e| {
        Some(perceive::refer_words(sim, observer, e))
    }) else {
        return;
    };
    let pr = word::pronouns(sim, seen);
    let in_view = perceive::in_sight(sim, observer, seen);
    let doing_it = agency::doing(sim, seen).is_some_and(|d| {
        d.request.kind() == i.deed.kind() && d.request.targets.first() == i.deed.targets.first()
    });
    if in_view && doing_it {
        p.glance(
            "social:intent",
            "",
            Span::new()
                .text(format!(
                    "{}, as {} said",
                    worldsim_base::present::progressive(&vp),
                    pr.subj
                ))
                .tone(Tone::Dim),
        );
    } else {
        p.detail(
            "social:intent",
            "",
            format!("said {} would {vp}", pr.subj),
        );
    }
}
