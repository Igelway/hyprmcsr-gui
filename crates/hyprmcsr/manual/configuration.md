# Configuration

Configuration and state paths match the Bash reference. The detailed contract
is in `docs/CONFIG.md` in the source tree.

## Paths

```text
CONFIG_ROOT  = ${XDG_CONFIG_HOME:-$HOME/.config}/hyprmcsr
PROFILE_FILE = $CONFIG_ROOT/<profile>.profile.json
REPOSITORIES = $CONFIG_ROOT/repositories.json
```

Profile names must match `^[A-Za-z0-9._-]+$` and must not be `.` or `..`.

The per-profile state directory is chosen from the profile's `stateDir` when
set, otherwise `${XDG_RUNTIME_DIR:-/run/user/$UID}/hyprmcsr/profile/<profile>`
when that base is writable, otherwise `/tmp/hyprmcsr-$UID/profile/<profile>`.
The daemon socket is `<stateDir>/daemon.sock`.

## Profile JSON

A profile holds the launcher settings, session hooks, binds, window modes and
optional monitor layout. Unknown fields are preserved at every object level, so
profiles written by older versions or other tools keep their data.

Important blocks:

- `binds` - the bind to toggle binds, mode-switch keys and custom binds.
- `modeSwitch` - the default window mode and the named modes.
- `minecraft` - launcher selection, instance id, window matching, state
  observation and wrapper settings.
- `monitors` - optional session monitor layout added by the Rust rewrite. It
  has no effect when absent.

A hook command is either a string or an object with an optional `if` test and
an `exec` command.

## Repositories

`repositories.json` maps JAR names to GitHub repositories. Unknown top-level
fields are preserved. Key lookup is case-insensitive exact first, then a unique
case-insensitive prefix.

## Editing

`hyprmcsr config get <path>` and `hyprmcsr config set <path> <json>` edit only
the addressed value and keep every unknown field. `hyprmcsr config validate`
checks a profile.

Every write goes to a temporary file in the same directory, is flushed, and is
renamed over the target. A profile is deserialized and validated before the old
file is replaced.

While a session is running, profile switching and profile editing are locked in
both the GUI and the daemon. Stop the session to edit.
