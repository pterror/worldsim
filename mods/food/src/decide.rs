//! How people decide what to do about food: eat, cook, carry on with a dish, cook ahead, improvise, put
//! shopping away, throw out what has gone off, and shop. Everything proposed here is an ordinary request
//! the player could make too.

use crate::cook::{self, Part, feasibility_with};
use crate::eat;
use crate::kind::Food;
use crate::kitchen::{self, capabilities, food_at_hand, proper_storage, things_in};
use crate::person::{self, Cook, Palate, get, home_kitchen, liking_of};
use crate::recipe::{self, Cookbook, Method};
use crate::state;
use crate::stock::{self, Errand, nearest_shop_for, shopping_list};
use flecs_ecs::prelude::*;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{calendar, decide, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};
use worldsim_needs::needs;

const PURPOSE: &str = "purpose";

fn purpose(req: &ActionRequest) -> Option<&str> {
    req.params.get(PURPOSE).and_then(|p| p.as_str())
}

fn hunger(sim: &Sim, who: Ent) -> f64 {
    needs(sim, who)
        .map(|n| n.hunger.at(sim.now()))
        .unwrap_or(0.0)
}

/// How much the hour of day calls for a meal, 0..1.
pub fn mealtime(t: Time) -> f64 {
    let c = calendar::to_civil(t);
    let h = c.hour as f64 + c.minute as f64 / 60.0;
    let peak = |centre: f64, half: f64| (1.0 - ((h - centre).abs() / half)).max(0.0);
    peak(7.5, 1.5).max(peak(12.75, 1.25)).max(peak(18.75, 1.5))
}

/// How long eating answers a mealtime: as wide as a mealtime's pull, so someone who has eaten has had the
/// meal it calls for.
const MEAL_ANSWERED: Duration = Duration::hours(3);

/// How much the hour calls `who` to a meal, 0..1: as [`mealtime`], unless they have already eaten in it.
fn meal_due(sim: &Sim, who: Ent) -> f64 {
    if eaten_within(sim, who, MEAL_ANSWERED) > 0 {
        0.0
    } else {
        mealtime(sim.now())
    }
}

fn age(sim: &Sim, who: Ent) -> i64 {
    life::age_years(sim, who).unwrap_or(30)
}

/// Whether `who` may take `food` to eat: theirs, everyone's, or they are desperate.
fn is_mine(sim: &Sim, who: Ent, food: Ent, h: f64) -> bool {
    match state::made(sim, food) {
        Some(m) if !m.for_whom.is_empty() => m.for_whom.contains(&who) || h > 0.9,
        _ => true,
    }
}

/// How fit `food` is to eat as it is, 0..1: made food fully, ingredients by how normal it is to eat them
/// on their own.
pub fn as_is(sim: &Sim, food: Ent) -> f32 {
    if state::made(sim, food).is_some_and(|_| !food.view(&sim.world).has(Part::id())) {
        return 1.0;
    }
    state::food_of(&sim.world, food)
        .map(|f| f.snack)
        .unwrap_or(0.0)
}

fn edible_now(sim: &Sim, who: Ent, food: Ent, h: f64) -> bool {
    let Some(f) = state::food_of(&sim.world, food) else {
        return false;
    };
    if !f.raw_ok && state::made(sim, food).is_none() {
        return false;
    }
    // Only the desperate eat what is not food on its own.
    if as_is(sim, food) < if h > 0.85 { 0.1 } else { 0.3 } {
        return false;
    }
    !eat::refuses(sim, who, food)
}

