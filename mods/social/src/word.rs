//! Wording: turning an act into text, in the speaker's voice. No language model: a small English grammar
//! for propositions, templates per force and key from data, and per-person voice.
//!
//! The act is what is real. Wording is deterministic for an utterance (keyed by its id and the world seed),
//! so it can be regenerated wherever it is presented.
//!
//! Vocabulary is data: [`Predicate`]s (verbs with their forms), [`Quality`]s (adjectives), [`Noun`]s,
//! [`ActionPhrase`]s (how to say an action), [`Pronouns`], [`Expression`]s (cultural items of kind
//! expression, such as "lmao") and [`Phrasing`]s (templates per force).

use crate::act::{Act, Force, Frame, Key, Prop, Tense, Term, Wh};
use serde::{Deserialize, Serialize};
use worldsim_base::rng::Rng;
use worldsim_base::{body::Body, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};

/// A verb and how it inflects. Missing forms follow the regular rules.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Predicate {
    pub verb: String,
    /// The action this predicate says happened (`needs:eat`), so that what people saw done and what
    /// they are told was done are the same statement in minds.
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub third: Option<String>,
    #[serde(default)]
    pub past: Option<String>,
    #[serde(default)]
    pub pp: Option<String>,
    #[serde(default)]
    pub ing: Option<String>,
    /// Word between the verb and its object ("go *to*", "talk *about*").
    #[serde(default)]
    pub prep: Option<String>,
    /// The verb is "be": the object is a quality or a noun phrase ("Sam is tired").
    #[serde(default)]
    pub copula: bool,
    /// A state rather than an event: present tense is simple ("likes"), not progressive ("is going").
    #[serde(default)]
    pub stative: bool,
    /// Its object is a proposition ("think", "say", "know").
    #[serde(default)]
    pub clausal: bool,
    #[serde(default)]
    pub sexual: bool,
    /// How good it is for the subject, -1..1 (being fired is bad news).
    #[serde(default)]
    pub valence: f32,
    /// How much it matters to the subject's standing if others hear of it, 0..1.
    #[serde(default)]
    pub stakes: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    #[default]
    Character,
    Looks,
    Mind,
    Skill,
    Taste,
    Mood,
}

/// An adjective that can be said of someone or something.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Quality {
    pub word: String,
    /// The noun for a person with the quality, for insults and praise ("idiot", "genius").
    #[serde(default)]
    pub noun: Option<String>,
    pub valence: f32,
    #[serde(default)]
    pub domain: Domain,
    #[serde(default)]
    pub sexual: bool,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Noun {
    pub word: String,
    #[serde(default)]
    pub plural: Option<String>,
    /// Mass nouns take no article ("music", "coffee").
    #[serde(default)]
    pub mass: bool,
}

/// How to say an action as a verb phrase, with `{t0}`, `{t1}` for its targets.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ActionPhrase {
    pub action: String,
    pub vp: String,
}

/// How someone is referred to. On body plans (inherited) or on a person.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pronouns {
    pub subj: String,
    pub obj: String,
    pub poss: String,
    /// Takes plural verb agreement ("they are").
    #[serde(default)]
    pub plural: bool,
}

impl Default for Pronouns {
    fn default() -> Self {
        Pronouns {
            subj: "they".into(),
            obj: "them".into(),
            poss: "their".into(),
            plural: true,
        }
    }
}

/// What a reaction expresses.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    #[default]
    Laugh,
    Groan,
    Gasp,
    Aww,
    Wow,
    Ugh,
    Huh,
    Sigh,
    Scoff,
    Cringe,
    Yes,
    No,
    /// "same", "relatable": I share that.
    Same,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum Register {
    Formal,
    #[default]
    Neutral,
    Casual,
    /// Internet slang, written-chat habits.
    Online,
}

/// A cultural item of kind expression: a word or phrase with a reaction or stance it conveys.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Expression {
    pub form: String,
    #[serde(default)]
    pub reaction: Option<Reaction>,
    /// How strong a reaction it conveys, 0..1 ("heh" 0.2, "lmao" 0.8).
    #[serde(default)]
    pub intensity: f32,
    #[serde(default)]
    pub register: Register,
    #[serde(default)]
    pub vulgar: bool,
    /// Birth year around which people tend to use it; usage falls off with distance from it.
    #[serde(default)]
    pub cohort: Option<i32>,
    /// Understood by everyone, whether or not they use it ("haha", "wow").
    #[serde(default)]
    pub common: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Form {
    /// Template: `{slot}`, `{slot?}` (optional), `[a|b]` (choice), `(...)` (optional group).
    pub t: String,
    /// Keys this form is written for. Forms for no key in particular fit any, with the key's cues added.
    #[serde(default)]
    pub keys: Vec<Key>,
    /// Formality range the form belongs to.
    #[serde(default = "full_range")]
    pub formal: [f32; 2],
    /// Cue range: a deadpan sarcastic remark reads like a sincere one.
    #[serde(default = "full_range")]
    pub cue: [f32; 2],
    #[serde(default = "one")]
    pub w: f32,
    /// Only for questions with this kind of gap, or polar questions when `polar` is set.
    #[serde(default)]
    pub polar: Option<bool>,
    /// Only for acts with content (a proposition, quality, item or expression), or only without.
    #[serde(default)]
    pub content: Option<bool>,
    /// Only for acts that respond to an earlier one, or only for acts that do not.
    #[serde(default)]
    pub reply: Option<bool>,
    /// Speech act defs this form is written for (an invitation in: "come on in"). Such forms come before
    /// every form for the force in general.
    #[serde(default)]
    pub acts: Vec<String>,
}

