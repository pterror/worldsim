use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::rc::Rc;
use worldsim_engine::*;

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct Weight {
    grams: i64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct Holder {
    of: Ent,
}

#[derive(Component)]
struct Shiny;

#[derive(Component)]
struct Near;

fn sim_with_vocab() -> Sim {
    let mut sim = Sim::new();
    sim.component::<Weight>("t:Weight").unwrap();
    sim.component::<Holder>("t:Holder").unwrap();
    sim.tag::<Shiny>("t:Shiny").unwrap();
    sim.relation::<Near>("t:Near").unwrap();
    sim
}

#[test]
fn data_files_define_inherit_reference_and_patch() {
    let mut sim = sim_with_vocab();
    let base = r#"
[declare]
tags = ["a:Old"]

[[def]]
id = "kind/rock"
prefab = true
tags = ["t:Shiny"]
components."t:Weight" = { grams = 500 }

[[def]]
id = "pebble"
is_a = "kind/rock"
components."t:Holder" = { of = "box" }
relations = [["t:Near", "box"]]

[[def]]
id = "box"
tags = ["a:Old"]
"#;
    data::load_sources(&mut sim, "a", &[("a.toml".into(), base.into())]).unwrap();
    let pebble = sim.def("a:pebble").unwrap();
    let boxe = sim.def("a:box").unwrap();
    let v = sim.entity_json(pebble);
    assert_eq!(v["components"]["t:Weight"]["grams"], 500);
    assert_eq!(v["components"]["t:Holder"]["of"], boxe.0);
    assert_eq!(v["components"]["t:Shiny"], true);
    assert_eq!(v["relations"][0][0], "t:Near");
    assert_eq!(v["def"], "a:pebble");
    assert_eq!(sim.entity_json(boxe)["components"]["a:Old"], true);

    let patch = r#"
[[patch]]
id = "a:pebble"
components."t:Weight" = { grams = 20 }
remove = ["t:Holder"]
"#;
    data::load_sources(&mut sim, "b", &[("b.toml".into(), patch.into())]).unwrap();
    let v = sim.entity_json(pebble);
    assert_eq!(v["components"]["t:Weight"]["grams"], 20);
    assert!(v["components"].get("t:Holder").is_none());
    // The prefab keeps its own value.
    let rock = sim.def("a:kind/rock").unwrap();
    assert_eq!(
        sim.entity_json(rock)["components"]["t:Weight"]["grams"],
        500
    );
}

#[test]
fn data_errors_are_reported() {
    let mut sim = sim_with_vocab();
    let bad_ref = "[[def]]\nid = \"x\"\ncomponents.\"t:Holder\" = { of = \"nowhere\" }\n";
    let err = data::load_sources(&mut sim, "a", &[("f".into(), bad_ref.into())]).unwrap_err();
    assert!(
        format!("{err:#}").contains("unknown def \"a:nowhere\""),
        "{err:#}"
    );

    let mut sim = sim_with_vocab();
    let foreign = "[[def]]\nid = \"other:x\"\n";
    assert!(data::load_sources(&mut sim, "a", &[("f".into(), foreign.into())]).is_err());
}

// ----- resolution ---------------------------------------------------------------------------------------

/// Coarse: a pile records how many pebbles and their total weight. Fine: one entity per pebble.
#[derive(Component, Serialize, Deserialize, Clone, Debug)]
struct Pile {
    count: i64,
    grams: i64,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug)]
struct PebbleOf {
    pile: Ent,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug)]
struct Refined;

struct Pebbles {
    /// Makes refine lose a gram, to check that the engine refuses it.
    lossy: bool,
    /// Makes commit disagree with the plan.
    lying: bool,
}

fn pebbles_of(sim: &Sim, pile: Ent) -> Vec<(Ent, i64)> {
    let mut out = Vec::new();
    sim.world.each_entity::<(&PebbleOf, &Weight)>(|e, (p, w)| {
        if p.pile == pile {
            out.push((Ent::from(e), w.grams));
        }
    });
    out
}