fn eat_candidates(sim: &Sim, who: Ent, pool: &[Ent], h: f64) -> Vec<(f32, Ent)> {
    let Some(palate) = get::<Palate>(sim, who) else {
        return Vec::new();
    };
    let mut out: Vec<(f32, Ent)> = pool
        .iter()
        .copied()
        .filter(|f| is_mine(sim, who, *f, h) && edible_now(sim, who, *f, h))
        .filter_map(|f| {
            let p = state::profile(sim, f)?;
            let mut score = liking_of(sim, who, &palate, f, &p) + as_is(sim, f) * 0.4;
            if let Some(m) = state::made(sim, f) {
                score += 0.25;
                if m.for_whom.contains(&who) {
                    score += 0.3;
                }
            }
            Some((score, f))
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.truncate(3);
    out
}

/// Eaters for a meal cooked here now: the cook and household members nearby who could eat.
pub(crate) fn eaters(sim: &Sim, cook: Ent, kitchen: Ent, here: Ent) -> Vec<Ent> {
    let mut places = vec![here];
    places.extend(space::exits(sim, here).into_iter().map(|x| x.to));
    let mut out = vec![cook];
    for p in places {
        for e in space::contents(sim, p) {
            if e != cook
                && life::is_person(sim, e)
                && home_kitchen(sim, e) == Some(kitchen)
                && (hunger(sim, e) >= 0.25 || meal_due(sim, e) > 0.3)
                && !out.contains(&e)
            {
                out.push(e);
            }
        }
    }
    out
}

/// Servings of `rec` that make a meal for `eaters`: as much as each one's hunger asks for, within a
/// sitting, and a serving at least.
pub(crate) fn meal_servings(sim: &Sim, eaters: &[Ent], rec: &recipe::Recipe) -> f32 {
    let (profile, made_g) = recipe::nominal(sim, rec, &mut Default::default());
    let serving_g = made_g / rec.serves;
    if eaters.is_empty() || serving_g <= 0.0 {
        return 1.0;
    }
    eaters
        .iter()
        .map(|e| {
            let g = eat::appetite_g(sim, *e, eat::sating_100(&profile)).min(eat::MEAL_MAX_G);
            (g / serving_g).max(1.0)
        })
        .sum()
}

/// A dish others in the household will eat already waiting here.
fn meal_waiting(sim: &Sim, who: Ent, pool: &[Ent]) -> bool {
    pool.iter().any(|f| {
        state::made(sim, *f).is_some_and(|m| {
            m.servings >= 0.75 && (m.for_whom.is_empty() || m.for_whom.contains(&who))
        }) && !state::looks_spoiled(sim, *f)
    })
}

/// Expected liking of a recipe's dish for `who`, from its nominal profile.
fn recipe_liking(sim: &Sim, palate: &Palate, r: Ent, rec: &recipe::Recipe) -> f32 {
    let Some(f) = rec.product.view(&sim.world).try_cloned::<&Food>() else {
        return 0.0;
    };
    let p = recipe::kind_profile(&f);
    if p.traits
        .iter()
        .any(|t| palate.avoid.contains(t) || palate.allergies.contains(t))
    {
        return -3.0;
    }
    let mut l = palate.flavor_fit(&p.flavor) * 0.6 + palate.learned(r) * 0.5;
    if let Some(c) = p.cuisines.first() {
        l += (palate.familiarity(c) - 0.4) * 0.3;
    }
    l
}

/// Whether a course is something to cook as a meal (not a sauce, stock or bread made for later).
pub(crate) fn is_meal(course: &str) -> bool {
    !matches!(course, "sauce" | "component" | "bread" | "drink")
}

fn course_fits(course: &str, t: Time) -> f32 {
    let h = calendar::to_civil(t).hour;
    match (course, h) {
        ("breakfast", 5..=10) => 0.3,
        ("breakfast", _) => -0.3,
        ("main" | "soup" | "salad", 11..=21) => 0.15,
        ("main", 5..=10) => -0.25,
        ("dessert" | "sauce" | "component" | "drink" | "bread", _) => -0.4,
        _ => 0.0,
    }
}

fn propose_cooking(
    sim: &Sim,
    actor: Ent,
    here: Ent,
    kitchen: Ent,
    pool: &[Ent],
    out: &mut Vec<ActionRequest>,
) {
    let Some(cook) = get::<Cook>(sim, actor) else {
        return;
    };
    let Some(palate) = get::<Palate>(sim, actor) else {
        return;
    };
    let caps = capabilities(sim, actor);
    if kitchen::fit(&caps, "hob").is_none() && kitchen::fit(&caps, "oven").is_none() {
        return;
    }
    let st = cook::stuff(sim, pool);
    let eaters = eaters(sim, actor, kitchen, here);
    let at_least = eaters.len().max(1) as f32;
    let now = sim.now();
    let book = sim.single::<Cookbook>();
    let mut scored: Vec<(f32, Ent, f32)> = Vec::new();
    for &r in cook.known.iter() {
        let Some(rec) = recipe::recipe(sim, r) else {
            continue;
        };
        if !is_meal(&rec.course) {
            continue;
        }
        let wanted = meal_servings(sim, &eaters, &rec);
        let feasible =
            |s: f32| feasibility_with(sim, &caps, &st, &rec, s / rec.serves, &[], None, &[]);
        // As much as is wanted if there is enough for it, else a serving each.
        let (mut servings, (mut missing, mut fit)) = (wanted, feasible(wanted));
        if !missing.is_empty() && wanted > at_least {
            servings = at_least;
            (missing, fit) = feasible(at_least);
        }
        // One missing ingredient that a feasible recipe makes (cooked rice, a sauce, stock) is made first.
        let mut plan = (r, servings);
        if let [cook::Missing::Ingredient { input, grams }] = missing.as_slice() {
            let Some(made) = book
                .making
                .get(&sim.def(input).unwrap_or(Ent::NONE))
                .and_then(|makers| {
                    makers.iter().find_map(|&m| {
                        let mrec = recipe::recipe(sim, m)?;
                        let made_g = recipe::nominal(sim, &mrec, &mut Default::default()).1;
                        let s = (grams * 1.1 / made_g.max(1.0)).max(0.5);
                        feasibility_with(sim, &caps, &st, &mrec, s, &[], None, &[])
                            .0
                            .is_empty()
                            .then_some((m, mrec.serves * s))
                    })
                })
            else {
                continue;
            };
            plan = made;
        } else if !missing.is_empty() {
            continue;
        }
        let total_min: f32 = rec
            .steps
            .iter()
            .map(|s| {
                s.minutes
                    + if s.wait <= cook::ATTENDED_WAIT_MIN && !s.chill {
                        s.wait
                    } else {
                        0.0
                    }
            })
            .sum();
        let detour = if plan.0 == r { 0.0 } else { 0.15 };
        let score =
            recipe_liking(sim, &palate, r, &rec) + fit * 0.4 + course_fits(&rec.course, now)
                - total_min / 240.0
                - detour;
        scored.push((score, plan.0, plan.1));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.dedup_by_key(|s| s.1);
    for (score, r, servings) in scored.into_iter().take(2) {
        let mut req = ActionRequest::using("food:cook")
            .about(r)
            .param("servings", servings as f64)
            .param(PURPOSE, "food:meal")
            .param("expect", score as f64);
        for e in &eaters {
            req = req.about(*e);
        }
        out.push(req);
    }
    if out.iter().all(|r| r.kind() != "food:cook")
        && let Some(req) = improvisation(sim, actor, &caps, pool, at_least)
    {
        out.push(req);
    }
}

/// Ingredients chosen for an improvised dish, with grams.
type Picked = Vec<(Ent, f32)>;

/// Picks a method and ingredients to improvise a meal from what is at hand.
fn improvisation(
    sim: &Sim,
    actor: Ent,
    caps: &[(String, f32)],
    pool: &[Ent],
    servings: f32,
) -> Option<ActionRequest> {
    let book = sim.try_single::<Cookbook>()?;
    let palate = get::<Palate>(sim, actor)?;
    let usable: Vec<Ent> = pool
        .iter()
        .copied()
        .filter(|f| !state::looks_spoiled(sim, *f) && !eat::refuses(sim, actor, *f))
        .collect();
    let mut best: Option<(f32, Ent, Picked)> = None;
    for &mid in &book.methods {
        let Some(m) = recipe::method(sim, mid) else {
            continue;
        };
        if m.tools.iter().any(|t| kitchen::fit(caps, t).is_none()) {
            continue;
        }
        if m.water > 0.0 && kitchen::fit(caps, "water").is_none() {
            continue;
        }
        let Some(picked) = fill_roles(sim, &m, &usable, servings) else {
            continue;
        };
        let probe = probe_profile(sim, &m, &picked);
        let score = cook::composition_score(sim, &m, &picked, &probe)
            + palate.flavor_fit(&probe.flavor) * 0.3;
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, mid, picked));
        }
    }
    let (score, mid, picked) = best?;
    if score < 0.35 {
        return None;
    }
    let mut req = ActionRequest::using("food:improvise")
        .about(mid)
        .param(PURPOSE, "food:meal");
    let grams: Vec<f64> = picked.iter().map(|(_, g)| *g as f64).collect();
    for (item, _) in &picked {
        req = req.target(*item);
    }
    Some(req.param("grams", grams))
}

