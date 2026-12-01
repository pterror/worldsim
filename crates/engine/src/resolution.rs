//! The resolution contract.
//!
//! The engine defines no levels of detail. A mod registers [`Transition`]s between representations it
//! owns; each transition works on a *scope* entity (a neighborhood's population, a body, a pot of stew).
//! Refining replaces the coarse representation of the scope with a finer one; coarsening does the
//! reverse. Neither may create or destroy anything the coarse representation tracks.
//!
//! The contract is checked by the engine, not trusted:
//!
//! 1. The transition measures what the coarse representation tracks, as a [`Ledger`] of exact integer
//!    amounts.
//! 2. The transition builds a [`Plan`] without changing the world. The plan states the ledger of the
//!    representation it will produce. If that differs from step 1, nothing is changed and the call fails.
//! 3. The plan is committed, and the engine measures the new representation from the world. A mismatch
//!    here means the transition's commit disagrees with its own plan: a bug in the mod, which panics
//!    rather than letting the world continue with created or destroyed quantities.
//!
//! Amounts are integers so that conservation is exact: mass in milligrams, money in cents, people as a
//! count. A quantity the coarse representation does not track may be invented on refining (a sampled
//! birthday) or forgotten on coarsening (a memory), which is what makes coarse representations cheap.

use crate::Sim;
use crate::store::Ent;
use std::collections::BTreeMap;
use std::fmt;

/// Tracked quantities, keyed by (quantity name, subject). The subject distinguishes amounts of the
/// same quantity, for example people born in 1990 vs 1991 (subject = year), or mass per material
/// (subject = material entity). Zero amounts are equivalent to absent ones.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ledger(BTreeMap<(String, u64), i64>);

impl Ledger {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, quantity: &str, subject: u64, amount: i64) {
        if amount == 0 {
            return;
        }
        let key = (quantity.to_string(), subject);
        let v = self.0.entry(key.clone()).or_insert(0);
        *v += amount;
        if *v == 0 {
            self.0.remove(&key);
        }
    }
    pub fn get(&self, quantity: &str, subject: u64) -> i64 {
        self.0
            .get(&(quantity.to_string(), subject))
            .copied()
            .unwrap_or(0)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, u64, i64)> {
        self.0.iter().map(|((q, s), a)| (q.as_str(), *s, *a))
    }

    /// Entries where `self` and `other` differ: (quantity, subject, self amount, other amount).
    pub fn diff(&self, other: &Ledger) -> Vec<(String, u64, i64, i64)> {
        let mut out = Vec::new();
        for ((q, s), &a) in &self.0 {
            let b = other.0.get(&(q.clone(), *s)).copied().unwrap_or(0);
            if a != b {
                out.push((q.clone(), *s, a, b));
            }
        }
        for ((q, s), &b) in &other.0 {
            if !self.0.contains_key(&(q.clone(), *s)) {
                out.push((q.clone(), *s, 0, b));
            }
        }
        out
    }
}

impl fmt::Debug for Ledger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.0.iter().map(|((q, s), a)| (format!("{q}[{s}]"), a)))
            .finish()
    }
}

/// A change to the world, built without mutating it.
pub trait Plan {
    /// What the representation this plan produces tracks, computed from the plan's contents.
    fn ledger(&self) -> Ledger;
    /// Applies the plan. Must not fail: everything that can fail belongs in building the plan.
    fn commit(self: Box<Self>, sim: &mut Sim);
}

pub trait Transition {
    /// Measures what the coarse representation of `scope` tracks, from the coarse representation.
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger;
    /// Measures the same quantities from the fine representation of `scope`.
    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger;
    /// Whether `scope` is currently held in the fine representation.
    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool;
    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String>;
    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String>;
}

#[derive(Debug)]
pub enum ResolutionError {
    UnknownTransition(String),
    /// The scope is already in the requested representation.
    AlreadyThere,
    /// The transition refused to build a plan.
    Refused(String),
    /// The plan would create or destroy tracked quantities: (quantity, subject, before, plan).
    NotConserved(Vec<(String, u64, i64, i64)>),
}

