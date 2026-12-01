//! The character creator: everything a new person can be made from, and making them the way the world
//! makes anyone.
//!
//! [`offer`] lists the choices as data, each with how it reads (labels, colours, icons). [`create`] makes
//! a person from a [`Spec`]: what the spec chooses is set on them before they appear (the body's choices as
//! `body:Chosen`, which its generation keeps; pronouns; personality), and every mod then invents the rest
//! when they appear, exactly as for anyone refined from a population. Whatever the spec leaves out is
//! drawn; its `seed` varies the birth instant within the chosen age and the name, and everything a body
//! invents is keyed on the birth instant, so another seed is another person.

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
use worldsim_body::chosen::{Chosen, DyeChoice, Placed};
use worldsim_body::looks::{
    self, Birthmark, EyeShade, HairCut, HairShade, HairStyle, Motif, SkinTone, Texture,
};
use worldsim_body::{Reproductive, measure, plan_role};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim, Time, Until};
use worldsim_mind::Personality;
use worldsim_society::{household, money, property};

use crate::protocol::{EntArg, resolve};

const YEAR_MS: f64 = 365.2425 * 86_400_000.0;
/// The oldest age offered.
pub const MAX_AGE: u32 = 100;

const TEXTURES: [Texture; 4] = [
    Texture::Straight,
    Texture::Wavy,
    Texture::Curly,
    Texture::Coily,
];

/// Scalp hair lengths offered, in mm; each reads as the body describes hair of that length.
const HAIR_MM: [f32; 7] = [1.0, 8.0, 40.0, 110.0, 220.0, 420.0, 650.0];

/// Adult builds by body mass index, as people would put them.
const BUILDS: [(f64, &str); 7] = [
    (17.5, "very slight"),
    (19.5, "slight"),
    (22.0, "slim"),
    (25.0, "average"),
    (28.5, "solid"),
    (33.0, "heavy"),
    (38.0, "very heavy"),
];

/// Tendencies to freckle, as they show on a young adult in summer.
const FRECKLES: [(f32, &str); 4] = [
    (0.0, "none"),
    (0.22, "a few"),
    (0.42, "freckled"),
    (0.75, "lots"),
];

/// The personality traits ([`Personality`] fields, standard scores from -2.5 to 2.5): name, low pole, high
/// pole, what it shapes.
const TRAITS: [(&str, &str, &str, &str, &str); 5] = [
    (
        "openness",
        "Openness",
        "down to earth, set in their ways",
        "curious, imaginative",
        "How wide their tastes run, and how vivid their dreams",
    ),
    (
        "conscientiousness",
        "Conscientiousness",
        "easygoing, careless",
        "organised, dependable",
        "How readily they get a hold of their feelings",
    ),
    (
        "extraversion",
        "Extraversion",
        "reserved, quiet",
        "outgoing, energetic",
        "How sociable their choices are, and how bright their mood",
    ),
    (
        "agreeableness",
        "Agreeableness",
        "blunt, competitive",
        "warm, accommodating",
        "How kindly they deal with people",
    ),
    (
        "neuroticism",
        "Neuroticism",
        "calm, even-tempered",
        "sensitive, anxious",
        "How hard bad things hit them, and how often life's knocks leave a mark",
    ),
];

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

fn sites(sites: &[(String, String)]) -> Vec<Value> {
    sites
        .iter()
        .map(|(part, feature)| json!({"part": part, "feature": feature, "label": looks::site_words(part, feature)}))
        .collect()
}

