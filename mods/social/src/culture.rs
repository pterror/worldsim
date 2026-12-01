//! Culture and media: works (books, songs, shows, films, games, memes, posts), the fictional characters in
//! them, expressions, in-jokes, and how all of them spread through people.
//!
//! A work's content is always both authored and generated. Data gives a work its authored part (title,
//! genre, some cast, beats, lines) and names a plot grammar; the rest is generated from a stream keyed by
//! the work, so the same work always has the same content. Works made at runtime (a post, an in-joke) are
//! generated from what their maker has in mind, through the same structures.
//!
//! Characters are entities with [`Character`] and `base:Born`, so the minor/adult invariant reaches them.
//! A sexual work must have an all-adult cast; one that does not is refused at load.
//!
//! Works reach people through copies ([`CopyOf`], a book on a shelf) and devices ([`Device`], a phone or a
//! TV), and through talk: recommending, quoting and spoiling. Expressions spread by being used: hearing a
//! word from people one is close to makes one start using it.

use crate::act::{Frame, Prop, Tense, Term};
use serde::{Deserialize, Serialize};
use worldsim_base::life::{Born, PersonName};
use worldsim_base::rng::Rng;
use worldsim_base::{Problem, WorldStart, calendar};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time};

#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    #[default]
    Book,
    Song,
    Show,
    Film,
    Game,
    Meme,
    Post,
    /// A private joke inside a group: a phrase pointing at a shared moment.
    InJoke,
}

impl Medium {
    /// Minutes one sitting takes, when the work does not say.
    pub fn default_minutes(self) -> f32 {
        match self {
            Medium::Book => 360.0,
            Medium::Song => 4.0,
            Medium::Show => 45.0,
            Medium::Film => 110.0,
            Medium::Game => 600.0,
            Medium::Meme => 0.2,
            Medium::Post => 0.5,
            Medium::InJoke => 0.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CastMember {
    pub given: String,
    #[serde(default)]
    pub family: String,
    pub born_year: i32,
    /// The role this character plays in the plot grammar ("lead", "rival", "love").
    pub role: String,
    #[serde(default)]
    pub pronouns: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BeatObj {
    Cast(u8),
    Lex(String),
}

/// A statement in the work's fiction.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Beat {
    pub pred: String,
    pub subj: u8,
    #[serde(default)]
    pub obj: Option<BeatObj>,
    /// How it feels to the audience, -1..1.
    #[serde(default)]
    pub valence: f32,
    /// A surprise; spoiling it takes the surprise away.
    #[serde(default)]
    pub twist: bool,
    /// Where in the work it happens, 0..1.
    #[serde(default)]
    pub at: f32,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Work {
    pub title: String,
    pub medium: Medium,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub minutes: Option<f32>,
    /// Craft, 0..1.
    #[serde(default = "half")]
    pub quality: f32,
    #[serde(default)]
    pub year: i32,
    #[serde(default)]
    pub sexual: bool,
    /// Known only inside a group: an in-joke, a private post.
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub cast: Vec<CastMember>,
    #[serde(default)]
    pub beats: Vec<Beat>,
    /// Quotable lines.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Plot grammar def to generate the rest of the content from.
    #[serde(default)]
    pub grammar: Option<String>,
    /// How many beats the work has in all, authored and generated.
    #[serde(default)]
    pub length: Option<u8>,
    /// How catchy it is: how readily people mention, quote and pass it on, 0..1.
    #[serde(default = "half")]
    pub virality: f32,
    #[serde(default)]
    pub derived_from: Option<Ent>,
    #[serde(default)]
    pub creators: Vec<Ent>,
    /// Character entities, one per cast member. Data may name existing ones for the first cast members;
    /// the rest are made when the work is completed.
    #[serde(default)]
    pub characters: Vec<Ent>,
    /// For posts and in-jokes: what it is about, outside the fiction.
    #[serde(default)]
    pub about: Vec<Ent>,
    /// For a post: the speech act it makes, as `base:speak` params (with `act`) whose refs are `about`.
    #[serde(default)]
    pub said: Option<serde_json::Value>,
    #[serde(default, with = "calendar::serde_time")]
    pub made: Time,
    #[serde(default)]
    pub completed: bool,
}

fn half() -> f32 {
    0.5
}

impl Work {
    pub fn minutes(&self) -> f32 {
        self.minutes.unwrap_or(self.medium.default_minutes())
    }
}

/// A character inside a work.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Character {
    pub work: Ent,
    pub role: String,
}

/// A physical copy of a work.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CopyOf {
    pub work: Ent,
}

/// Something that plays or shows works of these media (a phone, a TV, a radio).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub media: Vec<Medium>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BeatTemplate {
    pub pred: String,
    pub subj: String,
    #[serde(default)]
    pub obj: Option<String>,
    #[serde(default)]
    pub valence: f32,
    #[serde(default)]
    pub twist: f32,
    /// Roughly where in a plot it belongs, 0..1.
    #[serde(default)]
    pub at: f32,
}

/// How to generate a work's content for a genre.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PlotGrammar {
    pub roles: Vec<String>,
    pub beats: Vec<BeatTemplate>,
    /// Line templates: `{lead}`, `{rival}`… are the role's given name; `{noun}` an insult noun.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Range of cast birth years relative to the work's year, as ages.
    #[serde(default = "adult_ages")]
    pub ages: [i32; 2],
}

