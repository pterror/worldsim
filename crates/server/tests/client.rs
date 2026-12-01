//! The client served over HTTP on the WebSocket port.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use worldsim_server::protocol::Server;
use worldsim_server::{load_world, net};

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods")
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
