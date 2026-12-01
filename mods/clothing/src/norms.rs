//! What it costs a person to show what they show where they are: dress codes and the hooks for norms.
//!
//! A place's [`DressCode`] says which modesty class may show there and what people dress for. In a
//! private place, a person alone minds nothing. Above that, each spot showing past the tolerance costs in
//! proportion to how far past it is and how much shows. Other areas add their own terms through
//! [`add_judge`]: who is present (a partner, a child, a doctor), the person's own modesty, culture.
//!
//! The same costs are what an NPC weighs when choosing to dress, fix a slipped strap or take off a
//! layer, so the clothing area's own behaviour and the social area's judgements meet here.

use crate::kind::{DressCode, Occasion};
use crate::look::Shown;
use crate::wear;
use std::rc::Rc;
use worldsim_base::{invariant, space};
use worldsim_engine::{Ent, Sim};

/// A term in how much it costs `who` to show `spot` here, in front of `audience`. Return 0 for no view.
pub type Judge = Rc<dyn Fn(&Sim, Ent, &[Ent], &Shown) -> f64>;

#[derive(Default)]
pub struct Judges(Vec<Judge>);

pub fn add_judge(sim: &mut Sim, f: impl Fn(&Sim, Ent, &[Ent], &Shown) -> f64 + 'static) {
    sim.res_mut::<Judges>().0.push(Rc::new(f));
}

/// Where no dress code is given: an ordinary public place.
const DEFAULT: DressCode = DressCode {
    tolerance: 2,
    occasion: Occasion::Day,
    private: false,
};

/// The dress code at a place: its own, or that of what contains it.
pub fn dress_code(sim: &Sim, place: Ent) -> DressCode {
    let mut cur = Some(place);
    for _ in 0..16 {
        let Some(p) = cur else { break };
        if let Some(d) = p.view(&sim.world).try_cloned::<&DressCode>() {
            return d;
        }
        cur = space::container(sim, p);
    }
    DEFAULT
}

/// What `who`'s appearance costs them where they are now, given who can see them.
pub fn exposure_cost(sim: &Sim, who: Ent) -> f64 {
    let Some(here) = space::place_of(sim, who) else {
        return 0.0;
    };
    wear::with_appearance(sim, who, |app| {
        cost_of(sim, who, &app.shown, app.underwear.len(), here)
    })
    .unwrap_or(0.0)
}

/// What showing `shown` (and `underwear` garments of underwear) would cost `who` at `place`, in front of
/// whoever is there.
pub fn cost_of(sim: &Sim, who: Ent, shown: &[Shown], underwear: usize, place: Ent) -> f64 {
    let code = dress_code(sim, place);
    let audience: Vec<Ent> = space::contents(sim, place)
        .into_iter()
        .filter(|e| *e != who && worldsim_base::life::is_person(sim, *e))
        .collect();
    if code.private && audience.is_empty() {
        return 0.0;
    }
    let judges = sim.res::<Judges>().0.clone();
    let mut cost = 0.0;
    for s in shown {
        let over = s.class.saturating_sub(code.tolerance) as f64;
        let amount = (s.bare + 0.8 * s.sheer + 0.25 * s.outline) as f64;
        cost += over * over * amount * 0.5;
        for j in &judges {
            cost += j(sim, who, &audience, s);
        }
    }
    let under_class = 3u8.saturating_sub(code.tolerance) as f64;
    cost += 0.3 * under_class * underwear as f64;
    // With people present it matters more the more of them there are, up to a crowd.
    let crowd = if audience.is_empty() {
        0.5
    } else {
        1.0 + (audience.len() as f64).ln() * 0.3
    };
    cost * crowd
}

/// A term for the social area's attraction: how one adult's clothes make them look to another adult.
/// Clean, whole, well-fitting clothes help; dirt, damage and wardrobe trouble hurt. Revealing clothes are
/// read by the viewer's own mind, not here. 0 whenever either is not an adult, by the invariant.
pub fn attraction_term(sim: &Sim, viewer: Ent, subject: Ent) -> f32 {
    if invariant::check(sim, [viewer, subject]).is_err() {
        return 0.0;
    }
    let Some(app) = wear::appearance(sim, subject) else {
        return 0.0;
    };
    let Some(fit) = wear::fit_of(sim, subject) else {
        return 0.0;
    };
    let mut t = 0.1;
    t -= 0.5 * app.dirt;
    t -= 0.3 * app.wet;
    if app.damaged {
        t -= 0.15;
    }
    let trouble = fit
        .placed
        .iter()
        .filter(|p| {
            p.flags.iter().any(|f| {
                matches!(
                    f,
                    crate::fit::Flag::Burst(_)
                        | crate::fit::Flag::Gaping
                        | crate::fit::Flag::Fallen
                        | crate::fit::Flag::Straining
                )
            })
        })
        .count();
    t -= 0.1 * trouble as f32;
    t.clamp(-1.0, 1.0)
}

pub(crate) fn register(sim: &mut Sim) {
    sim.insert_res(Judges::default());
}