fn adult_ages() -> [i32; 2] {
    [20, 60]
}

/// A phrase coined inside a group from a moment they shared ("the goose").
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct InJoke {
    /// What happened, as it was said, for display.
    pub origin: String,
    pub group: Vec<Ent>,
    #[serde(with = "calendar::serde_time")]
    pub coined: Time,
}

/// How someone has taken in a work so far.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Progress {
    pub work: Ent,
    /// Minutes taken in.
    pub minutes: f32,
    /// Beats experienced.
    pub beats: u8,
    pub done: bool,
    /// How much they liked it so far, -1..1.
    pub liking: f32,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Media {
    pub progress: Vec<Progress>,
}

impl Media {
    pub fn get(&self, work: Ent) -> Option<&Progress> {
        self.progress.iter().find(|p| p.work == work)
    }
    pub fn entry(&mut self, work: Ent) -> &mut Progress {
        if let Some(i) = self.progress.iter().position(|p| p.work == work) {
            return &mut self.progress[i];
        }
        self.progress.push(Progress {
            work,
            minutes: 0.0,
            beats: 0,
            done: false,
            liking: 0.0,
        });
        self.progress.last_mut().unwrap()
    }
}

pub fn work(sim: &Sim, e: Ent) -> Option<Work> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Work>()
}

/// How a cultural item is quoted in speech: an expression's form, or a line of a work (the given one,
/// else its first), or its title when it has no lines.
pub fn quoted_form(sim: &Sim, e: Ent, line: Option<u16>) -> String {
    if let Some(x) = crate::word::expression(sim, e) {
        return x.form;
    }
    match work(sim, e) {
        Some(w) => {
            let l = line
                .and_then(|i| w.lines.get(i as usize))
                .or(w.lines.first());
            match l {
                Some(l) => format!("\"{l}\""),
                None => format!("\"{}\"", w.title),
            }
        }
        None => worldsim_base::life::display_name(sim, e),
    }
}

/// How a cultural item is named in speech: an expression's form, a work's title.
pub fn named_form(sim: &Sim, e: Ent) -> String {
    if let Some(x) = crate::word::expression(sim, e) {
        return x.form;
    }
    match work(sim, e) {
        Some(w) => w.title,
        None => worldsim_base::life::display_name(sim, e),
    }
}

/// A beat as a proposition in the work's frame, with the refs it needs.
pub fn beat_prop(w: &Work, work_ent: Ent, beat: &Beat) -> (Prop, Vec<Ent>) {
    let mut refs = vec![work_ent];
    let cast_ref = |i: u8, refs: &mut Vec<Ent>| -> Term {
        let e = w.characters.get(i as usize).copied().unwrap_or(Ent::NONE);
        match refs.iter().position(|r| *r == e) {
            Some(j) => Term::Ref(j as u8),
            None => {
                refs.push(e);
                Term::Ref((refs.len() - 1) as u8)
            }
        }
    };
    let subj = cast_ref(beat.subj, &mut refs);
    let obj = beat.obj.as_ref().map(|o| match o {
        BeatObj::Cast(i) => cast_ref(*i, &mut refs),
        BeatObj::Lex(l) => Term::Lex(l.clone()),
    });
    let mut p = Prop::new(&beat.pred, subj, obj).tense(Tense::Present);
    p.frame = Frame::Work(Term::Ref(0));
    (p, refs)
}

