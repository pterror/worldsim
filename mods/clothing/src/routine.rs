//! What people do about their clothes when nobody is telling them: getting dressed and ready for bed,
//! dressing for where they are, adding or shedding layers, fixing something that slipped while others
//! are watching, taking off what hurts in private, and keeping up with laundry.
//!
//! These are proposals and appraisals in the shared decision hooks, so they compete with everything else
//! a person might do, and the player can do all of it by the same actions.

use crate::care;
use crate::fit::Flag;
use crate::kind::*;
use crate::norms;
use crate::posture;
use crate::wardrobe;
use crate::warmth;
use crate::wear;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{calendar, decide, life, space};
use worldsim_engine::store::Shared;
use worldsim_engine::{Duration, Ent, Sim, Time};

const PURPOSE: &str = "purpose";

fn purpose(req: &ActionRequest) -> Option<&str> {
    req.params.get(PURPOSE).and_then(|v| v.as_str())
}

fn night(sim: &Sim) -> bool {
    let h = calendar::to_civil(sim.now()).hour;
    !(6..22).contains(&h)
}

fn sleepy(sim: &Sim, who: Ent) -> f64 {
    worldsim_needs::needs(sim, who)
        .map(|n| n.fatigue.at(sim.now()))
        .unwrap_or(0.0)
}

fn occasions(sim: &Sim, g: Ent) -> Vec<Occasion> {
    g.view(&sim.world)
        .try_cloned::<&For>()
        .map(|f| f.occasions)
        .unwrap_or_default()
}

/// The occasion `who` is dressed for, by what they wear.
pub fn dressed_for(sim: &Sim, who: Ent) -> Option<Occasion> {
    occasion_of(sim, &wear::worn(sim, who))
}

/// Clothes for going about in: anything below the waist, over everything, or on the feet, hands or head
/// that is not made for sleeping in.
fn daywear(sim: &Sim, g: Ent) -> bool {
    let role = wear::garment(sim, g).map(|k| k.role);
    let os = occasions(sim, g);
    matches!(
        role,
        Some(
            Role::Bottom
                | Role::Dress
                | Role::Outer
                | Role::Footwear
                | Role::Legwear
                | Role::Headwear
                | Role::Handwear
                | Role::Body
        )
    ) && !os.contains(&Occasion::Sleep)
}

/// A layer that goes over nightwear as well as day clothes: a cardigan, a hoodie, not a coat or a blazer.
fn over_anything(sim: &Sim, g: Ent) -> bool {
    wear::garment(sim, g).is_some_and(|k| k.role == Role::Outer && k.layer <= 4)
        && suits(sim, g, Occasion::Sleep) >= 0
}

/// The kind of occasion a garment makes any set it is in for, if it is made only for that: swimwear,
/// lingerie, nightwear.
fn marks(sim: &Sim, g: Ent) -> Option<Occasion> {
    let os = occasions(sim, g);
    [Occasion::Swim, Occasion::Intimate, Occasion::Sleep]
        .into_iter()
        .find(|o| os.contains(o) && !os.contains(&Occasion::Day))
}

/// The occasion a set of garments is for: swimming or sex if something is made only for that, bed if
/// something is made for it or nothing is for going about in (a T-shirt and underwear), otherwise day.
pub fn occasion_of(sim: &Sim, garments: &[Ent]) -> Option<Occasion> {
    if garments.is_empty() {
        return None;
    }
    let marked: Vec<Occasion> = garments.iter().filter_map(|g| marks(sim, *g)).collect();
    for o in [Occasion::Swim, Occasion::Intimate, Occasion::Sleep] {
        if marked.contains(&o) {
            return Some(o);
        }
    }
    if !garments
        .iter()
        .any(|g| daywear(sim, *g) && !over_anything(sim, *g))
    {
        return Some(Occasion::Sleep);
    }
    Some(Occasion::Day)
}

/// Occasions that call for different clothes; the ordinary ones (day, work, school, lounging, going out)
/// are one kind, and which of those suits a place is for exposure costs to say.
fn kind_of(o: Occasion) -> u8 {
    match o {
        Occasion::Sleep => 1,
        Occasion::Swim => 2,
        Occasion::Intimate => 3,
        _ => 0,
    }
}

/// Whether it is time for bed for `who`, who is this tired: in the evening from an hour that comes earlier
/// the younger they are, all through the small hours, and until six unless already rested (an early
/// shift). Whoever is already dressed for bed stays so until properly rested, so that tiredness hovering
/// near the threshold does not have them changing back and forth.
fn bedtime(sim: &Sim, who: Ent, fatigue: f64, in_bed_clothes: bool) -> bool {
    let h = calendar::to_civil(sim.now()).hour;
    let from = match life::age_years(sim, who).unwrap_or(30) {
        a if a < 8 => 19,
        a if a < 13 => 20,
        _ => 21,
    };
    let tired = fatigue > if in_bed_clothes { 0.05 } else { 0.2 };
    h < 4 || ((h >= from || h < 6) && tired)
}

/// The occasion `who` should dress for now. Bed clothes only somewhere private (nobody changes for bed at
/// work), and only for the night, when ill, or when worn out: a nap is taken in what one has on.
pub fn wanted(sim: &Sim, who: Ent) -> Occasion {
    wanted_given(sim, who, dressed_for(sim, who))
}