impl fmt::Display for ResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTransition(n) => write!(f, "unknown transition {n:?}"),
            Self::AlreadyThere => write!(f, "scope is already at that resolution"),
            Self::Refused(why) => write!(f, "transition refused: {why}"),
            Self::NotConserved(d) => write!(f, "plan does not conserve tracked quantities: {d:?}"),
        }
    }
}
impl std::error::Error for ResolutionError {}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Direction {
    Refine,
    Coarsen,
}

impl Direction {
    fn inverse(self) -> Self {
        match self {
            Direction::Refine => Direction::Coarsen,
            Direction::Coarsen => Direction::Refine,
        }
    }
}

/// A named transition: an ordered list of stages, each a [`Transition`] registered by some mod.
///
/// The mod that owns a representation registers the first stage; other mods whose state hangs off it join
/// with further stages (money held by people being coarsened into a population, for example). Refining
/// runs the stages in order, coarsening in reverse, so a joining stage always sees the owner's fine
/// representation present. Each stage is checked on its own.
#[derive(Default, Clone)]
pub struct Stages(pub(crate) Vec<std::rc::Rc<dyn Transition>>);

impl Sim {
    /// Changes the resolution of `scope` through the named transition, checking conservation per stage.
    ///
    /// Either every stage completes or the scope is returned to the representation it started in: if a
    /// stage refuses, the stages already committed are run in the opposite direction.
    pub fn change_resolution(
        &mut self,
        transition: &str,
        scope: Ent,
        dir: Direction,
    ) -> Result<(), ResolutionError> {
        let stages = self
            .transitions
            .get(transition)
            .cloned()
            .ok_or_else(|| ResolutionError::UnknownTransition(transition.to_string()))?;
        let mut order: Vec<_> = stages.0.clone();
        if dir == Direction::Coarsen {
            order.reverse();
        }
        for (done, stage) in order.iter().enumerate() {
            if let Err(err) = self.run_stage(transition, &**stage, scope, dir) {
                if done == 0 {
                    return Err(err);
                }
                for undo in order[..done].iter().rev() {
                    if let Err(undo_err) = self.run_stage(transition, &**undo, scope, dir.inverse())
                    {
                        panic!(
                            "{transition:?}: stage failed ({err}) and rolling back an earlier stage failed too ({undo_err})"
                        );
                    }
                }
                return Err(err);
            }
        }
        Ok(())
    }

    fn run_stage(
        &mut self,
        name: &str,
        t: &dyn Transition,
        scope: Ent,
        dir: Direction,
    ) -> Result<(), ResolutionError> {
        let fine = t.is_fine(self, scope);
        let (before, plan) = match dir {
            Direction::Refine if fine => return Err(ResolutionError::AlreadyThere),
            Direction::Coarsen if !fine => return Err(ResolutionError::AlreadyThere),
            Direction::Refine => (t.measure_coarse(self, scope), t.plan_refine(self, scope)),
            Direction::Coarsen => (t.measure_fine(self, scope), t.plan_coarsen(self, scope)),
        };
        let plan = plan.map_err(ResolutionError::Refused)?;
        let planned = plan.ledger();
        if planned != before {
            return Err(ResolutionError::NotConserved(before.diff(&planned)));
        }
        plan.commit(self);
        let after = match dir {
            Direction::Refine => t.measure_fine(self, scope),
            Direction::Coarsen => t.measure_coarse(self, scope),
        };
        assert!(
            after == before,
            "resolution contract broken by {name:?} ({dir:?}) on {scope:?}: the committed state differs from its plan: {:?}",
            before.diff(&after)
        );
        Ok(())
    }

    pub fn refine(&mut self, transition: &str, scope: Ent) -> Result<(), ResolutionError> {
        self.change_resolution(transition, scope, Direction::Refine)
    }

    pub fn coarsen(&mut self, transition: &str, scope: Ent) -> Result<(), ResolutionError> {
        self.change_resolution(transition, scope, Direction::Coarsen)
    }
}
