//! What garments, fabrics and clothing furniture are, as data; and the state of a garment instance.
//!
//! A garment kind is a prefab carrying several components, so that a variant inherits most of them and
//! overrides one (a longer hem, an elastic neckline, a smaller cup):
//!
//! - [`Garment`]: how it hangs (from the shoulders, the chest, the waist), its layer, its role in a
//!   wardrobe, the body plan its sizes are cut for, warmth and dressing time;
//! - [`Tube`]: the part around the trunk, given as circumferences at landmark levels of the reference body
//!   and where its top edge and hem sit on that body. A garment's own lengths come from those, so the same
//!   garment on a different body (a pregnant one) lands at different landmarks;
//! - [`Legs`], [`Sleeves`], [`Shoulders`], [`Cups`], [`Closure`], [`Openings`], [`LegTube`], [`Covers`],
//!   [`Hood`] for the rest;
//! - [`Shapes`]: what it does to the figure one sees (padding, push-up, shapewear);
//! - its fabric is the material it is `base:MadeOf`, carrying [`Fabric`].
//!
//! An instance carries its size relative to the kind ([`Sized`]), its colour ([`Look`]), its condition
//! ([`Care`]) and, while worn, how it is worn ([`Worn`]).

use crate::figure::{Chain, Face, Lv};
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::quantity::Level;
use worldsim_body::measure::Measurements;
use worldsim_engine::{Ent, EventId, Time};

/// How far a fabric or an elastic band gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Stretch {
    #[default]
    None,
    Slight,
    Moderate,
    High,
    Extreme,
}

impl Stretch {
    /// The most it can be stretched, as a multiple of its relaxed size.
    pub fn max_ratio(self) -> f32 {
        match self {
            Stretch::None => 1.02,
            Stretch::Slight => 1.08,
            Stretch::Moderate => 1.25,
            Stretch::High => 1.6,
            Stretch::Extreme => 2.2,
        }
    }
    pub fn less(self) -> Stretch {
        match self {
            Stretch::None | Stretch::Slight => Stretch::None,
            Stretch::Moderate => Stretch::Slight,
            Stretch::High => Stretch::Moderate,
            Stretch::Extreme => Stretch::High,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Poor,
    #[default]
    Fair,
    Good,
    Excellent,
}

/// How much shows through a fabric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Opacity {
    /// Skin and what is on it show through.
    Sheer,
    /// Outlines show close up: nipples, the lines of underwear.
    Thin,
    #[default]
    Opaque,
    Dense,
}

impl Opacity {
    pub fn lower(self, steps: u8) -> Opacity {
        let v = (self as u8).saturating_sub(steps);
        match v {
            0 => Opacity::Sheer,
            1 => Opacity::Thin,
            2 => Opacity::Opaque,
            _ => Opacity::Dense,
        }
    }
}

/// On fabric materials.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Fabric {
    /// Across the fabric, which is how a garment goes around a body.
    pub stretch: Stretch,
    /// Along the garment; knits give a step less lengthwise unless stated.
    #[serde(default)]
    pub stretch_length: Option<Stretch>,
    /// How well it springs back. Poor recovery stretches out for good under sustained strain.
    #[serde(default)]
    pub recovery: Grade,
    /// Coefficient of friction against skin.
    pub friction: f32,
    /// Grams per square metre.
    pub gsm: f32,
    pub opacity: Opacity,
    /// Goes see-through when wet (light cottons, thin synthetics).
    #[serde(default)]
    pub wets_sheer: bool,
    /// Hours to dry when spread out at 20 °C.
    pub dry_hours: f32,
    /// Resistance to tearing and to seams giving way.
    #[serde(default)]
    pub strength: Grade,
    /// Wear added by one wash, as a fraction of its life.
    pub wear_per_wash: f32,
    /// Shrinkage in a hot wash or a tumble dryer, as a fraction.
    #[serde(default)]
    pub shrink_hot: f32,
    /// 0 (smooth) to 1 (scratchy) against skin.
    #[serde(default)]
    pub itch: f32,
}

