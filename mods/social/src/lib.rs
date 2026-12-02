//! The social area: relationships, conversation, interpretation, wording, culture and media.
//!
//! - [`act`]: the act space. Every utterance is a structured act (force, key, cue strength, content
//!   composed from items, propositions in frames, qualities, expressions, cultural items, deeds, earlier
//!   utterances). The player and NPCs use the same acts through `base:speak`; nothing forbids saying
//!   anything.
//! - [`word`], [`voice`]: rule- and template-based wording in each speaker's own voice, with no language
//!   model.
//! - [`convo`], [`talk`]: conversations, owed replies, silence, accommodation, in-jokes being born.
//! - [`interpret`]: each listener's own reading, from cues, context, relationship, beliefs and what is on
//!   their mind (through the mind mod, [`mindlink`]); misunderstandings emerge from it. Social owns every
//!   speech act: base only carries utterances. Each listener's reading, and the moment itself for
//!   everyone who took part, is written into their mind.
//! - [`ties`]: relationships (familiarity, affection, trust, respect, attraction, banter, bonds),
//!   reputation and gossip.
//! - [`culture`], [`media`]: works with authored and generated content, characters, copies and devices,
//!   reading, watching, browsing and posting; private memes.
//! - [`behave`]: what NPCs choose to say and do, including what their feelings make them say;
//! - [`effects`]: what saying something does in other areas: propositions, consent and refusals drive the
//!   body's sexual interface, and acts about a home drive the society's households.
//! - [`coarse`]: social networks and information spread at coarse resolution, a stage of
//!   `base:population`.

pub mod acquaint;
pub mod act;
pub mod behave;
pub mod bonds;
pub mod coarse;
pub mod compose;
pub mod convo;
pub mod culture;
pub mod effects;
pub mod intent;
pub mod interpret;
pub mod media;
pub mod mindlink;
pub mod talk;
pub mod ties;
pub mod views;
pub mod voice;
pub mod word;

