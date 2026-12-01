//! What other areas' events mean to the people they happen to. Each area announces events through its
//! signals; this turns them into experiences (traces with their feeling) and into the mind's other
//! effects (grief, liking). Every connection goes through a public signal or hook of the other area.
//!
//! - body: dying ([`person_died`](crate::person_died) for everyone who cared), being injured (fear, pain,
//!   trauma when severe or done by someone), falling ill, losing a pregnancy, a birth.
//! - food: a meal eaten, with the liking the eater's palate gave it, conditions liking of the dish and
//!   the cook; the mind's learned likes feed food's own liking through its liking sources.
//! - society: losing or getting a job, eviction, graduating, and breaching a norm in front of others
//!   (shame for the one who did it, disapproval in those who saw).

use crate::affect::{Emotion, Feel};
use crate::lexicon::NodeId;
use crate::memory::{Source, flags};
use crate::perceive::{Encoding, encode};
use crate::state::{find_node, minds, minds_mut, node_of, now_min, statement};
use crate::{experience, lexicon::Statement};
use worldsim_body::injury::{Injured, Mechanism};
use worldsim_body::repro::{Birth, PregnancyLost};
use worldsim_body::{Died, disease::FellIll};
use worldsim_engine::{Ent, Sim};
use worldsim_food::eat::Ate;
use worldsim_society::household::Evicted;
use worldsim_society::jobs::{Hired, JobEnded};
use worldsim_society::norms::{Judgment, NormBreach};
use worldsim_society::school::Graduated;

fn on_died(sim: &mut Sim, d: &Died) {
    crate::person_died(sim, d.who);
    crate::forget_person(sim, d.who);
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
    let about: Vec<Ent> = i.by.into_iter().collect();
    let assault = i.by.is_some_and(|b| b != i.who);
    let trauma = s >= 0.75 || (assault && s >= 0.4);
    experience(
        sim,
        i.who,
        what,
        &about,
        Some(Feel::new(Emotion::Fear, (0.3 + 0.7 * s).min(1.0))),
        trauma,
    );
    if let Some(by) = i.by.filter(|_| assault) {
        let n = node_of(sim, by);
        if let Some(m) = minds_mut(sim).people.get_mut(&i.who) {
            m.attitudes.learn(n, -1.0, 0.3 + 0.5 * s);
        }
    }
}

fn on_ill(sim: &mut Sim, f: &FellIll) {
    experience(
        sim,
        f.who,
        "mind:life/fell_ill",
        &[f.pathogen],
        Some(Feel::new(Emotion::Sadness, 0.25)),
        false,
    );
}

fn on_pregnancy_lost(sim: &mut Sim, p: &PregnancyLost) {
    let intensity = (0.4 + p.weeks / 40.0).min(0.95);
    experience(
        sim,
        p.who,
        "mind:life/lost_a_pregnancy",
        &[],
        Some(Feel::new(Emotion::Sadness, intensity)),
        false,
    );
    let lost = crate::concept(sim, "mind:life/the_baby_we_lost");
    crate::grieve(sim, p.who, lost, intensity * 0.8);
}

fn on_birth(sim: &mut Sim, b: &Birth) {
    for parent in [b.mother, b.father] {
        if parent.is_none() || !minds(sim).people.contains_key(&parent) {
            continue;
        }
        experience(
            sim,
            parent,
            "mind:life/child_born",
            &[b.child],
            Some(Feel::new(Emotion::Joy, 0.85)),
            false,
        );
        let child = node_of(sim, b.child);
        if let Some(m) = minds_mut(sim).people.get_mut(&parent) {
            m.attitudes.learn(child, 1.0, 0.8);
        }
    }
}

fn on_ate(sim: &mut Sim, a: &Ate) {
    if !minds(sim).people.contains_key(&a.who) {
        return;
    }
    let l = a.liking.clamp(-1.0, 1.0);
    let feel = if l >= 0.0 {
        Feel::new(Emotion::Joy, 0.5 * l)
    } else {
        Feel::new(Emotion::Disgust, -0.5 * l)
    };
    let me = node_of(sim, a.who);
    let pred = crate::concept(sim, "food:eat");
    let what = node_of(sim, a.what);
    let place = worldsim_base::space::place_of(sim, a.who)
        .map(|p| node_of(sim, p))
        .unwrap_or_default();
    let Ok(content) = statement(sim, Statement::new(me, pred, what).at(now_min(sim), place)) else {
        return;
    };
    let cook = a.cook.filter(|c| *c != a.who).map(|c| node_of(sim, c));
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = Some(feel);
    enc.about = std::iter::once(what).chain(cook).collect();
    enc.extra = vec![crate::concept(sim, "mind:smell/food")];
    encode(sim, a.who, enc);
    minds_mut(sim).lex.drop_if_unheld(content);
}