impl Fabric {
    pub fn length_stretch(&self) -> Stretch {
        self.stretch_length.unwrap_or(self.stretch.less())
    }
    /// Lengthwise shortening per unit of widthwise strain: knits narrow and shorten as they widen.
    pub fn poisson(&self) -> f32 {
        match self.stretch {
            Stretch::None => 0.0,
            Stretch::Slight => 0.15,
            Stretch::Moderate => 0.3,
            Stretch::High | Stretch::Extreme => 0.4,
        }
    }
    /// How thick it is, mm, estimated from its weight: about 1 mm per 150 g/m², and never under 0.5 mm.
    pub fn thickness_mm(&self) -> f32 {
        (self.gsm / 150.0).max(0.5)
    }
}

/// What a garment hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Hang {
    /// Shoulders or shoulder straps: tops, dresses, bras, coats.
    #[default]
    Shoulders,
    /// A halter round the neck.
    Neck,
    /// Its own grip around the chest: strapless tops, bandeaus, tube dresses.
    Chest,
    /// A waistband: skirts, trousers, underpants, tights.
    Waist,
    /// Its own grip around a leg: stockings, socks.
    Leg,
    Head,
    Feet,
    Hands,
    /// Round the neck without hanging anything from it: scarves, necklaces.
    Throat,
}

/// What a garment is for, as a wardrobe and a person's routines see it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Bra,
    Underpants,
    Undershirt,
    #[default]
    Top,
    Bottom,
    Dress,
    /// One piece over trunk and crotch: bodysuits, swimsuits, onesies.
    Body,
    Outer,
    Sleepwear,
    Legwear,
    Footwear,
    Headwear,
    Handwear,
    Neckwear,
    Nappy,
}

/// How a garment goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PutOn {
    /// Over the head, through the neckline.
    #[default]
    OverHead,
    /// Stepped into and pulled up over the hips.
    StepIn,
    /// Either way.
    Either,
    /// Opened fully and wrapped or buttoned round (shirts, jackets, wrap dresses, bras).
    Wrap,
    /// Pulled onto a foot, hand or head.
    Onto,
}

/// On garment kinds.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Garment {
    pub hang: Hang,
    /// 1 next to the skin to 5 outermost. Decides what is over what.
    pub layer: u8,
    pub role: Role,
    /// The body plan whose `clothing:SizeReference` its measurements are cut for.
    pub fits: Ent,
    /// Insulation in clo (ISO 9920 garment values).
    pub clo: f32,
    /// Seconds to put on oneself.
    pub dress_s: f32,
    #[serde(default)]
    pub put_on: PutOn,
    /// Made for sex (crotchless, open-cup). Never worn by or put on a minor.
    #[serde(default)]
    pub erotic: bool,
    /// Cut for a pregnant belly.
    #[serde(default)]
    pub maternity: bool,
}

/// Occasions a garment is specifically for (sleep, swimming, sport, school uniform). Garments without it
/// are for ordinary days.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct For {
    pub occasions: Vec<Occasion>,
}

/// A circumference at a landmark of the reference body.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ring {
    pub at: Lv,
    /// Below the landmark, mm.
    #[serde(default)]
    pub off: f32,
    pub circ: f32,
    /// An elastic band here, which gives more than the fabric.
    #[serde(default)]
    pub band: Option<Stretch>,
}

/// The part of a garment around the trunk, with where it sits on its reference body.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Tube {
    /// The level its top edge is at on the reference body: `neck` for most tops, `breast_top` for a
    /// strapless top, `waist` or `high_hip` for bottoms.
    pub top: Lv,
    /// How far below that level the top edge sits in front (a scoop or V neck), mm.
    #[serde(default)]
    pub drop: f32,
    #[serde(default)]
    pub back_drop: f32,
    /// At the sides: how far below the top of the shoulder a strapless or off-shoulder edge sits.
    #[serde(default)]
    pub side_drop: f32,
    /// Circumference of the top edge (neckline, bandeau top, waistband).
    pub top_circ: f32,
    #[serde(default)]
    pub top_band: Option<Stretch>,
    /// Circumferences in between, top to bottom.
    #[serde(default)]
    pub rings: Vec<Ring>,
    /// Where the hem is on the reference body.
    pub hem: Lv,
    #[serde(default)]
    pub hem_off: f32,
    /// A back hem longer (positive) or shorter than the front, mm.
    #[serde(default)]
    pub back_hem_extra: f32,
    pub hem_circ: f32,
    #[serde(default)]
    pub hem_band: Option<Stretch>,
}

