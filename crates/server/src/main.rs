use anyhow::Context;
use flecs_ecs::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use worldsim_base::builtin::Uttered;
use worldsim_base::{agency, calendar, decide, life, population};
use worldsim_engine::{Duration, Ent, Time, Until};
use worldsim_server::protocol::Server;
use worldsim_server::{load_world, memory_kib, net, persist, restore_world};

const USAGE: &str = "\
usage:
  worldsim-server serve [--addr HOST:PORT] [--mods DIR]... [--client DIR] [--save FILE] [--new]
                        [--autosave MINUTES]
      serve the world over WebSocket (default 127.0.0.1:7878), and the web client over HTTP on the same
      port from DIR (default ./client, if it exists); continue the world saved in FILE (default
      ./world.save) if there is one, or with --new build a new world from the mods, which replaces the
      save at the next save; save every MINUTES (default 5) while the world changes, and on SIGINT or
      SIGTERM before stopping (--autosave 0 saves only then)
  worldsim-server run [--days N] [--individuals] [--profile] [--log FILE] [--mods DIR]...
      run headless for N days (default 3) and report; --individuals refines every population first;
      --profile reports where the time went (per event kind, signal handler and decision hook); --log
      writes every completed, interrupted and failed action and every observable signal to FILE

Mods are the directories with a mod.toml directly under each --mods DIR (default ./mods).";

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let mut addr = "127.0.0.1:7878".to_string();
    let mut roots = Vec::new();
    let mut opts = RunOpts {
        days: 3,
        ..Default::default()
    };
    let mut client: Option<PathBuf> = None;
    let mut save = PathBuf::from("world.save");
    let mut fresh = false;
    let mut autosave_min: u64 = 5;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--addr" => {
                addr = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--addr needs a value"))?
            }
            "--mods" => roots.push(PathBuf::from(
                args.next()
                    .ok_or_else(|| anyhow::anyhow!("--mods needs a value"))?,
            )),
            "--client" => {
                client = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--client needs a value"))?,
                ))
            }
            "--save" => {
                save = PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--save needs a value"))?,
                )
            }
            "--new" => fresh = true,
            "--autosave" => {
                autosave_min = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--autosave needs a value"))?
                    .parse()?
            }
            "--individuals" => opts.individuals = true,
            "--profile" => opts.profile = true,
            "--log" => {
                opts.log = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--log needs a value"))?,
                ))
            }
            "--days" => {
                opts.days = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--days needs a value"))?
                    .parse()?
            }
            _ => anyhow::bail!("unknown argument {a:?}\n{USAGE}"),
        }
    }
    if roots.is_empty() {
        roots.push(PathBuf::from("mods"));
    }
    match cmd.as_str() {
        "serve" => {
            let listener = TcpListener::bind(&addr)?;
            let client = client.or_else(|| {
                let d = PathBuf::from("client");
                d.join("index.html").is_file().then_some(d)
            });
            match &client {
                Some(dir) => eprintln!(
                    "worldsim: serving on ws://{addr}, web client from {} at http://{addr}/",
                    dir.display()
                ),
                None => eprintln!("worldsim: serving on ws://{addr} (no web client)"),
            }
            let restore = !fresh && save.exists();
            if restore {
                eprintln!("worldsim: continuing the world saved in {}", save.display());
            } else {
                eprintln!(
                    "worldsim: building a new world, to be saved in {}",
                    save.display()
                );
            }
            persist::stop_on_signals();
            let every =
                (autosave_min > 0).then(|| std::time::Duration::from_secs(autosave_min * 60));
            net::serve_with_client(listener, client, move || {
                let (sim, mods) = if restore {
                    restore_world(&roots, &save)
                        .context("cannot continue the saved world (--new builds a new one)")?
                } else {
                    load_world(&roots)?
                };
                Ok(Server::new(sim, mods).with_saves(persist::Saves::new(save, every)))
            })
        }
        "run" => run(&roots, &opts),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2)
        }
    }
}

