//! What people go through in their bodies, told to the mind: dying (everyone who cared grieves), being
//! hurt (fear; trauma when severe or done by someone, who is then disliked), falling ill, losing a
//! pregnancy (grief), and a child born (joy, and love for the child).

use crate::Died;
use crate::disease::FellIll;
use crate::injury::{Injured, Mechanism};
use crate::repro::PregnancyLost;
use worldsim_base::life::Birth;
use worldsim_engine::Sim;
use worldsim_mind::{Emotion, Experience, Feel};

fn on_died(sim: &mut Sim, d: &Died) {
    worldsim_mind::person_died(sim, d.who);
}

fn on_injured(sim: &mut Sim, i: &Injured) {
    let s = i.severity.clamp(0.0, 1.0);
    if s < 0.05 {
        return;
    }
    let what = match i.mechanism {
        Mechanism::Burn => "mind:life/got_burned",
        Mechanism::Fracture => "mind:life/broke_a_bone",
        Mechanism::Obstetric | Mechanism::Tear if i.by.is_none() => "mind:life/was_hurt",
        _ if i.by.is_some() => "mind:life/was_attacked",
        _ => "mind:life/got_hurt",
    };
    let assault = i.by.is_some_and(|b| b != i.who);
    let mut e = Experience::new(what).feel(Feel::new(Emotion::Fear, (0.3 + 0.7 * s).min(1.0)));
    if let Some(by) = i.by {
        e = e.about(by);
    }
    if s >= 0.75 || (assault && s >= 0.4) {
        e = e.trauma();
    }
    worldsim_mind::experience(sim, i.who, &e);
    if let Some(by) = i.by.filter(|_| assault) {
        worldsim_mind::learn_attitude(sim, i.who, by, -1.0, 0.3 + 0.5 * s);
    }
}

fn on_ill(sim: &mut Sim, f: &FellIll) {
    let e = Experience::new("mind:life/fell_ill")
        .about(f.pathogen)
        .feel(Feel::new(Emotion::Sadness, 0.25));
    worldsim_mind::experience(sim, f.who, &e);
}

fn on_pregnancy_lost(sim: &mut Sim, p: &PregnancyLost) {
    let intensity = (0.4 + p.weeks / 40.0).min(0.95);
    let e =
        Experience::new("mind:life/lost_a_pregnancy").feel(Feel::new(Emotion::Sadness, intensity));
    worldsim_mind::experience(sim, p.who, &e);
    let lost = worldsim_mind::concept(sim, "mind:life/the_baby_we_lost");
    worldsim_mind::grieve(sim, p.who, lost, intensity * 0.8);
}

fn on_birth(sim: &mut Sim, b: &Birth) {
    for parent in std::iter::once(b.mother).chain(b.father) {
        if parent.is_none() || !worldsim_mind::has_mind(sim, parent) {
            continue;
        }
        let e = Experience::new("mind:life/child_born")
            .about(b.child)
            .feel(Feel::new(Emotion::Joy, 0.85));
        worldsim_mind::experience(sim, parent, &e);
        worldsim_mind::learn_attitude(sim, parent, b.child, 1.0, 0.8);
    }
}

pub(crate) fn register(sim: &mut Sim) {
    sim.subscribe::<Died>(on_died);
    sim.subscribe::<Injured>(on_injured);
    sim.subscribe::<FellIll>(on_ill);
    sim.subscribe::<PregnancyLost>(on_pregnancy_lost);
    sim.subscribe::<Birth>(on_birth);
}