fn stable_key(sim: &Sim, e: Ent) -> u64 {
    match sim.defs.name_of(e) {
        Some(name) => crate::fnv(name.as_bytes()),
        None => e.0,
    }
}

/// Generates what a work's data leaves open and makes its characters. Deterministic per work.
pub fn complete_work(sim: &mut Sim, e: Ent) -> Result<(), String> {
    let Some(mut w) = work(sim, e) else {
        return Err("not a work".into());
    };
    if w.completed {
        return Ok(());
    }
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|s| s.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0x0C01_7E57, stable_key(sim, e)]);
    let grammar = w
        .grammar
        .as_deref()
        .and_then(|g| sim.def(g))
        .and_then(|g| g.view(&sim.world).try_cloned::<&PlotGrammar>());
    let year = if w.year != 0 {
        w.year
    } else {
        calendar::to_civil(sim.now()).year as i32
    };
    if let Some(g) = &grammar {
        let pool = sim
            .world
            .try_cloned::<&worldsim_base::population::NamePool>()
            .unwrap_or_default();
        // Every role the grammar has gets a cast member; authored ones keep theirs.
        for role in &g.roles {
            if w.cast.iter().any(|c| &c.role == role) {
                continue;
            }
            let names: Vec<&String> = pool.given.iter().flat_map(|gn| gn.names.iter()).collect();
            let given = names
                .get(rng.below(names.len().max(1) as u64) as usize)
                .map(|s| s.to_string())
                .unwrap_or_else(|| role.clone());
            let family = rng.pick(&pool.family).cloned().unwrap_or_default();
            let age = g.ages[0] + rng.below((g.ages[1] - g.ages[0]).max(1) as u64) as i32;
            w.cast.push(CastMember {
                given,
                family,
                born_year: year - age,
                role: role.clone(),
                pronouns: None,
            });
        }
        let want = w.length.unwrap_or(6 + rng.below(5) as u8) as usize;
        let role_idx = |w: &Work, r: &str| w.cast.iter().position(|c| c.role == r).map(|i| i as u8);
        let mut tries = 0;
        while w.beats.len() < want && !g.beats.is_empty() && tries < 64 {
            tries += 1;
            let t = &g.beats[rng.below(g.beats.len() as u64) as usize];
            let Some(subj) = role_idx(&w, &t.subj) else {
                continue;
            };
            let obj = match &t.obj {
                None => None,
                Some(o) => match role_idx(&w, o) {
                    Some(i) => Some(BeatObj::Cast(i)),
                    None if sim.def(o).is_some() => Some(BeatObj::Lex(o.clone())),
                    None => continue,
                },
            };
            if w.beats
                .iter()
                .any(|b| b.pred == t.pred && b.subj == subj && b.obj == obj)
            {
                continue;
            }
            let at = (t.at + (rng.unit() as f32 - 0.5) * 0.2).clamp(0.0, 1.0);
            w.beats.push(Beat {
                pred: t.pred.clone(),
                subj,
                obj,
                valence: t.valence,
                twist: rng.unit() < t.twist as f64,
                at,
            });
        }
        w.beats.sort_by(|a, b| a.at.total_cmp(&b.at));
        for lt in &g.lines {
            if w.lines.len() >= 4 {
                break;
            }
            if rng.unit() < 0.5 {
                let mut line = lt.clone();
                for c in &w.cast {
                    line = line.replace(&format!("{{{}}}", c.role), &c.given);
                }
                if !line.contains('{') && !w.lines.contains(&line) {
                    w.lines.push(line);
                }
            }
        }
    }
    let authored = std::mem::take(&mut w.characters);
    let mut chars = Vec::new();
    for (i, c) in w.cast.iter().enumerate() {
        if let Some(&ch) = authored.get(i) {
            let born = worldsim_base::life::born(sim, ch);
            if w.sexual
                && born.is_none_or(|b| {
                    calendar::age_years(b, sim.now()) < worldsim_base::life::ADULT_AGE_YEARS
                })
            {
                return Err(format!(
                    "sexual work {:?} has a cast member not known to be an adult ({})",
                    w.title, c.given
                ));
            }
            let v = ch.view(&sim.world);
            v.set(Character {
                work: e,
                role: c.role.clone(),
            });
            if !v.has(PersonName::id()) {
                v.set(PersonName {
                    given: c.given.clone(),
                    family: c.family.clone(),
                });
            }
            chars.push(ch);
            continue;
        }
        let mut crng = Rng::keyed(seed, &[0x000C_4A4A, stable_key(sim, e), i as u64]);
        let day = crng.below(365) as i64;
        let born =
            calendar::parse(&format!("{:04}-01-01", c.born_year)).map_err(|e| e.to_string())?;
        let born = Time(born.0 + day * 86_400_000);
        if w.sexual && calendar::age_years(born, sim.now()) < worldsim_base::life::ADULT_AGE_YEARS {
            return Err(format!(
                "sexual work {:?} has a minor in its cast ({})",
                w.title, c.given
            ));
        }
        let ch: Ent = sim
            .world
            .entity()
            .set(Character {
                work: e,
                role: c.role.clone(),
            })
            .set(PersonName {
                given: c.given.clone(),
                family: c.family.clone(),
            })
            .set(Born { at: born })
            .into();
        if let Some(p) = c.pronouns.as_deref() {
            let pr = match p {
                "she" => crate::word::Pronouns {
                    subj: "she".into(),
                    obj: "her".into(),
                    poss: "her".into(),
                    plural: false,
                    young: "girl".into(),
                    grown: "woman".into(),
                },
                "he" => crate::word::Pronouns {
                    subj: "he".into(),
                    obj: "him".into(),
                    poss: "his".into(),
                    plural: false,
                    young: "boy".into(),
                    grown: "man".into(),
                },
                _ => crate::word::Pronouns::default(),
            };
            ch.view(&sim.world).set(pr);
        }
        chars.push(ch);
    }
    w.characters = chars;
    w.completed = true;
    e.view(&sim.world).set(w);
    Ok(())
}

