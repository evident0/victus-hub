# HP Keyboard RGB Kernel Module (hp-kbd-rgb)

## Commands

### 4-Zone (recommended method)

```bash
# Per-zone colors
echo "255 0 0"   | sudo tee /sys/class/leds/hp::kbd_backlight_zoned_backlight-right/multi_intensity
echo "0 255 0"   | sudo tee /sys/class/leds/hp::kbd_backlight_zoned_backlight-center/multi_intensity
echo "0 0 255"   | sudo tee /sys/class/leds/hp::kbd_backlight_zoned_backlight-left/multi_intensity
echo "255 255 0" | sudo tee /sys/class/leds/hp::kbd_backlight_zoned_backlight-wasd/multi_intensity

# Turn a zone completely off
echo 0 | sudo tee /sys/class/leds/hp::kbd_backlight_zoned_backlight-right/brightness
```

### Single-Zone

```bash
echo "128 0 255" | sudo tee /sys/class/leds/hp::kbd_backlight/multi_intensity
```

## Overview

The module provides userspace control over HP Omen/Victus keyboard RGB backlights via sysfs. It is a companion driver that does **not** claim the HP WMI GUID (so the main `hp-wmi` driver can stay loaded for fans, hotkeys, etc.).

It only supports static per-zone colors. All animation effects are implemented in userspace.

**Supported keyboard types** (from `HPWMI_GET_KEYBOARD_TYPE_QUERY`):
- `0x01` / `0x02` — 4-zone RGB (with/without numpad)
- `0x04` / `0x05` — single-zone (with/without numpad)
- `0x00` — standard layout. The support byte, colour table and backlight byte decide between four zones, a white backlight (a plain on/off `hp::kbd_backlight` LED without `multi_intensity`) and no backlight.
- `0x03` (per-key) is rejected; `victus-hubd` lights these keyboards over HID.

## Sysfs Interface Exposed

Platform device:
```
/sys/devices/platform/hp-kbd-rgb/
├── keyboard_type          (ro)   e.g. 0x01
├── zone_count             (ro)   1 or 4
├── backlight_on           (root) read: firmware on/off state, follows the backlight key; write 0: switch off, keep colours
└── zero_insize_support    (ro)
```

### LED Class Multicolor Devices

The real per-zone interface is the standard `led_classdev_mc` devices.

**4-zone keyboard** (zone order in driver):
- `hp::kbd_backlight_zoned_backlight-right`   (zone 0)
- `hp::kbd_backlight_zoned_backlight-center`  (zone 1)
- `hp::kbd_backlight_zoned_backlight-left`    (zone 2)
- `hp::kbd_backlight_zoned_backlight-wasd`    (zone 3)

**Single-zone keyboard**:
- `hp::kbd_backlight`

Standard files per LED (under `/sys/class/leds/<name>/`):
- `brightness` (0 or 255)
- `max_brightness`
- `multi_index` → `red green blue`
- `multi_intensity` → `R G B` (write target for color)

Writing `multi_intensity` triggers:
1. `led_mc_calc_color_components`
2. `hp_kbd_backlight_set_rgb_color(zone, r, g, b)` — zone-aware
3. `hp_kbd_backlight_set_on(true)`


### Inspection

```bash
cat /sys/devices/platform/hp-kbd-rgb/keyboard_type
cat /sys/devices/platform/hp-kbd-rgb/zone_count
cat /sys/class/leds/hp::kbd_backlight*/multi_intensity
```

## Effects and Animations

**The driver sends no effect commands.**

Internally it only uses:
- `HPWMI_BACKLIGHT_COLOR_SET_QUERY` (0x03) — static 128-byte color table
- `HPWMI_BACKLIGHT_BRIGHTNESS_SET_QUERY` (0x05) — on/off only

Color table layout (from source):
- `HP_COLOR_TABLE_PADDING = 25`
- 4-zone: each zone occupies 3 bytes at `PADDING + zone*3`
- Single-zone: fills 8 slots (24 bytes) with the same RGB

There are no:
- Effect/mode bytes
- Speed parameters
- Breathing, wave, cycle, strobe commands
- Any animation state in the driver

## Internal Details

- Color table is always read-modify-written (128 bytes).
- For single-zone the driver loops over all 8 slots.
- Brightness=0 goes through `led_mc_calc_color_components` (produces black) then `set_rgb_color`, matching upstream hp-wmi. The driver also restores other zones' cached colors when forcing the global backlight on.
- Module creates a platform device named `hp-kbd-rgb`.
- Requires `led-class-multicolor` dependency.
- Mutex-protected WMI calls.

## Limitations

1. No native hardware effects — all animation costs CPU and generates many WMI calls.
2. Per-key RGB keyboards (`0x03`) are explicitly unsupported.
3. No persistence across reboots or suspend (driver sets `LED_RETAIN_AT_SHUTDOWN`).

## Current Project Usage

- Daemon writes the LED multicolor interface (`multi_intensity` + `brightness`) per zone.
- Lighting effects (breathing, wave, cycle, chase, …) are computed in userspace at ~20 Hz and written as static per-zone colors.
- The "RGB enabled" checkbox and idle dim turn the backlight off via `brightness=0` (the proper LED off path), not by sending color `0 0 0`.
- Per-zone control is fully wired: the daemon and panel support independent colors for each zone (right, center, left, wasd).

## References

- Source: `kernel/hp-kbd-rgb/hp-kbd-rgb.c`
- Color table handling: `hp_kbd_backlight_set_rgb_color()` and `hp_kbd_backlight_get_color_table()`
- LED registration: `hp_kbd_rgb_register_zone()`
