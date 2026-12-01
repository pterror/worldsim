//! Sleep and dreams.
//!
//! While someone sleeps (any action whose `mind:Reaction` says `sleep`), a REM period comes about every
//! 90 minutes, and each brings a dream. A dream is an experience in the dreamer's dream frame, built from
//! what is active: the day's residue, unresolved emotional memories, and older traces pulled in by
//! association, recombined (people swapped between events, an event moved to another place). Its tone
//! follows mood and worry. Nightmares come with trauma, anxiety and stress; a traumatic memory may be
//! replayed nearly as it was, which sensitizes it, and a bad enough nightmare wakes the sleeper.
//!
//! Dreams leave emotional weight and raised activation into the next day, and are mostly forgotten: a
//! dream trace is weak unless the sleeper wakes during or just after it.
//!
//! When a sleep of two hours or more ends, the day's memories consolidate: emotional ones are
//! strengthened while their sting is dulled (unless nightmares kept it raw), stress eases, mood settles
//! back towards baseline, and sleep quality feeds mental health.

use crate::affect::{Emotion, Feel};
use crate::lexicon::{Frame, FrameKind, NodeId, Statement};
use crate::memory::{Source, SourceKind, TraceId, flags};
use crate::perceive::{Encoding, encode};
use crate::state::{minds, minds_mut, now_min, statement, sync};
use serde::Serialize;
use worldsim_base::agency::{self, ActionStarted};
use worldsim_base::WorldRng;
use worldsim_engine::{Duration, Ent, EventId, Sim, Time};

pub const REM_CYCLE: Duration = Duration::mins(90);
/// Sleep shorter than this does not consolidate.
const MIN_CONSOLIDATING_MIN: i32 = 120;

/// Someone dreamed. Observable.
#[derive(Serialize, Clone, Debug)]
pub struct Dreamed {
    pub who: Ent,
    /// The dream: a statement in the dreamer's dream frame.
    pub dream: NodeId,
    pub nightmare: bool,
    pub at: Time,
}

pub(crate) fn on_started(sim: &mut Sim, s: &ActionStarted) {
    if !minds(sim).catalog.is_sleep(&s.request.action) {
        return;
    }
    let now = now_min(sim);
    let kind = minds(sim).kinds().rem;
    let Some(old) = minds(sim).people.get(&s.actor).map(|m| m.sleep.rem) else {
        return;
    };
    sim.cancel(old);
    let ev = sim.schedule_in(REM_CYCLE, kind, s.actor.0, 0);
    let m = minds_mut(sim).people.get_mut(&s.actor).expect("mind");
    m.sleep.since = Some(now);
    m.sleep.rem = ev;
    m.sleep.cycles = 0;
    m.sleep.nightmares = 0;
    m.sleep.last_dream = None;
}

pub(crate) fn on_rem(sim: &mut Sim, who: Ent, id: EventId) {
    let Some(m) = minds(sim).people.get(&who) else {
        return;
    };
    if m.sleep.rem != id || m.sleep.since.is_none() {
        return;
    }
    let woke = dream(sim, who);
    if woke {
        return;
    }
    let kind = minds(sim).kinds().rem;
    let ev = sim.schedule_in(REM_CYCLE, kind, who.0, 0);
    if let Some(m) = minds_mut(sim).people.get_mut(&who) {
        m.sleep.rem = ev;
        m.sleep.cycles = m.sleep.cycles.saturating_add(1);
    }
}

