# Running worldsim

All commands run from the repository root. The toolchain comes from the flake: prefix cargo with
`nix develop -c` (or enter `nix develop` once).

## Build and test

```sh
nix develop -c cargo build --release                                   # ./target/release/worldsim-server
nix develop -c cargo test --workspace                                  # every crate's tests
nix develop -c cargo clippy --workspace --all-targets -- -D warnings  # lints
```

`--profile pi` builds the size-optimised profile meant for the Raspberry Pi Zero 2 W
(`./target/pi/worldsim-server`).

## The town, headless

```sh
./target/release/worldsim-server run --days 14
```

Loads every mod under `./mods` (the town included), runs 14 simulated days and prints one line per day
(events, people as individuals, pending events, resident memory), events per second, where everyone is at the
end, how often each action completed and each speech act was said, invariant violations and peak memory.

Options:

- `--individuals` refines every coarse population first, so the whole neighbourhood lives as individuals
  (about 50 people instead of 20).
- `--log FILE` writes every completed, interrupted and failed action and every observable signal (meals,
  utterances and how each listener read them, illness, injuries, purchases, wages, school reports, dreams…)
  to `FILE`, one line each, stamped to the minute, with people and things named. For example:

  ```sh
  ./target/release/worldsim-server run --days 14 --individuals --log town.log
  grep '"actor":"Kemi Adeyemi"' town.log | grep ActionCompleted   # one person's fortnight
  grep -E 'food:Ate|body:FellIll|society:Payment' town.log         # meals, illness, money
  ```

- `--profile` prints where the wall time went: each event kind, each signal handler (`signal X -> mod`) and
  each decision hook (`propose mod#i`, `appraise mod#i`, numbered in registration order within the mod).
- `--mods DIR` (repeatable) reads mods from other directories instead of `./mods`.

## The web client

```sh
./target/release/worldsim-server serve --addr 127.0.0.1:7878
```

Then open <http://127.0.0.1:7878/>. The server answers WebSocket and plain HTTP on the same port and serves the
client from `./client` (`--client DIR` for another). `?as=town:person/maria` picks whom to play (any
`town:person/…`); `?server=ws://host:port` points a client served from elsewhere at a server. The world
advances only when the player continues or waits; closing the page hands the person back to the simulation.

The world is kept in `./world.save`, and `serve` continues from it when it starts:

- `--save FILE` keeps it in `FILE` instead.
- `--new` builds a new world from the mods instead of continuing the saved one; the new world replaces the
  save the next time it is saved.
- `--autosave MINUTES` saves every `MINUTES` (default 5) of wall time while the world changes, in the
  background; `0` saves only when the server stops.

Stop the server with Ctrl-C or SIGTERM: it saves before it exits (SIGKILL loses what changed since the last
save). A save loads only into the same build with the same mods; after changing either, start with `--new`.

## Driving the client headlessly

The screenshots in the integration report were taken with headless Chrome driven over the DevTools protocol
by a small Node script (Node comes with `nix develop`):

```sh
./target/release/worldsim-server serve --addr 127.0.0.1:7979 &
google-chrome --headless=new --remote-debugging-port=9333 --user-data-dir=/tmp/ws-chrome about:blank &
nix develop -c node cdp.mjs 9333 OUTDIR steps.json
```

`steps.json` is a list of steps, each one of `{"go": url}`, `{"wait": ms}`, `{"eval": js}`, `{"key": key}`,
`{"size": [w, h]}` or `{"shot": name}` (saves `OUTDIR/name.png`); `cdp.mjs` is in `docs/tools/`.

## Icons

The client shows Iconify icons with no network. Each mod ships the icons it uses in its `icons.json`, and the
client its own in `client/icons.json`; the server serves mods' icons to clients by name. After a mod starts
using a new icon name (`"mdi:carrot"` in its data or code), regenerate them from the Iconify JSON sets (the
contents of the npm packages `@iconify-json/<prefix>`, one directory per prefix):

```sh
nix develop -c node docs/tools/icons.mjs ICONIFY_DIR
```

It reports any name it cannot find. The sets used are `mdi` (Apache 2.0), `ph` and `tabler` (MIT) and
`game-icons` (CC BY 3.0).
