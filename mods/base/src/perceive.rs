//! What an agent perceives of something in front of it, beyond that it is there: how someone looks, what
//! they wear and what of their body shows, a visible wound, whether the observer knows who they are.
//!
//! Views are registered by the mods that own the state (clothing decides what is visible under what,
//! body what injuries show, mind whom the observer recognises). A client asks for the facts an agent
//! perceives instead of reading the seen entity's components, which are omniscient.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

/// One thing perceived. `label` and `group` are for presenting it and never matched on; `value` is any
/// JSON (text for most facts).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Fact {
    pub label: String,
    pub value: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

/// Adds what `observer` perceives of `seen` to the list.
pub type View = Rc<dyn Fn(&Sim, Ent, Ent, &mut Vec<Fact>)>;

#[derive(Default)]
pub struct Views(Vec<View>);

pub fn add_view(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Vec<Fact>) + 'static) {
    sim.res_mut::<Views>().0.push(Rc::new(f));
}

/// Everything `observer` perceives of `seen`, from every registered view.
pub fn perceive(sim: &Sim, observer: Ent, seen: Ent) -> Vec<Fact> {
    let mut out = Vec::new();
    if !sim.is_alive(seen) {
        return out;
    }
    for v in sim.res::<Views>().0.clone() {
        v(sim, observer, seen, &mut out);
    }
    out
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Views::default());
}
