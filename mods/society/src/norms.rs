//! Social norms: what is appropriate where, and in front of whom.
//!
//! Every place has a privacy ([`Setting`]): public, shared (a workplace, a school), home or intimate (a
//! bedroom, a bathroom). Each privacy has a [`NormSet`] (setting content); a place can name its own. A
//! norm set says how dressed people must be and how each class of conduct is judged, possibly only in
//! front of some witnesses (anyone, someone outside the household, a child).
//!
//! Conduct classes are names: `sexual` for anything the action registry deems sexual (`sexual_talk` when it is speech), `trespass` and
//! `use_others` for what access forbids, `underdressed` and `nude` from appearance, and whatever the
//! [`ConductMap`] (data) or a registered classifier says an action is (`undress`, `force_entry`, …).
//! `sleep` and `eat` come from the body: any action slept through, and any the body knows eats.
//!
//! The hooks other areas use:
//! - clothing installs an [`Appearance`] reader ([`set_appearance`]) and calls [`reassess`] when someone
//!   dresses or undresses;
//! - other areas read [`judge`] (how an act would be judged here and now) and react to [`NormBreach`],
//!   emitted when someone does something judged at least odd in front of others; society itself tells the
//!   mind of the breacher's shame and the witnesses' disapproval;
//! - any mod adds conduct classes with [`add_classifier`];
//! - NPCs avoid breaches through an appraiser scaled by [`set_compliance`] (personality).

use crate::property;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::builtin::Moved;
use worldsim_base::{decide, life, space};
use worldsim_engine::{Ent, Sim, Time};

#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    #[default]
    Public,
    Shared,
    Home,
    Intimate,
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Setting {
    pub privacy: Privacy,
    /// A norm set of its own, instead of the default for its privacy.
    #[serde(default)]
    pub norms: Ent,
}

/// How much of the body is covered, least first.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum Exposure {
    Nude,
    Underwear,
    Swimwear,
    #[default]
    Dressed,
}

#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum Formality {
    #[default]
    Casual,
    Smart,
    Formal,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Appearance {
    pub exposure: Exposure,
    pub formality: Formality,
}

#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum Judgment {
    #[default]
    Fine,
    Odd,
    Rude,
    Offensive,
    Illegal,
}

/// Whose presence a rule needs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Before {
    /// Applies whoever is there, even alone.
    #[default]
    Always,
    /// Anyone else present.
    Anyone,
    /// Someone present not of the actor's household.
    Outsider,
    /// A minor present.
    Minor,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConductRule {
    pub class: String,
    pub judgment: Judgment,
    #[serde(default)]
    pub before: Before,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct NormSet {
    #[serde(default)]
    pub dress_min: Option<Exposure>,
    #[serde(default)]
    pub formality_min: Option<Formality>,
    #[serde(default)]
    pub conduct: Vec<ConductRule>,
}

/// The norm set for each privacy, where a place names none. Setting content.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct NormDefaults {
    pub public: Ent,
    pub shared: Ent,
    pub home: Ent,
    pub intimate: Ent,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ActionClass {
    pub action: String,
    pub class: String,
}

/// Conduct classes of actions, by action id. Setting content; any mod may add lines by patching it.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ConductMap {
    pub actions: Vec<ActionClass>,
}

/// Someone did something judged at least odd in front of others.
#[derive(Serialize, Clone, Debug)]
pub struct NormBreach {
    pub who: Ent,
    pub classes: Vec<String>,
    pub judgment: Judgment,
    pub place: Ent,
    pub witnesses: Vec<Ent>,
    /// What they were doing, if it was an action (rather than how they look).
    pub action: Option<ActionRequest>,
    pub at: Time,
}

type Classifier = Rc<dyn Fn(&Sim, Ent, &ActionRequest, &mut Vec<String>)>;
type AppearanceOf = Rc<dyn Fn(&Sim, Ent) -> Appearance>;
type Compliance = Rc<dyn Fn(&Sim, Ent) -> f64>;

pub struct Norms {
    classifiers: Vec<Classifier>,
    /// Actions that deal with what is not yet the actor's by consent (buying, renting), so using
    /// their targets is no breach of access.
    consensual: Vec<String>,
    appearance: AppearanceOf,
    compliance: Compliance,
}

/// Declares an action whose targets the actor deals with by their owners' consent.
pub fn add_consensual(sim: &mut Sim, action: &str) {
    sim.res_mut::<Norms>().consensual.push(action.to_string());
}

pub fn add_classifier(
    sim: &mut Sim,
    f: impl Fn(&Sim, Ent, &ActionRequest, &mut Vec<String>) + 'static,
) {
    sim.res_mut::<Norms>().classifiers.push(Rc::new(f));
}

