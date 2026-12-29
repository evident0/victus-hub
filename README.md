# Victus Hub

![main tab](showcase/showcase_main.png)

A lightweight control panel for HP Victus and Omen laptops on Linux. 

It was built and tested on 8BD4 (HP Victus 16-s0001nv) 
with Fedora.

## Install (One-Liner)
```
curl -sL https://raw.githubusercontent.com/evident0/victus-hub/master/install.sh | sudo bash
```

## Uninstall (One-Liner)
```
curl -sL https://raw.githubusercontent.com/evident0/victus-hub/master/uninstall.sh | sudo bash
```

## What it does
- **System profiles** — maps the three UI profiles to `tuned-adm`
   or `power-profilesctl`.
- **Custom fan control** — Four modes:
  *auto* (hands control back to the EC), *smart* (built-in curve, fast
  on heat / slow on cooldown), *max* (100%), and *custom* (your
  temperature curves).
- **Mux switch** Hardware Mux switch support.
- **Keyboard lighting** — colors, effects and brightness for one-zone and
  four-zone keyboards via a custom `hp-kbd-rgb` kernel module, which also
  switches white backlights on and off. Per-key keyboards need no module:
  the daemon talks to HID LampArray keyboards and to HP's Primax keyboards
  (OMEN 16, OMEN 17 and Transcend 16, 2021 to 2024) directly. Optional
  idle-dim when you stop typing. The laptop's own backlight key is followed.
- **Power limits** — set Sustained (sPPT), Fast (fPPT), and Slow limits,
  plus Tctl temperature, through `ryzenadj` for AMD CPUs. Intel CPUs show
  PL1 (long-term) and PL2 (short-term) limits using Linux RAPL.
- **GPU power** (in Settings) — Base, Boost (NVIDIA Dynamic Boost), Max (Dynamic Boost and
  a raised limit), or Auto to go with the power mode. Shown where the
  firmware has these controls.
- **Fan mode for each power mode** — Eco, Balanced and Performance can each
  remember their own fan mode (in Settings).
- **Separate fans** — in Custom, the CPU and GPU curves can each drive their
  own fan instead of both following the higher one.
- **Full fan speed with an end** — Max can return to Auto once the laptop has
  cooled down, or after 15, 30 or 60 minutes.
