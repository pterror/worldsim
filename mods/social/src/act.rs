//! The act space: what a speech act is, as data.
//!
//! An utterance is a `base:speak` request whose `params.act` names a speech act def. Social reads every
//! [`Uttered`] as an [`Act`]: a force (what the act does), a key (the manner the speaker means it in), how
//! strongly that key is marked in delivery, and content. Content is composed from what the speaker can
//! think about: propositions about any item in any frame, qualities, expressions, cultural items, works,
//! deeds, and earlier utterances. Nothing in the act space forbids saying anything; only malformed acts
//! are refused.
//!
//! Entities never appear in params. Every entity the act involves is in the request's `refs` (the
//! `Uttered::about` list), and content points at them by index (`{"ref": 0}`), so the minor/adult
//! invariant sees them.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use worldsim_base::Refusal;
use worldsim_base::builtin::{SpeechAct, Uttered};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};

/// What an act does.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Force {
    #[default]
    Assert,
    Greet,
    Farewell,
    /// A polar question, or a wh-question when the proposition has a gap.
    Ask,
    /// Asks the addressee to do something (`deed`).
    Request,
    /// Suggests doing something together (`deed`).
    Propose,
    Offer,
    Promise,
    Threaten,
    Accept,
    Refuse,
    Agree,
    Disagree,
    Thank,
    Apologize,
    Compliment,
    Insult,
    Joke,
    /// A reaction to something said or done: laughing, groaning, gasping. Usually an expression ("lmao").
    React,
    /// Keeping the floor going without taking it: "mhm", "yeah", "right".
    Backchannel,
    Exclaim,
    Comfort,
    Complain,
    Recommend,
    /// Uses a cultural item: a line from a work, a meme, an in-joke.
    Quote,
    /// Calls for someone's attention.
    Call,
    /// Saying nothing, on purpose, where something was expected.
    Silence,
    /// A sexual proposal.
    Proposition,
}

impl Force {
    pub const ALL: [Force; 28] = [
        Force::Assert,
        Force::Greet,
        Force::Farewell,
        Force::Ask,
        Force::Request,
        Force::Propose,
        Force::Offer,
        Force::Promise,
        Force::Threaten,
        Force::Accept,
        Force::Refuse,
        Force::Agree,
        Force::Disagree,
        Force::Thank,
        Force::Apologize,
        Force::Compliment,
        Force::Insult,
        Force::Joke,
        Force::React,
        Force::Backchannel,
        Force::Exclaim,
        Force::Comfort,
        Force::Complain,
        Force::Recommend,
        Force::Quote,
        Force::Call,
        Force::Silence,
        Force::Proposition,
    ];

    /// Whether the act normally expects a reply from its addressee.
    pub fn expects_reply(self) -> bool {
        matches!(
            self,
            Force::Ask
                | Force::Request
                | Force::Propose
                | Force::Offer
                | Force::Greet
                | Force::Proposition
                | Force::Call
                | Force::Apologize
        )
    }

    /// How positive the act is towards its addressee taken at face value, -1..1.
    pub fn face_warmth(self) -> f32 {
        match self {
            Force::Compliment | Force::Thank | Force::Comfort => 0.7,
            Force::Greet | Force::Offer | Force::Promise | Force::Apologize => 0.4,
            Force::Agree | Force::Accept | Force::Propose | Force::Recommend => 0.3,
            Force::Joke | Force::React | Force::Backchannel | Force::Quote => 0.2,
            Force::Insult | Force::Threaten => -0.8,
            Force::Refuse | Force::Disagree | Force::Complain => -0.2,
            Force::Silence => -0.1,
            _ => 0.0,
        }
    }
}

/// The manner an act is meant in. The speaker's key is part of the act; listeners only see its cues.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    #[default]
    Sincere,
    /// Joking, teasing: not meant literally, and not meant to hurt.
    Playful,
    /// Meaning the opposite of what is said.
    Sarcastic,
    Flirty,
    /// Laughing at someone: meant to hurt or belittle.
    Mocking,
    Tender,
    Angry,
}

