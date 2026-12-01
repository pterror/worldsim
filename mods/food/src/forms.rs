//! The shapes of food's requests, for clients composing them.

use worldsim_base::form::{self, Form, Param, ParamKind, Slot};
use worldsim_engine::Sim;

fn number(unit: &str, min: f64) -> ParamKind {
    ParamKind::Number {
        unit: unit.into(),
        min: Some(min),
        max: None,
        default: None,
    }
}

fn param(key: &str, kind: ParamKind, optional: bool) -> Param {
    Param {
        key: key.into(),
        kind,
        optional,
        implicit: false,
    }
}

fn reference(with_any: &[&str]) -> ParamKind {
    ParamKind::Ref {
        with_any: with_any.iter().map(|s| s.to_string()).collect(),
    }
}

fn list(item: ParamKind) -> ParamKind {
    ParamKind::List {
        item: Box::new(item),
    }
}

pub fn eat() -> Form {
    Form::new()
        .object("food", &["food:Food"])
        .implicit("grams", number("g", 1.0))
}

/// Cooking a dish: a recipe one knows, or a dish already under way. Who it is for may be named, the cook
/// among them; left out, it is whoever of the household would eat now. How much to make follows from that.
pub fn cook() -> Form {
    Form::new()
        .refs(Slot::object("dish", &["food:Recipe", "food:Batch"]))
        .refs(
            Slot::new("for", &["base:Person"])
                .optional()
                .many()
                .or_actor(),
        )
        .implicit("servings", number("servings", 0.25))
}

/// Throwing a dish together from what is at hand; how much of each goes in is the cook's eye.
pub fn improvise() -> Form {
    Form::new()
        .slot(Slot::object("ingredients", &["food:Food"]).many())
        .refs(Slot::object("how", &["food:Method"]))
        .implicit("grams", list(number("g", 0.0)))
}

pub fn serve() -> Form {
    Form::new()
        .object("dish", &["food:Food"])
        .slot(Slot::new("to", &["base:Person"]).many())
}

pub fn discard() -> Form {
    Form::new().object("food", &["food:Food"])
}

pub fn write_recipe() -> Form {
    Form::new()
        .refs(
            Slot::new("using", &["food:Food", "food:Technique"])
                .optional()
                .many(),
        )
        .param("name", ParamKind::Text, false)
        .param(
            "recipe",
            ParamKind::Named {
                name: "food:recipe".into(),
            },
            false,
        )
}

/// A recipe as written in a request: entity fields are indexes into the request's refs.
pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    let input = ParamKind::Record {
        fields: vec![
            param("kind", reference(&["food:Food"]), true),
            param("class", ParamKind::Text, true),
            param("step", ParamKind::Text, true),
            param("water", ParamKind::Flag, true),
            param("g", number("g", 0.0), true),
            param("optional", ParamKind::Flag, true),
            param("stale_min", number("", 0.0), true),
            param("stale_max", number("", 0.0), true),
            param("weight", number("", 0.0), true),
        ],
    };
    let step = ParamKind::Record {
        fields: vec![
            param("id", ParamKind::Text, false),
            param("after", list(ParamKind::Text), true),
            param("technique", reference(&["food:Technique"]), false),
            param("inputs", list(input), true),
            param("tools", list(ParamKind::Text), true),
            param("minutes", number("min", 0.0), false),
            param("wait", number("min", 0.0), true),
            param("chill", ParamKind::Flag, true),
            param(
                "heat",
                ParamKind::Record {
                    fields: vec![
                        param("c", number("°C", 0.0), false),
                        param("min", number("min", 0.0), false),
                    ],
                },
                true,
            ),
            param("yield", number("", 0.0), true),
            param("output", reference(&["food:Food"]), true),
        ],
    };
    form::add_kind(
        sim,
        "food:recipe",
        ParamKind::Record {
            fields: vec![
                param("cuisine", ParamKind::Text, true),
                param(
                    "course",
                    ParamKind::Choice {
                        options: [
                            "breakfast",
                            "main",
                            "side",
                            "soup",
                            "salad",
                            "snack",
                            "dessert",
                            "bread",
                            "sauce",
                            "component",
                            "drink",
                        ]
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    },
                    false,
                ),
                param("serves", number("servings", 0.25), false),
                param("product", reference(&["food:Food"]), true),
                param("form", reference(&["food:Food"]), true),
                param("serve_hot", ParamKind::Flag, true),
                param("steps", list(step), false),
            ],
        },
    )
}
