//! Cooking: following a recipe step by step, improvising a dish, and writing a recipe of one's own.
//!
//! Following a recipe is the action `food:cook`. Starting it makes a batch (the dish in progress, a real
//! object in the kitchen); each step of the action runs one recipe step: it takes ingredients from
//! what is at hand (the kind asked for, else a substitute, else anything of the class), works them with
//! the cook's skill, heats them, and leaves its product in the batch as a food object. A step followed by
//! a long hands-off wait (dough rising, a marinade, a night in the fridge) ends the action; the batch
//! waits, and anyone in the kitchen can carry on with it once it is ready (`food:cook` with the batch as
//! target). The last step's products become the dish.
//!
//! Quality follows from what was done: the cook's ability at each technique and with the recipe against
//! its difficulty, the tools used, how fresh and how fitting the ingredients were (fresh rice in fried
//! rice turns to mush), and substitutions. Safety follows too: an unskilled cook may not get chicken
//! hot enough to kill what is on it.

use crate::kind::{Food, Technique};
use crate::kitchen::{self, capabilities, fit, food_at_hand};
use crate::person::{Cook, get};
use crate::recipe::{self, Cookbook, Heat, Input, Method, Mixer, Recipe, RecipeStep};
use crate::state::{self, FoodState, Load, Made, Profile};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::builtin::USE;
use worldsim_base::life::{self, Name};
use worldsim_base::matter::{self, Container, Item, Origin};
use worldsim_base::space;
use worldsim_base::{Refusal, WorldRng};
use worldsim_engine::store::set_owned;
use worldsim_engine::{Duration, Ent, EventId, EventKind, Sim, Time};

/// A dish in progress.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Batch {
    pub recipe: Ent,
    /// Multiple of the recipe's stated servings.
    pub scale: f32,
    /// Steps done.
    pub done: Vec<String>,
    pub started: Time,
    pub for_whom: Vec<Ent>,
    /// Who last worked on it.
    pub cook: Ent,
    /// Event waking the cook when a wait ends.
    pub wake: EventId,
}

/// A food object made by a step of a batch.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Part {
    pub batch: Ent,
    pub step: String,
    /// When its hands-off wait ends.
    pub ready_at: Time,
}

/// On a person while they work on a batch.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Cooking {
    pub batch: Ent,
}

/// A dish finished.
#[derive(Serialize, Clone, Debug)]
pub struct Cooked {
    pub cook: Ent,
    pub recipe: Ent,
    pub dish: Ent,
    pub quality: f32,
    pub servings: f32,
    pub for_whom: Vec<Ent>,
    pub at: Time,
}

/// A recipe someone made up, now known to them.
#[derive(Serialize, Clone, Debug)]
pub struct Invented {
    pub cook: Ent,
    pub recipe: Ent,
}

/// Hands-off waits up to this long are attended: the cook stays and the action goes on.
pub const ATTENDED_WAIT_MIN: f32 = 45.0;

/// Spoilage flora that handling, tools and air put back on anything made, log10 CFU/g.
pub const HANDLING_FLORA_LOG: f32 = 2.0;

pub(crate) struct WakeKind(pub EventKind);

fn tech(sim: &Sim, t: Ent) -> Technique {
    if !sim.is_alive(t) {
        return Technique::default();
    }
    t.view(&sim.world)
        .try_cloned::<&Technique>()
        .unwrap_or_default()
}

pub fn batch(sim: &Sim, e: Ent) -> Option<Batch> {
    if !sim.is_alive(e) {
        return None;
    }
    e.view(&sim.world).try_cloned::<&Batch>()
}

/// The parts of a batch, wherever they are (a chilled part sits in the fridge).
pub fn parts(sim: &Sim, b: Ent) -> Vec<(Ent, Part)> {
    let mut out = Vec::new();
    sim.world.each_entity::<&Part>(|e, p| {
        if p.batch == b {
            out.push((Ent::from(e), p.clone()));
        }
    });
    out
}

/// The next step that can run now, or the time the earliest blocked one becomes ready.
pub fn next_step(
    sim: &Sim,
    r: &Recipe,
    b: Option<&Batch>,
    bent: Ent,
) -> Result<usize, Option<Time>> {
    let done: Vec<String> = b.map(|b| b.done.clone()).unwrap_or_default();
    let ps = if b.is_some() {
        parts(sim, bent)
    } else {
        Vec::new()
    };
    let now = sim.now();
    let mut earliest: Option<Time> = None;
    for (i, s) in r.steps.iter().enumerate() {
        if done.contains(&s.id) {
            continue;
        }
        let deps = recipe::dependencies(s);
        if !deps.iter().all(|d| done.contains(d)) {
            continue;
        }
        let blocked = ps
            .iter()
            .filter(|(_, p)| deps.contains(&p.step) && p.ready_at > now)
            .map(|(_, p)| p.ready_at)
            .max();
        match blocked {
            None => return Ok(i),
            Some(t) => earliest = Some(earliest.map_or(t, |e: Time| e.min(t))),
        }
    }
    Err(earliest)
}

/// One portion of an ingredient taken for a step.
#[derive(Clone, Debug)]
pub struct Take {
    pub item: Ent,
    pub grams: f32,
    /// How well it stands in for what was asked (1 for the real thing).
    pub fit: f32,
    /// How well its condition suits the step (staling for day-old rice).
    pub condition: f32,
}

fn stale_fit(input: &Input, s: &FoodState, food: &Food) -> f32 {
    if food.staling <= 0.0 {
        return 1.0;
    }
    let off = if s.stale < input.stale_min {
        input.stale_min - s.stale
    } else if s.stale > input.stale_max {
        s.stale - input.stale_max
    } else {
        0.0
    };
    (1.0 - off * 1.2).clamp(0.2, 1.0)
}

/// How an item matches an input: (fit, grams of it per gram asked for).
fn matches(sim: &Sim, input: &Input, kinds: &[Ent], food: &Food) -> Option<(f32, f32)> {
    if !input.kind.is_none() {
        if kinds.contains(&input.kind) {
            return Some((1.0, 1.0));
        }
        return input
            .kind
            .view(&sim.world)
            .try_get::<Option<&Food>>(|wanted| {
                let wanted = wanted?;
                if let Some(sub) = wanted.subs.iter().find(|s| kinds.contains(&s.kind)) {
                    return Some((sub.fit, sub.ratio));
                }
                // Any food of the wanted kind's first class stands in, poorly.
                wanted
                    .classes
                    .first()
                    .filter(|c| food.classes.contains(c))
                    .map(|_| (0.75, 1.0))
            })
            .flatten();
    }
    if !input.class.is_empty() && food.classes.contains(&input.class) {
        return Some((1.0, 1.0));
    }
    None
}

/// A food object at hand, read once for planning.
#[derive(Clone, Debug)]
pub struct Stuff {
    pub item: Ent,
    pub food: Food,
    pub state: FoodState,
    pub kinds: Vec<Ent>,
    pub mass_g: f32,
}

pub fn stuff(sim: &Sim, items: &[Ent]) -> Vec<Stuff> {
    items
        .iter()
        .filter_map(|&item| {
            Some(Stuff {
                item,
                food: state::food_of(&sim.world, item)?,
                state: state::state(sim, item)?,
                kinds: state::kinds_of(&sim.world, item),
                mass_g: state::mass_g(&sim.world, item),
            })
        })
        .collect()
}

