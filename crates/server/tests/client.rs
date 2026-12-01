//! What the web client relies on: action forms, referents, dry-run checks, and the client served over HTTP
//! on the WebSocket port.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use worldsim_server::protocol::Server;
use worldsim_server::{load_world, net};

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

#[test]
fn actions_describe_their_requests() {
    let mut s = server();
    let welcome = send(&mut s, json!({"type": "hello"}));
    let actions = welcome["actions"].as_array().unwrap();
    let form = |id: &str| {
        actions
            .iter()
            .find(|a| a["id"] == id)
            .map(|a| a["form"].clone())
            .unwrap()
    };
    assert_eq!(
        form("base:go")["targets"][0]["with_any"],
        json!(["base:Place"])
    );
    let speak = form("base:speak");
    assert_eq!(speak["params"][0]["key"], "act");
    assert_eq!(speak["params"][0]["kind"], "def");
    assert_eq!(speak["params"][0]["with_any"], json!(["base:SpeechAct"]));
    assert_eq!(speak["targets"][0]["many"], true);
    assert_eq!(speak["refs"][0]["role"], "about");
    assert_eq!(form("base:wait")["params"][0]["unit"], "min");
}

#[test]
fn referents_and_checks_are_for_the_controlled_agent() {
    let mut s = server();
    assert_eq!(send(&mut s, json!({"type": "referents"}))["type"], "error");
    let r = send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    );
    let maria = r["entity"].as_u64().unwrap();

    let r = send(&mut s, json!({"type": "referents"}));
    assert_eq!(r["type"], "referents", "{r}");
    let list = r["referents"].as_array().unwrap();
    let source_of = |def: &str| {
        list.iter()
            .find(|x| x["entity"]["def"] == def)
            .map(|x| x["source"].as_str().unwrap().to_string())
    };
    // The fridge is in her kitchen; the hallway is next door; she is not her own referent.
    assert_eq!(
        source_of("town:object/ortiz_fridge").as_deref(),
        Some("base:here")
    );
    assert_eq!(
        source_of("town:place/ortiz_hall").as_deref(),
        Some("base:nearby")
    );
    assert!(list.iter().all(|x| x["entity"]["id"] != maria));
    // What is inside the fridge is there too, with its containment, so a client can show it nested.
    let fridge = s.sim.def("town:object/ortiz_fridge").unwrap().0;
    assert!(list.iter().any(|x| {
        x["entity"]["relations"]
            .as_array()
            .unwrap()
            .contains(&json!(["base:In", fridge]))
    }));

    let greet = json!({"type": "check", "request": {"action": "base:speak", "targets": ["town:person/sofia"], "params": {"act": "base:act/greet"}}});
    let flirt = json!({"type": "check", "request": {"action": "base:speak", "targets": ["town:person/sofia"], "params": {"act": "base:act/flirt"}}});
    // Sofia is in another room at first: checks run the action's own validation.
    let r = send(&mut s, greet.clone());
    assert_eq!(
        (r["ok"].as_bool(), r["code"].as_str()),
        (Some(false), Some("base:not_present")),
        "{r}"
    );
    let r = send(&mut s, flirt);
    assert_eq!(
        (r["ok"].as_bool(), r["code"].as_str()),
        (Some(false), Some("base:minor")),
        "{r}"
    );
    let r = send(
        &mut s,
        json!({"type": "check", "request": {"action": "base:wait", "params": {"minutes": 5}}}),
    );
    assert_eq!(r, json!({"type": "checked", "ok": true}));
    // A check changes nothing.
    let me = send(&mut s, json!({"type": "get", "entities": [maria]}));
    assert!(me["entities"][0]["components"].get("base:Doing").is_none());
}

