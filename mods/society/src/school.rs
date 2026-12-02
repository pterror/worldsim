//! School and childcare: terms, classes, attendance, lessons, learning, homework and grades.
//!
//! A [`School`] is a business with terms and a school day. Children are [`Enrolled`] in a [`Class`] of
//! their year group (the year group is derived from the birth date and the school year, which starts on
//! 1 September: reception is year 0, at four). A nursery is a school whose classes do not teach.
//!
//! Learning is measured: per subject, [`Mastery`] is in school years of curriculum, so a pupil exactly on
//! track at the end of year 6 has mastered 7.0 (reception counts). A lesson happens when the pupil is
//! attending in the class's room and its teacher is teaching there (a teacher post held by a coarse
//! population counts as present). Each lesson hour advances the period's subject by the pupil's aptitude
//! over the hours a school year gives that subject. Homework adds a little, done with one's schoolbag
//! ([`Schoolwork`], given to every pupil on enrolment). Reports at the end of each term grade every
//! subject against where the pupil should be by then.

use crate::clock::{self, Days, Shift, Span, Tod};
use crate::household;
use crate::jobs;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::rng::Rng;
use worldsim_base::{Refusal, WorldStart, calendar, decide, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

/// School days a year, and lesson hours a school day, used to pace learning.
const DAYS_PER_YEAR: f64 = 190.0;

/// On a pupil's schoolbag: their books and exercise books, which homework is done with.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Schoolwork {
    pub pupil: Ent,
}

/// The kind of schoolbag pupils are given, when the setting defines one.
const SCHOOLBAG: &str = "society:item/schoolbag";

/// Going to where one's schoolbag is, to do homework.
const HOMEWORK: &str = "society:homework";

/// Where `who`'s schoolbag is: on them, or at home.
fn schoolbag(sim: &Sim, who: Ent) -> Option<Ent> {
    let theirs = |e: &Ent| {
        e.view(&sim.world)
            .try_cloned::<&Schoolwork>()
            .is_some_and(|w| w.pupil == who)
    };
    if let Some(b) = worldsim_base::carry::at_hand(sim, who)
        .into_iter()
        .find(theirs)
    {
        return Some(b);
    }
    let home = household::home_of(sim, who)?;
    crate::property::dwelling_places(sim, home)
        .into_iter()
        .flat_map(|p| things_in(sim, p))
        .find(theirs)
}

/// What is in `place`, in containers there too, but not on anyone.
fn things_in(sim: &Sim, place: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut stack = vec![place];
    while let Some(c) = stack.pop() {
        for e in space::contents(sim, c) {
            if life::is_person(sim, e) || e.view(&sim.world).has(space::Place::id()) {
                continue;
            }
            out.push(e);
            stack.push(e);
        }
    }
    out
}