/// [`wanted`], for someone dressed for `now_for`.
fn wanted_given(sim: &Sim, who: Ent, now_for: Option<Occasion>) -> Occasion {
    let Some(here) = space::place_of(sim, who) else {
        return Occasion::Day;
    };
    wanted_at(sim, who, here, now_for)
}

/// The occasion `who`, dressed for `now_for`, would dress for at `place` now.
fn wanted_at(sim: &Sim, who: Ent, place: Ent, now_for: Option<Occasion>) -> Occasion {
    let code = norms::dress_code(sim, place);
    if code.private {
        let f = sleepy(sim, who);
        let ill =
            worldsim_body::condition(sim, who).is_some_and(|c| c.malaise > 0.5 || !c.conscious);
        let in_bed_clothes = now_for == Some(Occasion::Sleep);
        if bedtime(sim, who, f, in_bed_clothes)
            || ill
            || f >= if in_bed_clothes { 0.6 } else { 0.85 }
        {
            return Occasion::Sleep;
        }
    }
    match code.occasion {
        Occasion::Sleep if !night(sim) => Occasion::Day,
        o => o,
    }
}

/// Whether `g` is wrong to have on for `occasion`: anything that makes a set of clothes for another kind of
/// occasion (nightwear, swimwear, lingerie), day clothes in bed (a cardigan or hoodie over nightwear is
/// not), or anything made for other occasions only.
fn wrong_for(sim: &Sim, g: Ent, occasion: Occasion) -> bool {
    if let Some(o) = marks(sim, g) {
        return kind_of(o) != kind_of(occasion);
    }
    if kind_of(occasion) == 1 {
        daywear(sim, g) && !over_anything(sim, g)
    } else {
        let os = occasions(sim, g);
        !os.is_empty() && !os.iter().any(|o| kind_of(*o) == kind_of(occasion))
    }
}

fn suits(sim: &Sim, g: Ent, occasion: Occasion) -> i32 {
    let os = occasions(sim, g);
    if os.contains(&occasion) {
        2
    } else if os.is_empty() {
        match occasion {
            Occasion::Day
            | Occasion::Work
            | Occasion::School
            | Occasion::Formal
            | Occasion::Lounge
            | Occasion::Sport => 1,
            _ => 0,
        }
    } else {
        -1
    }
}

