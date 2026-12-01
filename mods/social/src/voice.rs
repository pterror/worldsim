//! Generating a person's voice: how formal, wordy and emphatic they are, how they type, whether they
//! swear, and which expressions they use. Generated from who they are (age, personality) with a stream
//! keyed by their stable identity, so a person regenerated from a population talks the same way.
//! What they pick up from others later is [`crate::word::Usage::acquired`] and is theirs to keep.

use crate::word::{Expression, Register, Usage, Voice};
use worldsim_base::rng::Rng;
use worldsim_base::{WorldStart, calendar, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::{Ent, Sim};

fn jitter(rng: &mut Rng, spread: f32) -> f32 {
    (rng.normal() as f32 * spread).clamp(-2.5 * spread, 2.5 * spread)
}

pub fn generate(sim: &Sim, who: Ent) -> Voice {
    let seed = sim
        .world
        .try_cloned::<&WorldStart>()
        .map(|w| w.seed)
        .unwrap_or(0);
    let key = crate::mindlink::person_key(sim, who);
    let mut rng = Rng::keyed(seed, &[0x701CE, key]);
    let p = crate::mindlink::traits(sim, who);
    let age = life::age_years(sim, who).unwrap_or(30) as f32;
    let born_year = life::born(sim, who)
        .map(|b| calendar::to_civil(b).year as i32)
        .unwrap_or(1990);
    let child = age < 13.0;
    let formality = (0.35 + 0.006 * (age - 30.0) + 0.08 * p.conscientiousness
        - 0.05 * p.extraversion
        + jitter(&mut rng, 0.12))
    .clamp(0.02, 0.98);
    let verbosity = (0.45 + 0.12 * p.extraversion + jitter(&mut rng, 0.15)).clamp(0.05, 0.95);
    let exclaim =
        (0.3 + 0.12 * p.extraversion + if child { 0.15 } else { 0.0 } + jitter(&mut rng, 0.1))
            .clamp(0.0, 1.0);
    let lowercase = if age < 45.0 && !child {
        (0.15 + (45.0 - age) / 60.0 + jitter(&mut rng, 0.15)).clamp(0.0, 0.95)
    } else {
        (0.05 + jitter(&mut rng, 0.03)).clamp(0.0, 0.2)
    };
    let profanity = if child {
        0.0
    } else {
        (0.25 - 0.1 * p.agreeableness - 0.08 * p.conscientiousness
            + if age < 35.0 { 0.1 } else { 0.0 }
            + jitter(&mut rng, 0.15))
        .clamp(0.0, 1.0)
    };
    let hedging = (0.3 + 0.12 * p.neuroticism - 0.08 * p.extraversion + jitter(&mut rng, 0.1))
        .clamp(0.0, 1.0);
    let vocative = (0.3 + jitter(&mut rng, 0.15)).clamp(0.0, 1.0);
    let mut v = Voice {
        formality,
        verbosity,
        exclaim,
        lowercase,
        profanity,
        hedging,
        vocative,
        fillers: Vec::new(),
        uses: Vec::new(),
    };
    let fillers: &[&str] = match v.register() {
        Register::Online => &["ngl", "tbh", "like", "honestly"],
        Register::Casual => &["like", "honestly", "so", "man"],
        Register::Neutral => &["well", "so", "actually"],
        Register::Formal => &["well,", "indeed,", "frankly,"],
    };
    for _ in 0..2 {
        if let Some(f) = rng.pick(fillers)
            && !v.fillers.iter().any(|x| x == f)
        {
            v.fillers.push(f.to_string());
        }
    }
    let mut exprs: Vec<(Ent, Expression)> = Vec::new();
    sim.world.each_entity::<&Expression>(|e, x| {
        let e = Ent::from(e);
        if sim.defs.name_of(e).is_some() {
            exprs.push((e, x.clone()));
        }
    });
    exprs.sort_by_key(|(e, _)| sim.defs.name_of(*e).map(str::to_string));
    for (e, x) in exprs {
        let near = match x.cohort {
            Some(c) => (-((born_year - c).abs() as f32) / 10.0).exp(),
            None => 0.7,
        };
        let register_fit = match (x.register, v.register()) {
            (a, b) if a == b => 1.0,
            (Register::Online, Register::Formal) | (Register::Formal, Register::Online) => 0.1,
            _ => 0.6,
        };
        let vulgar = if x.vulgar { v.profanity * 1.5 } else { 1.0 };
        let w = near * register_fit * vulgar.min(1.0) * (0.4 + 0.6 * rng.unit() as f32);
        if w > 0.15 {
            v.uses.push(Usage {
                expr: e,
                w,
                acquired: false,
            });
        }
    }
    v
}

/// Gives `who` a voice if they have none.
pub fn ensure(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) || who.view(&sim.world).has(Voice::id()) {
        return;
    }
    let v = generate(sim, who);
    who.view(&sim.world).set(v);
}
