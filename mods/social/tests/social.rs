use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::{Base, decide, invariant, life};
use worldsim_body::BodyMod;
use worldsim_clothing::ClothingMod;
use worldsim_engine::flecs_ecs::prelude::*;
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_food::FoodMod;
use worldsim_mind::MindMod;
use worldsim_needs::NeedsMod;
use worldsim_social::act::{self, Compose, Force, Key, Prop, Tense, Term, Wh};
use worldsim_social::convo::{Conversation, Turn};
use worldsim_social::interpret::{self, Reading};
use worldsim_social::talk::Said;
use worldsim_social::ties::{self, Nudge, TieNamer};
use worldsim_social::word::{Case, Mood, Realiser, Voice};
use worldsim_social::{SocialMod, coarse, culture, mindlink};
use worldsim_society::SocietyMod;

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = [
        "../base",
        "../needs",
        "../body",
        "../clothing",
        "../society",
        "../food",
        "../mind",
        ".",
        "tests/fixture",
    ]
    .iter()
    .map(|d| ModSource::read(&root.join(d)).unwrap())
    .collect();
    let mut sim = Sim::new();
    modhost::load(
        &mut sim,
        mods,
        &[
            &Base,
            &NeedsMod,
            &BodyMod,
            &ClothingMod,
            &SocietyMod,
            &FoodMod,
            &MindMod,
            &SocialMod,
        ],
    )
    .unwrap();
    hold_everyone(&mut sim);
    sim
}

fn people(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(life::Person::id())
        .build()
        .each_entity(|p, _| out.push(Ent::from(p)));
    out
}

fn hold_everyone(sim: &mut Sim) {
    for p in people(sim) {
        agency::interrupt(sim, p);
        decide::set_external(sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}"))
        .unwrap_or_else(|| panic!("no def t:{id}"))
}

fn said_log(sim: &mut Sim) -> Rc<RefCell<Vec<Said>>> {
    let log: Rc<RefCell<Vec<Said>>> = Default::default();
    let l = log.clone();
    sim.subscribe::<Said>(move |_, s| l.borrow_mut().push(s.clone()));
    log
}

fn read_log(sim: &mut Sim) -> Rc<RefCell<Vec<Reading>>> {
    let log: Rc<RefCell<Vec<Reading>>> = Default::default();
    let l = log.clone();
    sim.subscribe::<Reading>(move |_, r| l.borrow_mut().push(r.clone()));
    log
}

fn run(sim: &mut Sim, secs: u64) {
    let t = sim.now() + Duration::secs(secs);
    sim.advance(Until::Time(t));
}

fn say(sim: &mut Sim, who: Ent, c: Compose) {
    agency::act(sim, who, c.request()).unwrap_or_else(|r| panic!("refused: {r}"));
    run(sim, 10);
}

fn plain_voice() -> Voice {
    Voice {
        formality: 0.5,
        verbosity: 0.0,
        ..Default::default()
    }
}

fn clause(sim: &Sim, c: &Compose, speaker: Ent, mood: Mood) -> String {
    let req = c.request();
    let def = req.params["act"].as_str().unwrap().to_string();
    let a = act::parse(sim, speaker, &def, &req.targets, &req.refs, &req.params).unwrap();
    let v = plain_voice();
    let mut r = Realiser {
        sim,
        act: &a,
        voice: &v,
        recent: &[],
        namer: &TieNamer,
        rng: worldsim_base::rng::Rng::new(1),
    };
    let p = a.prop.clone().unwrap();
    r.clause(&p, mood)
}

#[test]
fn propositions_are_worded_grammatically() {
    let sim = world();
    let (ann, bob, cat, park) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "cat"), e(&sim, "b"));
    let mut c = Compose::new("social:act/assert").to(cat);
    let b = c.r(bob);
    let p = c.r(park);
    let went = Prop::new("social:pred/go", b.clone(), Some(p.clone())).tense(Tense::Past);
    let c = c.prop(went.clone());
    assert_eq!(clause(&sim, &c, ann, Mood::Decl), "Bob went to the park");
    assert_eq!(
        clause(&sim, &c, ann, Mood::Question),
        "did Bob go to the park"
    );

    let mut q = Compose::new("social:act/ask").to(cat);
    let b = q.r(bob);
    let q = q.prop(Prop::new("social:pred/go", b, Some(Term::Gap(Wh::Where))).tense(Tense::Past));
    assert_eq!(clause(&sim, &q, ann, Mood::Question), "where did Bob go");

    let mut q = Compose::new("social:act/ask").to(cat);
    let p = q.r(park);
    let q = q.prop(Prop::new("social:pred/go", Term::Gap(Wh::Who), Some(p)).tense(Tense::Past));
    assert_eq!(
        clause(&sim, &q, ann, Mood::Question),
        "who went to the park"
    );

    let mut n = Compose::new("social:act/assert").to(cat);
    let b = n.r(bob);
    let p = n.r(park);
    let n = n.prop(Prop::new("social:pred/like", b, Some(p)).negated(true));
    assert_eq!(
        clause(&sim, &n, ann, Mood::Decl),
        "Bob doesn't like the park"
    );

    let mut s = Compose::new("social:act/assert").to(cat);
    let me = s.r(ann);
    let you = s.r(cat);
    let s = s.prop(Prop::new(
        "social:pred/think",
        me,
        Some(Term::Prop(Box::new(Prop::new(
            "social:pred/be",
            you,
            Some(Term::Lex("social:adj/smart".into())),
        )))),
    ));
    let text = clause(&sim, &s, ann, Mood::Decl);
    assert!(
        ["I think that you're smart", "I think you're smart"].contains(&text.as_str()),
        "{text}"
    );
}

