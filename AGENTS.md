# AGENTS.md — hyprmcsr (Rust)

**Read before touching domain code:**
[`docs/GLOSSARY.md`](docs/GLOSSARY.md) → [`docs/DOMAIN.md`](docs/DOMAIN.md) →
[`docs/COMPLIANCE.md`](docs/COMPLIANCE.md). For anything involving mirrors,
window regions, boat-eye or the projector, also read
[`docs/TOOLS.md`](docs/TOOLS.md) §“Toolscreen tall-mode mechanics”.

Snapshot: **2026-12-05**, MCSR **Rules v8** (`mc.sr/rules`), MC **1.16.1**.
Research issue: <https://github.com/Igelway/hyprmcsr-gui/issues/69>. Do **not**
post to issues/PRs or commit/push unless explicitly asked.

## Authority

1. MCSR Rules v8 and the legal-mod list (`mods.tildejustin.dev`) are the source
   of truth.
2. YouTube/community guides are pedagogy, not authority.
3. Separate **rule** from **community practice**; mark unknown items `open`.

## Build / test

Run from the repository root (Cargo workspace, Rust 1.85):

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Docs-only changes need link/`file:line` checking, not a full build.

## Invariants (do not regress)

- **Panes are display-only.** Magnifying the player’s own framebuffer is fine;
  OCR / pixel classification / derived facts are forbidden (Rules v8 §A.10.6).
- **Resets only from player input.** No time-, file- or screen-driven resets
  (§A.10.5). Safe Reset stays key-driven.
- **Never interact with resetting mods after gameplay starts** (§A.8.13).
  Reading Hermes/legacy state is allowed only as a performant human-check
  replacement / aesthetic (§A.8.14).
- **`boat-eye = 384×16384` is the single out-of-bounds resolution** (§A.10.4.b).
  Do not add a second out-of-bounds mode. hyprmcsr `tall` (350×750) is a
  different, in-bounds mode.
- **One SeedQueue instance + one resetting instance** (§A.9.4); SeedQueue cap
  is 30 queued seeds.
- **Ninjabrain ≤ v1.5.2**, API display-only, no interpretation (§A.11.7).
- **Ranked ≠ SRC submission**; keep instances/profiles separate.

## Code map

- `crates/core/src/state_machine.rs:9` — `WALL_SCREEN` (SeedQueue wall).
- `crates/core/src/state_machine.rs:12-18` — loading screens incl. `class_435`.
- `crates/core/src/state_machine.rs:89` — `hermes_transition` (mode/binds/cursor).
- `crates/core/src/state_machine.rs:166-203` — Hermes vs legacy state paths and
  `has_hermes_jar`.
- `docs/CONFIG.md:173-174` — `tall` 350×750, `boat-eye` 384×16384 / −0.9375.
