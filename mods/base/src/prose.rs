//! Writing prose from parts: sentences that start with a capital and end with a stop, "a" or "an",
//! people as subjects ("you are", "she is", "they are"), and a choice among ways of saying the same thing
//! that stays the same for the same thing, so a description varies between things without changing each
//! time it is looked at.

use crate::life;
use crate::rich::Rich;
use worldsim_engine::{Ent, Sim};

/// `r` with its first letter capitalised.
pub fn cap(r: Rich) -> Rich {
    let mut r = r;
    cap_in(&mut r);
    r
}

/// Capitalises the first letter of the first words in `r`; whether it found any.
fn cap_in(r: &mut Rich) -> bool {
    match r {
        Rich::Text(s) => cap_str(s),
        Rich::Seq(v) => v.iter_mut().any(cap_in),
        Rich::Span(s) => cap_str(&mut s.text) || s.of.iter_mut().any(cap_in),
    }
}

fn cap_str(s: &mut String) -> bool {
    let Some(c) = s.chars().next() else {
        return false;
    };
    let up: String = c.to_uppercase().collect();
    s.replace_range(..c.len_utf8(), &up);
    true
}

/// `s` with its first letter capitalised.
pub fn cap_text(s: &str) -> String {
    let mut s = s.to_string();
    cap_str(&mut s);
    s
}

/// `r` with its first letter lowercased, for a sentence that goes on after something else.
pub fn uncap(r: Rich) -> Rich {
    fn go(r: &mut Rich) -> bool {
        let low = |s: &mut String| {
            let Some(c) = s.chars().next() else {
                return false;
            };
            // "I" and names stay as they are: only a capital followed by a lowercase letter is lowered.
            let next_lower = s.chars().nth(1).is_some_and(char::is_lowercase);
            if c.is_uppercase() && next_lower {
                let low: String = c.to_lowercase().collect();
                s.replace_range(..c.len_utf8(), &low);
            }
            true
        };
        match r {
            Rich::Text(s) => low(s),
            Rich::Seq(v) => v.iter_mut().any(go),
            Rich::Span(s) if s.ent.is_some() => true,
            Rich::Span(s) => low(&mut s.text) || s.of.iter_mut().any(go),
        }
    }
    let mut r = r;
    go(&mut r);
    r
}

/// The parts as one sentence: capitalised, ending with a full stop unless it already ends a sentence.
pub fn sentence(parts: impl IntoIterator<Item = Rich>) -> Rich {
    let r = cap(Rich::seq(parts));
    if r.plain().trim_end().ends_with(['.', '!', '?']) {
        r
    } else {
        Rich::seq([r, Rich::text(".")])
    }
}

/// Sentences as a paragraph.
pub fn paragraph(sentences: impl IntoIterator<Item = Rich>) -> Rich {
    Rich::join(sentences.into_iter().filter(|s| !s.is_empty()), " ")
}

/// "a" or "an" before `phrase`, by how it sounds at its start.
pub fn article(phrase: &str) -> &'static str {
    let p = phrase.trim_start().to_lowercase();
    let vowel = p.starts_with(['a', 'e', 'i', 'o'])
        || (p.starts_with('u') && !p.starts_with("uni") && !p.starts_with("use"))
        || p.starts_with("hour")
        || p.starts_with("honest");
    if vowel { "an" } else { "a" }
}

/// `phrase` with "a" or "an" before it.
pub fn with_article(phrase: &str) -> String {
    format!("{} {phrase}", article(phrase))
}

/// One of `options`, the same each time for the same `key`: a way of saying something that differs from
/// one thing to the next but not from one look to the next.
pub fn pick<'a, T>(key: &[u64], options: &'a [T]) -> &'a T {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for k in key {
        for b in k.to_le_bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    h ^= h >> 29;
    &options[(h % options.len() as u64) as usize]
}

/// A key for [`pick`] from words.
pub fn key(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Someone as the subject of sentences about them, to an observer: "you" to themselves, their pronouns to
/// anyone else.
#[derive(Clone, Debug)]
pub struct Who {
    pub you: bool,
    pub subj: String,
    pub obj: String,
    pub poss: String,
    /// Takes plural verbs ("you are", "they are").
    pub plural: bool,
}

impl Who {
    pub fn of(sim: &Sim, observer: Ent, seen: Ent) -> Who {
        if observer == seen {
            return Who {
                you: true,
                subj: "you".into(),
                obj: "you".into(),
                poss: "your".into(),
                plural: true,
            };
        }
        let p = life::pronouns(sim, seen);
        Who {
            you: false,
            subj: p.subj,
            obj: p.obj,
            poss: p.poss,
            plural: p.plural,
        }
    }
    /// "you are", "she is".
    pub fn is(&self) -> String {
        format!("{} {}", self.subj, if self.plural { "are" } else { "is" })
    }
    /// "you're", "she's".
    pub fn is_short(&self) -> String {
        match (self.you, self.subj.as_str()) {
            (true, _) => "you're".into(),
            (_, "they") => "they're".into(),
            (_, "he") => "he's".into(),
            (_, "she") => "she's".into(),
            _ => self.is(),
        }
    }
    /// "you have", "she has".
    pub fn has(&self) -> String {
        format!("{} {}", self.subj, if self.plural { "have" } else { "has" })
    }
    /// The subject with `verb` agreeing: "you look", "she looks".
    pub fn does(&self, verb: &str) -> String {
        format!("{} {}", self.subj, agree(verb, self.plural))
    }
}

/// `verb` (its plain form) agreeing with a subject: "looks" for one, "look" for several.
pub fn agree(verb: &str, plural: bool) -> String {
    match (verb, plural) {
        ("be", true) => "are".into(),
        ("be", false) => "is".into(),
        ("have", true) => "have".into(),
        ("have", false) => "has".into(),
        (v, true) => v.into(),
        (v, false) if v.ends_with(['s', 'x', 'z']) || v.ends_with("sh") || v.ends_with("ch") => {
            format!("{v}es")
        }
        (v, false)
            if v.ends_with('y') && !v[..v.len() - 1].ends_with(['a', 'e', 'i', 'o', 'u']) =>
        {
            format!("{}ies", &v[..v.len() - 1])
        }
        (v, false) => format!("{v}s"),
    }
}
