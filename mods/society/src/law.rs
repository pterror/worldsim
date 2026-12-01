//! Laws, minimally enforced.
//!
//! What is illegal is what a place's norms judge [`Judgment::Illegal`] (theft, trespass, public sex,
//! exposure before children, …). A [`Law`] (setting content) gives the penalty for a conduct class. An
//! offence is only ever dealt with if someone saw it: its victim, a police officer on duty, or a witness
//! who chooses to report it. After a delay the offender is charged: a fine (larger for each previous
//! offence of the kind), restitution to the victim, stolen goods recovered, and an entry on their record.
//! What they cannot pay becomes debt, taken from their wages.
//!
//! Truancy is the one offence that is noticed without a witness: parents of a child who misses too many
//! school days in a term are fined.

use crate::money;
use crate::norms::{Judgment, NormBreach};
use crate::{business, household, jobs, property};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::ActionRequest;
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, calendar, life, space};
use worldsim_engine::{Duration, Ent, EventKind, Sim, Time};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Law {
    pub class: String,
    pub fine_cents: i64,
    /// Chance an ordinary witness reports it, in thousandths.
    #[serde(default)]
    pub report_permille: u32,
    /// Hours from report to charge.
    #[serde(default = "day")]
    pub delay_hours: u64,
    /// For offences that build up (absences), how many make one.
    #[serde(default)]
    pub after: u32,
}