#[test]
fn every_act_can_be_said_and_is_worded() {
    let mut sim = world();
    let (ann, bob, goose) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "goose"));
    let log = said_log(&mut sim);
    let lmao = sim.def("mind:culture/lmao").unwrap();
    let work = e(&sim, "novella");
    for f in Force::ALL {
        if f == Force::Proposition {
            continue;
        }
        let name = serde_json::to_value(f).unwrap();
        let mut c = Compose::new(&format!("social:act/{}", name.as_str().unwrap())).to(bob);
        match f {
            Force::Compliment | Force::Insult => c = c.quality("social:adj/funny"),
            Force::React | Force::Exclaim => c = c.expr(lmao),
            Force::Recommend | Force::Quote => c = c.item(work),
            Force::Request | Force::Propose | Force::Offer | Force::Promise => {
                let park = e(&sim, "b");
                c = c
                    .deed("base:go", &[park], serde_json::Value::Null)
                    .about(goose);
            }
            Force::Greet
            | Force::Farewell
            | Force::Backchannel
            | Force::Call
            | Force::Silence
            | Force::Accept
            | Force::Refuse
            | Force::Agree
            | Force::Disagree
            | Force::Thank
            | Force::Apologize
            | Force::Comfort => {}
            _ => {
                let g = c.r(goose);
                c = c.prop(Prop::new(
                    "social:pred/be",
                    g,
                    Some(Term::Lex("social:adj/weird".into())),
                ));
            }
        }
        say(&mut sim, ann, c);
    }
    let log = log.borrow();
    assert_eq!(log.len(), Force::ALL.len() - 1);
    for s in log.iter() {
        assert!(
            !s.text.is_empty() && !s.text.contains('{'),
            "{:?}: {:?}",
            s.force,
            s.text
        );
    }
}

#[test]
fn malformed_content_is_refused_but_anything_can_be_said() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let bad = ActionRequest::new("base:speak")
        .target(bob)
        .param("act", "social:act/assert")
        .param(
            "prop",
            serde_json::json!({"pred": "social:pred/go", "subj": {"ref": 3}}),
        );
    assert_eq!(
        agency::check(&sim, ann, &bad).unwrap_err().code,
        "social:bad_ref"
    );
    // A lie, a joke and an insult to a friend are all just acts.
    let mut c = Compose::new("social:act/assert").to(bob).deceive();
    let me = c.r(ann);
    let c = c.prop(Prop::new("social:pred/win", me, None).tense(Tense::Past));
    assert!(agency::check(&sim, ann, &c.request()).is_ok());
    let insult = Compose::new("social:act/insult")
        .to(bob)
        .quality("social:adj/stupid")
        .key(Key::Playful);
    say(&mut sim, ann, insult);
}