fn probe_profile(sim: &Sim, m: &Method, picked: &[(Ent, f32)]) -> state::Profile {
    let mut mixer = recipe::Mixer::default();
    for &(i, g) in picked {
        let p = state::profile(sim, i).unwrap_or_default();
        let pot = state::food_of(&sim.world, i)
            .map(|f| f.potency)
            .unwrap_or(1.0);
        mixer.add(&p, g, pot);
    }
    let solids: f32 = picked.iter().map(|(_, g)| *g).sum();
    mixer.finish((solids * (1.0 + m.water)) * m.yield_, None)
}

/// For each role of a method, the most perishable fitting food, in an amount within the role's share.
fn fill_roles(sim: &Sim, m: &Method, pool: &[Ent], servings: f32) -> Option<Vec<(Ent, f32)>> {
    let total = 380.0 * servings;
    let mut picked: Vec<(Ent, f32)> = Vec::new();
    for r in &m.roles {
        let mut cands: Vec<(f32, Ent)> = pool
            .iter()
            .copied()
            .filter(|i| !picked.iter().any(|(p, _)| p == i))
            .filter_map(|i| {
                let f = state::food_of(&sim.world, i)?;
                let fits = r.categories.contains(&f.category)
                    || r.classes.iter().any(|c| f.classes.contains(c));
                if !fits {
                    return None;
                }
                if m.heat.is_none() && !f.raw_ok && state::made(sim, i).is_none() {
                    return None;
                }
                let s = state::state(sim, i)?;
                Some((state::spoilage(&sim.world, &f, &s), i))
            })
            .collect();
        cands.sort_by(|a, b| b.0.total_cmp(&a.0));
        match cands.first() {
            Some(&(_, item)) => {
                let share = (r.min + r.max) / 2.0;
                let g = (total * share).min(state::mass_g(&sim.world, item));
                if g > 0.5 {
                    picked.push((item, g));
                }
            }
            None if r.required => return None,
            None => {}
        }
    }
    (!picked.is_empty()).then_some(picked)
}

