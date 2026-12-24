# Rules-v8 compliance map — hyprmcsr and the projector

> **Snapshot:** 2026-12-05 · **Rules v8** (`mc.sr/rules`, source
> `Minecraft-Java-Edition-Speedrunning/rules`) · **MC 1.16.1** · Research issue:
> [#69](https://github.com/Igelway/hyprmcsr-gui/issues/69)
>
> The **Rule** column is the rule text (paraphrased; line refs point into the
> v8 `rules.typ` used for this snapshot). The **Consequence** column is what it
> means for hyprmcsr / the #64 projector. **Practice** rows are community usage,
> not rule text, and are flagged. Verify against `mc.sr/rules` before relying
> on any row.

Related: [GLOSSARY.md](GLOSSARY.md) · [DOMAIN.md](DOMAIN.md) ·
[TOOLS.md](TOOLS.md).

---

## 1. Run definition and timing

| Rule | Meaning (v8) | Consequence for hyprmcsr / projector |
|---|---|---|
| **1.1.1** `rules.typ:911` | Run completes when the end poem begins or the player enters the exit portal. | “Run active” ends at the end poem/exit; the state machine should not require a manual stop. |
| **1.1.2** `rules.typ:923` | RSG starts on **world load**; set-seed starts on first input. | hyprmcsr is RSG-only; a world-load transition must be treated as the timing start, not the first key. |
| **1.2.1–1.2.3** `rules.typ:926-928` | <13 min IGT ⇒ world files + logs + past-attempt evidence + retime; <10 min adds 5 previous worlds + gameplay audio. | The projector/tooling must not interfere with the submission bundle or the recording; the 5-previous-worlds rule interacts with SeedQueue (§A.7.8.a). |
| **A.5.1** `rules.typ:296` | Timing begins on world load or first input per category. | Do not pause/alter the timer path; SpeedRunIGT is authoritative IGT (§A.5.13). |
| **A.5.13** `rules.typ:345` | If SpeedRunIGT is used, its time is the IGT. | Treat `record.json` as the timing source; do not compute a competing IGT for submission. |

## 2. Video / submission evidence

| Rule | Meaning (v8) | Consequence |
|---|---|---|
| **A.2.1** `rules.typ:174` | Every run needs a permanently available video. | The projector must not replace the recording; OBS/OBS-capture remains required. |
| **A.2.2** `rules.typ:178` | Video must be continuous, not segmented, always showing the run. | A recording of the projector panes must not be the sole capture; the real game window + F3/timer must stay visible. |
| **A.2.5** `rules.typ:182-187` | Video starts before world generation (Atum/screens exceptions). | SeedQueue/Atum resets must be captured before generation. |
| **A.2.8** `rules.typ:195` | Acceptable quality; in-game text readable. | Magnified panes are fine **in addition**; do not downscale the recorded game text. |
| **A.2.9** `rules.typ:199-203` | Hotbar, “Game Paused”, toasts, SpeedRunIGT timer must be visible. | Fullscreen (not tall-only) must remain the recorded view. |
| **A.2.10** `rules.typ:205` | Chat visible/legible; chat setting Shown or Commands Only. | Do not crop chat in the recorded view. |
| **A.2.11** `rules.typ:206-212` | F3 shown during or after the run, before first quit; relevant text legible. | The E-counter/profiler panes are display aids; they do **not** replace the required F3 screen in the recording. |
| **A.6.1** `rules.typ:389` | Submission description must include the seed. | hyprmcsr may *assist* by surfacing the seed after the run, but must not learn it during the run (§B.2.2). |
| **A.6.2** `rules.typ:391-395` | Mark run F3 if F3/its hotkeys are used (incl. StandardSettings `f3PauseOnWorldLoad`). | Tools that force F3 features must keep the F3 marking honest. |
| **B.1.1** `rules.typ:635` | Seed input box must be blank (Atum/Vanilla). | SeedQueue/Atum config must not preset a seed. |
| **B.1.2** `rules.typ:637` | Do `/seed` after the run, show it in the video. | After completion only — never during the run. |

## 3. Mods, builds, injection

| Rule | Meaning (v8) | Consequence |
|---|---|---|
| **A.8.2.c** `rules.typ:488` | Fabric API must **not** be used. | Do not depend on Fabric API; SeedQueue/StandardSettings use SpeedrunAPI, not Fabric API. |
| **A.8.4.c/e** `rules.typ:494-499` | Custom GLFW must be in `legal-dlls.csv`; the waywall GLFW patch is allowed. | Linux users must run a tracked GLFW build; a “is your GLFW legal?” check is a valid feature. |
| **A.8.5** `rules.typ:504-505` | Only builds listed in `legal-builds.csv` are legal. | Any mod-bundling feature must pin/verify legal builds, not “latest”. |
| **A.8.13** `rules.typ:520` | Resetting mods (Atum, SeedQueue, Hermes, WorldPreview, StandardSettings, …) must not be interacted with after gameplay starts. | The state observer may read state; it must **not** drive Atum/SeedQueue after start. |
| **A.8.14** `rules.typ:521-528` | Mod-output files may not be read after gameplay starts, **except** as a performant human-check replacement / aesthetic, not for advantage. | Reading `state.json`/`wpstateout.txt`/`record.json` for mode/binds/splits is allowed; deriving a run advantage is not. |
| **A.8.14.b** `rules.typ:526` | Conditional reset functionality (Safe Reset, Reset Before 20s) is allowed. | Player-input-driven reset helpers are allowed; automatic resets are not (§A.10.5). |
| **A.8.16** `rules.typ:534` | DLL injection allowed only for whitelisted DLLs, with an allowed LibLogger; program-independent DLLs (OBS/Discord) generally allowed. | On Linux there is no DLL injection; do not port Toolscreen’s injection model. |
| **A.8.19** `rules.typ:539-540` | Java agents / debugger attach banned (Flap exception). | No Java-agent-based state extraction. |

## 4. Multi-instance and resets

| Rule | Meaning (v8) | Consequence |
|---|---|---|
| **A.7.8 / A.7.8.a** `rules.typ:428-429` | 5 previous world files usually ⇒ 6 total, same instance; with SeedQueue, also submit worlds generated after the run. | SeedQueue integration must not delete/relocate world files the submission needs. |
| **A.9.4** `rules.typ:550` | If SeedQueue is used: only **one** SeedQueue instance and **one** concurrent resetting instance. | hyprmcsr must enforce/detect one SeedQueue + one resettter; do not spawn extra instances. |
| **A.10.5** `rules.typ:567-569` | Resets only from player input; no automatic/time/file/screen resets. | Safe Reset must be key-driven; the daemon must never reset on a timer or a watcher event. |

## 5. Input, macros, screen reading

| Rule | Meaning (v8) | Consequence |
|---|---|---|
| **A.10.1** `rules.typ:553` | One game input ↔ one key, one key → one input. | Audit custom/multi-action binds and mode hotkeys; no chord-to-one-action. |
| **A.10.2** `rules.typ:555` | Rebinds must be to buttons (no scroll). | Reject scroll-wheel binds. |
| **A.10.4.a** `rules.typ:560-561` | Resize macros may use unlimited resolutions **within** monitor bounds (1 px outside tolerated on Linux). | `tall`/window presets inside the monitor are fine. |
| **A.10.4.b** `rules.typ:562` | **One** resolution outside bounds, up to **16384** px width/height. | `boat-eye = 384×16384` is that one resolution; do not add a second out-of-bounds mode. |
| **A.10.4.c** `rules.typ:563` | No restriction on *when* resize macros run during the run. | Resizing during the run is allowed (this is what makes boat-eye legal mid-run). |
| **A.10.4.d** `rules.typ:564` | Toggle-sprint macros allowed in all versions. | The only sanctioned non-resize macro; everything else is banned during the run. |
| **A.10.5** `rules.typ:567-569` | (see §4) resets only from player input; file/screen reading to reset banned. | Wall/mode automation must not reset worlds. |
| **A.10.6** `rules.typ:572` | No program/macro that screen-reads (or listens to audio) for an **advantage** (biomes, F3 text, enchants, inventory…). | Magnifying the player’s own framebuffer is a **display**; OCR/pixel-classification that yields information is banned. Keep panes purely optical. |
| **A.10.7** `rules.typ:573` | Before timer start, macros may pause and change FOV/render/sim/entity distance/GUI scale/difficulty/F1; may unpause to start a world-load run; toggle GUI right after unpause. | Pre-run setup automation is legal; after start only resize + toggle sprint (§A.10.4). |

## 6. External tools

| Rule | Meaning (v8) | Consequence |
|---|---|---|
| **A.11.7.a** `rules.typ:597` | Ninjabrain Bot legal **up to v1.5.2**. | Pin/verify the version; reject newer builds in a compliance check. |
| **A.11.7.a.i** `rules.typ:598` | Its API may be used for **display of provided data**, no extra calculations/interpretation. | A Ninjabrain pane may show what the API provides; do not derive new predictions or feed pixels back. |

---

## 7. Rule vs practice (explicit)

- **Rule:** resize to 384×16384 is allowed as the single out-of-bounds resolution
  (§A.10.4.b). **Practice:** tools also switch **sensitivity** with the resize
  (hyprmcsr `boat-eye` uses `sensitivity: -0.96875`, `docs/CONFIG.md` Profile JSON). The
  rules name *resize*, not *sensitivity switching*. See Open question (i).
- **Rule:** Ninjabrain data display is allowed (§A.11.7.a.i). **Practice:** many
  setups also mirror the raw F3 profiler pie. That is a display of the game’s
  own pixels, not Ninjabrain data.
- **Rule:** a video of the run must be continuous and show F3/timer (§A.2).
  **Practice:** streamers show extra panes; the panes are not the recording.
- **Rule:** one key ↔ one input, buttons only (§A.10.1/A.10.2). **Practice:**
  draconix (2026) advises binding F3 to a new key **and adding a second rebind
  that swaps the original F3**, so only one path to F3 remains — the compliant
  way to do a rebind.

## 8. Open questions (decisions required)

1. **Sensitivity switching during boat-eye.** Classify the resize+sensitivity
   pair under §A.10.4 (resize macro) vs §A.10.7 (pre-run-only changes). The rule
   text does not mention sensitivity. Current guides explicitly do this — e.g.
   draconix (2026-04-02) lowers MC sensitivity and raises it with the Toolscreen
   global/EyeZoom sliders, Pablos (boat-eye Short) toggles raw input/DPI, and
   k4yfour (2026-01-06) mentions “0.007 with a resize macro” (all pedagogy, see
   issue #69). **Do not advertise it as “legal” until a moderator confirms.**
   (issue #69 §5.1, §9.3)
2. **Virtual output (384×16384) legality + verification recording.** Is a
   headless 16384-tall virtual monitor the same “one resolution outside monitor
   bounds” as §A.10.4.b, or a new category? The window is technically *within*
   the virtual monitor. Also: a pane-only recording may not satisfy §A.2/§A.6/
   §A.7; the capture path must still yield a verifiable video. The projector
   (one window with panes, at the bottom of the stack) is display-only;
   with a virtual output it shows a copy of the game, not the game, so the
   recording must come from the game itself (obs-vkcapture or an OBS window
   capture), never from the projector. (issue #69 §5.3)
3. **Screen-reading boundary for mirror panes.** Define the line between
   “display” (allowed) and “program reads pixels for information” (banned,
   §A.10.6). Proposed invariant: panes only magnify; no OCR, no pixel
   classification, no derived facts. Needs moderator sign-off for any feature
   that interprets pixels.
4. **Ninjabrain display richness.** Some overlays reformat API data (distance,
   nether coords, angle). Decide whether that counts as “additional
   calculations/interpretation” under §A.11.7.a.i. (issue #69 §9.4)
5. **Multi-pane composition vs recording.** One window with panes vs one window
   per region (#64 options a/b): which keeps the recorded view verifiable and
   keeps focus detection sane? (issue #69 §9.5)
6. **Ranked separation.** Ensure a Ranked instance never submits to SRC and that
   mode/profile logic does not leak Ranked-only assumptions. (issue #69 §9.6)
7. **Maintenance cadence.** Who re-checks Rules v8+, `legal-builds.csv`,
   `legal-dlls.csv`, GLFW tracking, SeedQueue’s 30-seed cap, and Ninjabrain’s
   version cap, and how often? (issue #69 §9.7)
