//! Cultural items in minds: works and their fiction frames, how widely an item is known, and new items
//! made by people (in-jokes, private memes, slang that catches on).
//!
//! "The group that gets it" is never a stored list: it is whoever holds a trace of the item. For people
//! who are individuals that is their traces. For people folded into a population it is decided without
//! creating them: each data-defined item spreads through the cohorts it reached as a logistic curve over
//! the years since it appeared ([`share`]), and a person holds it when a draw keyed by who they are
//! falls under that share. Because the draw is fixed and the curve only rises, someone who knew a song
//! last year still knows it when refined this year, and a population's count of holders ([`prevalence`])
//! is exactly what refining it would produce. Items picked up while someone was an individual, or heard
//! of while they were folded into the population ([`crate::learn_coarse`]), are kept in their archive
//! ([`crate::archive`]) and counted too.

use crate::data::CulturalItem;
use crate::lexicon::{Cultural, Frame, FrameKind, NodeId, Statement, fnv};
use crate::memory::Ref;
use crate::state::{minds, minds_mut, name_node};
use worldsim_base::rng::Rng;
use worldsim_engine::{Ent, Sim, Time};

/// Loads a work's content: its fiction frame and the statements true in it, held by the culture.
pub fn load_work(sim: &mut Sim, work: NodeId, item: &CulturalItem) {
    let frame = minds_mut(sim).lex.frame(Frame {
        kind: FrameKind::Fiction,
        owner: work,
        within: NodeId::NONE,
    });
    minds_mut(sim).lex.set_work_content(work, frame);
    for [s, p, o] in &item.content {
        let subj = name_node(sim, s);
        let pred = name_node(sim, p);
        let obj = if o.is_empty() {
            NodeId::NONE
        } else {
            name_node(sim, o)
        };
        let st = Statement::new(subj, pred, obj).in_frame(frame);
        if let Ok(id) = crate::state::statement(sim, st) {
            let m = minds_mut(sim);
            m.lex.retain(id);
            m.shared.link(Ref::node(work), Ref::node(subj), 0.2);
            if !obj.is_none() {
                m.shared.link(Ref::node(work), Ref::node(obj), 0.1);
            }
        }
    }
}

/// The fiction frame of a work, if it has content.
pub fn work_frame(sim: &Sim, work: NodeId) -> Option<NodeId> {
    minds(sim)
        .lex
        .cultural_of(work)
        .map(|c| c.content)
        .filter(|f| !f.is_none())
}

/// Share of people born at `born` who know `item` at `now`, 0–1. Non-decreasing in `now`.
pub fn share(item: &CulturalItem, born: Time, now: Time) -> f64 {
    let born_year = worldsim_base::calendar::to_civil(born).year as f64;
    let now_year = worldsim_base::calendar::to_civil(now).year as f64
        + (worldsim_base::calendar::to_civil(now).month as f64 - 1.0) / 12.0;
    let since = now_year - item.year as f64;
    if since < 0.0 {
        return 0.0;
    }
    let age_then = item.year as f64 - born_year;
    let [lo, hi] = item.ages;
    let dist = if age_then < lo as f64 {
        lo as f64 - age_then
    } else if age_then > hi as f64 {
        age_then - hi as f64
    } else {
        0.0
    };
    // Someone too young when it appeared may still pick it up once they reach the ages it lives in.
    let grew_into = age_then < lo as f64 && age_then + since >= lo as f64;
    let affinity = (-dist / 6.0).exp().max(if grew_into { 0.6 } else { 0.0 });
    let half = item.spread_years.max(0.05) as f64;
    let growth = 1.0 / (1.0 + (-(since - half) * 4.0 / half).exp());
    (item.reach as f64 * affinity * growth).clamp(0.0, 1.0)
}

/// The draw that decides whether the person with `key` knows the item with def id `def`.
pub fn draw(seed: u64, key: u64, def: &str) -> f64 {
    Rng::keyed(seed, &[key, fnv(def.as_bytes()), 0xC017]).unit()
}

/// Whether the person with `key`, born at `born`, knows the data-defined item `def` at `now`.
pub fn knows(seed: u64, key: u64, born: Time, now: Time, def: &str, item: &CulturalItem) -> bool {
    draw(seed, key, def) < share(item, born, now)
}