fn full_range() -> [f32; 2] {
    [0.0, 1.0]
}
fn one() -> f32 {
    1.0
}

/// Templates for one force.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Phrasing {
    pub force: Force,
    pub forms: Vec<Form>,
}

/// How a person talks. Generated for everyone; it drifts as they pick up others' ways.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Voice {
    /// 0 casual .. 1 formal.
    pub formality: f32,
    /// 0 terse .. 1 wordy.
    pub verbosity: f32,
    /// Tendency to exclaim and emphasize.
    pub exclaim: f32,
    /// Types in lowercase without final punctuation.
    pub lowercase: f32,
    pub profanity: f32,
    pub hedging: f32,
    /// Uses names when addressing people.
    pub vocative: f32,
    #[serde(default)]
    pub fillers: Vec<String>,
    /// Expressions this person uses, with how habitually (0..1).
    #[serde(default)]
    pub uses: Vec<Usage>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Usage {
    pub expr: Ent,
    pub w: f32,
    /// Picked up from others rather than part of the voice the person was generated with. Only acquired
    /// use is conserved across resolution changes; the generated part is regenerated.
    #[serde(default)]
    pub acquired: bool,
}

impl Voice {
    pub fn register(&self) -> Register {
        if self.lowercase > 0.5 {
            Register::Online
        } else if self.formality < 0.35 {
            Register::Casual
        } else if self.formality > 0.7 {
            Register::Formal
        } else {
            Register::Neutral
        }
    }
    pub fn usage(&self, e: Ent) -> f32 {
        self.uses
            .iter()
            .find(|u| u.expr == e)
            .map(|u| u.w)
            .unwrap_or(0.0)
    }
    /// Strengthens (or starts) the use of an expression, keeping weights in 0..1.
    pub fn reinforce(&mut self, e: Ent, by: f32) {
        match self.uses.iter_mut().find(|u| u.expr == e) {
            Some(u) => {
                u.w = (u.w + by * (1.0 - u.w)).clamp(0.0, 1.0);
                u.acquired = true;
            }
            None => self.uses.push(Usage {
                expr: e,
                w: by.clamp(0.0, 1.0),
                acquired: true,
            }),
        }
    }
}

pub fn is_sexual_word(sim: &Sim, def: &str) -> bool {
    let Some(e) = sim.def(def) else { return false };
    let v = e.view(&sim.world);
    v.try_cloned::<&Predicate>().is_some_and(|p| p.sexual)
        || v.try_cloned::<&Quality>().is_some_and(|q| q.sexual)
}

pub fn predicate(sim: &Sim, def: &str) -> Option<Predicate> {
    sim.def(def)?.view(&sim.world).try_cloned::<&Predicate>()
}
pub fn quality(sim: &Sim, def: &str) -> Option<Quality> {
    sim.def(def)?.view(&sim.world).try_cloned::<&Quality>()
}
pub fn expression(sim: &Sim, e: Ent) -> Option<Expression> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Expression>()
}

/// An expression someone uses as a reaction of this kind ("lol" for a laugh): one with the reaction
/// that is not a work. An in-joke reacts with a laugh too, but saying it points at its moment; it is
/// quoted, not used as a laugh.
pub fn reaction_expression(sim: &Sim, e: Ent, reaction: Reaction) -> Option<Expression> {
    expression(sim, e).filter(|x| {
        x.reaction == Some(reaction) && !e.view(&sim.world).has(crate::culture::Work::id())
    })
}

pub fn pronouns(sim: &Sim, e: Ent) -> Pronouns {
    let v = e.view(&sim.world);
    if let Some(p) = v.try_cloned::<&Pronouns>() {
        return p;
    }
    if let Some(b) = v.try_cloned::<&Body>()
        && sim.is_alive(b.plan)
        && let Some(p) = b.plan.view(&sim.world).try_cloned::<&Pronouns>()
    {
        return p;
    }
    Pronouns {
        subj: "it".into(),
        obj: "it".into(),
        poss: "its".into(),
        plural: false,
    }
}

// ----- morphology -----------------------------------------------------------------------------------------

fn is_vowel(c: char) -> bool {
    "aeiou".contains(c)
}

fn ends_cons_y(w: &str) -> bool {
    let mut it = w.chars().rev();
    matches!((it.next(), it.next()), (Some('y'), Some(c)) if !is_vowel(c))
}

