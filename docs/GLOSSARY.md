# Glossary — Minecraft 1.16.1 Any% Glitchless RSG & MCSR Ranked

> **Snapshot:** 2026-12-05 · **Rules:** MCSR Rules **v8** (`mc.sr/rules`,
> source `Minecraft-Java-Edition-Speedrunning/rules`) · **MC version:** 1.16.1
> · **Research issue:** [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69)
>
> Authority order: Rules v8 and the legal-mod list (`mods.tildejustin.dev`) win.
> YouTube/community text is pedagogy, not authority. Entries marked **practice**
> are community usage, not rule text. Entries marked **open** are unverified.

Related: [DOMAIN.md](DOMAIN.md) · [TOOLS.md](TOOLS.md) · [COMPLIANCE.md](COMPLIANCE.md).

---

## Run model

| Term | Meaning | Source |
|---|---|---|
| **RSG** | Random Seed Glitchless. The category: a random world, no glitches, kill the Ender Dragon. | Rules v8 §B (Random Seed Ruleset), `rules.typ:632+` |
| **Any% Glitchless** | The speedrun.com category; 1.16.1 is the de-facto version. Run ends when the end poem begins or the player enters the exit portal. | Rules v8 §1.1.1, `rules.typ:911` |
| **Run phases** | `wall → overworld → nether → stronghold → end`. See [DOMAIN.md](DOMAIN.md) for the split vocabulary. | domain model, this doc |
| **Splits** | Phase boundaries reported by external tools (PaceMan, OBS, wall). Hermes deliberately does **not** define splits (“no interpretation”). | Hermes philosophy, issue #69 §2 |
| **IGT / RTA** | In-Game Time / Real Time. RSG timing starts on **world load** (1.16.1); IGT excludes pauses and loading, RTA does not. | Rules v8 §1.1.2 `rules.typ:923`, §A.5.1 `rules.typ:296`, §A.5.4–A.5.7 |
| **filtered seed** | MCSR Ranked seed: the seed filter guarantees a playable overworld type and nether. Overworld and nether are filtered from **independent** seeds. | Ranked wiki <https://wiki.mcsrranked.com/> (via issue #69 §4) |
| **RNG standardization** | Ranked normalizes barter order, drops, blaze timing, stronghold layouts, dragon behaviour, etc. | Ranked wiki (via issue #69 §4); **practice/reference, verify against wiki** |
| **Elo** | Ranked rating. Ranks Coal → Iron → Gold → Emerald → Diamond → Netherite; monthly phases, Playoffs, decay for top 150. | <https://mcsr.info/ranked/rating-and-rules> (via issue #69 §4) |
| **divine (travel)** | A 1.16 RSG travel/stronghold strategy that does **not** require learning the full world seed, explicitly allowed by B.2.2.a. Not viable in Ranked because overworld/nether are independent filtered seeds. | Rules v8 §B.2.2.a `rules.typ:643`; Ranked wiki |
| **blind** | A prediction/travel made with fewer measurements than a confident triangulation. Ninjabrain exposes a “blind” stream (Toolscreen consumes `/api/v1/blind/events`). “First blind portal” is a Ranked-standardized behaviour. | `Toolscreen/src/features/ninjabrain_api.cpp:26`; Ranked wiki (open for exact semantics) |
| **E-counter** | The F3 debug line that counts rendered entities (`E: …`) at the top-left. Used for entity/mob counting. | vanilla F3; captured by Toolscreen at `(14,38)` 23×7, see [TOOLS.md](TOOLS.md#toolscreen-tall-mode-mechanics) |
| **pie / legend** | The vanilla **debug profiler** pie chart (`Shift+F3`), bottom-right: a pie plus a two-column legend. Not Ninjabrain. | issue #69 §5.3; `Toolscreen/src/config/default.toml:424-448` |

## Tools / mods

| Term | Meaning | Source |
|---|---|---|
| **wall** | SeedQueue's wall screen (`me.contaria.seedqueue.gui.wall.SeedQueueWallScreen`): the grid of queued worlds used while resetting. | `crates/core/src/state_machine.rs:9` |
| **SeedQueue** | Replaces multi-instancing: one client generates/queues worlds, shows the wall, locks and resets. Max **30 queued seeds**; requires Atum + SpeedrunAPI. | <https://github.com/contariaa/seedqueue>; issue #69 §3.1 |
| **Hermes** | Raw state output mod: `state.json` plus world/play logs. Philosophy: **no interpretation**. | `crates/core/src/state_machine.rs:166-203`; issue #69 §3.1 |
| **State Output / legacy** | The older `wpstateout.txt` state file (Hermes supersedes it). | `crates/core/src/state_machine.rs:170-172`, `:124-139` |
| **Atum** | World creation/reset/preview (“golden boots”), F3-pause on load. A *resetting mod* (must not be used after gameplay starts). | <https://github.com/DuncanRuns/atum>; Rules v8 §A.8.13 `rules.typ:520` |
| **StandardSettings** | Resets settings on new world from `config/mcsr/standardsettings.json`; F3 pause on load; pie directory. | <https://github.com/KingContaria/StandardSettings>; issue #69 §3.1 |
| **SpeedRunIGT** | In-game RTA/IGT timer, auto start/pause, `record.json`. | <https://github.com/RedLime/SpeedRunIGT>; Rules v8 §A.5.13 `rules.typ:345` |
| **Ninjabrain Bot** | Bayesian stronghold calculator (eye throws, confidence, boat mode, API). Legal **up to v1.5.2**; API may be used for **display only**, no extra interpretation. | Rules v8 §A.11.7.a `rules.typ:597-598`; <https://github.com/Ninjabrain1/Ninjabrain-Bot> |
| **boat-eye** | Ender-eye measuring technique: the game window is resized to the one allowed out-of-bounds resolution (**384×16384**) so the thrown eye fills the tall framebuffer. In hyprmcsr: mode `boat-eye` with `sensitivity: -0.9375`. | `docs/CONFIG.md:172`; Rules v8 §A.10.4.b `rules.typ:562` |
| **tall** | hyprmcsr mode for a narrow tall window (default **350×750**) used for reading F3. Distinct from `boat-eye` (384×16384). Toolscreen's “tall” equivalent is its **EyeZoom/Preemptive** modes at 384×16384. | `docs/CONFIG.md:171`; `Toolscreen/src/config/default.toml:499-510` |
| **EyeZoom** | Toolscreen mode + magnifier: 384×16384 game window plus a pixel-grid magnifier around the crosshair for sub-pixel eye alignment. | `Toolscreen/src/config/default.toml:80-104, 499-510`; see [TOOLS.md](TOOLS.md#toolscreen-tall-mode-mechanics) |
| **waywall** | Nested Wayland compositor: resize, region mirrors, sensitivity switching, Ninjabrain hosting, rebinds, boat-eye helpers. Closest Linux prior art. | <https://github.com/tesselslate/waywall>; issue #69 §3.2 |
| **resetti** | X11 predecessor to waywall. | <https://github.com/tesselslate/resetti> |
| **Toolscreen** | Windows-only DLL-injection mirror/overlay/EyeZoom tool. Prior art for the viewer, **not portable**. | <https://github.com/jojoe77777/Toolscreen>; [TOOLS.md](TOOLS.md) |
| **MCSR Fairplay / ModCheck** | Anti-cheat/verification packaging; ModCheck installs the legal mod set. | <https://github.com/tildejustin/modcheck>; issue #69 §3.1 |
| **Jingle** | Single-instance utility: clear worlds, borderless, submission packaging, OBS link, PaceMan, safe/quick reset. | <https://github.com/DuncanRuns/Jingle> |

## Viewer / window terms

| Term | Meaning | Source |
|---|---|---|
| **mirror** | A named crop of the game framebuffer drawn, magnified, at a fixed place on screen. Declarative: capture region + output region + scale + color key. | `Toolscreen/src/config/default.toml:305-448`; see [TOOLS.md](TOOLS.md#toolscreen-tall-mode-mechanics) |
| **E Counter mirror** | Capture `23×7` at `topLeftViewport (14,38)`, nearest-neighbour ×8, placed relative to `centerViewport` at `(362,169)`. | `Toolscreen/src/config/default.toml:305-317` |
| **pieLeft / pieRight** | Hard-coded anchors for the vanilla debug-profiler legend columns: `x = W − 92` (left) / `x = W − 36` (right), `y = H − 220`. Not computed from Ninjabrain. | `Toolscreen/src/common/utils.cpp:3099-3102`, `src/render/mirror_thread.cpp:2377-2382` |
| **anchor** | Placement rule: `topLeft`, `topRight`, `center`, `bottomLeft`, `bottomRight`, `pieLeft`, `pieRight`, each optionally suffixed `Viewport` (game rect) or `Screen` (monitor). | `Toolscreen/src/common/utils.cpp:3082-3107`; [TOOLS.md](TOOLS.md#toolscreen-tall-mode-mechanics) |
| **virtual output** | A headless monitor (e.g. 384×16384) the game is moved onto so region capture can see the full boat-eye framebuffer. **Legality open** under A.10.4.b. | issue #69 §5.3; [COMPLIANCE.md](COMPLIANCE.md) |
