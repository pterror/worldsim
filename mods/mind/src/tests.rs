use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{Base, decide, life};
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use crate::memory::{MAX_TRACES, flags};
use crate::past::{Chapter, ChapterSummary, TRANSITION};
use crate::state::{entity_key, minds, minds_mut, node_of};
use crate::{
    Cue, Dreamed, Emotion, Encoding, Feel, FrameKind, MindMod, NodeId, Recalled, Source, Statement,
};
use worldsim_body::BodyMod;
use worldsim_food::FoodMod;
use worldsim_needs::NeedsMod;
use worldsim_society::SocietyMod;

/// The mind with every mod it depends on, and the test fixture.
fn load() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = ["../base", "../needs", "../body", "../society", "../food", ".", "tests/fixture"]
        .iter()
        .map(|d| ModSource::read(&root.join(d)).unwrap())
        .collect();
    let mut sim = Sim::new();
    modhost::load(
        &mut sim,
        mods,
        &[&Base, &NeedsMod, &BodyMod, &SocietyMod, &FoodMod, &MindMod],
    )
    .unwrap();
    sim
}

fn world() -> Sim {
    let mut sim = load();
    let mut people = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| people.push(Ent::from(p)));
    for p in people {
        agency::interrupt(&mut sim, p);
        decide::set_external(&mut sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}")).unwrap()
}

fn traces_with_pred(sim: &Sim, who: Ent, pred: NodeId) -> Vec<crate::TraceId> {
    let m = minds(sim);
    m.people[&who]
        .traces()
        .filter(|(_, t)| {
            m.lex
                .statement_of(t.content)
                .is_some_and(|s| s.pred == pred)
        })
        .map(|(id, _)| id)
        .collect()
}

fn add(
    sim: &mut Sim,
    who: Ent,
    s: Statement,
    feel: Option<Feel>,
    extra: Vec<NodeId>,
) -> crate::TraceId {
    let content = crate::statement(sim, s).unwrap();
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = feel;
    enc.extra = extra;
    crate::add_trace(sim, who, enc).unwrap()
}

#[test]
fn people_arrive_with_a_lifetime() {
    let sim = world();
    let (ann, kid) = (e(&sim, "ann"), e(&sim, "kid"));
    for p in [ann, kid] {
        assert!(crate::has_mind(&sim, p));
        assert!(crate::personality(&sim, p).is_some());
        assert!(crate::wellbeing(&sim, p).is_some());
    }
    let m = minds(&sim);
    assert_eq!(
        m.people[&ann].chapters.len(),
        8,
        "66 years old: every chapter of life"
    );
    assert_eq!(m.people[&kid].chapters.len(), 2);
    assert!(
        m.people[&ann].graph.len() > 100,
        "densely linked: {}",
        m.people[&ann].graph.len()
    );
    assert!(m.people[&ann].graph.len() > m.people[&kid].graph.len());
    assert!(
        !m.people[&ann].cast.0.is_empty(),
        "people from the past exist in the mind"
    );

    let again = world();
    assert_eq!(
        crate::personality(&sim, ann),
        crate::personality(&again, e(&again, "ann"))
    );
    assert_eq!(
        crate::trace_count(&sim, ann),
        crate::trace_count(&again, e(&again, "ann"))
    );
}

fn chapter_of(sim: &Sim, who: Ent, index: usize) -> Ent {
    minds(sim).people[&who].chapters[index]
}

fn fine_weight(sim: &Sim, who: Ent, index: u8) -> (u32, u32) {
    minds(sim).people[&who]
        .traces()
        .filter(|(_, t)| t.has(flags::GENERATED) && t.chapter == index)
        .fold((0, 0), |(n, w), (_, t)| (n + 1, w + t.intensity as u32))
}