fn confession_conv(sim: &Sim, confessor: Ent, others: &[Ent]) -> (Conversation, act::Act) {
    let mut c = Compose::new("social:act/assert").confide().intensity(0.8);
    for o in others {
        c = c.to(*o);
    }
    let me = c.r(confessor);
    let c = c.prop(Prop::new("social:pred/get_fired", me, None).tense(Tense::Past));
    let req = c.request();
    let a = act::parse(
        sim,
        confessor,
        "social:act/assert",
        &req.targets,
        &req.refs,
        &req.params,
    )
    .unwrap();
    let mut members = vec![confessor];
    members.extend_from_slice(others);
    let conv = Conversation {
        place: e(sim, "a"),
        members,
        log: vec![Turn {
            id: 1,
            speaker: confessor,
            to: a.to.clone(),
            refs: a.refs.clone(),
            def: a.def.clone(),
            params: req.params.clone(),
            force: a.force,
            key: a.key,
            at: sim.now(),
            text: "I got fired".into(),
            stakes: interpret::stakes(sim, &a),
            heard: others.to_vec(),
            taken: Vec::new(),
        }],
        ..Default::default()
    };
    (conv, a)
}

fn lmao(sim: &Sim, from: Ent, to: Ent, cue: f32) -> act::Act {
    let x = sim.def("mind:culture/lmao").unwrap();
    let c = Compose::new("social:act/react")
        .to(to)
        .expr(x)
        .key(Key::Playful)
        .cue(cue)
        .intensity(0.8)
        .re(1, false);
    let req = c.request();
    let mut a = act::parse(
        sim,
        from,
        "social:act/react",
        &req.targets,
        &req.refs,
        &req.params,
    )
    .unwrap();
    a.at = sim.now();
    a
}

#[test]
fn the_same_lmao_reads_differently_for_different_listeners() {
    let mut sim = world();
    let (bob, cat) = (e(&sim, "bob"), e(&sim, "cat"));
    let lmao_ent = sim.def("mind:culture/lmao").unwrap();
    mindlink::learn_item(&mut sim, cat, lmao_ent, None);
    let (conv, _) = confession_conv(&sim, cat, &[bob]);
    let a = lmao(&sim, bob, cat, 0.3);
    let mean = |sim: &Sim| -> (f32, usize) {
        let mut total = 0.0;
        let mut mocking = 0;
        for id in 0..200 {
            let r = interpret::read(sim, &a, 100 + id, Some(&conv), cat);
            assert_eq!(r.target, Some(1));
            total += r.warmth;
            if r.key == Key::Mocking {
                mocking += 1;
            }
        }
        (total / 200.0, mocking)
    };
    let (stranger_warmth, stranger_mocking) = mean(&sim);
    ties::nudge(
        &mut sim,
        cat,
        bob,
        Nudge {
            familiarity: 0.9,
            affection: 0.8,
            trust: 0.6,
            banter: 0.95,
            ..Default::default()
        },
    );
    let (friend_warmth, friend_mocking) = mean(&sim);
    assert!(
        stranger_warmth < friend_warmth,
        "{stranger_warmth} vs {friend_warmth}"
    );
    assert!(
        stranger_mocking > friend_mocking,
        "{stranger_mocking} vs {friend_mocking}"
    );
    assert!(
        stranger_mocking > 20,
        "a stranger's laugh at a confession often reads as mockery"
    );
}

#[test]
fn laughing_at_a_joke_is_laughing_with() {
    let mut sim = world();
    let (ann, bob, cat) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "cat"));
    let lmao_ent = sim.def("mind:culture/lmao").unwrap();
    mindlink::learn_item(&mut sim, cat, lmao_ent, None);
    let joke = Compose::new("social:act/joke")
        .to(bob)
        .to(ann)
        .about(e(&sim, "goose"))
        .key(Key::Playful);
    let req = joke.request();
    let ja = act::parse(
        &sim,
        cat,
        "social:act/joke",
        &req.targets,
        &req.refs,
        &req.params,
    )
    .unwrap();
    let conv = Conversation {
        place: e(&sim, "a"),
        members: vec![ann, bob, cat],
        log: vec![Turn {
            id: 1,
            speaker: cat,
            to: ja.to.clone(),
            refs: ja.refs.clone(),
            def: ja.def.clone(),
            params: req.params.clone(),
            force: Force::Joke,
            key: Key::Playful,
            at: sim.now(),
            text: "imagine the goose running for mayor".into(),
            stakes: Vec::new(),
            heard: vec![ann, bob],
            taken: Vec::new(),
        }],
        ..Default::default()
    };
    let a = lmao(&sim, bob, cat, 0.3);
    let warm = (0..100)
        .map(|id| interpret::read(&sim, &a, 500 + id, Some(&conv), cat).warmth)
        .filter(|w| *w > 0.0)
        .count();
    assert!(warm > 80, "{warm} of 100 took it well");
}