/// Cooking ahead: a liked recipe that wants an ingredient in a state it can only reach with time (rice a
/// day old), for which a known recipe makes the ingredient now.
fn propose_prep(sim: &Sim, actor: Ent, pool: &[Ent], out: &mut Vec<ActionRequest>) {
    let (Some(cook), Some(palate)) = (get::<Cook>(sim, actor), get::<Palate>(sim, actor)) else {
        return;
    };
    let st = cook::stuff(sim, pool);
    let book = sim.single::<Cookbook>();
    let caps = capabilities(sim, actor);
    for &r in cook.known.iter() {
        let Some(rec) = recipe::recipe(sim, r) else {
            continue;
        };
        if recipe_liking(sim, &palate, r, &rec) < 0.15 {
            continue;
        }
        for s in &rec.steps {
            for i in s
                .inputs
                .iter()
                .filter(|i| i.stale_min > 0.0 && !i.kind.is_none())
            {
                // What is already made goes stale with time, however fresh it is now.
                let have_g: f32 = pool
                    .iter()
                    .filter(|f| stock::is_kind(sim, **f, i.kind) && !state::looks_spoiled(sim, **f))
                    .map(|f| state::mass_g(&sim.world, *f))
                    .sum();
                if have_g >= i.g {
                    continue;
                }
                let Some(makers) = book.making.get(&i.kind) else {
                    continue;
                };
                for &maker in makers {
                    let Some(mrec) = recipe::recipe(sim, maker) else {
                        continue;
                    };
                    let need_g = i.g * 1.1;
                    let made_g = recipe::nominal(sim, &mrec, &mut Default::default()).1;
                    let scale = (need_g / made_g.max(1.0)).max(0.5);
                    let (missing, _) =
                        feasibility_with(sim, &caps, &st, &mrec, scale, &[], None, &[]);
                    if missing.is_empty() {
                        out.push(
                            ActionRequest::using("food:cook")
                                .about(maker)
                                .param("servings", (mrec.serves * scale) as f64)
                                .param(PURPOSE, "food:prep"),
                        );
                        return;
                    }
                }
            }
        }
    }
}