/// Gives a pupil who has none a schoolbag, which they carry.
pub(crate) fn give_schoolbag(sim: &mut Sim, who: Ent) {
    let Some(kind) = sim.def(SCHOOLBAG) else {
        return;
    };
    let has = worldsim_base::carry::at_hand(sim, who)
        .into_iter()
        .any(|e| {
            e.view(&sim.world)
                .try_cloned::<&Schoolwork>()
                .is_some_and(|s| s.pupil == who)
        });
    if !has {
        let bag = worldsim_base::matter::spawn_item(sim, kind, who);
        bag.view(&sim.world).set(Schoolwork { pupil: who });
        worldsim_base::carry::settle(sim, who);
    }
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct School {
    pub terms: Vec<Span>,
    pub day_start: Tod,
    pub day_end: Tod,
    pub subjects: Vec<Ent>,
}

/// On subject defs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Subject {
    /// Display only.
    pub name: String,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Class {
    pub school: Ent,
    pub room: Ent,
    /// The teaching (or caring) position for this class.
    pub teacher: Ent,
    /// Year groups taught, inclusive. Nursery years are negative.
    pub years: (i32, i32),
    #[serde(default = "yes")]
    pub teaches: bool,
}

fn yes() -> bool {
    true
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Enrolled {
    pub class: Ent,
    /// Days absent without leave this term.
    #[serde(default)]
    pub absences: u32,
    /// Time attended today, in ms.
    #[serde(default)]
    pub today_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mastery {
    pub subject: Ent,
    /// School years of curriculum mastered.
    pub level: f64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Learning {
    /// How fast this pupil learns relative to the curriculum's pace.
    pub aptitude: f64,
    pub subjects: Vec<Mastery>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    A,
    B,
    C,
    D,
    E,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Report {
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    pub grades: Vec<(Ent, Grade)>,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Reports {
    pub list: Vec<Report>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ReportCard {
    pub pupil: Ent,
    pub report: Report,
}

#[derive(Serialize, Clone, Debug)]
pub struct Absent {
    pub pupil: Ent,
    pub absences: u32,
}

#[derive(Serialize, Clone, Debug)]
pub struct Graduated {
    pub who: Ent,
    pub school: Ent,
}

pub fn school(sim: &Sim, s: Ent) -> Option<School> {
    if !sim.is_alive(s) {
        return None;
    }
    s.view(&sim.world).try_cloned::<&School>()
}

pub fn class(sim: &Sim, c: Ent) -> Option<Class> {
    if !sim.is_alive(c) {
        return None;
    }
    c.view(&sim.world).try_cloned::<&Class>()
}

pub fn enrolment(sim: &Sim, who: Ent) -> Option<Enrolled> {
    if !sim.is_alive(who) {
        return None;
    }
    who.view(&sim.world).try_cloned::<&Enrolled>()
}

/// Enrolled in a class that teaches (a nursery place does not count).
pub fn is_enrolled(sim: &Sim, who: Ent) -> bool {
    enrolment(sim, who)
        .and_then(|e| class(sim, e.class))
        .is_some_and(|c| c.teaches)
}

/// Year group of someone born at `born`, in the school year containing `t`: age on 1 September minus 4.
pub fn year_group(born: Time, t: Time) -> i32 {
    calendar::age_years(born, clock::school_year_start(t)) as i32 - 4
}

/// The year group a coarse cohort born in `year` mostly falls in at `t`.
pub fn cohort_year_group(born_year: i32, t: Time) -> i32 {
    // Most of a calendar year's births (January to August) are older than the September cut-off.
    let start = calendar::to_civil(clock::school_year_start(t)).year as i32;
    start - born_year - 4
}

/// The instant before `t`: a step that ends as a session or shift ends still happened within it.
pub(crate) fn just_before(t: Time) -> Time {
    Time(t.0 - 1)
}

fn attending(sim: &Sim, actor: Ent) -> bool {
    agency::doing(sim, actor).is_some_and(|d| d.request.kind() == "society:attend")
}

pub fn in_session(s: &School, t: Time) -> bool {
    clock::weekday(t) < 5
        && s.terms.iter().any(|term| term.contains_day(t))
        && (s.day_start..s.day_end).contains(&Tod(clock::minute_of_day(t) as u16))
}

pub fn day_shift(s: &School) -> Shift {
    Shift {
        days: Days::WEEKDAYS,
        start: s.day_start,
        end: s.day_end,
    }
}

/// Whether `t` falls on a school day (weekday in term).
pub fn school_day(s: &School, t: Time) -> bool {
    clock::weekday(t) < 5 && s.terms.iter().any(|term| term.contains_day(t))
}

/// The class's subject during the lesson at `t`: periods rotate through the school's subjects over the
/// week.
pub fn subject_at(s: &School, t: Time) -> Option<Ent> {
    if s.subjects.is_empty() {
        return None;
    }
    let period = (clock::minute_of_day(t) as i64 - s.day_start.0 as i64).max(0) / 60;
    let periods_per_day = ((s.day_end.0 - s.day_start.0) as i64 / 60).max(1);
    let idx = (clock::weekday(t) as i64 * periods_per_day + period) as usize % s.subjects.len();
    Some(s.subjects[idx])
}

fn lesson_hours_per_subject(s: &School) -> f64 {
    let day_h = (s.day_end.0 - s.day_start.0) as f64 / 60.0;
    (DAYS_PER_YEAR * day_h / s.subjects.len().max(1) as f64).max(1.0)
}

fn teacher_present(sim: &Sim, c: &Class) -> bool {
    jobs::position(sim, c.teacher)
        .is_some_and(|p| jobs::duty_covered(sim, p.employer, &p.duty, Some(c.room)))
}

/// Where a pupil should be on track at `t`, in school years mastered.
pub fn expected_level(sim: &Sim, pupil: Ent, s: &School, t: Time) -> f64 {
    let Some(born) = life::born(sim, pupil) else {
        return 0.0;
    };
    let year = year_group(born, t) as f64;
    let start = clock::school_year_start(t);
    let end = s
        .terms
        .iter()
        .filter(|term| term.start >= start)
        .map(|term| term.end)
        .max()
        .unwrap_or(start + Duration::days(320));
    let frac = (t.since(start).0 as f64 / end.since(start).0.max(1) as f64).clamp(0.0, 1.0);
    year + frac
}

/// Starting learning for a pupil who has none: about where they should be, by aptitude.
pub fn init_learning(sim: &Sim, pupil: Ent, s: &School) -> Learning {
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0x5c4001, pupil.0]);
    let aptitude = (1.0 + rng.normal() * 0.2).clamp(0.5, 1.6);
    let expected = expected_level(sim, pupil, s, sim.now());
    let subjects = s
        .subjects
        .iter()
        .map(|&subject| Mastery {
            subject,
            level: (expected * (0.85 + 0.15 * aptitude) + rng.normal() * 0.3).max(0.0),
        })
        .collect();
    Learning { aptitude, subjects }
}

fn learn(sim: &Sim, pupil: Ent, subject: Ent, hours: f64, s: &School, factor: f64) {
    let mut l = pupil
        .view(&sim.world)
        .try_cloned::<&Learning>()
        .unwrap_or_else(|| init_learning(sim, pupil, s));
    let gain = hours * l.aptitude * factor / lesson_hours_per_subject(s);
    match l.subjects.iter_mut().find(|m| m.subject == subject) {
        Some(m) => m.level += gain,
        None => l.subjects.push(Mastery {
            subject,
            level: gain,
        }),
    }
    pupil.view(&sim.world).set(l);
}

fn attend_ms(sim: &Sim, pupil: Ent, ms: u64) {
    if let Some(mut e) = enrolment(sim, pupil) {
        e.today_ms += ms;
        pupil.view(&sim.world).set(e);
    }
}

/// What a lesson step of `ms` gives a pupil attending `class_e`.
fn lesson(sim: &Sim, pupil: Ent, class_e: Ent, ms: u64) {
    attend_ms(sim, pupil, ms);
    let Some(c) = class(sim, class_e) else { return };
    if !c.teaches || !teacher_present(sim, &c) {
        return;
    }
    let Some(s) = school(sim, c.school) else {
        return;
    };
    let mid = Time(sim.now().0 - ms as i64 / 2);
    if let Some(subject) = subject_at(&s, mid) {
        learn(sim, pupil, subject, ms as f64 / 3_600_000.0, &s, 1.0);
    }
}

fn validate_attend(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let [class_e] = req.refs.as_slice() else {
        return Err(Refusal::new("base:bad_request", "expects refs [class]"));
    };
    let c = class(sim, *class_e)
        .ok_or_else(|| Refusal::new("society:no_such_class", life::display_name(sim, *class_e)))?;
    if enrolment(sim, actor).is_none_or(|e| e.class != *class_e) {
        return Err(Refusal::new(
            "society:not_enrolled",
            life::display_name(sim, *class_e),
        ));
    }
    if space::place_of(sim, actor) != Some(c.room) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, c.room),
        ));
    }
    let s =
        school(sim, c.school).ok_or_else(|| Refusal::new("society:no_such_class", "no school"))?;
    if !in_session(&s, sim.now())
        && !(attending(sim, actor) && in_session(&s, just_before(sim.now())))
    {
        return Err(Refusal::new(
            "society:not_in_session",
            life::display_name(sim, c.school),
        ));
    }
    Ok(())
}

fn session_left(sim: &Sim, class_e: Ent) -> Duration {
    let now = sim.now();
    class(sim, class_e)
        .and_then(|c| school(sim, c.school))
        .map(|s| s.day_end.on(now).since(now))
        .unwrap_or(Duration::mins(1))
        .min(Duration::hours(1))
        .max(Duration::mins(1))
}

/// The class a child of this age belongs in at `school_e`.
pub fn class_for(sim: &Sim, school_e: Ent, year: i32) -> Option<Ent> {
    let mut found = None;
    sim.world.each_entity::<&Class>(|e, c| {
        if c.school == school_e && c.years.0 <= year && year <= c.years.1 && found.is_none() {
            found = Some(Ent::from(e));
        }
    });
    found
}

pub fn schools(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .each_entity::<&School>(|e, _| out.push(Ent::from(e)));
    out.sort();
    out
}

/// Puts a child in the right class for their age, at the school they attend or else the first one
/// with a class for them; takes them out when they are past every class.
pub fn place_child(sim: &mut Sim, who: Ent) {
    let Some(born) = life::born(sim, who) else {
        return;
    };
    let now = sim.now();
    let year = year_group(born, now);
    let current = enrolment(sim, who);
    let current_school = current
        .as_ref()
        .and_then(|e| class(sim, e.class))
        .map(|c| c.school);
    let mut candidates = schools(sim);
    if let Some(s) = current_school {
        candidates.retain(|x| *x != s);
        candidates.insert(0, s);
    }
    let target = candidates
        .into_iter()
        .find_map(|s| class_for(sim, s, year).map(|c| (s, c)));
    match (target, current) {
        (Some((_, c)), Some(mut e)) if e.class != c => {
            e.class = c;
            e.absences = 0;
            who.view(&sim.world).set(e);
        }
        (Some(_), Some(_)) => {}
        (Some((_, c)), None) => {
            if life::age_years(sim, who).unwrap_or(99) < life::ADULT_AGE_YEARS + 1 {
                who.view(&sim.world).set(Enrolled {
                    class: c,
                    ..Default::default()
                });
                if is_enrolled(sim, who) {
                    give_schoolbag(sim, who);
                }
            }
        }
        (None, Some(e)) => {
            who.view(&sim.world).remove(Enrolled::id());
            if let Some(s) = class(sim, e.class).map(|c| c.school) {
                sim.emit(Graduated { who, school: s });
            }
        }
        (None, None) => {}
    }
}

/// End of each school day: absences, and whether a term ended.
pub(crate) fn end_of_day(sim: &mut Sim, day: Time) {
    let mut pupils = Vec::new();
    sim.world
        .each_entity::<&Enrolled>(|e, en| pupils.push((Ent::from(e), en.clone())));
    for (p, mut en) in pupils {
        let Some(c) = class(sim, en.class) else {
            continue;
        };
        let Some(s) = school(sim, c.school) else {
            continue;
        };
        if school_day(&s, day) {
            let day_ms = (s.day_end.0 - s.day_start.0) as u64 * 60_000;
            if en.today_ms * 2 < day_ms {
                en.absences += 1;
                let absences = en.absences;
                sim.emit(Absent { pupil: p, absences });
                crate::law::truancy(sim, p, absences);
            }
        }
        en.today_ms = 0;
        let term_ended = s
            .terms
            .iter()
            .any(|t| clock::day_start(t.end) == clock::day_start(day));
        if term_ended {
            en.absences = 0;
            p.view(&sim.world).set(en);
            if c.teaches {
                report(sim, p, &s);
            }
        } else {
            p.view(&sim.world).set(en);
        }
    }
}

fn grade(diff: f64) -> Grade {
    match diff {
        d if d >= 0.3 => Grade::A,
        d if d >= 0.1 => Grade::B,
        d if d >= -0.15 => Grade::C,
        d if d >= -0.4 => Grade::D,
        _ => Grade::E,
    }
}

fn report(sim: &mut Sim, pupil: Ent, s: &School) {
    let now = sim.now();
    let expected = expected_level(sim, pupil, s, now);
    let l = pupil
        .view(&sim.world)
        .try_cloned::<&Learning>()
        .unwrap_or_else(|| init_learning(sim, pupil, s));
    let grades = l
        .subjects
        .iter()
        .map(|m| (m.subject, grade(m.level - expected)))
        .collect();
    let r = Report { at: now, grades };
    let mut reports = pupil
        .view(&sim.world)
        .try_cloned::<&Reports>()
        .unwrap_or_default();
    reports.list.push(r.clone());
    if reports.list.len() > 9 {
        reports.list.remove(0);
    }
    pupil.view(&sim.world).set(reports);
    pupil.view(&sim.world).set(l);
    sim.emit(ReportCard { pupil, report: r });
}

/// Every child's class for the new school year.
pub(crate) fn new_school_year(sim: &mut Sim) {
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|e, _| people.push(Ent::from(e)));
    for p in people {
        place_child(sim, p);
    }
}