#[test]
fn deadpan_sarcasm_from_a_stranger_is_taken_literally() {
    let mut sim = world();
    let (bob, cat) = (e(&sim, "bob"), e(&sim, "cat"));
    let mk = |sim: &Sim, cue: f32| {
        let c = Compose::new("social:act/compliment")
            .to(cat)
            .quality("social:adj/smart")
            .key(Key::Sarcastic)
            .cue(cue);
        let req = c.request();
        act::parse(
            sim,
            bob,
            "social:act/compliment",
            &req.targets,
            &req.refs,
            &req.params,
        )
        .unwrap()
    };
    let count = |sim: &Sim, a: &act::Act| {
        (0..200)
            .filter(|id| interpret::read(sim, a, 900 + id, None, cat).key == Key::Sarcastic)
            .count()
    };
    let deadpan = count(&sim, &mk(&sim, 0.05));
    ties::nudge(
        &mut sim,
        cat,
        bob,
        Nudge {
            familiarity: 0.95,
            ..Default::default()
        },
    );
    let marked = count(&sim, &mk(&sim, 0.95));
    assert!(deadpan < 60, "deadpan read as sarcasm {deadpan} of 200");
    assert!(marked > deadpan * 2, "{marked} vs {deadpan}");
}

#[test]
fn lies_are_believed_by_trust_and_gossip_moves_reputation() {
    let mut sim = world();
    let (ann, bob, cat, goose) = (
        e(&sim, "ann"),
        e(&sim, "bob"),
        e(&sim, "cat"),
        e(&sim, "goose"),
    );
    ties::nudge(
        &mut sim,
        cat,
        ann,
        Nudge {
            familiarity: 0.8,
            trust: 0.8,
            ..Default::default()
        },
    );
    ties::nudge(
        &mut sim,
        cat,
        bob,
        Nudge {
            familiarity: 0.4,
            respect: 0.5,
            ..Default::default()
        },
    );
    let before = ties::tie(&sim, cat, bob).unwrap();
    let mut c = Compose::new("social:act/assert").to(cat).deceive();
    let b = c.r(bob);
    let g = c.r(goose);
    let prop = Prop::new("social:pred/steal", b, Some(g)).tense(Tense::Past);
    let c = c.prop(prop.clone());
    let req = c.request();
    say(&mut sim, ann, c);
    let a = act::parse(
        &sim,
        ann,
        "social:act/assert",
        &req.targets,
        &req.refs,
        &req.params,
    )
    .unwrap();
    let belief = mindlink::belief(&sim, cat, &prop, &a).expect("Cat holds what she was told");
    assert!(belief > 0.3, "{belief}");
    let after = ties::tie(&sim, cat, bob).unwrap();
    assert!(
        after.respect < before.respect,
        "{} -> {}",
        before.respect,
        after.respect
    );
    // The liar knows what she claimed: it is not a belief of hers.
    assert!(mindlink::belief(&sim, ann, &prop, &a).is_none_or(|b| b <= 0.0));
}

#[test]
fn sexual_acts_never_involve_minors() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    let flirt = Compose::new("social:act/compliment")
        .to(kid)
        .quality("social:adj/cute")
        .key(Key::Flirty);
    assert_eq!(
        agency::check(&sim, ann, &flirt.request()).unwrap_err().code,
        "base:minor"
    );
    let mut about = Compose::new("social:act/assert").to(bob);
    let k = about.r(kid);
    let a = about.r(ann);
    let about = about.prop(Prop::new("social:pred/kiss", k, Some(a)));
    assert_eq!(
        agency::check(&sim, ann, &about.request()).unwrap_err().code,
        "base:minor"
    );
    assert!(!ties::may_be_attracted(&sim, ann, kid));
    assert!(!ties::may_be_attracted(&sim, kid, ann));
    ties::nudge(
        &mut sim,
        ann,
        kid,
        Nudge {
            attraction: 1.0,
            ..Default::default()
        },
    );
    assert_eq!(ties::attraction(&sim, ann, kid), 0.0);
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn silence_is_read_by_the_asker() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let reads = read_log(&mut sim);
    let mut q = Compose::new("social:act/ask").to(bob);
    let b = q.r(bob);
    let q = q.prop(Prop::new(
        "social:pred/be",
        b,
        Some(Term::Lex("social:adj/okay".into())),
    ));
    say(&mut sim, ann, q);
    run(&mut sim, 60);
    let silence: Vec<Reading> = reads
        .borrow()
        .iter()
        .filter(|r| r.force == Force::Silence && r.listener == ann)
        .cloned()
        .collect();
    assert_eq!(silence.len(), 1);
    assert!(silence[0].warmth < 0.0);
}