fn http_get(addr: std::net::SocketAddr, path: &str) -> String {
    let mut c = TcpStream::connect(addr).unwrap();
    write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn serves_the_client_and_the_protocol_on_one_port() {
    let dir = std::env::temp_dir().join(format!("worldsim-client-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("js")).unwrap();
    std::fs::write(dir.join("index.html"), "<!doctype html>hi").unwrap();
    std::fs::write(dir.join("js/app.js"), "export {}").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let root = dir.clone();
    std::thread::spawn(move || {
        net::serve_with_client(listener, Some(root), || {
            let (sim, mods) = load_world(&[mods_root()])?;
            Ok(Server::new(sim, mods))
        })
    });
    let index = loop {
        match TcpStream::connect(addr) {
            Ok(_) => break http_get(addr, "/"),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    assert!(index.starts_with("HTTP/1.1 200"), "{index}");
    assert!(index.contains("text/html") && index.ends_with("<!doctype html>hi"));
    let js = http_get(addr, "/js/app.js?v=2");
    assert!(js.contains("text/javascript"), "{js}");
    assert!(http_get(addr, "/../Cargo.toml").starts_with("HTTP/1.1 404"));

    let (mut ws, _) = tungstenite::connect(format!("ws://{addr}")).unwrap();
    ws.send(tungstenite::Message::text(
        json!({"id": 1, "type": "time"}).to_string(),
    ))
    .unwrap();
    let reply: Value = loop {
        if let tungstenite::Message::Text(t) = ws.read().unwrap() {
            break serde_json::from_str(&t).unwrap();
        }
    };
    assert_eq!(reply["type"], "time");
    ws.close(None).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn pick_params_offer_choices_from_registered_sources() {
    use worldsim_base::form::{self, Choice};
    let mut s = server();
    form::add_choices(&mut s.sim, "test:moods", |sim, actor| {
        vec![Choice {
            value: json!({"of": actor.0}),
            label: format!("mood of {}", worldsim_base::life::display_name(sim, actor)),
            group: String::new(),
        }]
    })
    .unwrap();
    send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    );
    let r = send(&mut s, json!({"type": "choices", "source": "test:moods"}));
    assert_eq!(r["choices"][0]["label"], "mood of Maria Ortiz", "{r}");
    let r = send(&mut s, json!({"type": "choices", "source": "test:nothing"}));
    assert_eq!(r["type"], "error");
    // Defs can carry the slots their choice adds.
    let welcome = send(&mut s, json!({"type": "hello"}));
    assert!(
        welcome["names"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["name"] == "base:Form")
    );
}

#[test]
fn structured_params_are_described_by_named_kinds() {
    use worldsim_base::form::{self, Form, Param, ParamKind};
    let mut s = server();
    // A proposition whose terms are entities (by ref index), words, or propositions again.
    let term = ParamKind::OneOf {
        variants: vec![
            Param {
                key: "ref".into(),
                kind: ParamKind::Ref { with_any: vec![] },
                optional: false,
                implicit: false,
            },
            Param {
                key: "prop".into(),
                kind: ParamKind::Named {
                    name: "test:prop".into(),
                },
                optional: false,
                implicit: false,
            },
        ],
    };
    let prop = ParamKind::Record {
        fields: vec![
            Param {
                key: "subj".into(),
                kind: term.clone(),
                optional: false,
                implicit: false,
            },
            Param {
                key: "neg".into(),
                kind: ParamKind::Flag,
                optional: true,
                implicit: false,
            },
        ],
    };
    form::add_kind(&mut s.sim, "test:prop", prop).unwrap();
    let welcome = send(&mut s, json!({"type": "hello"}));
    let k = &welcome["kinds"]["test:prop"];
    assert_eq!(k["kind"], "record");
    assert_eq!(k["fields"][0]["kind"], "one_of");
    assert_eq!(k["fields"][0]["variants"][1]["name"], "test:prop");
    // The same shape is writable as data on a def.
    let f: Form = serde_json::from_value(json!({"params": [
        {"key": "prop", "kind": "named", "name": "test:prop"},
        {"key": "items", "kind": "list", "item": {"kind": "ref", "with_any": ["base:Item"]}, "optional": true}
    ]}))
    .unwrap();
    assert_eq!(f.params.len(), 2);
}

#[test]
fn the_controlled_agent_perceives_what_views_report() {
    use worldsim_base::perceive;
    let mut s = server();
    perceive::add_view(&mut s.sim, |sim, observer, seen, p| {
        if worldsim_base::life::is_person(sim, seen) {
            p.glance(
                "test:seen_by",
                "seen by",
                worldsim_base::life::display_name(sim, observer),
            );
        }
    });
    send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    );
    let r = send(
        &mut s,
        json!({"type": "perceive", "entities": ["town:person/sofia", "town:object/ortiz_fridge"]}),
    );
    assert_eq!(r["type"], "perceived", "{r}");
    let seen_by = |i: usize| {
        r["entities"][i]["facts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["key"] == "test:seen_by")
            .map(|f| f["value"].clone())
    };
    assert_eq!(seen_by(0), Some(json!("Maria Ortiz")), "{r}");
    assert_eq!(seen_by(1), None, "{r}");
}

#[test]
fn the_player_knows_what_their_household_keeps_and_what_a_click_does() {
    let mut s = server();
    send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    );
    let r = send(
        &mut s,
        json!({"type": "perceive", "entities": ["town:object/ortiz_fridge", "town:person/maria"]}),
    );
    let fridge = &r["entities"][0];
    assert_eq!(fridge["access"], "known", "her own fridge: {fridge}");
    assert!(fridge.get("icon").is_some(), "{fridge}");
    let me = &r["entities"][1];
    assert!(
        me["prose"][0]
            .as_str()
            .is_some_and(|p| p.starts_with("You are")),
        "a description of her own body: {me}"
    );
    // Nothing raw: every fact has a key and a value in words.
    for f in me["facts"].as_array().into_iter().flatten() {
        assert!(f["key"].as_str().is_some_and(|k| k.contains(':')), "{f}");
    }
    // A food in the fridge is eaten with a click.
    let inside = send(
        &mut s,
        json!({"type": "query", "with": ["food:Food"], "in": "town:object/ortiz_fridge"}),
    );
    let food = inside["entities"][0].as_u64().expect("food in the fridge");
    let o = send(&mut s, json!({"type": "offers", "entity": food}));
    let primary = o["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["primary"] == true)
        .expect("a primary offer");
    assert_eq!(primary["request"]["action"], "food:eat", "{o}");
}

#[test]
fn speech_reads_as_words_and_refusals_as_reasons() {
    let mut s = server();
    let maria = send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    )["entity"]
        .clone();
    let r = send(
        &mut s,
        json!({"type": "phrase", "requests": [
            {"action": "base:speak", "targets": [maria], "params": {"act": "social:act/greet"}},
            {"action": "base:wait", "params": {"minutes": 5}}
        ]}),
    );
    assert!(r["phrases"][0].is_object(), "a greeting in words: {r}");
    assert!(r["phrases"][1].is_null(), "{r}");
    let c = send(
        &mut s,
        json!({"type": "check", "request": {"action": "food:eat", "targets": []}}),
    );
    assert_eq!(c["ok"], false);
    assert!(
        c["say"].as_str().is_some_and(|t| !t.contains(':')),
        "said in words: {c}"
    );
}