/// Installs how someone currently looks. Without a reader, everyone is taken to be dressed casually.
pub fn set_appearance(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> Appearance + 'static) {
    sim.res_mut::<Norms>().appearance = Rc::new(f);
}

/// Installs how much someone minds norms (1 = ordinarily, 0 = not at all).
pub fn set_compliance(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> f64 + 'static) {
    sim.res_mut::<Norms>().compliance = Rc::new(f);
}

pub fn appearance(sim: &Sim, who: Ent) -> Appearance {
    (sim.res::<Norms>().appearance)(sim, who)
}

pub fn privacy(sim: &Sim, place: Ent) -> Privacy {
    if let Some(s) = place.view(&sim.world).try_cloned::<&Setting>() {
        return s.privacy;
    }
    if property::dwelling_of(sim, place).is_some() {
        Privacy::Home
    } else {
        Privacy::Public
    }
}

pub fn norm_set(sim: &Sim, place: Ent) -> NormSet {
    let own = place
        .view(&sim.world)
        .try_cloned::<&Setting>()
        .map(|s| s.norms)
        .filter(|n| !n.is_none());
    let def = own.or_else(|| {
        let d = sim.world.try_cloned::<&NormDefaults>()?;
        Some(match privacy(sim, place) {
            Privacy::Public => d.public,
            Privacy::Shared => d.shared,
            Privacy::Home => d.home,
            Privacy::Intimate => d.intimate,
        })
    });
    def.and_then(|d| {
        sim.is_alive(d)
            .then(|| d.view(&sim.world).try_cloned::<&NormSet>())
            .flatten()
    })
    .unwrap_or_default()
}

/// People at `place` who would notice what `who` does: everyone else there awake and aware.
pub fn witnesses(sim: &Sim, who: Ent, place: Ent) -> Vec<Ent> {
    space::contents(sim, place)
        .into_iter()
        .filter(|p| *p != who && life::is_person(sim, *p) && worldsim_body::sleep::aware(sim, *p))
        .collect()
}

fn applies(sim: &Sim, who: Ent, before: Before, present: &[Ent]) -> bool {
    match before {
        Before::Always => true,
        Before::Anyone => !present.is_empty(),
        Before::Outsider => {
            let h = crate::household::household_of(sim, who);
            present
                .iter()
                .any(|p| h.is_none() || crate::household::household_of(sim, *p) != h)
        }
        Before::Minor => present.iter().any(|p| !life::is_adult(sim, *p)),
    }
}

fn judge_classes(sim: &Sim, who: Ent, place: Ent, classes: &[String], present: &[Ent]) -> Judgment {
    let set = norm_set(sim, place);
    set.conduct
        .iter()
        .filter(|r| classes.contains(&r.class) && applies(sim, who, r.before, present))
        .map(|r| r.judgment)
        .max()
        .unwrap_or_default()
}

