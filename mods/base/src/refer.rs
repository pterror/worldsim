//! What an agent can refer to: the entities it may name in an action's targets or refs (who to speak to,
//! what to talk about, where to go).
//!
//! Sources are registered by mods. Base contributes what the agent perceives directly: what is at its place
//! (and inside containers there), what it carries, and the places nearby. A mind mod adds what the
//! agent remembers or believes (people met, places known, statements heard). Referents bound what a client
//! offers when composing; they restrict nothing, since validation belongs to each action.

use crate::{perceive, space};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim};

/// Adds referents for `actor` to `out`, each with the source's label (`"base:here"`).
pub type Source = Rc<dyn Fn(&Sim, Ent, &mut Vec<(Ent, String)>)>;

#[derive(Default)]
pub struct Referents {
    sources: Vec<Source>,
}

pub fn add_source(sim: &mut Sim, f: impl Fn(&Sim, Ent, &mut Vec<(Ent, String)>) + 'static) {
    sim.res_mut::<Referents>().sources.push(Rc::new(f));
}

/// Everything `actor` can refer to, each entity once, under the first source that named it.
pub fn referents(sim: &Sim, actor: Ent) -> Vec<(Ent, String)> {
    labelled_referents(sim, actor)
        .into_iter()
        .map(|(e, mut labels)| (e, labels.swap_remove(0)))
        .collect()
}

/// Like [`referents`], with every label sources gave each entity, the first first: base says where a thing
/// is (`base:carried`), other mods what it is to the agent (`clothing:worn`, `mind:known`).
pub fn labelled_referents(sim: &Sim, actor: Ent) -> Vec<(Ent, Vec<String>)> {
    let mut out = Vec::new();
    for s in sim.res::<Referents>().sources.clone() {
        s(sim, actor, &mut out);
    }
    let mut at: HashMap<Ent, usize> = HashMap::new();
    let mut kept: Vec<(Ent, Vec<String>)> = Vec::with_capacity(out.len());
    for (e, label) in out {
        if e == actor || !sim.is_alive(e) {
            continue;
        }
        match at.get(&e) {
            None => {
                at.insert(e, kept.len());
                kept.push((e, vec![label]));
            }
            Some(&i) if !kept[i].1.contains(&label) => kept[i].1.push(label),
            Some(_) => {}
        }
    }
    kept
}

/// How deep base looks into containers, and how far along exits it counts places as nearby.
const CONTENTS_DEPTH: usize = 4;
const NEARBY_HOPS: usize = 4;
const NEARBY_MAX: usize = 64;

/// What `actor` can name inside `root`: what they know is in it, and in what that holds in turn
/// ([`perceive::known_contents`]); what is in a closed box they never looked into is not theirs to name.
fn contents_into(sim: &Sim, actor: Ent, root: Ent, label: &str, out: &mut Vec<(Ent, String)>) {
    let mut frontier = vec![root];
    for _ in 0..CONTENTS_DEPTH {
        let mut next = Vec::new();
        for c in frontier {
            for e in perceive::known_contents(sim, actor, c) {
                out.push((e, label.to_string()));
                if perceive::access(sim, actor, e) >= perceive::Access::Known {
                    next.push(e);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Referents::default());
    add_source(sim, |sim, actor, out| {
        contents_into(sim, actor, actor, "base:carried", out);
        let Some(here) = space::place_of(sim, actor) else {
            return;
        };
        contents_into(sim, actor, here, "base:here", out);
        let mut seen = HashSet::from([here]);
        let mut queue = VecDeque::from([(here, 0usize)]);
        let mut found = 0;
        while let Some((p, hops)) = queue.pop_front() {
            if hops == NEARBY_HOPS {
                continue;
            }
            for ex in space::exits(sim, p) {
                if found < NEARBY_MAX && seen.insert(ex.to) {
                    found += 1;
                    out.push((ex.to, "base:nearby".to_string()));
                    queue.push_back((ex.to, hops + 1));
                }
            }
        }
    });
}
