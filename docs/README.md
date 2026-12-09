# Documentation

User-facing documentation for hyprmcsr.

Contributing with an AI agent? Start with [`../AGENTS.md`](../AGENTS.md);
canonical helpers and traps live in [`ARCHITECTURE.md`](ARCHITECTURE.md).

## Domain layer (read first for run semantics)

- [GLOSSARY.md](GLOSSARY.md) — run/tool/window terms (RSG, wall, boat-eye, tall,
  E-counter, pie/legend, Hermes, Ninjabrain, …).
- [DOMAIN.md](DOMAIN.md) — run phases, split vocabulary, state-machine mapping,
  SRC RSG vs MCSR Ranked.
- [TOOLS.md](TOOLS.md) — tool landscape + the exact Toolscreen tall-mode
  mechanics and the Linux/#64 mapping.
- [COMPLIANCE.md](COMPLIANCE.md) — Rules v8 → hyprmcsr/projector consequences and
  open questions.

## Engineering / parity

- [ARCHITECTURE.md](ARCHITECTURE.md) — canonical projector helpers, the
  duplication traps to avoid and the pre-change checklist.
- [manual/README.md](manual/README.md) — ported user guide (Hyprland setup,
  installation, CLI, usage, configuration), adapted from the archived
  Relacibo/hyprmcsr docs.
- [CONFIG.md](CONFIG.md) — profile/repository schema, state files, deprecated
  fields, defaults and atomic-write rules.
- [DAEMON.md](DAEMON.md) — typed RPC protocol, daemon methods, events, errors
  and the GUI flows.
- [MIGRATION.md](MIGRATION.md) — switching from the Bash toolkit and rollback.
- [JINGLE.md](JINGLE.md) — what was reviewed in Jingle and which resize/mode
  behaviour was adopted or deliberately not copied.
- [PACKAGING.md](PACKAGING.md) — `.deb`/AppImage build and release checklist.

The project overview is [../README.md](../README.md).