/// Picks ingredients for `need_g` of `input` from `pool`, not using what `used` has already claimed.
/// Preferred items go first; then the best fitting, oldest first.
pub fn allocate(
    sim: &Sim,
    input: &Input,
    need_g: f32,
    pool: &[Stuff],
    used: &mut HashMap<Ent, f32>,
    prefer: &[Ent],
) -> (Vec<Take>, f32) {
    let mut cands: Vec<(bool, f32, Time, Take, f32)> = Vec::new();
    for st in pool {
        let (item, food, s) = (st.item, &st.food, &st.state);
        let preferred = prefer.contains(&item);
        if !preferred && state::spoilage(&sim.world, food, s) >= 1.0 {
            continue;
        }
        let Some((fit, ratio)) = matches(sim, input, &st.kinds, food) else {
            continue;
        };
        let avail = st.mass_g - used.get(&item).copied().unwrap_or(0.0);
        if avail <= 0.01 {
            continue;
        }
        let condition = stale_fit(input, s, food);
        cands.push((
            preferred,
            fit * condition,
            s.made,
            Take {
                item,
                grams: avail,
                fit,
                condition,
            },
            ratio,
        ));
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut out = Vec::new();
    let mut got = 0.0;
    for (_, _, _, mut t, ratio) in cands {
        if got >= need_g - 0.01 {
            break;
        }
        let want = (need_g - got) * ratio;
        let take = t.grams.min(want);
        *used.entry(t.item).or_default() += take;
        got += take / ratio;
        t.grams = take;
        out.push(t);
    }
    (out, got)
}

/// What is missing to finish a recipe from where it stands.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Missing {
    Ingredient { input: String, grams: f32 },
    Tool(String),
    Part(String),
}

pub fn input_label(sim: &Sim, i: &Input) -> String {
    if !i.kind.is_none() {
        sim.defs
            .name_of(i.kind)
            .map(str::to_string)
            .unwrap_or_else(|| life::display_name(sim, i.kind))
    } else if !i.class.is_empty() {
        format!("class:{}", i.class)
    } else if i.water {
        "water".into()
    } else {
        format!("step:{}", i.step)
    }
}

/// Checks whether the remaining steps of a recipe can be done by `actor` with what is at hand, and how
/// well the ingredients suit it (mean fit of required inputs).
pub fn feasibility(
    sim: &Sim,
    actor: Ent,
    r: &Recipe,
    scale: f32,
    done: &[String],
    bent: Option<Ent>,
    prefer: &[Ent],
) -> (Vec<Missing>, f32) {
    let caps = capabilities(sim, actor);
    let pool = stuff(sim, &food_at_hand(sim, actor));
    feasibility_with(sim, &caps, &pool, r, scale, done, bent, prefer)
}

/// [`feasibility`] with what is at hand already gathered.
#[allow(clippy::too_many_arguments)]
pub fn feasibility_with(
    sim: &Sim,
    caps: &[(String, f32)],
    pool: &[Stuff],
    r: &Recipe,
    scale: f32,
    done: &[String],
    bent: Option<Ent>,
    prefer: &[Ent],
) -> (Vec<Missing>, f32) {
    let mut used = HashMap::new();
    let mut missing = Vec::new();
    let mut fits = (0.0, 0.0);
    let existing: Vec<String> = bent
        .map(|b| parts(sim, b).into_iter().map(|(_, p)| p.step).collect())
        .unwrap_or_default();
    for s in r.steps.iter().filter(|s| !done.contains(&s.id)) {
        for t in &s.tools {
            if fit(caps, t).is_none() {
                let m = Missing::Tool(t.clone());
                if !missing.contains(&m) {
                    missing.push(m);
                }
            }
        }
        if s.chill && fit(caps, "chill").is_none() {
            let m = Missing::Tool("chill".into());
            if !missing.contains(&m) {
                missing.push(m);
            }
        }
        for i in &s.inputs {
            if i.water {
                if fit(caps, "water").is_none() {
                    let m = Missing::Tool("water".into());
                    if !missing.contains(&m) {
                        missing.push(m);
                    }
                }
                continue;
            }
            if !i.step.is_empty() {
                let from_done = done.contains(&i.step);
                if from_done && !existing.contains(&i.step) {
                    missing.push(Missing::Part(i.step.clone()));
                }
                continue;
            }
            let need = i.g * scale;
            let (takes, got) = allocate(sim, i, need, pool, &mut used, prefer);
            if got + 0.5 < need && !i.optional {
                missing.push(Missing::Ingredient {
                    input: input_label(sim, i),
                    grams: need - got,
                });
            }
            if !i.optional {
                for t in takes {
                    fits.0 += t.fit * t.condition * t.grams;
                    fits.1 += t.grams;
                }
            }
        }
    }
    let mean = if fits.1 > 0.0 { fits.0 / fits.1 } else { 1.0 };
    (missing, mean)
}

/// Takes `grams` off a food object: the whole object if that is all of it, else a split.
fn consume(sim: &mut Sim, item: Ent, grams: f32) -> f32 {
    let have_mg = matter::mass_mg(sim, item);
    let take_mg = ((grams * 1000.0).round() as i64).min(have_mg);
    if take_mg >= have_mg - 500 {
        sim.delete(item);
        have_mg as f32 / 1000.0
    } else {
        state::set_mass(sim, item, have_mg - take_mg);
        state::rebase(&sim.world, item, sim.now());
        take_mg as f32 / 1000.0
    }
}

fn blank_state(world: &World, at: Time, temp: f32) -> FoodState {
    let _ = world;
    FoodState {
        at,
        made: at,
        temp_c: temp,
        ambient_c: temp,
        tau_min: 60.0,
        flora_log: state::ABSENT_LOG - 1.0,
        loads: Vec::new(),
        stale: 0.0,
    }
}

/// What a batch of ingredients became after one piece of work.
struct Worked {
    mixer: Mixer,
    states: Vec<(FoodState, f32)>,
    quality: (f32, f32),
    stale: (f32, f32),
    /// What handling put on the ingredients (body pathogens, units).
    handled: Vec<(Ent, f64)>,
    /// The kinds that went in, with grams, for where the result came from.
    from: Vec<(Ent, f32)>,
}

impl Worked {
    fn new() -> Self {
        Worked {
            mixer: Mixer::default(),
            states: Vec::new(),
            quality: (0.0, 0.0),
            stale: (0.0, 0.0),
            handled: Vec::new(),
            from: Vec::new(),
        }
    }

    /// Notes what went in: a made thing passes on what it was made from, anything else its own kind.
    fn note(&mut self, sim: &Sim, item: Ent, g: f32) {
        let kinds: Vec<Ent> = match item.view(&sim.world).try_cloned::<&Origin>() {
            Some(o) if !o.from.is_empty() => o.from,
            _ => state::kind_of(&sim.world, item).into_iter().collect(),
        };
        let share = g / kinds.len().max(1) as f32;
        for k in kinds {
            match self.from.iter_mut().find(|(x, _)| *x == k) {
                Some((_, a)) => *a += share,
                None => self.from.push((k, share)),
            }
        }
    }

    /// What went in, the most first.
    fn made_from(&self) -> Vec<Ent> {
        let mut v = self.from.clone();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.into_iter().map(|(k, _)| k).collect()
    }