#[test]
fn an_answer_settles_the_question() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let reads = read_log(&mut sim);
    let log = said_log(&mut sim);
    let q = Compose::new("social:act/greet").to(bob);
    say(&mut sim, ann, q);
    let id = log.borrow()[0].id;
    say(
        &mut sim,
        bob,
        Compose::new("social:act/greet").to(ann).re(id, true),
    );
    run(&mut sim, 60);
    assert!(!reads.borrow().iter().any(|r| r.force == Force::Silence));
}

#[test]
fn reading_a_book_leaves_it_in_mind() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let copy = e(&sim, "novella_copy");
    let work = e(&sim, "novella");
    let w = culture::work(&sim, work).unwrap();
    assert!(
        w.completed && w.beats.len() >= 4 && w.characters.len() >= 2,
        "{w:?}"
    );
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("social:consume").target(copy),
    )
    .unwrap();
    run(&mut sim, 2 * 3600);
    let md = ann
        .view(&sim.world)
        .try_cloned::<&culture::Media>()
        .unwrap();
    assert!(md.get(work).is_some_and(|p| p.done), "{md:?}");
    assert!(mindlink::knows_item(&sim, ann, work));
    let fiction = (0..w.beats.len())
        .filter(|i| {
            mindlink::beat_source(&sim, ann, work, &w, *i) == Some(worldsim_mind::SourceKind::Work)
        })
        .count();
    assert!(fiction >= 4, "{fiction} beats remembered");
}

#[test]
fn posts_reach_people_who_know_the_author() {
    let mut sim = world();
    let (ann, bob, goose) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "goose"));
    let phone = e(&sim, "ann_phone");
    let bob_phone = e(&sim, "bob_phone");
    let mut c = Compose::new("social:act/assert");
    let g = c.r(goose);
    let c = c.prop(Prop::new(
        "social:pred/be",
        g,
        Some(Term::Lex("social:adj/weird".into())),
    ));
    let mut req = c.request();
    req.action = "social:post".into();
    req.targets = vec![phone];
    agency::act(&mut sim, ann, req).unwrap();
    run(&mut sim, 300);
    let feed = worldsim_social::media::feed(&sim, bob, 6);
    assert!(
        feed.iter()
            .any(|w| culture::work(&sim, *w).is_some_and(|w| w.creators == vec![ann])),
        "{feed:?}"
    );
    let reads = read_log(&mut sim);
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("social:browse").target(bob_phone),
    )
    .unwrap();
    run(&mut sim, 900);
    assert!(
        reads
            .borrow()
            .iter()
            .any(|r| r.listener == bob && r.speaker == ann)
    );
}

#[test]
fn coarsening_and_refining_conserve_the_social_fabric() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let estate = e(&sim, "estate");
    assert!(estate.view(&sim.world).has(coarse::Fabric::id()));
    sim.refine(worldsim_base::population::TRANSITION, estate)
        .unwrap();
    run(&mut sim, 1);
    let members: Vec<Ent> = people(&sim)
        .into_iter()
        .filter(|p| {
            p.view(&sim.world)
                .try_cloned::<&worldsim_base::population::Member>()
                .is_some_and(|m| m.population == estate)
        })
        .collect();
    assert_eq!(members.len(), 6);
    let m = members[0];
    let key = mindlink::person_key(&sim, m);
    ties::nudge(
        &mut sim,
        ann,
        m,
        Nudge {
            familiarity: 0.5,
            affection: 0.4,
            ..Default::default()
        },
    );
    ties::nudge(
        &mut sim,
        m,
        ann,
        Nudge {
            familiarity: 0.5,
            trust: 0.3,
            ..Default::default()
        },
    );
    let lol = sim.def("social:expr/lol").unwrap();
    let mut v = m.view(&sim.world).try_cloned::<&Voice>().unwrap();
    v.reinforce(lol, 0.9);
    m.view(&sim.world).set(v);
    let ann_before = ties::tie(&sim, ann, m).unwrap();
    sim.coarsen(worldsim_base::population::TRANSITION, estate)
        .unwrap();
    assert!(ties::tie(&sim, ann, m).is_none());
    let f = estate
        .view(&sim.world)
        .try_cloned::<&coarse::Fabric>()
        .unwrap();
    assert!(f.prevalence.iter().any(|p| p.item == lol && p.users >= 1));
    sim.refine(worldsim_base::population::TRANSITION, estate)
        .unwrap();
    run(&mut sim, 1);
    let back = people(&sim)
        .into_iter()
        .find(|p| mindlink::person_key(&sim, *p) == key)
        .expect("the same person again");
    let ann_after = ties::tie(&sim, ann, back).unwrap();
    assert!((ann_after.affection - ann_before.affection).abs() < 0.001);
    assert!((ann_after.familiarity - ann_before.familiarity).abs() < 0.001);
    assert!(ties::tie(&sim, back, ann).is_some());
}