impl Key {
    pub const ALL: [Key; 7] = [
        Key::Sincere,
        Key::Playful,
        Key::Sarcastic,
        Key::Flirty,
        Key::Mocking,
        Key::Tender,
        Key::Angry,
    ];

    /// Whether what is said is meant literally under this key.
    pub fn literal(self) -> bool {
        matches!(self, Key::Sincere | Key::Tender | Key::Angry | Key::Flirty)
    }

    /// How friendly the key is towards the addressee, -1..1.
    pub fn warmth(self) -> f32 {
        match self {
            Key::Sincere => 0.0,
            Key::Playful => 0.35,
            Key::Sarcastic => -0.15,
            Key::Flirty => 0.6,
            Key::Mocking => -0.7,
            Key::Tender => 0.8,
            Key::Angry => -0.6,
        }
    }

    /// The cue strength a speaker gives by default: how audible the key is in delivery.
    pub fn default_cue(self) -> f32 {
        match self {
            Key::Sincere => 0.5,
            Key::Playful => 0.6,
            Key::Sarcastic => 0.45,
            Key::Flirty => 0.5,
            Key::Mocking => 0.6,
            Key::Tender => 0.6,
            Key::Angry => 0.75,
        }
    }
}

/// Act defs carry this: the force the act has and any key or deceit it implies. Base's own speech acts are
/// patched with it in social's data, so every speech act from any mod is read the same way.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ActForce {
    pub force: Force,
    #[serde(default)]
    pub key: Option<Key>,
    #[serde(default)]
    pub deceive: bool,
    /// What the act must have to be said at all, any one of these: a question something asked, a joke
    /// something to joke about, an acceptance something to accept. Empty when it stands on its own (a
    /// greeting).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<Content>,
    /// What the speaker is told when it has none of them ("Ask what?").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub missing: String,
}

/// A part of an act's content, for what an act needs ([`ActForce::needs`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    /// Something it is about: any of the request's refs.
    About,
    Prop,
    Quality,
    Expr,
    Item,
    /// An earlier utterance it answers.
    Re,
    Deed,
}

impl Content {
    fn present(self, a: &Act) -> bool {
        match self {
            Content::About => !a.refs.is_empty(),
            Content::Prop => a.prop.is_some(),
            Content::Quality => a.quality.is_some(),
            Content::Expr => a.expr.is_some(),
            Content::Item => a.item.is_some(),
            Content::Re => a.re.is_some(),
            Content::Deed => a.deed.is_some(),
        }
    }
}

/// When a proposition holds, relative to the moment it is said.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tense {
    Past,
    #[default]
    Present,
    Future,
    /// Holds in general ("Sam likes jazz").
    Habitual,
}

/// A term in a proposition.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Term {
    /// The entity at this index of the act's refs.
    Ref(u8),
    /// A word from social's vocabulary: a quality (`social:adj/smart`) or a kind of thing.
    Lex(String),
    Num(f64),
    /// The open slot of a wh-question: "who", "what", "where", "when", "why", "how".
    Gap(Wh),
    /// A proposition used as a term, for nesting ("I think that ...", "Sam said that ...").
    Prop(Box<Prop>),
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Wh {
    Who,
    What,
    Where,
    When,
    Why,
    How,
}

/// Where a proposition holds. Beliefs and claims nest through predicates (`think`, `say`) whose object is
/// a proposition; the frame here is where the innermost statement holds.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    #[default]
    Real,
    /// Inside a work's fiction; the term is the work.
    Work(Term),
    Hypothetical,
    /// Inside someone's dream; the term is the dreamer.
    Dream(Term),
}

