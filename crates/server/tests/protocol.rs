use serde_json::{Value, json};
use std::net::TcpListener;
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

/// Sends a request and returns (reply, pushes).
fn send(s: &mut Server, req: Value) -> (Value, Vec<Value>) {
    let out = s.handle_text(1, &req.to_string());
    let mut msgs: Vec<Value> = out
        .into_iter()
        .map(|(_, t)| serde_json::from_str(&t).unwrap())
        .collect();
    let reply = msgs.pop().unwrap();
    (reply, msgs)
}

#[test]
fn a_client_plays_one_agent_among_many() {
    let mut s = server();
    let (welcome, _) = send(&mut s, json!({"id": 1, "type": "hello", "protocol": 1}));
    assert_eq!(welcome["type"], "welcome");
    assert_eq!(welcome["id"], 1);
    assert_eq!(welcome["time"]["iso"], "2026-06-01T07:00:00");
    assert!(
        welcome["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "needs:eat")
    );

    let (r, pushes) = send(
        &mut s,
        json!({"type": "control", "entity": "town:person/maria"}),
    );
    assert_eq!(r["type"], "controlling", "{r}");
    let maria = r["entity"].as_u64().unwrap();
    // Controlling an agent watches it: its state is pushed.
    assert!(
        pushes
            .iter()
            .any(|p| p["type"] == "changes" && p["entities"][0]["id"] == maria)
    );

    let (r, _) = send(
        &mut s,
        json!({"type": "advance", "until": "input", "ms": 3_600_000}),
    );
    assert_eq!(r["type"], "advanced");
    assert_eq!(r["awaiting"], json!([maria]), "{r}");

    let (r, _) = send(&mut s, json!({"type": "options"}));
    assert!(
        r["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["action"] == "base:go"),
        "{r}"
    );

    // Sofia is eleven.
    let flirt = json!({"type": "act", "request": {"action": "base:speak", "targets": ["town:person/sofia"], "params": {"act": "base:act/flirt"}}});
    let (r, _) = send(&mut s, flirt);
    assert_eq!(
        (r["type"].as_str(), r["code"].as_str()),
        (Some("refused"), Some("base:minor")),
        "{r}"
    );

    let go = json!({"type": "act", "request": {"action": "base:go", "targets": ["town:place/ortiz_living"]}});
    let (r, _) = send(&mut s, go);
    assert_eq!(r["type"], "accepted", "{r}");
    let (r, pushes) = send(&mut s, json!({"type": "advance", "until": "input"}));
    assert_eq!(r["awaiting"], json!([maria]));
    let signals: Vec<&str> = pushes
        .iter()
        .filter(|p| p["type"] == "signals")
        .flat_map(|p| {
            p["signals"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["signal"].as_str().unwrap())
        })
        .collect();
    assert!(signals.contains(&"base:Moved"), "{signals:?}");
    let change = pushes
        .iter()
        .find(|p| p["type"] == "changes")
        .expect("maria moved");
    let living = s.sim.def("town:place/ortiz_living").unwrap().0;
    assert!(
        change["entities"][0]["relations"]
            .as_array()
            .unwrap()
            .contains(&json!(["base:In", living]))
    );

    let (r, _) = send(
        &mut s,
        json!({"type": "query", "with": ["base:Person"], "in": "town:place/ortiz_kids_room"}),
    );
    assert_eq!(r["type"], "matches");

    // Leaving hands Maria back to the simulation, which carries on without anyone waiting.
    s.disconnect(1);
    s.connect(2);
    let out = s.handle_text(
        2,
        &json!({"type": "advance", "until": "input", "ms": 3_600_000}).to_string(),
    );
    let r: Value = serde_json::from_str(&out.last().unwrap().1).unwrap();
    assert_eq!(r["awaiting"], json!([]));
    assert_eq!(r["time"]["iso"].as_str().unwrap()[11..16], *"08:00");
}

#[test]
fn bad_requests_get_errors_not_crashes() {
    let mut s = server();
    for bad in [
        json!("not an object"),
        json!({"type": "nonsense"}),
        json!({"type": "act", "request": {"action": "base:wait"}}),
        json!({"type": "get", "entities": [999999999]}),
        json!({"type": "advance", "until": "time", "ms": u64::MAX}),
    ] {
        let (r, _) = send(&mut s, bad.clone());
        assert_eq!(r["type"], "error", "{bad} -> {r}");
    }
    let out = s.handle_text(1, "{");
    assert!(out.last().unwrap().1.contains("invalid JSON"));
}

#[test]
fn serves_over_websocket() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        net::serve(listener, || {
            let (sim, mods) = load_world(&[mods_root()])?;
            Ok(Server::new(sim, mods))
        })
    });
    let (mut ws, _) = loop {
        match tungstenite::connect(format!("ws://{addr}")) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    ws.send(tungstenite::Message::text(
        json!({"id": "a", "type": "hello"}).to_string(),
    ))
    .unwrap();
    let reply: Value = loop {
        if let tungstenite::Message::Text(t) = ws.read().unwrap() {
            break serde_json::from_str(&t).unwrap();
        }
    };
    assert_eq!(
        (reply["type"].as_str(), reply["id"].as_str()),
        (Some("welcome"), Some("a"))
    );
    ws.close(None).unwrap();
}