impl Predicate {
    pub fn third(&self) -> String {
        if let Some(t) = &self.third {
            return t.clone();
        }
        let v = &self.verb;
        if ends_cons_y(v) {
            format!("{}ies", &v[..v.len() - 1])
        } else if ["s", "sh", "ch", "x", "z", "o"]
            .iter()
            .any(|e| v.ends_with(e))
        {
            format!("{v}es")
        } else {
            format!("{v}s")
        }
    }
    pub fn past(&self) -> String {
        if let Some(t) = &self.past {
            return t.clone();
        }
        let v = &self.verb;
        if v.ends_with('e') {
            format!("{v}d")
        } else if ends_cons_y(v) {
            format!("{}ied", &v[..v.len() - 1])
        } else {
            format!("{v}ed")
        }
    }
    pub fn ing(&self) -> String {
        if let Some(t) = &self.ing {
            return t.clone();
        }
        let v = &self.verb;
        if v.ends_with("ie") {
            format!("{}ying", &v[..v.len() - 2])
        } else if v.ends_with('e') && !v.ends_with("ee") && v.len() > 2 {
            format!("{}ing", &v[..v.len() - 1])
        } else {
            format!("{v}ing")
        }
    }
}

fn article(word: &str) -> &'static str {
    match word.chars().next() {
        Some(c) if is_vowel(c.to_ascii_lowercase()) => "an",
        _ => "a",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agr {
    First,
    Second,
    Third,
    Plural,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Subj,
    Obj,
    Poss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Decl,
    Question,
}

// ----- the realiser ---------------------------------------------------------------------------------------

/// How the speaker names a person they talk about or to. Social's relationships supply nicknames and
/// whether the speaker knows the person's name at all.
pub trait Namer {
    fn name_for(&self, sim: &Sim, speaker: Ent, e: Ent) -> Option<String>;
}

pub struct Realiser<'a> {
    pub sim: &'a Sim,
    pub act: &'a Act,
    pub voice: &'a Voice,
    /// Entities mentioned in the last few turns, most recent first; they can be pronouns.
    pub recent: &'a [Ent],
    pub namer: &'a dyn Namer,
    pub rng: Rng,
}