    fn handle(&mut self, sim: &Sim, item: Ent, grams: f32) {
        let have = state::mass_g(&sim.world, item).max(1e-3);
        let share = (grams / have).clamp(0.0, 1.0) as f64;
        for (p, u) in crate::eat::take_contamination(sim, item, share) {
            match self.handled.iter_mut().find(|(x, _)| *x == p) {
                Some((_, a)) => *a += u,
                None => self.handled.push((p, u)),
            }
        }
    }

    /// Puts what handling brought on the ingredients onto what they became, unless it was cooked.
    fn pass_on(&self, sim: &Sim, product: Ent, heated: bool) {
        if heated || self.handled.is_empty() {
            return;
        }
        for &(p, u) in &self.handled {
            worldsim_body::disease::contaminate(sim, product, p, u);
        }
    }

    fn take(&mut self, sim: &mut Sim, t: &Take, weight: f32) {
        let item = t.item;
        if !sim.is_alive(item) {
            return;
        }
        let Some(food) = state::food_of(&sim.world, item) else {
            return;
        };
        let Some(s) = state::state(sim, item) else {
            return;
        };
        let profile = state::profile(sim, item).unwrap_or_default();
        let made_q = state::made(sim, item).map(|m| m.quality).unwrap_or(1.0);
        let fresh = state::freshness(&sim.world, &food, &s);
        self.handle(sim, item, t.grams);
        self.note(sim, item, t.grams);
        let g = consume(sim, item, t.grams);
        self.mixer.add(&profile, g, food.potency);
        self.quality.0 += weight * made_q * fresh * t.fit * t.condition;
        self.quality.1 += weight;
        self.stale.0 += s.stale * g;
        self.stale.1 += g;
        self.states.push((s, g));
    }

    fn take_part(&mut self, sim: &mut Sim, item: Ent, weight: f32) {
        let Some(food) = state::food_of(&sim.world, item) else {
            return;
        };
        let Some(s) = state::state(sim, item) else {
            return;
        };
        let profile = state::profile(sim, item).unwrap_or_default();
        let q = state::made(sim, item).map(|m| m.quality).unwrap_or(1.0);
        let fresh = state::freshness(&sim.world, &food, &s);
        let g = state::mass_g(&sim.world, item);
        self.handle(sim, item, g);
        self.note(sim, item, g);
        sim.delete(item);
        self.mixer.add(&profile, g, 1.0);
        self.quality.0 += weight * 1.5 * q * fresh;
        self.quality.1 += weight * 1.5;
        self.stale.0 += s.stale * g;
        self.stale.1 += g;
        self.states.push((s, g));
    }

    fn water(&mut self, g: f32, at: Time, temp: f32, world: &World) {
        self.mixer.add_water(g);
        self.states.push((blank_state(world, at, temp), g));
    }

    fn input_quality(&self) -> f32 {
        if self.quality.1 > 0.0 {
            self.quality.0 / self.quality.1
        } else {
            1.0
        }
    }
}

/// How a piece of work went: the cook's execution 0..1, and the core temperature reached. `catches` scales
/// the risk of burning by how readily food catches in the pan ([`kitchen::catch_factor`]).
fn execute(
    sim: &mut Sim,
    ability: f32,
    difficulty: f32,
    t: &Technique,
    heat: Option<Heat>,
    catches: f32,
) -> (f32, Option<(f32, f32)>) {
    let rng = &mut sim.single_mut::<WorldRng>().0;
    let slip = rng.unit() as f32;
    let mut exec = 1.0 - (difficulty - ability).max(0.0) * 1.3 - (1.0 - ability) * 0.2 * slip;
    if t.burn_risk > 0.0 && (rng.unit() as f32) < t.burn_risk * (1.0 - ability).powi(2) * catches {
        exec -= 0.35;
    }
    let reached = heat.map(|h| {
        let short = t.undercook_c * (1.0 - ability) * rng.unit() as f32;
        (h.c - short, h.min)
    });
    (exec.clamp(0.0, 1.0), reached)
}

/// Food that a piece of work produced, to be made an object.
struct Produce {
    kind: Ent,
    into: Ent,
    grams: f32,
    state: FoodState,
    made: Made,
    label: Option<String>,
    /// What went into it, the most first.
    from: Vec<Ent>,
}

fn spawn_food(sim: &mut Sim, p: Produce) -> Ent {
    let Produce {
        kind,
        into,
        grams,
        state: mut s,
        made,
        label,
        from,
    } = p;
    let e = matter::spawn_item(sim, kind, into);
    let origin = Origin {
        how: "made".into(),
        by: made.cook,
        at: space::place_of(sim, into).unwrap_or(Ent::NONE),
        when: sim.now(),
        of: Ent::NONE,
        from,
    };
    set_owned(e.view(&sim.world), origin);
    state::set_mass(sim, e, (grams * 1000.0).round() as i64);
    let v = e.view(&sim.world);
    if !v.has(Item::id()) {
        v.add(Item::id());
    }
    if let Some(text) = label {
        set_owned(
            v,
            Name {
                text,
                plural: false,
            },
        );
    }
    set_owned(v, made);
    let now = sim.now();
    s.at = now;
    state::store(&sim.world, e, s);
    e
}

fn mixed_state(
    world: &World,
    food: &Food,
    w: &Worked,
    now: Time,
    reached: Option<(f32, f32)>,
) -> FoodState {
    let parts: Vec<(&FoodState, f32)> = w.states.iter().map(|(s, g)| (s, *g)).collect();
    let (flora_log, loads) = state::mix_loads(&parts);
    let total: f32 = parts.iter().map(|(_, g)| *g).sum::<f32>().max(1e-3);
    let temp = parts.iter().map(|(s, g)| s.temp_c * g).sum::<f32>() / total;
    let mut s = FoodState {
        at: now,
        made: now,
        temp_c: temp,
        ambient_c: temp,
        tau_min: 60.0,
        flora_log,
        loads,
        stale: if w.stale.1 > 0.0 {
            w.stale.0 / w.stale.1
        } else {
            0.0
        },
    };
    if let Some((c, min)) = reached {
        state::heat(world, food, &mut s, c, min);
        s.temp_c = c;
        s.stale = 0.0;
    }
    s.flora_log = s.flora_log.max(HANDLING_FLORA_LOG);
    s
}

/// Runs step `idx` of the batch's recipe.
/// Whether `minutes` of a technique's work hurt the cook: each hazard strikes at its rate, less with
/// ability, as a small cut to the fingers or a burn, mostly first degree.
fn hurt(sim: &mut Sim, actor: Ent, t: &Technique, minutes: f32, ability: f32, slips: f32) {
    use worldsim_body::injury::{self, Injury, Mechanism};
    for h in &t.hazards {
        let tool = if h.kind == "cut" { slips } else { 1.0 };
        let rate = h.per_hour * (0.15 + 0.85 * (1.0 - ability).powi(2)) * tool;
        let p = 1.0 - (-(rate * minutes / 60.0) as f64).exp();
        let rng = &mut sim.single_mut::<WorldRng>().0;
        if rng.unit() >= p || h.parts.is_empty() {
            continue;
        }
        let part = h.parts[rng.below(h.parts.len() as u64) as usize].clone();
        let size = rng.unit() as f32;
        let deep = rng.unit() < 0.2;
        let inj = match h.kind.as_str() {
            "cut" => Injury {
                part_key: part,
                feature: Some("fingers".into()),
                mechanism: Mechanism::Cut,
                length_mm: 4.0 + 16.0 * size,
                depth_mm: if deep {
                    3.0 + 3.0 * size
                } else {
                    0.5 + 1.5 * size
                },
                ..Default::default()
            },
            "burn" => Injury {
                part_key: part,
                mechanism: Mechanism::Burn,
                area_mm2: 30.0 + 370.0 * size,
                degree: if deep { 2 } else { 1 },
                ..Default::default()
            },
            _ => continue,
        };
        injury::injure(sim, actor, inj);
    }
}