struct RefinePlan {
    pile: Ent,
    weights: Vec<i64>,
    lying: bool,
}
impl Plan for RefinePlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        l.add("pebbles", 0, self.weights.len() as i64);
        l.add("grams", 0, self.weights.iter().sum());
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        let n = if self.lying {
            self.weights.len() - 1
        } else {
            self.weights.len()
        };
        for &g in &self.weights[..n] {
            sim.world
                .entity()
                .set(PebbleOf { pile: self.pile })
                .set(Weight { grams: g });
        }
        self.pile.view(&sim.world).add(Refined::id());
    }
}

struct CoarsenPlan {
    pile: Ent,
    members: Vec<(Ent, i64)>,
}
impl Plan for CoarsenPlan {
    fn ledger(&self) -> Ledger {
        let mut l = Ledger::new();
        l.add("pebbles", 0, self.members.len() as i64);
        l.add("grams", 0, self.members.iter().map(|m| m.1).sum());
        l
    }
    fn commit(self: Box<Self>, sim: &mut Sim) {
        let grams = self.members.iter().map(|m| m.1).sum();
        for (e, _) in &self.members {
            sim.delete(*e);
        }
        self.pile
            .view(&sim.world)
            .set(Pile {
                count: self.members.len() as i64,
                grams,
            })
            .remove(Refined::id());
    }
}

impl Transition for Pebbles {
    fn measure_coarse(&self, sim: &Sim, scope: Ent) -> Ledger {
        let pile = scope.view(&sim.world).cloned::<&Pile>();
        let mut l = Ledger::new();
        l.add("pebbles", 0, pile.count);
        l.add("grams", 0, pile.grams);
        l
    }
    fn measure_fine(&self, sim: &Sim, scope: Ent) -> Ledger {
        let ps = pebbles_of(sim, scope);
        let mut l = Ledger::new();
        l.add("pebbles", 0, ps.len() as i64);
        l.add("grams", 0, ps.iter().map(|p| p.1).sum());
        l
    }
    fn is_fine(&self, sim: &Sim, scope: Ent) -> bool {
        scope.view(&sim.world).has(Refined::id())
    }
    fn plan_refine(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        let pile = scope.view(&sim.world).cloned::<&Pile>();
        let each = pile.grams / pile.count;
        let mut weights = vec![each; pile.count as usize];
        weights[0] += pile.grams - each * pile.count;
        if self.lossy {
            weights[0] -= 1;
        }
        Ok(Box::new(RefinePlan {
            pile: scope,
            weights,
            lying: self.lying,
        }))
    }
    fn plan_coarsen(&self, sim: &Sim, scope: Ent) -> Result<Box<dyn Plan>, String> {
        Ok(Box::new(CoarsenPlan {
            pile: scope,
            members: pebbles_of(sim, scope),
        }))
    }
}

fn pile_sim(t: Pebbles) -> (Sim, Ent) {
    let mut sim = Sim::new();
    sim.component::<Weight>("t:Weight").unwrap();
    sim.transition("t:pebbles", t).unwrap();
    let pile: Ent = sim
        .world
        .entity()
        .set(Pile {
            count: 3,
            grams: 1000,
        })
        .into();
    (sim, pile)
}

#[test]
fn refine_and_coarsen_conserve() {
    let (mut sim, pile) = pile_sim(Pebbles {
        lossy: false,
        lying: false,
    });
    sim.refine("t:pebbles", pile).unwrap();
    let ps = pebbles_of(&sim, pile);
    assert_eq!(ps.len(), 3);
    assert_eq!(ps.iter().map(|p| p.1).sum::<i64>(), 1000);
    assert!(matches!(
        sim.refine("t:pebbles", pile),
        Err(ResolutionError::AlreadyThere)
    ));
    sim.coarsen("t:pebbles", pile).unwrap();
    assert!(pebbles_of(&sim, pile).is_empty());
    assert_eq!(pile.view(&sim.world).cloned::<&Pile>().grams, 1000);
}