impl Realiser<'_> {
    fn casual(&self) -> bool {
        self.voice.formality < 0.45
    }

    fn agr(&self, e: Ent) -> Agr {
        if e == self.act.speaker {
            Agr::First
        } else if self.act.to.len() == 1 && self.act.to[0] == e {
            Agr::Second
        } else if pronouns(self.sim, e).plural && life::is_person(self.sim, e) {
            Agr::Plural
        } else {
            Agr::Third
        }
    }

    fn may_pronoun(&self, e: Ent) -> bool {
        let Some(pos) = self.recent.iter().position(|r| *r == e) else {
            return false;
        };
        if pos > 1 {
            return false;
        }
        // Another recent referent with the same pronoun would make it ambiguous.
        let mine = pronouns(self.sim, e).subj;
        !self
            .recent
            .iter()
            .take(3)
            .any(|r| *r != e && pronouns(self.sim, *r).subj == mine)
    }

    pub fn np(&mut self, e: Ent, case: Case) -> String {
        let sim = self.sim;
        if !sim.is_alive(e) {
            return match case {
                Case::Poss => "someone's".into(),
                _ => "someone".into(),
            };
        }
        match self.agr(e) {
            Agr::First => {
                return match case {
                    Case::Subj => "I",
                    Case::Obj => "me",
                    Case::Poss => "my",
                }
                .into();
            }
            Agr::Second => {
                return match case {
                    Case::Poss => "your",
                    _ => "you",
                }
                .into();
            }
            _ => {}
        }
        if self.may_pronoun(e) {
            let p = pronouns(sim, e);
            return match case {
                Case::Subj => p.subj,
                Case::Obj => p.obj,
                Case::Poss => p.poss,
            };
        }
        let base = if life::is_person(sim, e)
            || e.view(&sim.world).has(crate::culture::Character::id())
        {
            match self.namer.name_for(sim, self.act.speaker, e) {
                Some(n) => n,
                None => {
                    let p = pronouns(sim, e);
                    let who = match p.subj.as_str() {
                        "she" => "that woman",
                        "he" => "that guy",
                        _ => "that person",
                    };
                    who.to_string()
                }
            }
        } else if let Some(w) = e.view(&sim.world).try_cloned::<&crate::culture::Work>() {
            format!("\"{}\"", w.title)
        } else if let Some(x) = e.view(&sim.world).try_cloned::<&Expression>() {
            format!("\"{}\"", x.form)
        } else {
            let n = life::display_name(sim, e);
            if e.view(&sim.world).has(worldsim_base::space::Place::id())
                || n.starts_with("the ")
                || n.chars().next().is_some_and(char::is_uppercase)
            {
                n
            } else {
                let n = n.rsplit('/').next().unwrap_or(&n).replace('_', " ");
                match worldsim_base::space::container(sim, e).filter(|c| life::is_person(sim, *c)) {
                    Some(owner) => format!("{} {n}", self.np(owner, Case::Poss)),
                    None => format!("the {n}"),
                }
            }
        };
        match case {
            Case::Poss if base.ends_with('s') => format!("{base}'"),
            Case::Poss => format!("{base}'s"),
            _ => base,
        }
    }

    fn lex(&self, def: &str, plural_ok: bool) -> String {
        let Some(e) = self.sim.def(def) else {
            return def.rsplit('/').next().unwrap_or(def).replace('_', " ");
        };
        let v = e.view(&self.sim.world);
        if let Some(q) = v.try_cloned::<&Quality>() {
            return q.word;
        }
        if let Some(n) = v.try_cloned::<&Noun>() {
            if n.mass || plural_ok {
                return n.plural.unwrap_or(n.word);
            }
            return format!("{} {}", article(&n.word), n.word);
        }
        def.rsplit('/').next().unwrap_or(def).replace('_', " ")
    }

    fn term(&mut self, t: &Term, case: Case) -> String {
        match t {
            Term::Ref(_) => match self.act.ref_ent(t) {
                Some(e) => self.np(e, case),
                None => "something".into(),
            },
            Term::Lex(l) => self.lex(l, false),
            Term::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n:.1}")
                }
            }
            Term::Gap(w) => wh_word(*w).into(),
            Term::Prop(p) => {
                let c = self.clause(p, Mood::Decl);
                if self.casual() && self.rng.unit() < 0.6 {
                    c
                } else {
                    format!("that {c}")
                }
            }
        }
    }

    fn agr_of(&self, t: &Term) -> Agr {
        match t {
            Term::Ref(_) => self
                .act
                .ref_ent(t)
                .map(|e| self.agr(e))
                .unwrap_or(Agr::Third),
            _ => Agr::Third,
        }
    }

    fn be(&self, agr: Agr, tense: Tense) -> &'static str {
        match (tense, agr) {
            (Tense::Past, Agr::First | Agr::Third) => "was",
            (Tense::Past, _) => "were",
            (Tense::Future, _) => "will be",
            (_, Agr::First) => "am",
            (_, Agr::Third) => "is",
            _ => "are",
        }
    }

    fn neg_be(&self, agr: Agr, tense: Tense) -> String {
        let contract = self.voice.formality < 0.7;
        match (self.be(agr, tense), contract) {
            ("am", true) => "'m not".into(),
            ("am", false) => "am not".into(),
            ("will be", true) => "won't be".into(),
            ("will be", false) => "will not be".into(),
            (b, true) => format!("{b}n't"),
            (b, false) => format!("{b} not"),
        }
    }

    /// Joins a pronoun subject and a form of "be" the way casual speech does ("I'm", "she's").
    fn contract(&self, subj: &str, vg: &str) -> String {
        let pronoun = matches!(subj, "I" | "you" | "we" | "they" | "he" | "she" | "it");
        if self.voice.formality < 0.6 && pronoun {
            for (full, short) in [("am ", "'m "), ("are ", "'re "), ("is ", "'s ")] {
                if let Some(rest) = vg.strip_prefix(full) {
                    return format!("{subj}{short}{rest}");
                }
            }
            for (full, short) in [("am", "'m"), ("are", "'re"), ("is", "'s")] {
                if vg == full {
                    return format!("{subj}{short}");
                }
            }
        }
        format!("{subj} {vg}")
    }

    fn do_aux(&self, agr: Agr, tense: Tense) -> &'static str {
        match (tense, agr) {
            (Tense::Past, _) => "did",
            (Tense::Future, _) => "will",
            (_, Agr::Third) => "does",
            _ => "do",
        }
    }

    fn progressive(pred: &Predicate, tense: Tense) -> bool {
        tense == Tense::Present && !pred.stative && !pred.copula
    }

    /// Verb group for a declarative clause, without the subject.
    fn verb_group(&self, pred: &Predicate, agr: Agr, tense: Tense, neg: bool) -> String {
        let contract = self.voice.formality < 0.7;
        if pred.copula {
            return if neg {
                self.neg_be(agr, tense)
            } else {
                self.be(agr, tense).into()
            };
        }
        if Self::progressive(pred, tense) {
            let be = if neg {
                self.neg_be(agr, tense)
            } else {
                self.be(agr, tense).into()
            };
            return format!("{be} {}", pred.ing());
        }
        match (tense, neg) {
            (Tense::Future, false) if self.voice.formality < 0.3 => format!("gonna {}", pred.verb),
            (Tense::Future, false) => format!("will {}", pred.verb),
            (Tense::Future, true) if contract => format!("won't {}", pred.verb),
            (Tense::Future, true) => format!("will not {}", pred.verb),
            (Tense::Past, false) => pred.past(),
            (_, false) if agr == Agr::Third => pred.third(),
            (_, false) => pred.verb.clone(),
            (t, true) => {
                let aux = self.do_aux(agr, t);
                if contract {
                    format!("{aux}n't {}", pred.verb)
                } else {
                    format!("{aux} not {}", pred.verb)
                }
            }
        }
    }

    fn object(&mut self, pred: &Predicate, obj: &Option<Term>) -> String {
        let Some(o) = obj else { return String::new() };
        if matches!(o, Term::Gap(_)) {
            return String::new();
        }
        let o_text = self.term(o, Case::Obj);
        match &pred.prep {
            Some(p) if !matches!(o, Term::Prop(_)) => format!(" {p} {o_text}"),
            _ => format!(" {o_text}"),
        }
    }

    fn frame_prefix(&mut self, f: &Frame) -> String {
        match f {
            Frame::Real => String::new(),
            Frame::Work(t) => format!("in {}, ", self.term(t, Case::Obj)),
            Frame::Hypothetical => "what if ".into(),
            Frame::Dream(t) => {
                let who = self.term(t, Case::Poss);
                format!("in {who} dream, ")
            }
        }
    }

    /// Realises a proposition as a clause.
    pub fn clause(&mut self, p: &Prop, mood: Mood) -> String {
        let pred = predicate(self.sim, &p.pred).unwrap_or_else(|| Predicate {
            verb: p.pred.rsplit('/').next().unwrap_or("do").replace('_', " "),
            ..Default::default()
        });
        let prefix = self.frame_prefix(&p.frame);
        let agr = self.agr_of(&p.subj);
        let body = match (mood, p.gap()) {
            (Mood::Question, Some(w)) => self.wh_question(p, &pred, w, agr),
            (Mood::Question, None) => self.polar(p, &pred, agr),
            (Mood::Decl, _) => {
                let s = self.term(&p.subj, Case::Subj);
                let vg = self.verb_group(&pred, agr, p.tense, p.neg);
                let o = self.object(&pred, &p.obj);
                format!("{}{o}", self.contract(&s, &vg))
            }
        };
        format!("{prefix}{body}")
    }

    fn polar(&mut self, p: &Prop, pred: &Predicate, agr: Agr) -> String {
        let s = self.term(&p.subj, Case::Subj);
        let o = self.object(pred, &p.obj);
        let n = if p.neg { "n't" } else { "" };
        if pred.copula || Self::progressive(pred, p.tense) {
            let be = match self.be(agr, p.tense) {
                "will be" => {
                    let rest = if pred.copula {
                        "be".to_string()
                    } else {
                        format!("be {}", pred.ing())
                    };
                    return format!("will{} {s} {rest}{o}", if p.neg { " not" } else { "" });
                }
                "am" if p.neg => return format!("aren't {s}{}{o}", ing_part(pred)),
                b => b,
            };
            return format!("{be}{n} {s}{}{o}", ing_part(pred));
        }
        let aux = self.do_aux(agr, p.tense);
        format!("{aux}{n} {s} {}{o}", pred.verb)
    }

    fn wh_question(&mut self, p: &Prop, pred: &Predicate, w: Wh, agr: Agr) -> String {
        let word = wh_word(w);
        if matches!(p.subj, Term::Gap(_)) {
            let vg = self.verb_group(pred, Agr::Third, p.tense, p.neg);
            let o = self.object(pred, &p.obj);
            return format!("{word} {vg}{o}");
        }
        // The gap is the object, or sits inside a clausal object: "what did Sam say?"
        let s = self.term(&p.subj, Case::Subj);
        let prep = match (&pred.prep, w) {
            (Some(pr), Wh::Who | Wh::What) => format!(" {pr}"),
            _ => String::new(),
        };
        let n = if p.neg { "n't" } else { "" };
        if pred.copula {
            let be = self.be(agr, p.tense);
            return format!("{word} {be}{n} {s}");
        }
        if Self::progressive(pred, p.tense) {
            let be = self.be(agr, p.tense);
            return format!("{word} {be}{n} {s} {}{prep}", pred.ing());
        }
        let aux = self.do_aux(agr, p.tense);
        format!("{word} {aux}{n} {s} {}{prep}", pred.verb)
    }

    fn deed(&mut self) -> Option<String> {
        let d = self.act.deed.clone()?;
        let mut phrase = None;
        let sim = self.sim;
        sim.world.each_entity::<&ActionPhrase>(|_, ap| {
            if ap.action == d.action && phrase.is_none() {
                phrase = Some(ap.vp.clone());
            }
        });
        let mut vp = phrase.unwrap_or_else(|| {
            d.action
                .rsplit(':')
                .next()
                .unwrap_or("do it")
                .replace('_', " ")
        });
        for (i, t) in d.targets.iter().enumerate() {
            let e = self.act.refs.get(*t as usize).copied().unwrap_or(Ent::NONE);
            let np = self.np(e, Case::Obj);
            vp = vp.replace(&format!("{{t{i}}}"), &np);
        }
        Some(vp)
    }

    fn quality_word(&self) -> Option<Quality> {
        self.act
            .quality
            .as_deref()
            .and_then(|q| quality(self.sim, q))
    }

    /// The expression the act uses, or the speaker's habitual one for its reaction.
    pub fn expression_form(&mut self) -> Option<String> {
        if let Some(e) = self.act.expr {
            return expression(self.sim, e).map(|x| x.form);
        }
        None
    }

    fn laugh(&mut self) -> String {
        let want = self.act.intensity;
        let mut best: Option<(f32, String)> = None;
        for u in &self.voice.uses {
            if let Some(x) = reaction_expression(self.sim, u.expr, Reaction::Laugh) {
                let score = u.w - (x.intensity - want).abs();
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((score, x.form));
                }
            }
        }
        best.map(|(_, f)| f).unwrap_or_else(|| {
            if want > 0.7 {
                "hahaha".into()
            } else {
                "haha".into()
            }
        })
    }

    fn intensifier(&mut self) -> String {
        let r = self.rng.unit() as f32;
        if self.voice.profanity > 0.5 && r < self.voice.profanity * 0.5 {
            "fucking".into()
        } else if self.voice.formality > 0.7 {
            "very".into()
        } else if self.voice.formality < 0.3 && r < 0.5 {
            "so".into()
        } else {
            "really".into()
        }
    }

    fn hedge(&mut self) -> String {
        let opts: &[&str] = if self.voice.formality > 0.6 {
            &["perhaps", "I think", "I suppose"]
        } else if self.voice.lowercase > 0.5 {
            &["kinda", "lowkey", "idk,", "i think"]
        } else {
            &["maybe", "I think", "kind of"]
        };
        self.rng.pick(opts).copied().unwrap_or("maybe").to_string()
    }

    fn slot(&mut self, name: &str) -> Option<String> {
        let act = self.act;
        match name {
            "to" => {
                let e = *act.to.first()?;
                self.namer.name_for(self.sim, act.speaker, e)
            }
            "p" => act.prop.clone().map(|p| self.clause(&p, Mood::Decl)),
            "q" => act.prop.clone().map(|p| self.clause(&p, Mood::Question)),
            "adj" => self.quality_word().map(|q| q.word),
            "noun" => self.quality_word().and_then(|q| q.noun),
            "subj" => {
                let e = act.quality_subject()?;
                Some(self.np(e, Case::Subj))
            }
            "obj" => {
                let e = act.quality_subject()?;
                Some(self.np(e, Case::Obj))
            }
            "is" => {
                let e = act.quality_subject()?;
                Some(self.be(self.agr(e), Tense::Present).into())
            }
            "topic" => {
                let e = *act.topics().first()?;
                Some(self.np(e, Case::Obj))
            }
            "x" => self.expression_form(),
            "item" => {
                let e = act.item?;
                Some(if act.force == Force::Quote {
                    crate::culture::quoted_form(self.sim, e, act.line)
                } else {
                    crate::culture::named_form(self.sim, e)
                })
            }
            "deed" => self.deed(),
            "myname" => {
                if !act.topics().contains(&act.speaker) {
                    return None;
                }
                act.speaker
                    .view(&self.sim.world)
                    .try_cloned::<&life::PersonName>()
                    .map(|n| n.given)
            }
            "laugh" => Some(self.laugh()),
            "intens" => Some(self.intensifier()),
            "hedge" => Some(self.hedge()),
            _ => None,
        }
    }
}