/// The conduct classes of a request.
pub fn classes(sim: &Sim, actor: Ent, req: &ActionRequest) -> Vec<String> {
    let mut out = Vec::new();
    if agency::is_sexual(sim, actor, req) {
        out.push(
            if req.kind() == "base:speak" {
                "sexual_talk"
            } else {
                "sexual"
            }
            .to_string(),
        );
    }
    // Sleeping and eating are classed by what the body does, whichever area's action it is.
    if agency::sleeps_through(sim, req.kind()) {
        out.push("sleep".into());
    }
    if worldsim_body::ingest::eats(sim, req.kind()) {
        out.push("eat".into());
    }
    if let Some(map) = sim.world.try_cloned::<&ConductMap>() {
        out.extend(
            map.actions
                .iter()
                .filter(|a| a.action == req.kind())
                .map(|a| a.class.clone()),
        );
    }
    let mine = crate::household::household_of(sim, actor);
    let forbidden = if sim
        .res::<Norms>()
        .consensual
        .iter()
        .any(|c| c == req.kind())
    {
        Vec::new()
    } else {
        property::req_targets_forbidden(sim, actor, req)
    };
    for t in forbidden {
        if t.view(&sim.world).has(space::Place::id()) {
            out.push("trespass".into());
            continue;
        }
        let owner = property::owner_of(sim, t);
        let housemate = mine.is_some()
            && owner.is_some_and(|o| {
                o == mine.unwrap() || crate::household::household_of(sim, o) == mine
            });
        out.push(
            if housemate {
                "use_household"
            } else {
                "use_others"
            }
            .into(),
        );
    }
    for c in sim.res::<Norms>().classifiers.clone() {
        c(sim, actor, req, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

/// Where an action would be judged: the destination for walking, else where the actor is.
fn scene(sim: &Sim, actor: Ent, req: &ActionRequest) -> Option<Ent> {
    if req.kind() == "base:go" {
        return req.targets.first().copied();
    }
    space::place_of(sim, actor)
}

/// How `req` by `actor` would be judged where it happens, in front of whoever is there now.
pub fn judge(sim: &Sim, actor: Ent, req: &ActionRequest) -> (Judgment, Vec<String>) {
    let Some(place) = scene(sim, actor, req) else {
        return (Judgment::Fine, Vec::new());
    };
    let cls = classes(sim, actor, req);
    if cls.is_empty() {
        return (Judgment::Fine, cls);
    }
    let present = witnesses(sim, actor, place);
    (judge_classes(sim, actor, place, &cls, &present), cls)
}

fn appearance_classes(sim: &Sim, who: Ent, place: Ent) -> Vec<String> {
    let a = appearance(sim, who);
    let set = norm_set(sim, place);
    let mut out = Vec::new();
    if set.dress_min.is_some_and(|m| a.exposure < m) {
        out.push("underdressed".to_string());
    }
    if a.exposure == Exposure::Nude {
        out.push("nude".to_string());
    }
    if set.formality_min.is_some_and(|m| a.formality < m) {
        out.push("underdressed_formality".to_string());
    }
    out
}

/// How `who` looks where they are would be judged.
pub fn judge_appearance(sim: &Sim, who: Ent) -> (Judgment, Vec<String>) {
    let Some(place) = space::place_of(sim, who) else {
        return (Judgment::Fine, Vec::new());
    };
    let cls = appearance_classes(sim, who, place);
    let present = witnesses(sim, who, place);
    (judge_classes(sim, who, place, &cls, &present), cls)
}

/// Re-judges how `who` looks where they are; clothing calls this after a change of dress.
pub fn reassess(sim: &mut Sim, who: Ent) {
    let Some(place) = space::place_of(sim, who) else {
        return;
    };
    let (j, cls) = judge_appearance(sim, who);
    breach(sim, who, place, j, cls, None);
}

fn breach(
    sim: &mut Sim,
    who: Ent,
    place: Ent,
    j: Judgment,
    classes: Vec<String>,
    action: Option<ActionRequest>,
) {
    if j < Judgment::Odd {
        return;
    }
    let witnesses = witnesses(sim, who, place);
    if witnesses.is_empty() {
        return;
    }
    let at = sim.now();
    sim.emit(NormBreach {
        who,
        classes,
        judgment: j,
        place,
        witnesses,
        action,
        at,
    });
}

/// Score penalty an NPC gives a candidate for how it would be judged.
fn penalty(j: Judgment) -> f64 {
    match j {
        Judgment::Fine => 0.0,
        Judgment::Odd => 0.25,
        Judgment::Rude => 0.9,
        Judgment::Offensive => 2.5,
        Judgment::Illegal => 5.0,
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Setting>("society:Setting")?;
    sim.component::<NormSet>("society:NormSet")?;
    sim.component::<NormDefaults>("society:NormDefaults")?;
    sim.component::<ConductMap>("society:ConductMap")?;
    sim.observable::<NormBreach>("society:NormBreach")?;
    sim.insert_res(Norms {
        classifiers: Vec::new(),
        consensual: [
            "society:buy",
            "society:rent_home",
            "society:move_in",
            "society:apply",
        ]
        .map(String::from)
        .to_vec(),
        appearance: Rc::new(|_, _| Appearance::default()),
        compliance: Rc::new(|_, _| 1.0),
    });

    sim.subscribe::<agency::ActionStarted>(|sim, s| {
        if !sim.is_alive(s.actor) || !life::is_person(sim, s.actor) {
            return;
        }
        let (j, cls) = judge(sim, s.actor, &s.request);
        if let Some(place) =
            scene(sim, s.actor, &s.request).filter(|_| s.request.kind() != "base:go")
        {
            breach(sim, s.actor, place, j, cls, Some(s.request.clone()));
        }
    });
    // Arriving somewhere: entering where one may not, or looking wrong for it.
    sim.subscribe::<Moved>(|sim, m| {
        if !life::is_person(sim, m.who) {
            return;
        }
        if !property::may_enter(sim, m.who, m.to) {
            let present = witnesses(sim, m.who, m.to);
            let cls = vec!["trespass".to_string()];
            let j = judge_classes(sim, m.who, m.to, &cls, &present);
            breach(sim, m.who, m.to, j, cls, None);
        }
        reassess(sim, m.who);
    });

    decide::add_appraiser(sim, |sim, actor, req| {
        let (j, _) = judge(sim, actor, req);
        if j == Judgment::Fine {
            return 0.0;
        }
        let c = (sim.res::<Norms>().compliance)(sim, actor);
        -penalty(j) * c
    });
    Ok(())
}
