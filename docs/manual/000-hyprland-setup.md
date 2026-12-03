# Hyprland setup

> Adapted for the Rust rewrite from the archived Relacibo/hyprmcsr guide (MIT).
> See [ATTRIBUTION.md](./ATTRIBUTION.md) and the [guide index](./README.md).

Hyprland is required for this project. It is a modern Wayland compositor that
enables the window management and IPC that hyprmcsr relies on.

> **Historical / needs updating:** the original Bash guide says hyprmcsr had
> only been tested on **Fedora 42**. The Rust rewrite is built and tested
> against the 1.16.1 MCSR Ranked setup, but its distribution test matrix has not
> been widened either. Treat the distribution list below as guidance, not as a
> tested-support guarantee.

## Supported distributions

Hyprland works best on:

- **Fedora** (recommended for beginners, easy setup)
- **Arch Linux** (and derivatives such as EndeavourOS and Garuda)
- **NixOS**
- **Ubuntu** (with some manual steps)
- **openSUSE** (Tumbleweed)

> **Recommendation:** for the smoothest experience, use a rolling release or an
> otherwise up-to-date distribution (such as Fedora, Arch or openSUSE
> Tumbleweed). These provide current Wayland, PipeWire and related packages,
> which matter for Hyprland and hyprmcsr. Ubuntu and other slower-moving
> distributions may require extra troubleshooting and manual steps because of
> older package versions.

## Installation

Follow the [official Hyprland installation guide](https://wiki.hyprland.org/Getting-Started/Installation/)
for your distribution.

Short summary for common distributions:

- **Fedora:**
  ```bash
  sudo dnf copr enable solopasha/hyprland
  sudo dnf install hyprland
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S hyprland
  ```
- **NixOS:**
  See [Hyprland on NixOS](https://wiki.hyprland.org/Nix/Hyprland-on-NixOS/).
- **Ubuntu:**
  Use a community repository or build from source (see the
  [Hyprland Wiki](https://wiki.hyprland.org/Getting-Started/Installation/)).
- **openSUSE:**
  See the [Hyprland installation guide](https://wiki.hyprland.org/Getting-Started/Installation/).

## Logging in to Hyprland

1. **Log out** of your current session.
2. On the login screen (display manager), select **Hyprland** as your session
   type.
3. Log in as usual.

To verify that you are running Wayland with Hyprland, run:

```bash
echo $XDG_SESSION_TYPE
```

This should output `wayland`.

## What hyprmcsr needs from Hyprland

- The `hyprctl` binary is the only **required** runtime dependency of the Rust
  build. `hyprmcsr check-dependencies` (or `hyprmcsr deps --json`) reports it.
- hyprmcsr talks to Hyprland through `hyprctl` and its IPC. Both the legacy
  provider and the Lua config provider are supported.
- Session monitor layouts read `hyprctl monitors -j`. See the `monitors`
  section in [../CONFIG.md](../CONFIG.md) and the daemon methods in
  [../DAEMON.md](../DAEMON.md).

**Tip:** for a comprehensive walkthrough of Hyprland features, configuration
and customization, see the
[official Hyprland Master Tutorial](https://wiki.hypr.land/Getting-Started/Master-Tutorial/).

Be sure to check out the
[Must-have Utilities](https://wiki.hypr.land/Useful-Utilities/Must-have) and
the broader [Useful Utilities](https://wiki.hypr.land/Useful-Utilities) pages
for tools that improve a Hyprland setup (screenshot tools, clipboard managers,
notification daemons and so on).

> **Note:** at the time the original guide was written, some links on the Useful
> Utilities pages were broken. You can usually fix them by adding
> `/Useful-Utilities` after `wiki.hypr.land` in the URL.

For more details, troubleshooting and advanced configuration, see the
[official Hyprland Wiki](https://wiki.hyprland.org/).

---

Continue with [Installation and setup](./001-install-and-setup.md).