/// The data definition of a cultural item node, if it is a data-defined item.
fn defined(
    m: &crate::state::Minds,
    item: NodeId,
) -> Option<&(String, Ent, CulturalItem)> {
    m.catalog
        .cultural
        .iter()
        .find(|(_, e, _)| m.lex.node_of_ent(*e) == Some(item))
}

/// The middle of a birth year, which is all a coarse population records of a member's birth.
fn born_in(year: i32) -> Time {
    worldsim_base::calendar::parse(&format!("{year:04}-07-01")).unwrap_or_default()
}

/// Whether the member of a coarse population with `key`, born in `born_year`, holds `item`: picked up
/// and kept in the archive, or in the past they would be generated with if refined now.
pub fn member_knows(sim: &Sim, scope: Ent, key: u64, born_year: i32, item: NodeId) -> bool {
    if crate::archive::holds(sim, scope, key, item) {
        return true;
    }
    let m = minds(sim);
    defined(m, item).is_some_and(|(def, _, ci)| {
        knows(m.catalog.seed, key, born_in(born_year), sim.now(), def, ci)
    })
}

/// How many members of a coarse population hold a cultural item, and how many members there are:
/// generated holdings of the people not refined now, plus what the archive records they picked up.
pub fn prevalence(sim: &Sim, scope: Ent, item: NodeId) -> (u64, u64) {
    let Some(pop) = scope
        .view(&sim.world)
        .try_cloned::<&worldsim_base::population::Population>()
    else {
        return (0, 0);
    };
    let m = minds(sim);
    let def = defined(m, item);
    let acquired = crate::archive::holders(sim, scope, item);
    let now = sim.now();
    let (mut holders, mut total) = (0u64, 0u64);
    for c in &pop.cohorts {
        let born = born_in(c.born_year);
        for slot in 0..c.count {
            let key = crate::state::member_key(sim, scope, c.plan, c.born_year, slot);
            total += 1;
            let generated = def.is_some_and(|(d, _, ci)| knows(m.catalog.seed, key, born, now, d, ci));
            if generated || acquired.contains(&key) {
                holders += 1;
            }
        }
    }
    (holders, total)
}

/// What a new cultural item is: a form, what it means, what it came from.
#[derive(Clone, Debug, Default)]
pub struct NewItem {
    /// Concept naming the kind: `mind:culture/in_joke`, `mind:culture/slang`, `mind:culture/meme`.
    pub kind: String,
    pub form: String,
    pub meaning: Vec<NodeId>,
    pub derived_from: NodeId,
    /// Give a key to make the same item every time (regenerated content); without one each call makes
    /// a new item.
    pub key: Option<u64>,
}

/// Creates a cultural item. Nobody knows it until someone holds a trace of it.
pub fn create(sim: &mut Sim, item: NewItem) -> NodeId {
    let m = minds_mut(sim);
    let kind = m.lex.concept(&item.kind);
    let node = m.lex.cultural(
        Cultural {
            kind,
            form: item.form,
            meaning: item.meaning.clone(),
            derived_from: item.derived_from,
            content: NodeId::NONE,
        },
        item.key,
    );
    for x in item.meaning {
        m.shared.link(Ref::node(node), Ref::node(x), 0.2);
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> CulturalItem {
        CulturalItem {
            kind: "mind:culture/song".into(),
            form: "x".into(),
            year: 2010,
            reach: 0.8,
            spread_years: 0.5,
            ages: [12.0, 30.0],
            ..Default::default()
        }
    }

    fn t(s: &str) -> Time {
        worldsim_base::calendar::parse(s).unwrap()
    }

    #[test]
    fn share_rises_over_time_and_favours_the_right_ages() {
        let item = song();
        let teen = t("1995-03-01");
        assert_eq!(share(&item, teen, t("2009-06-01")), 0.0);
        let early = share(&item, teen, t("2010-03-01"));
        let late = share(&item, teen, t("2015-01-01"));
        assert!(late >= early && late > 0.7);
        let old = share(&item, t("1940-01-01"), t("2015-01-01"));
        assert!(old < 0.01);
    }
}
