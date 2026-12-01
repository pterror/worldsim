# Requirements

Status: draft for review. Everything here was stated or confirmed by the user, except §8, which is a proposal still awaiting a decision.

## 1. What it is

- A world simulation, not a game built around a premise.
- NPCs are full people: deep, varied and not repetitive. Nothing is one-dimensional or flat.
- The player can do anything.
- The world is grounded: it follows how the real world works (economies, bodies, social norms and so on).
- Breadth is mandatory. The design models the world broadly. It must not tunnel-vision on a few systems and build everything on them.

## 2. Player

- The player plays in first person, as one agent among many.
- First person never restricts the simulation. The world runs whether or not the player is watching, and NPCs have the same range of actions as the player.

## 3. Content

- The default setting is the modern-day world.
- NSFW content is an ordinary part of the world, just as it is in real life. It is one part of life among the rest, not a focus and not a separate system bolted on.
- Children, families and schools are present and simulated with the same depth as everything else.
- Invariant: the sexual parts of the simulation never involve minors. No NPC or player sexual behavior with or between minors, and no sexual content about minors. This is enforced as an invariant of the simulation, not as a content filter.

## 4. Modularity

- The engine knows nothing about any setting. Setting content (places, objects, jobs, laws, norms and so on) is data.
- Systems are content too, written as code. There is no fixed core list of systems.
- Anyone can write mods.
- The core is mods too: the engine is only the scheduler, the data store, the mod host and the resolution contract (§5). Everything else, including the base game, is a mod.

## 5. Scale and resolution

- The world scales without limit.
- Being lazy about performance is forbidden.
- Population-level and statistical behavior stays correct at every scale.
- Variable resolution applies in general, with no fixed tiers. Anything can be represented at whatever levels of detail suit it.
- The engine defines only the contract for changing resolution: refining into more detail and coarsening into less, where neither step may create or destroy what the coarser representation tracks. The engine defines no levels itself.
- Each mod defines its own representations, at whatever resolutions it supports, and the transitions between them under that contract.

## 6. Time

- The engine is agnostic about how time advances. The user prefers turn-based play, but that preference is not a reason to drop generality.

## 7. Interface

- The medium is text.
- The interface is not a transcript. It uses what modern UI design has worked out instead of a scrolling log.
- It may run on any platform.

## 8. Stack (proposal, undecided)

The stack is to be decided from the requirements. Proposed:

- Engine: Rust. It gives native performance without garbage-collector pauses, a mature WebAssembly host, and it compiles to WebAssembly so the whole thing can also run in a browser.
- Mods: WebAssembly modules, which are sandboxed, near-native in speed and can be written in any language. Declarative data sits alongside them for content.
- The simulation and the UI are separate programs that talk over a defined protocol. The first client would be built with web technology (browser, or desktop via Tauri).
