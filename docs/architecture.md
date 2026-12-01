# Architecture

How worldsim is put together, and how to add an area (cooking, clothing, disease, …) as a mod. The
current requirements are the Claude Doc versions; `docs/requirements.md` is out of date.

## Layout

| Path | Crate | What it is |
| --- | --- | --- |
| `crates/engine` | `worldsim-engine` | Zero-core engine: scheduler, data store, mod host, resolution contract |
| `mods/base` | `worldsim-base` | Base mod: the shared world substrate every area builds on |
| `mods/needs` | `worldsim-needs` | Seed of the needs area (hunger, fatigue); a worked example of an area mod |
| `mods/mind` | `worldsim-mind` | Minds: one graph of items, statements in frames and per-person traces (ACT-R activation); emotion and mood, personality, likes, mental health, sleep and dreams, perception into memory, generated pasts. Its crate docs are the API other areas build on |
| `mods/society` | `worldsim-society` | Society: money, ownership and access, businesses and shops, jobs, school, households and families, rent and bills, routines, norms and laws, with aggregate forms for coarse populations |
| `mods/body` | `worldsim-body` | The body: injury and blood, disease (within-host loads, transmission through air, droplets, hands and objects, sex, blood), medicines and other substances (alcohol, caffeine, nicotine, cannabis, food toxins: intoxication, hangover, tolerance, withdrawal, habits), chronic conditions, menstrual cycle, conception, pregnancy, birth, sex with consent as participation, bladder, bowel, hygiene, hair, and body measurements in mm for clothing; population-level incidence, prevalence, pregnancies, births and deaths as a stage of `base:population`. `Condition` summarises a body for other areas |
| `mods/food` | `worldsim-food` | Food: ingredients whose state changes over time (temperature, spoilage flora, pathogens and toxins, staling), spoilage by storage, ingredient-level stocks and shopping through the economy, a library of multi-step recipes with substitutions, improvised and written recipes, cooking skill, eating with portions, satiety, nutrition and tastes; household stocks at coarse resolution (`food:larder`) |
| `mods/social` | `worldsim-social` | Social: the act space every utterance is built in, wording in each speaker's voice (no language model), conversations and owed replies, each listener's own interpretation (cues, context, relationship, beliefs, what is on their mind through the mind API), relationships with reputation and gossip, culture and media (works with authored and generated content, characters, copies and devices, posts, in-jokes), NPC social choices, and coarse social networks and spread as a stage of `base:population` |
| `mods/clothing` | `worldsim-clothing` | Clothing and appearance: garments placed on bodies by landmark levels and girths read from `body:Measurements` (fit with no geometry: slipping, riding up, spilling, gaping, bursting, off the shoulder, tied round the waist, under a belly), what shows and what each viewer sees from where (`clothing:Seen`, `clothing:ExposureChanged`), dressing and adjusting actions, jewelry through clothing, laundry, wear and damage, warmth, dress codes and norm hooks, wardrobes drawn per person from data, and a garment library |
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
picks who to play; `?server=ws://host:port` points a client served from elsewhere at a server). With every mod, the town (20 individuals) runs
14 simulated days in about 14 s (about 4,300 events/s in release builds on a desktop) and peaks at about 81 MB resident;
with its populations refined (50 individuals) about 31 s and 102 MB. See `docs/running.md`.

## The engine

The engine knows nothing about people, places or any setting. Everything goes through `Sim`:

- **Scheduler.** There is no tick. `sim.on_event(name, handler)` registers an event kind;
  `sim.schedule(at, kind, subject, arg)` / `schedule_in` / `cancel`. `sim.advance(Until::Time(t))` runs every
  event up to `t`; `Until::Halt { limit }` stops early when a handler calls `sim.halt(reason, subject)`. The
  engine does not decide how time moves: drivers do (the server advances to the player's next decision, or by
  an amount). `sim.clock()` gives code without `&Sim` (flecs observers) the current time.
  `sim.set_profiling(true)` records wall time per event kind, signal handler (`signal X -> mod`) and decision
  hook (`propose mod#i`, `appraise mod#i`); `sim.timed(label, f)` adds a span; `run --profile` prints them.
- **Data store.** `sim.world` is a flecs world. Components, tags and relations get stable names:
  `sim.component::<T>("mod:Name")`, `sim.tag::<T>(…)`, `sim.relation::<T>(…)`, or `sim.runtime_id(name, kind)` for
  vocabulary with no Rust type. `sim.names` maps names to ids and serde forms; `sim.defs` maps def ids
  (`"town:place/park"`) to entities; `sim.entity_json(e)` dumps everything named on an entity.