/// Builds and has one dream. Returns whether it woke the dreamer.
pub fn dream(sim: &mut Sim, who: Ent) -> bool {
    let now = now_min(sim);
    let at = sim.now();
    let (candidates, residue, trauma_traces, p_nightmare, me) = {
        let Some(m) = minds(sim).people.get(&who) else {
            return false;
        };
        let top = crate::activation::rank_all(m, now, 16);
        let trauma: Vec<TraceId> = m
            .traces()
            .filter(|(_, t)| t.has(flags::TRAUMA))
            .map(|(id, _)| id)
            .collect();
        let anxiety = m.health.anxiety(&m.personality, now);
        // Per REM period, several a night: an untroubled sleeper has a nightmare every few weeks, a
        // traumatised or very anxious one most nights.
        let p = (0.008
            + 0.35 * m.health.trauma
            + 0.08 * anxiety
            + 0.05 * m.health.stress(now)
            + 0.01 * m.personality.neuroticism.max(0.0))
        .clamp(0.0, 0.6);
        (
            top.into_iter().map(|a| a.trace).collect::<Vec<_>>(),
            m.residue.clone(),
            trauma,
            p,
            m.me,
        )
    };
    if candidates.is_empty() {
        return false;
    }
    let mut rng = || sim.res_mut::<WorldRng>().0.unit();
    let nightmare = rng() < p_nightmare as f64;
    let pick = |v: &[TraceId], u: f64| v[((u * v.len() as f64) as usize).min(v.len() - 1)];
    // A nightmare grows from what frightened or hurt: a trauma, else something painful on the mind.
    let painful: Vec<TraceId> = if nightmare {
        let m = &minds(sim).people[&who];
        residue
            .iter()
            .chain(&candidates)
            .copied()
            .filter(|id| m.trace(*id).is_some_and(|t| t.valence_f() < -0.2))
            .collect()
    } else {
        Vec::new()
    };
    let mut rng = || sim.res_mut::<WorldRng>().0.unit();
    let seed = if nightmare && !trauma_traces.is_empty() && rng() < 0.7 {
        pick(&trauma_traces, rng())
    } else if !painful.is_empty() {
        pick(&painful, rng())
    } else if !residue.is_empty() && rng() < 0.6 {
        pick(&residue, rng())
    } else {
        pick(&candidates, rng())
    };
    let other = pick(&candidates, rng());
    let swap = rng() < 0.5;
    let move_place = rng() < 0.5;
    let (u_tone, u_wake) = (rng(), rng());

    let seed_t = minds(sim).people[&who].trace(seed).copied();
    let other_t = minds(sim).people[&who].trace(other).copied();
    let (Some(seed_t), Some(other_t)) = (seed_t, other_t) else {
        return false;
    };
    let (seed_s, other_s) = {
        let lex = &minds(sim).lex;
        (
            lex.statement_of(seed_t.content),
            lex.statement_of(other_t.content),
        )
    };
    let encounter = minds_mut(sim).lex.concept("mind:dream/encounter");
    let mut s = match seed_s {
        Some(s) => Statement::new(s.subj, s.pred, s.obj).at(s.when, s.place),
        None => Statement::new(me, encounter, seed_t.content),
    };
    if let Some(o) = other_s {
        if swap && !o.obj.is_none() {
            s.obj = o.obj;
        } else if swap && o.subj != s.subj {
            s.obj = o.subj;
        }
        if move_place && !o.place.is_none() {
            s.place = o.place;
        }
    } else if swap {
        s.obj = other_t.content;
    }
    let trauma_replay = nightmare && seed_t.has(flags::TRAUMA);
    let frame = minds_mut(sim).lex.frame(Frame {
        kind: FrameKind::Dream,
        owner: me,
        within: NodeId::NONE,
    });
    s.frame = frame;
    s.when = now;
    let Ok(content) = statement(sim, s) else {
        return false;
    };
    let feel = if nightmare {
        Feel::new(Emotion::Fear, 0.45 + 0.5 * u_tone as f32)
    } else {
        let mood = {
            let m = &minds(sim).people[&who];
            m.affect.mood(now, crate::state::mood_base(m, now))
        };
        match seed_t.emotion() {
            Some(e) => Feel::new(e, seed_t.intensity_f() * 0.6),
            None if mood < -0.15 => Feel::new(Emotion::Sadness, 0.2),
            None => Feel::new(Emotion::Joy, 0.15 * u_tone as f32),
        }
    };
    let mut enc = Encoding::new(
        content,
        Source {
            kind: SourceKind::Dreamed,
            from: NodeId::NONE,
        },
    );
    enc.feel = Some(feel);
    enc.confidence = 0.25;
    let id = encode(sim, who, enc);
    let m = minds_mut(sim);
    let Some(mind) = m.people.get_mut(&who) else {
        return false;
    };
    if let Some(id) = id {
        mind.sleep.last_dream = Some(id);
        // Dreams are forgotten unless something brings them back on waking.
        if let Some(t) = mind.trace_mut(id) {
            t.flags &= !flags::SALIENT;
        }
        mind.residue.retain(|r| *r != id);
    }
    if trauma_replay && let Some(t) = mind.trace_mut(seed) {
        t.intensity = t.intensity.saturating_add(2);
    }
    if nightmare {
        mind.sleep.nightmares = mind.sleep.nightmares.saturating_add(1);
        mind.refresh_trauma();
    }
    sim.emit(Dreamed {
        who,
        dream: content,
        nightmare,
        at,
    });
    let wakes = nightmare && feel.intensity * (u_wake as f32 + 0.5) > 0.9;
    if wakes {
        agency::rouse(sim, who);
    }
    wakes
}

