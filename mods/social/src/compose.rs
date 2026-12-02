//! What a client needs to compose any act: the param kinds act content is built from (terms, frames,
//! propositions, deeds), and the turns of the conversation an act can respond to. The speech act defs in
//! data carry a `base:Form` built from these, so the player composes exactly the acts NPCs do.

use crate::convo;
use serde_json::json;
use worldsim_base::form::{self, Choice, Param, ParamKind};
use worldsim_engine::Sim;

fn p(key: &str, kind: ParamKind, optional: bool) -> Param {
    Param {
        key: key.into(),
        kind,
        optional,
        implicit: false,
    }
}

fn named(name: &str) -> ParamKind {
    ParamKind::Named { name: name.into() }
}

pub fn register(sim: &mut Sim) -> anyhow::Result<()> {
    form::add_kind(
        sim,
        "social:term",
        ParamKind::OneOf {
            variants: vec![
                p("ref", ParamKind::Ref { with_any: vec![] }, false),
                p(
                    "lex",
                    ParamKind::Def {
                        with_any: vec!["social:Quality".into(), "social:Noun".into()],
                    },
                    false,
                ),
                p(
                    "num",
                    ParamKind::Number {
                        unit: String::new(),
                        min: None,
                        max: None,
                        default: None,
                    },
                    false,
                ),
                p(
                    "gap",
                    ParamKind::Choice {
                        options: ["who", "what", "where", "when", "why", "how"]
                            .map(String::from)
                            .to_vec(),
                    },
                    false,
                ),
                p("prop", named("social:prop"), false),
            ],
        },
    )?;
    form::add_kind(
        sim,
        "social:frame",
        ParamKind::OneOf {
            variants: vec![
                p("real", ParamKind::Flag, false),
                p("work", named("social:term"), false),
                p("hypothetical", ParamKind::Flag, false),
                p("dream", named("social:term"), false),
            ],
        },
    )?;
    form::add_kind(
        sim,
        "social:prop",
        ParamKind::Record {
            fields: vec![
                p(
                    "pred",
                    ParamKind::Def {
                        with_any: vec!["social:Predicate".into()],
                    },
                    false,
                ),
                p("subj", named("social:term"), false),
                p("obj", named("social:term"), true),
                p("neg", ParamKind::Flag, true),
                p(
                    "tense",
                    ParamKind::Choice {
                        options: ["past", "present", "future", "habitual"]
                            .map(String::from)
                            .to_vec(),
                    },
                    true,
                ),
                p("frame", named("social:frame"), true),
            ],
        },
    )?;
    form::add_kind(
        sim,
        "social:deed",
        ParamKind::Record {
            fields: vec![
                p("action", ParamKind::Text, false),
                p("how", ParamKind::Text, true),
                p(
                    "targets",
                    ParamKind::List {
                        item: Box::new(ParamKind::Ref { with_any: vec![] }),
                    },
                    true,
                ),
            ],
        },
    )?;
    form::add_choices(sim, "social:turns", |sim, actor| {
        let Some(c) = convo::conversation_of(sim, actor).and_then(|c| convo::conversation(sim, c))
        else {
            return Vec::new();
        };
        c.log
            .iter()
            .rev()
            .take(8)
            .map(|t| Choice {
                value: json!(t.id),
                label: format!(
                    "{}: {}",
                    worldsim_base::perceive::refer(sim, actor, t.speaker).plain(),
                    t.text
                ),
                group: String::new(),
            })
            .collect()
    })?;
    Ok(())
}