#[derive(Default)]
struct RunOpts {
    days: u64,
    individuals: bool,
    profile: bool,
    log: Option<PathBuf>,
}

fn run(roots: &[PathBuf], opts: &RunOpts) -> anyhow::Result<()> {
    let days = opts.days;
    let t0 = Instant::now();
    let (mut sim, mods) = load_world(roots)?;
    let ids: Vec<&str> = mods.iter().map(|m| m.id.as_str()).collect();
    println!(
        "loaded mods {ids:?} in {:?}; world starts {}; {} KiB resident",
        t0.elapsed(),
        calendar::format(sim.now()),
        memory_kib().map(|m| m.0).unwrap_or(0)
    );
    if opts.individuals {
        let mut places = Vec::new();
        sim.world
            .query::<()>()
            .with(sim.id("base:Population"))
            .build()
            .each_entity(|e, _| places.push(Ent::from(e)));
        for p in places {
            sim.refine(population::TRANSITION, p)?;
        }
    }
    let tally: Rc<RefCell<BTreeMap<String, u64>>> = Default::default();
    let t = tally.clone();
    sim.subscribe::<agency::ActionCompleted>(move |_, s| {
        *t.borrow_mut()
            .entry(s.request.kind().to_string())
            .or_default() += 1
    });
    let t = tally.clone();
    sim.subscribe::<Uttered>(move |_, u| *t.borrow_mut().entry(u.act.clone()).or_default() += 1);
    // Walking back to the place one left minutes ago, over and over, is the mark of two goals undoing each
    // other; counted per person so such loops show in the report.
    let doubled_back: Rc<RefCell<BTreeMap<Ent, LastMove>>> = Default::default();
    let d = doubled_back.clone();
    sim.subscribe::<worldsim_base::builtin::Moved>(move |_, m| {
        let mut map = d.borrow_mut();
        let (last, n) = map.entry(m.who).or_default();
        if let Some((left, when)) = *last
            && left == m.to
            && m.at.since(when) < Duration::mins(10)
        {
            *n += 1;
        }
        *last = m.from.map(|f| (f, m.at));
    });

    sim.set_profiling(opts.profile);
    let mut log = match &opts.log {
        Some(path) => {
            sim.record_signals(true);
            Some(std::io::BufWriter::new(std::fs::File::create(path)?))
        }
        None => None,
    };
    let t1 = Instant::now();
    let mut events = 0u64;
    for day in 1..=days {
        let mut out = worldsim_engine::Advanced::default();
        let end = sim.now() + Duration::days(1);
        // While logging, run a minute at a time so each logged signal carries the minute it happened in.
        let slice = if log.is_some() {
            Duration::mins(1)
        } else {
            Duration::days(1)
        };
        while sim.now() < end {
            let to = (sim.now() + slice).min(end);
            out.events += sim.advance(Until::Time(to)).events;
            if let Some(w) = log.as_mut() {
                write_log(&mut sim, w)?;
            }
        }
        events += out.events;
        let people = count_people(&sim);
        println!(
            "day {day}: {} | {} events | {} people as individuals | {} events pending | {} KiB resident",
            calendar::format(sim.now()),
            out.events,
            people.len(),
            sim.pending_events(),
            memory_kib().map(|m| m.0).unwrap_or(0)
        );
    }
    let elapsed = t1.elapsed();
    println!(
        "simulated {days} days in {elapsed:?} ({:.0} events/s)",
        events as f64 / elapsed.as_secs_f64()
    );

    println!("where everyone is:");
    for p in count_people(&sim) {
        let place = worldsim_base::space::place_of(&sim, p)
            .map(|pl| life::display_name(&sim, pl))
            .unwrap_or_default();
        let doing = worldsim_base::agency::doing(&sim, p)
            .map(|d| d.request.kind().to_string())
            .unwrap_or_else(|| "idle".into());
        println!(
            "  {:<18} age {:>2}  {:<32} {}",
            life::display_name(&sim, p),
            life::age_years(&sim, p).unwrap_or(-1),
            place,
            doing
        );
    }
    println!("completed actions and utterances: {:?}", tally.borrow());
    let violations = sim.single::<worldsim_base::invariant::Violations>().count();
    println!("minor/adult invariant violations removed: {violations}");
    let mut loops: Vec<(u64, Ent)> = doubled_back
        .borrow()
        .iter()
        .map(|(p, (_, n))| (*n, *p))
        .filter(|(n, _)| *n > 0)
        .collect();
    loops.sort_by(|a, b| b.cmp(a));
    let worst: Vec<String> = loops
        .iter()
        .take(5)
        .map(|(n, p)| format!("{} {n}", life::display_name(&sim, *p)))
        .collect();
    println!(
        "walked straight back within 10 min: {} times ({})",
        loops.iter().map(|(n, _)| n).sum::<u64>(),
        worst.join(", ")
    );
    println!("awaiting input: {}", decide::awaiting(&sim).len());
    if let Some((rss, peak)) = memory_kib() {
        println!("memory: {} KiB resident, {} KiB peak", rss, peak);
    }
    if opts.profile {
        let mut spans: Vec<_> = sim.profile().into_iter().collect();
        spans.sort_by_key(|s| std::cmp::Reverse(s.1.time));
        println!("time by span (nested spans are included in their parents):");
        for (label, s) in spans.iter().take(60) {
            println!(
                "  {:>9.3} s {:>5.1}% {:>9} calls {:>9.1} µs/call  {label}",
                s.time.as_secs_f64(),
                100.0 * s.time.as_secs_f64() / elapsed.as_secs_f64(),
                s.calls,
                s.time.as_secs_f64() * 1e6 / s.calls as f64
            );
        }
    }
    Ok(())
}