fn ing_part(pred: &Predicate) -> String {
    if pred.copula {
        String::new()
    } else {
        format!(" {}", pred.ing())
    }
}

fn wh_word(w: Wh) -> &'static str {
    match w {
        Wh::Who => "who",
        Wh::What => "what",
        Wh::Where => "where",
        Wh::When => "when",
        Wh::Why => "why",
        Wh::How => "how",
    }
}

// ----- templates ------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Lit(String),
    Slot(String, bool),
    Choice(Vec<Vec<Node>>),
    Opt(Vec<Node>),
}

fn parse_template(s: &str) -> Result<Vec<Node>, String> {
    fn seq(cs: &[char], i: &mut usize, close: Option<char>) -> Result<Vec<Vec<Node>>, String> {
        let mut alts = vec![Vec::new()];
        let mut lit = String::new();
        let flush = |lit: &mut String, alts: &mut Vec<Vec<Node>>| {
            if !lit.is_empty() {
                alts.last_mut()
                    .unwrap()
                    .push(Node::Lit(std::mem::take(lit)));
            }
        };
        while *i < cs.len() {
            let c = cs[*i];
            *i += 1;
            match c {
                '{' => {
                    flush(&mut lit, &mut alts);
                    let start = *i;
                    while *i < cs.len() && cs[*i] != '}' {
                        *i += 1;
                    }
                    if *i >= cs.len() {
                        return Err("unclosed {".into());
                    }
                    let name: String = cs[start..*i].iter().collect();
                    *i += 1;
                    let (name, opt) = match name.strip_suffix('?') {
                        Some(n) => (n.to_string(), true),
                        None => (name, false),
                    };
                    alts.last_mut().unwrap().push(Node::Slot(name, opt));
                }
                '[' => {
                    flush(&mut lit, &mut alts);
                    let inner = seq(cs, i, Some(']'))?;
                    alts.last_mut().unwrap().push(Node::Choice(inner));
                }
                '(' => {
                    flush(&mut lit, &mut alts);
                    let mut inner = seq(cs, i, Some(')'))?;
                    let first = inner.swap_remove(0);
                    alts.last_mut().unwrap().push(Node::Opt(first));
                }
                '|' if close.is_some() => {
                    flush(&mut lit, &mut alts);
                    alts.push(Vec::new());
                }
                c if Some(c) == close => {
                    flush(&mut lit, &mut alts);
                    return Ok(alts);
                }
                c => lit.push(c),
            }
        }
        if close.is_some() {
            return Err(format!("unclosed {:?}", close));
        }
        flush(&mut lit, &mut alts);
        Ok(alts)
    }
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut alts = seq(&chars, &mut i, None)?;
    Ok(alts.swap_remove(0))
}