use worldsim_base::agency::{self, ActionStarted};
use worldsim_base::builtin::{self, Moved, Uttered};
use worldsim_base::population::TRANSITION;
use worldsim_base::{Appeared, Leaving, Problem, invariant, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::modhost::Mod;
use worldsim_engine::{Ent, Sim};

pub use worldsim_mind::{fnv, key_of};

/// Sets up a person's social state once the mind has set up theirs.
struct SetupKind(worldsim_engine::EventKind);

/// Settles the acquaintances of people who have just appeared.
struct SettleKind(worldsim_engine::EventKind);

fn setup(sim: &mut Sim, who: Ent) {
    if !sim.is_alive(who) || !life::is_person(sim, who) {
        return;
    }
    voice::ensure(sim, who);
    {
        let v = who.view(&sim.world);
        if !v.has(ties::Ties::id()) {
            v.set(ties::Ties::default());
        }
        if !v.has(culture::Media::id()) {
            v.set(culture::Media::default());
        }
    }
    let mut in_jokes = Vec::new();
    sim.world.each_entity::<&culture::InJoke>(|e, j| {
        if j.group.contains(&who) {
            in_jokes.push(Ent::from(e));
        }
    });
    for j in in_jokes {
        mindlink::learn_item(sim, who, j, None);
    }
}

/// Completes ties from data: sorted, and every bond seen from both sides.
fn settle_ties(sim: &mut Sim) {
    let mut people = Vec::new();
    sim.world
        .each_entity::<&ties::Ties>(|e, _| people.push(Ent::from(e)));
    for p in &people {
        if let Some(mut ts) = ties::ties(sim, *p) {
            ts.sort();
            // Ties written in data describe the relationship as the world starts.
            let now = sim.now();
            for t in ts.list.iter_mut().filter(|t| t.last.0 == 0) {
                t.last = now;
            }
            p.view(&sim.world).set(ts);
        }
    }
    for p in people {
        let Some(ts) = ties::ties(sim, p) else {
            continue;
        };
        for t in ts.list {
            if !sim.is_alive(t.other) {
                continue;
            }
            for b in &t.bonds {
                ties::bond(sim, p, t.other, *b);
            }
            let (f, met) = (t.familiarity, t.met);
            ties::with_tie(sim, t.other, p, |back| {
                back.familiarity = back.familiarity.max(f);
                if back.met.0 == 0 || back.met > met {
                    back.met = met;
                }
            });
        }
    }
}

pub struct SocialMod;

impl Mod for SocialMod {
    fn id(&self) -> &str {
        "social"
    }

    fn register(&self, sim: &mut Sim) -> anyhow::Result<()> {
        sim.component::<act::ActForce>("social:ActForce")?;
        sim.component::<act::HouseholdAct>("social:HouseholdAct")?;
        sim.component::<word::Predicate>("social:Predicate")?;
        sim.component::<word::Quality>("social:Quality")?;
        sim.component::<word::Noun>("social:Noun")?;

        sim.component::<word::Expression>("social:Expression")?;
        sim.component::<word::Phrasing>("social:Phrasing")?;
        sim.component::<word::Voice>("social:Voice")?;
        sim.component::<ties::Ties>("social:Ties")?;
        sim.component::<ties::Orientation>("social:Orientation")?;
        sim.component::<ties::Orientations>("social:Orientations")?;
        sim.relation::<ties::AttractedTo>("social:AttractedTo")?;
        sim.component::<convo::Conversation>("social:Conversation")?;
        sim.component::<interpret::Heard>("social:Heard")?;
        sim.component::<intent::Told>("social:Told")?;
        sim.component::<culture::Work>("social:Work")?;
        sim.component::<culture::Character>("social:Character")?;
        sim.component::<culture::CopyOf>("social:CopyOf")?;
        sim.component::<culture::Device>("social:Device")?;
        sim.component::<culture::PlotGrammar>("social:PlotGrammar")?;
        sim.component::<culture::InJoke>("social:InJoke")?;
        sim.component::<culture::Media>("social:Media")?;
        sim.component::<coarse::Fabric>("social:Fabric")?;
        sim.component::<coarse::FineLinks>("social:FineLinks")?;
        sim.component::<behave::Commitments>("social:Commitments")?;
        sim.component::<behave::Replied>("social:Replied")?;
        // Kind-level data shared by instances: act defs, device and copy kinds, body plans.
        sim.world
            .component::<act::ActForce>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
        sim.world
            .component::<culture::Device>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
        sim.world
            .component::<culture::CopyOf>()
            .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
        let attracted = sim.id("social:AttractedTo");
        invariant::guard_relation(sim, attracted);
        let advances = sim.component::<effects::Advances>("social:Advances")?;
        invariant::guard_component(sim, advances);

        sim.observable::<talk::Said>("social:Said")?;
        sim.observable::<interpret::Reading>("social:Read")?;
        sim.observable::<interpret::Misread>("social:Misread")?;
        sim.observable::<talk::Coined>("social:Coined")?;
        sim.observable::<convo::ConversationEnded>("social:ConversationEnded")?;

        sim.singleton("social:Seq", talk::Seq::default())?;
        sim.insert_res(ties::AttractionTerms::default());
        sim.singleton("social:DormantTies", coarse::DormantTies::default())?;
        sim.singleton("social:ItemNodes", mindlink::ItemNodes::default())?;

        let reply_due = sim.on_event("social:reply_due", |sim, ev| {
            talk::on_reply_due(sim, ev.subject, ev.arg, ev.id)
        })?;
        let conv_idle = sim.on_event("social:conv_idle", |sim, ev| {
            convo::on_idle_check(sim, ev.subject, ev.id)
        })?;
        sim.insert_res(talk::Kinds {
            reply_due,
            conv_idle,
        });
        let spread = sim.on_event("social:spread", |sim, ev| {
            coarse::on_spread(sim, ev.subject, ev.id)
        })?;
        sim.insert_res(coarse::SpreadKind(spread));
        let setup_kind = sim.on_event("social:setup", |sim, ev| setup(sim, ev.subject))?;
        sim.insert_res(SetupKind(setup_kind));
        let settle = sim.on_event("social:acquaint", |sim, _| acquaint::on_settle(sim))?;
        sim.insert_res(SettleKind(settle));
        sim.singleton("social:Arrived", acquaint::Arrived::default())?;

        builtin::add_speech_validator(sim, |sim, actor, req| {
            let def = req
                .params
                .get("act")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            act::parse(sim, actor, def, &req.targets, &req.refs, &req.params).map(|_| ())
        });
        agency::add_sexual_classifier(sim, |sim, actor, req| {
            req.kind() == "base:speak"
                && req
                    .params
                    .get("act")
                    .and_then(|v| v.as_str())
                    .and_then(|d| {
                        act::parse(sim, actor, d, &req.targets, &req.refs, &req.params).ok()
                    })
                    .is_some_and(|a| act::is_sexual(sim, &a))
        });

        sim.subscribe::<Uttered>(talk::on_uttered);
        sim.subscribe::<Moved>(|sim, m| talk::on_moved(sim, m.who, m.from));
        sim.subscribe::<Leaving>(|sim, l| talk::on_leaving(sim, l.who));
        sim.subscribe::<Appeared>(|sim, a| {
            if life::is_person(sim, a.who) {
                let kind = sim.res::<SetupKind>().0;
                sim.schedule(sim.now(), kind, a.who, 0);
                let settle = sim.res::<SettleKind>().0;
                acquaint::on_appeared(sim, a.who, settle);
            }
        });
        sim.subscribe::<ActionStarted>(|sim, s| behave::on_started(sim, s.actor, &s.request));
        sim.subscribe::<convo::ConversationEnded>(bonds::on_conversation_ended);

        compose::register(sim)?;
        media::register(sim)?;
        media::register_screen(sim);
        for (action, hands) in [
            ("social:read", 1.0),
            ("social:watch", 0.0),
            ("social:listen", 0.0),
            ("social:play", 1.0),
            ("social:browse", 1.0),
            ("social:post", 2.0),
        ] {
            worldsim_base::carry::set_hands(sim, action, hands);
        }
        behave::register(sim);
        views::register(sim);
        mindlink::provide_pasts(sim);
        worldsim_body::sex::add_interest(sim, ties::sexual_interest);
        ties::add_attraction_term(sim, worldsim_clothing::norms::attraction_term);
        ties::add_attraction_term(sim, |sim, _, seen| {
            worldsim_body::condition(sim, seen)
                .map(|c| -0.6 * c.odor)
                .unwrap_or(0.0)
        });
        sim.transition(TRANSITION, coarse::SocialStage)?;

        sim.on_new_world(|sim| {
            check_phrasings(sim);
            settle_ties(sim);
            acquaint::from_society(sim);
            culture::complete_all(sim);
            mindlink::load_works(sim);
            coarse::ensure_fabrics(sim);
            Ok(())
        });
        Ok(())
    }
}

/// Reports templates that do not parse, so a data mistake is seen at load rather than as missing words.
fn check_phrasings(sim: &mut Sim) {
    let mut bad = Vec::new();
    sim.world.each_entity::<&word::Phrasing>(|e, ph| {
        for f in &ph.forms {
            if let Err(err) = word::check_template(&f.t) {
                bad.push(format!(
                    "{}: {:?}: {err}",
                    sim.defs.name_of(Ent::from(e)).unwrap_or("?"),
                    f.t
                ));
            }
        }
    });
    for what in bad {
        sim.emit(Problem { what });
    }
}