fn propose_stowing(sim: &Sim, actor: Ent, here: Ent, out: &mut Vec<ActionRequest>) {
    let now = sim.now();
    for item in worldsim_base::carry::at_hand(sim, actor) {
        let Some(f) = state::food_of(&sim.world, item) else {
            continue;
        };
        match proper_storage(sim, here, &f) {
            Some(store) => out.push(
                ActionRequest::new("base:put")
                    .target(item)
                    .target(store)
                    .param(PURPOSE, "food:stow"),
            ),
            None => out.push(
                ActionRequest::new("base:put")
                    .target(item)
                    .param(PURPOSE, "food:stow"),
            ),
        }
    }
    // Leftovers and perishables left out: take them to put them away.
    for item in space::contents(sim, here) {
        let v = item.view(&sim.world);
        if !v.has(state::FoodState::id()) || v.has(Part::id()) {
            continue;
        }
        if kitchen::properly_kept(sim, item) {
            continue;
        }
        let Some(s) = state::state(sim, item) else {
            continue;
        };
        let age_h = (now - s.made).as_hours_f64();
        let fresh_dish = state::made(sim, item).is_some() && age_h < 1.5;
        if fresh_dish || s.temp_c > 45.0 || state::looks_spoiled(sim, item) {
            continue;
        }
        out.push(
            ActionRequest::new("base:take")
                .target(item)
                .param(PURPOSE, "food:stow"),
        );
        break;
    }
}

fn propose_discard(sim: &Sim, actor: Ent, here: Ent, out: &mut Vec<ActionRequest>) {
    let caution = get::<Palate>(sim, actor).map(|p| p.caution).unwrap_or(0.5);
    let now = sim.now();
    for item in things_in(sim, here) {
        let v = item.view(&sim.world);
        if !v.has(state::FoodState::id()) || v.has(Part::id()) {
            continue;
        }
        let old_leftover = state::made(sim, item).is_some()
            && state::state(sim, item).is_some_and(|s| {
                (now - s.made).as_hours_f64() > 24.0 * (6.0 - 3.0 * caution as f64)
            });
        if state::looks_spoiled(sim, item) || old_leftover {
            if let Some(bin) = bin_in(sim, here) {
                out.push(
                    ActionRequest::new("base:put")
                        .target(item)
                        .target(bin)
                        .param(PURPOSE, TIDY),
                );
            }
            return;
        }
    }
}

/// Throwing food away: into a bin.
const TIDY: &str = "food:tidy";

