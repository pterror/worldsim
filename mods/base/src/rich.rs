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
//! Icons are Iconify names (`"mdi:tshirt-crew"`). A colour is a [`Color`]: one CSS colour (`"#c0392b"`,
//! `"navy"`) or several in a pattern (salt-and-pepper hair, roots, stripes, a print); a [`Tone`] says what
//! something means (good, bad, warning) and leaves the colour to the client.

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
    /// The colour of what the words name, for the text and icon.
    #[serde(default, skip_serializing_if = "Color::is_empty")]
    pub color: Color,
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

/// The colour of something as it is seen: one colour, or several in a pattern. Data writes one colour as a
/// string (`"#c0392b"`) and a pattern as `{ pattern = "flecked", of = [{ color = "#3b2a20", share = 0.4 },
/// …] }`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Color {
    /// A CSS colour; empty for none.
    One(String),
    Mixed(Mixed),
}

impl Default for Color {
    fn default() -> Self {
        Color::One(String::new())
    }
}

/// Several colours in a pattern. What `of` lists, and in which order, is the pattern's (see [`Pattern`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mixed {
    pub pattern: Pattern,
    pub of: Vec<Share>,
}

/// One colour of a [`Mixed`] and how much of the whole it is. Shares are in proportion to each other.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Share {
    /// A CSS colour.
    pub color: String,
    pub share: f32,
}

/// How the colours of a [`Mixed`] lie together.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    /// Fine strands or fibres of each, intermingled: salt-and-pepper or greying hair, a heather or marl knit.
    Flecked,
    /// Streaks of the others running through the first: highlights, lowlights.
    Streaked,
    /// Each fading into the next along its length, the first at the root or top: ombré.
    Graded,
    /// Each in turn along its length with a clear line between, the first at the root or top: roots grown
    /// out of a dye, a dip-dye, colour blocks.
    Banded,
    /// Bands of each in turn, repeated: stripes.
    Striped,
    /// Crossing bands of each: gingham, tartan.
    Checked,
    /// Shapes of the others on a ground of the first: a floral print, polka dots.
    Printed,
}

impl Color {
    pub fn is_empty(&self) -> bool {
        match self {
            Color::One(c) => c.is_empty(),
            Color::Mixed(m) => m.of.is_empty(),
        }
    }

    /// `pattern` of `(colour, share)` pairs, leaving out those with no share; one colour when only one is
    /// left.
    pub fn mixed(pattern: Pattern, of: impl IntoIterator<Item = (String, f32)>) -> Color {
        let of: Vec<Share> = of
            .into_iter()
            .filter(|(c, s)| !c.is_empty() && *s > 0.0)
            .map(|(color, share)| Share { color, share })
            .collect();
        match of.as_slice() {
            [] => Color::default(),
            [one] => Color::One(one.color.clone()),
            _ => Color::Mixed(Mixed { pattern, of }),
        }
    }

    /// The colour most of it is: the whole of one colour, the largest share of a pattern.
    pub fn main(&self) -> &str {
        match self {
            Color::One(c) => c,
            Color::Mixed(m) => {
                m.of.iter()
                    .max_by(|a, b| a.share.total_cmp(&b.share))
                    .map(|s| s.color.as_str())
                    .unwrap_or("")
            }
        }
    }
}

impl From<String> for Color {
    fn from(s: String) -> Self {
        Color::One(s)
    }
}

impl From<&str> for Color {
    fn from(s: &str) -> Self {
        Color::One(s.to_string())
    }
}

impl From<&String> for Color {
    fn from(s: &String) -> Self {
        Color::One(s.clone())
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
    pub fn color(mut self, c: impl Into<Color>) -> Self {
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