fn on_job_ended(sim: &mut Sim, j: &JobEnded) {
    let dismissed = j.reason.ends_with("dismissed");
    let feel = if dismissed {
        Feel::new(Emotion::Shame, 0.5)
    } else {
        Feel::new(Emotion::Joy, 0.2)
    };
    let what = if dismissed {
        "mind:life/lost_a_job"
    } else {
        "mind:life/quit_a_job"
    };
    experience(sim, j.who, what, &[j.position], Some(feel), false);
    if dismissed {
        crate::feel(sim, j.who, Feel::new(Emotion::Fear, 0.45));
    }
}

fn on_hired(sim: &mut Sim, h: &Hired) {
    experience(
        sim,
        h.who,
        "mind:life/got_a_job",
        &[h.position],
        Some(Feel::new(Emotion::Joy, 0.5)),
        false,
    );
}

fn on_evicted(sim: &mut Sim, e: &Evicted) {
    experience(
        sim,
        e.tenant,
        "mind:life/was_evicted",
        &[e.dwelling],
        Some(Feel::new(Emotion::Fear, 0.75)),
        false,
    );
}

fn on_graduated(sim: &mut Sim, g: &Graduated) {
    experience(
        sim,
        g.who,
        "mind:life/graduated",
        &[g.school],
        Some(Feel::new(Emotion::Joy, 0.6)),
        false,
    );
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
        crate::feel(sim, b.who, Feel::new(Emotion::Shame, shame));
        if b.judgment == Judgment::Illegal {
            crate::feel(sim, b.who, Feel::new(Emotion::Fear, 0.3));
        }
    }
    let breacher = node_of(sim, b.who);
    let pred = crate::concept(sim, "mind:rel/breached_a_norm");
    let place = node_of(sim, b.place);
    let classes: Vec<NodeId> = b.classes.iter().map(|c| crate::concept(sim, c)).collect();
    let Ok(content) = statement(
        sim,
        Statement::new(breacher, pred, classes.first().copied().unwrap_or_default())
            .at(now_min(sim), place),
    ) else {
        return;
    };
    for &w in &b.witnesses {
        if w == b.who {
            continue;
        }
        let emotion = if disapproval >= 0.4 {
            Emotion::Disgust
        } else {
            Emotion::Anger
        };
        let mut enc = Encoding::new(content, Source::LIVED);
        enc.feel = Some(Feel {
            emotion,
            valence: -disapproval,
            intensity: disapproval,
        });
        enc.about = vec![breacher];
        enc.extra = classes.clone();
        if disapproval >= 0.45 {
            enc.flags |= flags::SALIENT;
        }
        encode(sim, w, enc);
    }
    minds_mut(sim).lex.drop_if_unheld(content);
}

/// The mind's learned likes, for food's liking of a dish: attitude towards it, its kind and its
/// features, and familiarity. Innate taste is food's own palate.
fn learned_liking_of_food(sim: &Sim, who: Ent, food: Ent) -> f32 {
    let Some(mind) = minds(sim).people.get(&who) else {
        return 0.0;
    };
    let mut v = 0.0;
    let mut n = 0.0;
    for node in [
        find_node(sim, food),
        crate::state::kind_of(sim, food).and_then(|k| find_node(sim, k)),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(a) = mind.attitudes.get(node) {
            v += a.value_f() + a.familiarity();
            n += 1.0;
        }
    }
    if let Some(f) = sim
        .is_alive(food)
        .then(|| {
            food.view(&sim.world)
                .try_cloned::<&crate::likes::Features>()
        })
        .flatten()
    {
        let lex = &minds(sim).lex;
        for name in &f.list {
            if let Some(a) = lex.find_concept(name).and_then(|c| mind.attitudes.get(c)) {
                v += 0.6 * a.value_f();
                n += 0.6;
            }
        }
    }
    if n > 0.0 {
        (v / n).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn register(sim: &mut Sim) {
    sim.subscribe::<Died>(on_died);
    sim.subscribe::<Injured>(on_injured);
    sim.subscribe::<FellIll>(on_ill);
    sim.subscribe::<PregnancyLost>(on_pregnancy_lost);
    sim.subscribe::<Birth>(on_birth);
    sim.subscribe::<Ate>(on_ate);
    sim.subscribe::<JobEnded>(on_job_ended);
    sim.subscribe::<Hired>(on_hired);
    sim.subscribe::<Evicted>(on_evicted);
    sim.subscribe::<Graduated>(on_graduated);
    sim.subscribe::<NormBreach>(on_breach);
}

/// Hooks into other areas' registries, once every mod has registered.
pub(crate) fn ready(sim: &mut Sim) {
    if sim
        .try_res::<worldsim_food::person::LikingSources>()
        .is_some()
    {
        worldsim_food::person::add_liking_source(sim, learned_liking_of_food);
    }
}
