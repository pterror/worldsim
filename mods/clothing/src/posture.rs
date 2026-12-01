//! How a person is holding their body and how much they are moving, as far as clothes care.
//!
//! Posture comes from what the person is doing. Any mod maps its actions to a posture and motion with
//! [`set`]; an unmapped action counts as standing still. Raised arms lift whatever hangs from the
//! shoulders; leaning forward lets a neckline hang away from the chest; bending lengthens the back so
//! waistbands pull down behind; sitting rides a skirt up the thighs. Motion drives the slow creep of edges
//! that friction only just holds.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use worldsim_base::agency;
use worldsim_engine::{Ent, Sim};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Posture {
    #[default]
    Standing,
    ArmsRaised,
    /// Upper body tilted forward a little: at a table, reaching, talking down to someone.
    Leaning,
    /// Bent well over: picking something up, loading a washing machine.
    Bending,
    Sitting,
    Lying,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    Still,
    Walking,
    Active,
}

impl Motion {
    /// How fast marginally held edges creep, relative to walking.
    pub fn creep(self) -> f32 {
        match self {
            Motion::Still => 0.1,
            Motion::Walking => 1.0,
            Motion::Active => 2.0,
        }
    }
    /// Metabolic rate in met, for warmth.
    pub fn met(self, posture: Posture) -> f32 {
        match (self, posture) {
            (Motion::Still, Posture::Lying) => 0.8,
            (Motion::Still, Posture::Sitting) => 1.0,
            (Motion::Still, _) => 1.2,
            (Motion::Walking, _) => 2.0,
            (Motion::Active, _) => 2.6,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Pose {
    pub posture: Posture,
    pub motion: Motion,
}

#[derive(Default)]
pub struct Postures {
    by_action: HashMap<String, Pose>,
}

/// Maps an action to the posture and motion of whoever does it.
pub fn set(sim: &mut Sim, action: &str, posture: Posture, motion: Motion) {
    sim.res_mut::<Postures>()
        .by_action
        .insert(action.to_string(), Pose { posture, motion });
}

/// The pose of `who` now: lying still asleep, sitting still eating (the body's state, whoever's action
/// it is), else from what they are doing.
pub fn pose(sim: &Sim, who: Ent) -> Pose {
    if worldsim_body::sleep::asleep(sim, who) {
        return Pose {
            posture: Posture::Lying,
            motion: Motion::Still,
        };
    }
    if worldsim_body::ingest::ingesting(sim, who) {
        return Pose {
            posture: Posture::Sitting,
            motion: Motion::Still,
        };
    }
    agency::doing(sim, who)
        .and_then(|d| {
            sim.res::<Postures>()
                .by_action
                .get(&d.request.action)
                .copied()
        })
        .unwrap_or_default()
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Postures::default());
    use Motion::*;
    use Posture::*;
    for (a, p, m) in [
        ("base:wait", Standing, Still),
        ("base:go", Standing, Walking),
        ("base:take", Bending, Active),
        ("base:put", Bending, Active),
        ("base:drop", Leaning, Still),
        ("base:speak", Standing, Still),
        ("clothing:put_on", ArmsRaised, Active),
        ("clothing:take_off", ArmsRaised, Active),
        ("clothing:change", ArmsRaised, Active),
        ("clothing:adjust", Standing, Active),
        ("clothing:wash", Bending, Active),
        ("clothing:dry", Bending, Active),
        ("clothing:hang", ArmsRaised, Active),
        ("clothing:put_away", Leaning, Active),
        ("clothing:hand_wash", Leaning, Active),
        ("clothing:mend", Sitting, Still),
        ("clothing:look", Standing, Still),
        ("clothing:insert_jewelry", Standing, Still),
        ("clothing:remove_jewelry", Standing, Still),
    ] {
        set(sim, a, p, m);
    }
}