/// A sleep ended, completed or cut short.
pub(crate) fn on_ended(sim: &mut Sim, who: Ent, action: &str, woken: bool) {
    if !minds(sim).catalog.is_sleep(action) {
        return;
    }
    let now = now_min(sim);
    let Some(m) = minds_mut(sim).people.get_mut(&who) else {
        return;
    };
    let rem = m.sleep.rem;
    let since = m.sleep.since.take();
    let nightmares = m.sleep.nightmares;
    let last_dream = m.sleep.last_dream.take();
    sim.cancel(rem);
    if woken && let Some(d) = last_dream {
        // Waking in or just after a dream is what makes it remembered.
        let m = minds_mut(sim).people.get_mut(&who).expect("mind");
        m.rehearse(d, now);
        m.rehearse(d, now);
    }
    if let Some(since) = since
        && now - since >= MIN_CONSOLIDATING_MIN
    {
        consolidate(sim, who, (now - since) as f32 / 60.0, nightmares);
    }
}

fn consolidate(sim: &mut Sim, who: Ent, hours: f32, nightmares: u8) {
    let now = now_min(sim);
    let Some(m) = minds_mut(sim).people.get_mut(&who) else {
        return;
    };
    let anxiety = m.health.anxiety(&m.personality, now);
    let quality =
        ((hours / 7.5).min(1.0) * (1.0 - 0.15 * nightmares as f32) * (1.0 - 0.3 * anxiety))
            .clamp(0.0, 1.0);
    m.health.sleep_quality = quality;
    for id in std::mem::take(&mut m.residue) {
        let Some(t) = m.trace(id).copied() else {
            continue;
        };
        if t.source.kind == SourceKind::Dreamed || t.intensity < 70 {
            continue;
        }
        m.rehearse(id, now);
        if !(t.has(flags::TRAUMA) && nightmares > 0)
            && let Some(t) = m.trace_mut(id)
        {
            t.intensity = (t.intensity as f32 * (1.0 - 0.1 * quality)) as u8;
        }
    }
    m.health.stress.scale(
        now,
        crate::health::STRESS_HALF_LIFE_MIN,
        0.0,
        1.0 - 0.5 * quality,
    );
    let mb = crate::state::mood_base(m, now);
    m.affect.valence.scale(
        now,
        crate::affect::MOOD_HALF_LIFE_MIN,
        mb,
        1.0 - 0.5 * quality,
    );
    let ab = crate::state::arousal_base(m, now);
    m.affect.calm(0.3, now, ab);
    m.refresh_trauma();
    sync(sim, who);
}