#[test]
fn chapters_refine_and_coarsen_conserving_events_and_weight() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let idx = (0..8)
        .find(|&i| {
            let ch = chapter_of(&sim, ann, i);
            ch.view(&sim.world)
                .try_cloned::<&ChapterSummary>()
                .is_some_and(|s| s.events >= 2)
        })
        .expect("a coarse chapter with events");
    let ch = chapter_of(&sim, ann, idx);
    let summary = ch.view(&sim.world).try_cloned::<&ChapterSummary>().unwrap();
    sim.refine(TRANSITION, ch).unwrap();
    assert_eq!(
        fine_weight(&sim, ann, idx as u8),
        (summary.events, summary.weight)
    );

    // Working through a memory lowers its weight; coarsening keeps what is left.
    let id = minds(&sim).people[&ann]
        .traces()
        .find(|(_, t)| t.has(flags::GENERATED) && t.chapter == idx as u8 && t.intensity > 20)
        .map(|(id, _)| id)
        .unwrap();
    minds_mut(&mut sim)
        .people
        .get_mut(&ann)
        .unwrap()
        .trace_mut(id)
        .unwrap()
        .intensity -= 10;
    sim.coarsen(TRANSITION, ch).unwrap();
    let after = ch.view(&sim.world).try_cloned::<&ChapterSummary>().unwrap();
    assert_eq!(after.events, summary.events);
    assert_eq!(after.weight, summary.weight - 10);
    assert_eq!(fine_weight(&sim, ann, idx as u8), (0, 0));
    sim.refine(TRANSITION, ch).unwrap();
    assert_eq!(
        fine_weight(&sim, ann, idx as u8),
        (after.events, after.weight)
    );
    let c = ch.view(&sim.world).try_cloned::<&Chapter>().unwrap();
    assert_eq!(c.person, ann);
}

#[test]
fn a_smell_reaches_grief_in_two_strong_steps() {
    let mut sim = world();
    let bob = e(&sim, "bob");
    let me = node_of(&mut sim, bob);
    let grandma = crate::concept(&mut sim, "t:grandma");
    let smell = crate::concept(&mut sim, "t:smell/her_cooking");
    let visited = crate::concept(&mut sim, "t:visited");
    let died = crate::concept(&mut sim, "t:died");
    let start = crate::memory::minutes(sim.now()) - 60 * 24 * 365 * 20;
    for i in 0..30 {
        let s = Statement::new(me, visited, grandma).at(start + i * 60 * 24 * 30, NodeId::NONE);
        add(
            &mut sim,
            bob,
            s,
            Some(Feel::new(Emotion::Affection, 0.4)),
            vec![smell],
        );
    }
    let death = Statement::new(grandma, died, NodeId::NONE);
    let death_trace = add(
        &mut sim,
        bob,
        death,
        Some(Feel::new(Emotion::Sadness, 0.9)),
        vec![],
    );
    crate::grieve(&mut sim, bob, grandma, 0.9);
    sim.advance(Until::Time(sim.now() + Duration::days(3)));

    let sadness = minds(&sim).feelings[Emotion::Sadness as usize];
    let via_smell =
        crate::activation_of(&sim, bob, sadness, &[Cue::new(smell, 1.0)], false);
    let unrelated = crate::concept(&mut sim, "t:traffic_cone");
    let via_other =
        crate::activation_of(&sim, bob, sadness, &[Cue::new(unrelated, 1.0)], false);
    assert!(via_smell > 0.03, "{via_smell}");
    assert!(via_smell > 10.0 * via_other.max(1e-6));

    let before = crate::wellbeing(&sim, bob).unwrap();
    let found = crate::probe(&sim, bob, &[Cue::new(smell, 1.0)], false, 8);
    assert!(found.iter().any(|r| r.trace == death_trace), "{found:?}");
    crate::recall(&mut sim, bob, &[Cue::new(smell, 1.0)], 3);
    let now = crate::memory::minutes(sim.now());
    let sad = minds(&sim).people[&bob]
        .affect
        .emotion(Emotion::Sadness, now);
    assert!(sad > 0.1, "a wave of grief: {sad}");
    assert!(crate::wellbeing(&sim, bob).unwrap().grief >= before.grief * 0.99);
}

