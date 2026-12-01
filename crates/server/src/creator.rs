//! The character creator: everything a new person can be made from, and making them the way the world
//! makes anyone.
//!
//! [`offer`] lists the choices as data, each with how it reads (labels, colours, icons), gathered from the
//! areas that own them: base's body plans, names and pronouns, the body's looks and frame
//! ([`worldsim_body::chosen`]), the mind's personality traits ([`worldsim_mind::TRAITS`]) and society's
//! households and homes to let. [`create`] makes a person from a [`Spec`]: each area checks and sets what
//! the spec chooses through its own creation interface before they appear, and every mod then invents the
//! rest when they appear, exactly as for anyone refined from a population. Whatever the spec leaves out
//! is drawn; its `seed` varies the birth instant within the chosen age and the name, and everything a
//! body invents is keyed on the birth instant, so another seed is another person.

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use worldsim_base::body::BodyPlan;
use worldsim_base::life::{self, PersonName, Pronouns};
use worldsim_base::population::{NamePool, Population};
use worldsim_base::rng::Rng;
use worldsim_base::{
    PersonSpec, WorldStart, calendar, create_person, perceive, setup_person, space,
};
use worldsim_body::chosen::{self, Placed};
use worldsim_body::looks::Texture;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time, Until};
use worldsim_mind::ChosenTraits;
use worldsim_society::{household, money, property};

use crate::protocol::{EntArg, resolve};

const YEAR_MS: f64 = 365.2425 * 86_400_000.0;
/// The oldest age offered.
pub const MAX_AGE: u32 = 100;

fn name_of(sim: &Sim, e: Ent) -> Value {
    json!(sim.defs.name_of(e))
}

fn pronoun_label(p: &Pronouns) -> String {
    format!("{}/{}", p.subj, p.obj)
}

/// The body plans people in this world have: those of people, of population cohorts and of the name pool.
fn plans(sim: &Sim) -> Vec<Ent> {
    let mut set = BTreeSet::new();
    sim.world.each_entity::<&worldsim_base::body::Body>(|e, b| {
        if e.has(life::Person::id()) {
            set.insert(b.plan);
        }
    });
    sim.world.each_entity::<&Population>(|_, p| {
        set.extend(p.cohorts.iter().map(|c| c.plan));
    });
    if let Some(pool) = sim.world.try_cloned::<&NamePool>() {
        set.extend(pool.given.iter().map(|g| g.plan));
    }
    let mut out: Vec<Ent> = set
        .into_iter()
        .filter(|p| sim.is_alive(*p) && p.view(&sim.world).try_cloned::<&BodyPlan>().is_some())
        .collect();
    out.sort_by_key(|p| sim.defs.name_of(*p).map(str::to_string));
    out
}

/// The pronoun sets offered: each plan's, then "they".
fn pronoun_sets(sim: &Sim) -> Vec<Pronouns> {
    let mut out: Vec<Pronouns> = Vec::new();
    for p in plans(sim) {
        if let Some(pr) = p.view(&sim.world).try_cloned::<&Pronouns>()
            && !out.contains(&pr)
        {
            out.push(pr);
        }
    }
    let they = Pronouns::default();
    if !out.iter().any(|p| p.subj == they.subj) {
        out.push(they);
    }
    out
}

fn given_names(sim: &Sim, plan: Ent) -> Vec<String> {
    sim.world
        .try_cloned::<&NamePool>()
        .and_then(|p| p.given.into_iter().find(|g| g.plan == plan))
        .map(|g| g.names)
        .unwrap_or_default()
}

