//! What people go through in society, told to the mind: getting or losing a job, being evicted,
//! graduating, and breaking a norm in front of others (shame for the one who did it, disapproval in those
//! who saw).

use crate::household::{self, Evicted};
use crate::jobs::{Hired, JobEnded};
use crate::norms::{Judgment, NormBreach};
use crate::school::Graduated;
use worldsim_engine::Sim;
use worldsim_mind::{Emotion, Experience, Feel};

fn on_job_ended(sim: &mut Sim, j: &JobEnded) {
    let dismissed = j.reason.ends_with("dismissed");
    let (what, feel) = if dismissed {
        ("mind:life/lost_a_job", Feel::new(Emotion::Shame, 0.5))
    } else {
        ("mind:life/quit_a_job", Feel::new(Emotion::Joy, 0.2))
    };
    let e = Experience::new(what).about(j.position).feel(feel);
    worldsim_mind::experience(sim, j.who, &e);
    if dismissed {
        worldsim_mind::feel(sim, j.who, Feel::new(Emotion::Fear, 0.45));
    }
}

fn on_hired(sim: &mut Sim, h: &Hired) {
    let e = Experience::new("mind:life/got_a_job")
        .about(h.position)
        .feel(Feel::new(Emotion::Joy, 0.5));
    worldsim_mind::experience(sim, h.who, &e);
}

fn on_evicted(sim: &mut Sim, ev: &Evicted) {
    let mut people = household::members(sim, ev.tenant);
    if people.is_empty() {
        people.push(ev.tenant);
    }
    let e = Experience::new("mind:life/was_evicted")
        .about(ev.dwelling)
        .feel(Feel::new(Emotion::Fear, 0.75));
    for who in people {
        worldsim_mind::experience(sim, who, &e);
    }
}

fn on_graduated(sim: &mut Sim, g: &Graduated) {
    let e = Experience::new("mind:life/graduated")
        .about(g.school)
        .feel(Feel::new(Emotion::Joy, 0.6));
    worldsim_mind::experience(sim, g.who, &e);
}

fn on_breach(sim: &mut Sim, b: &NormBreach) {
    let (shame, disapproval) = match b.judgment {
        Judgment::Fine => return,
        Judgment::Odd => (0.12, 0.08),
        Judgment::Rude => (0.3, 0.25),
        Judgment::Offensive => (0.5, 0.45),
        Judgment::Illegal => (0.45, 0.5),
    };
    if b.witnesses.iter().any(|w| *w != b.who) {
        worldsim_mind::feel(sim, b.who, Feel::new(Emotion::Shame, shame));
        if b.judgment == Judgment::Illegal {
            worldsim_mind::feel(sim, b.who, Feel::new(Emotion::Fear, 0.3));
        }
    }
    let emotion = if disapproval >= 0.4 {
        Emotion::Disgust
    } else {
        Emotion::Anger
    };
    let mut e = Experience::new("mind:rel/breached_a_norm")
        .by(b.who)
        .at(b.place)
        .feel(Feel {
            emotion,
            valence: -disapproval,
            intensity: disapproval,
        });
    for c in &b.classes {
        e = e.cue(&format!("society:conduct/{c}"));
    }
    if disapproval >= 0.45 {
        e = e.salient();
    }
    for &w in b.witnesses.iter().filter(|w| **w != b.who) {
        worldsim_mind::experience(sim, w, &e);
    }
}

pub(crate) fn register(sim: &mut Sim) {
    sim.subscribe::<JobEnded>(on_job_ended);
    sim.subscribe::<Hired>(on_hired);
    sim.subscribe::<Evicted>(on_evicted);
    sim.subscribe::<Graduated>(on_graduated);
    sim.subscribe::<NormBreach>(on_breach);
}
