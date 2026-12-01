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