#[test]
fn context_competes_for_attention() {
    let mut sim = world();
    let bob = e(&sim, "bob");
    let me = node_of(&mut sim, bob);
    let song = crate::concept(&mut sim, "t:our_song");
    let broke_up = crate::concept(&mut sim, "t:broke_up_with");
    let ex = crate::concept(&mut sim, "t:ex");
    let breakup = add(
        &mut sim,
        bob,
        Statement::new(me, broke_up, ex),
        Some(Feel::new(Emotion::Sadness, 0.8)),
        vec![song],
    );
    sim.advance(Until::Time(sim.now() + Duration::days(30)));
    let act = |sim: &Sim, cues: &[Cue]| {
        crate::probe(sim, bob, cues, false, 50)
            .into_iter()
            .find(|r| r.trace == breakup)
            .map(|r| r.activation)
            .unwrap_or(f64::NEG_INFINITY)
    };
    let alone = act(&sim, &[Cue::new(song, 1.0)]);
    let mut party = vec![Cue::new(song, 1.0)];
    for i in 0..12 {
        party.push(Cue::new(
            crate::concept(&mut sim, &format!("t:party/{i}")),
            1.0,
        ));
    }
    let crowded = act(&sim, &party);
    assert!(alone > crowded + 1.0, "alone {alone}, at a party {crowded}");
}

#[test]
fn perceiving_an_insult() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("base:speak")
            .target(ann)
            .param("act", "base:act/insult"),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::secs(10)));
    let insult = crate::concept(&mut sim, "base:act/insult");
    assert_eq!(traces_with_pred(&sim, ann, insult).len(), 1);
    assert_eq!(traces_with_pred(&sim, bob, insult).len(), 1);
    let w = crate::wellbeing(&sim, ann).unwrap();
    assert_eq!(w.feeling.as_deref(), Some("anger"));
    assert!(crate::liking(&sim, ann, bob) < 0.0);
}

#[test]
fn minors_never_hold_anything_sexual() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    // The body area refuses sexual acts with a minor present, so this is a flirt the kid overhears from
    // wherever it was said.
    sim.emit(worldsim_base::builtin::Uttered {
        speaker: ann,
        act: "base:act/flirt".into(),
        to: vec![bob],
        about: Vec::new(),
        params: serde_json::Value::Null,
        place: worldsim_base::space::place_of(&sim, ann),
        at: sim.now(),
    });
    let flirt = crate::concept(&mut sim, "base:act/flirt");
    assert!(crate::lexicon(&sim).is_sexual(flirt));
    assert_eq!(traces_with_pred(&sim, bob, flirt).len(), 1);
    assert!(traces_with_pred(&sim, kid, flirt).is_empty());

    let (a, b, k) = (
        node_of(&mut sim, ann),
        node_of(&mut sim, bob),
        node_of(&mut sim, kid),
    );
    let adult = crate::statement(&mut sim, Statement::new(a, flirt, b)).unwrap();
    assert!(crate::add_trace(&mut sim, kid, Encoding::new(adult, Source::LIVED)).is_err());
    assert!(crate::statement(&mut sim, Statement::new(a, flirt, k)).is_err());
    let invented = minds(&sim).people[&ann]
        .cast
        .0
        .first()
        .map(|(_, n)| *n)
        .unwrap();
    assert!(
        crate::statement(&mut sim, Statement::new(a, flirt, invented)).is_err(),
        "someone who exists only in a memory cannot be checked, so is refused"
    );
    assert_eq!(sim.res::<worldsim_base::invariant::Violations>().count(), 0);
}

#[test]
fn minds_survive_population_round_trip() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    sim.advance(Until::Time(sim.now()));
    let members = |sim: &Sim| {
        let mut out = Vec::new();
        sim.world
            .each_entity::<&worldsim_base::population::Member>(|e, m| {
                if m.population == pop {
                    out.push(Ent::from(e));
                }
            });
        out
    };
    let first = members(&sim);
    assert_eq!(first.len(), 8);
    let who = first[0];
    assert!(crate::has_mind(&sim, who));
    let key = entity_key(&sim, who);
    let p = crate::personality(&sim, who);
    let won = "t:won_the_lottery";
    crate::experience(
        &mut sim,
        who,
        won,
        &[],
        Some(Feel::new(Emotion::Joy, 0.9)),
        false,
    )
    .unwrap();
    let pred = crate::concept(&mut sim, won);

    sim.coarsen(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    assert!(members(&sim).is_empty());
    let archive = pop
        .view(&sim.world)
        .try_cloned::<&crate::archive::MindArchive>()
        .unwrap();
    assert!(
        archive
            .people
            .iter()
            .any(|a| a.key == key && !a.traces.is_empty())
    );

    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    let again = members(&sim)
        .into_iter()
        .find(|m| entity_key(&sim, *m) == key)
        .unwrap();
    assert_eq!(crate::personality(&sim, again), p);
    assert_eq!(traces_with_pred(&sim, again, pred).len(), 1);
}

