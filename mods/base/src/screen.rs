//! Screens: what a device shows whoever uses it. A device's [`Screen`] says what kind of screen it has (a
//! phone's in the hand, a laptop's over a keyboard, a television's on the wall); what is on it comes from
//! the mods whose content it is, as [`Section`]s ([`add_source`]): social shows a feed of posts and the works
//! the device plays. What one can do with the device is what it affords, as for anything else.

use crate::agency::ActionRequest;
use crate::rich::Rich;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_engine::{Ent, Sim, Time};

/// The kind of screen a device has, which decides how it is held and typed on.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScreenForm {
    /// Held in the hand and touched: a phone. Typed on with a keyboard on the screen.
    #[default]
    Handheld,
    /// Opened on a lap or a desk, with a keyboard below it.
    Laptop,
    /// Watched from across a room: a television.
    Wall,
}

/// On a kind of device: it has a screen of this form.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub form: ScreenForm,
}

/// Something on a screen: a post, a film one could watch.
#[derive(Serialize, Clone, Debug)]
pub struct Entry {
    pub text: Rich,
    /// Who it is by, as the viewer would refer to them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Ent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Time>,
    /// What else shows of it (how far through it the viewer is).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<Rich>,
    /// What choosing it does, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<ActionRequest>,
    /// The viewer has already taken it in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub seen: bool,
}

/// A part of what a screen shows: a feed, a library.
#[derive(Serialize, Clone, Debug)]
pub struct Section {
    /// Namespaced, for matching on (`"social:feed"`).
    pub key: String,
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// The affordance this content is for (`"social:browse"` for a feed), where it belongs to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    pub entries: Vec<Entry>,
}

pub type Source = Rc<dyn Fn(&Sim, Ent, Ent, &mut Vec<Section>)>;

#[derive(Default)]
pub struct Sources(Vec<Source>);

/// Adds what a device shows: `f(sim, viewer, device, out)`. Keep it to what the viewer would see on it.
pub fn add_source(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent, &mut Vec<Section>) + 'static) {
    sim.res_mut::<Sources>().0.push(Rc::new(f));
}

/// What `device` shows `viewer`, from every source.
pub fn show(sim: &Sim, viewer: Ent, device: Ent) -> Vec<Section> {
    let mut out = Vec::new();
    if !sim.is_alive(device) {
        return out;
    }
    for f in sim.res::<Sources>().0.clone() {
        f(sim, viewer, device, &mut out);
    }
    out
}

/// The form of `device`'s screen, if it has one.
pub fn form(sim: &Sim, device: Ent) -> Option<ScreenForm> {
    device
        .view(&sim.world)
        .try_cloned::<&Screen>()
        .map(|s| s.form)
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Screen>("base:Screen")?;
    sim.insert_res(Sources::default());
    Ok(())
}
