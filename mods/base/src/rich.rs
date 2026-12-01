//! Rich text: what a client shows a person, as data rather than markup.
//!
//! A [`Rich`] value is a string, a sequence of rich values, or a [`Span`]: a node that carries any of
//! text, children, a reference to an entity, an icon, a colour, a tone, emphasis, a glow, a tooltip, a
//! felt magnitude, or the look of a tag. Spans compose, so a rendered tag with a carrot icon is one span
//! (`{ tag = true, icon = "mdi:carrot", text = "vegetable" }`) and a reference with a tooltip is another
//! (`{ ref = 42, text = "the kettle", tip = "…" }`). There is no syntax to parse: data files write the
//! same structure (`prose = ["A ", { text = "dented", em = true }, " saucepan."]`), and entity
//! references in data may be def ids.
//!
//! Icons are Iconify names (`"mdi:tshirt-crew"`). Colours are CSS colours (`"#c0392b"`, `"navy"`); a
//! [`Tone`] says what something means (good, bad, warning) and leaves the colour to the client.

use serde::{Deserialize, Serialize};
use worldsim_engine::Ent;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Rich {
    Text(String),
    Seq(Vec<Rich>),
    Span(Box<Span>),
}

impl Default for Rich {
    fn default() -> Self {
        Rich::Text(String::new())
    }
}

/// What a span's content means, for clients to colour consistently.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Good,
    Warn,
    Bad,
    /// Less important than what surrounds it.
    Dim,
    /// Worth drawing the eye to.
    Accent,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Span {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Children, after `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub of: Vec<Rich>,
    /// The entity this names: clients make it something to act on.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ent: Option<Ent>,
    /// An Iconify icon name, shown before the text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// A CSS colour for the text and icon.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strong: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub em: bool,
    /// A CSS colour the span glows with.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub glow: String,
    /// Shown as a tag (a small labelled chip).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tag: bool,
    /// Shown on hover or focus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<Rich>,
    /// A felt magnitude from 0 to 1, drawn as a small meter instead of a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gauge: Option<f32>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Rich {
    pub fn text(s: impl Into<String>) -> Rich {
        Rich::Text(s.into())
    }

    pub fn seq(parts: impl IntoIterator<Item = Rich>) -> Rich {
        Rich::Seq(parts.into_iter().collect())
    }

    /// `parts` with `sep` between them.
    pub fn join(parts: impl IntoIterator<Item = Rich>, sep: &str) -> Rich {
        let mut out = Vec::new();
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                out.push(Rich::text(sep));
            }
            out.push(p);
        }
        Rich::Seq(out)
    }

    /// A list in prose: "a, b and c".
    pub fn list(parts: impl IntoIterator<Item = Rich>) -> Rich {
        let parts: Vec<Rich> = parts.into_iter().collect();
        let n = parts.len();
        let mut out = Vec::with_capacity(n * 2);
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                out.push(Rich::text(if i + 1 == n { " and " } else { ", " }));
            }
            out.push(p);
        }
        Rich::Seq(out)
    }

    /// `text` naming entity `e`.
    pub fn ent(e: Ent, text: impl Into<Rich>) -> Rich {
        Span::new().of(text).ent(e).into()
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Rich::Text(s) => s.is_empty(),
            Rich::Seq(v) => v.iter().all(Rich::is_empty),
            Rich::Span(s) => {
                s.text.is_empty()
                    && s.of.iter().all(Rich::is_empty)
                    && s.icon.is_empty()
                    && s.gauge.is_none()
            }
        }
    }

    /// The words alone, for logs and tests.
    pub fn plain(&self) -> String {
        let mut out = String::new();
        self.plain_into(&mut out);
        out
    }

    fn plain_into(&self, out: &mut String) {
        match self {
            Rich::Text(s) => out.push_str(s),
            Rich::Seq(v) => v.iter().for_each(|r| r.plain_into(out)),
            Rich::Span(s) => {
                out.push_str(&s.text);
                s.of.iter().for_each(|r| r.plain_into(out));
            }
        }
    }
}

impl From<&str> for Rich {
    fn from(s: &str) -> Self {
        Rich::Text(s.to_string())
    }
}

impl From<String> for Rich {
    fn from(s: String) -> Self {
        Rich::Text(s)
    }
}

impl From<Span> for Rich {
    fn from(s: Span) -> Self {
        Rich::Span(Box::new(s))
    }
}

impl From<Vec<Rich>> for Rich {
    fn from(v: Vec<Rich>) -> Self {
        Rich::Seq(v)
    }
}

impl Span {
    pub fn new() -> Self {
        Span::default()
    }
    pub fn text(mut self, t: impl Into<String>) -> Self {
        self.text = t.into();
        self
    }
    pub fn of(mut self, r: impl Into<Rich>) -> Self {
        self.of.push(r.into());
        self
    }
    pub fn ent(mut self, e: Ent) -> Self {
        self.ent = Some(e);
        self
    }
    pub fn icon(mut self, i: impl Into<String>) -> Self {
        self.icon = i.into();
        self
    }
    pub fn color(mut self, c: impl Into<String>) -> Self {
        self.color = c.into();
        self
    }
    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = Some(t);
        self
    }
    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }
    pub fn em(mut self) -> Self {
        self.em = true;
        self
    }
    pub fn glow(mut self, c: impl Into<String>) -> Self {
        self.glow = c.into();
        self
    }
    pub fn tag(mut self) -> Self {
        self.tag = true;
        self
    }
    pub fn tip(mut self, r: impl Into<Rich>) -> Self {
        self.tip = Some(r.into());
        self
    }
    /// A felt magnitude, clamped to 0..1.
    pub fn gauge(mut self, v: f32) -> Self {
        self.gauge = Some(v.clamp(0.0, 1.0));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_reads_strings_lists_and_spans() {
        let r: Rich = serde_json::from_str(
            r#"["A ", {"text": "dented", "em": true}, " pan", {"tag": true, "icon": "mdi:pot", "text": "cookware"}]"#,
        )
        .unwrap();
        assert_eq!(r.plain(), "A dented pancookware");
        let Rich::Seq(v) = &r else { panic!() };
        let Rich::Span(s) = &v[3] else { panic!() };
        assert!(s.tag);
        assert_eq!(s.icon, "mdi:pot");
        let back = serde_json::to_value(&r).unwrap();
        assert_eq!(back[1], serde_json::json!({"text": "dented", "em": true}));
    }

    #[test]
    fn list_reads_as_prose() {
        let r = Rich::list(["a", "b", "c"].map(Rich::from));
        assert_eq!(r.plain(), "a, b and c");
        assert_eq!(Rich::list([Rich::from("a")]).plain(), "a");
    }
}
