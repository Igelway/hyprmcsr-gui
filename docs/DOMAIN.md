# Domain model — 1.16.1 Any% Glitchless RSG and MCSR Ranked

> **Snapshot:** 2026-12-05 · **Rules v8** (`mc.sr/rules`) · **MC 1.16.1** ·
> Research issue: [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69)
>
> This is the conceptual layer the engineering docs assume but never define.
> Read with [GLOSSARY.md](GLOSSARY.md), [TOOLS.md](TOOLS.md),
> [COMPLIANCE.md](COMPLIANCE.md). Every claim is a rule, a code reference, or is
> marked **practice/open**.

---

## 1. What the run is

- **Category:** Any% Glitchless, Random Seed (RSG) on the `1.16–1.19` board;
  runners overwhelmingly play **1.16.1**.
- **Objective:** enter the End, kill the Ender Dragon, and finish when the end
  poem begins or you enter the exit portal — Rules v8 §1.1.1 `rules.typ:911`.
- **Timing:** RSG starts **on world load** — Rules v8 §1.1.2 `rules.typ:923`,
  §A.5.1 `rules.typ:296`. IGT via SpeedRunIGT (§A.5.13 `rules.typ:345`); RTA is
  also shown.
- **Why it is reset-heavy:** a fast run is largely a seed lottery. SeedQueue +
  Atum make resetting cheap; the wall is where most time is spent.

## 2. Phases and split vocabulary

```
RESET / WALL        SeedQueue wall; lock a seed or reset (player input only)
  │ world load      timer starts (IGT), Hermes state flips to in-world
  ▼
OVERWORLD           spawn → wood/food → iron → lava → flint → obsidian → portal
  ▼
NETHER              bastion (Housing/Stables/Bridge/Treasure) → gold/barter
                    → fortress → blaze rods → return portal
  ▼
STRONGHOLD          eye throw(s) → boat-eye measurement → Ninjabrain → travel
                    → enter stronghold
  ▼
END                 one-cycle / zero-cycle → dragon → exit portal / end poem
```

Split names seen in practice: `wall`, `overworld`, `nether`, `bastion`,
`fortress`, `stronghold`, `end`, plus reset counters. **Practice:** split
boundaries are tool/runner conventions, not rules. Hermes intentionally emits
raw state, not splits (`crates/core/src/state_machine.rs:166-203`), so hyprmcsr
must derive “phase” from state, never assume Hermes gives it.

## 3. Code ↔ domain mapping (`crates/core/src/state_machine.rs`)

| Code | Domain meaning |
|---|---|
| `WALL_SCREEN = "me.contaria.seedqueue.gui.wall.SeedQueueWallScreen"` (`:9`) | SeedQueue **wall** (reset phase). Entering it = force `normal` mode, binds off, centre cursor (`:100-105`). |
| `LOADING_SCREENS` incl. `class_435` (`:12-18`) | Intermediary/loading screens used to detect world transitions; a loading screen with a world = force `normal`, binds on (`:107-110`). |
| `hermes_transition` (`:89`) | Rules for world change → force `normal` + binds on; wall entry → normal/off/centre; loading → normal/on; gameplay (no screen) → binds on. |
| `hermes_state_path` → `hermes/state.json` (`:166-168`) | Hermes state output. |
| `legacy_state_path` → `wpstateout.txt` (`:170-172`) | Legacy State Output. |
| `detect_source` (`:177-193`) | `hermes-*.jar` (excluding `hermes-core*`) makes Hermes authoritative; else `state.json`; else legacy file. |
| `has_hermes_jar` (`:195-203`) | Hermes detection over `mods/`. |
| `legacy_transition` (`:124-139`) | `wall` → normal/off/centre; `generating,0` → normal/on; pause/screen → centre cursor. |
| `docs/CONFIG.md:171-172` | `tall` = 350×1080 in the default template (350×750 also common); `boat-eye` = 384×16384 with `sensitivity: -0.96875`. |

The observer watches the Minecraft root
and drives these transitions. Its outputs are **mode changes and bind toggles**,
never world resets (§4.3).

## 4. SRC RSG vs MCSR Ranked

Both use the same client screens and the same state machine, but the *semantics*
differ. Ranked is **not** eligible for speedrun.com; keep separate instances.

| Aspect | SRC Any% RSG | MCSR Ranked |
|---|---|---|
| Seed | random | **filtered**, same seed for both runners |
| Nether | derived from world seed | **independent** filtered seed → divine travel does not work |
| Participants | solo | two runners, separate identical worlds, first valid completion wins |
| RNG | vanilla | **standardized** (barter, drops, blaze, strongholds, dragon; 2nd eye never breaks; forced perch) — Ranked wiki |
| Mod set | legal-mod list | whitelisted Ranked environment (non-listed mods crash) |
| Objective | end poem / exit portal | same completion, ranked rules **plus** SRC Any% Glitchless |
| Rating | leaderboard time | Elo, ranks, seasons, playoffs |

Sources: issue #69 §4 (Ranked wiki <https://wiki.mcsrranked.com/>,
<https://mcsrranked.com/guidelines>, <https://mcsr.info/ranked/rating-and-rules>);
Rules v8 §B; `docs/CONFIG.md:172` for the shared boat-eye resolution.

**Design consequence:** a profile/mode model must not leak Ranked assumptions
(divine travel, vanilla RNG) into SRC mode, and must not assume SRC freedom in
Ranked. See [COMPLIANCE.md](COMPLIANCE.md) §Open questions.

## 5. What the state machine may and may not do

The state observer is legal only as a **performant replacement for a human
check** or for aesthetics, and only if it does not create an advantage
(Rules v8 §A.8.14.a `rules.typ:522`). Concretely:

- Legitimate: read `state.json`/`wpstateout.txt` to know wall/loading/in-world,
  drive mode + binds, centre the cursor, show splits.
- Forbidden: reset from time/file/screen, or interact with resetting mods after
  gameplay starts (§A.10.5 `rules.typ:567-569`, §A.8.13 `rules.typ:520`).
- Forbidden: screen-read pixels for an advantage (§A.10.6 `rules.typ:572`).
  Magnifying the player's own framebuffer is a **display**, not a screen read —
  see [COMPLIANCE.md](COMPLIANCE.md) and issue #64.

## 6. Related issues

- [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69) — this research.
- #64 — Linux viewer (regions, virtual output, recording). The compliance
  constraints in [COMPLIANCE.md](COMPLIANCE.md) apply to it directly.