fn run_step(sim: &mut Sim, actor: Ent, bent: Ent, idx: usize) {
    let Some(mut b) = batch(sim, bent) else {
        return;
    };
    let Some(r) = recipe::recipe(sim, b.recipe) else {
        return;
    };
    let s: RecipeStep = r.steps[idx].clone();
    let mut cook = get::<Cook>(sim, actor).unwrap_or_default();
    let ability = cook.ability(s.technique, b.recipe);
    let t = tech(sim, s.technique);
    let tool_fit = s
        .tools
        .iter()
        .map(|c| kitchen::tool_for(sim, actor, c).map_or(0.5, |(_, f)| f))
        .fold(1.0f32, |a, f| a * f);
    let pool = stuff(sim, &food_at_hand(sim, actor));
    let now = sim.now();
    let here = space::place_of(sim, actor).unwrap_or(bent);
    let (ambient, _) = state::surroundings(&sim.world, bent);
    let mut used = HashMap::new();
    let mut w = Worked::new();
    let existing = parts(sim, bent);
    let mut shortfall = 0.0;
    for i in &s.inputs {
        if i.water {
            w.water(i.g * b.scale, now, ambient.min(15.0), &sim.world);
        } else if !i.step.is_empty() {
            if let Some((p, _)) = existing.iter().find(|(_, p)| p.step == i.step) {
                w.take_part(sim, *p, i.weight);
            } else {
                shortfall += i.weight;
            }
        } else {
            let need = i.g * b.scale;
            let (takes, got) = allocate(sim, i, need, &pool, &mut used, &[]);
            for take in &takes {
                w.take(sim, take, i.weight * take.grams / need.max(1e-3));
            }
            if got + 0.5 < need && !i.optional {
                shortfall += i.weight * (1.0 - got / need.max(1e-3));
            }
        }
    }
    let difficulty = t.difficulty;
    let catches = kitchen::catch_factor(sim, actor, &s.tools);
    let (exec, reached) = execute(sim, ability, difficulty, &t, s.heat, catches);
    let slips = if s.tools.iter().any(|c| c == "knife") {
        kitchen::knife_hazard(sim, actor)
    } else {
        1.0
    };
    hurt(sim, actor, &t, s.minutes, ability, slips);
    let in_q = w.input_quality() * (1.0 - 0.4 * shortfall.min(1.0));
    let quality = (exec * in_q * tool_fit.min(1.0)).clamp(0.0, 1.0);
    let out_g = w.mixer.mass_g * s.yield_;
    let kind = if s.output.is_none() {
        sim.def("food:form/preparation").unwrap_or(r.product)
    } else {
        s.output
    };
    let food = state::food_of(&sim.world, kind)
        .or_else(|| kind.view(&sim.world).try_cloned::<&Food>())
        .unwrap_or_default();
    let fs = mixed_state(&sim.world, &food, &w, now, reached);
    let profile = w.mixer.finish(out_g, Some(&r.cuisine));
    let made = Made {
        recipe: b.recipe,
        cook: actor,
        quality,
        profile,
        servings: r.serves * b.scale,
        for_whom: b.for_whom.clone(),
    };
    let label = format!(
        "{} ({})",
        life::display_name(sim, b.recipe),
        s.id.replace('_', " ")
    );
    let part = spawn_food(
        sim,
        Produce {
            kind,
            into: bent,
            grams: out_g.max(0.001),
            state: fs,
            made,
            label: Some(label),
            from: w.made_from(),
        },
    );
    w.pass_on(sim, part, reached.is_some_and(|(c, _)| c >= 70.0));
    let attended = s.wait <= ATTENDED_WAIT_MIN && !s.chill;
    let ready_at = if attended {
        now
    } else {
        now + Duration::from_secs_f64(s.wait as f64 * 60.0)
    };
    part.view(&sim.world).set(Part {
        batch: bent,
        step: s.id.clone(),
        ready_at,
    });
    if s.chill
        && let Some(fridge) = kitchen::storage_for(sim, here, "chill")
    {
        space::put_in(sim, part, fridge);
    }
    cook.practise(s.technique, Ent::NONE, difficulty);
    actor.view(&sim.world).set(cook);
    b.done.push(s.id.clone());
    b.cook = actor;
    bent.view(&sim.world).set(b);
}

/// Turns a batch whose steps are all done into the dish.
fn finish(sim: &mut Sim, actor: Ent, bent: Ent) -> Option<Ent> {
    let b = batch(sim, bent)?;
    let r = recipe::recipe(sim, b.recipe)?;
    let terminal = recipe::terminal_steps(&r);
    let ps: Vec<(Ent, Part)> = parts(sim, bent)
        .into_iter()
        .filter(|(_, p)| terminal.contains(&p.step))
        .collect();
    let here = space::place_of(sim, bent).or_else(|| space::place_of(sim, actor))?;
    let now = sim.now();
    let dish = if let [(only, _)] = ps.as_slice()
        && state::kind_of(&sim.world, *only) == Some(r.product)
    {
        let e = *only;
        e.view(&sim.world).remove(Part::id());
        if space::container(sim, e) == Some(bent) {
            space::put_in(sim, e, here);
        }
        if let Some(mut m) = state::made(sim, e) {
            m.servings = r.serves * b.scale;
            set_owned(e.view(&sim.world), m);
        }
        set_owned(
            e.view(&sim.world),
            Name {
                text: life::display_name(sim, r.product),
                plural: false,
            },
        );
        e
    } else {
        let conts: Vec<Option<Ent>> = ps.iter().map(|(p, _)| space::container(sim, *p)).collect();
        let dest = match conts.first() {
            Some(Some(c)) if *c != bent && conts.iter().all(|x| *x == Some(*c)) => *c,
            _ => here,
        };
        let mut w = Worked::new();
        let mut q = (0.0, 0.0);
        for (p, _) in &ps {
            let g = state::mass_g(&sim.world, *p);
            q.0 += state::made(sim, *p).map(|m| m.quality).unwrap_or(0.5) * g;
            q.1 += g;
            w.take_part(sim, *p, 1.0);
        }
        let food = r
            .product
            .view(&sim.world)
            .try_cloned::<&Food>()
            .unwrap_or_default();
        let fs = mixed_state(&sim.world, &food, &w, now, None);
        let out_g = w.mixer.mass_g;
        let made = Made {
            recipe: b.recipe,
            cook: actor,
            quality: if q.1 > 0.0 { q.0 / q.1 } else { 0.0 },
            profile: w.mixer.finish(out_g, Some(&r.cuisine)),
            servings: r.serves * b.scale,
            for_whom: b.for_whom.clone(),
        };
        let dish = spawn_food(
            sim,
            Produce {
                kind: r.product,
                into: dest,
                grams: out_g.max(0.001),
                state: fs,
                made,
                label: None,
                from: w.made_from(),
            },
        );
        w.pass_on(sim, dish, false);
        dish
    };
    for (p, _) in parts(sim, bent) {
        // Leftover parts no final step took stay as food in their own right.
        p.view(&sim.world).remove(Part::id());
        if space::container(sim, p) == Some(bent) {
            space::put_in(sim, p, here);
        }
    }
    sim.cancel(b.wake);
    sim.delete(bent);
    let mut cook = get::<Cook>(sim, actor).unwrap_or_default();
    let difficulty = sim.single::<Cookbook>().difficulty(b.recipe);
    if let Some(s) = r.steps.last() {
        cook.practise(s.technique, b.recipe, difficulty);
    }
    actor.view(&sim.world).set(cook);
    let m = state::made(sim, dish).unwrap_or_default();
    sim.emit(Cooked {
        cook: actor,
        recipe: b.recipe,
        dish,
        quality: m.quality,
        servings: m.servings,
        for_whom: b.for_whom.clone(),
        at: now,
    });
    for p in b.for_whom {
        if p != actor && sim.is_alive(p) {
            agency::wake(sim, p);
        }
    }
    Some(dish)
}

