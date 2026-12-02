//! Clothing and appearance.
//!
//! Garments are objects with a kind (data) and a condition; worn, they sit on a body at landmarks, and
//! everything else follows from where they sit:
//!
//! - [`figure`]: the body as clothing sees it, from the body area's `body:Measurements`: surface
//!   positions and girths at landmark levels, front, back and side;
//! - [`kind`]: garments, fabrics, laundry furniture and the state of a garment, as data;
//! - [`fit`]: the one operation that places every garment and yields every case (off the shoulder,
//!   tied round the waist, riding up, slipping, spilling, gaping, bursting, empty cups, under a belly);
//! - [`look`]: what shows, and what a viewer sees from where they are; [`perceive`]: that as a first-person
//!   view, as the body area's cover, and the clothes people know they have at home;
//! - [`wear`]: refitting people when anything changes, and the signals that come of it;
//! - [`act`]: dressing, undressing, adjusting, looking; [`jewelry`]: jewelry in piercings and round fingers,
//!   neck, wrists and ankles, getting pierced, piercings healing and closing;
//! - [`care`]: dirt, wetness, wear, damage and laundry; [`warmth`]: insulation and felt warmth;
//! - [`norms`]: dress codes and exposure costs, with hooks for social norms; [`posture`]: how actions hold
//!   the body; [`routine`]: what NPCs do about clothes; [`wardrobe`]: the clothes people start with.
//!
//! Resolution: a population tracks no clothes. A person refined from one is dressed from a stream keyed by
//! their place in the population, so the same person gets the same clothes and the distribution is the
//! same at any resolution; their clothes are forgotten when they are coarsened.
//!
//! Other areas meet clothing at [`wear::ExposureChanged`] and [`wear::Seen`] (mind: noticing,
//! embarrassment, memory; social: norms, staring, attraction), [`norms::add_judge`] and
//! [`norms::exposure_cost`] (social and society norms), [`norms::attraction_term`] (social attraction,
//! adults only), [`posture::set`] (any area's actions), [`care::wet_through`] and [`care::soil`] (weather,
//! food spills), [`warmth::clo`] and [`warmth::ambient_c`] (the body's thermoregulation). Body fluids
//! arrive from the body area's `Soiled` signal; measurement changes from `MeasurementsChanged`; worn clothes
//! add to the wearer's smell through `basics::add_odor_source` ([`care::odor`]).

pub mod act;
pub mod care;
pub mod figure;
pub mod fit;
pub mod jewelry;
pub mod kind;
pub mod look;
pub mod norms;
pub mod perceive;
pub mod posture;
pub mod routine;
pub mod wardrobe;
pub mod warmth;
pub mod wear;

use flecs_ecs::prelude::*;
use kind::*;
use serde::{Deserialize, Serialize};
use worldsim_base::agency::{
    self, ActionCompleted, ActionFailed, ActionInterrupted, ActionStarted,
};
use worldsim_base::builtin::Moved;
use worldsim_base::{Appeared, carry, invariant, life};
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim};

/// On a person wearing something made for sex. Guarded by the minor/adult invariant.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct InErotic;

/// Set once the clothing data is indexed; people appearing before that are dressed then.
struct Ready;

fn inherit<T: ComponentId>(sim: &Sim) {
    sim.world
        .component::<T>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
}

fn appeared(sim: &mut Sim, who: Ent) {
    if sim.try_res::<Ready>().is_none() || !life::is_person(sim, who) {
        return;
    }
    wardrobe::generate(sim, who);
    wear::refit(sim, who, wear::Cause::Themselves);
}

/// Keeps [`InErotic`] in step with what `who` wears.
pub(crate) fn mark_erotic(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) {
        return;
    }
    let any = wear::worn(sim, who)
        .into_iter()
        .any(|g| wear::garment(sim, g).is_some_and(|k| k.erotic));
    let v = who.view(&sim.world);
    if any {
        v.add(InErotic::id());
    } else {
        v.remove(InErotic::id());
    }
}

pub struct ClothingMod;