/// Everything the creator offers, as data. Ages are in years, lengths in mm, money in cents.
pub fn offer(sim: &Sim) -> Value {
    let pronouns = pronoun_sets(sim);
    let plans: Vec<Value> = plans(sim)
        .into_iter()
        .map(|p| {
            let own = p.view(&sim.world).try_cloned::<&Pronouns>();
            let mut v = chosen::plan_offer(sim, p);
            v["id"] = json!(p.0);
            v["def"] = name_of(sim, p);
            v["label"] = json!(life::display_name(sim, p));
            v["pronouns"] = json!(own.and_then(|o| pronouns.iter().position(|x| *x == o)));
            v["given_names"] = json!(given_names(sim, p));
            v
        })
        .collect();
    let pronouns: Vec<Value> = pronouns
        .iter()
        .map(|p| json!({"label": pronoun_label(p), "set": p}))
        .collect();
    let mut out = chosen::offer(sim);
    out.insert("type".into(), json!("creator"));
    out.insert("plans".into(), json!(plans));
    out.insert("pronouns".into(), json!(pronouns));
    out.insert(
        "age".into(),
        json!({"min": 0, "max": MAX_AGE, "adult": life::ADULT_AGE_YEARS}),
    );
    out.insert("traits".into(), json!(worldsim_mind::TRAITS));
    out.insert(
        "family_names".into(),
        json!(
            sim.world
                .try_cloned::<&NamePool>()
                .map(|p| p.family)
                .unwrap_or_default()
        ),
    );
    out.insert("households".into(), json!(households(sim)));
    out.insert(
        "vacancies".into(),
        json!(household::vacancies(sim).into_iter().map(|(d, l)| json!({
            "id": d.0,
            "label": life::display_name(sim, d),
            "rent_cents": l.rent_cents_per_month,
            "rent": format!("{} a month", worldsim_society::views::price_words(l.rent_cents_per_month)),
            "deposit_cents": l.deposit_cents,
        })).collect::<Vec<_>>()),
    );
    Value::Object(out)
}

/// Households of individual people, named by their home and members as the town knows them.
fn households(sim: &Sim) -> Vec<Value> {
    let mut list = Vec::new();
    sim.world
        .each_entity::<&household::Household>(|e, _| list.push(Ent::from(e)));
    list.sort();
    list.into_iter()
        .filter_map(|h| {
            let members: Vec<Ent> = household::members(sim, h)
                .into_iter()
                .filter(|m| life::is_person(sim, *m))
                .collect();
            if members.is_empty() {
                return None;
            }
            let home = household::home(sim, h);
            let data = h.view(&sim.world).try_cloned::<&household::Household>()?;
            Some(json!({
                "id": h.0,
                "name": data.name,
                "home": home.map(|d| json!({"id": d.0, "label": life::display_name(sim, d)})),
                "members": members.iter().map(|m| json!({
                    "id": m.0,
                    "name": life::display_name(sim, *m),
                    "age": life::age_years(sim, *m),
                })).collect::<Vec<_>>(),
            }))
        })
        .collect()
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct PlacedSpec {
    pub def: EntArg,
    pub part: String,
    pub feature: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct DyeSpec {
    /// None keeps the hair its natural colour.
    pub shade: Option<EntArg>,
}

/// Where the new person lives.
#[derive(Deserialize, Default, Debug)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Home {
    /// No fixed home.
    #[default]
    None,
    /// Joins an existing household and moves into its home.
    Household { household: EntArg },
    /// Rents a vacant dwelling as a new household of their own.
    Dwelling { dwelling: EntArg },
}

/// A person to make. Every field left out is drawn as the world draws it.
#[derive(Deserialize, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Spec {
    /// Varies whatever is left to chance.
    pub seed: u64,
    pub plan: Option<EntArg>,
    pub pronouns: Option<Pronouns>,
    /// Age in whole years.
    pub age: Option<u32>,
    pub given: Option<String>,
    pub family: Option<String>,
    /// Standing height now, mm.
    pub height_mm: Option<f64>,
    /// Adult body mass index.
    pub bmi: Option<f64>,
    /// Scalp hair length now, mm.
    pub hair_mm: Option<f32>,
    pub skin: Option<EntArg>,
    /// Natural hair shade.
    pub hair: Option<EntArg>,
    /// One iris colour, or left and right.
    pub eyes: Option<Vec<EntArg>>,
    pub texture: Option<Texture>,
    pub cut: Option<EntArg>,
    pub style: Option<EntArg>,
    pub dye: Option<DyeSpec>,
    pub freckling: Option<f32>,
    pub birthmarks: Option<Vec<PlacedSpec>>,
    pub tattoos: Option<Vec<PlacedSpec>>,
    pub personality: ChosenTraits,
    pub home: Home,
}