- **Signals and resources.** `sim.emit(value)` / `sim.subscribe::<T>(…)` is synchronous typed pub/sub between mods.
  `sim.observable::<T>("mod:Name")` also forwards a signal type to protocol clients. `sim.insert_res` / `res` /
  `res_mut` hold one value per type: this is how a mod exposes a registry for other mods to extend.
- **Mod host** (`modhost`). A mod is a directory with `mod.toml` and optional `data/`:

  ```toml
  id = "cooking"          # namespace of everything the mod registers or defines
  version = "0.1.0"
  depends = ["base"]      # loaded first
  code = true             # a code module with this id must be linked into the binary
  ```

  Mods load in dependency order: code registers, then data loads; then every `on_ready` hook runs in the same
  order. Code modules implement `modhost::Mod` (`id`, `register(&mut Sim)`) and are listed in
  `worldsim_server::code_modules()`.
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
components."needs:Food" = { kcal = 450.0 }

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
6. Deleting a container leaves its contents nowhere. Move contents first (`base::remove_person` does).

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

## The base mod: the shared substrate

Areas meet through these, not through each other.

| Module | Provides |
| --- | --- |
| `life` | `Person`, `Born` (age is derived, never stored), `PersonName`, `Name` (display only), `ADULT_AGE_YEARS`; signal `Birth { child, mother, father }`, emitted by whoever creates a newborn |
| `body` | Data-defined `BodyPlan`s: trees of parts of a `PartKind`, each with named features (landmarks such as `areola`, `inframammary_fold`, `waist`). Parts are entities that inherit from their kind |
| `space` | `Place`, the exclusive `(In, container)` relation (places nest, things are in places, containers or people), `Exits` with walking distances, routing (`route`, and `distances` to many targets from one search); `contents` (an index kept by observers, cheap to call). `In` does not fragment flecs tables (one table per container cost megabytes), so it is not in an entity's type: read it with `container`, not by iterating the type |
| `matter` | `Item`, `Material`, `(MadeOf, material)`, `Mass` (mg), `Volume` (µl), `Container`, and `Stock` to fill containers from data |
| `quantity` | `Level` (a number changing at a rate between events, evaluated lazily, with predicted threshold crossings), `Mag` and `compare` for order-of-magnitude judgements |
| `agency` | `ActionDef` / `ActionRequest` / `act` / `interrupt` / `wake` / `rouse`; signals `ActionStarted`, `ActionCompleted`, `ActionFailed`, `ActionInterrupted` |
| `decide` | NPC decision hooks; external control; `AWAITING_INPUT` halts |
| `builtin` | `base:wait`, `base:go`, `base:take`, `base:drop`, `base:put`, `base:speak`; data-defined speech acts; signals `Moved`, `Uttered` |
| `form` | `Form`: the shape of an action's requests (target slots, refs, params), for clients composing them; `base:Form` on a def extends the form of an action that takes that def; `Choices` sources for `pick` params |
| `refer` | Referents: what an agent can name in a request (here, carried, nearby; mods add what it knows) |
| `perceive` | Views: what an agent perceives of something in front of it (appearance, what shows, whom it recognises), from the mods that own that state |
| `population` | `Population` (coarse people by body plan and birth year) and the `base:population` transition; refines near external agents |
| `access` | `permitted(who, thing)`: whether someone may use an object or enter a place; mods that model ownership, tenancy or invitations add forbidding rules (`add_rule`). Normative, not physical: locks are `agency::add_constraint`s |
| `invariant` | The minor/adult invariant |
| `calendar`, `rng` | Dates on the timeline; deterministic, keyed randomness |

### Extension points

- **Kinds and materials.** Add your components to base kinds and materials with `[[patch]]`, or define your
  own kinds that inherit from them. A clothing mod puts stretch and friction on `base:material/cotton`; a
  cooking mod puts moisture on foods.
- **Per-person state.** Subscribe to `base::Appeared` (a person now exists as an individual: from data, birth
  or refinement) and `base::Leaving` (about to stop existing as one).
- **Actions.** `agency::define(sim, ActionDef::new("cooking:fry").validate(…).duration(…).effect(…))`. An action
  runs in steps; each step has a duration and its effects happen at its end; return `Step::Continue` for
  another step. Every entity an action involves goes in `targets` (participants, things acted on) or `refs`
  (what it is about), never in `params`. The player and NPCs use the same registry; nothing restricts the
  player to proposals.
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
  are `ActionDef::asleep()`, and only `agency::rouse` ends them: call it for what wakes people (being spoken
  to, an alarm clock, pain, an urgent bladder, cold). Proposers run on every decision of every NPC, so they
  must be cheap: look things up (`space::contents` is an index, queries by component find the few things of
  a kind) rather than walk places and their contents.