#[test]
fn coarse_populations_keep_spreading_culture() {
    let mut sim = world();
    let estate = e(&sim, "estate");
    let lol = sim.def("social:expr/lol").unwrap();
    let mut f = estate
        .view(&sim.world)
        .try_cloned::<&coarse::Fabric>()
        .unwrap();
    f.prevalence.push(coarse::Prevalence {
        item: lol,
        users: 2,
        finished: 0,
    });
    estate.view(&sim.world).set(f);
    coarse::schedule_spread(&mut sim, estate);
    let t = sim.now() + Duration::days(120);
    sim.advance(Until::Time(t));
    let f = estate
        .view(&sim.world)
        .try_cloned::<&coarse::Fabric>()
        .unwrap();
    let users = f
        .prevalence
        .iter()
        .find(|p| p.item == lol)
        .map(|p| p.users)
        .unwrap_or(0);
    assert!(users != 2, "usage changed while coarse");
}

#[test]
fn npcs_hold_conversations() {
    let mut sim = world();
    let log = said_log(&mut sim);
    for p in people(&sim) {
        decide::set_external(&mut sim, p, false);
    }
    let t = sim.now() + Duration::hours(8);
    sim.advance(Until::Time(t));
    let log = log.borrow();
    assert!(log.len() >= 5, "{} utterances", log.len());
    assert!(
        log.iter().any(|s| s.re.is_some()),
        "someone replied to someone"
    );
    assert_eq!(sim.res::<invariant::Violations>().count(), 0);
}

#[test]
fn names_follow_relationships() {
    let mut sim = world();
    let (ann, bob, cat) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "cat"));
    assert_eq!(ties::name_for(&sim, ann, bob).as_deref(), Some("Bob"));
    assert_eq!(ties::name_for(&sim, cat, bob), None);
    let c = Compose::new("social:act/greet").to(cat).about(bob);
    let req = c.request();
    let a = act::parse(
        &sim,
        bob,
        "social:act/greet",
        &req.targets,
        &req.refs,
        &req.params,
    )
    .unwrap();
    let v = plain_voice();
    let mut r = Realiser {
        sim: &sim,
        act: &a,
        voice: &v,
        recent: &[],
        namer: &TieNamer,
        rng: worldsim_base::rng::Rng::new(0),
    };
    assert_eq!(r.np(bob, Case::Subj), "I");
    assert_eq!(r.np(cat, Case::Subj), "you");
    say(
        &mut sim,
        bob,
        Compose::new("social:act/greet").to(cat).about(bob),
    );
    assert_eq!(ties::name_for(&sim, cat, bob).as_deref(), Some("Bob"));
}