/// Legs of trousers, shorts, tights, bodysuits and underpants. The tube ends at the crotch and each leg
/// goes on from there.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Legs {
    /// Crotch to hem, mm on the reference body. 0 for leg openings at the crotch.
    pub inseam: f32,
    /// Around the leg at the top of the thigh.
    pub thigh: f32,
    /// Around the leg opening at the hem.
    pub hem: f32,
    #[serde(default)]
    pub hem_band: Option<Stretch>,
    /// How high the leg opening is cut at the side above the crotch (high-cut swimsuits, briefs), mm.
    #[serde(default)]
    pub cut: f32,
}

/// A leg-only garment held by its own top: stockings, socks.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LegTube {
    pub top: Lv,
    #[serde(default)]
    pub top_off: f32,
    pub top_circ: f32,
    #[serde(default)]
    pub band: Option<Stretch>,
    /// Silicone grip on the band.
    #[serde(default)]
    pub grip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Straps {
    /// Full shoulders (a T-shirt) or wide straps (a tank top).
    #[default]
    Wide,
    Thin,
    Halter,
    /// Strapless: held by its own grip.
    None,
}

/// How a shoulder-hung garment sits on the shoulders and opens round the arm.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Shoulders {
    pub straps: Straps,
    /// How far the armhole goes below the armpit, mm.
    #[serde(default)]
    pub armhole_drop: f32,
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sleeves {
    /// From the shoulder point, mm on the reference body.
    pub len: f32,
    pub bicep: f32,
    pub cuff: f32,
    #[serde(default)]
    pub cuff_band: Option<Stretch>,
}

/// How a garment changes the shape it is worn over as anyone sees it, the wearer in a mirror included: padding
/// or a push-up bra adds to the bust, a minimiser takes from it, shapewear pulls the waist in.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Shapes {
    /// Cup sizes the bust looks bigger (negative: smaller).
    #[serde(default)]
    pub bust_cups: f32,
    /// How far it lifts the breasts and pushes them together, 0 to 1.
    #[serde(default)]
    pub lift: f32,
    /// How much smaller round the waist it makes one look, mm.
    #[serde(default)]
    pub waist_mm: f32,
}

/// Cups over the breasts.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Cups {
    /// Volume each cup holds, ml.
    pub ml: f32,
    /// Moulded or structured: keeps its shape when not filled.
    #[serde(default)]
    pub rigid: bool,
    #[serde(default)]
    pub wire: bool,
    /// Where the cup's top edge is relative to the nipple: mm above it (negative: below, a shelf).
    pub top: f32,
    /// An opening over the areola and nipple.
    #[serde(default)]
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fastener {
    #[default]
    Buttons,
    Zip,
    Hooks,
    Snaps,
    Tie,
}

/// A fastening along part of a garment.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Closure {
    pub kind: Fastener,
    pub chain: Chain,
    pub from: Lv,
    pub to: Lv,
    /// Opens the garment all the way (a shirt, a jacket, a bra band, a wrap dress).
    #[serde(default)]
    pub full: bool,
}

/// A part of a face the garment leaves open by design.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Cut {
    pub faces: Vec<Face>,
    pub from: Lv,
    #[serde(default)]
    pub from_off: f32,
    pub to: Lv,
    #[serde(default)]
    pub to_off: f32,
}

/// Cut-outs, backless backs, crotchless gaps.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Openings {
    pub cuts: Vec<Cut>,
}

/// Things that cover named spots and nothing else: shoes, hats, gloves, scarves.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Covers {
    pub spots: Vec<String>,
    /// The opening it goes on through (a hat's band, a glove's wrist, a shoe's mouth), mm; 0 for none.
    #[serde(default)]
    pub circ: f32,
    #[serde(default)]
    pub band: Option<Stretch>,
}

/// A hood that can be raised over the head.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Hood {
    pub clo: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum JewelryKind {
    /// Through a piercing: a stud.
    #[default]
    Stud,
    /// Through a piercing: a hoop or captive ring.
    Ring,
    /// Through a piercing: a bar.
    Barbell,
    /// Round a finger: a ring. `inner_mm` is its inner circumference.
    Band,
    /// Clasped round the neck, a wrist or an ankle. `inner_mm` is its length.
    Chain,
    /// Rigid round a wrist, slid over the hand. `inner_mm` is its inner circumference.
    Bangle,
}