/// The school `who` should be at now (or within the lead time): class and room.
pub fn due_at_school(sim: &Sim, who: Ent, t: Time) -> Option<(Ent, Class, School)> {
    let e = enrolment(sim, who)?;
    let c = class(sim, e.class)?;
    let s = school(sim, c.school)?;
    let lead_start = Time(s.day_start.on(t).0 - jobs::LEAD.0 as i64);
    let tod = t;
    if school_day(&s, t) && tod >= lead_start && tod < s.day_end.on(t) {
        return Some((e.class, c, s));
    }
    None
}

fn propose(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    let now = sim.now();
    let here = space::place_of(sim, actor);
    if let Some((class_e, c, s)) = due_at_school(sim, actor, now) {
        if here == Some(c.room) {
            if in_session(&s, now) {
                out.push(
                    ActionRequest::using("society:attend")
                        .target(c.room)
                        .about(class_e),
                );
            }
        } else {
            out.push(
                ActionRequest::new("base:go")
                    .target(c.room)
                    .param("purpose", "society:school"),
            );
        }
        return;
    }
    // Homework on school-day evenings at home.
    let Some(e) = enrolment(sim, actor) else {
        return;
    };
    let Some(c) = class(sim, e.class).filter(|c| c.teaches) else {
        return;
    };
    let Some(s) = school(sim, c.school) else {
        return;
    };
    let m = clock::minute_of_day(now);
    if school_day(&s, now) && (16 * 60..19 * 60).contains(&m) && household::at_home(sim, actor) {
        let day = clock::day_start(now).0 / clock::MS_PER_DAY;
        let Some(subject) = s.subjects.get(day as usize % s.subjects.len().max(1)) else {
            return;
        };
        match schoolbag(sim, actor) {
            Some(bag) if worldsim_base::carry::within_reach(sim, actor, bag) => out.push(
                ActionRequest::using("society:study")
                    .target(bag)
                    .about(*subject),
            ),
            Some(bag) => {
                if let Some(there) = space::place_of(sim, bag).filter(|p| Some(*p) != here) {
                    out.push(
                        ActionRequest::new("base:go")
                            .target(there)
                            .param("purpose", HOMEWORK),
                    );
                }
            }
            None => {}
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<School>("society:School")?;
    sim.component::<Subject>("society:Subject")?;
    sim.component::<Class>("society:Class")?;
    sim.component::<Enrolled>("society:Enrolled")?;
    sim.component::<Learning>("society:Learning")?;
    sim.component::<Reports>("society:Reports")?;
    sim.component::<Schoolwork>("society:Schoolwork")?;
    sim.observable::<ReportCard>("society:ReportCard")?;
    sim.observable::<Absent>("society:Absent")?;
    sim.observable::<Graduated>("society:Graduated")?;

    agency::define(
        sim,
        ActionDef::new("society:attend")
            .of(USE)
            .by(&["base:Place"])
            .when(|sim, actor, room| {
                enrolment(sim, actor)
                    .and_then(|e| class(sim, e.class))
                    .is_some_and(|c| c.room == room)
            })
            .form(
                worldsim_base::form::Form::new()
                    .target("in", &["base:Place"])
                    .refs(
                        worldsim_base::form::Slot::object("class", &["society:Class"]).optional(),
                    ),
            )
            .infer(|sim, actor, req| {
                if req.refs.is_empty()
                    && let Some(e) = enrolment(sim, actor)
                {
                    req.refs.push(e.class);
                }
            })
            .wakeable()
            .clock_bound()
            .validate(validate_attend)
            .duration(|sim, _, req, _| session_left(sim, req.refs[0]))
            .effect(|sim, actor, req, _| {
                if let Some(d) = agency::doing(sim, actor) {
                    let ms = sim.now().since(d.step_started).0;
                    lesson(sim, actor, req.refs[0], ms);
                }
                let on = class(sim, req.refs[0])
                    .and_then(|c| school(sim, c.school))
                    .is_some_and(|s| in_session(&s, sim.now()));
                if on { Step::Continue } else { Step::Done }
            })
            .on_interrupt(|sim, actor, req, elapsed| {
                if let Some(c) = req.refs.first() {
                    lesson(sim, actor, *c, elapsed.0);
                }
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("society:study")
            .of(USE)
            .by(&["society:Schoolwork"])
            .in_hand()
            .done_in(&[
                "base:room/bedroom",
                "base:room/study",
                "base:room/dining_room",
                "base:room/kitchen",
                "base:room/living_room",
                "base:room/classroom",
                "base:room/reading_room",
            ])
            .when(|sim, actor, bag| {
                bag.view(&sim.world)
                    .try_cloned::<&Schoolwork>()
                    .is_some_and(|w| w.pupil == actor)
            })
            .form(
                worldsim_base::form::Form::new()
                    .object("schoolwork", &["society:Schoolwork"])
                    .refs(worldsim_base::form::Slot::object(
                        "subject",
                        &["society:Subject"],
                    )),
            )
            .wakeable()
            .clock_bound()
            .validate(|sim, actor, req| {
                let [subject] = req.refs.as_slice() else {
                    return Err(Refusal::new("base:bad_request", "expects refs [subject]"));
                };
                if !subject.view(&sim.world).has(Subject::id()) {
                    return Err(Refusal::new(
                        "society:not_a_subject",
                        life::display_name(sim, *subject),
                    ));
                }
                if !is_enrolled(sim, actor) {
                    return Err(Refusal::new("society:not_enrolled", "not at school"));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(40))
            .effect(|sim, actor, req, _| {
                if let Some(s) = enrolment(sim, actor)
                    .and_then(|e| class(sim, e.class))
                    .and_then(|c| school(sim, c.school))
                {
                    learn(sim, actor, req.refs[0], 40.0 / 60.0, &s, 0.5);
                }
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, propose);
    decide::add_appraiser(sim, |sim, actor, req| {
        let purpose = req.params.get("purpose").and_then(|p| p.as_str());
        match (req.kind(), purpose) {
            ("society:attend", _) => 1.4,
            ("base:go", Some("society:school")) => 1.3,
            // Fetching the schoolbag is worth what the homework is, before the walk.
            ("base:go", Some(HOMEWORK)) => {
                let age = life::age_years(sim, actor).unwrap_or(10) as f64;
                0.45 - (age - 10.0).abs() * 0.01
            }
            // Homework is done grudgingly, and less the older and busier the pupil.
            ("society:study", _) => {
                let age = life::age_years(sim, actor).unwrap_or(10) as f64;
                0.35 - (age - 10.0).abs() * 0.01
            }
            _ => 0.0,
        }
    });
    Ok(())
}

/// Whether `who` is a pupil (or nursery child) of the school `school_e`.
pub fn attends(sim: &Sim, who: Ent, school_e: Ent) -> bool {
    enrolment(sim, who)
        .and_then(|e| class(sim, e.class))
        .is_some_and(|c| c.school == school_e)
}