#[test]
fn what_coarse_people_learn_is_in_their_minds_when_refined() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    let pop_state = pop
        .view(&sim.world)
        .try_cloned::<&worldsim_base::population::Population>()
        .unwrap();
    let c = &pop_state.cohorts[0];
    let key = crate::member_key(&sim, pop, c.plan, c.born_year, 0);
    let item = crate::cultural(
        &mut sim,
        crate::NewItem {
            kind: "mind:culture/slang".into(),
            form: "bussin".into(),
            key: Some(77),
            ..Default::default()
        },
    );
    let (before, _) = crate::prevalence(&sim, pop, item);
    assert!(!crate::knows_coarse(&sim, pop, key, c.born_year, item));
    assert!(crate::learn_coarse(&mut sim, pop, key, item, NodeId::NONE));
    assert!(!crate::learn_coarse(&mut sim, pop, key, item, NodeId::NONE), "known already");
    assert!(crate::knows_coarse(&sim, pop, key, c.born_year, item));
    assert_eq!(crate::prevalence(&sim, pop, item).0, before + 1);

    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    let mut holders = Vec::new();
    sim.world
        .each_entity::<&worldsim_base::population::Member>(|e, _| {
            if crate::holds(&sim, Ent::from(e), item).is_some() {
                holders.push(Ent::from(e));
            }
        });
    assert_eq!(holders.len(), 1);
    assert_eq!(entity_key(&sim, holders[0]), key);
    assert!(
        !crate::learn_coarse(&mut sim, pop, key, item, NodeId::NONE),
        "individuals learn in their own minds"
    );
}

#[test]
fn listeners_feel_an_interpreted_utterance_only_through_its_reading() {
    let felt = |interpreted: bool| {
        let mut sim = world();
        let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
        if interpreted {
            crate::add_speech_reader(&mut sim, |_, _| true);
        }
        let before = crate::wellbeing(&sim, bob).unwrap().mood;
        sim.emit(worldsim_base::builtin::Uttered {
            speaker: ann,
            act: "base:act/insult".into(),
            to: vec![bob],
            about: Vec::new(),
            params: serde_json::Value::Null,
            place: worldsim_base::space::place_of(&sim, ann),
            at: sim.now(),
        });
        crate::wellbeing(&sim, bob).unwrap().mood - before
    };
    assert!(felt(false) < -0.01, "at face value an insult hurts");
    assert!(felt(true).abs() < 1e-4, "read by another area, only that reading counts");
}