- **Overlay** (in Settings) — Shift + F2 shows power mode, fan mode, temperatures
  and usage over any app. See [Overlay](#overlay).
- **Power gain** (in Settings) — up to 15 W more for the CPU and GPU together, as in OMEN
  Gaming Hub. Shown where the firmware reports such a budget.
- **Battery limit** (in Settings) — stop charging at 50 to 95 % while the laptop is on. Shown
  where the firmware can stop charging. The daemon does the watching, so the
  battery charges normally again when it stops, and while the laptop is off.
- **Undervolt** — below the frequency controls, shown only on processors whose
  maker left it open:
  - Intel: core and cache offsets from -250 to 0 mV. Not on Core Ultra, nor on
    12th to 14th generation models other than HX, HK and K. Requires the `msr`
    kernel module (`sudo modprobe msr`).
  - AMD: one Curve Optimizer offset for all cores, from -30 to 0. Zen 3 and newer
    Ryzen 9 and HX models. Requires `ryzenadj`.

  The laptop's firmware can still refuse it, or on AMD accept it without effect.
  Offsets are saved but only applied on clicking **Apply undervolt**; 0 resets
  them. They are written again after sleep, but never at startup, so that offsets
  which crash the laptop are gone after a restart. An Intel offset below -50 mV,
  and any lower AMD offset, is first tried for 60 seconds and taken back unless
  you choose **Keep**.
- **Sensors** — live CPU/GPU temperatures, fan RPM, power draw, and
  utilization.
- **Open with a key** — the OMEN key opens the app. Choose another key, or none,
  in Settings.
- **Keyboard control shortcuts** Keyboard shortcuts for lighting and performance mode. 

Settings persist under `~/.config/victus-hub/`.

Keyboard Panel            |  Fans Panel
:-------------------------:|:-------------------------:
![](showcase/showcase_keyboard.png)  |  ![](showcase/showcase_curve.png)

## Installing (manual)

After cloning the repository run:

```
./scripts/install
```

To check requirements without installing anything:

```bash
bash scripts/install --check
```

### Distribution requirements

The scripts support conventional systemd-based Ubuntu, Linux Mint, Fedora,
and Arch installations. Desktop launchers prefer Wayland and fall back to X11
(including Mint Cinnamon). The installer reports missing packages; install
them with your distribution's package manager before rerunning it.

| Distribution | Kernel build package | Initramfs tool |
| --- | --- | --- |
| Ubuntu / Linux Mint | `linux-headers-$(uname -r)` | `update-initramfs` |
| Fedora | `kernel-devel-$(uname -r)` | `dracut` |
| Arch | `linux-headers`, or matching flavour such as `linux-lts-headers` | `mkinitcpio` or `dracut` |

**The kernel API matters as well as the distribution.** The current driver
requires `devm_platform_profile_register`; older kernels such as the 6.8
base kernel in Ubuntu 24.04 / Mint 22 do not provide it. Use a newer supported
kernel (for example an appropriate Ubuntu HWE / Mint Update Manager kernel),
boot it, and install its matching headers. Installing more headers for an
older kernel does not add the missing API. Secure Boot automatic signing
also requires DKMS 3 or newer and a shim/MOK-capable boot chain; Arch systems
using only custom firmware keys need their own key-enrollment setup.

RGB is optional: if `hp-kbd-rgb` cannot load (for example on a per-key keyboard,
which the daemon lights without it, or one without a backlight), installation continues with a message and disables its boot
autoload entry. Fan control and the rest of the app can still be installed.
Driver compilation/signing errors are reported as installation failures.

### Secure Boot

Secure Boot can stay enabled. Install `mokutil`, `openssl`, and the kernel
headers/devel package matching `uname -r` before running the installer. Both
custom drivers (`hp-wmi` and `hp-kbd-rgb`) are signed automatically using a
shared key stored under `/var/lib/victus-hub/mok/` with root-only access.

On the first install, choose a one-time password when `mokutil` prompts you
(this also works with the one-liner installer). Installation finishes, but
the new drivers are not loaded until you enroll the key:

1. Reboot into the **MOK Manager** screen provided by your shim bootloader.
2. Choose **Enroll MOK → Continue → Yes**.
3. Enter the password you chose during installation, then reboot again.

The signed drivers are configured to load at boot. Until enrollment is
complete, features requiring the custom drivers may be unavailable. A
shim/MOK-capable boot chain is required for this enrollment workflow.
If installing without a terminal, or if you need to retry enrollment, run:

```bash
sudo mokutil --import /var/lib/victus-hub/mok/MOK.der
```

### Kernel updates

The main installer registers both drivers with DKMS using root-owned source
copies under `/usr/src/victus-hub-hp-*`. Distribution DKMS kernel/header hooks
automatically rebuild them for new kernels. **Keep matching kernel headers
installed** (on Arch use the headers package for your kernel flavour).
The hp-wmi hook updates module selection and regenerates the initramfs using
the installed distro tool. Uninstall removes DKMS registrations for all kernels.

Check `dkms status` after a kernel update. A future incompatible kernel can
still cause a build failure; inspect `/var/lib/dkms/` build logs and boot the
previous working kernel until the driver is updated. The low-level scripts
under `kernel/*/scripts/` remain single-kernel development helpers; use the
main installer for DKMS-managed distribution installs.

## Command line

`victus-hubctl` controls the daemon from scripts and key bindings. It needs no
root, only an unlocked local session:

```bash
victus-hubctl status
victus-hubctl profile performance
victus-hubctl fan max
victus-hubctl battery-limit 80
victus-hubctl --help
```

## Uninstalling

```
./scripts/uninstall
```
Your settings under `~/.config/victus-hub/` and Secure Boot signing keys under
`/var/lib/victus-hub/mok/` are left in place.

## Updating

Victus Hub checks GitHub for a newer release when the UI starts and shows a
desktop notification if one is available. Click the notification to open the
update confirmation. You can also select **Check for updates** in Settings.
When GitHub has a newer release, choose **Update**. Victus Hub closes and runs
the standard installer in a terminal:

```bash
curl -sL https://raw.githubusercontent.com/evident0/victus-hub/master/install.sh | sudo bash
```

The installer stops the open UI and tray and installs the source archive from
the latest GitHub release. When the
`hp-wmi` and `hp-kbd-rgb` sources match the DKMS modules already installed
for this kernel, and those builds are the ones currently loaded, the
installer leaves the modules in place. It still replaces the program and
daemon and restarts `victus-hubd`. The terminal stays open so progress and
errors remain visible. The in-app Update button opens Victus Hub again after
that installer exits. The command can also be run directly.

## Running

From the application menu (look for "Victus Hub"), or:

```
victus-hub
```

The installer also sets up `victus-hub-tray`, a lightweight per-user tray
process that starts at login through XDG autostart. Starting the UI from the
app menu, a terminal, or D-Bus also starts the tray when the session has
none, so the tray is always available either way. The tray launches or
reveals the on-demand GTK UI over D-Bus. Closing the UI window exits only the
UI process; the tray remains available. Choosing **Quit** in the tray closes
both the UI and the tray. The `victus-hubd` system service continues running
independently, whether the UI and tray are open or closed.

## Logging/Debugging

To refresh the app and daemon after editing this checkout, run from your
desktop session **without sudo**:

```bash
./scripts/install --app-only
VICTUS_HUB_DEBUG_LEVEL=3 victus-hub
```

This refreshes the app-only installation, restarts `victus-hubd`, and restarts
your UI from the updated installation. It requests sudo for system changes and
leaves kernel modules and the RyzenAdj installation in place. The UI runs in
the terminal; the daemon stays running after it closes.

For UI-only development, `./scripts/ui-test` runs the Rust panel with
offline sensor graphs and emulated RGB, without hardware writes or connecting
to the installed daemon.

The app logs to the terminal it was launched from (so run it from a
terminal or check the desktop entry's output). The daemon logs via
`journalctl -u victus-hubd`.

`scripts/ui-test` takes no arguments. For the installed app, set
`VICTUS_HUB_DEBUG_LEVEL`:

| Level | Terminal messages |
| --- | --- |
| `0` (default) | Errors only |
| `1` | Errors + fan control |
| `2` | Errors + fan control + power |
| `3` | Errors + fan control + power + keyboard |

To log fan commands from the running daemon, set its environment variable through a systemd override:
```
sudo systemctl edit victus-hubd
```
Add this in the editor:
```
[Service]
Environment=VICTUS_HUB_DEBUG_LEVEL=1
```
Save, then apply it and follow the logs:
sudo systemctl restart victus-hubd
journalctl -u victus-hubd -f -o cat

## Overlay

Turn on **Overlay** in Settings, then press Shift + F2. Press it again, press
Escape, or click beside the panel to close it. It is off by default.

**Pinned readout** in the panel keeps small numbers on the screen. It stays after
the panel is closed and after the next login. Clicks and keys go to the app behind
it, so press Shift + F2 to move or change it, or to turn it off.

While the panel is open, drag the readout anywhere on that monitor. It snaps to
the corners and to the middle of each edge, where it also stays when its size
changes. If the panel would cover its place, it waits beside the panel until that
is closed.

**Customize** has the rest:

- **Layout** — a card with a big frame rate, or one slim line. Each has three
  sizes and as much background as you like.
- **Show** — FPS, 1% low, frame time with a graph of the last ten seconds, CPU,
  GPU, clocks, fans, RAM, VRAM, battery, and the time. The CPU clock is that of
  the fastest core. Only what is shown is read, every two seconds, so the GPU can
  sleep while none of its numbers are shown.

The frames are those that the focused app gives to the desktop. The **1% low** is
the rate that 99 % of the frames of the last minute reach, and appears after 500
frames. On GNOME an X11 game never counts higher than the monitor's refresh rate,
because GNOME does not see the other frames. KDE tells the time in whole
milliseconds, so the 1% low of a very fast game can read a little low there. The
frame numbers are left out on Wayland desktops other than GNOME and KDE.

**Graph sensors** lists the sensors. The ones you check are drawn in one window
that grows with each graph. Drag its title to move it and its corner to resize
it. It closes and opens with the panel until you close it with its ✕, and starts
empty each time. Press **Pin** to keep it on the screen like the readout, with
the last 500 readings, one per second. Only the checked sensors are read for it,
but a pinned GPU graph can keep the GPU awake.

- **GNOME** (46 to 51): the overlay is a Shell extension. Settings asks before
  installing it for your user. Log out and back in once afterwards, because
  GNOME finds new extensions at login. Victus Hub updates the extension when it
  starts, and GNOME uses the new version from the next login.
- **KDE Plasma on Wayland**: needs `gtk4-layer-shell`. Its development package
  (`gtk4-layer-shell-devel` on Fedora, `gtk4-layer-shell` on Arch) must be there
  when the installer runs; otherwise the installer skips the overlay. The key can
  be changed in KDE's shortcut settings.
- **Other Wayland desktops with wlr-layer-shell**, such as Sway and Hyprland:
  same package. Bind `victus-hub-overlay` to a key in the desktop's own settings,
  and start `victus-hub-overlay --readout` at login to bring back what is
  pinned.
- **X11** is supported only on GNOME.

To build it from a checkout, use
`cargo build --release --features victus-hub/layer-shell`.

## UI regression checks

Run the model/backend tests with `cargo test --workspace`. The GTK regression
test also exercises all six pages, AMD/Intel controls, single-/multi-zone
keyboards, numeric editing, and the sensor context menu. It needs a display:

```bash
xvfb-run -a env GDK_BACKEND=x11 GSK_RENDERER=cairo G_DEBUG=fatal-warnings cargo test -p victus-hub \
  gtk_controls_preserve_pending_edits_and_wire_lighting_and_navigation \
  -- --ignored --nocapture
```

`per_key_and_white_keyboards_show_only_what_they_can_do` covers per-key and
white keyboards in the same way.

To save page screenshots, add `VICTUS_HUB_UI_SNAPSHOTS=/tmp/victus-ui-snapshots`
to the environment in that command. Screenshots include default pages and
alternate power, fan, lighting, and hardware configurations.

## Project Structure

The workspace produces four application binaries: the GTK UI, the per-user
tray, the root daemon, and `victus-hubctl` for the command line. With the
`layer-shell` feature it also produces `victus-hub-overlay`.

- **`crates/victus-hub/`** — the GTK GUI. The user runs this unprivileged. It
  sends desired state (fan curves, lighting, power policy) to the daemon
  over a Unix socket. Sensor display and the keyboard preview stay in the UI.
  Fonts and icons live in `assets/` and are compiled into the binary. The
  installer also copies `assets/icons/logoV.png`.
- **`data/gnome-extension/`** — the overlay for GNOME Shell. It is compiled into
  the UI, which installs it.
- **`data/kwin/`** — scripts for KDE's compositor: one notes the frames for
  the readout, and one keeps a fullscreen game above the panels while the overlay is
  open. They are compiled into `victus-hub-overlay`, which loads them.
- **`crates/victus-hub-tray/`** — the lightweight per-user tray binary. It
  starts at login, owns the tray D-Bus name, and launches or reveals the GTK
  UI on demand without running as root.
- **`crates/victus-hubd/`** — the root daemon. Runs as a systemd service
  (`victus-hubd.service`), listens on `/run/victus-hubd/victus-hub.sock`,
  owns the control loops, and persists last policy under
  `/var/lib/victus-hubd/` so fans, lighting, and power limits keep working
  with the UI closed.
- **`kernel/`** — All custom kernel modules.

## Credits

- **P4R1H (https://ohmanapp.github.io/)** For the ui design that I recreated in qt with qt creator. 
- **Literally anyone who contributed code to the hp-wmi driver** <3.
