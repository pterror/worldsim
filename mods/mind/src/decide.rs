//! How the mind drives choices: its own actions (crying, calming down, reminiscing), and appraisers that
//! add the mind's view to every candidate through the base decision hooks.
//!
//! The actions are ordinary actions in the registry, so the player can cry or reminisce too. The
//! appraisers make NPCs choose like people with inner lives: they eat what they like, avoid places tied
//! to trauma, seek out people they like when lonely, withdraw when depressed or grieving, lash out when
//! angry and apologize when ashamed.

use crate::affect::Emotion;
use crate::lexicon::NodeData;
use crate::memory::flags;
use crate::state::{find_node, minds, minds_mut, now_min, sync};
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::{Refusal, decide, life, space};
use worldsim_engine::{Duration, Ent, Sim};

fn has_mind(sim: &Sim, actor: Ent) -> Result<(), Refusal> {
    if minds(sim).people.contains_key(&actor) {
        Ok(())
    } else {
        Err(Refusal::new("mind:no_mind", life::display_name(sim, actor)))
    }
}

fn others_present(sim: &Sim, who: Ent) -> usize {
    space::place_of(sim, who)
        .map(|p| {
            space::contents(sim, p)
                .into_iter()
                .filter(|e| *e != who && life::is_person(sim, *e))
                .count()
        })
        .unwrap_or(0)
}

/// How much `who` avoids going to `place`: what happened there that they fear.
fn avoidance(sim: &Sim, who: Ent, place: Ent) -> f32 {
    let Some(node) = find_node(sim, place) else {
        return 0.0;
    };
    let m = minds(sim);
    let Some(mind) = m.people.get(&who) else {
        return 0.0;
    };
    let mut a: f32 = mind
        .traces()
        .filter(|(_, t)| {
            t.has(flags::TRAUMA) || (t.valence < -60 && t.emotion() == Some(Emotion::Fear))
        })
        .filter(|(_, t)| matches!(m.lex.get(t.content), NodeData::Statement(s) if s.place == node))
        .map(|(_, t)| t.intensity_f())
        .sum();
    if let Some(at) = mind.attitudes.get(node)
        && at.value < -40
    {
        a += -at.value_f() * 0.5;
    }
    a.min(1.5)
}