/// A bin where `actor` is.
fn bin_in(sim: &Sim, here: Ent) -> Option<Ent> {
    let id = sim.names.id(crate::eat::BIN)?;
    things_in(sim, here)
        .into_iter()
        .find(|e| e.view(&sim.world).has(Entity::new(id)))
}

/// What the kitchen is short of, less what `actor` is already carrying home.
fn still_to_buy(sim: &Sim, actor: Ent, kitchen: Ent) -> Vec<(Ent, f32)> {
    let mut list = shopping_list(sim, kitchen);
    if list.is_empty() {
        return list;
    }
    for e in kitchen::carried(sim, actor) {
        let kinds = state::kinds_of(&sim.world, e);
        let mut grams = None;
        for (kind, g) in list.iter_mut() {
            if kinds.contains(kind) {
                *g -= *grams.get_or_insert_with(|| state::mass_g(&sim.world, e));
            }
        }
    }
    list.retain(|(_, g)| *g > 1.0);
    list
}

fn propose_shopping(sim: &Sim, actor: Ent, here: Ent, kitchen: Ent, out: &mut Vec<ActionRequest>) {
    let now = sim.now();
    let go_home = here != kitchen
        && worldsim_base::carry::at_hand(sim, actor)
            .iter()
            .any(|e| state::is_food(sim, *e));
    let home = |out: &mut Vec<ActionRequest>| {
        out.push(
            ActionRequest::new("base:go")
                .target(kitchen)
                .param(PURPOSE, "food:home"),
        );
    };
    let shop_here = stock::serving_shop_at(sim, here);
    // Someone else in the household is already out shopping for this kitchen.
    let others_errand = stock::errand(sim, kitchen, now).is_some_and(|e| e.by != actor);
    if shop_here.is_none() && (go_home || others_errand) {
        if go_home {
            home(out);
        }
        return;
    }
    // With no shop open there is nothing to buy or go to.
    if shop_here.is_none() && !stock::any_shop_open(sim) {
        if go_home {
            home(out);
        }
        return;
    }
    let list = still_to_buy(sim, actor, kitchen);
    if let Some(shop) = shop_here
        && !list.is_empty()
    {
        let mut items = Vec::new();
        for (kind, grams) in &list {
            items.extend(
                stock::units_on_shelf(sim, shop, *kind, *grams)
                    .into_iter()
                    .filter(|i| space::place_of(sim, *i) == Some(here)),
            );
        }
        if !items.is_empty() {
            let mut req = ActionRequest::new("society:buy")
                .param("for", "household")
                .param(PURPOSE, "food:shop");
            req.targets = items;
            out.push(req);
            return;
        }
    }
    if go_home {
        home(out);
        return;
    }
    if list.is_empty() || others_errand {
        return;
    }
    let kinds: Vec<Ent> = list.iter().map(|(k, _)| *k).collect();
    if let Some((shop, at)) = nearest_shop_for(sim, here, &kinds) {
        out.push(
            ActionRequest::new("base:go")
                .target(at)
                .about(shop)
                .param(PURPOSE, "food:shop"),
        );
    }
}

/// Whether someone other than `actor` is working on batch `b` at this moment.
fn being_cooked_by_other(sim: &Sim, actor: Ent, b: Ent, bb: &cook::Batch) -> bool {
    bb.cook != actor
        && get::<cook::Cooking>(sim, bb.cook).is_some_and(|c| c.batch == b)
        && agency::doing(sim, bb.cook).is_some_and(|d| d.request.kind() == "food:cook")
}

