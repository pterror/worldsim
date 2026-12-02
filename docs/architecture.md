# Architecture

How worldsim is put together, and how to add an area (cooking, clothing, disease, …) as a mod. The
current requirements are the Claude Doc versions; `docs/requirements.md` is out of date.

## Layout

| Path | Crate | What it is |
| --- | --- | --- |
| `crates/engine` | `worldsim-engine` | Zero-core engine: scheduler, data store, mod host, resolution contract |
| `mods/base` | `worldsim-base` | Base mod: the shared world substrate every area builds on |
| `mods/mind` | `worldsim-mind` | Minds, as generic cognition: one graph of items, statements in frames and per-person traces (ACT-R activation); emotion and mood, personality, likes, mental health, dreams and memory consolidation, perception of actions into memory, generated pasts. Depends only on base; every other area tells it what its people go through. Its crate docs are the API |
| `mods/body` | `worldsim-body` | The body: injury and blood, disease (within-host loads, transmission through air, droplets, hands and objects, sex, blood), medicines and other substances (alcohol, caffeine, nicotine, cannabis, food toxins: intoxication, hangover, tolerance, withdrawal, habits), chronic conditions, menstrual cycle, conception, pregnancy, birth, sex as a physical thing (drive, arousal, invitations, consent as participation, acts), bladder, bowel, hygiene, hair, and body measurements in mm for clothing; looks (skin, eyes, hair shade, texture, greying, hair loss, cut, style and dye, freckles, moles, birthmarks, tattoos, teeth and gums, the scalp) that change over time, and the actions that change them; being asleep, conscious and eating as the body's state; population-level incidence, prevalence, pregnancies, births and deaths as a stage of `base:population`; doing something to or with someone (`body:touch`). `Condition` summarises a body for other areas |
| `mods/needs` | `worldsim-needs` | Seed of the needs area (hunger, fatigue and sleeping); a worked example of an area mod |
| `mods/society` | `worldsim-society` | Society: money, ownership and access, businesses and shops, jobs, school, households and families, rent and bills, routines, norms and laws, with aggregate forms for coarse populations |
| `mods/food` | `worldsim-food` | Food: ingredients whose state changes over time (temperature, spoilage flora, pathogens and toxins, staling), spoilage by storage, ingredient-level stocks and shopping through the economy, a library of multi-step recipes with substitutions, improvised and written recipes, cooking skill, eating with portions, satiety, nutrition and tastes; household stocks at coarse resolution (`food:larder`) |
| `mods/clothing` | `worldsim-clothing` | Clothing and appearance: garments placed on bodies by landmark levels and girths read from `body:Measurements` (fit with no geometry: slipping, riding up, spilling, gaping, bursting, off the shoulder, tied round the waist, under a belly), what shows and what each viewer sees from where (`clothing:Seen`, `clothing:ExposureChanged`), dressing and adjusting actions, jewelry under clothing (or through it, when put through the fabric), laundry, wear and damage, warmth, dress codes and norm hooks, wardrobes drawn per person from data, and a garment library |
| `mods/social` | `worldsim-social` | Social: every speech act, its wording in each speaker's voice (no language model) and each listener's interpretation (cues, context, relationship, beliefs, what is on their mind), written into their minds; conversations and owed replies; what saying something does elsewhere (propositions and consent through the body, invitations into and out of homes through society); relationships with reputation and gossip; culture and media (works with authored and generated content, characters, copies and devices, posts, in-jokes); NPC social choices; coarse social networks and spread as a stage of `base:population` |
| `mods/town` | (data only) | A small neighbourhood: places, people, objects, a coarse population |
| `crates/server` | `worldsim-server` | Headless server binary and the client protocol |
| `client` | (static files) | The web client: plain ES modules and CSS, no build step |

```sh
nix develop -c cargo test --workspace
nix develop -c cargo build --release
./target/release/worldsim-server run --days 7 [--individuals]   # headless run with a report
./target/release/worldsim-server serve --addr 127.0.0.1:7878    # WebSocket server + web client
```