#[test]
fn dreams_and_nightmares() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let dreams: Rc<RefCell<Vec<Dreamed>>> = Default::default();
    let d = dreams.clone();
    sim.subscribe::<Dreamed>(move |_, x| d.borrow_mut().push(x.clone()));
    for _ in 0..3 {
        crate::experience(
            &mut sim,
            bob,
            "t:the_crash",
            &[],
            Some(Feel::new(Emotion::Fear, 0.95)),
            true,
        );
    }
    sim.advance(Until::Time(sim.now() + Duration::hours(2)));
    let mut bad = [0, 0];
    for (i, who) in [ann, bob].into_iter().enumerate() {
        for _ in 0..60 {
            crate::sleep::dream(&mut sim, who);
        }
        bad[i] = dreams
            .borrow()
            .iter()
            .filter(|x| x.who == who && x.nightmare)
            .count();
    }
    assert!(bad[1] > bad[0], "trauma brings nightmares: {bad:?}");
    let dreamt = dreams.borrow()[0].dream;
    let lex = crate::lexicon(&sim);
    let frame = lex.statement_of(dreamt).unwrap().frame;
    assert_eq!(lex.frame_of(frame).unwrap().kind, FrameKind::Dream);

    // A whole night: REM periods bring dreams, and the night's sleep consolidates.
    dreams.borrow_mut().clear();
    if let Some(mut n) = worldsim_needs::needs(&sim, ann) {
        n.fatigue.add(sim.now(), 1.0);
        ann.view(&sim.world).set(n);
    }
    let bed = e(&sim, "bed");
    // Woken in the night (a full bladder), she goes back to sleep.
    let morning = sim.now() + Duration::hours(9);
    while sim.now() < morning {
        if agency::doing(&sim, ann).is_none() {
            agency::act(&mut sim, ann, ActionRequest::new("needs:sleep").target(bed)).unwrap();
        }
        sim.advance(Until::Time((sim.now() + Duration::mins(10)).min(morning)));
    }
    // Her alarm goes.
    agency::interrupt(&mut sim, ann);
    let night: Vec<Dreamed> = dreams
        .borrow()
        .iter()
        .filter(|x| x.who == ann)
        .cloned()
        .collect();
    assert!(!night.is_empty());
    assert!(
        night.len() >= 3 || night.last().is_some_and(|d| d.nightmare),
        "a REM period every 90 minutes until morning or a nightmare: {night:?}"
    );
    assert!(minds(&sim).people[&ann].sleep.since.is_none());
}

#[test]
fn sadness_makes_people_cry() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    for _ in 0..6 {
        crate::feel(&mut sim, ann, Feel::new(Emotion::Sadness, 1.0));
    }
    let options = decide::options(&sim, ann);
    let cry = options
        .iter()
        .find(|r| r.action == "mind:cry")
        .expect("crying proposed");
    let wait = ActionRequest::new("base:wait").param("minutes", 30);
    assert!(decide::appraise(&sim, ann, cry) > decide::appraise(&sim, ann, &wait));
    agency::act(&mut sim, ann, cry.clone()).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(9)));
    let now = crate::memory::minutes(sim.now());
    assert!(
        minds(&sim).people[&ann]
            .affect
            .emotion(Emotion::Sadness, now)
            < 0.5
    );
}

#[test]
fn likes_come_from_taste_and_experience() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let cake = e(&sim, "cake1");
    let taste = crate::perceive::taste(&sim, ann, cake).unwrap();
    let before = crate::liking(&sim, ann, cake);
    let depression = minds(&sim).people[&ann].health.depression;
    let expected = if taste > 0.0 {
        0.6 * taste * (1.0 - 0.6 * depression)
    } else {
        0.6 * taste
    };
    assert!((before - expected).abs() < 0.05, "{before} vs {expected}");
    agency::act(&mut sim, ann, ActionRequest::new("needs:eat").target(cake)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(20)));
    let kind = sim.def("t:item/cake").unwrap();
    let kind_node = crate::state::find_node(&sim, kind).unwrap();
    let learned = minds(&sim).people[&ann].attitudes.get(kind_node).unwrap();
    if taste.abs() > 0.05 {
        assert_eq!(learned.value.signum() as f32, taste.signum());
    }
    assert!(learned.exposure >= 1);
}

#[test]
fn memory_stays_bounded() {
    let mut sim = world();
    let bob = e(&sim, "bob");
    for i in 0..3000 {
        crate::experience(
            &mut sim,
            bob,
            &format!("t:thing/{i}"),
            &[],
            Some(Feel::new(Emotion::Joy, (i % 7) as f32 / 10.0)),
            false,
        );
    }
    let m = &minds(&sim).people[&bob];
    assert!(m.trace_count() <= MAX_TRACES);
    assert!(m.graph.len() <= crate::memory::MAX_EDGES);
    assert!(m.heap_bytes() < 200_000, "{}", m.heap_bytes());
}

#[test]
fn cultural_prevalence_matches_refined_people() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    let item = crate::find_node(&sim, sim.def("mind:culture/lmao").unwrap()).unwrap();
    let (holders, total) = crate::prevalence(&sim, pop, item);
    assert_eq!(total, 8);
    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    let mut held = 0;
    sim.world
        .each_entity::<&worldsim_base::population::Member>(|e, _| {
            if crate::holds(&sim, Ent::from(e), item).is_some() {
                held += 1;
            }
        });
    assert_eq!(held, holders);
}

