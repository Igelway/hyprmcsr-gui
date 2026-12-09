# AGENTS.md — hyprmcsr (Rust)

Always-on map for AI agents and contributors: detail lives in `docs/`, this file
is a router, not a knowledge store. Delete a line here once it no longer changes
a decision.

## Read before touching domain code

[`docs/GLOSSARY.md`](docs/GLOSSARY.md) → [`docs/DOMAIN.md`](docs/DOMAIN.md) →
[`docs/COMPLIANCE.md`](docs/COMPLIANCE.md). For the projector or a mirror, also
[`docs/TOOLS.md`](docs/TOOLS.md#2-toolscreen-tall-mode-mechanics) §“Toolscreen
tall-mode mechanics”.

Snapshot **2026-12-08**: MCSR **Rules v8** (`mc.sr/rules`), MC **1.16.1**.
Research issue <https://github.com/Igelway/hyprmcsr-gui/issues/69>. Do **not**
post to issues/PRs, and do **not** commit/push without an explicit order.
`ISSUES.md` and `ISSUES_DRAFT.md` are local, unversioned planning aids — do not
commit them.

## Commands (repo root, Rust 1.85)

```sh
just check                       # what CI runs: fmt --check, clippy -D warnings, test, canonical guard
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

Docs-only change: run the link/path check, not the full build (see
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) §Verify).

## Authority

1. MCSR Rules v8 and the legal-mod list (`mods.tildejustin.dev`) are the source
   of truth.
2. YouTube/community guides are pedagogy, not authority.
3. Separate **rule** from **community practice**; mark unknown items `open`.

## Invariants (do not regress)

- **Panes are display-only.** Magnify the player’s own framebuffer; no OCR /
  pixel classification / derived facts (§A.10.6).
- **Resets only from player input.** No time-/file-/screen-driven resets
  (§A.10.5). Safe Reset stays key-driven.
- **Never interact with resetting mods after gameplay starts** (§A.8.13).
  Reading Hermes/legacy state only as a human-check replacement (§A.8.14).
- **`boat-eye = 384×16384` is the only out-of-bounds resolution** (§A.10.4.b);
  `.tall` (350×750) is a different, in-bounds mode.
- **One SeedQueue + one resetting instance** (§A.9.4); SeedQueue cap 30.
- **Ninjabrain ≤ v1.5.2**, API display-only, no interpretation (§A.11.7).
- **Ranked ≠ SRC submission**; keep instances/profiles separate.
- **Projector geometry is computed only in `crates/core/src/projector.rs`; the
  GUI only draws.** Do not recompute rects, offsets or placement in the GUI.

## Single sources of truth — do not duplicate

| Concept | Canonical location (`crates/core`) |
|---|---|
| Projector source rects / placement | `projector.rs`: `sources`, `widget_specs`, `place`, `control` |
| EyeZoom `30 × min(1300,H)` strip | `projector::eye_zoom_rect` |
| Region ↔ mode mapping | `projector::reference_to_mode` / `mode_to_reference` |
| Offset / anchor placement | `projector::scaled_offset`, `projector::anchored_dst` |
| Game-reserve policy | `projector::reserved_game_rect` (via `game_rect`) |
| virtualOutput inheritance | `config::effective_virtual_output` |
| GUI scale / client options | `projector::effective_gui_scale`, `max_gui_scale`, `ClientOptions` |

- **DON’T** copy a formula into a second `crates/gui` module → **DO** call the core
  helper. Is it private, widen it in core (`pub(crate)`/`pub`), never copy.
- **DON’T** add a second literal for an existing geometry value → **DO** extend
  the helper and its drift test.
- `scripts/check-canonical.sh` enforces this and runs in `just check`.

## Where to look

| Topic | Document |
|---|---|
| Terms / vocabulary | [`docs/GLOSSARY.md`](docs/GLOSSARY.md) |
| Run phases, state mapping | [`docs/DOMAIN.md`](docs/DOMAIN.md) |
| Rules v8 → consequences | [`docs/COMPLIANCE.md`](docs/COMPLIANCE.md) |
| Tools, tall-mode mechanics | [`docs/TOOLS.md`](docs/TOOLS.md) |
| Config contract, projector | [`docs/CONFIG.md`](docs/CONFIG.md) §Projector |
| Canonical helpers + traps | [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) |
| Daemon RPC | [`docs/DAEMON.md`](docs/DAEMON.md) |

## Code map (symbols, not line numbers)

Line numbers go stale; use these symbols.

- `crates/core` — config, paths, state engine, Hyprland IPC, modes, observer,
  RPC. Projector in `src/projector.rs`, config in `src/config.rs`, mode switch
  in `src/modes.rs`, `src/state_machine.rs` = `WALL_SCREEN` / Loading / Hermes.
- `crates/hyprmcsr` — CLI commands plus the per-profile daemon.
- `crates/gui` — native Iced GUI; draws with core projector helpers, derives
  nothing itself.
- `crates/viewer` — the boat-eye viewer that polls `projector.json`.

Crate layout: see [`README.md`](README.md) → “For contributors”.

## Working agreement

- Run `just check` before you finish; fix, do not bypass.
- Changed a canonical helper? Update `docs/ARCHITECTURE.md` and its drift test
  together.
- Replace a wrong line instead of appending a correction.
- After ~3 failed attempts, stop and report the output.
