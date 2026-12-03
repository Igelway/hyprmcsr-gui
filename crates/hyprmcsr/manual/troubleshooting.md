# Troubleshooting

## A command behaves like an older version

After upgrading, restart any running per-profile daemon. A long-lived old
daemon does not gain new RPC methods.

```bash
hyprmcsr -h default daemon stop
```

## Something is missing

Check the dependency report and the session state:

```bash
hyprmcsr -h default check-dependencies
hyprmcsr -h default deps --json
hyprmcsr -h default status --json
```

## A profile cannot be edited

While a session is running, profile switching and profile editing are locked in
both the GUI and the daemon. Stop the session first.

## A `sudo` command in a hook fails

The daemon has no controlling terminal, so `sudo` can never prompt for a
password. Such a command only works with a `NOPASSWD` sudoers rule covering the
exact command. Alternatively, run the privileged command outside the daemon
from a terminal that can prompt.

## Starting the session warns that PrismLauncher is running

Starting a session can update the PrismLauncher wrapper command, and it will
not rewrite it while a matching launcher is running. Close PrismLauncher and
retry, or use `session start --close-prism`.

## A mode switch is rejected because of the monitor scale

A window size that would exceed 16384 physical pixels is rejected to avoid
crashing Minecraft. On a scaled monitor the logical size must also be a whole
number. Adjust the mode size or use a monitor scale that keeps both conditions
true.

## An unknown manual topic

`hyprmcsr man <topic>` prints the topic list and exits with status 2 when the
topic does not exist. Run `hyprmcsr man --list` to see the available ids and
aliases.