/// Hungry and nothing to eat here: go home, if there is something there to eat.
fn propose_finding_food(sim: &Sim, actor: Ent, here: Ent, h: f64, out: &mut Vec<ActionRequest>) {
    let Some(k) = home_kitchen(sim, actor).filter(|k| *k != here) else {
        return;
    };
    let snacking = may_snack(sim, actor, h, meal_underway_at(sim, actor, k));
    // What would be eaten there, by the same rules as when there.
    if things_in(sim, k).into_iter().any(|f| {
        state::is_food(sim, f)
            && f.view(&sim.world).has(state::FoodState::id())
            && !f.view(&sim.world).has(Part::id())
            && (snacking || state::made(sim, f).is_some())
            && worldsim_base::access::permitted(sim, actor, f)
            && is_mine(sim, actor, f, h)
            && edible_now(sim, actor, f, h)
            && crate::eat::eater_besides(sim, actor, f).is_none()
    }) {
        out.push(
            ActionRequest::new("base:go")
                .target(k)
                .param(PURPOSE, "food:home"),
        );
    }
}

fn proposer(sim: &Sim, actor: Ent, out: &mut Vec<ActionRequest>) {
    if get::<Palate>(sim, actor).is_none() {
        return;
    }
    let Some(here) = space::place_of(sim, actor) else {
        return;
    };
    let h = hunger(sim, actor);
    let pool = food_at_hand(sim, actor);
    let years = age(sim, actor);
    let home = home_kitchen(sim, actor);

    let cook_age = years >= 10;
    // A meal someone in the household has under way here, which nobody should start another of.
    let mut meal_underway = false;
    for b in things_in(sim, here) {
        let Some(bb) = cook::batch(sim, b) else {
            continue;
        };
        let Some(rec) = recipe::recipe(sim, bb.recipe) else {
            continue;
        };
        meal_underway |=
            is_meal(&rec.course) && (bb.for_whom.is_empty() || bb.for_whom.contains(&actor));
        // Carrying on with a batch whose wait is over, unless someone else is at it now.
        if cook_age
            && !being_cooked_by_other(sim, actor, b, &bb)
            && cook::next_step(sim, &rec, Some(&bb), b).is_ok()
        {
            out.push(
                ActionRequest::using("food:cook")
                    .target(b)
                    .param(PURPOSE, "food:resume"),
            );
        }
    }

    if Some(here) == home {
        let kitchen = here;
        if cook_age
            && !meal_underway
            && (h >= 0.3 || meal_due(sim, actor) > 0.4)
            && !meal_waiting(sim, actor, &pool)
        {
            propose_cooking(sim, actor, here, kitchen, &pool, out);
        }
        if years >= 8 {
            propose_stowing(sim, actor, here, out);
            propose_discard(sim, actor, here, out);
        }
        if years >= 12 && h < 0.5 && (17..=22).contains(&calendar::to_civil(sim.now()).hour) {
            propose_prep(sim, actor, &pool, out);
        }
    }
    if years >= 14
        && let Some(k) = home
    {
        propose_shopping(sim, actor, here, k, out);
    }

    if h >= 0.3 {
        let snacking = may_snack(sim, actor, h, meal_underway);
        let usable: Vec<Ent> = pool
            .iter()
            .copied()
            .filter(|f| snacking || state::made(sim, *f).is_some())
            .collect();
        let cands: Vec<Ent> = eat_candidates(sim, actor, &usable, h)
            .into_iter()
            .map(|(_, f)| f)
            .collect();
        for f in &cands {
            out.push(
                ActionRequest::consuming("food:eat")
                    .target(*f)
                    .param(PURPOSE, "food:meal"),
            );
        }
        if cands.is_empty() && !here.view(&sim.world).has(person::Kitchen::id()) {
            propose_finding_food(sim, actor, here, h, out);
        }
    }
}

/// Whether `who` would eat food not made into a dish: not while a meal for them is under way, and not
/// again soon after eating, unless really hungry.
fn may_snack(sim: &Sim, who: Ent, h: f64, meal_underway: bool) -> bool {
    h >= 0.75 || !meal_underway && eaten_within(sim, who, Duration::hours(1)) < 2
}