/// Everything the creator offers, as data. Ages are in years, lengths in mm, money in cents.
pub fn offer(sim: &Sim) -> Value {
    let pronouns = pronoun_sets(sim);
    let plans: Vec<Value> = plans(sim)
        .into_iter()
        .map(|p| {
            let role = plan_role(sim, p);
            let (mean, sd) = measure::adult_height(role);
            let own = p.view(&sim.world).try_cloned::<&Pronouns>();
            let growth: Vec<Value> = (0..=21)
                .map(|a| json!([a, measure::height_fraction(role, a as f64)]))
                .collect();
            json!({
                "id": p.0,
                "def": name_of(sim, p),
                "label": life::display_name(sim, p),
                "pronouns": own.and_then(|o| pronouns.iter().position(|x| *x == o)),
                "anatomy": match role { Some(Reproductive::Seminal) => "seminal", _ => "uterine" },
                "height": {
                    "mean_mm": mean,
                    "sd_mm": sd,
                    "min_mm": mean - measure::HEIGHT_SDS * sd,
                    "max_mm": mean + measure::HEIGHT_SDS * sd,
                },
                "growth": growth,
                "given_names": given_names(sim, p),
            })
        })
        .collect();
    let pronouns: Vec<Value> = pronouns
        .iter()
        .map(|p| json!({"label": pronoun_label(p), "set": p}))
        .collect();
    let (bmi_mean, bmi_sd, [bmi_lo, bmi_hi]) = measure::BMI;
    let catalog = |label: &str, color: &str, e: Ent| json!({"id": e.0, "def": name_of(sim, e), "label": label, "color": color});
    let skin: Vec<Value> = looks::catalog::<SkinTone>(sim)
        .iter()
        .map(|(e, t)| catalog(&t.label, &t.color, *e))
        .collect();
    let hair: Vec<Value> = looks::catalog::<HairShade>(sim)
        .iter()
        .map(|(e, s)| {
            let mut v = catalog(&s.label, &s.color, *e);
            v["depth"] = json!(s.depth);
            v["fashion"] = json!(s.fashion);
            v
        })
        .collect();
    let eyes: Vec<Value> = looks::catalog::<EyeShade>(sim)
        .iter()
        .filter(|(e, _)| sim.defs.name_of(*e) != Some("body:eyes/newborn"))
        .map(|(e, s)| catalog(&s.label, &s.color, *e))
        .collect();
    let cuts: Vec<Value> = looks::catalog::<HairCut>(sim)
        .iter()
        .map(|(e, c)| json!({"id": e.0, "def": name_of(sim, *e), "label": c.label, "icon": c.icon, "min_mm": c.min_mm, "max_mm": c.max_mm, "typical_mm": c.typical_mm, "textures": c.textures}))
        .collect();
    let styles: Vec<Value> = looks::catalog::<HairStyle>(sim)
        .iter()
        .map(|(e, s)| json!({"id": e.0, "def": name_of(sim, *e), "label": s.label, "icon": s.icon, "min_mm": s.min_mm, "hold": s.hold, "textures": s.textures}))
        .collect();
    let motifs: Vec<Value> = looks::catalog::<Motif>(sim)
        .iter()
        .map(|(e, m)| json!({"id": e.0, "def": name_of(sim, *e), "label": m.label, "icon": m.icon, "colorful": m.colorful, "sites": sites(&m.sites)}))
        .collect();
    let birthmarks: Vec<Value> = looks::catalog::<Birthmark>(sim)
        .iter()
        .map(|(e, b)| json!({"id": e.0, "def": name_of(sim, *e), "label": b.label, "color": b.color, "sites": sites(&b.sites)}))
        .collect();
    json!({
        "type": "creator",
        "plans": plans,
        "pronouns": pronouns,
        "age": {"min": 0, "max": MAX_AGE, "adult": life::ADULT_AGE_YEARS},
        "build": {
            "mean": bmi_mean, "sd": bmi_sd, "min": bmi_lo, "max": bmi_hi,
            "words": BUILDS.iter().map(|(b, w)| json!({"bmi": b, "label": w})).collect::<Vec<_>>(),
        },
        "hair_lengths": HAIR_MM.iter().map(|mm| json!({"mm": mm, "label": looks::length_words(*mm)})).collect::<Vec<_>>(),
        "textures": TEXTURES.iter().map(|t| json!({"id": t, "label": t.word()})).collect::<Vec<_>>(),
        "skin": skin,
        "hair": hair,
        "eyes": eyes,
        "cuts": cuts,
        "styles": styles,
        "freckles": FRECKLES.iter().map(|(v, w)| json!({"value": v, "label": w})).collect::<Vec<_>>(),
        "birthmarks": birthmarks,
        "motifs": motifs,
        "traits": TRAITS.iter().map(|(k, l, lo, hi, about)| json!({"key": k, "label": l, "low": lo, "high": hi, "about": about, "min": -2.5, "max": 2.5})).collect::<Vec<_>>(),
        "family_names": sim.world.try_cloned::<&NamePool>().map(|p| p.family).unwrap_or_default(),
        "households": households(sim),
        "vacancies": household::vacancies(sim).into_iter().map(|(d, l)| json!({
            "id": d.0,
            "label": life::display_name(sim, d),
            "rent_cents": l.rent_cents_per_month,
            "rent": format!("{} a month", worldsim_society::views::price_words(l.rent_cents_per_month)),
            "deposit_cents": l.deposit_cents,
        })).collect::<Vec<_>>(),
    })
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

#[derive(Deserialize, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Traits {
    pub openness: Option<f32>,
    pub conscientiousness: Option<f32>,
    pub extraversion: Option<f32>,
    pub agreeableness: Option<f32>,
    pub neuroticism: Option<f32>,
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
    pub personality: Traits,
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

fn placed(
    sim: &Sim,
    list: &[PlacedSpec],
    sites_of: impl Fn(Ent) -> Option<Vec<(String, String)>>,
    what: &str,
) -> Result<Vec<Placed>, String> {
    let mut out: Vec<Placed> = Vec::new();
    for p in list {
        let def = resolve(sim, &p.def)?;
        let sites = sites_of(def).ok_or_else(|| format!("{:?} is not a {what}", p.def))?;
        if !sites.iter().any(|(a, b)| *a == p.part && *b == p.feature) {
            return Err(format!(
                "a {what} of that kind is not found at {} {}",
                p.part, p.feature
            ));
        }
        if out
            .iter()
            .any(|o| o.part == p.part && o.feature == p.feature)
        {
            return Err(format!("two marks at {} {}", p.part, p.feature));
        }
        out.push(Placed {
            def,
            part: p.part.clone(),
            feature: p.feature.clone(),
        });
    }
    Ok(out)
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
    let role = plan_role(sim, plan);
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

    let chosen = chosen(sim, spec, age, adult, role, &mut rng)?;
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
            let lease = household::vacancies(sim)
                .into_iter()
                .find(|(v, _)| *v == d)
                .map(|(_, l)| l)
                .ok_or("that home is not to let")?;
            if !adult {
                return Err("only an adult can rent a home".into());
            }
            (None, Some((d, lease)))
        }
    };
    let home = joining
        .and_then(|h| household::home(sim, h))
        .or(renting.as_ref().map(|(d, _)| *d));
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
    if let Some((d, lease)) = renting {
        // A newcomer arrives from beyond the town with what moving in takes and a month's rent besides.
        let h = household::create(sim, &family, d);
        let bring = lease.deposit_cents + 2 * lease.rent_cents_per_month;
        let signed = money::transfer(sim, money::outside(sim), h, bring, "society:newcomer")
            .and_then(|_| household::sign_lease(sim, d, h, h));
        if let Err(r) = signed {
            let back = money::balance(sim, h);
            let _ = money::transfer(sim, h, money::outside(sim), back, "society:newcomer");
            sim.delete(h);
            sim.delete(e);
            return Err(r.to_string());
        }
        household::relocate(sim, &[e], h);
        draft.household = Some((h, d));
    }
    if let Some(p) = &spec.pronouns {
        e.view(&sim.world).set(p.clone());
    }
    e.view(&sim.world).set(chosen);
    let t = &spec.personality;
    if [
        t.openness,
        t.conscientiousness,
        t.extraversion,
        t.agreeableness,
        t.neuroticism,
    ]
    .iter()
    .any(Option::is_some)
    {
        let p = worldsim_mind::invent_personality(sim, e);
        let c = |v: Option<f32>, d: f32| v.map_or(d, |x| x.clamp(-2.5, 2.5));
        e.view(&sim.world).set(Personality {
            openness: c(t.openness, p.openness),
            conscientiousness: c(t.conscientiousness, p.conscientiousness),
            extraversion: c(t.extraversion, p.extraversion),
            agreeableness: c(t.agreeableness, p.agreeableness),
            neuroticism: c(t.neuroticism, p.neuroticism),
        });
    }
    setup_person(sim, e);
    // What mods set up once whatever brought someone into being has finished (their mind, their
    // acquaintances) is due now: let it happen, without time moving.
    sim.advance(Until::Time(sim.now()));
    Ok(draft)
}