/// Garments `who` could put on: theirs (or nobody's), in reach, not worn by anyone, clean and whole.
pub fn available(sim: &Sim, who: Ent) -> Vec<Ent> {
    care::in_reach(sim, who, |e| {
        wear::is_garment(sim, e)
            && wardrobe::theirs(sim, who, e)
            && wear::worn_by(sim, e).is_none()
            && care::wearable(sim, e)
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Slot {
    Underpants,
    Bra,
    Upper,
    Lower,
    Whole,
    Legwear,
    Feet,
    Outer,
    Head,
    Hands,
}

fn slot_of(sim: &Sim, g: Ent) -> Option<Slot> {
    let k = wear::garment(sim, g)?;
    let tube = g.view(&sim.world).try_cloned::<&Tube>();
    let whole = tube.as_ref().is_some_and(|t| {
        matches!(k.hang, Hang::Shoulders | Hang::Neck | Hang::Chest)
            && t.hem >= crate::figure::Lv::Crotch
    });
    Some(match k.role {
        Role::Underpants | Role::Nappy => Slot::Underpants,
        Role::Bra => Slot::Bra,
        Role::Undershirt => return None,
        Role::Dress | Role::Body => Slot::Whole,
        Role::Outer => Slot::Outer,
        Role::Legwear => Slot::Legwear,
        Role::Footwear => Slot::Feet,
        Role::Headwear => Slot::Head,
        Role::Handwear => Slot::Hands,
        Role::Neckwear => return None,
        Role::Top | Role::Sleepwear if whole => Slot::Whole,
        Role::Top | Role::Sleepwear => {
            if k.hang == Hang::Waist {
                Slot::Lower
            } else {
                Slot::Upper
            }
        }
        Role::Bottom => Slot::Lower,
    })
}

/// How well a garment would fit `who` now on its own: 0 perfect, larger worse.
fn misfit(sim: &Sim, who: Ent, g: Ent) -> f32 {
    let Some(fig) = wear::figure(sim, who) else {
        return 1.0;
    };
    let worn = Worn {
        by: who,
        ..Default::default()
    };
    let Some(s) = wear::spec_with(sim, g, Some(worn), &fig, &[], true) else {
        return 1.0;
    };
    if crate::act::can_get_on(&fig, &s).is_err() {
        return 10.0;
    }
    let p = &crate::fit::solve(&fig, posture::Pose::default(), &[s])[0];
    let mut m = (p.strain - 0.15).abs() + p.discomfort;
    for f in &p.flags {
        m += match f {
            Flag::Burst(_) => 5.0,
            Flag::CantClose | Flag::Fallen => 2.0,
            Flag::Slipped
            | Flag::RidesUp
            | Flag::Spill
            | Flag::Gaping
            | Flag::Straining
            | Flag::UnderBelly => 0.6,
            Flag::EmptyCups | Flag::CupsTooSmall | Flag::WirePress | Flag::DigsIn(_) => 0.4,
            _ => 0.0,
        };
    }
    m
}

/// An outfit from what `who` can reach, for an occasion and the air temperature.
pub fn choose_outfit(sim: &Sim, who: Ent, occasion: Occasion) -> Vec<Ent> {
    outfit_from(sim, who, occasion, available(sim, who))
}

/// An outfit for an occasion from what `who` wears and `have`.
fn outfit_from(sim: &Sim, who: Ent, occasion: Occasion, mut have: Vec<Ent>) -> Vec<Ent> {
    have.extend(wear::worn(sim, who));
    let air = space::place_of(sim, who)
        .map(|p| warmth::ambient_c(sim, p))
        .unwrap_or(21.0);
    let pregnant = wear::figure(sim, who).is_some_and(|f| f.belly_projection > 20.0);
    let breasts = wear::figure(sim, who).is_some_and(|f| f.breast_ml > 150.0);
    let day = calendar::to_civil(sim.now()).day as u64;
    let prescore = |g: Ent| -> f32 {
        let fitness = suits(sim, g, occasion) as f32 * 2.0;
        let mat = wear::garment(sim, g).is_some_and(|k| k.maternity);
        let preg = if pregnant && mat {
            1.5
        } else if mat {
            -3.0
        } else {
            0.0
        };
        // Variety from day to day.
        let vary = ((g.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ day.wrapping_mul(0x85eb_ca6b))
            % 1000) as f32
            / 2000.0;
        // What is already on stays on unless something is clearly better.
        let on = if wear::worn_by(sim, g).is_some_and(|w| w.by == who) {
            0.6
        } else {
            0.0
        };
        fitness + preg + vary + on - care::dirt(sim, g) as f32
    };
    let mut candidates: Vec<(Ent, Option<Slot>, f32)> = have
        .iter()
        .copied()
        .filter(|g| suits(sim, *g, occasion) >= 0 && !wrong_for(sim, *g, occasion))
        .map(|g| (g, slot_of(sim, g), prescore(g)))
        .collect();
    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
    // Scoring tries a garment on, and misfit only lowers a score: within a slot, garments are tried in order
    // of their score before fitting, until none left could beat the best found.
    let mut scored: Vec<(Ent, Option<Slot>, f32)> = Vec::new();
    for (g, slot, pre) in candidates {
        let best_here = scored
            .iter()
            .filter(|(_, s, _)| *s == slot)
            .map(|(_, _, x)| *x)
            .fold(f32::MIN, f32::max);
        if pre <= best_here {
            continue;
        }
        scored.push((g, slot, pre - misfit(sim, who, g)));
    }
    let score = |g: Ent| {
        scored
            .iter()
            .find(|(e, _, _)| *e == g)
            .map(|(_, _, s)| *s)
            .unwrap_or(f32::MIN)
    };
    let best = |slot: Slot| -> Option<Ent> {
        scored
            .iter()
            .filter(|(_, s, _)| *s == Some(slot))
            .map(|(g, _, s)| (*s, *g))
            .filter(|(s, _)| *s > -4.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, g)| g)
    };
    let mut out = Vec::new();
    match occasion {
        Occasion::Sleep => {
            if let Some(w) = best(Slot::Whole).filter(|g| suits(sim, *g, occasion) == 2) {
                out.push(w);
            } else {
                out.extend(best(Slot::Upper).filter(|g| suits(sim, *g, occasion) == 2));
                out.extend(best(Slot::Lower).filter(|g| suits(sim, *g, occasion) == 2));
            }
            out.extend(best(Slot::Underpants));
        }
        Occasion::Swim => {
            if let Some(w) = best(Slot::Whole).filter(|g| suits(sim, *g, occasion) == 2) {
                out.push(w);
            } else {
                out.extend(best(Slot::Upper).filter(|g| suits(sim, *g, occasion) == 2));
                out.extend(best(Slot::Lower).filter(|g| suits(sim, *g, occasion) == 2));
            }
        }
        _ => {
            out.extend(best(Slot::Underpants));
            if breasts {
                out.extend(best(Slot::Bra));
            }
            let whole = best(Slot::Whole);
            let pair = (best(Slot::Upper), best(Slot::Lower));
            match (whole, pair) {
                (Some(w), (Some(u), Some(l))) => {
                    if score(w) > (score(u) + score(l)) / 2.0 {
                        out.push(w);
                    } else {
                        out.extend([u, l]);
                    }
                }
                (Some(w), _) => out.push(w),
                (None, (u, l)) => out.extend(u.into_iter().chain(l)),
            }
            if air < 14.0 || occasion == Occasion::Formal {
                out.extend(best(Slot::Legwear));
            }
            out.extend(best(Slot::Feet));
            if air < 16.0 {
                out.extend(best(Slot::Outer));
            }
            if air < 5.0 {
                out.extend(best(Slot::Head));
                out.extend(best(Slot::Hands));
            }
        }
    }
    out
}

/// A `clothing:change` from what `who` wears now to `outfit`, with somewhere to put what comes off.
/// Only what conflicts comes off: what something in the outfit replaces in the same slot, and what is
/// wrong for the occasion. Anything else worn (a jumper put on against the cold) stays on.
pub fn change_to(sim: &Sim, who: Ent, outfit: &[Ent], occasion: Occasion) -> Option<ActionRequest> {
    let worn: Vec<Ent> = wear::worn(sim, who);
    let want: HashSet<Ent> = outfit.iter().copied().collect();
    // Tops and outer layers go one over another, so they conflict only at the same layer (a jumper over a
    // pyjama top replaces neither); one of anything else replaces another.
    let key = |g: Ent| {
        let s = slot_of(sim, g)?;
        let layer = if matches!(s, Slot::Upper | Slot::Outer) {
            wear::garment(sim, g).map(|k| k.layer).unwrap_or(2)
        } else {
            0
        };
        Some((s, layer))
    };
    let slots: HashSet<(Slot, u8)> = outfit.iter().filter_map(|g| key(*g)).collect();
    let off: Vec<Ent> = worn
        .iter()
        .copied()
        .filter(|g| !want.contains(g))
        .filter(|g| wear::worn_by(sim, *g).is_some_and(|w| w.mode == Mode::Normal))
        .filter(|g| key(*g).is_some_and(|k| slots.contains(&k)) || wrong_for(sim, *g, occasion))
        .collect();
    let on: Vec<Ent> = outfit
        .iter()
        .copied()
        .filter(|g| !worn.contains(g))
        .collect();
    if off.is_empty() && on.is_empty() {
        return None;
    }
    // Only a change that leaves them dressed for it: no shuffling between equally wrong sets.
    let after: Vec<Ent> = worn
        .iter()
        .copied()
        .filter(|g| !off.contains(g))
        .chain(on.iter().copied())
        .collect();
    if occasion_of(sim, &after).map(kind_of) != Some(kind_of(occasion)) {
        return None;
    }
    let mut req = ActionRequest::new("clothing:change").param("off", off.len());
    for g in off.into_iter().chain(on) {
        req = req.target(g);
    }
    let storage = care::in_reach(sim, who, |e| {
        let v = e.view(&sim.world);
        (v.has(Wardrobe::id()) || v.has(Hamper::id()))
            && wardrobe::owner(sim, e).is_none_or(|o| o == who)
    });
    for s in storage.into_iter().take(2) {
        req = req.target(s);
    }
    Some(req)
}

fn others_here(sim: &Sim, who: Ent) -> bool {
    !wear::others_present(sim, who).is_empty()
}

/// What a decision to dress depends on, beyond the clothes within reach.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
struct Situation {
    want: Occasion,
    place: Option<Ent>,
    /// Of the set of garments worn.
    worn: u64,
    wrong: bool,
    dirty: usize,
}

/// The change of clothes, and the layer to put on against the cold, last worked out for each person, and
/// when: the same situation is not worked out again for a while, since only clothes coming within reach could
/// change the answer. A singleton (`clothing:DressMemo`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
struct DressMemo(Shared<Memos>);

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Memos(#[serde(with = "as_list")] HashMap<(Ent, Memo), Worked>);

/// When it was worked out, for what, and what came of it.
type Worked = (Time, Situation, Option<ActionRequest>);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
enum Memo {
    Dress,
    Warm,
}

/// People who had no laundry to see to here, and when. A singleton (`clothing:NoLaundry`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default)]
struct NoLaundry(Shared<HashMap<Ent, (Time, Option<Ent>)>>);

/// A map saved as a list of entries, for keys JSON cannot have.
mod as_list {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::HashMap;
    use std::hash::Hash;

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(
        map: &HashMap<K, V>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(map.iter())
    }

    pub fn deserialize<'de, K, V, D>(d: D) -> Result<HashMap<K, V>, D::Error>
    where
        K: Deserialize<'de> + Eq + Hash,
        V: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(d)?.into_iter().collect())
    }
}

const RECHECK: Duration = Duration::mins(20);

fn recalled(sim: &Sim, who: Ent, what: Memo, s: &Situation) -> Option<Option<ActionRequest>> {
    let memos = sim.try_single::<DressMemo>()?.0.lock();
    let (at, was, r) = memos.0.get(&(who, what))?;
    (was == s && sim.now() < *at + RECHECK).then(|| r.clone())
}

fn remember(sim: &Sim, who: Ent, what: Memo, s: Situation, r: Option<ActionRequest>) {
    let now = sim.now();
    if let Some(memo) = sim.try_single::<DressMemo>() {
        let m = &mut memo.0.lock().0;
        m.retain(|_, (at, _, _)| now < *at + RECHECK);
        m.insert((who, what), (now, s, r));
    }
}

fn propose(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    if !life::is_person(sim, who) {
        return;
    }
    let now_for = dressed_for(sim, who);
    let want = wanted_given(sim, who, now_for);
    let here = space::place_of(sim, who);
    let cost = norms::exposure_cost(sim, who);
    let worn = wear::worn(sim, who);
    let dirty: Vec<Ent> = worn
        .iter()
        .copied()
        .filter(|g| care::dirt(sim, *g) > care::DIRTY)
        .collect();
    let wrong = now_for.map(kind_of) != Some(kind_of(want)) || cost > 0.3;
    let warmth = warmth::warmth(sim, who);
    let mut have: Option<Vec<Ent>> = None;
    let mut available = || have.get_or_insert_with(|| available(sim, who)).clone();
    let situation = Situation {
        want,
        place: here,
        worn: worn
            .iter()
            .fold(0u64, |h, g| h ^ g.0.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
        wrong,
        dirty: dirty.len(),
    };
    if wrong || !dirty.is_empty() {
        let r = recalled(sim, who, Memo::Dress, &situation).unwrap_or_else(|| {
            // Changing for dirt alone is worth it only if there is something clean to change into.
            let replaceable = !dirty.is_empty() && {
                let slots: Vec<Option<Slot>> = dirty.iter().map(|g| slot_of(sim, *g)).collect();
                available().iter().any(|g| {
                    slots.contains(&slot_of(sim, *g))
                        && suits(sim, *g, want) >= 0
                        && !wrong_for(sim, *g, want)
                })
            };
            let r = (wrong || replaceable)
                .then(|| {
                    let outfit = choose_outfit(sim, who, want);
                    let here_change = change_to(sim, who, &outfit, want)
                        .filter(|_| wrong || dirty.iter().any(|g| !outfit.contains(g)));
                    // Nothing here to dress in: go to where their clothes are.
                    let mismatched = now_for.map(kind_of) != Some(kind_of(want));
                    // Only if the same change is wanted there and what is kept there would make it: on arrival
                    // it is proposed from the same garments.
                    let fetch = || {
                        let closet = wardrobe::closet(sim, who)?;
                        let from = here?;
                        let there = nearest_with(sim, who, from, |e| e == closet)?;
                        if kind_of(wanted_at(sim, who, there, now_for)) != kind_of(want) {
                            return None;
                        }
                        let kept: Vec<Ent> = space::contents(sim, closet)
                            .into_iter()
                            .filter(|g| {
                                wear::is_garment(sim, *g)
                                    && wardrobe::theirs(sim, who, *g)
                                    && care::wearable(sim, *g)
                                    && worldsim_base::access::permitted(sim, who, *g)
                            })
                            .collect();
                        let outfit = outfit_from(sim, who, want, kept);
                        change_to(sim, who, &outfit, want)?;
                        Some(ActionRequest::new("base:go").target(there))
                    };
                    here_change
                        .or_else(|| if wrong && mismatched { fetch() } else { None })
                        .map(|r| {
                            r.param(PURPOSE, "clothing:dress")
                                .param("occasion", serde_json::to_value(want).unwrap_or_default())
                        })
                })
                .flatten();
            remember(sim, who, Memo::Dress, situation, r.clone());
            r
        });
        out.extend(r);
    }
    if let Some(w) = warmth {
        if w < -0.8 {
            let r = recalled(sim, who, Memo::Warm, &situation).unwrap_or_else(|| {
                let has = |slot: Slot, min_layer: u8| {
                    worn.iter().any(|g| {
                        slot_of(sim, *g) == Some(slot)
                            && wear::garment(sim, *g).is_some_and(|k| k.layer >= min_layer)
                    })
                };
                // Warm, and right for what they are dressed for (a cardigan over nightwear, not a blazer); the
                // warmest that fits and goes on, tried in order so that fitting is solved for as few as possible.
                let mut warm: Vec<(f32, Ent)> = available()
                    .into_iter()
                    .filter_map(|g| {
                        let k = wear::garment(sim, g)?;
                        let fills = match slot_of(sim, g) {
                            Some(Slot::Upper) => k.layer >= 3 && !has(Slot::Upper, 3),
                            Some(s @ (Slot::Outer | Slot::Head | Slot::Hands | Slot::Legwear)) => {
                                !has(s, 0)
                            }
                            _ => false,
                        };
                        (fills && k.clo >= 0.05 && !wrong_for(sim, g, want)).then_some((k.clo, g))
                    })
                    .collect();
                warm.sort_by(|a, b| b.0.total_cmp(&a.0));
                let extra = warm.into_iter().map(|(_, g)| g).find(|g| {
                    misfit(sim, who, *g) < 0.8
                        && crate::act::check_put_on(sim, who, who, *g, Mode::Normal).is_ok()
                });
                let r = extra.map(|g| {
                    ActionRequest::new("clothing:put_on")
                        .target(g)
                        .param(PURPOSE, "clothing:warm")
                });
                remember(sim, who, Memo::Warm, situation, r.clone());
                r
            });
            out.extend(r);
        } else if w > 0.8 {
            let shed = wear::with_fit(sim, who, |fit| {
                fit.placed
                    .iter()
                    .rev()
                    .find(|p| {
                        p.layer >= 3
                            || matches!(
                                p.role,
                                Role::Outer | Role::Headwear | Role::Handwear | Role::Neckwear
                            )
                    })
                    .map(|p| p.garment)
            })
            .flatten();
            if let Some(g) = shed {
                out.push(
                    ActionRequest::new("clothing:take_off")
                        .target(g)
                        .param(PURPOSE, "clothing:cool"),
                );
            }
        }
    }

    // Something slipped and people can see.
    if wear::with_appearance(sim, who, |app| {
        app.shown
            .iter()
            .any(|s| s.unintended && s.bare > 0.15 && s.class >= 2)
    })
    .unwrap_or(false)
        && others_here(sim, who)
    {
        wear::with_fit(sim, who, |fit| {
            for p in &fit.placed {
                let how = if p.flags.iter().any(|f| matches!(f, Flag::OffShoulder(_))) {
                    Some("on_shoulder")
                } else if p.has(Flag::RidesUp) {
                    Some("pull_down")
                } else if p.has(Flag::Slipped) || p.has(Flag::Spill) || p.has(Flag::Fallen) {
                    Some("restore")
                } else {
                    None
                };
                if let Some(how) = how {
                    out.push(
                        ActionRequest::new("clothing:adjust")
                            .target(p.garment)
                            .param("how", how)
                            .param(PURPOSE, "clothing:fix"),
                    );
                }
            }
        });
    }

    // What hurts comes off in private.
    if let Some(here) = here
        && norms::dress_code(sim, here).private
        && !others_here(sim, who)
    {
        wear::with_fit(sim, who, |fit| {
            for p in &fit.placed {
                let cold = warmth.is_some_and(|w| w < -0.5);
                if p.discomfort > 0.45 && !(cold && p.layer >= 3) {
                    if p.has(Flag::Straining)
                        || p.flags.iter().any(|f| matches!(f, Flag::DigsIn(_)))
                            && p.role == Role::Bottom
                    {
                        out.push(
                            ActionRequest::new("clothing:adjust")
                                .target(p.garment)
                                .param("how", "unfasten")
                                .param(PURPOSE, "clothing:comfort"),
                        );
                    } else {
                        out.push(
                            ActionRequest::new("clothing:take_off")
                                .target(p.garment)
                                .param(PURPOSE, "clothing:comfort"),
                        );
                    }
                }
            }
        });
    }

    let idle = sim
        .try_single::<NoLaundry>()
        .and_then(|m| m.0.lock().get(&who).copied())
        .is_some_and(|(at, p)| p == here && sim.now() < at + RECHECK);
    // Laundry waits until the morning once it is time for bed.
    if !idle && want != Occasion::Sleep {
        let before = out.len();
        laundry(sim, who, out);
        if out.len() == before {
            let now = sim.now();
            if let Some(m) = sim.try_single::<NoLaundry>() {
                let mut m = m.0.lock();
                m.retain(|_, (at, _)| now < *at + RECHECK);
                m.insert(who, (now, here));
            }
        }
    }
}

/// The nearest place (within a few exits, through places `who` may enter) holding something `keep` accepts
/// that they may use. Trips go there in one `base:go`, which walks the whole route.
fn nearest_with(sim: &Sim, who: Ent, from: Ent, keep: impl Fn(Ent) -> bool) -> Option<Ent> {
    let mut seen = HashSet::from([from]);
    let mut queue = std::collections::VecDeque::from([(from, 0usize)]);
    while let Some((p, hops)) = queue.pop_front() {
        if p != from
            && space::contents(sim, p)
                .into_iter()
                .any(|e| keep(e) && worldsim_base::access::permitted(sim, who, e))
        {
            return Some(p);
        }
        if hops == 6 {
            continue;
        }
        for ex in space::exits(sim, p) {
            if seen.insert(ex.to) && worldsim_base::access::permitted(sim, who, ex.to) {
                queue.push_back((ex.to, hops + 1));
            }
        }
    }
    None
}

fn laundry(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    // Nothing to do about laundry where there is no laundry furniture and none is being carried.
    let laundry_thing = |e: Ent| {
        let v = e.view(&sim.world);
        v.has(Hamper::id())
            || v.has(Washer::id())
            || v.has(Dryer::id())
            || v.has(Rack::id())
            || v.has(Wardrobe::id())
    };
    let here_things = space::place_of(sim, who)
        .map(|p| space::contents(sim, p))
        .unwrap_or_default();
    if !here_things
        .into_iter()
        .chain(space::contents(sim, who))
        .any(laundry_thing)
    {
        return;
    }
    // Clothes are about loose, carried, or in laundry furniture; nothing else is searched.
    // Only what they may use: someone else's machine or hamper is not theirs to load.
    let mut near: Vec<Ent> = Vec::new();
    for c in space::place_of(sim, who).into_iter().chain([who]) {
        for e in space::contents(sim, c) {
            if life::is_person(sim, e) || !worldsim_base::access::permitted(sim, who, e) {
                continue;
            }
            if laundry_thing(e) {
                near.extend(space::contents(sim, e));
            }
            near.push(e);
        }
    }
    let mine = |g: Ent| {
        wear::is_garment(sim, g) && wardrobe::theirs(sim, who, g) && wear::worn_by(sim, g).is_none()
    };
    let running = |m: Ent| m.view(&sim.world).has(Cycle::id());
    let in_machine = |g: Ent| {
        space::container(sim, g).filter(|m| {
            (*m).view(&sim.world).has(Washer::id()) || (*m).view(&sim.world).has(Dryer::id())
        })
    };
    let carried = |e: Ent| space::container(sim, e) == Some(who);
    let push = |out: &mut Vec<ActionRequest>, mut r: ActionRequest, gs: Vec<Ent>| {
        for g in gs.into_iter().take(16) {
            r = r.target(g);
        }
        out.push(r.param(PURPOSE, "clothing:laundry"));
    };
    let closet = wardrobe::closet(sim, who);
    let here = space::place_of(sim, who);

    // Wet from the wash: dry it.
    let washed: Vec<Ent> = near
        .iter()
        .copied()
        .filter(|g| {
            mine(*g)
                && care::wetness(sim, *g) > 0.3
                && in_machine(*g)
                    .is_some_and(|m| !running(m) && (m).view(&sim.world).has(Washer::id()))
        })
        .collect();
    if !washed.is_empty() {
        let dryer = near
            .iter()
            .copied()
            .find(|e| (*e).view(&sim.world).has(Dryer::id()) && !running(*e));
        let rack = near
            .iter()
            .copied()
            .find(|e| (*e).view(&sim.world).has(Rack::id()));
        if let Some(d) = dryer {
            push(out, ActionRequest::using("clothing:dry").target(d), washed);
            return;
        }
        if let Some(r) = rack {
            out.push(
                ActionRequest::new("base:put")
                    .target(washed[0])
                    .target(r)
                    .param(PURPOSE, "clothing:laundry"),
            );
            return;
        }
    }

    // Dry and clean, out of the wardrobe: put away, or carry back to it.
    let loose: Vec<Ent> = near
        .iter()
        .copied()
        .filter(|g| {
            mine(*g)
                && care::is_clean(sim, *g)
                && care::wetness(sim, *g) < care::DRY
                && space::container(sim, *g).is_some_and(|c| {
                    Some(c) != closet
                        && !(c).view(&sim.world).has(Hamper::id())
                        && !(c).view(&sim.world).has(Wardrobe::id())
                })
                && in_machine(*g).is_none_or(|m| !running(m))
        })
        .collect();
    if let Some(w) = closet.filter(|w| near.contains(w)) {
        if let Some(g) = loose.first() {
            out.push(
                ActionRequest::new("base:put")
                    .target(*g)
                    .target(w)
                    .param(PURPOSE, "clothing:laundry"),
            );
        }
    } else if let Some(w) = closet {
        let held: Vec<Ent> = loose.iter().copied().filter(|g| carried(*g)).collect();
        if let Some(g) = loose.iter().copied().find(|g| !carried(*g)) {
            out.push(
                ActionRequest::new("base:take")
                    .target(g)
                    .param(PURPOSE, "clothing:laundry"),
            );
        } else if !held.is_empty()
            && let Some(to) = here.and_then(|h| nearest_with(sim, who, h, |e| e == w))
        {
            out.push(
                ActionRequest::new("base:go")
                    .target(to)
                    .param(PURPOSE, "clothing:laundry"),
            );
        }
    }

    // Dirty clothes lying about go in the hamper; a full hamper goes in the wash, carried to the machine
    // if there is none here, and brought back empty.
    let Some(h) = near
        .iter()
        .copied()
        .find(|e| (*e).view(&sim.world).has(Hamper::id()))
    else {
        return;
    };
    let strewn: Vec<Ent> = near
        .iter()
        .copied()
        .filter(|g| {
            mine(*g)
                && !care::is_clean(sim, *g)
                && care::wetness(sim, *g) < 0.3
                && space::container(sim, *g) != Some(h)
                && in_machine(*g).is_none()
        })
        .collect();
    if let Some(g) = strewn.first() {
        out.push(
            ActionRequest::new("base:put")
                .target(*g)
                .target(h)
                .param(PURPOSE, "clothing:laundry"),
        );
    }
    let dirty: Vec<Ent> = space::contents(sim, h)
        .into_iter()
        .filter(|g| mine(*g))
        .collect();
    let clean_left = closet
        .map(|w| {
            space::contents(sim, w)
                .into_iter()
                .filter(|g| {
                    wear::garment(sim, *g).is_some_and(|k| k.role == Role::Underpants)
                        && care::is_clean(sim, *g)
                })
                .count()
        })
        .unwrap_or(99);
    let due = dirty.len() >= 10 || (clean_left < 2 && !dirty.is_empty());
    // A machine they can load now: theirs to use, not running, empty.
    let free_washer = |e: Ent| {
        e.view(&sim.world).has(Washer::id()) && !running(e) && machine_contents_empty(sim, e)
    };
    let washer = near.iter().copied().find(|e| free_washer(*e));
    let movable = h.view(&sim.world).has(worldsim_base::matter::Item::id());
    match (due, washer) {
        (true, Some(m)) => push(
            out,
            ActionRequest::using("clothing:wash")
                .target(m)
                .param("temperature", "warm"),
            dirty,
        ),
        (true, None) if movable => {
            if !carried(h) {
                out.push(
                    ActionRequest::new("base:take")
                        .target(h)
                        .param(PURPOSE, "clothing:laundry"),
                );
            } else if let Some(to) = here.and_then(|p| nearest_with(sim, who, p, free_washer)) {
                out.push(
                    ActionRequest::new("base:go")
                        .target(to)
                        .param(PURPOSE, "clothing:laundry"),
                );
            }
        }
        (false, _) if carried(h) => {
            let home = closet.and_then(|w| space::place_of(sim, w));
            if home.is_some() && home != here {
                if let Some(to) =
                    here.and_then(|p| nearest_with(sim, who, p, |e| Some(e) == closet))
                {
                    out.push(
                        ActionRequest::new("base:go")
                            .target(to)
                            .param(PURPOSE, "clothing:laundry"),
                    );
                }
            } else {
                out.push(
                    ActionRequest::new("base:put")
                        .target(h)
                        .param(PURPOSE, "clothing:laundry"),
                );
            }
        }
        _ => {}
    }
}

fn machine_contents_empty(sim: &Sim, m: Ent) -> bool {
    !space::contents(sim, m)
        .into_iter()
        .any(|g| wear::is_garment(sim, g))
}

fn appraise(sim: &Sim, who: Ent, req: &ActionRequest) -> f64 {
    match purpose(req) {
        Some("clothing:dress") => {
            let want: Occasion = req
                .params
                .get("occasion")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            // Going to where the clothes are is for being wrongly dressed, not for being seen here: being seen is
            // escaped by leaving, and counting it would send someone who must come back (to the toilet, the
            // kitchen) to and fro.
            let cost = if req.kind() == "base:go" {
                0.0
            } else {
                norms::exposure_cost(sim, who).min(3.0)
            };
            let wrong = if dressed_for(sim, who).map(kind_of) != Some(kind_of(want)) {
                0.6
            } else {
                0.0
            };
            let sleep = if want == Occasion::Sleep {
                let f = sleepy(sim, who);
                f * 2.0 - 0.6 + if night(sim) { 0.5 } else { 0.0 }
            } else {
                0.0
            };
            let dirty = wear::worn(sim, who)
                .into_iter()
                .map(|g| care::dirt(sim, g))
                .fold(0.0, f64::max);
            // Once where the clothes are, changing beats walking off for something that drew them less.
            let here = if req.kind() == "clothing:change" {
                0.3
            } else {
                0.0
            };
            0.15 + 0.8 * cost + wrong + sleep + here + (dirty - care::DIRTY).max(0.0)
        }
        Some("clothing:warm") | Some("clothing:cool") => warmth::warmth(sim, who)
            .map(|w| w.abs() * 0.8 - 0.3)
            .unwrap_or(0.0),
        Some("clothing:fix") => 0.5 + norms::exposure_cost(sim, who).min(3.0),
        Some("clothing:comfort") => {
            let g = req.targets.first().copied();
            let d = wear::fit_of(sim, who)
                .and_then(|f| {
                    f.placed
                        .iter()
                        .find(|p| Some(p.garment) == g)
                        .map(|p| p.discomfort)
                })
                .unwrap_or(0.0);
            d as f64 * 1.2 - 0.3
        }
        // A laundry step that can be done here outscores walking for one, so that whoever has carried the
        // washing somewhere does what they came for before something else draws them away.
        Some("clothing:laundry") => match req.kind() {
            "base:go" | "base:take" => 0.2,
            _ => 0.6,
        },
        _ => match req.kind() {
            // Bed in day clothes when nightwear is at hand is worse than changing first, once it is time to
            // change for bed: a nap is taken in what one has on.
            a if agency::sleeps_through(sim, a) => {
                if wanted(sim, who) == Occasion::Sleep
                    && dressed_for(sim, who) != Some(Occasion::Sleep)
                    && available(sim, who)
                        .iter()
                        .any(|g| suits(sim, *g, Occasion::Sleep) == 2)
                {
                    -0.3
                } else {
                    0.0
                }
            }
            // Nobody goes out in what would embarrass them there.
            "base:go" => {
                let (Some(app), Some(to)) = (wear::appearance(sim, who), req.targets.first())
                else {
                    return 0.0;
                };
                // Only by how much worse it would be there than here: going home to get dressed is fine.
                let here = space::place_of(sim, who)
                    .map(|h| norms::cost_of(sim, who, &app.shown, app.underwear.len(), h))
                    .unwrap_or(0.0);
                let there = norms::cost_of(sim, who, &app.shown, app.underwear.len(), *to);
                let wrong = dressed_for(sim, who) == Some(Occasion::Sleep)
                    && !norms::dress_code(sim, *to).private;
                -((there - here).clamp(0.0, 3.0) * 0.6) - if wrong { 0.7 } else { 0.0 }
            }
            _ => 0.0,
        },
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.singleton("clothing:DressMemo", DressMemo::default())?;
    sim.singleton("clothing:NoLaundry", NoLaundry::default())?;
    decide::add_proposer(sim, propose);
    decide::add_appraiser(sim, appraise);
    decide::add_proposer(sim, pads);
    Ok(())
}

/// During a period, a spent pad comes off and a fresh one goes on; how much that matters is the body's to
/// judge (its purpose, [`repro::PERIOD`]).
fn pads(sim: &Sim, who: Ent, out: &mut Vec<ActionRequest>) {
    use worldsim_body::repro;
    if !repro::menstruating(sim, who) {
        return;
    }
    for p in repro::spent(sim, who) {
        if repro::is_pad(sim, p) {
            out.push(
                ActionRequest::new("clothing:take_off")
                    .target(p)
                    .param(PURPOSE, repro::PERIOD),
            );
        }
    }
    if !repro::needs_protection(sim, who) {
        return;
    }
    let fresh = worldsim_body::items_near(sim, who, |e| {
        repro::is_pad(sim, e) && repro::pad_worn_by(sim, e).is_none()
    });
    if let Some(p) = fresh.first() {
        out.push(
            ActionRequest::new("clothing:put_on")
                .target(*p)
                .param(PURPOSE, repro::PERIOD),
        );
    }
}