/// Whether a batch of a meal for `who` is under way in `place`.
fn meal_underway_at(sim: &Sim, who: Ent, place: Ent) -> bool {
    things_in(sim, place).into_iter().any(|b| {
        cook::batch(sim, b).is_some_and(|bb| {
            (bb.for_whom.is_empty() || bb.for_whom.contains(&who))
                && recipe::recipe(sim, bb.recipe).is_some_and(|r| is_meal(&r.course))
        })
    })
}

/// How many times `who` has eaten in the last `d`.
fn eaten_within(sim: &Sim, who: Ent, d: Duration) -> usize {
    let since = Time(sim.now().0 - d.0 as i64);
    get::<person::Meals>(sim, who)
        .map(|m| m.recent.iter().filter(|x| x.at > since).count())
        .unwrap_or(0)
}

fn appraiser(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    let p = purpose(req);
    let h = hunger(sim, actor);
    let meal = meal_due(sim, actor);
    match (req.kind(), p) {
        ("food:eat", _) => {
            let Some(&food) = req.targets.first() else {
                return 0.0;
            };
            let liking = get::<Palate>(sim, actor)
                .and_then(|pal| {
                    state::profile(sim, food).map(|pr| liking_of(sim, actor, &pal, food, &pr))
                })
                .unwrap_or(0.0) as f64;
            let served = state::made(sim, food).is_some_and(|m| m.for_whom.contains(&actor));
            let plain = (as_is(sim, food) as f64 - 0.8) * 0.6;
            h * 2.2 - 0.55 + liking * 0.35 + meal * 0.2 + plain + if served { 0.35 } else { 0.0 }
        }
        ("food:cook", Some("food:resume")) => 1.0,
        ("food:cook", Some("food:prep")) => 0.25 - h * 0.3,
        ("food:cook", _) => {
            let expect = req
                .params
                .get("expect")
                .and_then(|e| e.as_f64())
                .unwrap_or(0.0);
            let skill = get::<Cook>(sim, actor).map(|c| c.skill).unwrap_or(0.3) as f64;
            let others = req.refs.len().saturating_sub(2) as f64;
            h * 1.7 - 0.45 + meal * 0.35 + expect * 0.3 + skill * 0.2 + others * 0.08
        }
        ("food:improvise", _) => h * 1.6 - 0.55 + meal * 0.3,
        ("base:put" | "base:take", Some("food:stow")) => 0.55,
        ("base:put", Some(TIDY)) => 0.35,
        ("society:buy", Some("food:shop")) => 0.7,
        ("base:go", Some("food:shop")) => 0.3,
        ("base:go", Some("food:home")) => {
            let carrying = worldsim_base::carry::at_hand(sim, actor)
                .iter()
                .any(|e| state::is_food(sim, *e));
            // Taking food home to put away matters whether or not one is hungry; going home to eat, as hungry.
            let to_eat = h * 1.6 - 0.6;
            if carrying {
                0.6 + to_eat.max(0.0)
            } else {
                to_eat
            }
        }
        _ => 0.0,
    }
}

/// Starting a shopping trip claims the errand for the household's kitchen; getting home with the shopping
/// ends it.
fn track_errands(sim: &mut Sim) {
    sim.subscribe::<agency::ActionStarted>(|sim, s| {
        if s.request.kind() == "base:go"
            && purpose(&s.request) == Some("food:shop")
            && let (Some(k), Some(&shop)) = (home_kitchen(sim, s.actor), s.request.targets.first())
        {
            let until = sim.now() + Duration::hours(3);
            k.view(&sim.world).set(Errand {
                by: s.actor,
                shop,
                until,
            });
        }
    });
    sim.subscribe::<worldsim_base::builtin::Moved>(|sim, m| {
        if let Some(e) = get::<Errand>(sim, m.to)
            && e.by == m.who
        {
            m.to.view(&sim.world).remove(Errand::id());
        }
    });
}

pub(crate) fn register(sim: &mut Sim) {
    decide::add_proposer(sim, proposer);
    decide::add_appraiser(sim, appraiser);
    track_errands(sim);
}