fn appraise(sim: &Sim, actor: Ent, req: &ActionRequest) -> f64 {
    let m = minds(sim);
    let Some(mind) = m.people.get(&actor) else {
        return 0.0;
    };
    let now = now_min(sim);
    let p = mind.personality;
    let h = &mind.health;
    let emo = |e: Emotion| mind.affect.emotion(e, now);
    let dep = h.depression;
    let grief = h.grief_level(now);
    let lonely = crate::routine::loneliness(mind, now);
    let anxiety = h.anxiety(&p, now);
    let score = match req.action.as_str() {
        "mind:cry" => emo(Emotion::Sadness) * 1.6 - 0.6 - 0.15 * others_present(sim, actor) as f32,
        "mind:compose" => {
            emo(Emotion::Anger).max(emo(Emotion::Fear)).max(anxiety) * 1.2 - 0.45
                + 0.2 * p.self_regulation()
        }
        "mind:reminisce" => {
            -0.4 + 0.08 * p.openness
                + 0.3 * grief
                + 0.25 * h.rumination(now)
                + 0.15 * dep
                + if others_present(sim, actor) == 0 {
                    0.1
                } else {
                    -0.1
                }
        }
        "base:wait" => 0.35 * dep + 0.2 * grief + 0.1 * (1.0 - h.sleep_quality),
        "base:go" => match req.targets.first() {
            Some(&to) => {
                let like = crate::liking(sim, actor, to);
                0.15 * like - 0.6 * avoidance(sim, actor, to)
                    + if lonely > 0.4 { 0.05 * lonely } else { 0.0 }
            }
            None => 0.0,
        },
        "base:speak" => {
            let act = req.params.get("act").and_then(|a| a.as_str()).unwrap_or("");
            let liking: f32 = if req.targets.is_empty() {
                0.0
            } else {
                req.targets
                    .iter()
                    .map(|t| crate::liking(sim, actor, *t))
                    .sum::<f32>()
                    / req.targets.len() as f32
            };
            let social = 0.25 * liking + 0.06 * p.extraversion + 0.3 * lonely
                - 0.3 * dep
                - 0.15 * grief
                - 0.12 * anxiety * (1.0 + p.neuroticism.max(0.0));
            let mood_fit = match act {
                "base:act/insult" => {
                    0.7 * emo(Emotion::Anger) - 0.1 * p.agreeableness - 0.5 - 0.3 * liking
                }
                "base:act/apologize" => 0.6 * emo(Emotion::Shame) - 0.2,
                "base:act/thank" | "base:act/compliment" => {
                    0.25 * emo(Emotion::Joy)
                        + 0.2 * emo(Emotion::Affection)
                        + 0.05 * p.agreeableness
                }
                "base:act/joke" => {
                    0.2 * emo(Emotion::Joy) + 0.05 * p.extraversion - 0.25 * emo(Emotion::Sadness)
                }
                "base:act/greet" => 0.05 * p.extraversion,
                _ => 0.0,
            };
            social + mood_fit
        }
        other => {
            let tastes = m.catalog.reaction(other).is_some_and(|r| r.taste);
            let social = m.catalog.reaction(other).is_some_and(|r| r.social);
            match req.targets.first() {
                Some(&t) if tastes => 0.35 * crate::liking(sim, actor, t),
                Some(&t) if social => 0.15 * crate::liking(sim, actor, t),
                Some(&t) if other == "base:take" => 0.1 * crate::liking(sim, actor, t),
                _ => 0.0,
            }
        }
    };
    score as f64
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    agency::define(
        sim,
        ActionDef::new("mind:cry")
            .form(worldsim_base::form::Form::new())
            .validate(|sim, actor, _| has_mind(sim, actor))
            .duration(|_, _, _, _| Duration::mins(8))
            .effect(|sim, actor, _, _| {
                let now = now_min(sim);
                if let Some(m) = minds_mut(sim).people.get_mut(&actor) {
                    m.affect.soothe(Emotion::Sadness, 0.5, now);
                    m.health
                        .stress
                        .scale(now, crate::health::STRESS_HALF_LIFE_MIN, 0.0, 0.85);
                }
                sync(sim, actor);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("mind:compose")
            .form(worldsim_base::form::Form::new())
            .wakeable()
            .validate(|sim, actor, _| has_mind(sim, actor))
            .duration(|_, _, _, _| Duration::mins(5))
            .effect(|sim, actor, _, _| {
                let now = now_min(sim);
                if let Some(m) = minds_mut(sim).people.get_mut(&actor) {
                    let keep = 1.0 - 0.6 * m.personality.self_regulation();
                    m.affect.soothe(Emotion::Anger, keep, now);
                    m.affect.soothe(Emotion::Fear, keep, now);
                    let ab = crate::state::arousal_base(m, now);
                    m.affect.calm(keep, now, ab);
                    let base = m.health.trait_anxiety(&m.personality, now);
                    m.health
                        .anxiety
                        .scale(now, crate::health::ANXIETY_HALF_LIFE_MIN, base, keep);
                }
                sync(sim, actor);
                Step::Done
            }),
    )?;
    agency::define(
        sim,
        ActionDef::new("mind:reminisce")
            .form(
                worldsim_base::form::Form::new().refs(
                    worldsim_base::form::Slot::new("about", &[])
                        .optional()
                        .many(),
                ),
            )
            .wakeable()
            .validate(|sim, actor, _| has_mind(sim, actor))
            .duration(|_, _, _, _| Duration::mins(10))
            .effect(|sim, actor, req, _| {
                let cues: Vec<crate::Cue> = req
                    .refs
                    .iter()
                    .map(|e| crate::state::node_of(sim, *e))
                    .map(|n| crate::Cue::new(n, 1.5))
                    .collect();
                crate::recall::recall(sim, actor, &cues, 3);
                Step::Done
            }),
    )?;

    decide::add_proposer(sim, |sim, actor, out| {
        let Some(m) = minds(sim).people.get(&actor) else {
            return;
        };
        let now = now_min(sim);
        if m.affect.emotion(Emotion::Sadness, now) >= 0.5 {
            out.push(ActionRequest::new("mind:cry"));
        }
        if m.affect.emotion(Emotion::Anger, now) >= 0.45
            || m.affect.emotion(Emotion::Fear, now) >= 0.45
            || m.health.anxiety(&m.personality, now) >= 0.55
        {
            out.push(ActionRequest::new("mind:compose"));
        }
        let mut r = ActionRequest::new("mind:reminisce");
        if let Some(g) = m
            .health
            .grief
            .iter()
            .max_by(|a, b| a.level.v.total_cmp(&b.level.v))
            && let Some(e) = minds(sim).lex.ent_of(g.who)
        {
            r = r.about(e);
        }
        out.push(r);
    });
    decide::add_appraiser(sim, appraise);
    Ok(())
}