impl JewelryKind {
    /// Whether it goes through a piercing.
    pub fn pierces(self) -> bool {
        matches!(
            self,
            JewelryKind::Stud | JewelryKind::Ring | JewelryKind::Barbell
        )
    }
}

/// Jewelry: through a piercing, or round a finger, the neck, a wrist or an ankle.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Jewelry {
    pub kind: JewelryKind,
    /// How much it can pass through besides the body: bar length beyond the piercing, mm.
    #[serde(default)]
    pub reach_mm: f32,
    /// Features it is made for: piercings (`ears`, `navel`, `nipple`), or where it goes round (`ring_finger`,
    /// `throat`, `wrist`, `ankle`); any of a kind's features for bands (`thumb`…`little_finger`).
    #[serde(default)]
    pub features: Vec<String>,
    /// Inner circumference (bands, bangles) or length (chains) of the reference size, mm; instances scale it
    /// by `clothing:Sized.girth`.
    #[serde(default)]
    pub inner_mm: f32,
}

/// Colours a kind comes in. Display only, apart from whether a colour is light (light thin fabric
/// shows more through it).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Palette {
    pub colors: Vec<Hue>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Hue {
    pub name: String,
    #[serde(default)]
    pub light: bool,
}

/// The measurements a body plan's garments are cut for: the reference size every garment kind's numbers
/// describe. On body plan prefabs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(transparent)]
pub struct SizeReference(pub Measurements);

// ----- instance state ---------------------------------------------------------------------------------

/// A garment's size relative to its kind: multipliers on its circumferences, lengths and cups. Absent
/// means the reference size.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Sized {
    pub girth: f32,
    pub length: f32,
    #[serde(default = "one")]
    pub cup: f32,
}

fn one() -> f32 {
    1.0
}

impl Default for Sized {
    fn default() -> Self {
        Sized {
            girth: 1.0,
            length: 1.0,
            cup: 1.0,
        }
    }
}

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Look {
    pub color: String,
    #[serde(default)]
    pub light: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DamageKind {
    /// Worn through.
    #[default]
    Spot,
    /// Torn by force.
    Tear,
    /// A seam or zip that gave way under tension.
    Burst,
    /// A button torn off.
    Button,
    /// Left by something spilled or bled; washes out with luck.
    Stain,
    /// Where a piercing went through.
    Pinhole,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Damage {
    pub kind: DamageKind,
    pub face: Face,
    pub at: Lv,
    pub size_mm: f32,
    /// What a stain is of.
    #[serde(default)]
    pub what: String,
}

/// A garment's condition.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Care {
    /// 0 (clean) to 1 (filthy).
    pub dirt: Level,
    /// 0 (dry) to 1 (soaked).
    pub wet: Level,
    /// Fraction of its life used up.
    pub wear: f32,
    /// Permanent stretch, as a fraction of its circumferences.
    pub set: f32,
    /// Spread out to dry rather than in a heap.
    #[serde(default)]
    pub spread: bool,
    #[serde(default)]
    pub damage: Vec<Damage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Worn as made.
    #[default]
    Normal,
    /// Sleeves knotted round the waist, the body hanging behind (or in front).
    Waist,
    WaistFront,
    /// Draped over the shoulders, sleeves knotted in front.
    Draped,
}

/// Where a shoulder-hung garment's upper edge is on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Seat {
    #[default]
    On,
    /// Off the shoulder, on the upper arm.
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fasten {
    #[default]
    Closed,
    Open,
    /// Undone from the top down to this level.
    Down(Lv),
}

/// How a garment is being worn. The garment is `(base:In, wearer)`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Worn {
    pub by: Ent,
    pub mode: Mode,
    pub seat: [Seat; 2],
    /// How far the wearer has pulled the hem down (positive) or up beyond where it hangs, mm.
    pub pull: f32,
    /// The chest part pulled down below the breasts.
    pub under_breasts: bool,
    pub fastened: Fasten,
    /// Whether its hood is raised.
    #[serde(default)]
    pub hood_up: bool,
    /// How far its loose edge has crept by itself (positive: down), mm.
    pub drift: Level,
    #[serde(default)]
    pub drift_event: EventId,
    /// Order it was put on in, among garments of the same layer.
    pub order: u32,
    /// The largest strain on it at the last fit, and since when, for permanent stretch.
    #[serde(default)]
    pub strain: f32,
    #[serde(with = "worldsim_base::calendar::serde_time", default)]
    pub strain_since: Time,
}