#[test]
fn a_plan_that_destroys_tracked_quantities_is_refused_without_changes() {
    let (mut sim, pile) = pile_sim(Pebbles {
        lossy: true,
        lying: false,
    });
    let err = sim.refine("t:pebbles", pile).unwrap_err();
    match err {
        ResolutionError::NotConserved(d) => {
            assert_eq!(d, vec![("grams".to_string(), 0, 1000, 999)])
        }
        e => panic!("{e}"),
    }
    assert!(pebbles_of(&sim, pile).is_empty());
}

#[test]
#[should_panic(expected = "resolution contract broken")]
fn a_commit_that_disagrees_with_its_plan_panics() {
    let (mut sim, pile) = pile_sim(Pebbles {
        lossy: false,
        lying: true,
    });
    let _ = sim.refine("t:pebbles", pile);
}

/// A second mod's stage that refuses: the owner's committed stage must be rolled back.
struct Refuses(Rc<Cell<u32>>);
impl Transition for Refuses {
    fn measure_coarse(&self, _: &Sim, _: Ent) -> Ledger {
        Ledger::new()
    }
    fn measure_fine(&self, _: &Sim, _: Ent) -> Ledger {
        Ledger::new()
    }
    fn is_fine(&self, _: &Sim, _: Ent) -> bool {
        false
    }
    fn plan_refine(&self, _: &Sim, _: Ent) -> Result<Box<dyn Plan>, String> {
        self.0.set(self.0.get() + 1);
        Err("no".into())
    }
    fn plan_coarsen(&self, _: &Sim, _: Ent) -> Result<Box<dyn Plan>, String> {
        unreachable!()
    }
}

#[test]
fn a_failing_later_stage_rolls_back_earlier_stages() {
    let (mut sim, pile) = pile_sim(Pebbles {
        lossy: false,
        lying: false,
    });
    let calls = Rc::new(Cell::new(0));
    sim.transition("t:pebbles", Refuses(calls.clone())).unwrap();
    let err = sim.refine("t:pebbles", pile).unwrap_err();
    assert!(matches!(err, ResolutionError::Refused(_)));
    assert_eq!(calls.get(), 1);
    assert!(pebbles_of(&sim, pile).is_empty());
    assert!(!pile.view(&sim.world).has(Refined::id()));
    assert_eq!(pile.view(&sim.world).cloned::<&Pile>().grams, 1000);
}

// ----- component storage ---------------------------------------------------------------------------------

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
}

/// Counts live instances, to see whether flecs drops every value it stops storing.
#[derive(Debug)]
struct Counted;
impl Counted {
    fn new() -> Self {
        LIVE.with(|l| l.set(l.get() + 1));
        Counted
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        LIVE.with(|l| l.set(l.get() - 1));
    }
}

#[derive(Component, Serialize, Deserialize, Default, Debug)]
struct Owning {
    text: String,
    #[serde(skip)]
    _counted: Option<Counted>,
}

#[test]
fn components_owning_memory_are_dropped_when_entities_share_a_table() {
    let mut sim = Sim::new();
    sim.component::<Owning>("t:Owning").unwrap();
    sim.tag::<Shiny>("t:Shiny").unwrap();
    fn make(sim: &Sim) -> EntityView<'_> {
        sim.world.entity().set(Owning {
            text: "x".repeat(100),
            _counted: Some(Counted::new()),
        })
    }
    for _ in 0..100 {
        let (a, b, c) = (make(&sim), make(&sim), make(&sim));
        // Removing from a row that is not the table's last, moving tables, overwriting, deleting.
        a.remove(Owning::id());
        b.add(Shiny::id());
        c.set(Owning {
            text: String::new(),
            _counted: Some(Counted::new()),
        });
        b.destruct();
        c.destruct();
        a.destruct();
    }
    assert_eq!(LIVE.with(Cell::get), 0);
}