Both read mods from `./mods` (or `--mods DIR`, repeatable). `serve` also answers plain HTTP on the same port
with the web client from `./client` (or `--client DIR`): open `http://127.0.0.1:7878/` (`?as=town:person/maria`
picks who to play; `?server=ws://host:port` points a client served from elsewhere at a server). `serve` keeps
its world in `./world.save` (or `--save FILE`) and continues from it when it starts; see
[saving](#saving-and-loading). With every mod, the town (20 individuals) runs
14 simulated days in about 14 s (about 4,300 events/s in release builds on a desktop) and peaks at about 81 MB resident;
with its populations refined (50 individuals) about 31 s and 102 MB. See `docs/running.md`.

## Areas and their boundaries

Every concept has exactly one owner, and every other area reaches it through that owner's public
interface. No mod recognizes a state by matching another mod's action ids, and no mod (nor the server)
uses another's internals: every reference goes through a dependency declared in `mod.toml` and `Cargo.toml`.

| Mod | Depends on |
| --- | --- |
| `base` | nothing |
| `mind` | base |
| `body` | base, mind |
| `needs` | base, mind (data), body |
| `society` | base, mind, needs, body |
| `food` | base, mind, needs, society, body |
| `clothing` | base, needs, body |
| `social` | base, mind, needs, body, clothing, society |

Dependencies run from the areas to the mind: the mind is generic cognition and knows nothing of any
other area; each area tells it what its people go through.

### Who owns what

- **Asleep and aware: the body** (`body::sleep`). Someone is asleep from the moment an action they sleep
  through (`ActionDef::asleep()`, read with `agency::sleeps_through`) starts until it ends, however it ends;
  `body:Asleep` holds it. `sleep::asleep` and `sleep::aware` (alive, conscious and awake) are what every
  other area reads; `body:SleepChanged` (with `roused`) announces each change. The body tells the mind
  (`worldsim_mind::fell_asleep`, `woke`), which dreams in between and consolidates memory on waking. An
  area that defines a sleeping action (needs: `needs:sleep`) needs nothing else; appraisals of sleeping
  (illness makes rest attractive, a stimulant keeps people up, the toilet first, nightwear, bedtime) apply
  to any request that `sleeps_through`.
- **Eating: the body** (`body::ingest`). The area whose action eats declares it with `declare_eating`
  (`food:eat`, the one way of eating); while it runs its actor is ingesting (`body:Ingesting`, read with
  `ingest::ingesting`), and `ingest::eats` says whether a request would eat. Nausea, a full mouth, the
  posture of eating, the `eat` conduct class and mealtimes all read these. What a meal brings in is told
  with `basics::ingest` (stool and urine), `pharma::ingest` (substances its kind contains) and
  `ingest::eaten` (germs on it and on the hands).
- **Experiences: the mind** (`worldsim_mind::experience`). An `Experience` names what happened as a
  concept or action id, who did it (`by`), what and whom it involved (`about`, the main one first), what it
  evokes (`cues`), how it felt, where, how much attention it had, and whether it was traumatic, salient,
  sexual (never held by anyone under 18) or social contact. Beside it: `feel` (a feeling with no memory),
  `learn_attitude`, `grieve`, `person_died`. Actions anyone sees are perceived without help; the area that
  owns an action declares how it feels, by role, as `mind:Reaction` defs in its own data (`action`,
  `actor`/`target`/`witness` feelings, `cues`, `taste`, `social`, `ignore`, `witness_only` when the area
  records the actor's own experience itself), and shared associations as `mind:Links`. Who reports what:
  the body (dying, injury, illness, losing a pregnancy, a child born), society (a job got or lost, eviction,
  graduating, a norm broken before others), food (every meal, with how much it was liked), social (every
  utterance for everyone who took part, and each listener's reading).
- **Speech: social.** Base keeps `base:speak` and `Uttered` as the generic carrier of an utterance and
  defines no acts; neither do society or the body. Every speech act is a social def (`social:act/…`); social
  words it, reads it against each listener's mind and writes the result there, and decides what NPCs say,
  including what their feelings make them say (a real insult when angry, an apology when ashamed).
- **Sex: the body, as a physical thing; what is said about it: social.** The body has no speech in it. It
  offers `sex::invite`, `consent` and `decline` (an invitation and its answer), `stimulate` (arousal from
  outside), and `desire`, `interest`, `receptive` and `available` to decide by. Social propositions,
  answers and turns people down in conversation and drives the body through these; someone who has
  consented goes on to `body:engage` (consent as participation), and the acts follow.
- **Homes: society.** `household::invite_in`, `ask_to_leave` and `invite_to_live` grant and withdraw what a
  household's members may grant; `household::means_to_ask_to_live` says whom an NPC intends to ask. Social
  acts carrying `social:HouseholdAct` drive them when said.
- **Births: base's `life::Birth`**, which the body emits when it delivers a child; families, households,
  looks and the parents' joy all follow from it.
- **What people can do: operations, and what affords them.** Base keeps the general operations (`builtin`):
  waiting, going somewhere, taking something, putting something somewhere (down, into a container, into a
  body), using something (`base:use`), consuming something (`base:consume`) and speaking; a few mods keep
  operations of their own concepts (clothing: putting on, taking off, adjusting, getting changed, looking at
  someone; society: buying; base's `closure`: opening and closing; the body: doing something to or with
  someone, `body:touch`, the person first and anything it is done with, a bandage or a weapon, second).
  Everything else people do is an *affordance*, a way of using, consuming or touching that something in the
  world offers, defined by the mod that knows
  it (`ActionDef::of`, [actions](#extension-points)): a sink affords washing, a toilet relieving oneself, a bed
  sleeping, a tattoo machine tattooing, a book reading, a television watching, a phone scrolling and posting,
  a notebook writing, a kitchen cooking to whoever is in it, a workplace working to whoever holds a job there,
  a classroom attending the lesson to its pupils, food eating, a pill taking it; a person being tended to,
  hit, having their hair done or having sex (`body:touch`); oneself crying and reminiscing. An affordance may
  be used in hand (`ActionDef::in_hand`: a book, a phone, a schoolbag's homework) and may be done only in
  rooms of given kinds (`ActionDef::done_in`: homework in one's room, a study or at a table); one with what
  affords it on one in a room that does not suit it is done in a room of the house or flat that does
  (`agency::place_to_do`), for the player too. A request names the operation as `action` and the affordance
  as `how`, and what affords it is its first target (or the place the actor is in, or the actor). So what
  someone can do comes from what is with them, and an affordance's requirements come from the world: nothing
  is done without what affords it. What a request is, wherever anything matches on it (reactions, conduct
  classes, appraisals, hands needed), is its `kind()`: the affordance, or the operation.
- **Implied steps: the area whose state is in the way.** A request refused for something an obvious step
  clears runs that step first, as part of the same action (`agency::add_preparation`, run by `agency::plan`):
  base picks up what is to be put somewhere or used in hand, puts down what fills the hands, and goes to a
  room suited to what is to be done (`base:not_suited`); clothing takes off what is worn to put it away or
  wash it, and takes out jewelry put through a garment's fabric before taking that garment off (one's own
  only). A step that cannot be done refuses the request with its own reason, which
  says what is in the way ("You'd have to take off your dress first"). What is in the way is physical, and
  the same for putting on as for taking off: a garment comes off from under what is worn over it, or goes on
  under it, when one way of getting it off or on (opened, pulled down, pulled up) leads through openings every
  garment over it leaves, with room under all of them at once for what has to move there (a bra unhooked,
  its straps slid down the arms through the armholes or off an arm drawn back out of the sleeves, which every
  layer round the chest must hold over the layers under it, and drawn out from under the hems; knickers or
  tights pulled down from under a skirt), `act::slips_out_under`; what is in the way is the fewest garments
  whose going would let it through. What is over a garment is what the fit stacks over it: a higher layer,
  or the same layer put on later (a second pair of knickers goes on over the first, which then cannot come
  out from under it). Nothing else limits what is worn together. Getting a garment on or off under others
  takes longer the more awkward the least awkward way is: each garment it passes, and each arm drawn back
  out of a sleeve and held inside the layers round the chest, the more so the tighter that squeeze. Putting
  on what one already wears is refused as such. A step taking something off someone else, or a chain of
  errands, is never implied.
- **Referring to things: base (`perceive`), from what each area knows the observer perceives.** How someone
  names a thing on its own is a `perceive::Naming` from namers (`add_namer`): base names things by their names
  and body parts by where they are, social names a person by the name the observer knows or as a stranger
  looks ("a woman"), clothing a garment by colour and kind, society a job by its title. A name that refers on
  its own ("Millbrook Park", "the High Street") has no `noun`; a common one ("hall") is its noun. Where the
  observer would name several things around them the same way, each is referred to by the fewest features
  that tell it apart (`perceive::refer`, `perceive_all`; features from `add_features`, each a determiner, a
  word before the noun or a phrase after it, compared by key and value): "the woman in the red coat", "your
  hall", "the hall at the Berg house", "Sofia and Leo's bedroom", "Sam Okafor". Base gives whose a thing is
  (in or on whom), what place a place is part of and whether a thing stands open; body hair and apparent age;
  clothing what shows of what someone wears; society whose room or home a place is, as far as the observer
  knows those people by name; social family names of people the observer knows. "Around them" is everything
  they can refer to ([referents](#extension-points)). Everything that names something to a person goes through
  this: the client's percepts, and social's wording of speech in the speaker's terms. Room names are what the
  rooms are ("bedroom"); whose they are comes from the knowledge of whoever refers to them.
- **Seeing: base (`perceive::in_sight`).** Someone sees themselves and what is in the same place, as far as
  nothing blocks it, and whatever a source opens a view of (`perceive::add_sight`, returning `Some(false)` to
  block, `Some(true)` to open a view: a window or one-way mirror would be one). The body blocks all sight for
  someone not aware. Every view of another person reads it (body, clothing, carrying, faces, what they are
  doing).
- **Knowing people: social, from what was perceived, said or shared.** A name is known as surely as it was
  heard (`Tie.name_known`, 0..1, used from `ties::NAME_SURE`): being introduced (0.8), hearing someone called
  by it while they are there (0.35 each time; `ties::learn_name`, from what the wording actually named,
  `word::word_naming`), or a shared past (kin, partners, household, acquaintances from data: sure). A name
  heard but not yet sure shows as "you've heard her called Hannah". Familiarity grows with time spent together
  (`ties::shared_time`: each turn of a conversation counts the minutes since the last, up to five, for its
  members, a quarter for those who overhear), not with the number of things said, and fades without contact;
  it is how well one knows someone ("you barely know them" … "you know them very well"). What someone is doing
  is what one sees of it (base's `base:doing` glance, naming only what is in sight: "eating the sandwich",
  "heading for the hall"); what they said they would do (a promise, agreeing to what was asked or suggested) is
  social's `intent::told`, shown as "going to the park, as she said" while one sees them do it.
- **Character creation.** Each area offers and sets its own part before a person appears: the body
  (`body::chosen::offer`, `plan_offer`, `check`, `choose`), the mind (`worldsim_mind::TRAITS`,
  `ChosenTraits`, `choose_personality`) and society (`household::settle_newcomer`, `withdraw_newcomer`).
  The server's creator only composes them.

## The engine

The engine knows nothing about people, places or any setting. Everything goes through `Sim`:

- **Scheduler.** There is no tick. `sim.on_event(name, handler)` registers an event kind;
  `sim.schedule(at, kind, subject, arg)` / `schedule_in` / `cancel`. `subject` is the entity the event is about
  (an `Ent`, or `Ent::NONE`); `arg` is a number for the handler and never an entity. `sim.advance(Until::Time(t))` runs every
  event up to `t`; `Until::Halt { limit }` stops early when a handler calls `sim.halt(reason, subject)`. The
  engine does not decide how time moves: drivers do (the server advances to the player's next decision, or by
  an amount). `sim.clock()` gives code without `&Sim` (flecs observers) the current time.
  `sim.set_profiling(true)` records wall time per event kind, signal handler (`signal X -> mod`) and decision
  hook (`propose mod#i`, `appraise mod#i`); `sim.timed(label, f)` adds a span; `run --profile` prints them.
- **Data store.** `sim.world` is a flecs world. Components, tags and relations get stable names:
  `sim.component::<T>("mod:Name")`, `sim.tag::<T>(…)`, `sim.relation::<T>(…)`, or `sim.runtime_id(name, kind)` for
  vocabulary with no Rust type. `sim.names` maps names to ids and serde forms; `sim.defs` maps def ids
  (`"town:place/park"`) to entities; `sim.entity_json(e)` dumps everything named on an entity. All simulation
  state lives here: per-entity state in components, tags and relations, and state a mod keeps for the whole
  world in a singleton, `sim.singleton::<T>("mod:Name", value)` (a named component kept on its own entity),
  read with `sim.single::<T>()` / `single_mut` / `try_single`. Entity references in state are `Ent`s, never plain
  numbers. The store saves and restores itself ([saving](#saving-and-loading)).
- **Signals and resources.** `sim.emit(value)` / `sim.subscribe::<T>(…)` is synchronous typed pub/sub between mods.
  `sim.observable::<T>("mod:Name")` also forwards a signal type to protocol clients. `sim.insert_res` / `res` /
  `res_mut` hold one value per type: this is how a mod exposes a registry for other mods to extend. Resources are
  not state and are not saved: they hold what registration gives (registries, event kinds) and what is derived
  from the store when the world is ready (catalogs read from defs, indexes).
- **Mod host** (`modhost`). A mod is a directory with `mod.toml` and optional `data/`:

  ```toml
  id = "cooking"          # namespace of everything the mod registers or defines
  version = "0.1.0"
  depends = ["base"]      # loaded first
  code = true             # a code module with this id must be linked into the binary
  ```

  Mods load in dependency order: every mod's code registers, then every mod's data loads, then the hooks run
  in the same order. `sim.on_ready(f)` hooks derive what is kept outside the store and must not change the
  state; `sim.on_new_world(f)` hooks set up a world built from data (placing it on its timeline, setting up the
  people in it, scheduling first events). A new world (`modhost::load`) runs both kinds; a restored one
  (`modhost::restore`) reads no data and runs only `on_ready` hooks. Code modules implement `modhost::Mod`
  (`id`, `register(&mut Sim)`) and are listed in `worldsim_server::code_modules()`.
- **Resolution contract** (`resolution`). See below.

### Data files

TOML, read in path order from `data/`. All defs of a mod exist before any components are set, so
references within a mod may point forward. Relative ids take the mod's namespace.

```toml
[declare]                        # vocabulary with no code behind it
tags = ["town:Haunted"]
relations = ["town:Overlooks"]

[[def]]
id = "item/sandwich"             # becomes "town:item/sandwich"
prefab = true                    # a kind (template), not a thing in the world
tags = ["base:Item"]
components."base:Mass" = { mg = 220000 }
components."base:Volume" = { ul = 400000 }

[[def]]
id = "object/lunchbox"
is_a = "base:item/bag"           # inherit components from prefabs (string or list)
relations = [["base:In", "place/kitchen"]]
components."base:Stock".items = [{ kind = "item/sandwich", count = 2 }]

[[patch]]                        # change another mod's def (a dependency)
id = "base:material/cotton"
components."clothing:Fabric" = { stretch = "slight" }
remove = ["base:Volume"]

[singleton."base:WorldStart"]    # world-wide values
at = "2026-06-01T07:00"
seed = 20260601
```

Component values are the component's serde form. Entity fields (`Ent`) may be written as def ids.

### Rules for code mods

1. Register every name in your own namespace (`"cooking:…"`); the host enforces it.
2. Register every data component through `sim.component::<T>()` before using it, never only through flecs.
   `T` must be `Clone + Default + Serialize + Deserialize`. Registration installs move hooks that flecs_ecs
   0.2.2 gets wrong for types owning heap memory (they leaked on every table move); a component that bypasses
   registration leaks.
3. Kind-level data shared by instances gets the flecs `(OnInstantiate, Inherit)` trait. To set such a
   component on an instance, use `worldsim_engine::store::set_owned`: plain `set` aborts in flecs_ecs 0.2.2
   when the value is only inherited.
4. An event's subject may have been deleted by the time it fires: check `sim.is_alive(e)`.
5. Keep the boundary WASM-shaped: talk to the engine only through `Sim`, to other mods only through their
   registered names, resources, signals and public functions; no global mutable state; components are data.
6. Name another mod (its crate, its components, its actions) only if it is in your `depends`, and only
   through what it offers as its interface. Never recognize a state by another mod's action ids: read the
   state from its owner (see [who owns what](#who-owns-what)).
7. Deleting a container leaves its contents nowhere. Move contents first (`base::remove_person` does).
8. Keep every bit of state in the data store (components, or a `sim.singleton` for world-wide state), never in
   a resource, a closure or anything else outside it, or it is lost when the world is saved and loaded. Hold
   entities as `Ent`, never as plain numbers. Give state types serde forms that round-trip exactly (a map whose
   keys are not strings or numbers is saved as a list of entries).
9. Set a new world up in `on_new_world`; `on_ready` only derives from the store, since a restored world is
   already set up. Registration must not depend on data: all code registers before any data loads, and must
   leave the world the same every time.

## The resolution contract

The engine defines no levels of detail. A mod registers a named transition between two representations it
owns, working on a *scope* entity (a neighbourhood's population, a body, a pot of stew):

```rust
sim.transition("cooking:stew", StewTransition)?;   // impl Transition
sim.refine("cooking:stew", pot)?;                   // or sim.coarsen(...)
```

A `Transition` measures what the coarse representation tracks as a `Ledger` of exact integer amounts (mass in
mg, people per birth year, money in cents), from either representation, and builds a `Plan` without touching
the world. The engine refuses any plan whose ledger differs from the current one, commits the rest, then
re-measures and panics if the commit disagreed with its own plan. What the coarse side does not track may be
invented on refining and forgotten on coarsening.

Several mods can take part in one transition: the first stage is registered by the owner, other mods add
stages under the same name (money carried by people being folded into a population). Refining runs stages in
order, coarsening in reverse; if a stage refuses, the committed stages are run back.

## Saving and loading

Saving is the data store's job (`worldsim_engine::save`). `sim.save(writer)` / `sim.save_to(path)` write the
whole state of a world: every entity with its components, tags, relations and kinds (`IsA`), prefab or not;
the singletons; the def table; the tags and relations data declared; the pending events (by event kind name,
with their ids) and the clock. `save_to` writes a new file and renames it over the old one once it is on disk.
`modhost::restore(sim, mods, code, reader)` builds the world again from a save: code registers as always, then
the saved state is put back as it is, without reading any mod's data and without running `on_new_world`
hooks, and `on_ready` hooks derive what is kept outside the store. Mods' flecs observers are off while the
state is put back, so nothing reacts to a world reappearing; what they maintain is state in the store
(`base:Contents`), so it comes back with the rest.

Every entity comes back under its own id, generation included, and the ids flecs hands out next, and the ids
of events scheduled next, are the ones it would have handed out had the world gone on running. So every `Ent`
and `EventId` held anywhere stays true, and so does anything derived from an id (keys, keyed randomness).
This needs registration to leave the world exactly as it did when the save was made: a save records a
fingerprint of what registration made (the entity index, the names, the event kinds) and the mods and their
versions, and is restored only by the same build of the same mods; anything else is refused. Keeping saves
across changed mods or versions is not done yet.

A save is a stream of JSON values (a header, then one record per entity, component value, def and event),
written and read one value at a time straight between the store and the file, so neither side holds a second
copy of the world. Floats round-trip exactly (`serde_json`'s `float_roundtrip`). The town as 20 individuals
after a day saves to about 4 MB in about 20 ms and restores in about 60 ms; as 50 individuals, about 11 MB,
35 ms and 110 ms.

What is saved is the state; how the ECS lays it out is not. Queries visit entities in the order flecs keeps
them in its tables, which a restored world does not reproduce, so where code depends on that order (who
draws from `base:WorldRng` first) a run continued from a save goes its own way rather than repeating, step
for step, the run that was saved.

**The server** (`worldsim_server::persist`) saves the world it serves every five minutes of wall time while it
changes (`--autosave MINUTES`, `0` for never), and once more on SIGINT or SIGTERM before it stops; on start it
continues from the save (`--save FILE`, default `./world.save`), or with `--new` builds a new world from the
mods, which replaces the save the next time it saves. A save is the world as it would be with every client
gone: what connections control is handed back to the simulation and their drafts are discarded, as on
disconnecting, since no connection survives a restart. Saving while serving does not hold the simulation up:
the process forks and the child writes the save from its copy of the world (pages are shared until the parent
changes them, so the extra memory is at most what the simulation changes meanwhile), then exits; one save
runs at a time. On shutdown it waits for one under way, then saves in-process.

## The base mod: the shared substrate

Areas meet through these, not through each other.

| Module | Provides |
| --- | --- |
| `life` | `Person`, `Born` (age is derived, never stored), `PersonName`, `Name` (display only; `plural` for a name that takes plural verbs, "jeans"), `Pronouns` (with what someone of a body plan is called young and grown: `noun`), `ADULT_AGE_YEARS`; signal `Birth { child, mother, father }`, emitted by whoever creates a newborn |
| `body` | Data-defined `BodyPlan`s: trees of parts of a `PartKind`, each with named features (landmarks such as `areola`, `inframammary_fold`, `waist`). Parts are entities that inherit from their kind |
| `space` | `Place`, the exclusive `(In, container)` relation (places nest: a town holds streets and buildings, a building its rooms, or flats holding rooms; things are in places, containers or people), `Exits` with walking distances between the places people stand in, routing (`route`, and `distances` to many targets from one search; a place holding places is reached at the first place within it, `arrives`); `ways_between`, the walks between a set of places as someone who knows only those would draw them (the graph contracted to them, a place not in the set standing for the innermost one holding it); `contents` (an index kept by observers in the singleton `base:Contents`, in the order things went in; cheap to call); room kinds (`kind_of`, `is_kind`: a room `is_a` a kind such as `base:room/kitchen`), `rooms`, `entrances`, `unit_of` (the house or flat a room keeps things for); `Belongs { rooms }` on kinds and `settle`/`room_for` (`choose_room` among several) to put what is loose in a building in the room it belongs in, with `add_placement` rules choosing among rooms of a kind (society: someone's things in their room). `In` does not fragment flecs tables (one table per container cost megabytes), so it is not in an entity's type: read it with `container`, not by iterating the type |
| `matter` | `Item`, `Material`, `(MadeOf, material)`, `Mass` (mg), `Volume` (µl), `Container`, and `Stock` to fill containers from data (a thing made of a stocked kind comes filled: a pack of pads holds its pads); vocabulary where no area models more: `base:Writable` (a notebook, a phone), `base:Bin`, `base:BodyCare` (made to go inside one's own body for its care, not sex: a tampon); `Measure` on kinds (by count, mass, volume or share of a pack; `amount_words`, `pack_words`): the amount is always the mass, said in the units people use; `Make { brand, model }`, `Wear { level }` (0 new to 1 worn out), `Specs` (what a buyer reads, for what no area models) and `Origin { how, by, at, when, of, from }` (where a thing came from: made, left over, bought; what went into it) |
| `screen` | Devices' screens: `Screen { form }` on a kind (`handheld`, `laptop`, `wall`), and what a screen shows a viewer as `Section`s of `Entry`s (a feed, a library; each entry may carry the request choosing it does), from sources the mods whose content it is add (`add_source`; social: posts and the works the device plays), read with `show` |
| `rooms` | Buildings at variable resolution: `Layout` (rooms by key and kind, the ways between them, the entry) and the transition `base:rooms` between a building as one place and as its rooms, conserving every thing and person inside; `WasIn` remembers each one's room while folded; refined within one exit of an external agent (`update_resolution`); a room holding state of its own beyond its kind's is not folded |
| `closure` | Containers that open and close: `Closure { open }`, the actions `base:open` and `base:close` (a click on such a container does one), `reach_into` (an act involving something in closed containers opens and closes them, and whoever is there sees inside), `Glimpses` (what each person last saw inside each container; `look_in`, `remembered`), signal `Toggled` |
| `carry` | How what a person has on them is held: `Dims` (mm) on kinds, `Strap { on: hand/shoulder/back }`, a container's `Opening { mm, depth_mm }`, a body part kind's `Cavity { feature, sexual }`; `Carried { how: left/right/both/shoulder/back/arms/inside, part, feature }` on everything directly in a person that no placement source claims (`add_placement`: clothing claims what is worn), kept by `settle` (a free hand by the thing's `load`, else a strap slot, else a carried bag or pocket it `fits_in`, else the arms); hands (`hands`, `free_hands`, `add_unusable_hand`), `set_hands(kind, n)` (an operation or affordance) with the `base:hands_full` constraint, `keep`/`receive` for giving someone something, `at_hand` (what one can get at: held, in bags and pockets), `base:hold` (between hands, onto a shoulder or back) |
| `quantity` | `Level` (a number changing at a rate between events, evaluated lazily, with predicted threshold crossings), `Mag` and `compare` for order-of-magnitude judgements |
| `agency` | `ActionDef` (an operation, or an affordance of one: `of`, `by`, `by_actor`, `by_others`, `here`, `when`, `in_hand`, `done_in`) / `ActionRequest` (`action`, `how`, `kind()`) / `act` / `check` / `plan` / `interrupt` / `wake` / `rouse`; `def`; `affords`, `afforded_by`, `affording`, `place_to_do` (where one goes to do what one has on one: `done_in`); `add_preparation` (implied steps, run as part of the action: `Doing.then`); signals `ActionStarted`, `ActionCompleted`, `ActionFailed`, `ActionInterrupted`, one per step |
| `decide` | NPC decision hooks; external control; `AWAITING_INPUT` halts |
| `builtin` | The general operations: `base:wait` (for minutes, `until` a time, or for someone (`for`, or anyone) to arrive, leave or be done, `until_they`; a wait for something to happen ends when it does, `agency::finish_step`, and lasts at most `WAIT_FOR_EVENT_MAX` without a time), `base:go`, `base:take`, `base:put` (down where one is, or into a container or a body cavity; what is not in hand is taken first), `base:use` and `base:consume` (`USE`, `CONSUME`: done only in the ways things afford), `base:speak` (the carrier of an utterance; the acts are defined by the mod that reads speech, with `base:SpeechAct`); signals `Moved`, `Uttered` |
| `form` | `Form`: the shape of an action's requests (target slots, refs slots in order, params), for clients composing them; a slot's `role` is the word joining it to the verb ("to", "for"; empty for what the verb acts on) and `hint` what fits; `implicit` params are inferred by the action (`ActionDef::infer`) and never asked; `base:Form` on a def extends the form of an action that takes that def; `Choices` sources for `pick` params; a slot marked `actor` may be filled by the actor themselves (cooking for oneself), whom referents leave out |
| `refer` | Referents: what an agent can name in a request (here, carried, nearby, inside containers as far as they know what is in them; mods add what it knows) |
| `perceive` | The knowledge layer: `Percept`s, what an agent perceives and knows of something (how they name it, its look, its description in paragraphs at a glance or closer, facts at a glance or in detail, where on a body it sits, what it is among its neighbours (`group`), how much of what is inside it they know and what they know is inside it, `inside`), from views and access sources registered by the mods that own the state; naming and referring (`Naming`, `add_namer`, `Feature`, `add_features`, `name`, `refer`, `refer_words`, `perceive_all`, `surroundings`); sight (`in_sight`, `add_sight`); what someone in sight is doing (`base:doing`) |
| `prose` | Writing descriptions from parts: `sentence`, `paragraph`, `cap`, `uncap`, `article`, `with_article`, `agree`, `Who` (someone as the subject of sentences to an observer: "you are", "she has"), and `pick` (a way of saying something, the same each time for the same key) |
| `rich` | Rich text as data: strings, sequences and spans carrying references, icons, colours, tones, emphasis, glow, tooltips, felt magnitudes and the look of tags. No markup to parse. `Color`, the colour of anything (a percept, a span, a `Look`): one CSS colour, or several with their shares in a `Pattern` (flecked: salt-and-pepper, heather; streaked: highlights; graded: ombré; banded: roots, dip-dye; striped; checked; printed) |
| `present` | Presentation data: `Look` (icon, colour, tags, prose) on kinds and things, `TagDef`s, `Verb`s (how an action or speech act reads, its icon, and how doing it is said, `phrase`; `verb_of`, `verb_phrase`, `progressive`), `Reason`s (what a refusal code means to the person refused), and phrasers that word requests |
| `interact` | Offers: what an actor might do with a thing (what it affords, and the operations its mods say it is for), weighted, the obvious thing first (its primary interaction); `afforded_around`: everything what is with the actor affords now |
| `population` | `Population` (coarse people by body plan and birth year) and the `base:population` transition; refines near external agents |
| `access` | `permitted(who, thing)`: whether someone may use an object or enter a place; mods that model ownership, tenancy or invitations add forbidding rules (`add_rule`). Normative, not physical: locks are `agency::add_constraint`s |
| `invariant` | The minor/adult invariant; what it had to remove is recorded in the singleton `base:Violations` |
| `calendar`, `rng` | Dates on the timeline; deterministic, keyed randomness, and the world's shared stream, the singleton `base:WorldRng` |

### Extension points

- **Kinds and materials.** Add your components to base kinds and materials with `[[patch]]`, or define your
  own kinds that inherit from them. A clothing mod puts stretch and friction on `base:material/cotton`; a
  cooking mod puts moisture on foods.
- **Per-person state.** Subscribe to `base::Appeared` (a person now exists as an individual: from data, birth
  or refinement) and `base::Leaving` (about to stop existing as one). Keep what is already set: whoever decides
  something about a person (data, a character creator) sets it between `base::create_person` and
  `base::setup_person`, and `Appeared` handlers invent only the rest. An area that lets a creator choose
  offers its choices and sets them through its own interface: the body checks and sets a body's choices
  (`body::chosen::check`, `choose`, kept as `body:Chosen` while it generates); the mind sets the chosen
  personality traits and draws the rest (`worldsim_mind::choose_personality`), then generates the past from it.
- **Actions.** What a mod adds is an affordance:
  `agency::define(sim, ActionDef::new("cooking:fry").of(USE).by(&["cooking:Pan"]).validate(…).duration(…).effect(…))`
  says that things with `cooking:Pan` afford frying, a way of using them; requests are
  `ActionRequest::using("cooking:fry").target(pan)…` (`base:use` with `how`). `by` names the components or tags
  of what affords it; `when(|sim, actor, thing| …)` narrows it further (a workplace of a job the actor holds);
  `by_actor()` lets the actor afford it with no target (crying); `by_others()` keeps the actor out (hitting
  someone); `here()` makes it the place the actor is in, which the request does not name (cooking, with the
  ingredients as targets). `in_hand()` says what affords it is used on one's person (asked for with it lying
  within reach, it is picked up first); `done_in(&[room kinds])` the kinds of room it is done in, the
  likeliest first (done with what affords it on one elsewhere, one goes to such a room of the house or flat
  first, if it has one). The registry refuses a request whose affording thing does not afford it
  (`base:not_afforded`, `base:not_here`) or, for a thing, is out of the actor's reach; everything else is the
  affordance's own validation. A mod defines an operation of its own (no `of`) only for a concept it owns that
  many things share (clothing's putting on). An action runs in steps; each step has a duration and its effects
  happen at its end; return `Step::Continue` for another step. Every entity an action involves goes in
  `targets` (participants, things acted on) or `refs` (what it is about), never in `params`. The player and
  NPCs use the same registry; nothing restricts the player to proposals.
- **Implied steps.** `agency::add_preparation(sim, |sim, actor, req, refusal| -> Option<ActionRequest>)` names
  the step that clears a refusal the area's state causes, when that step is obviously part of what was asked
  (see [who owns what](#who-owns-what)). `agency::act` and `check` plan through it, up to three steps deep, and
  each step is planned again as it comes, so what a step leaves may imply more.
- **What an agent can do at all.** `agency::add_constraint` refuses any request for a reason outside the action
  (the body mod: unconscious, cannot walk, in labor; sexual acts while anyone present fails the invariant
  check); it runs in `check`, at start and every step. `agency::add_pace` multiplies each step's duration
  (injury, illness, late pregnancy slow people down); `agency::pace` is the product. Actions whose steps run by
  the clock (a wait, sleep, a shift, a lesson) are `ActionDef::clock_bound()` and are not stretched.
- **Decisions.** `decide::add_proposer` offers candidate requests for an idle NPC; `decide::add_appraiser`
  adds a term to every candidate's score; the best valid candidate wins. A proposer may label why it proposed
  something (`"purpose": "needs:food"` in params) for its own appraiser. Call `agency::wake(sim, who)` when
  something happens that someone may respond to: someone doing something wakeable (player or NPC) stops only
  if a proposal now outscores carrying on, and sleepers stay asleep. Actions the actor sleeps through
  are `ActionDef::asleep()` (the body has their actor asleep while one runs), and only `agency::rouse` ends
  them: call it for what wakes people (being spoken to, an alarm clock, pain, an urgent bladder, cold).
  Proposers run on every decision of every NPC, so they must be cheap: look things up (`space::contents` is an
  index, queries by component find the few things of a kind) rather than walk places and their contents.
- **Continuous processes.** Keep a `Level`, schedule an event at `rises_to` / `falls_to`, and re-schedule
  whenever the rate changes. Nothing ticks.
- **Speech.** `base:speak` takes `params.act` (a def with `base:SpeechAct`), addressees in `targets`, what it
  is about in `refs`, and content in `params`; it emits `Uttered` and wakes addressees. Base defines no acts:
  every act is the social mod's (`social:act/greet`, `ask`, `assert`, `offer`, `proposition`, `invite_in`, …),
  with `social:ActForce` saying what it does and what it must have to be said at all (`needs`, any one of
  `about`, `prop`, `quality`, `expr`, `item`, `re`, `deed`; `missing` is what the speaker is told without
  it): a question needs something asked, a joke something to joke about, an acceptance something offered or
  asked. A mod that gives acts structured content checks it with
  `builtin::add_speech_validator`; a request it cannot read is refused. Social reads every `Uttered` as an act
  (`social::act`): wording (`social:Said`) in the speaker's voice, from forms in `social:Phrasing` (which may
  name the act defs they are written for, `acts`), naming everyone and everything as the speaker would refer
  to them (`perceive::refer`), and saying an act's deed from that action's own verb (`present::verb_phrase`:
  its `base:Verb.phrase`, or its label and form); each listener's reading, with the feelings, beliefs and
  relationship changes it brings; the moment itself and each reading written into everyone's mind
  (`social::mindlink`); and what the act does elsewhere (`social::effects`: a proposition invites through the
  body, an answer to one consents or declines, an act with `social:HouseholdAct` drives society's households).
  An area that wants something said proposes nothing of its own: it offers state that social reads (society's
  `household::means_to_ask_to_live`, the body's `sex::desire`).
- **Relationships and culture.** `social::ties::tie(sim, a, b)` is a's view of b. `ties::add_attraction_term`
  lets areas that know appearance or hygiene shape attraction (social registers clothing's
  `norms::attraction_term` and the body's odor). Social registers `ties::sexual_interest` with
  `body::sex::add_interest`; NPCs proposition people they are drawn to when they want sex
  (`body::sex::drive`, `interest`, `available`), and wait after asking or being turned down
  (`social:Advances`). Objects get `social:Device { media }` or
  `social:CopyOf { work }` to make works reachable; works are `social:Work` defs, with `mind:CulturalItem`
  where people should already know them.
- **Composing requests.** Give every action a form, `ActionDef::form(Form::new().target("to", &["base:Place"]))`:
  targets with the names a fitting entity has, refs slots in the order they take refs (`.refs(Slot::object("recipe",
  …)).refs(Slot::new("for", …).many())`), and params (`number` with a unit, `text`, `flag`, `time` (a moment on the world's clock, ms), `choice`, `def` of
  entities with given names, `pick` from a choices source). A slot's `role` is the word that joins it to the verb
  when the act reads as a sentence ("to", "into", "for"); what the verb acts on directly has no role and a `hint`
  saying what fits (`Form::object("food", …)`, `Slot::object`). A param a person would never state (how much of a
  meal a dish is, how many servings when cooking for named people) is `Form::implicit` (`implicit = true` in
  data): clients never ask for it, and the action fills it in with `ActionDef::infer(|sim, actor, req| …)`, which
  `agency::check` and `agency::act` run before validation (or the action defaults it when absent). A def chosen
  for a `def` param can carry `base:Form` in data to add its own slots: a speech act whose content is a statement
  declares `components."base:Form" = { params = [{ key = "says", kind = "pick", source = "mind:statements" }] }`.
  Values that live in a mod rather than in entities (statements, frames, memories) are offered with
  `form::add_choices(sim, "mind:statements", |sim, actor| …)`, each a `Choice { value, label, group }`.
  Clients compose only what forms describe and validate it with `check`; an action without a form gets open
  slots, so every action should have one. A refusal's `code` is matched on and its `detail` is for logs; what the
  refused person is told is `Refusal::say`, or else the `base:Reason { code, say }` a mod gives the code in data.
  **Referents:** `refer::add_source(sim, |sim, actor, out| …)` adds what an agent knows of (people met,
  places remembered) to what it perceives, labelled by source: base what is here and carried, and inside
  containers only as far as `perceive::access` says the agent knows what they hold; mind adds the people and
  places a person knows (`"mind:known"`, `"mind:known_place"`), social the people they have a relationship with
  (`"social:tie"`) and what their conversation is about (`"social:topic"`), clothing what the agent wears and
  what shows of what those with them wear (`"clothing:worn"`) and the clothes the agent keeps at home
  (`"clothing:own"`), body the parts of the agent's own body (`"body:own"`), food the recipes they know by heart
  (`"food:known_recipe"`), society the jobs they hold (`"society:job"`).
- **Perception and knowledge.** What a person perceives and knows of anything is a `perceive::Percept`, built by
  views: `perceive::add_view(sim, |sim, observer, seen, p| …)`. Its `name` is how the observer names it on its
  own, from namers ([referring to things](#who-owns-what)); `perceive_all` names each among what is around the
  observer. A view sets or adds to `p.icon`, `p.color`, `p.tags`, its description (`p.say(paragraph)` for what
  one takes in at a glance, the first impression; `p.say_closer(paragraph)` for what one sees on looking
  closer; glance paragraphs come first, each kind in the order the views gave them), facts (`p.glance(key,
  label, value)` for what one takes in at once, `p.detail(…)` for what one sees on looking closer,
  `p.on_body(…, OnBody)` for a mark or sensation in one place on the body; `p.on_body_as` gives it a weight) and
  `p.on_body` (where a worn thing sits: part, feature, layer), and `p.group` (what the thing is among its
  neighbours, for listing things the way people sort them: clothing puts garments and jewelry in the groups of
  `clothing:Presentation`, outerwear first and underwear last). How something looks is written as a
  description, said once, in words people use, with references and colours live in the rich text
  (`base::prose` helps: sentences, articles, "you are"/"she is", and `pick`, a choice among ways of saying a
  thing that is the same for the same thing on every look); facts are states and what one knows, not a list of
  what the description already says. Facts have a namespaced `key` (`"needs:hunger"`) that anything matches on;
  labels and values are rich text for people. A glance fact is what one notices without looking: a cupboard
  standing open, food gone off, how one feels. A view says nothing when there is nothing to say. Who perceives
  themselves gets how they feel: needs (hungry, tired), body (needing to pee, pain, arousal for adults; their
  looks as a description from what is actually there), clothing (warm or cold; how what they wear sits and
  feels, in the description), mind (mood). For others: body (a description: how old they look, height, build,
  hair, skin and figure at a glance; eyes, freckles, teeth, marks and grooming closer; and as facts wounds and
  signs), clothing (a description of what they wear, what shows and how it sits from the observer's vantage, as
  far as `body::appear::add_cover` sources leave each part in view; up close, what shows through it, stains and
  jewelry), base (what they are doing, as far as it is in
  sight; what they carry), mind (feelings, and how they visibly feel), social (bond, how well one knows them, a
  name one is not sure of, what they said they would do, whom they are talking with). Views of another person
  say nothing unless the observer can see them (`perceive::in_sight`), apart from what the observer knows
  (a bond, how well they know them). For things: base (look; closer, its make, weight as an estimate and where
  it came from; the places a place is part of), clothing (colour, role icon and tag, state, how it sits on whoever
  wears it; closer, its fabric), mind (closer, how one feels about it: "You're fond of your black sandals."), food (amount, condition, temperature, category
  icon and tag), society (a price, whose a place is, whether a shop is open, a job by its title and where it is). **Access:** `perceive::add_access(sim,
  |sim, observer, container| -> Option<Access>)` says how much of what is inside something an observer knows
  (`Hidden`, `Known`, `Seen`; the most any source grants wins). Base: the place one is in and oneself are seen;
  other people are hidden; a container is seen by whoever is where it is while it and everything around it is
  open (`closure`), and otherwise known only as far as they remember seeing into it (`Glimpses`: what they saw
  that is still there; `perceive::known_contents`). Society: a shop's goods are seen by anyone in the shop, and
  everyone has looked into the containers of their home when they appear (`views::know_home`). A percept's `inside`
  is what the observer knows is in the thing; clients show only that, and no counts of what is not known.
- **Presentation.** Rich text (`base::rich::Rich`) is a string, a sequence, or a `Span` with any of `text`, `of`
  (children), `ref` (an entity), `icon` (an Iconify name), `color`, `tone` (`good`, `warn`, `bad`, `dim`,
  `accent`), `strong`, `em`, `glow`, `tag`, `tip` (tooltip) and `gauge` (a felt magnitude 0..1). Data writes the
  same structure (`prose = ["A ", { text = "dented", em = true }, " pot."]`). Kinds get a look in data:
  `components."base:Look" = { icon = "mdi:pot", color = "#…", tags = ["food:tag/cookware"], prose = [...] }` (kinds
  inherit it). A colour (`base::rich::Color`, in a span, a look or a percept) is one CSS colour or a pattern of
  several, `{ pattern = "flecked", of = [{ color = "#…", share = 0.6 }, …] }`: the body gives greying hair
  flecked with grey and dyed hair banded with its roots as the observer notices them, clothing heather grey as
  flecked. Tags are defs with `base:TagDef { label, icon, color }`; mods with many kinds present them by a
  property instead (`clothing:Presentation` by garment role, jewelry kind and colour name; `food:Presentation` by
  category). Verbs are presented with `base:Verb { action, with?, label, icon, phrase? }` defs (`with` names a
  speech act or other def the verb fixes; `phrase` is how doing it is said, "get some sleep", "watch something
  on {t0}", when the label and form do not read right), by the mod that owns the action: whatever words an
  action (social's speech, what one sees someone doing) reads it from there, never from a list of other mods'
  action ids. A phraser (`present::add_phraser(sim, |sim, actor, req| -> Option<Rich>)`) words requests whose
  content a mod understands: social words speech acts as the speaker would say them. **Icons** are Iconify icons
  bundled per mod: `node docs/tools/icons.mjs <iconify-json-dir>` writes each mod's `icons.json` with the icons
  its data and code name (and `client/icons.json` for the client's own); the server serves them by name, so
  nothing is fetched from a CDN.
- **Carrying.** Whatever puts something in a person (taking, buying, undressing into one's hands) leaves it
  placed: `carry::settle` gives everything unclaimed a `Carried`, and every reader in `carry` settles first; to
  hand someone something with the choice of hand or bag, call `carry::receive` (or `keep`, which refuses rather
  than make an armful). A mod that places things on a body itself registers `carry::add_placement` (clothing:
  `clothing:Worn` and `clothing:WornJewelry`; body: `body:InHair`). Each mod says how many free hands its actions
  need with `carry::set_hands` (things the request involves, and the bags holding them, do not count against
  it; a hand holding only something small still works); the body adds hands an injury leaves unusable. Code
  that looks for what a person has with them uses `carry::at_hand`, not `space::contents`. `base:take` takes
  into a hand, else into a bag or pocket the thing fits, and takes out of one's own bags, pockets and body;
  `base:put` takes from them too, and into a body part with a `base:Cavity` (whose owner is added to refs, so
  the minor/adult invariant reaches them; a `sexual` cavity makes it sexual); how much fits there is the body
  mod's (`body::carry`). Percepts: a carried thing has `on_body` (the hand, shoulder, `torso`/`upper_back`,
  `torso`/`chest` for an armful, or the cavity's part and feature) and a glance fact `base:carried` ("in your
  left hand", "over her right shoulder"); a person has `base:carrying` (what shows, each with where),
  `base:inside` (for oneself) and `base:hands_full`. Others' held and shouldered things are referents labelled
  `base:held`; what is in their bags, pockets and bodies is not. One knows (`Known`) what is in what one
  carries. Shops with a `society:Till { bag, price_cents, cost_cents }` pack a purchase that will not go in the
  buyer's bags or hands into carrier bags.
- **Interaction.** Everything a thing affords is offered on it (oneself offers what one does with no target;
  the place one is in what it affords whoever is there). `interact::add_offers(sim, |sim, actor, thing, out| …)`
  adds `Offer`s on top: a request involving the thing (or a request plus `at`, the slot the thing fills) with a
  weight, for what the thing is for. Base offers going to a place, talking to a person (and each speech act,
  minus anything the minor/adult invariant forbids), taking things and putting down what one has, putting
  something into a container, and talking about anything; what the actor's decision hooks would consider gains
  weight. The first offer at or above `interact::PRIMARY` is the thing's primary interaction, what a click on it
  does: food is eaten, a garment put on or taken off, goods bought, a toilet used, a place gone to, a person
  talked to, a container opened or closed. A thing with none opens its card. `interact::afforded_around` is
  what everything with the actor affords: themselves, their place, what is there and what they carry (not what
  they only know of elsewhere).
- **Resolution.** Register transitions for your own representations; join `base:population` with a stage if
  you keep per-person state that must be conserved; give children born to a population member the same
  `population::Member`. What members of a coarse population come to know (a song heard of in talk) is kept in
  their minds through `worldsim_mind::learn_coarse` (checked with `knows_coarse`, counted by `prevalence`;
  `member_key` names a member before they exist), and is in their memory once they are refined.
- **Vocabulary.** Declare data-only tags and relations in `[declare]`.

- **Society hooks** (`worldsim-society`). `norms::set_appearance` (how someone looks) and
  `norms::set_compliance` (how much they mind norms) are hooks no mod installs yet; `norms::reassess` judges
  someone's dress again. Any mod reads `norms::judge` and `society:NormBreach`, and adds conduct classes
  (`norms::add_classifier`, or lines in `society:ConductMap`); `sleep` and `eat` are classed from the body
  (`agency::sleeps_through`, `body::ingest::eats`). Society tells the mind what its people go through: a job
  got or lost, eviction, graduating, and a norm broken before others (shame, and disapproval in witnesses). Food installs `business::set_food_value` (kcal per unit) and `business::set_gone_off`
  (what is no longer fit to sell or eat: shops write it off nightly, coarse populations throw it out, both as
  `society:WrittenOff`), receives each shop delivery as `society:Restocked`, and takes over household grocery
  shopping and putting it away with `routine::leave_groceries_to_others`. Putting the shopping away is
  `base:put`, a thing at a time, walking to where each is kept (`business::put_away`). A workplace affords
  working, quitting and applying for a job (`society:work`, `quit`, `apply`, to whoever holds or could take a
  job there); a pupil's classroom attending the lesson (`society:attend`); a pupil's schoolbag
  (`society:Schoolwork`, given on enrolment as `society:item/schoolbag`) homework (`society:study`, done with the bag on one, in one's room, a study or at a table; a
  bag left elsewhere is fetched first); a home
  renting it and moving in (`society:rent_home`, `move_in`); a locked place next to one breaking in
  (`society:force_entry`). Coarse populations eat
  `coarse::home_food` (in the places of `coarse::population_home`) and buy the rest (`society:Consumed`).
  `society:TenancyChanged` announces every change of a dwelling's tenant. Households restock what they keep besides food
  (`society:Supplies` on a dwelling, taken from what it holds at the start unless data sets it). The law limits
  sales of kinds with `society:Restricted` (`min_age`, `prescription`); the health area answers who holds a
  prescription with `business::add_prescription_source`, and until it does nothing prescription-only is sold.
  A shop served by staff other than sellers names their duty (`Shop.duty`, a clinic's dispensary).
  Food's cooking techniques hurt cooks through `worldsim_body::injury::injure` (`food:Technique.hazards`). Social sets
  `household::set_partners` for couples who form (`social::bonds`, from repeated contact, mutual affection and
  attraction) and `household::end_partnership` when they break up; a partner who means to live together
  (`household::means_to_ask_to_live`) asks in conversation (`social:act/invite_to_live`), which grants it
  (`household::invite_to_live`) and lets the other `society:move_in`. Inviting someone in and asking them to
  leave are `household::invite_in` and `ask_to_leave`, driven by `social:act/invite_in` and `ask_to_leave`. Social reads the households, kinship, jobs and classes society declares
  (`social::acquaint`) as everyone's starting acquaintances, for people loaded from data and for people
  refined later, and tells the mind through `worldsim_mind::shared_past_changed`.

- **Food hooks** (`worldsim-food`). Anything is food once its kind has `food:Food` (a setting's groceries
  inherit it with `is_a` from the food mod's kinds, so recipes accept them). Food objects carry a lazily
  evaluated `food:FoodState` that an observer on `base:In` rebases whenever they or their container move;
  read it with `state::state`. Eating (`food:eat`, declared to the body as eating) feeds `worldsim_needs::satiate`, the body's bowel and
  bladder (`basics::ingest`) and its infections (`disease::expose` for microbes naming a body pathogen as
  their `illness`); every meal is `food:Ate` (with the eater's liking and the cook) and anything harmful in
  it `food:Ingested` (doses in CFU, preformed toxins in µg, allergens). Preformed toxins act through the body's
  substances (a microbe's `toxin.substance` names a `body:Drug` def; `pharma::absorb`), and what a food kind
  contains (`body:Contains`, caffeine in coffee) through `pharma::ingest`. Every meal is told to the mind as
  an experience, with how much it was liked; liking takes in what the mind has learned of the dish
  (`worldsim_mind::learned_liking`) beside food's own palate; food-borne illness teaches an aversion (`person::attribute_illness`).
  Recipes and methods are data (`food:Recipe`, `food:Method`); a recipe without a product gets a dish kind
  `food:dish/<name>`.
  Kitchens (`food:Kitchen`, which the kind `base:room/kitchen` carries) nobody in their home or one exit away is
  near become `food:Larder` lots through `food:larder`, conserving mass per kind and store; a kitchen in a coarse
  population's home (`coarse::population_home`, re-checked on `society:TenancyChanged`) stays objects, because
  society's coarse populations eat from it as objects. A fridge or freezer left open (`base:Closure`) keeps
  nothing cold. Food affords eating (`food:eat`, a way of `base:consume`) and, once made, serving
  (`food:serve`); a kitchen, or a place with kitchen things in it (`kitchen::equipped`), affords cooking and
  throwing a dish together to whoever is in it (`food:cook`, `food:improvise`, `here`); something one can write in
  writing a recipe (`food:write_recipe`). Food put in a bin (`base:Bin`) is thrown away (`food:Discarded`).
  `food:cook` takes a dish (a recipe, or a dish under way) and, optionally, whom it is for, the cook
  among them; with nobody named a meal is for the cook and those of the household who would eat now
  (`decide::eaters`), as much as their hunger asks for (`decide::meal_servings`, a serving each at least), and
  a loaf or a stock is made as its recipe makes it. A mealtime calls someone to a meal only until they have
  eaten in it. Food words its requests
  (`present::add_phraser`: "cook goulash for you and Leo"). What tools are matters: a hob's ring power
  (`food:Tool.power_w`) paces work on the hob, what a pan is made of (`food:Cookware` on materials, worse as a
  coating wears) how readily food catches, and a knife's kind and wear how well it chops and how often it slips.
  Made food carries `base:Origin` (the cook, the kitchen, when, and the kinds that went into it), passed on to
  what it is served or made into.
- **Looks** (`worldsim-body` `looks`, `styling`; `worldsim-clothing` `jewelry`). A person's `body:Looks` is
  invented on `Appeared` unless already set (a newborn's from its parents on `Birth`); its vocabulary is data
  (`body:SkinTone` with the natural hair and eye shades that go with it, `body:HairShade`, `body:EyeShade`,
  `body:HairCut`, `body:HairStyle`, `body:Birthmark`, `body:Motif`). Hair length stays in `basics` (where a
  region whose terminal length is under 3 mm is naturally smooth); colour, greying, loss, cut, style and dye
  are closed-form in age and time (dye fades by hair washes and grows out from the roots). Looks are perceived
  in the body's description of a person (`looks::view` gives what of them is in view as words: hair, eyes, skin,
  freckles, moles, marks, teeth, roots, dandruff). Hair accessories are items with
  `body:HairAccessory`, worn in the hair as `body:InHair`. Jewelry is worn at a spot (part and feature) as
  `clothing:WornJewelry`: through a piercing (`clothing:Piercings`, which heal and close), round a finger, the
  neck, a wrist or an ankle (fit from `body:Measurements`). Putting any of these on or taking it off is
  `clothing:put_on` / `clothing:take_off`, the same verbs as garments. Jewelry in a piercing sits under
  whatever is worn over it: garments go on and come off over it. It passes through a garment only when put
  through the fabric on purpose (`clothing:put_on` with `through`), and is then in `WornJewelry.through`; that
  garment cannot come off until it is taken out (an implied step for one's own), and a garment that comes off
  is in no `through`.
- **Body hooks** (`worldsim-body`). Substances (medicines, alcohol, caffeine, nicotine, cannabis, food toxins)
  are `body:Drug` defs: absorption, first-order or saturated clearance, a breakdown product, effects by
  dose addition, tolerance and withdrawal. Anything taken in goes through `pharma::absorb` (or
  `pharma::ingest` for `body:Contains`); items holding them afford taking them (`body:consume`, a way of
  `base:consume`). A toilet affords relieving oneself, and so does oneself where one stands (`body:pee`,
  `poop`); a washer (a sink, a shower) washing; razors, clippers and scissors shaving and cutting hair; hair dye
  dyeing it; a toothbrush brushing teeth; a tattoo machine tattooing; a person (oneself included) having
  their hair done and being tended to, another person being hit or made a move on (affordances of the body's
  `body:touch`, afforded by the person). Menstrual products are
  single pads and tampons (`body:MenstrualProduct { hours, inside }`, sold in packs that hold them): a tampon
  is put into the vagina with `base:put` (it is `base:BodyCare`, so that is not sexual), a pad is put on in
  one's underwear through clothing (`repro::check_pad`, `wear_pad`, `remove_pad`); either is in place
  (`body:Absorbing`) for its hours and thrown away when it comes out; `repro::needs_protection` and `spent`
  are what the area that dresses people reads to change a pad. `Condition` carries
  `intoxication`, `euphoria` and `stimulation` for other areas. `basics::add_odor_source` adds to how a
  person smells (clothing: worn clothes by their dirt); `appear::add_cover` says what of a body an observer
  can see past what covers it. `appear::add_shaping` says how what someone wears changes the shape others
  see (clothing: `clothing:Shapes` on a garment kind, cup sizes added or taken from the bust, lift, the waist
  pulled in: a padded, push-up or minimiser bra, shaping briefs); the description of a person's figure reads it,
  and the wearer is told what their clothes do to it. `measure::sample_sized` draws a frame at a given height and build;
  `measure::height_fraction` is how much of their adult height someone has at an age. Being asleep
  (`sleep`), eating (`ingest`) and sex as a physical thing (`sex`: invitations, consent, engaging) are the
  body's, with interfaces described under [who owns what](#who-owns-what). The body tells the mind of
  deaths, injuries, illness, lost pregnancies and births.
- **Needs.** Needs keeps hunger; eating is the food area's (`food:eat`), which relieves it with
  `worldsim_needs::satiate(sim, who, kcal)` (`kcal_to_sate` says how much would). A bed affords `needs:sleep`,
  which is slept through, so the body has the sleeper asleep, and fatigue follows `body:SleepChanged`;
  `worldsim_needs::going_to_bed` says whether a trip is one needs proposed to get to a bed.

### The minor/adult invariant

The sexual parts of the simulation never involve minors. It is enforced as state, not as a filter:

1. An action is sexual if its def says so (`ActionDef::sexual()`, `SpeechAct.sexual`) or any classifier added
   with `agency::add_sexual_classifier` says so. Then the actor and every entity in `targets` and `refs` must
   pass `invariant::check`, at start and at every step boundary, inside the registry.
2. Components and relations with sexual meaning must be registered with `invariant::guard_component` /
   `guard_relation`. If one is ever added to (or targets) an entity that fails the check, including an entity
   that gains a birth date afterwards, it is removed and recorded in `invariant::Violations`.
3. The check is fail-closed: it passes non-age-bearing things and individuals known to be adults now. Anything
   with `Person` or `Born` and an unknown or under-18 age fails, and so does any population. Fictional
   characters and other age-bearing things carry `Born` so the rule reaches them.

`ADULT_AGE_YEARS` (18) is a constant of the base mod, not data.

## Adding an area as a mod

`mods/needs` is a complete small example. In outline:

1. Create `mods/<id>/mod.toml` (`depends = ["base", …]`, `code = true`) and a crate implementing `Mod`; add it
   to the workspace and to `worldsim_server::code_modules()`.
2. In `register`: register components, tags, relations, and singletons for world-wide state; define actions; add proposers, appraisers, sexual
   classifiers, guards; subscribe to `Appeared`, `Leaving` and action signals; register transitions; insert
   any registry other mods should extend as a resource. Set the world up in `on_new_world` hooks, and derive
   caches from the store in `on_ready` hooks.
3. Put setting content in `data/`: kinds, materials, properties on base defs.
4. Tell the mind what your people go through (`worldsim_mind::experience`), and how your actions feel to
   those who do them, have them done to them or see them (`mind:Reaction` defs in your data); declare actions
   that eat to the body (`body::ingest::declare_eating`) and mark actions slept through `asleep()`. Read
   other areas' state through their interfaces, never their action ids.

## Protocol

WebSocket, one JSON object per text frame. Requests carry `type` and an optional `id`, echoed in the reply.
Entities are numeric ids; anywhere a request takes an entity, a def id string works too. Times are
`{"ms": <ms since 1970 UTC>, "iso": "YYYY-MM-DDTHH:MM:SS"}`. Each request gets one reply, sent after any
pushes it caused.

| Request | Reply |
| --- | --- |
| `{"type":"hello","protocol":1}` | `welcome`: `protocol`, `time`, `mods`, `names` (every component, tag and relation with its kind), `actions` (each `id`, `sexual`, `wakeable`, `form`, and for an affordance `of` (its operation), `by`, `by_actor`, `by_others`, `here`), `kinds` (named param kinds), `verbs` (each `action` (an operation or affordance id), `with`?, `label`, `icon`) |
| `{"type":"time"}` | `time` |
| `{"type":"get","entities":[…]}` | `entities`: each `{"id","def"?,"components":{name: value},"relations":[[name, target]],"inherited"?:[names]}`; `inherited` lists the components it has only through its kind |
| `{"type":"query","with":[names],"in":e?}` | `matches`: ids having every named component/tag, directly in `in` if given |
| `{"type":"control","entity":e}` | `controlling`. The agent becomes externally driven and is watched. Released on `release` or disconnect, when the simulation takes it back |
| `{"type":"options"}` | `options`: proposed requests for the controlled agent (suggestions only) |
| `{"type":"referents"}` | `referents`: `[{"source", "labels", "entity"}]`, what the controlled agent can refer to, in `get` form; `source` is the first of `labels`, every source's label for it (base: where it is; other mods: what it is to the agent, such as `clothing:worn`) |
| `{"type":"perceive","entities":[…]}` | `perceived`: a `Percept` for each: `{"id","name","icon"?,"color"?,"tags"?,"prose"?:[{"text","weight"}],"facts"?:[{"key","label"?,"value","weight","on_body"?}],"access","inside"?,"on_body"?,"group"?:{"key","label","icon"?,"order"}}`, what the controlled agent perceives and knows of it, in rich text (empty fields are left out); `name` is how they would refer to it among everything around them (`perceive::perceive_all`) |
| `{"type":"offers","entity":e}` | `offers`: `[{"request","at"?,"weight","ok","primary"}]`, what the controlled agent might do with it, the obvious thing first |
| `{"type":"map"}` | `map`: `here`, `walk_m_s`, `places` (`[{"id","in"}]`, the places the controlled agent can refer to and those they are within, short of the outermost; `in` is the place holding it when that is listed) and `ways` (`[{"a","b","m"}]`, walking metres between them, `space::ways_between`) |
| `{"type":"screen","entity":e}` | `screen`: `form` (the device's `base:Screen` form, or null) and `sections` (`[{"key","label","icon"?,"how"?,"entries":[{"text","by"?,"at"?,"note"?,"request"?,"seen"?}]}]`), what the device shows the controlled agent (`screen::show`) |
| `{"type":"afforded"}` | `afforded`: `requests`, every way of doing something that what is with the controlled agent affords now, each a request naming what affords it (none for what they or the place they are in affords) |
| `{"type":"phrase","requests":[…]}` | `phrased`: `phrases`, each request in words as the controlled agent would put it (rich text), or `null` |
| `{"type":"icons","names":[…]}` | `icons`: `{name: {"body","width","height"}}` for the Iconify icons the mods ship |
| `{"type":"choices","source":name}` | `choices`: `[{"value","label","group"?}]` for a `pick` param |
| `{"type":"check","request":{…}}` | `checked`: `ok`, or `ok: false` with `code`, `detail` and `say` (what it means to the agent, if any mod says). Validates without acting, after inferring implicit params; a request that can be done once the steps it implies are done is `ok` |
| `{"type":"act","request":{"action","how"?,"targets","refs","params"},"interrupt":bool}` | `accepted`, or `refused` with `code`, `detail` and `say` |
| `{"type":"advance","until":"input","ms":n?}` | Runs until a controlled agent must act (or `ms`, at most 30 days). `advanced`: `time`, `events`, `halts`, `awaiting` |
| `{"type":"advance","until":"time","ms":n}` | Runs exactly `ms`; controlled agents left idle stay idle |
| `{"type":"watch"/"unwatch","entities":[…]}` | `watching` |
| `{"type":"creator"}` | `creator`: everything the character creator offers, as data with labels (colours, icons): `plans` (body plans people have: `id`, `def`, `label`, default `pronouns` index, `anatomy`, adult `height` mean/sd/min/max in mm, `growth` `[[age, fraction of adult height]]`, `given_names`), `pronouns` (`label`, `set`), `age` (`min`, `max`, `adult`), `build` (body mass index range and `words`), `hair_lengths` (`mm`, `label`), `textures`, `skin`, `hair`, `eyes`, `cuts`, `styles`, `freckles`, `birthmarks` and `motifs` (with `sites`), `traits` (personality: `key`, `label`, `low`, `high`, `about`, `min`, `max`), `family_names`, `households` (to join: `name`, `home`, `members` with ages) and `vacancies` (to rent: `label`, `rent`, `rent_cents`, `deposit_cents`) |
| `{"type":"create","spec":{…}}` | `created`: `entity`, `name`, `percept` (how they perceive themselves) and `past` (as `past`). Makes a person the way the world makes anyone: each area checks and sets what the spec chooses before they appear, through its own creation interface (`body::chosen::check` and `choose`, `base:Pronouns`, `worldsim_mind::choose_personality`, `household::settle_newcomer`), and every mod invents the rest. Spec fields, all optional: `seed` (varies what is left to chance), `plan`, `pronouns` (an offered set), `age`, `given`, `family`, `height_mm` (now), `bmi`, `hair_mm`, `skin`, `hair` (natural shade), `eyes` (one or two), `texture`, `cut`, `style`, `dye` (`{"shade": e or null}`), `freckling`, `birthmarks` and `tattoos` (`[{"def","part","feature"}]`, replacing what would be drawn; tattoos for adults only), `personality` (`{trait: score}`), `home` (`{"kind":"none"}`, `{"kind":"household","household":e}` to join one and move into its home, `{"kind":"dwelling","dwelling":e}` to rent a vacant home as a new household, arriving with the deposit and two months' rent from outside). The person is this connection's draft until it `control`s them; drafts are discarded when it disconnects |
| `{"type":"discard","entity":e}` | `discarded`: removes a draft of this connection with everything they had and undoes a tenancy taken for them |
| `{"type":"past","entity":e?}` | `past`: `past` is `{story, people}` (rich text: the story in paragraphs, told in order from their earliest memories to where they live now; the people of the world in it), the generated past of the controlled agent or of a draft of this connection, as they would recount it (`worldsim_mind::recount`); `null` before their mind is set up |

Pushes: `signals` (`{"time","signals":[{"signal": name, "data": …}]}`, every observable signal since the last
push, to every connection) and `changes` (`{"time","entities":[…],"gone":[ids]}`, watched entities whose state
changed, in `get` form). Errors are `{"type":"error","message"}`.

### The web client

`client/` is served by `worldsim-server serve`. It plays one person in first person and shows only what that
person perceives and knows, from percepts, in their terms; raw components are read only for how things nest
and which slots they fit, and appear only in the inspector. Everything updates in place from `changes` and
`signals`; nothing is a log. A section with nothing in it is not shown.

Every thing reads and behaves the same way wherever it appears and whoever's it is (one's own coat, someone
else's jeans, a person, a place): its icon and its name in its colour, then what one takes in at a glance (its
unlabelled glance facts) as a quiet line, and labelled glance facts ("talking with …") a line each. A person or a
place also shows its first impression (its glance paragraphs); the whole description, first impression then what one
sees on looking closer, is on its closer look. Everything the player
can refer to is perceived, so nothing shows by a name they do not know. A colour is written legibly at a contrast of
at least 7:1 (`js/color.js`) and never on a light patch: as it is where it reads on the dark surfaces; otherwise
either filled in as itself behind words in a light tint of it (black, navy, burgundy), or written lighter, whichever
moves it less in lightness, and only as far as it must. A pattern of colours is drawn as itself (specks, streaks,
a gradient or bands along the words, root or top first, stripes, checks, a print), in the words or in their fill,
each of its colours made legible and all of them the same way. A person's colour is that of what they wear over their torso
(clothing), a place's its kind's (base data: homes, shops, streets, greens). Identical things side by side are one
entry with a count; things whose percepts give a group are listed under the group's heading.

Things are acted on where they are. Pointing at a thing shows its closer look beside it after a moment (name, tags,
glance facts, every way of acting on it as alike buttons, description and details, what the player knows is inside
it; for oneself, how one looks and one's past as a story); clicking does its primary interaction, or opens its closer look when it has none; right-clicking, the look
button (an eye), a long press or a tap on a touch screen pins the closer look, which on a narrow or touch screen is a
sheet from the bottom; the look button closes a closer look it has pinned. Dragging a thing (with a mouse once it moves, on a touch screen after a long press) puts it
where it is dropped: into a container, onto a person, onto oneself (taking it), into the place (putting it down);
what a drop does is an offer the server makes for that pair, checked as it hovers (`js/drag.js`). A container
shows its name, whether it stands open (the `base:open` or `base:closed` fact), and its open or close button; when
it does not stand closed and the player sees in it or remembers it from when they last looked (marked so), it is a
box holding what they know is in it, and otherwise it is as compact as any other thing, with nothing shown for its
contents: what they remember of a closed one is on its closer look. A thing with a
`base:Screen` has a button to use it, which shows the device as itself (`js/device.js`): a phone held in the hand
with a keyboard on its screen, a laptop with its keyboard, a television; its apps are the ways it affords being used,
their content what `screen` gives (a feed, the works it plays, each chosen by tapping it), and an app that needs
something said is typed on the device's keyboard into the same structured composer as below.

The screen has one structure:

- **Top bar**: the clock and date, what the player is doing in words with how far along it is, Carry on (Space)
  while doing something, Wait (`W`) and the Map (`M`). Wait opens beside the button: for hours and minutes
  (typed or stepped), until a time of day on a chosen day, or for someone (or anyone) until they arrive, leave or
  are done, the choices from the wait's form (`js/time.js`); being addressed cuts any wait short.
- **You** (left): how the player feels and their state; what they have with them, each where it is (in a hand,
  over a shoulder, inside them), a bag as a container; and what they are wearing, as an outfit by clothing's groups,
  the outermost of each first, with what is in the pockets under each. Dropping a thing here takes it.
- **Here** (middle): the places this one is within, its name and glance facts, its description, and the ways out
  (with the walk when it is a minute or more) beside Somewhere else…, which opens the map. Then what was said to the
  player by someone no longer here; the people here as cards (their first impression, what they are doing and said, Answer when it was to
  the player, Talk); what is around, containers as containers; and who left just now. Dropping a thing here puts it
  down.
- **Map** (`js/map.js`): the places the player knows (`map`) laid out so that distances on the page follow
  walking distances (classical scaling, then stress majorization, as the world has no coordinates), places within
  others drawn inside them where opened out (always the one the player is in). Choosing a place, on the map or by
  finding it in the list, shows the walk there, the way through the places they know, Go there and its closer look.
- **Composer** (bottom): typing a verb and a space switches to building its request as a sentence
  (`cook [recipe] for [whom]`), the active part's candidates as buttons and Tab moving to the next part; What
  you can do (or focusing it) lays out the verbs the player can do now: each way of doing something that what
  is with them affords (`afforded`), speech when there is someone to talk to, and every other operation that
  something they know of fits. What affords a verb is chosen only from what the server says affords it. A time is
  typed as people say it ("18:30", "7am", "tomorrow 9:15"). Talking to someone picks what to say from a menu of the
  speech acts their offers name, the most fitting first.

On a narrow screen the You and Here panels are one at a time, chosen with tabs, and popovers are sheets.

A refusal shows where the player asked for what it refuses: beside the thing clicked, the button pressed or
where something was dropped, and above the composer only for an act composed there. An offer that needs
nothing more said is done without passing through the composer. The inspector (`I`) is the omniscient view of anyone or anything,
kept visibly apart and naming everything by its own name.

The character creator (`js/creator.js`, `openCreator(app)`; reached from choosing who to play) makes a new person
to play in steps, every choice a button, swatch or slider with "chance" (the world decides) and "surprise me":
name from suggestions (typing optional), body plan, pronouns, age, height, build; skin, natural hair colour, eyes,
hair texture, length, cut, how it is worn, dye, freckles, birthmarks and tattoos placed on the body; a home to
join, rent or none, and personality. The last step `create`s them and shows them as they know themselves, their
description and their generated past; Reroll makes someone else from the same choices, Begin plays them.

## Open

- **Perception.** Clients can read the whole world and every observable signal; the web client keeps its
  first-person views to percepts and referents, and the omniscient inspector apart. The `signals` feed itself
  is not yet filtered by what a player may know, which would also bound its size in a large world. What one
  knows is in a container is what one last saw there (`closure::Glimpses`); the mind could hold it as memory
  that fades, which it does not yet. What others are doing is known from what one sees and what they said
  they would do; inferring it (her shift starts at nine, she always walks the children to nursery) is not done
  yet. A name once known is not yet forgotten. Nothing yet opens or blocks sight
  beyond the place one is in (`perceive::add_sight` is where mirrors, windows and walls would go).
- **Rooms.** The town's homes and buildings are authored room by room and stay fine; buildings with a
  `base:Layout` (the flats of Elm Estates) are coarse until someone external comes near. Authored rooms could
  fold too once whatever references them (assigned bedrooms, privacy) is kept on the building.
- **Ownership.** Things, homes and businesses are owned (`society`), and `base::access::permitted` answers
  who may use or enter what. Areas that look for things to use (food, beds, clothes) must filter by it; the
  needs seed does.
- **Scale.** Routing is Dijkstra over the place graph and decisions search a few hops; hierarchical routing and
  resolution policies beyond "near an external agent" come with real variable resolution.
- **WASM.** Mods are linked Rust crates. The boundary is kept WASM-shaped, but no ABI exists yet.
- **Saves.** A save loads only into the build and mods that made it; carrying saves across changed mods or
  versions is not done yet. A run continued from a save does not repeat the uninterrupted run step for step
  where code depends on the order queries visit entities ([saving](#saving-and-loading)). Saving in the
  background needs `fork` (Unix); elsewhere the server saves only when it stops.
- **Targets.** Built and tested on x86-64 Linux only; aarch64 (Raspberry Pi Zero 2 W) is not yet built.