// Frames without a term are accepted as a bare name ("real") or with any value ({"real": true}), the
// shape a composed `one_of` param gives them.
impl<'de> Deserialize<'de> for Frame {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::IgnoredAny;
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tagged {
            Real(IgnoredAny),
            Work(Term),
            Hypothetical(IgnoredAny),
            Dream(Term),
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Name(String),
            Tagged(Tagged),
        }
        match Raw::deserialize(d)? {
            Raw::Name(n) => match n.as_str() {
                "real" => Ok(Frame::Real),
                "hypothetical" => Ok(Frame::Hypothetical),
                other => Err(serde::de::Error::custom(format!("unknown frame {other:?}"))),
            },
            Raw::Tagged(Tagged::Real(_)) => Ok(Frame::Real),
            Raw::Tagged(Tagged::Hypothetical(_)) => Ok(Frame::Hypothetical),
            Raw::Tagged(Tagged::Work(t)) => Ok(Frame::Work(t)),
            Raw::Tagged(Tagged::Dream(t)) => Ok(Frame::Dream(t)),
        }
    }
}

/// A statement relating items: `subj pred obj`, in a frame, at a time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Prop {
    /// Def id of a predicate (`social:pred/go`).
    pub pred: String,
    pub subj: Term,
    #[serde(default)]
    pub obj: Option<Term>,
    #[serde(default)]
    pub neg: bool,
    #[serde(default)]
    pub tense: Tense,
    #[serde(default)]
    pub frame: Frame,
}

impl Prop {
    pub fn new(pred: &str, subj: Term, obj: Option<Term>) -> Self {
        Prop {
            pred: pred.to_string(),
            subj,
            obj,
            neg: false,
            tense: Tense::Present,
            frame: Frame::Real,
        }
    }
    pub fn tense(mut self, t: Tense) -> Self {
        self.tense = t;
        self
    }
    pub fn negated(mut self, neg: bool) -> Self {
        self.neg = neg;
        self
    }
    pub fn gap(&self) -> Option<Wh> {
        match (&self.subj, &self.obj) {
            (Term::Gap(w), _) | (_, Some(Term::Gap(w))) => Some(*w),
            (_, Some(Term::Prop(p))) => p.gap(),
            _ => None,
        }
    }
    /// Indices of refs this proposition mentions, outermost first.
    pub fn refs(&self, out: &mut Vec<u8>) {
        let term = |t: &Term, out: &mut Vec<u8>| match t {
            Term::Ref(i) => out.push(*i),
            Term::Prop(p) => p.refs(out),
            _ => {}
        };
        term(&self.subj, out);
        if let Some(o) = &self.obj {
            term(o, out);
        }
        match &self.frame {
            Frame::Work(t) | Frame::Dream(t) => term(t, out),
            _ => {}
        }
    }
    pub fn lexemes(&self, out: &mut Vec<String>) {
        out.push(self.pred.clone());
        for t in [Some(&self.subj), self.obj.as_ref()].into_iter().flatten() {
            match t {
                Term::Lex(l) => out.push(l.clone()),
                Term::Prop(p) => p.lexemes(out),
                _ => {}
            }
        }
    }
}

/// Something asked for or proposed: an action request whose entities are refs of the act.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Deed {
    pub action: String,
    /// The way of doing it, for an operation things afford ([`worldsim_base::agency::ActionRequest::how`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    #[serde(default)]
    pub targets: Vec<u8>,
    #[serde(default)]
    pub params: Value,
}

impl Deed {
    /// The deed as a request, its targets taken from the act's `refs`.
    pub fn request(&self, refs: &[Ent]) -> worldsim_base::agency::ActionRequest {
        worldsim_base::agency::ActionRequest {
            action: self.action.clone(),
            how: self.how.clone(),
            targets: self
                .targets
                .iter()
                .filter_map(|t| refs.get(*t as usize).copied())
                .collect(),
            refs: Vec::new(),
            params: self.params.clone(),
        }
    }
    /// What it is, as requests are matched on ([`worldsim_base::agency::ActionRequest::kind`]).
    pub fn kind(&self) -> &str {
        self.how.as_deref().unwrap_or(&self.action)
    }
}

