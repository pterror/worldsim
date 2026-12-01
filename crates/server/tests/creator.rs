//! The character creator: what it offers, making people from choices with the rest invented the way the
//! world invents anyone, discarding drafts, and playing who was made.

use serde_json::{Value, json};
use std::path::PathBuf;
use worldsim_server::load_world;
use worldsim_server::protocol::Server;

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods")
}

fn server() -> Server {
    let (sim, mods) = load_world(&[mods_root()]).unwrap();
    let mut s = Server::new(sim, mods);
    s.connect(1);
    s
}

fn send(s: &mut Server, req: Value) -> Value {
    let out = s.handle_text(1, &req.to_string());
    serde_json::from_str(&out.last().unwrap().1).unwrap()
}

fn entity(s: &mut Server, id: u64) -> Value {
    let r = send(s, json!({"type": "get", "entities": [id]}));
    assert_eq!(r["type"], "entities", "{r}");
    r["entities"][0].clone()
}

fn comp<'a>(e: &'a Value, name: &str) -> &'a Value {
    &e["components"][name]
}

fn by_label<'a>(list: &'a Value, label: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|x| x["label"] == label)
        .unwrap_or_else(|| panic!("no {label:?} in {list}"))
}

#[test]
fn the_creator_makes_people_from_choices_and_invents_the_rest() {
    let mut s = server();
    let offer = send(&mut s, json!({"type": "creator"}));
    assert_eq!(offer["type"], "creator", "{offer}");
    let plans = offer["plans"].as_array().unwrap();
    assert!(plans.len() >= 2, "{offer}");
    let female = plans
        .iter()
        .find(|p| p["def"] == "base:body/human_female")
        .unwrap();
    assert!(!female["given_names"].as_array().unwrap().is_empty());
    assert!(female["height"]["mean_mm"].as_f64().unwrap() > 1500.0);
    for list in [
        "skin",
        "hair",
        "eyes",
        "cuts",
        "styles",
        "motifs",
        "birthmarks",
        "traits",
    ] {
        assert!(!offer[list].as_array().unwrap().is_empty(), "{list}");
    }
    let they = by_label(&offer["pronouns"], "they/them")["set"].clone();
    assert!(!offer["households"].as_array().unwrap().is_empty());

    let skin = offer["skin"][0]["id"].clone();
    let shade = offer["hair"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["fashion"] == false)
        .unwrap()["id"]
        .clone();
    let eye = offer["eyes"][0]["id"].clone();
    // A cut with a style that suits its length and a texture both take.
    let (cut, style, texture, mm) = offer["cuts"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| {
            let mm = c["typical_mm"].as_f64().unwrap();
            let tex: Vec<&str> = c["textures"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap())
                .collect();
            let t = tex.first().copied().unwrap_or("wavy");
            let st = offer["styles"].as_array().unwrap().iter().find(|st| {
                st["min_mm"].as_f64().unwrap() > 0.0
                    && st["min_mm"].as_f64().unwrap() <= mm
                    && st["textures"].as_array().unwrap().iter().all(|x| x == t)
            })?;
            Some((c["id"].clone(), st["id"].clone(), t.to_string(), mm))
        })
        .expect("a cut and a style that go together");
    let motif = &offer["motifs"][0];
    let site = &motif["sites"][0];
    let maria = send(
        &mut s,
        json!({"type": "get", "entities": ["town:person/maria"]}),
    )["entities"][0]
        .clone();
    let household = maria["relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[0] == "society:MemberOf")
        .unwrap()[1]
        .clone();

    let r = send(
        &mut s,
        json!({"type": "create", "spec": {
            "seed": 7,
            "plan": "base:body/human_female",
            "pronouns": they,
            "age": 30,
            "given": "Robin",
            "height_mm": 1800.0,
            "bmi": 22.0,
            "skin": skin,
            "hair": shade,
            "eyes": [eye],
            "texture": texture,
            "cut": cut,
            "style": style,
            "dye": {"shade": null},
            "freckling": 0.6,
            "birthmarks": [],
            "tattoos": [{"def": motif["id"], "part": site["part"], "feature": site["feature"]}],
            "personality": {"openness": 2.0},
            "home": {"kind": "household", "household": household},
        }}),
    );
    assert_eq!(r["type"], "created", "{r}");
    let e = r["entity"].as_u64().unwrap();
    assert!(!r["percept"]["prose"].as_array().unwrap().is_empty(), "{r}");
    let past = &r["past"];
    assert!(past["chapters"].as_array().unwrap().len() >= 5, "{past}");
    assert!(
        past["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| !c["events"].as_array().unwrap().is_empty()),
        "{past}"
    );

    let p = entity(&mut s, e);
    assert_eq!(comp(&p, "base:PersonName")["given"], "Robin");
    assert_eq!(comp(&p, "base:Pronouns")["subj"], "they");
    let looks = comp(&p, "body:Looks");
    assert_eq!(looks["skin"], skin);
    assert_eq!(looks["hair"]["natural"], shade);
    assert_eq!(looks["eyes"], json!([eye, eye]));
    assert_eq!(looks["hair"]["texture"], texture);
    assert_eq!(looks["hair"]["cut"], cut);
    assert_eq!(looks["hair"]["style"]["style"], style);
    assert!(looks["hair"]["dye"].is_null());
    assert_eq!(looks["freckling"], json!(0.6f32));
    let marks = looks["marks"].as_array().unwrap();
    assert!(marks.iter().all(|m| m["kind"] != "birthmark"), "{marks:?}");
    assert!(
        marks
            .iter()
            .any(|m| m["kind"] == "tattoo" && m["def"] == motif["id"] && m["part"] == site["part"]),
        "{marks:?}"
    );
    let height = comp(&p, "body:Measurements")["height_mm"].as_f64().unwrap();
    assert!((height - 1800.0).abs() <= 1.0, "{height}");
    let scalp = comp(&p, "body:Basics")["hair"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["region"] == "scalp")
        .unwrap()["cut_mm"]
        .as_f64()
        .unwrap();
    assert!((scalp - mm).abs() < 0.5, "{scalp} vs {mm}");
    assert_eq!(comp(&p, "mind:Personality")["openness"], json!(2.0));
    assert!(
        comp(&p, "body:Chosen").is_null(),
        "choices are spent once the body is set up"
    );
    assert!(
        p["relations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r[0] == "society:MemberOf" && r[1] == household)
    );
    // What was not chosen is invented: clothes on them, a mind, a palate, a voice.
    let on = send(
        &mut s,
        json!({"type": "query", "with": ["clothing:Worn"], "in": e}),
    );
    assert!(!on["entities"].as_array().unwrap().is_empty(), "{on}");
    for name in ["food:Palate", "body:Frame", "mind:Wellbeing"] {
        assert!(!comp(&p, name).is_null(), "{name} in {p}");
    }

    // Another seed is another person; discarding a draft removes them.
    let other = send(
        &mut s,
        json!({"type": "create", "spec": {"seed": 8, "plan": "base:body/human_female", "age": 30}}),
    );
    assert_eq!(other["type"], "created", "{other}");
    let o = other["entity"].as_u64().unwrap();
    assert_ne!(
        comp(&entity(&mut s, o), "body:Frame"),
        comp(&p, "body:Frame")
    );
    let had = send(&mut s, json!({"type": "query", "in": o}))["entities"].clone();
    assert!(!had.as_array().unwrap().is_empty(), "{had}");
    let d = send(&mut s, json!({"type": "discard", "entity": o}));
    assert_eq!(d["type"], "discarded", "{d}");
    assert_eq!(
        send(&mut s, json!({"type": "get", "entities": [o]}))["type"],
        "error"
    );
    for x in had.as_array().unwrap() {
        let r = send(&mut s, json!({"type": "get", "entities": [x]}));
        assert_eq!(
            r["type"], "error",
            "what a discarded draft had is gone with them: {r}"
        );
    }
    assert_eq!(
        send(
            &mut s,
            json!({"type": "discard", "entity": "town:person/maria"})
        )["type"],
        "error"
    );

    // The person made is played like anyone.
    let c = send(&mut s, json!({"type": "control", "entity": e}));
    assert_eq!(c["type"], "controlling", "{c}");
    let me = send(&mut s, json!({"type": "perceive", "entities": [e]}));
    let facts = me["entities"][0]["facts"].as_array().unwrap();
    assert!(facts.iter().any(|f| f["key"] == "mind:past"), "{me}");
    let past = send(&mut s, json!({"type": "past"}));
    assert_eq!(past["type"], "past", "{past}");
    let a = send(
        &mut s,
        json!({"type": "advance", "until": "input", "ms": 600000}),
    );
    assert_eq!(a["type"], "advanced", "{a}");
    // Played, it is no longer a draft: leaving keeps them in the world.
    s.disconnect(1);
    s.connect(1);
    assert_eq!(
        send(&mut s, json!({"type": "get", "entities": [e]}))["type"],
        "entities"
    );
}

#[test]
fn a_new_household_rents_a_vacant_home_and_gives_it_back_when_discarded() {
    let mut s = server();
    let offer = send(&mut s, json!({"type": "creator"}));
    let Some(home) = offer["vacancies"].as_array().unwrap().first().cloned() else {
        return;
    };
    let r = send(
        &mut s,
        json!({"type": "create", "spec": {"seed": 3, "age": 40, "home": {"kind": "dwelling", "dwelling": home["id"]}}}),
    );
    assert_eq!(r["type"], "created", "{r}");
    let e = r["entity"].as_u64().unwrap();
    let offer = send(&mut s, json!({"type": "creator"}));
    assert!(
        offer["vacancies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["id"] != home["id"]),
        "let to them"
    );
    let d = entity(&mut s, home["id"].as_u64().unwrap());
    assert!(!comp(&d, "society:Lease")["tenant"].is_null());
    send(&mut s, json!({"type": "discard", "entity": e}));
    let offer = send(&mut s, json!({"type": "creator"}));
    assert!(
        offer["vacancies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == home["id"]),
        "to let again"
    );
    // A draft who joined a household leaves its home as it was.
    let household = offer["households"][0]["id"].clone();
    let r = send(
        &mut s,
        json!({"type": "create", "spec": {"seed": 5, "age": 30, "home": {"kind": "household", "household": household}}}),
    );
    assert_eq!(r["type"], "created", "{r}");
    let e = r["entity"].as_u64().unwrap();
    let place = entity(&mut s, e)["relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[0] == "base:In")
        .unwrap()[1]
        .clone();
    send(&mut s, json!({"type": "discard", "entity": e}));
    let after = send(&mut s, json!({"type": "query", "in": place}))["entities"].clone();
    let r = send(
        &mut s,
        json!({"type": "create", "spec": {"seed": 5, "age": 30, "home": {"kind": "household", "household": household}}}),
    );
    send(&mut s, json!({"type": "discard", "entity": r["entity"]}));
    let again = send(&mut s, json!({"type": "query", "in": place}))["entities"].clone();
    assert_eq!(after, again, "nothing of a discarded draft is left at home");
    // Disconnecting discards drafts too.
    let r = send(&mut s, json!({"type": "create", "spec": {"seed": 4}}));
    let e = r["entity"].as_u64().unwrap();
    s.disconnect(1);
    s.connect(1);
    assert_eq!(
        send(&mut s, json!({"type": "get", "entities": [e]}))["type"],
        "error"
    );
}

#[test]
fn a_child_made_by_the_creator_has_no_adult_sexual_state() {
    let mut s = server();
    let r = send(
        &mut s,
        json!({"type": "create", "spec": {"seed": 1, "age": 10, "plan": "base:body/human_male"}}),
    );
    assert_eq!(r["type"], "created", "{r}");
    let e = r["entity"].as_u64().unwrap();
    let p = entity(&mut s, e);
    for name in [
        "body:Sexuality",
        "body:Invitation",
        "body:Session",
        "body:Engaged",
    ] {
        assert!(comp(&p, name).is_null(), "{name} on a child");
    }
    let looks = comp(&p, "body:Looks");
    assert!(
        looks["marks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["kind"] != "tattoo"),
        "{looks}"
    );
    let r = send(
        &mut s,
        json!({"type": "create", "spec": {"age": 12, "tattoos": [{"def": "body:motif/rose", "part": "left_forearm", "feature": "inner"}]}}),
    );
    assert_eq!(r["type"], "error", "{r}");
    let h = comp(&p, "body:Measurements")["height_mm"].as_f64().unwrap();
    assert!(h < 1600.0, "{h}");
}