/// What a `food:cook` request is working on.
#[derive(Clone, Debug)]
pub struct Job {
    pub recipe: Ent,
    pub r: Recipe,
    /// The batch, once there is one.
    pub batch: Option<Ent>,
    pub scale: f32,
}

/// The dish in progress a request carries on with: its first target or first ref, if that is one.
fn requested_batch(sim: &Sim, req: &ActionRequest) -> Option<(Ent, Batch)> {
    req.targets
        .first()
        .or(req.refs.first())
        .and_then(|&t| batch(sim, t).map(|b| (t, b)))
}

fn job(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<Job, Refusal> {
    if let Some((t, b)) = requested_batch(sim, req) {
        let r = recipe::recipe(sim, b.recipe)
            .ok_or_else(|| Refusal::new("food:no_recipe", "batch of an unknown recipe"))?;
        return Ok(Job {
            recipe: b.recipe,
            r,
            batch: Some(t),
            scale: b.scale,
        });
    }
    let rid = *req.refs.first().ok_or_else(|| {
        Refusal::new("food:no_dish", "food:cook names no dish").say("Cook what? Choose a dish.")
    })?;
    let r = recipe::recipe(sim, rid)
        .ok_or_else(|| Refusal::new("food:no_recipe", life::display_name(sim, rid)))?;
    let servings = req
        .params
        .get("servings")
        .and_then(|v| v.as_f64())
        .map(|s| s as f32)
        .unwrap_or(r.serves);
    if !(0.25..=40.0).contains(&servings) {
        return Err(Refusal::new("base:bad_request", "servings out of range"));
    }
    let current = get::<Cooking>(sim, actor)
        .map(|c| c.batch)
        .filter(|b| batch(sim, *b).is_some_and(|bb| bb.recipe == rid));
    let scale = current
        .and_then(|b| batch(sim, b))
        .map(|b| b.scale)
        .unwrap_or(servings / r.serves);
    Ok(Job {
        recipe: rid,
        r,
        batch: current,
        scale,
    })
}

fn validate_cook(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let here = space::place_of(sim, actor)
        .ok_or_else(|| Refusal::new("base:nowhere", "actor is not in a place"))?;
    let j = job(sim, actor, req)?;
    let b = j.batch.and_then(|e| batch(sim, e));
    if let Some(e) = j.batch
        && space::place_of(sim, e) != Some(here)
    {
        return Err(Refusal::new(
            "base:out_of_reach",
            life::display_name(sim, e),
        ));
    }
    match next_step(sim, &j.r, b.as_ref(), j.batch.unwrap_or(Ent::NONE)) {
        Ok(_) => {}
        Err(Some(t)) => {
            return Err(Refusal::new(
                "food:waiting",
                format!("ready at {}", worldsim_base::calendar::format(t)),
            ));
        }
        Err(None) => return Err(Refusal::new("food:nothing_to_do", "every step is done")),
    }
    let prefer: Vec<Ent> = if j.batch.is_some() && req.refs.is_empty() {
        Vec::new()
    } else {
        req.targets.clone()
    };
    let done = b.map(|b| b.done).unwrap_or_default();
    let (missing, _) = feasibility(sim, actor, &j.r, j.scale, &done, j.batch, &prefer);
    if let Some(m) = missing.first() {
        let detail = serde_json::to_string(m).unwrap_or_default();
        return Err(Refusal::new(
            match m {
                Missing::Tool(_) => "food:missing_tool",
                Missing::Ingredient { .. } => "food:missing_ingredient",
                Missing::Part(_) => "food:missing_part",
            },
            detail,
        )
        .say(missing_words(sim, m)));
    }
    Ok(())
}

fn step_minutes(sim: &Sim, actor: Ent, j: &Job, s: &RecipeStep) -> f32 {
    let cook = get::<Cook>(sim, actor).unwrap_or_default();
    let ability = cook.ability(s.technique, j.recipe);
    let scale = 0.6 + 0.4 * j.scale;
    let pace = 1.45 - 0.6 * ability;
    let attended = if s.wait <= ATTENDED_WAIT_MIN && !s.chill {
        s.wait
    } else {
        0.0
    };
    let heat = kitchen::heat_pace(sim, actor, &s.tools);
    (s.minutes * scale * pace * heat + attended).max(0.5)
}

fn new_batch(sim: &mut Sim, actor: Ent, req: &ActionRequest, j: &Job) -> Ent {
    let here = space::place_of(sim, actor).unwrap_or(actor);
    let e: Ent = sim.world.entity().into();
    let v = e.view(&sim.world);
    v.add(Item::id());
    v.set(Container {
        capacity_ul: 50_000_000,
    });
    v.set(Name {
        text: format!("{} in progress", life::display_name(sim, j.recipe)),
        plural: false,
    });
    let mut for_whom: Vec<Ent> = req.refs.iter().skip(1).copied().collect();
    if for_whom.is_empty() {
        for_whom.push(actor);
    }
    v.set(Batch {
        recipe: j.recipe,
        scale: j.scale,
        done: Vec::new(),
        started: sim.now(),
        for_whom,
        cook: actor,
        wake: EventId::default(),
    });
    space::put_in(sim, e, here);
    e
}

/// The batch `actor` is working on under `req`, making it if this is the start.
fn current_batch(sim: &mut Sim, actor: Ent, req: &ActionRequest) -> Option<(Ent, Job)> {
    let j = job(sim, actor, req).ok()?;
    let e = match j.batch {
        Some(e) => e,
        None => new_batch(sim, actor, req, &j),
    };
    actor.view(&sim.world).set(Cooking { batch: e });
    Some((
        e,
        Job {
            batch: Some(e),
            ..j
        },
    ))
}

fn stop_cooking(sim: &Sim, actor: Ent) {
    if sim.is_alive(actor) {
        actor.view(&sim.world).remove(Cooking::id());
    }
}

/// Schedules waking whoever last worked on a waiting batch when it can go on.
fn schedule_wake(sim: &mut Sim, bent: Ent, at: Time) {
    let Some(mut b) = batch(sim, bent) else {
        return;
    };
    sim.cancel(b.wake);
    let kind = sim.res::<WakeKind>().0;
    b.wake = sim.schedule(at, kind, bent, 0);
    bent.view(&sim.world).set(b);
}

pub(crate) fn on_wake(sim: &mut Sim, bent: Ent) {
    if let Some(b) = batch(sim, bent)
        && sim.is_alive(b.cook)
    {
        agency::wake(sim, b.cook);
    }
}

fn cook_effect(sim: &mut Sim, actor: Ent, req: &ActionRequest) -> Step {
    let Some((bent, j)) = current_batch(sim, actor, req) else {
        stop_cooking(sim, actor);
        return Step::Done;
    };
    let b = batch(sim, bent);
    let Ok(idx) = next_step(sim, &j.r, b.as_ref(), bent) else {
        stop_cooking(sim, actor);
        return Step::Done;
    };
    run_step(sim, actor, bent, idx);
    let b = batch(sim, bent);
    match next_step(sim, &j.r, b.as_ref(), bent) {
        Ok(_) => Step::Continue,
        Err(Some(t)) => {
            schedule_wake(sim, bent, t);
            stop_cooking(sim, actor);
            Step::Done
        }
        Err(None) => {
            finish(sim, actor, bent);
            stop_cooking(sim, actor);
            Step::Done
        }
    }
}

// ----- improvising ------------------------------------------------------------------------------------

/// How the ingredients of an improvised dish fill a method's roles: (role index or none, item, grams).
pub fn assign_roles(sim: &Sim, m: &Method, items: &[(Ent, f32)]) -> Vec<(Option<usize>, Ent, f32)> {
    items
        .iter()
        .map(|&(item, g)| {
            let food = state::food_of(&sim.world, item).unwrap_or_default();
            let role = m.roles.iter().position(|r| {
                r.categories.contains(&food.category)
                    || r.classes.iter().any(|c| food.classes.contains(c))
            });
            (role, item, g)
        })
        .collect()
}

/// How well an improvised combination is put together, 0..1, before execution and freshness: role
/// balance, coherence of cuisines, and whether the flavor is within what anyone would call balanced.
pub fn composition_score(sim: &Sim, m: &Method, items: &[(Ent, f32)], profile: &Profile) -> f32 {
    let roles = assign_roles(sim, m, items);
    let total: f32 = items.iter().map(|(_, g)| *g).sum::<f32>().max(1e-3);
    let mut score = 1.0f32;
    for (ri, r) in m.roles.iter().enumerate() {
        let share: f32 = roles
            .iter()
            .filter(|(x, _, _)| *x == Some(ri))
            .map(|(_, _, g)| *g)
            .sum::<f32>()
            / total;
        if share <= 0.0 {
            if r.required {
                score -= 0.25;
            }
            continue;
        }
        if share < r.min {
            score -= (r.min - share) * 0.8;
        } else if share > r.max {
            score -= (share - r.max) * 0.8;
        }
    }
    let odd: f32 = roles
        .iter()
        .filter(|(x, _, _)| x.is_none())
        .map(|(_, _, g)| *g)
        .sum::<f32>()
        / total;
    score -= odd * 0.5;
    let mut by_cuisine: HashMap<String, f32> = HashMap::new();
    let mut with_cuisine = 0.0;
    for &(item, g) in items {
        if let Some(f) = state::food_of(&sim.world, item)
            && !f.cuisines.is_empty()
        {
            with_cuisine += g;
            for c in &f.cuisines {
                *by_cuisine.entry(c.clone()).or_default() += g;
            }
        }
    }
    if with_cuisine > 0.0 {
        let top = by_cuisine.values().copied().fold(0.0f32, f32::max);
        score -= (1.0 - top / with_cuisine) * 0.15;
    }
    let f = profile.flavor;
    if f.salty > 0.7 {
        score -= (f.salty - 0.7) * 2.0;
    }
    if f.sour > 0.7 {
        score -= (f.sour - 0.7) * 1.5;
    }
    if f.bitter > 0.5 {
        score -= (f.bitter - 0.5) * 1.5;
    }
    if f.spicy > 0.85 {
        score -= (f.spicy - 0.85) * 1.5;
    }
    let arr = f.arr();
    if arr.iter().all(|x| *x < 0.12) {
        score -= 0.2;
    }
    if f.salty < 0.08 && m.serve_hot {
        score -= 0.1;
    }
    if m.heat.is_none() {
        let raw_bad: f32 = items
            .iter()
            .filter(|(i, _)| {
                state::food_of(&sim.world, *i).is_some_and(|f| !f.raw_ok)
                    && state::made(sim, *i).is_none()
            })
            .map(|(_, g)| *g)
            .sum::<f32>()
            / total;
        score -= raw_bad * 1.2;
    }
    score.clamp(0.0, 1.0)
}

fn grams_for(req: &ActionRequest, i: usize, sim: &Sim, item: Ent) -> f32 {
    let have = state::mass_g(&sim.world, item);
    req.params
        .get("grams")
        .and_then(|g| g.get(i))
        .and_then(|g| g.as_f64())
        .map(|g| (g as f32).min(have))
        .unwrap_or(have.min(250.0))
}

fn validate_improvise(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let mid = *req
        .refs
        .first()
        .ok_or_else(|| Refusal::new("base:bad_request", "food:improvise needs refs [method]"))?;
    let m = recipe::method(sim, mid)
        .ok_or_else(|| Refusal::new("food:no_method", life::display_name(sim, mid)))?;
    if req.targets.is_empty() {
        return Err(Refusal::new("base:bad_request", "nothing to cook with"));
    }
    for &t in &req.targets {
        if !state::is_food(sim, t) {
            return Err(Refusal::new("food:not_food", life::display_name(sim, t)));
        }
        if !kitchen::reachable(sim, actor, t) {
            return Err(Refusal::new(
                "base:out_of_reach",
                life::display_name(sim, t),
            ));
        }
    }
    let caps = capabilities(sim, actor);
    for c in &m.tools {
        if fit(&caps, c).is_none() {
            return Err(Refusal::new("food:missing_tool", c.clone()));
        }
    }
    if m.water > 0.0 && fit(&caps, "water").is_none() {
        return Err(Refusal::new("food:missing_tool", "water"));
    }
    Ok(())
}

fn improvise_effect(sim: &mut Sim, actor: Ent, req: &ActionRequest) -> Step {
    let mid = req.refs[0];
    let Some(m) = recipe::method(sim, mid) else {
        return Step::Done;
    };
    let Some(here) = space::place_of(sim, actor) else {
        return Step::Done;
    };
    let items: Vec<(Ent, f32)> = req
        .targets
        .iter()
        .enumerate()
        .filter(|(_, t)| sim.is_alive(**t))
        .map(|(i, &t)| (t, grams_for(req, i, sim, t)))
        .collect();
    if items.is_empty() {
        return Step::Done;
    }
    let kinds: Vec<(Ent, f32)> = items
        .iter()
        .filter_map(|&(i, g)| state::kind_of(&sim.world, i).map(|k| (k, g)))
        .collect();
    let mut probe = Mixer::default();
    for &(i, g) in &items {
        let p = state::profile(sim, i).unwrap_or_default();
        let pot = state::food_of(&sim.world, i)
            .map(|f| f.potency)
            .unwrap_or(1.0);
        probe.add(&p, g, pot);
    }
    let solids: f32 = items.iter().map(|(_, g)| *g).sum();
    let water_g = solids * m.water;
    let probe_profile = probe.finish((solids + water_g) * m.yield_, None);
    let composition = composition_score(sim, &m, &items, &probe_profile);
    let names: Vec<String> = {
        let mut by_mass = items.clone();
        by_mass.sort_by(|a, b| b.1.total_cmp(&a.1));
        by_mass
            .iter()
            .take(2)
            .map(|(i, _)| life::display_name(sim, *i))
            .collect()
    };
    let mut w = Worked::new();
    for &(item, g) in &items {
        w.take(
            sim,
            &Take {
                item,
                grams: g,
                fit: 1.0,
                condition: 1.0,
            },
            g,
        );
    }
    let (ambient, _) = state::surroundings(&sim.world, actor);
    if water_g > 0.0 {
        w.water(water_g, sim.now(), ambient.min(15.0), &sim.world);
    }
    let mut cook = get::<Cook>(sim, actor).unwrap_or_default();
    let ability = cook.ability(m.technique, mid);
    let t = tech(sim, m.technique);
    let (exec, reached) = execute(
        sim,
        ability,
        t.difficulty + 0.1,
        &t,
        m.heat,
        kitchen::catch_factor(sim, actor, &m.tools),
    );
    hurt(
        sim,
        actor,
        &t,
        m.minutes,
        ability,
        kitchen::knife_hazard(sim, actor),
    );
    let quality = (exec * w.input_quality() * composition).clamp(0.0, 1.0);
    let out_g = w.mixer.mass_g * m.yield_;
    let cuisine = probe_profile.cuisines.first().cloned().unwrap_or_default();
    let profile = w.mixer.finish(out_g, Some(&cuisine));
    let food = m
        .form
        .view(&sim.world)
        .try_cloned::<&Food>()
        .unwrap_or_default();
    let now = sim.now();
    let fs = mixed_state(&sim.world, &food, &w, now, reached);
    let method_name = life::display_name(sim, mid);
    let label = format!("{method_name} with {}", names.join(" and "));

    // The improvisation becomes a recipe its cook knows and can repeat.
    let r = Recipe {
        cuisine: cuisine.clone(),
        course: "main".into(),
        serves: (out_g / 350.0).max(0.5),
        product: m.form,
        form: m.form,
        steps: vec![RecipeStep {
            id: "cook".into(),
            after: Vec::new(),
            technique: m.technique,
            inputs: kinds
                .iter()
                .map(|&(k, g)| Input {
                    kind: k,
                    g,
                    ..Default::default()
                })
                .chain((water_g > 0.0).then(|| Input {
                    water: true,
                    g: water_g,
                    ..Default::default()
                }))
                .collect(),
            tools: m.tools.clone(),
            minutes: m.minutes,
            wait: 0.0,
            chill: false,
            heat: m.heat,
            yield_: m.yield_,
            output: Ent::NONE,
        }],
        serve_hot: m.serve_hot,
    };
    let rent = if !m.invent {
        None
    } else if let Some(same) = same_custom(sim, &cook, &r) {
        Some(same)
    } else {
        register_custom(sim, actor, r, &label, t.difficulty + 0.1)
    };
    let made = Made {
        recipe: rent.unwrap_or(Ent::NONE),
        cook: actor,
        quality,
        profile,
        servings: (out_g / 350.0).max(0.5),
        for_whom: Vec::new(),
    };
    let dish = spawn_food(
        sim,
        Produce {
            kind: m.form,
            into: here,
            grams: out_g.max(0.001),
            state: fs,
            made,
            label: Some(label),
            from: w.made_from(),
        },
    );
    w.pass_on(sim, dish, reached.is_some_and(|(c, _)| c >= 70.0));
    cook.practise(m.technique, Ent::NONE, t.difficulty);
    if let Some(rent) = rent {
        cook.practise(m.technique, rent, t.difficulty);
        if !cook.known.contains(&rent) {
            cook.known.push(rent);
        }
    }
    actor.view(&sim.world).set(cook);
    sim.emit(Cooked {
        cook: actor,
        recipe: rent.unwrap_or(Ent::NONE),
        dish,
        quality,
        servings: (out_g / 350.0).max(0.5),
        for_whom: Vec::new(),
        at: now,
    });
    Step::Done
}

/// A recipe of their own the cook already knows that is made the same way from the same kinds.
fn same_custom(sim: &Sim, cook: &Cook, r: &Recipe) -> Option<Ent> {
    let kinds = |r: &Recipe| {
        let mut k: Vec<Ent> = r
            .steps
            .iter()
            .flat_map(|s| s.inputs.iter().map(|i| i.kind))
            .collect();
        k.sort();
        k.dedup();
        k
    };
    let want = kinds(r);
    cook.known.iter().copied().find(|&k| {
        sim.defs
            .name_of(k)
            .is_some_and(|n| n.starts_with("food:custom/"))
            && recipe::recipe(sim, k).is_some_and(|o| {
                o.steps.len() == 1
                    && o.steps[0].technique == r.steps[0].technique
                    && kinds(&o) == want
            })
    })
}

/// Makes a recipe someone wrote or improvised into a recipe def they know.
pub fn register_custom(
    sim: &mut Sim,
    author: Ent,
    r: Recipe,
    label: &str,
    difficulty: f32,
) -> Option<Ent> {
    recipe::check(&r).ok()?;
    let e: Ent = sim.world.entity().into();
    let product = r.product;
    e.view(&sim.world).set(Name {
        text: label.to_string(),
        plural: false,
    });
    e.view(&sim.world).set(r);
    sim.name_def(&format!("food:custom/{}", e.0), e).ok()?;
    if let Some(book) = sim.try_single::<Cookbook>()
        && book.ready
    {
        let book = sim.single_mut::<Cookbook>();
        book.recipes.push(e);
        book.difficulty.insert(e, difficulty.clamp(0.0, 1.0));
        book.making.entry(product).or_default().push(e);
    }
    sim.emit(Invented {
        cook: author,
        recipe: e,
    });
    Some(e)
}

/// Fields of a written recipe that name entities: their values are indexes into the request's refs.
const ENTITY_FIELDS: [&str; 5] = ["kind", "technique", "output", "product", "form"];

fn resolve_refs(v: &mut serde_json::Value, refs: &[Ent]) -> Result<(), Refusal> {
    match v {
        serde_json::Value::Object(map) => {
            for (k, x) in map.iter_mut() {
                if ENTITY_FIELDS.contains(&k.as_str()) {
                    let i = x.as_u64().ok_or_else(|| {
                        Refusal::new("base:bad_request", format!("{k} must be a ref index"))
                    })?;
                    let e = refs.get(i as usize).ok_or_else(|| {
                        Refusal::new("base:bad_request", format!("{k}: no ref {i}"))
                    })?;
                    *x = serde_json::Value::from(e.0);
                } else {
                    resolve_refs(x, refs)?;
                }
            }
        }
        serde_json::Value::Array(items) => {
            for x in items {
                resolve_refs(x, refs)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn written(req: &ActionRequest) -> Result<(Recipe, String), Refusal> {
    let mut v =
        req.params.get("recipe").cloned().ok_or_else(|| {
            Refusal::new("base:bad_request", "food:write_recipe needs params.recipe")
        })?;
    resolve_refs(&mut v, &req.refs)?;
    let r: Recipe =
        serde_json::from_value(v).map_err(|e| Refusal::new("base:bad_request", e.to_string()))?;
    let name = req
        .params
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("a recipe of one's own")
        .to_string();
    Ok((r, name))
}

fn validate_write(sim: &Sim, _actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let (r, _) = written(req)?;
    recipe::check(&r).map_err(|e| Refusal::new("food:bad_recipe", e))?;
    for s in &r.steps {
        if s.technique
            .view(&sim.world)
            .try_cloned::<&Technique>()
            .is_none()
        {
            return Err(Refusal::new("food:bad_recipe", "unknown technique"));
        }
        for i in &s.inputs {
            if !i.kind.is_none() && i.kind.view(&sim.world).try_cloned::<&Food>().is_none() {
                return Err(Refusal::new(
                    "food:bad_recipe",
                    "an input is not a food kind",
                ));
            }
        }
    }
    if !r.product.is_none() && r.product.view(&sim.world).try_cloned::<&Food>().is_none() {
        return Err(Refusal::new(
            "food:bad_recipe",
            "product is not a food kind",
        ));
    }
    Ok(())
}

fn write_effect(sim: &mut Sim, actor: Ent, req: &ActionRequest) -> Step {
    let Ok((mut r, name)) = written(req) else {
        return Step::Done;
    };
    if r.product.is_none() {
        r.product = if r.form.is_none() {
            sim.def("food:form/dish").unwrap_or(Ent::NONE)
        } else {
            r.form
        };
    }
    let hardest = r
        .steps
        .iter()
        .map(|s| tech(sim, s.technique).difficulty)
        .fold(0.0f32, f32::max);
    if let Some(e) = register_custom(sim, actor, r, &name, hardest)
        && let Some(mut cook) = get::<Cook>(sim, actor)
    {
        cook.known.push(e);
        actor.view(&sim.world).set(cook);
    }
    Step::Done
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Batch>("food:Batch")?;
    sim.component::<Part>("food:Part")?;
    sim.component::<Cooking>("food:Cooking")?;
    sim.observable::<Cooked>("food:Cooked")?;
    sim.observable::<Invented>("food:Invented")?;
    let kind = sim.on_event("food:batch_ready", |sim, ev| on_wake(sim, ev.subject))?;
    sim.insert_res(WakeKind(kind));

    agency::define(
        sim,
        ActionDef::new("food:cook")
            .of(USE)
            .by(&["base:Place"])
            .here()
            .when(kitchen::equipped)
            .form(crate::forms::cook())
            .infer(infer_eaters)
            .validate(validate_cook)
            .duration(|sim, actor, req, _| {
                let Ok(j) = job(sim, actor, req) else {
                    return Duration::mins(1);
                };
                let b = j.batch.and_then(|e| batch(sim, e));
                match next_step(sim, &j.r, b.as_ref(), j.batch.unwrap_or(Ent::NONE)) {
                    Ok(i) => Duration::from_secs_f64(
                        step_minutes(sim, actor, &j, &j.r.steps[i]) as f64 * 60.0,
                    ),
                    Err(_) => Duration::mins(1),
                }
            })
            .effect(|sim, actor, req, _| cook_effect(sim, actor, req))
            .on_start(|sim, actor, req| {
                current_batch(sim, actor, req);
            })
            .on_interrupt(|sim, actor, _, _| stop_cooking(sim, actor)),
    )?;
    sim.subscribe::<agency::ActionFailed>(|sim, f| {
        if f.request.kind() == "food:cook" {
            stop_cooking(sim, f.actor);
        }
    });

    agency::define(
        sim,
        ActionDef::new("food:improvise")
            .of(USE)
            .by(&["base:Place"])
            .here()
            .when(kitchen::equipped)
            .form(crate::forms::improvise())
            .validate(validate_improvise)
            .duration(|sim, actor, req, _| {
                let m = req.refs.first().and_then(|m| recipe::method(sim, *m));
                let minutes = m.as_ref().map(|m| m.minutes).unwrap_or(15.0);
                let total: f32 = req
                    .targets
                    .iter()
                    .enumerate()
                    .map(|(i, t)| grams_for(req, i, sim, *t))
                    .sum();
                let ability = get::<Cook>(sim, actor)
                    .map(|c| c.ability(m.map(|m| m.technique).unwrap_or(Ent::NONE), Ent::NONE))
                    .unwrap_or(0.3);
                Duration::from_secs_f64(
                    (minutes * (0.6 + 0.4 * total / 600.0) * (1.45 - 0.6 * ability)) as f64 * 60.0,
                )
            })
            .effect(|sim, actor, req, _| improvise_effect(sim, actor, req)),
    )?;

    agency::define(
        sim,
        ActionDef::new("food:write_recipe")
            .of(USE)
            .by(&["base:Writable"])
            .in_hand()
            .form(crate::forms::write_recipe())
            .validate(validate_write)
            .duration(|_, _, req, _| {
                let steps = req
                    .params
                    .get("recipe")
                    .and_then(|r| r.get("steps"))
                    .and_then(|s| s.as_array())
                    .map(|a| a.len())
                    .unwrap_or(1);
                Duration::mins(2 + steps as u64 * 2)
            })
            .effect(|sim, actor, req, _| write_effect(sim, actor, req)),
    )?;
    Ok(())
}

/// Load of a microbe in a food object now, log10 CFU/g; `None` when absent.
pub fn load_of(sim: &Sim, item: Ent, microbe: Ent) -> Option<Load> {
    state::state(sim, item)?
        .loads
        .into_iter()
        .find(|l| l.microbe == microbe)
}

/// Who a dish is for and so how much of it to make. Named people are who it is for; with nobody named it is
/// for whoever would eat it now: the cook and those of the household at home who could eat
/// ([`crate::decide::eaters`]). A meal is as much as they are hungry for ([`crate::decide::meal_servings`]),
/// anything else a serving each, unless the request already says how much.
fn infer_eaters(sim: &Sim, actor: Ent, req: &mut ActionRequest) {
    if requested_batch(sim, req).is_some() || req.refs.is_empty() {
        return;
    }
    let named = req.refs.iter().skip(1).any(|e| life::is_person(sim, *e));
    // What is made for later (a loaf, a stock, a sauce) is made as the recipe makes it, not by the mouth.
    let meal = recipe::recipe(sim, req.refs[0]).is_none_or(|r| crate::decide::is_meal(&r.course));
    if !named && !meal {
        return;
    }
    if !named && let Some(here) = space::place_of(sim, actor) {
        let kitchen = crate::person::home_kitchen(sim, actor).unwrap_or(here);
        req.refs
            .extend(crate::decide::eaters(sim, actor, kitchen, here));
    }
    if req.params.get("servings").is_none() {
        let eaters: Vec<Ent> = req
            .refs
            .iter()
            .skip(1)
            .copied()
            .filter(|e| life::is_person(sim, *e))
            .collect();
        let servings = match recipe::recipe(sim, req.refs[0]) {
            Some(r) if meal => crate::decide::meal_servings(sim, &eaters, &r),
            _ => eaters.len().max(1) as f32,
        };
        *req = std::mem::take(req).param("servings", servings as f64);
    }
}

/// What is missing for a recipe, as the cook would be told.
fn missing_words(sim: &Sim, m: &Missing) -> String {
    let named = |s: &str| match sim.def(s) {
        Some(e) => life::display_name(sim, e),
        None => s.rsplit('/').next().unwrap_or(s).replace('_', " "),
    };
    match m {
        Missing::Ingredient { input, grams } => {
            format!(
                "You don't have the {} it needs (about {grams:.0} g).",
                named(input)
            )
        }
        Missing::Tool(t) => format!("You'd need a {} for it here.", named(t)),
        Missing::Part(p) => format!("Part of it isn't ready: the {}.", named(p)),
    }
}