#[test]
fn what_coarse_people_hear_of_is_in_their_minds_when_refined() {
    let mut sim = world();
    let estate = e(&sim, "estate");
    let novella = e(&sim, "novella");
    let before = mindlink::coarse_knowers(&sim, estate, novella);
    // Someone in the estate knows the novella, so talk spreads it.
    let pop = estate
        .view(&sim.world)
        .try_cloned::<&worldsim_base::population::Population>()
        .unwrap();
    let c = &pop.cohorts[0];
    let key = mindlink::member_key(&sim, estate, c.plan, c.born_year, 0);
    mindlink::coarse_learn(&mut sim, estate, novella, key);
    assert!(mindlink::coarse_knows(
        &sim,
        estate,
        novella,
        key,
        c.born_year
    ));
    coarse::schedule_spread(&mut sim, estate);
    let t = sim.now() + Duration::days(200);
    sim.advance(Until::Time(t));
    let knowers = mindlink::coarse_knowers(&sim, estate, novella);
    assert!(knowers > before + 1, "{before} -> {knowers}: it spread");
    sim.refine(worldsim_base::population::TRANSITION, estate)
        .unwrap();
    sim.advance(Until::Time(sim.now()));
    let mut held = 0;
    sim.world
        .each_entity::<&worldsim_base::population::Member>(|m, _| {
            if mindlink::knows_item(&sim, Ent::from(m), novella) {
                held += 1;
            }
        });
    assert_eq!(
        held, knowers,
        "everyone who heard of it while coarse remembers it"
    );
}

#[test]
fn attraction_draws_adults_to_proposition_and_never_involves_minors() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    let o = ties::orientation(&sim, ann);
    let bob_plan = bob
        .view(&sim.world)
        .try_cloned::<&worldsim_base::body::Body>()
        .unwrap()
        .plan;
    ann.view(&sim.world).set(ties::Orientation {
        plans: vec![bob_plan],
        drive: o.map(|o| o.drive).unwrap_or(0.8).max(0.8),
    });
    ties::nudge(
        &mut sim,
        ann,
        bob,
        Nudge {
            attraction: 0.8,
            ..Default::default()
        },
    );
    assert!(ties::attraction(&sim, ann, bob) > 0.5);
    let interest = worldsim_body::sex::interest(&sim, ann, bob);
    assert!(
        interest > 0.3,
        "a friend she is attracted to draws her: {interest}"
    );
    ties::nudge(
        &mut sim,
        ann,
        kid,
        Nudge {
            attraction: 0.8,
            affection: 0.8,
            ..Default::default()
        },
    );
    assert_eq!(ties::attraction(&sim, ann, kid), 0.0);
    assert_eq!(ties::sexual_interest(&sim, ann, kid), 0.0);
    assert_eq!(ties::sexual_interest(&sim, kid, ann), 0.0);
}

#[test]
fn listeners_feel_their_reading_not_the_face_value() {
    let mut sim = world();
    let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
    let before = worldsim_mind::wellbeing(&sim, bob).unwrap();
    // A friend's playful tease: at face value an insult angers, read as banter it does not.
    say(
        &mut sim,
        ann,
        Compose::new("base:act/insult")
            .to(bob)
            .quality("social:adj/lazy")
            .key(Key::Playful)
            .cue(0.9),
    );
    let after = worldsim_mind::wellbeing(&sim, bob).unwrap();
    assert_ne!(
        after.feeling.as_deref(),
        Some("anger"),
        "{before:?} -> {after:?}"
    );
}

#[test]
fn society_acts_have_their_force_and_words() {
    let mut texts = Vec::new();
    for (def, force) in [
        ("society:act/invite_in", Force::Offer),
        ("society:act/ask_to_leave", Force::Request),
        ("society:act/invite_to_live", Force::Propose),
    ] {
        let mut sim = world();
        let (ann, bob) = (e(&sim, "ann"), e(&sim, "bob"));
        let log = said_log(&mut sim);
        assert_eq!(act::act_force(&sim, def).unwrap().force, force);
        say(&mut sim, ann, Compose::new(def).to(bob));
        run(&mut sim, 30);
        texts.extend(
            log.borrow()
                .iter()
                .filter(|s| s.speaker == ann)
                .map(|s| s.text.to_lowercase()),
        );
    }
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(texts[0].contains("come"), "{texts:?}");
    assert!(
        texts[1].contains("go") || texts[1].contains("leave") || texts[1].contains("out"),
        "{texts:?}"
    );
    assert!(texts[2].contains("move in"), "{texts:?}");
}