#[test]
fn fiction_belief_and_lies() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    let work = sim.def("mind:culture/harbor_lights").unwrap();
    let work = node_of(&mut sim, work);
    let fiction = crate::fiction_frame(&mut sim, work);
    let (nora, theo) = (
        sim.def("mind:character/nora_vale").unwrap(),
        sim.def("mind:character/theo_marsh").unwrap(),
    );
    let (nora, theo) = (node_of(&mut sim, nora), node_of(&mut sim, theo));
    let secret = crate::concept(&mut sim, "mind:rel/keeps_secret_from");
    let s = Statement::new(nora, secret, theo).in_frame(fiction);
    assert!(crate::lexicon(&sim).find_statement(&s).is_some());

    let me = node_of(&mut sim, bob);
    let has = crate::concept(&mut sim, "t:has_a_new_job");
    let claim = Statement::new(me, has, NodeId::NONE);
    let content = crate::statement(&mut sim, claim).unwrap();
    crate::told(&mut sim, ann, content, bob, 0.6).unwrap();
    assert!((crate::belief(&sim, ann, &claim).unwrap() - 0.6).abs() < 0.01);
    let mut denial = claim;
    denial.negated = true;
    let content = crate::statement(&mut sim, denial).unwrap();
    crate::told(&mut sim, ann, content, kid, 0.9).unwrap();
    assert!(crate::belief(&sim, ann, &claim).unwrap() < -0.85);
}

#[test]
fn places_bring_back_what_happened_there() {
    let mut sim = world();
    let bob = e(&sim, "bob");
    let park = e(&sim, "park");
    let recalled: Rc<RefCell<Vec<Recalled>>> = Default::default();
    let r = recalled.clone();
    sim.subscribe::<Recalled>(move |_, x| r.borrow_mut().push(x.clone()));
    let me = node_of(&mut sim, bob);
    let park_node = node_of(&mut sim, park);
    let attacked = crate::concept(&mut sim, "t:was_attacked");
    let when = crate::memory::minutes(sim.now());
    let s = Statement::new(me, attacked, NodeId::NONE).at(when, park_node);
    let content = crate::statement(&mut sim, s).unwrap();
    let mut enc = Encoding::new(content, Source::LIVED);
    enc.feel = Some(Feel::new(Emotion::Fear, 0.95));
    enc.flags = flags::TRAUMA;
    let trauma = crate::add_trace(&mut sim, bob, enc).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::days(2)));
    let activation = |sim: &Sim| {
        crate::probe(sim, bob, &[], true, 50)
            .into_iter()
            .find(|r| r.trace == trauma)
            .map(|r| r.activation)
            .unwrap_or(f64::NEG_INFINITY)
    };
    let at_home = activation(&sim);
    recalled.borrow_mut().clear();
    agency::act(&mut sim, bob, ActionRequest::new("base:go").target(park)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(5)));
    let at_park = activation(&sim);
    assert!(at_park > at_home + 1.0, "home {at_home}, park {at_park}");
    assert!(
        recalled
            .borrow()
            .iter()
            .any(|x| x.who == bob && x.involuntary),
        "arriving somewhere brings something back unbidden"
    );
    assert!(crate::wellbeing(&sim, bob).unwrap().trauma > 0.2);
}

#[test]
fn a_world_lives_for_days_and_folds_back() {
    let mut sim = load();
    let pop = e(&sim, "pop");
    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    let started = std::time::Instant::now();
    let out = sim.advance(Until::Time(sim.now() + Duration::days(3)));
    eprintln!(
        "3 days, {} events in {:?}, mind heap {} KiB",
        out.events,
        started.elapsed(),
        crate::memory_bytes(&sim) / 1024
    );
    for m in minds(&sim).people.values() {
        assert!(m.trace_count() <= MAX_TRACES);
    }
    sim.coarsen(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    sim.refine(worldsim_base::population::TRANSITION, pop)
        .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::days(1)));
    assert_eq!(sim.res::<worldsim_base::invariant::Violations>().count(), 0);
}
