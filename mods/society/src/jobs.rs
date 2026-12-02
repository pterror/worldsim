//! Jobs: positions at employers, shifts, work, wages, hiring and dismissal.
//!
//! A [`Position`] is an entity (defined in data) at an employer: a title, a workplace, shifts, an hourly
//! wage, how many people it takes, and a duty that says what work there does for the rest of the world
//! (`sell` staffs a shop's till, `teach` runs lessons, `care` minds children). People hold positions in
//! [`Jobs`]; a coarse population holds them as counts (see [`crate::coarse`]).
//!
//! Work is the action `society:work`, at the workplace during a shift. Hours worked are paid weekly, with
//! income tax to the treasury and a share to the worker's household. Someone who works less than half
//! their shifts two weeks running is dismissed. Unemployed adults look for vacancies and apply.

use crate::clock::{self, Shift};
use crate::coarse;
use crate::household;
use crate::money;
use crate::{Economy, business, school};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::{Refusal, decide, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Position {
    pub employer: Ent,
    /// Display only.
    pub title: String,
    pub workplace: Ent,
    pub wage_cents_per_hour: i64,
    pub shifts: Vec<Shift>,
    #[serde(default = "one")]
    pub openings: u32,
    /// What the work does: `sell`, `teach`, `care`, `police`, or anything another mod reads.
    #[serde(default)]
    pub duty: String,
    #[serde(default = "sixteen")]
    pub min_age: i64,
}

fn one() -> u32 {
    1
}
fn sixteen() -> i64 {
    16
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Employment {
    pub position: Ent,
    #[serde(default, with = "worldsim_base::calendar::serde_time")]
    pub since: Time,
    /// Worked and not yet paid.
    #[serde(default)]
    pub worked_ms: u64,
    /// Consecutive pay weeks with less than half the shifts worked.
    #[serde(default)]
    pub missed_weeks: u32,
    /// On leave (parental, sick) until then; leave is not absence.
    #[serde(default)]
    pub leave_until: Option<i64>,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Jobs {
    pub list: Vec<Employment>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Hired {
    pub who: Ent,
    pub position: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct JobEnded {
    pub who: Ent,
    pub position: Ent,
    /// `society:quit` or `society:dismissed`.
    pub reason: String,
}

pub fn position(sim: &Sim, p: Ent) -> Option<Position> {
    if !sim.is_alive(p) {
        return None;
    }
    p.view(&sim.world).try_cloned::<&Position>()
}

pub fn jobs(sim: &Sim, who: Ent) -> Vec<Employment> {
    if !sim.is_alive(who) {
        return Vec::new();
    }
    who.view(&sim.world)
        .try_cloned::<&Jobs>()
        .map(|j| j.list)
        .unwrap_or_default()
}

fn set_jobs(sim: &Sim, who: Ent, list: Vec<Employment>) {
    if list.is_empty() {
        who.view(&sim.world).remove(Jobs::id());
    } else {
        who.view(&sim.world).set(Jobs { list });
    }
}

pub fn holds(sim: &Sim, who: Ent, pos: Ent) -> bool {
    jobs(sim, who).iter().any(|e| e.position == pos)
}

pub fn works_for(sim: &Sim, who: Ent, employer: Ent) -> bool {
    jobs(sim, who)
        .iter()
        .any(|e| position(sim, e.position).is_some_and(|p| p.employer == employer))
}

/// Individuals holding `pos`.
pub fn holders(sim: &Sim, pos: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Jobs>(|e, j| {
        if j.list.iter().any(|x| x.position == pos) {
            out.push(Ent::from(e));
        }
    });
    out
}

pub fn vacancies(sim: &Sim, pos: Ent) -> u32 {
    let Some(p) = position(sim, pos) else {
        return 0;
    };
    p.openings
        .saturating_sub(holders(sim, pos).len() as u32 + coarse::jobs_held(sim, pos))
}

/// The position `who` holds at workplace `place`, if any.
pub fn held_at(sim: &Sim, who: Ent, place: Ent) -> Option<Ent> {
    jobs(sim, who)
        .into_iter()
        .map(|e| e.position)
        .find(|p| position(sim, *p).is_some_and(|x| x.workplace == place))
}

/// The positions open at workplace `place` that `who` could apply for.
fn open_at(sim: &Sim, who: Ent, place: Ent) -> Vec<Ent> {
    let age = life::age_years(sim, who).unwrap_or(0);
    all_positions(sim)
        .into_iter()
        .filter(|(pe, p)| {
            p.workplace == place
                && p.min_age <= age
                && !holds(sim, who, *pe)
                && vacancies(sim, *pe) > 0
        })
        .map(|(pe, _)| pe)
        .collect()
}

/// The position a request at a workplace is about: the one it names, or else `pick`'s.
fn infer_position(req: &mut ActionRequest, pick: Option<Ent>) {
    if req.refs.is_empty()
        && let Some(p) = pick
    {
        req.refs.push(p);
    }
}

pub fn all_positions(sim: &Sim) -> Vec<(Ent, Position)> {
    let mut out = Vec::new();
    sim.world
        .each_entity::<&Position>(|e, p| out.push((Ent::from(e), p.clone())));
    out.sort_by_key(|(e, _)| *e);
    out
}

fn on_leave(e: &Employment, t: Time) -> bool {
    e.leave_until.is_some_and(|u| u > t.0)
}

pub fn grant_leave(sim: &Sim, who: Ent, until: Time) {
    let mut list = jobs(sim, who);
    if list.is_empty() {
        return;
    }
    for e in list.iter_mut() {
        e.leave_until = Some(until.0);
    }
    set_jobs(sim, who, list);
}

/// How early people set off for, or may start, a shift.
pub const LEAD: Duration = Duration::mins(40);

/// The shift `who` should be at now (or within [`LEAD`]): the position and when the shift ends.
pub fn due_at_work(sim: &Sim, who: Ent, t: Time) -> Option<(Ent, Position, Time)> {
    for e in jobs(sim, who) {
        if on_leave(&e, t) {
            continue;
        }
        let Some(p) = position(sim, e.position) else {
            continue;
        };
        if let Some(end) = clock::running(&p.shifts, t) {
            return Some((e.position, p, end));
        }
        if let Some(start) = clock::next_start(&p.shifts, t)
            && start.since(t) <= LEAD
        {
            let end = clock::running(&p.shifts, start).unwrap_or(start);
            return Some((e.position, p, end));
        }
    }
    None
}

/// Whether some holder of a position of `employer` with this duty is covering it now (working, at
/// `place` if given), or a coarse population holds such a post.
pub fn duty_covered(sim: &Sim, employer: Ent, duty: &str, place: Option<Ent>) -> bool {
    let now = sim.now();
    let fits = |p: &Position| {
        p.employer == employer && p.duty == duty && place.is_none_or(|pl| pl == p.workplace)
    };
    let mut posts: Vec<(Ent, bool)> = Vec::new();
    sim.world.each_entity::<&Position>(|e, p| {
        if fits(p) {
            posts.push((Ent::from(e), clock::running(&p.shifts, now).is_some()));
        }
    });
    if posts
        .iter()
        .any(|(pe, on)| *on && coarse::jobs_held(sim, *pe) > 0)
    {
        return true;
    }
    if posts.is_empty() {
        return false;
    }
    let mut working = false;
    sim.world.each_entity::<&agency::Doing>(|_, d| {
        working = working
            || d.request.kind() == "society:work"
                && d.request
                    .refs
                    .first()
                    .is_some_and(|pe| posts.iter().any(|(x, _)| x == pe));
    });
    working
}

/// Expected monthly pay from all jobs, before tax.
pub fn monthly_income(sim: &Sim, who: Ent) -> i64 {
    jobs(sim, who)
        .iter()
        .filter_map(|e| position(sim, e.position))
        .map(|p| {
            let weekly: u64 = p
                .shifts
                .iter()
                .map(|s| s.length().0 * s.days.count() as u64)
                .sum();
            (weekly as i128 * p.wage_cents_per_hour as i128 * 52 / 12 / 3_600_000) as i64
        })
        .sum()
}

fn accrue(sim: &Sim, who: Ent, pos: Ent, ms: u64) {
    let mut list = jobs(sim, who);
    if let Some(e) = list.iter_mut().find(|e| e.position == pos) {
        e.worked_ms += ms;
        set_jobs(sim, who, list);
    }
}

fn validate_work(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let [pos] = req.refs.as_slice() else {
        return Err(Refusal::new("base:bad_request", "expects refs [position]"));
    };
    if position(sim, *pos).is_none_or(|p| req.targets.first() != Some(&p.workplace)) {
        return Err(Refusal::new(
            "society:not_employed",
            life::display_name(sim, *pos),
        ));
    }
    let emp = jobs(sim, actor)
        .into_iter()
        .find(|e| e.position == *pos)
        .ok_or_else(|| Refusal::new("society:not_employed", life::display_name(sim, *pos)))?;
    let p = position(sim, *pos)
        .ok_or_else(|| Refusal::new("society:not_employed", life::display_name(sim, *pos)))?;
    if space::place_of(sim, actor) != Some(p.workplace) {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, p.workplace),
        ));
    }
    let now = sim.now();
    if on_leave(&emp, now) {
        return Err(Refusal::new("society:on_leave", "on leave"));
    }
    let soon = clock::next_start(&p.shifts, now).is_some_and(|s| s.since(now) <= LEAD);
    let ending = agency::doing(sim, actor).is_some_and(|d| d.request.kind() == "society:work")
        && clock::running(&p.shifts, crate::school::just_before(now)).is_some();
    if clock::running(&p.shifts, now).is_none() && !soon && !ending {
        return Err(Refusal::new("society:off_shift", "not a shift"));
    }
    Ok(())
}

fn work_step(sim: &Sim, req: &ActionRequest) -> Duration {
    let now = sim.now();
    let Some(p) = req.refs.first().and_then(|pe| position(sim, *pe)) else {
        return Duration::mins(1);
    };
    let end = clock::running(&p.shifts, now)
        .or_else(|| clock::next_start(&p.shifts, now))
        .unwrap_or(now);
    end.since(now)
        .min(Duration::hours(1))
        .max(Duration::mins(1))
}

/// Weekly pay, run at the end of each week for every position.
pub(crate) fn payroll(sim: &mut Sim, week_end: Time) {
    let econ = sim.single::<Economy>().clone();
    let week_start = Time(week_end.0 - 7 * clock::MS_PER_DAY);
    let positions = all_positions(sim);
    let mut revenue: Vec<(Ent, u64)> = Vec::new();
    for (pe, p) in &positions {
        let scheduled: u64 = p
            .shifts
            .iter()
            .map(|s| s.overlap(week_start, week_end).0)
            .sum();
        let pay = |ms: u64| (ms as i128 * p.wage_cents_per_hour as i128 / 3_600_000) as i64;
        for who in holders(sim, *pe) {
            let mut list = jobs(sim, who);
            let Some(idx) = list.iter().position(|e| e.position == *pe) else {
                continue;
            };
            let worked = list[idx].worked_ms;
            list[idx].worked_ms = 0;
            let excused = on_leave(&list[idx], week_end);
            if !excused && scheduled > 0 && worked * 2 < scheduled {
                list[idx].missed_weeks += 1;
            } else {
                list[idx].missed_weeks = 0;
            }
            let dismissed = list[idx].missed_weeks >= 2;
            if dismissed {
                list.remove(idx);
            }
            set_jobs(sim, who, list);
            revenue.push((p.employer, worked));
            pay_wage(sim, &econ, p.employer, who, pay(worked));
            if dismissed {
                sim.emit(JobEnded {
                    who,
                    position: *pe,
                    reason: "society:dismissed".into(),
                });
            }
        }
        for (pop, n) in coarse::holders_of(sim, *pe) {
            // A coarse workforce works its shifts with ordinary absence.
            let worked = scheduled * n as u64 * 95 / 100;
            revenue.push((p.employer, worked));
            pay_wage(sim, &econ, p.employer, pop, pay(worked));
        }
    }
    for (b, ms) in revenue {
        let rate = business::business(sim, b)
            .map(|x| x.revenue_cents_per_hour)
            .unwrap_or(0);
        if rate > 0 && ms > 0 {
            let cents = (ms as i128 * rate as i128 / 3_600_000) as i64;
            money::transfer(sim, econ.outside, b, cents, "society:revenue").ok();
        }
    }
}

fn pay_wage(sim: &mut Sim, econ: &Economy, employer: Ent, to: Ent, gross: i64) {
    if gross <= 0 {
        return;
    }
    let paid = money::transfer_upto(sim, employer, to, gross, "society:wage");
    let tax = money::permille(paid, econ.income_tax_permille);
    money::transfer_upto(sim, to, econ.treasury, tax, "society:income_tax");
    crate::law::collect_debts(sim, to, paid - tax);
    if let Some(h) = household::household_of(sim, to)
        && household::members(sim, h).len() > 1
    {
        let share = money::permille(paid - tax, econ.household_share_permille);
        money::transfer_upto(sim, to, h, share, "society:housekeeping");
    }
}

fn hire(sim: &mut Sim, who: Ent, pos: Ent) {
    let mut list = jobs(sim, who);
    list.push(Employment {
        position: pos,
        since: sim.now(),
        ..Default::default()
    });
    set_jobs(sim, who, list);
    sim.emit(Hired { who, position: pos });
}

pub fn end_job(sim: &mut Sim, who: Ent, pos: Ent, reason: &str) {
    let mut list = jobs(sim, who);
    let before = list.len();
    list.retain(|e| e.position != pos);
    if list.len() != before {
        set_jobs(sim, who, list);
        sim.emit(JobEnded {
            who,
            position: pos,
            reason: reason.to_string(),
        });
    }
}

/// Whether `who` is looking for work: an adult below pension age, not at school, without a job.
pub fn seeking(sim: &Sim, who: Ent) -> bool {
    let age = life::age_years(sim, who).unwrap_or(0);
    age >= life::ADULT_AGE_YEARS
        && age < sim.single::<Economy>().pension_age
        && jobs(sim, who).is_empty()
        && !school::is_enrolled(sim, who)
}

fn propose(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    let now = sim.now();
    let here = space::place_of(sim, actor);
    if let Some((pos, p, _)) = due_at_work(sim, actor, now) {
        if here == Some(p.workplace) {
            out.push(
                ActionRequest::using("society:work")
                    .target(p.workplace)
                    .about(pos),
            );
        } else {
            out.push(
                ActionRequest::new("base:go")
                    .target(p.workplace)
                    .param("purpose", "society:work"),
            );
        }
        return;
    }
    if seeking(sim, actor)
        && (9 * 60..17 * 60).contains(&clock::minute_of_day(now))
        && clock::weekday(now) < 5
    {
        let age = life::age_years(sim, actor).unwrap_or(0);
        let open = all_positions(sim).into_iter().find(|(pe, p)| {
            p.min_age <= age && vacancies(sim, *pe) > 0 && p.wage_cents_per_hour > 0
        });
        if let Some((pe, p)) = open {
            if here == Some(p.workplace) {
                out.push(
                    ActionRequest::using("society:apply")
                        .target(p.workplace)
                        .about(pe),
                );
            } else {
                out.push(
                    ActionRequest::new("base:go")
                        .target(p.workplace)
                        .param("purpose", "society:job_search"),
                );
            }
        }
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Position>("society:Position")?;
    sim.component::<Jobs>("society:Jobs")?;
    sim.observable::<Hired>("society:Hired")?;
    sim.observable::<JobEnded>("society:JobEnded")?;

    agency::define(
        sim,
        ActionDef::new("society:work")
            .of(USE)
            .by(&["base:Place"])
            .when(|sim, actor, place| held_at(sim, actor, place).is_some())
            .form(
                worldsim_base::form::Form::new()
                    .target("at", &["base:Place"])
                    .refs(worldsim_base::form::Slot::new("as", &["society:Position"]).optional()),
            )
            .infer(|sim, actor, req| {
                let held = req.targets.first().and_then(|w| held_at(sim, actor, *w));
                infer_position(req, held);
            })
            .wakeable()
            .clock_bound()
            .validate(validate_work)
            .duration(|sim, _, req, _| work_step(sim, req))
            .effect(|sim, actor, req, _| {
                let pos = req.refs[0];
                if let Some(d) = agency::doing(sim, actor) {
                    let ms = sim.now().since(d.step_started).0;
                    accrue(sim, actor, pos, ms);
                }
                let shift_on = position(sim, pos)
                    .is_some_and(|p| clock::running(&p.shifts, sim.now()).is_some());
                if shift_on { Step::Continue } else { Step::Done }
            })
            .on_interrupt(|sim, actor, req, elapsed| {
                if let Some(pos) = req.refs.first() {
                    accrue(sim, actor, *pos, elapsed.0);
                }
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("society:apply")
            .of(USE)
            .by(&["base:Place"])
            .when(|sim, _, place| {
                all_positions(sim)
                    .iter()
                    .any(|(pe, p)| p.workplace == place && vacancies(sim, *pe) > 0)
            })
            .form(
                worldsim_base::form::Form::new()
                    .target("at", &["base:Place"])
                    .refs(worldsim_base::form::Slot::new("for", &["society:Position"]).optional()),
            )
            .infer(|sim, actor, req| {
                let open = req
                    .targets
                    .first()
                    .and_then(|w| open_at(sim, actor, *w).first().copied());
                infer_position(req, open);
            })
            .validate(|sim, actor, req| {
                let [pos] = req.refs.as_slice() else {
                    return Err(Refusal::new("society:no_vacancy", "no job open here"));
                };
                let p = position(sim, *pos).ok_or_else(|| {
                    Refusal::new("society:no_such_job", life::display_name(sim, *pos))
                })?;
                if req.targets.first() != Some(&p.workplace) {
                    return Err(Refusal::new("society:no_such_job", p.title));
                }
                if holds(sim, actor, *pos) {
                    return Err(Refusal::new("society:already_employed", p.title));
                }
                if life::age_years(sim, actor).unwrap_or(0) < p.min_age {
                    return Err(Refusal::new("society:too_young", p.title));
                }
                if vacancies(sim, *pos) == 0 {
                    return Err(Refusal::new("society:no_vacancy", p.title));
                }
                if space::place_of(sim, actor) != Some(p.workplace) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, p.workplace),
                    ));
                }
                Ok(())
            })
            .duration(|_, _, _, _| Duration::mins(20))
            .effect(|sim, actor, req, _| {
                let pos = req.refs[0];
                if vacancies(sim, pos) > 0 && !holds(sim, actor, pos) {
                    hire(sim, actor, pos);
                }
                Step::Done
            }),
    )?;

    agency::define(
        sim,
        ActionDef::new("society:quit")
            .of(USE)
            .by(&["base:Place"])
            .when(|sim, actor, place| held_at(sim, actor, place).is_some())
            .form(
                worldsim_base::form::Form::new()
                    .target("at", &["base:Place"])
                    .refs(worldsim_base::form::Slot::new("as", &["society:Position"]).optional()),
            )
            .infer(|sim, actor, req| {
                let held = req.targets.first().and_then(|w| held_at(sim, actor, *w));
                infer_position(req, held);
            })
            .validate(|sim, actor, req| match req.refs.as_slice() {
                [pos]
                    if holds(sim, actor, *pos)
                        && space::place_of(sim, actor) == req.targets.first().copied() =>
                {
                    Ok(())
                }
                _ => Err(Refusal::new(
                    "society:not_employed",
                    "expects refs [position held]",
                )),
            })
            .duration(|_, _, _, _| Duration::mins(5))
            .effect(|sim, actor, req, _| {
                end_job(sim, actor, req.refs[0], "society:quit");
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, propose);
    // Work comes first during a shift; only a pressing need outweighs it.
    decide::add_appraiser(sim, |_, _, req| {
        let purpose = req.params.get("purpose").and_then(|p| p.as_str());
        match (req.kind(), purpose) {
            ("society:work", _) => 1.4,
            ("base:go", Some("society:work")) => 1.3,
            ("society:apply", _) => 0.7,
            ("base:go", Some("society:job_search")) => 0.3,
            _ => 0.0,
        }
    });
    Ok(())
}