/// What a creator made besides the person, to undo if they are discarded.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub person: Ent,
    /// A household made for them, with the dwelling it rents.
    pub household: Option<(Ent, Ent)>,
}

fn of_kind<T: ComponentId>(sim: &Sim, a: &EntArg, what: &str) -> Result<Ent, String> {
    let e = resolve(sim, a)?;
    if !e.view(&sim.world).has(T::id()) {
        return Err(format!("{a:?} is not a {what}"));
    }
    Ok(e)
}

fn opt(sim: &Sim, a: &Option<EntArg>) -> Result<Option<Ent>, String> {
    a.as_ref().map(|a| resolve(sim, a)).transpose()
}

fn placed(sim: &Sim, list: &Option<Vec<PlacedSpec>>) -> Result<Option<Vec<Placed>>, String> {
    list.as_ref()
        .map(|l| {
            l.iter()
                .map(|p| {
                    Ok(Placed {
                        def: resolve(sim, &p.def)?,
                        part: p.part.clone(),
                        feature: p.feature.clone(),
                    })
                })
                .collect()
        })
        .transpose()
}

/// The body's part of `spec`, with its entities resolved, for the body to check.
fn body_request(sim: &Sim, spec: &Spec) -> Result<chosen::Request, String> {
    Ok(chosen::Request {
        height_mm: spec.height_mm,
        bmi: spec.bmi,
        hair_mm: spec.hair_mm,
        skin: opt(sim, &spec.skin)?,
        hair: opt(sim, &spec.hair)?,
        eyes: spec
            .eyes
            .as_ref()
            .map(|l| l.iter().map(|a| resolve(sim, a)).collect())
            .transpose()?,
        texture: spec.texture,
        cut: opt(sim, &spec.cut)?,
        style: opt(sim, &spec.style)?,
        dye: spec.dye.as_ref().map(|d| opt(sim, &d.shade)).transpose()?,
        freckling: spec.freckling,
        birthmarks: placed(sim, &spec.birthmarks)?,
        tattoos: placed(sim, &spec.tattoos)?,
    })
}

/// A place anyone may be in with no home to go to: an unpossessed place outside any dwelling, the best
/// connected first.
fn public_place(sim: &Sim) -> Option<Ent> {
    let mut best: Option<(usize, Ent)> = None;
    sim.world
        .query::<()>()
        .with(space::Place::id())
        .build()
        .each_entity(|e, _| {
            let p = Ent::from(e);
            if property::dwelling_of(sim, p).is_some()
                || property::possessor(sim, p).is_some()
                || !space::sub_places(sim, p).is_empty()
            {
                return;
            }
            let n = space::exits(sim, p).len();
            if best.is_none_or(|(m, q)| n > m || (n == m && p < q)) {
                best = Some((n, p));
            }
        });
    best.map(|(_, p)| p)
}

/// Where someone moving into `dwelling` starts: its first place that holds no other places.
fn inside(sim: &Sim, dwelling: Ent) -> Ent {
    property::dwelling_places(sim, dwelling)
        .into_iter()
        .find(|p| space::sub_places(sim, *p).is_empty())
        .unwrap_or(dwelling)
}