impl Mod for ClothingMod {
    fn id(&self) -> &str {
        "clothing"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<Fabric>("clothing:Fabric")?;
        sim.component::<Garment>("clothing:Garment")?;
        sim.component::<For>("clothing:For")?;
        sim.component::<Tube>("clothing:Tube")?;
        sim.component::<Legs>("clothing:Legs")?;
        sim.component::<LegTube>("clothing:LegTube")?;
        sim.component::<Shoulders>("clothing:Shoulders")?;
        sim.component::<Sleeves>("clothing:Sleeves")?;
        sim.component::<Cups>("clothing:Cups")?;
        sim.component::<Shapes>("clothing:Shapes")?;
        sim.component::<Closure>("clothing:Closure")?;
        sim.component::<Openings>("clothing:Openings")?;
        sim.component::<Covers>("clothing:Covers")?;
        sim.component::<Hood>("clothing:Hood")?;
        sim.component::<Jewelry>("clothing:Jewelry")?;
        sim.component::<Palette>("clothing:Palette")?;
        sim.component::<SizeReference>("clothing:SizeReference")?;
        sim.component::<Modesty>("clothing:Modesty")?;
        sim.component::<Outfit>("clothing:Outfit")?;
        sim.component::<Washer>("clothing:Washer")?;
        sim.component::<Dryer>("clothing:Dryer")?;
        sim.component::<Ambient>("clothing:Ambient")?;
        sim.component::<DressCode>("clothing:DressCode")?;
        sim.tag::<Wardrobe>("clothing:Wardrobe")?;
        sim.tag::<Hamper>("clothing:Hamper")?;
        sim.tag::<Rack>("clothing:Rack")?;
        sim.tag::<Basin>("clothing:Basin")?;
        sim.tag::<SewingKit>("clothing:SewingKit")?;
        sim.tag::<Generated>("clothing:Generated")?;
        sim.tag::<InErotic>("clothing:InErotic")?;
        sim.component::<Sized>("clothing:Sized")?;
        sim.component::<Look>("clothing:Look")?;
        sim.component::<Care>("clothing:Care")?;
        sim.component::<Worn>("clothing:Worn")?;
        sim.component::<Owner>("clothing:Owner")?;
        sim.component::<Closet>("clothing:Closet")?;
        sim.component::<Cycle>("clothing:Cycle")?;
        sim.component::<Piercings>("clothing:Piercings")?;
        sim.component::<WornJewelry>("clothing:WornJewelry")?;
        sim.component::<wear::Fit>("clothing:Fit")?;
        sim.component::<look::Appearance>("clothing:Appearance")?;
        sim.component::<wear::Glances>("clothing:Glances")?;

        inherit::<Fabric>(sim);
        inherit::<Garment>(sim);
        inherit::<For>(sim);
        inherit::<Tube>(sim);
        inherit::<Legs>(sim);
        inherit::<LegTube>(sim);
        inherit::<Shoulders>(sim);
        inherit::<Sleeves>(sim);
        inherit::<Cups>(sim);
        inherit::<Shapes>(sim);
        inherit::<Closure>(sim);
        inherit::<Openings>(sim);
        inherit::<Covers>(sim);
        inherit::<Hood>(sim);
        inherit::<Jewelry>(sim);
        inherit::<Palette>(sim);
        inherit::<Washer>(sim);
        inherit::<Dryer>(sim);

        let guarded = sim.id("clothing:InErotic");
        invariant::guard_component(sim, guarded);

        sim.observable::<wear::ExposureChanged>("clothing:ExposureChanged")?;
        sim.observable::<wear::Seen>("clothing:Seen")?;
        sim.observable::<wear::Mishap>("clothing:Mishap")?;

        let drift = sim.on_event("clothing:drift", |sim, ev| {
            wear::on_drift(sim, ev.subject, ev.id)
        })?;
        sim.insert_res(wear::DriftKind(drift));

        posture::register(sim);
        norms::register(sim);
        warmth::register(sim)?;
        care::register(sim)?;
        act::register(sim)?;
        jewelry::register(sim)?;
        routine::register(sim)?;
        wardrobe::register(sim);
        perceive::register(sim)?;

        sim.subscribe::<Appeared>(|sim, a| appeared(sim, a.who));
        // What is worn is on the body, not carried.
        carry::add_placement(sim, |sim, e| {
            let v = e.view(&sim.world);
            v.has(Worn::id()) || v.has(WornJewelry::id())
        });
        for (action, hands) in [
            ("clothing:put_on", 2.0),
            ("clothing:take_off", 2.0),
            ("clothing:change", 2.0),
            ("clothing:adjust", 1.0),
            ("clothing:pierce", 2.0),
            ("clothing:wash", 2.0),
            ("clothing:dry", 2.0),
            ("clothing:hand_wash", 2.0),
            ("clothing:mend", 2.0),
        ] {
            carry::set_hands(sim, action, hands);
        }
        sim.subscribe::<worldsim_body::measure::MeasurementsChanged>(|sim, m| {
            if wear::fit_of(sim, m.who).is_some() {
                wear::refit(sim, m.who, wear::Cause::Body);
            }
        });
        sim.subscribe::<ActionStarted>(|sim, s| wear::pose_changed(sim, s.actor));
        sim.subscribe::<ActionCompleted>(|sim, s| wear::pose_changed(sim, s.actor));
        sim.subscribe::<ActionInterrupted>(|sim, s| wear::pose_changed(sim, s.actor));
        sim.subscribe::<ActionFailed>(|sim, s| wear::pose_changed(sim, s.actor));
        sim.subscribe::<Moved>(|sim, m| {
            for g in wear::worn(sim, m.who) {
                care::update_rates(sim, g);
            }
            warmth::update(sim, m.who);
            wear::arrived(sim, m.who);
        });
        sim.subscribe::<act::Dressed>(|sim, d| {
            mark_erotic(sim, d.who);
            worldsim_body::refresh(sim, d.who);
        });

        // A hem too narrow to stride in shortens the step.
        agency::add_pace(sim, |sim, actor, req| {
            if req.kind() != "base:go" {
                return 1.0;
            }
            let narrow = wear::fit_of(sim, actor)
                .is_some_and(|f| f.placed.iter().any(|p| p.has(fit::Flag::Restricts)));
            if narrow { 1.25 } else { 1.0 }
        });

        sim.on_ready(|sim| {
            wear::build_plans(sim);
            wardrobe::ready(sim);
            sim.insert_res(Ready);
            Ok(())
        });
        sim.on_new_world(|sim| {
            let mut people = Vec::new();
            sim.world
                .query::<()>()
                .with(life::Person::id())
                .build()
                .each_entity(|e, _| people.push(Ent::from(e)));
            for p in people {
                appeared(sim, p);
            }
            Ok(())
        });
        Ok(())
    }
}