/// The act's content and manner, as written in `params`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ActParams {
    #[serde(default)]
    pub key: Option<Key>,
    /// How strongly the key is marked in delivery, 0 (deadpan) to 1 (unmistakable).
    #[serde(default)]
    pub cue: Option<f32>,
    /// 0..1; how much the speaker puts into it (a chuckle or a howl, a mild or a crushing insult).
    #[serde(default)]
    pub intensity: Option<f32>,
    /// The speaker does not believe what they assert.
    #[serde(default)]
    pub deceive: bool,
    /// Told in confidence.
    #[serde(default)]
    pub confide: bool,
    #[serde(default)]
    pub prop: Option<Prop>,
    /// A quality (`social:adj/...`) said of the first ref, or of the addressee when there are no refs.
    #[serde(default)]
    pub quality: Option<String>,
    /// Ref index of an expression the speaker uses ("lmao").
    #[serde(default)]
    pub expr: Option<u8>,
    /// Ref index of a cultural item quoted or recommended.
    #[serde(default)]
    pub item: Option<u8>,
    /// Which quotable line of the item, for a work.
    #[serde(default)]
    pub line: Option<u16>,
    /// The utterance this one responds to.
    #[serde(default)]
    pub re: Option<u64>,
    /// Whether the response is explicitly tied to `re` (quoting it, naming it), rather than left to context.
    #[serde(default)]
    pub re_marked: bool,
    #[serde(default)]
    pub deed: Option<Deed>,
}

/// An act as social reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub def: String,
    pub force: Force,
    pub key: Key,
    pub cue: f32,
    pub intensity: f32,
    pub deceive: bool,
    pub confide: bool,
    pub prop: Option<Prop>,
    pub quality: Option<String>,
    pub expr: Option<Ent>,
    pub item: Option<Ent>,
    pub line: Option<u16>,
    pub re: Option<u64>,
    pub re_marked: bool,
    pub deed: Option<Deed>,
    pub speaker: Ent,
    pub to: Vec<Ent>,
    pub refs: Vec<Ent>,
    pub place: Option<Ent>,
    pub at: Time,
}

impl Act {
    pub fn ref_ent(&self, t: &Term) -> Option<Ent> {
        match t {
            Term::Ref(i) => self.refs.get(*i as usize).copied(),
            _ => None,
        }
    }

    /// Entities the content is about: refs other than the expression and quoted item, or the addressees.
    pub fn topics(&self) -> Vec<Ent> {
        let mut out = Vec::new();
        if let Some(p) = &self.prop {
            let mut idx = Vec::new();
            p.refs(&mut idx);
            out.extend(
                idx.into_iter()
                    .filter_map(|i| self.refs.get(i as usize).copied()),
            );
        }
        for (i, r) in self.refs.iter().enumerate() {
            let i = i as u8;
            if Some(i) != self_index(self.expr, &self.refs)
                && Some(i) != self_index(self.item, &self.refs)
                && !out.contains(r)
            {
                out.push(*r);
            }
        }
        out
    }

    /// Who a quality, compliment or insult is about: the first topic, or the addressee.
    pub fn quality_subject(&self) -> Option<Ent> {
        self.topics().first().copied().or(self.to.first().copied())
    }
}

fn self_index(e: Option<Ent>, refs: &[Ent]) -> Option<u8> {
    e.and_then(|e| refs.iter().position(|r| *r == e).map(|i| i as u8))
}

/// The force and implied key of a speech act def, or why it is not one social can read.
pub fn act_force(sim: &Sim, def: &str) -> Result<ActForce, Refusal> {
    let e = sim
        .def(def)
        .ok_or_else(|| Refusal::new("base:unknown_speech_act", def))?;
    let v = e.view(&sim.world);
    if !v.has(SpeechAct::id()) {
        return Err(Refusal::new("base:unknown_speech_act", def));
    }
    Ok(v.try_cloned::<&ActForce>().unwrap_or_default())
}