fn day() -> u64 {
    24
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Charge {
    pub class: String,
    #[serde(with = "calendar::serde_time")]
    pub due: Time,
    /// Things taken, to recover or make good.
    #[serde(default)]
    pub items: Vec<(Ent, Ent, i64)>,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Charges {
    pub pending: Vec<Charge>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Offence {
    pub class: String,
    #[serde(with = "calendar::serde_time")]
    pub at: Time,
    pub fine_cents: i64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Record {
    pub offences: Vec<Offence>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Debt {
    pub to: Ent,
    pub cents: i64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Debts {
    pub list: Vec<Debt>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Reported {
    pub offender: Ent,
    pub class: String,
    pub by: Ent,
}

#[derive(Serialize, Clone, Debug)]
pub struct Charged {
    pub offender: Ent,
    pub class: String,
    pub fine_cents: i64,
    pub previous: u32,
}

struct ChargeKind(EventKind);

pub fn law(sim: &Sim, class: &str) -> Option<Law> {
    let mut found = None;
    sim.world.each_entity::<&Law>(|_, l| {
        if l.class == class && found.is_none() {
            found = Some(l.clone());
        }
    });
    found
}

fn victims(sim: &Sim, offender: Ent, action: Option<&ActionRequest>, place: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    let mut owners = Vec::new();
    if let Some(a) = action {
        owners.extend(a.targets.iter().filter_map(|t| property::owner_of(sim, *t)));
    }
    owners.extend(property::possessor(sim, place));
    for o in owners {
        if o == offender {
            continue;
        }
        if life::is_person(sim, o) {
            out.push(o);
        } else {
            out.extend(space::contents(sim, place).into_iter().filter(|p| {
                *p != offender && life::is_person(sim, *p) && property::acts_for(sim, *p, o)
            }));
        }
    }
    out
}

fn on_breach(sim: &mut Sim, b: &NormBreach) {
    if b.judgment != Judgment::Illegal {
        return;
    }
    let victims = victims(sim, b.who, b.action.as_ref(), b.place);
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0x1a3, b.who.0, b.at.0 as u64]);
    for class in &b.classes {
        let Some(l) = law(sim, class) else { continue };
        let reporter = b.witnesses.iter().copied().find(|w| {
            victims.contains(w)
                || is_police_on_duty(sim, *w)
                || (life::is_adult(sim, *w) && rng.below(1000) < l.report_permille as u64)
        });
        let Some(by) = reporter else { continue };
        let items = match &b.action {
            Some(a) if matches!(class.as_str(), "use_others" | "theft") => a
                .targets
                .iter()
                .filter_map(|t| {
                    property::owner_of(sim, *t).map(|o| (*t, o, property::value_cents(sim, *t)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let due = sim.now() + Duration::hours(l.delay_hours);
        let mut c = b
            .who
            .view(&sim.world)
            .try_cloned::<&Charges>()
            .unwrap_or_default();
        c.pending.push(Charge {
            class: class.clone(),
            due,
            items,
        });
        b.who.view(&sim.world).set(c);
        let kind = sim.res::<ChargeKind>().0;
        sim.schedule(due, kind, b.who.0, 0);
        sim.emit(Reported {
            offender: b.who,
            class: class.clone(),
            by,
        });
    }
}

fn is_police_on_duty(sim: &Sim, who: Ent) -> bool {
    worldsim_base::agency::doing(sim, who).is_some_and(|d| {
        d.request.action == "society:work"
            && d.request
                .refs
                .first()
                .and_then(|p| jobs::position(sim, *p))
                .is_some_and(|p| p.duty == "police")
    })
}

/// Where recovered goods go back to: the owner's home or premises.
fn return_to(sim: &Sim, owner: Ent) -> Option<Ent> {
    if let Some(b) = business::business(sim, owner) {
        return b.premises.first().copied();
    }
    if owner.view(&sim.world).has(household::Household::id()) {
        return household::home(sim, owner);
    }
    if life::is_person(sim, owner) {
        return household::home_of(sim, owner);
    }
    None
}

fn add_debt(sim: &Sim, who: Ent, to: Ent, cents: i64) {
    if cents <= 0 {
        return;
    }
    let mut d = who
        .view(&sim.world)
        .try_cloned::<&Debts>()
        .unwrap_or_default();
    match d.list.iter_mut().find(|x| x.to == to) {
        Some(x) => x.cents += cents,
        None => d.list.push(Debt { to, cents }),
    }
    who.view(&sim.world).set(d);
}

/// Charges `who` for an offence of `class` now: fine, restitution, record.
pub fn charge(sim: &mut Sim, who: Ent, class: &str, items: &[(Ent, Ent, i64)]) {
    let Some(l) = law(sim, class) else { return };
    let mut record = who
        .view(&sim.world)
        .try_cloned::<&Record>()
        .unwrap_or_default();
    let previous = record.offences.iter().filter(|o| o.class == class).count() as u32;
    let fine = l.fine_cents * (1 + previous as i64);
    let treasury = money::treasury(sim);
    let paid = money::transfer_upto(sim, who, treasury, fine, "society:fine");
    add_debt(sim, who, treasury, fine - paid);
    for &(item, owner, value) in items {
        if sim.is_alive(item) {
            property::set_owner(sim, item, owner);
            if let Some(to) = return_to(sim, owner) {
                space::put_in(sim, item, to);
            }
        } else {
            let paid = money::transfer_upto(sim, who, owner, value, "society:restitution");
            add_debt(sim, who, owner, value - paid);
        }
    }
    let at = sim.now();
    record.offences.push(Offence {
        class: class.to_string(),
        at,
        fine_cents: fine,
    });
    who.view(&sim.world).set(record);
    sim.emit(Charged {
        offender: who,
        class: class.to_string(),
        fine_cents: fine,
        previous,
    });
}

fn on_charge_due(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) {
        return;
    }
    let Some(mut c) = who.view(&sim.world).try_cloned::<&Charges>() else {
        return;
    };
    let now = sim.now();
    let (due, later): (Vec<Charge>, Vec<Charge>) = c.pending.drain(..).partition(|x| x.due <= now);
    c.pending = later;
    if c.pending.is_empty() {
        who.view(&sim.world).remove(Charges::id());
    } else {
        who.view(&sim.world).set(c);
    }
    for ch in due {
        charge(sim, who, &ch.class, &ch.items);
    }
}

/// Takes up to a fifth of `income` towards `who`'s debts.
pub fn collect_debts(sim: &mut Sim, who: Ent, income: i64) {
    let Some(mut d) = who.view(&sim.world).try_cloned::<&Debts>() else {
        return;
    };
    let mut budget = income / 5;
    for debt in d.list.iter_mut() {
        if budget <= 0 {
            break;
        }
        let paid = money::transfer_upto(sim, who, debt.to, debt.cents.min(budget), "society:debt");
        debt.cents -= paid;
        budget -= paid;
    }
    d.list.retain(|x| x.cents > 0);
    if d.list.is_empty() {
        who.view(&sim.world).remove(Debts::id());
    } else {
        who.view(&sim.world).set(d);
    }
}

/// A pupil's absences this term reached `absences`: their guardians are fined when it reaches the law's
/// threshold.
pub fn truancy(sim: &mut Sim, pupil: Ent, absences: u32) {
    let Some(l) = law(sim, "truancy") else { return };
    if l.after == 0 || absences != l.after || life::is_adult(sim, pupil) {
        return;
    }
    let guardians: Vec<Ent> = household::household_of(sim, pupil)
        .map(|h| household::adults(sim, h))
        .unwrap_or_default()
        .into_iter()
        .filter(|a| household::is_guardian(sim, *a, pupil))
        .collect();
    for g in guardians.into_iter().take(1) {
        charge(sim, g, "truancy", &[]);
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Law>("society:Law")?;
    sim.component::<Charges>("society:Charges")?;
    sim.component::<Record>("society:Record")?;
    sim.component::<Debts>("society:Debts")?;
    sim.observable::<Reported>("society:Reported")?;
    sim.observable::<Charged>("society:Charged")?;
    let kind = sim.on_event("society:charge", |sim, ev| {
        on_charge_due(sim, Ent(ev.subject))
    })?;
    sim.insert_res(ChargeKind(kind));
    sim.subscribe::<NormBreach>(on_breach);
    Ok(())
}