/// Checks a template's syntax. Used when phrasings load.
pub fn check_template(s: &str) -> Result<(), String> {
    parse_template(s).map(|_| ())
}

fn expand(nodes: &[Node], r: &mut Realiser, out: &mut String) -> bool {
    for n in nodes {
        match n {
            Node::Lit(s) => out.push_str(s),
            Node::Slot(name, opt) => {
                let take = !*opt || {
                    let p = match name.as_str() {
                        "to" => r.voice.vocative,
                        "hedge" => r.voice.hedging,
                        "intens" => r.voice.exclaim * 0.8 + r.act.intensity * 0.4,
                        _ => 0.5 + r.voice.verbosity * 0.3,
                    };
                    r.rng.unit() < p as f64
                };
                if take {
                    match r.slot(name) {
                        Some(v) => out.push_str(&v),
                        None if *opt => {}
                        None => return false,
                    }
                }
            }
            Node::Choice(alts) => {
                let i = r.rng.below(alts.len() as u64) as usize;
                if !expand(&alts[i], r, out) {
                    return false;
                }
            }
            Node::Opt(inner) => {
                if r.rng.unit() < 0.3 + r.voice.verbosity as f64 * 0.5 {
                    let mut tmp = String::new();
                    if expand(inner, r, &mut tmp) {
                        out.push_str(&tmp);
                    }
                }
            }
        }
    }
    true
}

fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        if c == ' ' {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            if matches!(c, ',' | '.' | '?' | '!') && out.ends_with(' ') {
                out.pop();
            }
            out.push(c);
            prev_space = false;
        }
    }
    let t = out.trim().trim_start_matches(',').trim();
    t.replace(",,", ",").replace(" ,", ",")
}

fn capitalise(s: &str) -> String {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) => c.to_uppercase().collect::<String>() + cs.as_str(),
        None => String::new(),
    }
}

fn form_fits(f: &Form, act: &Act, formality: f32) -> bool {
    let key_ok = f.keys.is_empty() || f.keys.contains(&act.key);
    let act_ok = f.acts.is_empty() || f.acts.contains(&act.def);
    let has_content =
        act.prop.is_some() || act.quality.is_some() || act.item.is_some() || act.expr.is_some();
    let content_ok = f.content.is_none_or(|want| want == has_content)
        && f.reply.is_none_or(|want| want == act.re.is_some());
    let polar_ok = match (f.polar, act.prop.as_ref()) {
        (None, _) => true,
        (Some(want), Some(p)) => want == p.gap().is_none(),
        (Some(_), None) => false,
    };
    key_ok
        && act_ok
        && content_ok
        && polar_ok
        && formality >= f.formal[0] - 0.15
        && formality <= f.formal[1] + 0.15
        && act.cue >= f.cue[0]
        && act.cue <= f.cue[1]
}

/// Wording for an act, in the speaker's voice. `seed` makes it repeatable.
pub fn word(
    sim: &Sim,
    act: &Act,
    voice: &Voice,
    recent: &[Ent],
    namer: &dyn Namer,
    seed: u64,
) -> String {
    let mut r = Realiser {
        sim,
        act,
        voice,
        recent,
        namer,
        rng: Rng::keyed(seed, &[0x0057_04D5]),
    };
    if act.force == Force::Silence {
        return "...".into();
    }
    let mut forms: Vec<Form> = Vec::new();
    sim.world.each_entity::<&Phrasing>(|_, ph| {
        if ph.force == act.force {
            forms.extend(
                ph.forms
                    .iter()
                    .filter(|f| form_fits(f, act, voice.formality))
                    .cloned(),
            );
        }
    });
    // Forms written for this act come first, then those for this key; generic ones, with the key's cues
    // added, if none of those can be filled.
    let (for_act, rest): (Vec<Form>, Vec<Form>) =
        forms.into_iter().partition(|f| !f.acts.is_empty());
    let (specific, generic): (Vec<Form>, Vec<Form>) =
        rest.into_iter().partition(|f| !f.keys.is_empty());
    let mut text = None;
    let mut marked = false;
    for (is_specific, mut pool) in [(false, for_act), (true, specific), (false, generic)] {
        if text.is_some() {
            break;
        }
        marked = is_specific;
        while !pool.is_empty() {
            let total: f32 = pool.iter().map(|f| f.w.max(0.0)).sum();
            let mut x = r.rng.unit() as f32 * total.max(f32::MIN_POSITIVE);
            let mut pick = 0;
            for (i, f) in pool.iter().enumerate() {
                x -= f.w.max(0.0);
                if x <= 0.0 {
                    pick = i;
                    break;
                }
            }
            let f = pool.swap_remove(pick);
            let Ok(nodes) = parse_template(&f.t) else {
                continue;
            };
            let mut out = String::new();
            if expand(&nodes, &mut r, &mut out) {
                text = Some(out);
                break;
            }
        }
    }
    let mut text = match text {
        Some(t) => t,
        None => {
            marked = false;
            fallback(&mut r)
        }
    };
    if !marked {
        text = add_key_cues(&mut r, text);
    }
    finish(&mut r, text)
}