/// Whose clothes these are. A stand-in for ownership until an ownership area exists: wardrobes and
/// routines read it through [`crate::wardrobe::owner`].
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Owner {
    pub who: Ent,
}

/// Where a person keeps their clothes (none for people who carry only what they wear). Set when their
/// clothes are made.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Closet {
    pub wardrobe: Option<Ent>,
}

/// Clothes invented for a person when they appeared; forgotten when the person is folded back into a
/// population.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Generated;

/// Storage for clean clothes.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Wardrobe;

/// Where dirty clothes go.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Hamper;

/// A washing machine.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Washer {
    pub minutes: f32,
}

/// A tumble dryer.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Dryer {
    pub minutes: f32,
}

/// A drying rack or line.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Rack;

/// A sink or basin for washing by hand.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Basin;

/// Needle and thread.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct SewingKit;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Wash {
    Cold,
    #[default]
    Warm,
    Hot,
}

/// A machine running.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Cycle {
    /// `None` for drying.
    pub wash: Option<Wash>,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub ends: Time,
    pub event: EventId,
}

/// A place on a body: a part key of its plan (`left_breast`) and a feature of it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Spot {
    pub part: String,
    pub feature: String,
}

/// A piercing still healing, and when it will have healed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Healing {
    pub spot: Spot,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub healed_at: Time,
}

/// A piercing left empty, closing up unless something goes back in by `at`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Closing {
    pub spot: Spot,
    #[serde(with = "worldsim_base::calendar::serde_time")]
    pub at: Time,
    pub event: EventId,
}

/// A person's piercings.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Piercings {
    pub holes: Vec<Spot>,
    #[serde(default)]
    pub healing: Vec<Healing>,
    #[serde(default)]
    pub closing: Vec<Closing>,
}

/// Jewelry being worn: where (`at`), and the garments it passes through (piercings through clothing).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct WornJewelry {
    pub by: Ent,
    pub at: Spot,
    #[serde(default)]
    pub through: Vec<Ent>,
}

/// A needle and the things for piercing.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct PiercingNeedle;

/// Air temperature of a place, °C. Outdoors it swings over the day around `celsius`, warmest at 15:00.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Ambient {
    pub celsius: f32,
    #[serde(default)]
    pub swing: f32,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Occasion {
    #[default]
    Day,
    Work,
    School,
    Sleep,
    Swim,
    Sport,
    Formal,
    Lounge,
    /// For sex: adults only.
    Intimate,
}

/// What a place expects people to wear. `tolerance` is the highest modesty class of spot that may show
/// there without anyone minding; `occasion` is what people dress for there.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct DressCode {
    pub tolerance: u8,
    pub occasion: Occasion,
    /// Private: what shows matters only to those present, and a person alone minds nothing.
    #[serde(default)]
    pub private: bool,
}

/// Modesty classes of spots for a body plan: 0 (face, hands) to 5 (genitals). On body plan prefabs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Modesty {
    pub classes: std::collections::BTreeMap<String, u8>,
}

/// A way to dress for an occasion: one garment kind chosen from each slot's alternatives. On prefab defs.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Outfit {
    pub occasion: Occasion,
    pub plans: Vec<Ent>,
    #[serde(default)]
    pub min_age: f32,
    #[serde(default = "max_age")]
    pub max_age: f32,
    /// Air temperatures it suits, °C.
    #[serde(default = "warm_range")]
    pub celsius: (f32, f32),
    #[serde(default = "weight")]
    pub weight: f32,
    pub slots: Vec<Vec<Ent>>,
    /// Slots that may be left out, with the chance of leaving each out (no bra, no socks).
    #[serde(default)]
    pub optional: Vec<(usize, f32)>,
}

fn max_age() -> f32 {
    200.0
}
fn warm_range() -> (f32, f32) {
    (-40.0, 50.0)
}
fn weight() -> f32 {
    1.0
}