fn check_term(sim: &Sim, t: &Term, nrefs: usize, depth: u32) -> Result<(), Refusal> {
    match t {
        Term::Ref(i) if *i as usize >= nrefs => Err(Refusal::new(
            "social:bad_ref",
            format!("ref {i} of {nrefs}"),
        )),
        Term::Lex(l) if sim.def(l).is_none() => Err(Refusal::new("social:unknown_word", l.clone())),
        Term::Num(n) if !n.is_finite() => Err(Refusal::new("social:bad_number", n.to_string())),
        Term::Prop(p) => check_prop(sim, p, nrefs, depth + 1),
        _ => Ok(()),
    }
}

fn check_prop(sim: &Sim, p: &Prop, nrefs: usize, depth: u32) -> Result<(), Refusal> {
    if depth > 6 {
        return Err(Refusal::new(
            "social:too_deep",
            "propositions nest at most 6 deep",
        ));
    }
    let pred = sim
        .def(&p.pred)
        .ok_or_else(|| Refusal::new("social:unknown_predicate", p.pred.clone()))?;
    if !pred.view(&sim.world).has(crate::word::Predicate::id()) {
        return Err(Refusal::new("social:unknown_predicate", p.pred.clone()));
    }
    check_term(sim, &p.subj, nrefs, depth)?;
    if let Some(o) = &p.obj {
        check_term(sim, o, nrefs, depth)?;
    }
    match &p.frame {
        Frame::Work(t) | Frame::Dream(t) => check_term(sim, t, nrefs, depth),
        _ => Ok(()),
    }
}

/// Parses an act from a speech request's parts. Refuses malformed content; never refuses what is said.
pub fn parse(
    sim: &Sim,
    speaker: Ent,
    def: &str,
    to: &[Ent],
    refs: &[Ent],
    params: &Value,
) -> Result<Act, Refusal> {
    let af = act_force(sim, def)?;
    let p: ActParams = if params.is_object() {
        serde_json::from_value(params.clone())
            .map_err(|e| Refusal::new("social:bad_act", e.to_string()))?
    } else {
        ActParams::default()
    };
    let n = refs.len();
    let idx = |i: Option<u8>| -> Result<Option<Ent>, Refusal> {
        match i {
            None => Ok(None),
            Some(i) if (i as usize) < n => Ok(Some(refs[i as usize])),
            Some(i) => Err(Refusal::new("social:bad_ref", format!("ref {i} of {n}"))),
        }
    };
    if let Some(prop) = &p.prop {
        check_prop(sim, prop, n, 0)?;
    }
    if let Some(q) = &p.quality
        && sim
            .def(q)
            .is_none_or(|e| !e.view(&sim.world).has(crate::word::Quality::id()))
    {
        return Err(Refusal::new("social:unknown_word", q.clone()));
    }
    if let Some(d) = &p.deed
        && let Some(bad) = d.targets.iter().find(|i| **i as usize >= n)
    {
        return Err(Refusal::new("social:bad_ref", format!("deed target {bad}")));
    }
    for f in [p.cue, p.intensity].into_iter().flatten() {
        if !(0.0..=1.0).contains(&f) {
            return Err(Refusal::new("social:bad_act", "cue and intensity are 0..1"));
        }
    }
    let key = p.key.or(af.key).unwrap_or_default();
    let act = Act {
        def: def.to_string(),
        force: af.force,
        key,
        cue: p.cue.unwrap_or(key.default_cue()),
        intensity: p.intensity.unwrap_or(0.5),
        deceive: p.deceive || af.deceive,
        confide: p.confide,
        expr: idx(p.expr)?,
        item: idx(p.item)?,
        line: p.line,
        prop: p.prop,
        quality: p.quality,
        re: p.re,
        re_marked: p.re_marked,
        deed: p.deed,
        speaker,
        to: to.to_vec(),
        refs: refs.to_vec(),
        place: None,
        at: Time::default(),
    };
    if !af.needs.is_empty() && !af.needs.iter().any(|c| c.present(&act)) {
        return Err(Refusal::new("social:needs_content", def).say(af.missing.clone()));
    }
    Ok(act)
}

pub fn from_uttered(sim: &Sim, u: &Uttered) -> Result<Act, Refusal> {
    let mut a = parse(sim, u.speaker, &u.act, &u.to, &u.about, &u.params)?;
    a.place = u.place;
    a.at = u.at;
    Ok(a)
}