- **Continuous processes.** Keep a `Level`, schedule an event at `rises_to` / `falls_to`, and re-schedule
  whenever the rate changes. Nothing ticks.
- **Speech.** Speech acts are defs with `base:SpeechAct` (`base:act/greet`, `ask`, `tell`, `flirt`, …).
  `base:speak` takes `params.act`, addressees in `targets`, what it is about in `refs`, and content in
  `params`; it emits `Uttered` and wakes addressees. Wording is generated from the act by whoever presents it.
  A mod that gives acts structured content checks it with `builtin::add_speech_validator`; a request it
  cannot read is refused. The social mod reads every `Uttered` as an act (`social::act`): give a speech act
  def `social:ActForce` to say what it does, and readings, wording (`social:Said`) and relationship effects
  follow; a form in `social:Phrasing` may name the act defs it is written for (`acts`). Speech-act feelings
  belong to interpretation: an area that reads utterances registers `worldsim_mind::add_speech_reader`, and
  for what it reads a `mind:Reaction` on the speech act gives only the speaker's own feeling (social reads
  every utterance it can parse, so listeners feel only their own reading).
- **Relationships and culture.** `social::ties::tie(sim, a, b)` is a's view of b. `ties::add_attraction_term`
  lets areas that know appearance or hygiene shape attraction (social registers clothing's
  `norms::attraction_term` and the body's odor). Social registers `ties::sexual_interest` with
  `body::sex::add_interest`, which is what makes NPCs proposition each other. Objects get `social:Device { media }` or
  `social:CopyOf { work }` to make works reachable; works are `social:Work` defs, with `mind:CulturalItem`
  where people should already know them.
- **Composing requests.** Give every action a form, `ActionDef::form(Form::new().target("to", &["base:Place"]))`:
  targets with the names a fitting entity has, an optional `refs` slot, and params (`number` with a unit,
  `text`, `flag`, `choice`, `def` of entities with given names, `pick` from a choices source). A def chosen for
  a `def` param can carry `base:Form` in data to add its own slots: a speech act whose content is a statement
  declares `components."base:Form" = { params = [{ key = "says", kind = "pick", source = "mind:statements" }] }`.
  Values that live in a mod rather than in entities (statements, frames, memories) are offered with
  `form::add_choices(sim, "mind:statements", |sim, actor| …)`, each a `Choice { value, label, group }`.
  Clients compose only what forms describe and validate it with `check`; an action without a form gets open
  slots. **Referents:** `refer::add_source(sim, |sim, actor, out| …)` adds what an agent knows of (people met,
  places remembered) to what it perceives, labelled by source: mind adds the people and places a person
  knows (`"mind:known"`, `"mind:known_place"`), social the people they have a relationship with
  (`"social:tie"`) and what their conversation is about (`"social:topic"`), clothing what the agent and those
  with them wear (`"clothing:worn"`) and the clothes the agent keeps at home (`"clothing:own"`), body the
  parts of the agent's own body (`"body:own"`).
- **Perception.** `perceive::add_view(sim, |sim, observer, seen, out| …)` adds `Fact { label, value, group }`s:
  clothing says what is worn and what shows from the observer's vantage, body what of the body shows (build,
  hair, wounds, dressings and scars, pallor, signs of illness, pain, intoxication, pregnancy, smell), as far as
  `body::appear::add_cover` sources (clothing, from the same vantage) leave each part in view, mind whether the observer
  recognises someone, how they feel about them or a thing and how a person visibly feels, social the
  relationship as the observer sees it and whom the person is talking with. First-person clients show
  these instead of the seen entity's components.
- **Resolution.** Register transitions for your own representations; join `base:population` with a stage if
  you keep per-person state that must be conserved; give children born to a population member the same
  `population::Member`. What members of a coarse population come to know (a song heard of in talk) is kept in
  their minds through `worldsim_mind::learn_coarse` (checked with `knows_coarse`, counted by `prevalence`;
  `member_key` names a member before they exist), and is in their memory once they are refined.
- **Vocabulary.** Declare data-only tags and relations in `[declare]`.