#[test]
fn people_see_relationships_and_name_whom_they_know() {
    let sim = world();
    let (ann, bob, cat) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "cat"));
    let facts = worldsim_base::perceive::perceive(&sim, ann, bob);
    let get = |k: &str| {
        facts
            .facts
            .iter()
            .find(|f| f.key == k)
            .map(|f| f.value.plain())
    };
    assert_eq!(facts.name.plain(), "Bob", "{facts:?}");
    assert!(
        get("social:bond").unwrap().contains("your friend"),
        "{facts:?}"
    );
    assert!(
        get("mind:recognised").is_some(),
        "the mind says whether she knows him: {facts:?}"
    );
    let strangers = worldsim_base::perceive::perceive(&sim, cat, bob);
    assert!(
        strangers
            .facts
            .iter()
            .any(|f| f.key == "social:closeness" && f.value.plain() == "you have never met"),
        "{strangers:?}"
    );
    let refs = worldsim_base::refer::referents(&sim, ann);
    assert!(refs.iter().any(|(r, _)| *r == bob), "{refs:?}");
}

#[test]
fn people_refined_later_know_their_households_in_ties_and_mind() {
    let mut sim = world();
    let estate = e(&sim, "estate");
    sim.refine(worldsim_base::population::TRANSITION, estate)
        .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    let mut members = Vec::new();
    sim.world
        .each_entity::<&worldsim_base::population::Member>(|m, _| members.push(Ent::from(m)));
    let mut pairs = 0;
    for &a in &members {
        let Some(h) = worldsim_society::household::household_of(&sim, a) else {
            continue;
        };
        for b in worldsim_society::household::members(&sim, h) {
            if a == b {
                continue;
            }
            pairs += 1;
            let t = ties::tie(&sim, a, b).unwrap_or_else(|| panic!("no tie between housemates"));
            assert!(!t.bonds.is_empty() && t.familiarity >= 0.5, "{t:?}");
            let facts = worldsim_base::perceive::perceive(&sim, a, b);
            let recognised = facts
                .facts
                .iter()
                .find(|f| f.key == "mind:recognised")
                .unwrap();
            assert_ne!(recognised.value.plain(), "a stranger", "{facts:?}");
        }
    }
    assert!(pairs > 0, "the estate's people live together");
}

#[test]
fn friendships_and_couples_form_from_time_together_and_reach_society() {
    let mut sim = world();
    let (bob, cat, kid) = (e(&sim, "bob"), e(&sim, "cat"), e(&sim, "kid"));
    let plan = |p: Ent| {
        p.view(&sim.world)
            .try_cloned::<&worldsim_base::body::Body>()
            .unwrap()
            .plan
    };
    let (bob_plan, cat_plan) = (plan(bob), plan(cat));
    bob.view(&sim.world).set(ties::Orientation {
        plans: vec![cat_plan],
        drive: 0.9,
    });
    cat.view(&sim.world).set(ties::Orientation {
        plans: vec![bob_plan],
        drive: 0.9,
    });
    let close = Nudge {
        familiarity: 0.7,
        affection: 0.7,
        attraction: 0.7,
        ..Default::default()
    };
    ties::nudge(&mut sim, bob, cat, close);
    ties::nudge(&mut sim, cat, bob, close);
    for (x, y) in [(bob, cat), (cat, bob)] {
        ties::with_tie(&mut sim, x, y, |t| t.contacts = 10);
    }
    worldsim_social::bonds::review(&mut sim, bob, cat);
    assert!(
        ties::tie(&sim, bob, cat)
            .unwrap()
            .bonds
            .contains(&ties::Bond::Partner)
    );
    assert!(
        ties::tie(&sim, bob, cat)
            .unwrap()
            .bonds
            .contains(&ties::Bond::Friend)
    );
    assert_eq!(worldsim_society::household::partners(&sim, bob), vec![cat]);

    // Falling out ends it, and they are exes.
    ties::with_tie(&mut sim, cat, bob, |t| t.affection = -0.5);
    worldsim_social::bonds::review(&mut sim, bob, cat);
    let t = ties::tie(&sim, bob, cat).unwrap();
    assert!(
        t.bonds.contains(&ties::Bond::Ex) && !t.bonds.contains(&ties::Bond::Partner),
        "{t:?}"
    );
    assert!(worldsim_society::household::partners(&sim, bob).is_empty());

    // A child is never anyone's partner, however close.
    for (x, y) in [(bob, kid), (kid, bob)] {
        ties::nudge(&mut sim, x, y, close);
        ties::with_tie(&mut sim, x, y, |t| t.contacts = 10);
    }
    worldsim_social::bonds::review(&mut sim, bob, kid);
    assert!(
        !ties::tie(&sim, bob, kid)
            .unwrap()
            .bonds
            .iter()
            .any(|b| b.is_romantic())
    );
}