/// Completes every work defined in data.
pub fn complete_all(sim: &mut Sim) {
    let mut works = Vec::new();
    sim.world.each_entity::<&Work>(|e, w| {
        if !w.completed {
            works.push(Ent::from(e));
        }
    });
    for e in works {
        if let Err(err) = complete_work(sim, e) {
            sim.emit(Problem {
                what: format!("work #{}: {err}", e.0),
            });
            sim.delete(e);
        }
    }
}

/// The beats a person meets between two points of a work (fractions 0..1).
pub fn beats_between(w: &Work, from: f32, to: f32) -> Vec<usize> {
    w.beats
        .iter()
        .enumerate()
        .filter(|(_, b)| b.at >= from && (b.at < to || (to >= 1.0 && b.at <= 1.0)))
        .map(|(i, _)| i)
        .collect()
}

/// Makes a new work at runtime (a post, an in-joke). Returns its entity.
pub fn make_work(sim: &mut Sim, w: Work) -> Ent {
    let mut w = w;
    w.made = sim.now();
    let e: Ent = sim.world.entity().set(w).into();
    if let Err(err) = complete_work(sim, e) {
        sim.emit(Problem {
            what: format!("new work #{}: {err}", e.0),
        });
    }
    e
}

/// Where a person can take in `medium` from: copies and devices they hold or that are in their place.
pub fn reachable(sim: &Sim, who: Ent, carrier: Ent) -> bool {
    use worldsim_base::{life, space};
    if space::is_within(sim, carrier, who) {
        return true;
    }
    if space::place_of(sim, carrier) != space::place_of(sim, who) {
        return false;
    }
    let mut c = space::container(sim, carrier);
    while let Some(h) = c {
        if life::is_person(sim, h) {
            return false;
        }
        c = space::container(sim, h);
    }
    true
}

/// Understood by everyone, whether or not they use it: a common expression.
pub fn is_common(sim: &Sim, e: Ent) -> bool {
    crate::word::expression(sim, e).is_some_and(|x| x.common)
}

pub fn is_in_joke(sim: &Sim, e: Ent) -> bool {
    sim.is_alive(e) && e.view(&sim.world).has(InJoke::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_split_by_position() {
        let mut w = Work::default();
        for at in [0.0, 0.3, 0.6, 1.0] {
            w.beats.push(Beat {
                pred: "x".into(),
                subj: 0,
                obj: None,
                valence: 0.0,
                twist: false,
                at,
            });
        }
        assert_eq!(beats_between(&w, 0.0, 0.5), vec![0, 1]);
        assert_eq!(beats_between(&w, 0.5, 1.0), vec![2, 3]);
    }
}