- **Society hooks** (`worldsim-society`). Clothing installs `norms::set_appearance` and calls `norms::reassess`
  after a change of dress; mind installs `norms::set_compliance` and, with social, reads `norms::judge` and
  reacts to `society:NormBreach`; any mod adds conduct classes (`norms::add_classifier`, or lines in
  `society:ConductMap`). Food installs `business::set_food_value` (kcal per unit) and `business::set_gone_off`
  (what is no longer fit to sell or eat: shops write it off nightly, coarse populations throw it out, both as
  `society:WrittenOff`), receives each shop delivery as `society:Restocked`, and takes over household grocery
  shopping and putting it away with `routine::leave_groceries_to_others`. Coarse populations eat
  `coarse::home_food` (in the places of `coarse::population_home`) and buy the rest (`society:Consumed`).
  `society:TenancyChanged` announces every change of a dwelling's tenant. Households restock what they keep besides food
  (`society:Supplies` on a dwelling, taken from what it holds at the start unless data sets it). The law limits
  sales of kinds with `society:Restricted` (`min_age`, `prescription`); the health area answers who holds a
  prescription with `business::add_prescription_source`, and until it does nothing prescription-only is sold.
  A shop served by staff other than sellers names their duty (`Shop.duty`, a clinic's dispensary).
  Food's cooking techniques hurt cooks through `worldsim_body::injury::injure` (`food:Technique.hazards`). Social sets
  `household::set_partners` for couples who form (`social::bonds`, from repeated contact, mutual affection and
  attraction) and `household::end_partnership` when they break up; couples then move in together through
  `society:act/invite_to_live`. Social reads the households, kinship, jobs and classes society declares
  (`social::acquaint`) as everyone's starting acquaintances, for people loaded from data and for people
  refined later, and tells the mind through `worldsim_mind::shared_past_changed`.

- **Food hooks** (`worldsim-food`). Anything is food once its kind has `food:Food` (a setting's groceries
  inherit it with `is_a` from the food mod's kinds, so recipes accept them). Food objects carry a lazily
  evaluated `food:FoodState` that an observer on `base:In` rebases whenever they or their container move;
  read it with `state::state`. Eating (`food:eat`) feeds `worldsim_needs::satiate`, the body's bowel and
  bladder (`basics::ingest`) and its infections (`disease::expose` for microbes naming a body pathogen as
  their `illness`); every meal is `food:Ate` (with the eater's liking and the cook) and anything harmful in
  it `food:Ingested` (doses in CFU, preformed toxins in µg, allergens). Preformed toxins act through the body's
  substances (a microbe's `toxin.substance` names a `body:Drug` def; `pharma::absorb`), and what a food kind
  contains (`body:Contains`, caffeine in coffee) through `pharma::ingest`. Mind adds liking terms with
  `person::add_liking_source`; food-borne illness teaches an aversion (`person::attribute_illness`).
  Recipes and methods are data (`food:Recipe`, `food:Method`); a recipe without a product gets a dish kind
  `food:dish/<name>`.
  Kitchens (`food:Kitchen`) nobody is near become `food:Larder` lots through `food:larder`, conserving mass
  per kind and store; a kitchen in a coarse population's home (`coarse::population_home`, re-checked on
  `society:TenancyChanged`) stays objects, because society's coarse populations eat from it as objects.
- **Body hooks** (`worldsim-body`). Substances (medicines, alcohol, caffeine, nicotine, cannabis, food toxins)
  are `body:Drug` defs: absorption, first-order or saturated clearance, a breakdown product, effects by
  dose addition, tolerance and withdrawal. Anything taken in goes through `pharma::absorb` (or
  `pharma::ingest` for `body:Contains`); items holding them are used with `body:consume`. `Condition` carries
  `intoxication`, `euphoria` and `stimulation` for other areas. `basics::add_odor_source` adds to how a
  person smells (clothing: worn clothes by their dirt); `appear::add_cover` says what of a body an observer
  can see past what covers it.
- **Needs.** `worldsim_needs::satiate(sim, who, kcal)` relieves hunger for eating another mod models, and
  `kcal_to_sate` says how much would; `needs:eat` stays the whole-item eating of plain `needs:Food` things.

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
2. In `register`: register components, tags, relations; define actions; add proposers, appraisers, sexual
   classifiers, guards; subscribe to `Appeared`, `Leaving` and action signals; register transitions; insert
   any registry other mods should extend as a resource.
3. Put setting content in `data/`: kinds, materials, properties on base defs.
4. Test against the fixture pattern in `mods/base/tests` or the full world through `worldsim_server::load_world`.

## Protocol

WebSocket, one JSON object per text frame. Requests carry `type` and an optional `id`, echoed in the reply.
Entities are numeric ids; anywhere a request takes an entity, a def id string works too. Times are
`{"ms": <ms since 1970 UTC>, "iso": "YYYY-MM-DDTHH:MM:SS"}`. Each request gets one reply, sent after any
pushes it caused.

| Request | Reply |
| --- | --- |
| `{"type":"hello","protocol":1}` | `welcome`: `protocol`, `time`, `mods`, `names` (every component, tag and relation with its kind), `actions` (each `id`, `sexual`, `wakeable`, `form`) |
| `{"type":"time"}` | `time` |
| `{"type":"get","entities":[…]}` | `entities`: each `{"id","def"?,"components":{name: value},"relations":[[name, target]],"inherited"?:[names]}`; `inherited` lists the components it has only through its kind |
| `{"type":"query","with":[names],"in":e?}` | `matches`: ids having every named component/tag, directly in `in` if given |
| `{"type":"control","entity":e}` | `controlling`. The agent becomes externally driven and is watched. Released on `release` or disconnect, when the simulation takes it back |
| `{"type":"options"}` | `options`: proposed requests for the controlled agent (suggestions only) |
| `{"type":"referents"}` | `referents`: `[{"source", "labels", "entity"}]`, what the controlled agent can refer to, in `get` form; `source` is the first of `labels`, every source's label for it (base: where it is; other mods: what it is to the agent, such as `clothing:worn`) |
| `{"type":"perceive","entities":[…]}` | `perceived`: `[{"id", "facts": [{"label","value","group"?}]}]`, what the controlled agent perceives of each |
| `{"type":"choices","source":name}` | `choices`: `[{"value","label","group"?}]` for a `pick` param |
| `{"type":"check","request":{…}}` | `checked`: `ok`, or `ok: false` with `code` and `detail`. Validates without acting |
| `{"type":"act","request":{"action","targets","refs","params"},"interrupt":bool}` | `accepted`, or `refused` with `code` and `detail` |
| `{"type":"advance","until":"input","ms":n?}` | Runs until a controlled agent must act (or `ms`, at most 30 days). `advanced`: `time`, `events`, `halts`, `awaiting` |
| `{"type":"advance","until":"time","ms":n}` | Runs exactly `ms`; controlled agents left idle stay idle |
| `{"type":"watch"/"unwatch","entities":[…]}` | `watching` |

Pushes: `signals` (`{"time","signals":[{"signal": name, "data": …}]}`, every observable signal since the last
push, to every connection) and `changes` (`{"time","entities":[…],"gone":[ids]}`, watched entities whose state
changed, in `get` form). Errors are `{"type":"error","message"}`.

### The web client

`client/` is served by `worldsim-server serve`. It plays one person in first person: the top bar holds the
clock, what the player is doing and time control (continue until the player must act, or wait an amount:
waiting is `base:wait`, so being addressed wakes the player); panels show the player (levels as gauges, what
they carry, body parts with any state, every other component grouped by mod), their place (people present with
what they are doing, holding and last said; things grouped and counted, nested in containers) and what calls
for attention (speech addressed to them, ways out, the proposals an NPC would weigh). Everything updates in
place from `changes` and `signals`; nothing is a log. The composer at the bottom builds any request from the
action forms: verbs (one per speech act for `base:speak`), then slots filled by typing with completion or by
clicking anything on screen, checked live. The inspector (`I`) is the omniscient view of anyone or anything,
kept visibly apart. State from mods the client does not know is shown generically: `Level`s as gauges, times
as times, records as key/value grids, uniform lists as tables; base fields holding entities as links.

## Open

- **Perception.** Clients can read the whole world and every observable signal; the web client keeps its
  first-person views to the player's place, referents and perception views, and the omniscient inspector
  apart. The `signals` feed itself is not yet filtered by what a player may know, which would also bound its
  size in a large world.
- **Ownership.** Things, homes and businesses are owned (`society`), and `base::access::permitted` answers
  who may use or enter what. Areas that look for things to use (food, beds, clothes) must filter by it; the
  needs seed does.
- **Scale.** Routing is Dijkstra over the place graph and decisions search a few hops; hierarchical routing and
  resolution policies beyond "near an external agent" come with real variable resolution.
- **WASM.** Mods are linked Rust crates. The boundary is kept WASM-shaped, but no ABI exists yet.
- **Targets.** Built and tested on x86-64 Linux only; aarch64 (Raspberry Pi Zero 2 W) is not yet built.