fn fallback(r: &mut Realiser) -> String {
    if let Some(x) = r.expression_form() {
        return x;
    }
    if let Some(p) = r.act.prop.clone() {
        let mood = if r.act.force == Force::Ask {
            Mood::Question
        } else {
            Mood::Decl
        };
        return r.clause(&p, mood);
    }
    match r.act.force {
        Force::React => r.laugh(),
        Force::Backchannel => "mhm".into(),
        Force::Greet | Force::Call => "hey".into(),
        Force::Farewell => "bye".into(),
        _ => "...".into(),
    }
}

/// Audible markers of a non-literal key, scaled by how strongly the speaker marks it.
fn add_key_cues(r: &mut Realiser, text: String) -> String {
    let act = r.act;
    let c = act.cue as f64;
    match act.key {
        Key::Playful if r.rng.unit() < c * 0.8 => {
            let tag = if r.voice.lowercase > 0.5 {
                r.laugh()
            } else if r.rng.unit() < 0.5 {
                ";)".into()
            } else {
                r.laugh()
            };
            format!("{text} {tag}")
        }
        Key::Sarcastic if c > 0.6 => {
            let lead = r
                .rng
                .pick(&["oh ", "wow, ", "oh sure, ", "yeah, "])
                .copied()
                .unwrap_or("oh ");
            format!("{lead}{text}")
        }
        Key::Flirty if r.rng.unit() < c * 0.6 => format!("{text} ;)"),
        Key::Angry if c > 0.5 => text.to_uppercase(),
        _ => text,
    }
}

fn finish(r: &mut Realiser, text: String) -> String {
    let mut s = tidy(&text);
    if s.is_empty() {
        return "...".into();
    }
    let v = r.voice;
    let takes_filler = matches!(
        r.act.force,
        Force::Assert
            | Force::Ask
            | Force::Complain
            | Force::Joke
            | Force::Disagree
            | Force::Recommend
    );
    if takes_filler && !v.fillers.is_empty() && r.rng.unit() < (v.verbosity as f64) * 0.25 {
        let f = r.rng.pick(&v.fillers).cloned().unwrap_or_default();
        s = format!("{f} {s}");
    }
    let question = r.act.force == Force::Ask
        || (r.act.force == Force::Request || r.act.force == Force::Propose) && s.contains('?');
    let lower = r.rng.unit() < v.lowercase as f64;
    let ends = s.ends_with(['.', '!', '?', ')', '"', '*']);
    if !ends {
        if question {
            s.push('?');
        } else if !lower {
            let excl = (v.exclaim + r.act.intensity * 0.5) as f64;
            s.push(if r.rng.unit() < excl * 0.6 { '!' } else { '.' });
        }
    }
    if lower {
        s = s.to_lowercase();
        if s.ends_with('.') {
            s.pop();
        }
    } else {
        s = capitalise(&s);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_parse() {
        let n = parse_template("[hi|hey] {to?}(, how are you)").unwrap();
        assert_eq!(n.len(), 4);
        assert!(parse_template("[a|b").is_err());
        assert!(parse_template("{x").is_err());
    }

    #[test]
    fn morphology() {
        let p = |v: &str| Predicate {
            verb: v.into(),
            ..Default::default()
        };
        assert_eq!(p("like").third(), "likes");
        assert_eq!(p("watch").third(), "watches");
        assert_eq!(p("cry").third(), "cries");
        assert_eq!(p("play").third(), "plays");
        assert_eq!(p("like").past(), "liked");
        assert_eq!(p("cry").past(), "cried");
        assert_eq!(p("make").ing(), "making");
        assert_eq!(p("lie").ing(), "lying");
        assert_eq!(p("see").ing(), "seeing");
    }

    #[test]
    fn tidy_spacing() {
        assert_eq!(tidy("  hi ,  you  ."), "hi, you.");
    }
}
