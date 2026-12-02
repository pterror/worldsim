//! WebSocket transport.
//!
//! The simulation runs on one thread that owns the world. Each connection gets a thread that moves text
//! frames between its socket and the simulation thread over channels. There is no async runtime: the
//! connection count is small and the target machine has 512 MB.

use crate::http;
use crate::persist;
use crate::protocol::{ConnId, Server};
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

enum Incoming {
    Open(ConnId, Sender<String>),
    Text(ConnId, String),
    Closed(ConnId),
}

/// Serves `server` on `listener` until the process is asked to stop ([`persist::stopping`]), then shuts the
/// server down (saving the world) and ends the process. `make_server` runs on the simulation thread,
/// because a flecs world must stay on the thread that created it.
pub fn serve(
    listener: TcpListener,
    make_server: impl FnOnce() -> anyhow::Result<Server> + Send + 'static,
) -> anyhow::Result<()> {
    serve_with_client(listener, None, make_server)
}

/// As [`serve`], and answers plain HTTP GET requests on the same port with the files under `client`
/// (a static web client).
pub fn serve_with_client(
    listener: TcpListener,
    client: Option<PathBuf>,
    make_server: impl FnOnce() -> anyhow::Result<Server> + Send + 'static,
) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::channel::<Incoming>();
    let (ready_tx, ready_rx) = mpsc::channel::<anyhow::Result<()>>();
    thread::Builder::new()
        .name("sim".into())
        .spawn(move || match make_server() {
            Ok(server) => {
                let _ = ready_tx.send(Ok(()));
                run_sim(server, rx);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })?;
    ready_rx.recv()??;

    let mut next_id: ConnId = 0;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        next_id += 1;
        let id = next_id;
        let tx = tx.clone();
        let client = client.clone();
        thread::Builder::new()
            .name(format!("conn-{id}"))
            .spawn(move || {
                if let Some(dir) = client {
                    match http::head(&stream) {
                        Ok(head) if !http::is_websocket(&head) => {
                            if let Err(e) = http::serve_file(stream, &head, &dir) {
                                eprintln!("http: {e}");
                            }
                            return;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("connection {id}: {e}");
                            return;
                        }
                    }
                }
                if let Err(e) = run_conn(id, stream, tx.clone()) {
                    eprintln!("connection {id}: {e}");
                }
                let _ = tx.send(Incoming::Closed(id));
            })?;
    }
    Ok(())
}

/// How often the simulation thread looks up from waiting for messages: to save, or to stop.
const TICK: Duration = Duration::from_millis(250);

fn run_sim(mut server: Server, rx: Receiver<Incoming>) {
    let mut conns: std::collections::HashMap<ConnId, Sender<String>> = Default::default();
    loop {
        if persist::stopping() {
            let code = match server.shutdown() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("worldsim: saving on shutdown failed: {e:#}");
                    1
                }
            };
            std::process::exit(code);
        }
        server.idle();
        let msg = match rx.recv_timeout(TICK) {
            Ok(msg) => msg,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let out = match msg {
            Incoming::Open(id, out) => {
                conns.insert(id, out);
                server.connect(id);
                Vec::new()
            }
            Incoming::Closed(id) => {
                conns.remove(&id);
                server.disconnect(id);
                let mut out = Vec::new();
                server.flush(&mut out);
                out
            }
            Incoming::Text(id, text) => server.handle_text(id, &text),
        };
        for (id, text) in out {
            if let Some(c) = conns.get(&id) {
                let _ = c.send(text);
            }
        }
    }
}

fn run_conn(id: ConnId, stream: TcpStream, tx: Sender<Incoming>) -> anyhow::Result<()> {
    let mut ws: WebSocket<TcpStream> = tungstenite::accept(stream)?;
    ws.get_mut()
        .set_read_timeout(Some(Duration::from_millis(20)))?;
    let (out_tx, out_rx) = mpsc::channel::<String>();
    tx.send(Incoming::Open(id, out_tx))?;
    loop {
        while let Ok(text) = out_rx.try_recv() {
            ws.send(Message::text(text))?;
        }
        match ws.read() {
            Ok(Message::Text(t)) => tx.send(Incoming::Text(id, t.to_string()))?,
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        }
    }
}