fn count_people(sim: &worldsim_engine::Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(sim.id("base:Person"))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

/// Writes the observable signals recorded since the last call, one per line, with entities named. Action
/// starts are left out: every action that ran shows as completed, interrupted or failed.
fn write_log(sim: &mut worldsim_engine::Sim, w: &mut impl std::io::Write) -> anyhow::Result<()> {
    use serde_json::Value;
    /// Signal fields holding numbers that are not entities (times, durations, utterance and event ids).
    const NOT_ENTITIES: &[&str] = &[
        "at",
        "after",
        "id",
        "re",
        "reply_to",
        "utterance",
        "conversation",
        "trace",
        "dream",
        "event",
        "alarm",
        "step",
        "started",
        "step_ends",
        "step_started",
        "minutes",
        "count",
        "cents",
        "expr",
    ];
    fn name_entities(sim: &worldsim_engine::Sim, v: &mut Value) {
        match v {
            Value::Number(n) => {
                if let Some(id) = n.as_u64()
                    && sim.is_alive(Ent(id))
                    && (Ent(id).view(&sim.world).has(life::PersonName::id())
                        || Ent(id).view(&sim.world).has(life::Name::id()))
                {
                    *v = Value::String(life::display_name(sim, Ent(id)));
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| name_entities(sim, x)),
            Value::Object(o) => {
                for (k, x) in o.iter_mut() {
                    if !NOT_ENTITIES.contains(&k.as_str()) {
                        name_entities(sim, x)
                    }
                }
            }
            _ => {}
        }
    }
    let at = calendar::format(sim.now());
    for (name, mut data) in sim.drain_outbox() {
        if name == "base:ActionStarted" {
            continue;
        }
        name_entities(sim, &mut data);
        writeln!(w, "{at} {name} {data}")?;
    }
    Ok(())
}

/// Where someone last walked from and when, and how often they have walked straight back.
type LastMove = (Option<(Ent, Time)>, u64);