/// The body's choices in `spec`, checked against each other and the catalogs.
fn chosen(
    sim: &Sim,
    spec: &Spec,
    age: u32,
    adult: bool,
    role: Option<Reproductive>,
    rng: &mut Rng,
) -> Result<Chosen, String> {
    let cut = spec
        .cut
        .as_ref()
        .map(|a| of_kind::<HairCut>(sim, a, "haircut"))
        .transpose()?;
    let style = spec
        .style
        .as_ref()
        .map(|a| of_kind::<HairStyle>(sim, a, "hairstyle"))
        .transpose()?;
    // A cut or style that suits only some textures gives unchosen hair one of them, and unchosen length
    // is what the cut is usually cut to, or long enough for the style.
    let mut scalp_mm = spec.hair_mm;
    let mut texture = spec.texture;
    let mut suits =
        |textures: &[Texture], label: &str, texture: &mut Option<Texture>| match *texture {
            Some(t) if !textures.is_empty() && !textures.contains(&t) => {
                Err(format!("{} hair is not worn as {label}", t.word()))
            }
            None if !textures.is_empty() => {
                *texture = rng.pick(textures).copied();
                Ok(())
            }
            _ => Ok(()),
        };
    if let Some(c) = cut.and_then(|e| e.view(&sim.world).try_cloned::<&HairCut>()) {
        match scalp_mm {
            None => scalp_mm = Some(c.typical_mm),
            Some(mm) if mm < c.min_mm || mm > c.max_mm => {
                return Err(format!("hair {mm} mm long cannot be cut as {}", c.label));
            }
            _ => {}
        }
        suits(&c.textures, &c.label, &mut texture)?;
    }
    if let Some(s) = style.and_then(|e| e.view(&sim.world).try_cloned::<&HairStyle>()) {
        match scalp_mm {
            None if s.min_mm > 0.0 => scalp_mm = Some(s.min_mm * 1.5),
            Some(mm) if mm < s.min_mm => {
                return Err(format!("hair {mm} mm long is too short for {}", s.label));
            }
            _ => {}
        }
        suits(&s.textures, &s.label, &mut texture)?;
    }
    let eyes = match &spec.eyes {
        None => None,
        Some(list) => {
            let ids = list
                .iter()
                .map(|a| of_kind::<EyeShade>(sim, a, "eye colour"))
                .collect::<Result<Vec<_>, _>>()?;
            match ids.as_slice() {
                [one] => Some([*one, *one]),
                [l, r] => Some([*l, *r]),
                _ => return Err("eyes are one colour or two".into()),
            }
        }
    };
    let dye = match &spec.dye {
        None => None,
        Some(d) => Some(DyeChoice {
            shade: d
                .shade
                .as_ref()
                .map(|a| of_kind::<HairShade>(sim, a, "hair colour"))
                .transpose()?,
        }),
    };
    let birthmarks = spec
        .birthmarks
        .as_ref()
        .map(|l| {
            placed(
                sim,
                l,
                |d| {
                    d.view(&sim.world)
                        .try_cloned::<&Birthmark>()
                        .map(|b| b.sites)
                },
                "birthmark",
            )
        })
        .transpose()?;
    let tattoos = spec
        .tattoos
        .as_ref()
        .map(|l| {
            placed(
                sim,
                l,
                |d| d.view(&sim.world).try_cloned::<&Motif>().map(|m| m.sites),
                "tattoo",
            )
        })
        .transpose()?;
    if !adult && tattoos.as_ref().is_some_and(|t| !t.is_empty()) {
        return Err("tattoos are for adults".into());
    }
    if let (Some(b), Some(t)) = (&birthmarks, &tattoos)
        && let Some(x) = t
            .iter()
            .find(|t| b.iter().any(|b| b.part == t.part && b.feature == t.feature))
    {
        return Err(format!(
            "a birthmark and a tattoo at {} {}",
            x.part, x.feature
        ));
    }
    let height_mm = match spec.height_mm {
        None => None,
        Some(h) => {
            let (mean, sd) = measure::adult_height(role);
            let f = measure::height_fraction(role, age as f64);
            let (lo, hi) = (
                (mean - measure::HEIGHT_SDS * sd) * f,
                (mean + measure::HEIGHT_SDS * sd) * f,
            );
            if h < lo - 1.0 || h > hi + 1.0 {
                return Err(format!("at {age}, heights run from {lo:.0} to {hi:.0} mm"));
            }
            Some(h)
        }
    };
    let (_, _, [bmi_lo, bmi_hi]) = measure::BMI;
    if let Some(b) = spec.bmi
        && !(bmi_lo..=bmi_hi).contains(&b)
    {
        return Err(format!("builds run from {bmi_lo} to {bmi_hi}"));
    }
    Ok(Chosen {
        height_mm,
        bmi: spec.bmi,
        scalp_mm,
        skin: spec
            .skin
            .as_ref()
            .map(|a| of_kind::<SkinTone>(sim, a, "skin tone"))
            .transpose()?,
        hair: spec
            .hair
            .as_ref()
            .map(|a| of_kind::<HairShade>(sim, a, "hair colour"))
            .transpose()?,
        eyes,
        texture,
        cut,
        style,
        dye,
        freckling: spec.freckling.map(|f| f.clamp(0.0, 1.0)),
        birthmarks,
        tattoos,
    })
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
    if let Some((h, d)) = draft.household
        && sim.is_alive(h)
        && household::members(sim, h).is_empty()
    {
        if let Some(l) = household::lease(sim, d).filter(|l| l.tenant == h) {
            household::end_lease(sim, d);
            money::transfer_upto(
                sim,
                l.landlord,
                h,
                l.rent_cents_per_month,
                "society:newcomer",
            );
        }
        for e in property::owned_by(sim, h) {
            property::clear_owner(sim, e);
        }
        let back = money::balance(sim, h);
        let _ = money::transfer(sim, h, money::outside(sim), back, "society:newcomer");
        sim.delete(h);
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