/// Makes the person `spec` describes; see the module docs.
pub fn create(sim: &mut Sim, spec: &Spec) -> Result<Draft, String> {
    let plans = plans(sim);
    let plan = match &spec.plan {
        Some(a) => resolve(sim, a)?,
        None => *plans
            .first()
            .ok_or("this world has no body plans for people")?,
    };
    if !plans.contains(&plan) {
        return Err(format!("{:?} is not a body plan people have", spec.plan));
    }
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let mut rng = Rng::keyed(seed, &[0x00C2_EA7E, spec.seed]);
    let age = match spec.age {
        Some(a) if a > MAX_AGE => return Err(format!("ages go up to {MAX_AGE}")),
        Some(a) => a,
        None => 18 + rng.below(43) as u32,
    };
    let now = sim.now();
    let into_year = 0.01 + 0.98 * rng.unit();
    let born = Time(now.0 - ((age as f64 + into_year) * YEAR_MS) as i64);
    if calendar::age_years(born, now) != age as i64 {
        return Err(format!("cannot place a birthday {age} years back"));
    }
    let adult = age as i64 >= life::ADULT_AGE_YEARS;

    let body = chosen::check(sim, plan, age, &body_request(sim, spec)?, &mut rng)?;
    if let Some(p) = &spec.pronouns
        && !pronoun_sets(sim).contains(p)
    {
        return Err("those pronouns are not offered".into());
    }

    let pool = sim.world.try_cloned::<&NamePool>().unwrap_or_default();
    let given = match &spec.given {
        Some(g) if !g.trim().is_empty() => g.trim().to_string(),
        _ => rng
            .pick(&given_names(sim, plan))
            .cloned()
            .ok_or("no given name chosen, and none to draw")?,
    };
    let family = match &spec.family {
        Some(f) => f.trim().to_string(),
        None => rng.pick(&pool.family).cloned().unwrap_or_default(),
    };

    // Where they will live, checked before anyone is made.
    let (joining, renting) = match &spec.home {
        Home::None => (None, None),
        Home::Household { household: h } => {
            let h = of_kind::<household::Household>(sim, h, "household")?;
            (Some(h), None)
        }
        Home::Dwelling { dwelling: d } => {
            let d = resolve(sim, d)?;
            if !household::vacancies(sim).iter().any(|(v, _)| *v == d) {
                return Err("that home is not to let".into());
            }
            if !adult {
                return Err("only an adult can rent a home".into());
            }
            (None, Some(d))
        }
    };
    let home = joining.and_then(|h| household::home(sim, h)).or(renting);
    let place = match home {
        Some(d) => inside(sim, d),
        None => public_place(sim).ok_or("this world has no public place to start in")?,
    };

    let e = create_person(
        sim,
        PersonSpec {
            name: PersonName {
                given,
                family: family.clone(),
            },
            born,
            plan,
            place,
        },
    );
    let mut draft = Draft {
        person: e,
        household: None,
    };
    if let Some(h) = joining {
        household::relocate(sim, &[e], h);
    }
    if let Some(d) = renting {
        match household::settle_newcomer(sim, e, &family, d) {
            Ok(h) => draft.household = Some((h, d)),
            Err(r) => {
                sim.delete(e);
                return Err(r.to_string());
            }
        }
    }
    if let Some(p) = &spec.pronouns {
        e.view(&sim.world).set(p.clone());
    }
    chosen::choose(sim, e, body);
    worldsim_mind::choose_personality(sim, e, &spec.personality);
    setup_person(sim, e);
    // What mods set up once whatever brought someone into being has finished (their mind, their
    // acquaintances) is due now: let it happen, without time moving.
    sim.advance(Until::Time(sim.now()));
    Ok(draft)
}

/// Removes a person the creator made, and what was made for them: a person who never was had nothing,
/// so what they carry and wear and what is theirs goes with them, and a tenancy taken for them is undone,
/// rent included.
pub fn discard(sim: &mut Sim, draft: &Draft) {
    let p = draft.person;
    if sim.is_alive(p) {
        let mut stack = space::contents(sim, p);
        stack.extend(property::owned_by(sim, p));
        let mut gone = Vec::new();
        while let Some(e) = stack.pop() {
            if gone.contains(&e) || life::is_person(sim, e) || space::is_place(sim, e) {
                continue;
            }
            gone.push(e);
            stack.extend(space::contents(sim, e));
        }
        let cash = money::balance(sim, p);
        let _ = money::transfer(sim, p, money::outside(sim), cash, "society:newcomer");
        worldsim_base::remove_person(sim, p, None);
        for e in gone {
            if sim.is_alive(e) {
                sim.delete(e);
            }
        }
    }
    if let Some((h, d)) = draft.household {
        household::withdraw_newcomer(sim, h, d);
    }
}

/// What a person made by the creator is like, as they know themselves: how they perceive themselves and
/// their generated past.
pub fn describe(sim: &Sim, who: Ent) -> Value {
    json!({
        "entity": who.0,
        "name": life::display_name(sim, who),
        "percept": perceive::perceive(sim, who, who),
        "past": worldsim_mind::recount(sim, who),
    })
}