/// Whether the content makes the act sexual: a flirty key, a proposition, or sexual words.
pub fn is_sexual(sim: &Sim, act: &Act) -> bool {
    if act.key == Key::Flirty || act.force == Force::Proposition {
        return true;
    }
    let mut words = Vec::new();
    if let Some(p) = &act.prop {
        p.lexemes(&mut words);
    }
    words.extend(act.quality.clone());
    words.iter().any(|w| crate::word::is_sexual_word(sim, w))
}

/// A builder for acts, used by NPC behaviour and tests to compose requests.
#[derive(Clone, Debug, Default)]
pub struct Compose {
    pub act: String,
    pub to: Vec<Ent>,
    pub refs: Vec<Ent>,
    pub params: ActParams,
}

impl Compose {
    pub fn new(act: &str) -> Self {
        Compose {
            act: act.to_string(),
            ..Default::default()
        }
    }
    pub fn to(mut self, e: Ent) -> Self {
        self.to.push(e);
        self
    }
    /// Adds an entity to the refs and returns its term.
    pub fn r(&mut self, e: Ent) -> Term {
        Term::Ref(self.idx(e))
    }
    pub fn idx(&mut self, e: Ent) -> u8 {
        match self.refs.iter().position(|r| *r == e) {
            Some(i) => i as u8,
            None => {
                self.refs.push(e);
                (self.refs.len() - 1) as u8
            }
        }
    }
    pub fn key(mut self, k: Key) -> Self {
        self.params.key = Some(k);
        self
    }
    pub fn cue(mut self, c: f32) -> Self {
        self.params.cue = Some(c.clamp(0.0, 1.0));
        self
    }
    pub fn intensity(mut self, i: f32) -> Self {
        self.params.intensity = Some(i.clamp(0.0, 1.0));
        self
    }
    pub fn prop(mut self, p: Prop) -> Self {
        self.params.prop = Some(p);
        self
    }
    pub fn quality(mut self, q: &str) -> Self {
        self.params.quality = Some(q.to_string());
        self
    }
    pub fn about(mut self, e: Ent) -> Self {
        self.idx(e);
        self
    }
    pub fn expr(mut self, e: Ent) -> Self {
        let i = self.idx(e);
        self.params.expr = Some(i);
        self
    }
    pub fn item(mut self, e: Ent) -> Self {
        let i = self.idx(e);
        self.params.item = Some(i);
        self
    }
    pub fn re(mut self, id: u64, marked: bool) -> Self {
        self.params.re = Some(id);
        self.params.re_marked = marked;
        self
    }
    pub fn deceive(mut self) -> Self {
        self.params.deceive = true;
        self
    }
    pub fn confide(mut self) -> Self {
        self.params.confide = true;
        self
    }
    pub fn deed(mut self, req: &worldsim_base::agency::ActionRequest) -> Self {
        let targets = req.targets.iter().map(|t| self.idx(*t)).collect();
        self.params.deed = Some(Deed {
            action: req.action.clone(),
            how: req.how.clone(),
            targets,
            params: req.params.clone(),
        });
        self
    }
    pub fn request(&self) -> worldsim_base::agency::ActionRequest {
        let mut params = serde_json::to_value(&self.params).unwrap_or(Value::Null);
        if let Value::Object(m) = &mut params {
            m.retain(|_, v| !(v.is_null() || *v == Value::Bool(false)));
            m.insert("act".into(), Value::String(self.act.clone()));
        }
        worldsim_base::agency::ActionRequest {
            action: "base:speak".into(),
            how: None,
            targets: self.to.clone(),
            refs: self.refs.clone(),
            params,
        }
    }
}

/// On an act def: what saying it does to the speaker's household's home, through the society area.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum HouseholdAct {
    /// The addressees may come in and stay a while.
    #[default]
    InviteIn,
    /// The addressees are to leave.
    AskToLeave,
    /// The addressees may move in.
    InviteToLive,
}
