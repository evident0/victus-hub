use super::hp_wmi_fan_runtime_tests::{extract_function, run_c};

const MOCKS: &str = r#"
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
typedef uint8_t u8;
typedef int64_t time64_t;
enum led_brightness { LED_OFF = 0, LED_FULL = 255 };
struct led_classdev { enum led_brightness brightness; };
struct mc_subled { unsigned int intensity, brightness; };
struct led_classdev_mc { struct led_classdev led_cdev; struct mc_subled *subled_info; };
#define HP_COLOR_TABLE_SIZE 128
#define HP_COLOR_TABLE_PADDING 25
#define HP_COLOR_TABLE_ZONE_SLOTS 8
#define HP_COLOR_TABLE_MAX_AGE_SECS 5
#define HP_MAX_KBD_ZONES 4
#define HPWMI_BACKLIGHT_SET_OFF_QUERY 0x64
#define HPWMI_BACKLIGHT_SET_ON_QUERY 0xE4
enum { HPWMI_BACKLIGHT_COLOR_GET_QUERY = 2, HPWMI_BACKLIGHT_COLOR_SET_QUERY, HPWMI_BACKLIGHT_BRIGHTNESS_GET_QUERY, HPWMI_BACKLIGHT_BRIGHTNESS_SET_QUERY };
#define HPWMI_BACKLIGHT 0x20009
#define guard(kind) mock_guard
#define mock_guard(lock) ((void)(lock))
#define lcdev_to_mccdev(cdev) ((struct led_classdev_mc *)(cdev))
struct hp_kbd_led_priv { unsigned int zone; enum led_brightness last_brightness; bool brightness_known; };
static struct {
    struct led_classdev_mc leds[4]; struct hp_kbd_led_priv priv[4];
    struct mc_subled subleds[4][3]; unsigned int zone_count; struct led_classdev white;
} hp_kbd_rgb;
static int hp_kbd_state_lock;
static u8 cached_table[HP_COLOR_TABLE_SIZE];
static bool cached_table_valid;
static time64_t cached_table_at, clock_now = 100;
static bool zero_insize, zero_insize_support;
static time64_t ktime_get_boottime_seconds(void) { return clock_now; }
/* The firmware: a colour table and a backlight byte. */
static u8 table[128], backlight = 0xE4;
static int gets, sets, reads, switches, set_status, backlight_status;
static bool ignore_switch;
static int hp_wmi_perform_query(int query, int command, void *buffer, int in, int out)
{
    (void)in; (void)out;
    assert(command == HPWMI_BACKLIGHT);
    switch (query) {
    case HPWMI_BACKLIGHT_COLOR_GET_QUERY: gets++; memcpy(buffer, table, 128); return 0;
    case HPWMI_BACKLIGHT_COLOR_SET_QUERY:
        sets++;
        if (set_status) return set_status;
        memcpy(table, buffer, 128); memset(buffer, 0, 128); return 0;
    case HPWMI_BACKLIGHT_BRIGHTNESS_GET_QUERY: reads++; *(u8 *)buffer = backlight; return backlight_status;
    case HPWMI_BACKLIGHT_BRIGHTNESS_SET_QUERY: switches++; if (!ignore_switch) backlight = *(u8 *)buffer; return 0;
    }
    assert(0); return -1;
}
static void led_mc_calc_color_components(struct led_classdev_mc *mc, int brightness)
{ for (int i = 0; i < 3; i++) mc->subled_info[i].brightness = brightness * mc->subled_info[i].intensity / 255; }
static void setup(unsigned int zones)
{
    memset(&hp_kbd_rgb, 0, sizeof(hp_kbd_rgb)); hp_kbd_rgb.zone_count = zones;
    for (int i = 0; i < 128; i++) table[i] = i;
    cached_table_valid = false; backlight = 0xE4; set_status = backlight_status = 0; ignore_switch = false;
    for (unsigned int z = 0; z < zones; z++) {
        hp_kbd_rgb.leds[z].subled_info = hp_kbd_rgb.subleds[z]; hp_kbd_rgb.priv[z].zone = z;
        for (int i = 0; i < 3; i++) hp_kbd_rgb.subleds[z][i].intensity = hp_kbd_rgb.subleds[z][i].brightness = table[25 + z * 3 + i];
    }
    gets = sets = reads = switches = 0;
}
static int hp_kbd_set_brightness(struct led_classdev *led_cdev, enum led_brightness brightness);
static int color(int zone, int r, int g, int b, int brightness)
{
    struct mc_subled *s = hp_kbd_rgb.subleds[zone];
    s[0].intensity = r; s[1].intensity = g; s[2].intensity = b;
    return hp_kbd_set_brightness(&hp_kbd_rgb.leds[zone].led_cdev, brightness);
}
"#;

fn source() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel/hp-kbd-rgb/hp-kbd-rgb.c");
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn standard_layout_boards_are_told_apart_by_their_answers() {
    let classify = extract_function(&source(), "hp_kbd_classify_standard");
    run_c(&format!("{}{classify}{}", r#"
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
typedef uint8_t u8;
#define HP_COLOR_TABLE_PADDING 25
#define HP_MAX_KBD_ZONES 4
static void *memchr_inv(const void *start, int c, size_t bytes)
{ const u8 *p = start; for (; bytes--; p++) if (*p != c) return (void *)p; return NULL; }
"#, r#"
int main(void)
{
    u8 t[128] = {0};
    /* 88F8, 8BB1, 8DCD, 8A26: support 01 00, an empty table. */
    assert(hp_kbd_classify_standard((u8[]){1, 0}, t, 0xE4) == 0);
    /* 878A, 88ED, 8E10, 8E5C, 8DD0: support 06. */
    assert(hp_kbd_classify_standard((u8[]){6, 0}, t, 0x64) == 0);
    /* White firmware may refuse the colour table altogether. */
    assert(hp_kbd_classify_standard((u8[]){1, 0}, NULL, 0x64) == 0);
    /* 8BA9: type 0 with four real zones, even while they are black. */
    t[0] = 3;
    assert(hp_kbd_classify_standard((u8[]){7, 0x3D}, t, 0xE4) == 4);
    t[25] = 255;
    assert(hp_kbd_classify_standard((u8[]){7, 0x3D}, t, 0x64) == 4);
    /* Only zeros: no lighting. */
    memset(t, 0, sizeof(t));
    assert(hp_kbd_classify_standard((u8[]){0, 0}, t, 0) == -ENODEV);
    assert(hp_kbd_classify_standard((u8[]){0, 0}, NULL, 0) == -ENODEV);
    return 0;
}
"#));
}

fn functions() -> String {
    let source = source();
    ["hp_kbd_backlight_get_color_table", "hp_kbd_backlight_paint", "hp_kbd_backlight_state", "hp_kbd_backlight_is_on", "hp_kbd_backlight_set_on",
     "hp_led_get_priv", "hp_kbd_set_brightness", "hp_kbd_backlight_off"].map(|name| extract_function(&source, name)).join("\n")
}

#[test]
fn an_effect_costs_one_firmware_call_per_new_colour() {
    run_c(&format!("{MOCKS}{}{}", functions(), r#"
int main(void)
{
    setup(4);
    /* First write: one state read, one table read, one table write. */
    assert(color(0, 200, 100, 50, 255) == 0);
    assert(reads == 1 && switches == 0 && gets == 1 && sets == 1);
    assert(table[25] == 200 && table[26] == 100 && table[27] == 50);
    /* The other zones and the bytes around the colours are untouched. */
    assert(table[28] == 28 && table[36] == 36 && table[24] == 24 && table[37] == 37);

    /* Frames: exactly one write each, and none for a repeated colour. */
    for (int i = 0; i < 20; i++) assert(color(0, i, i, i, 255) == 0);
    assert(reads == 1 && gets == 1 && sets == 21);
    assert(color(0, 19, 19, 19, 255) == 0 && sets == 21);

    /* The cache expires, so changes made elsewhere are picked up. */
    table[60] = 99; clock_now += 5;
    assert(color(0, 1, 2, 3, 255) == 0 && gets == 2 && table[60] == 99);

    /* A failed write is reported and the table is read again next time. */
    set_status = 3;
    assert(color(0, 9, 9, 9, 255) == -EINVAL && table[25] == 1);
    set_status = 0;
    assert(color(0, 9, 9, 9, 255) == 0 && gets == 3 && table[25] == 9);

    /* A single zone fills all eight slots. */
    setup(1);
    assert(color(0, 10, 20, 30, 255) == 0);
    for (int slot = 0; slot < 8; slot++) assert(table[25 + slot * 3] == 10 && table[27 + slot * 3] == 30);
    assert(table[24] == 24 && table[49] == 49);

    /* A backlight that is off comes on when a level is set. */
    setup(4); backlight = 0x64;
    assert(color(1, 7, 8, 9, 128) == 0 && switches == 1 && backlight == 0xE4);

    /* The key switches off: later frames must not light the keyboard. */
    backlight = 0x64;
    assert(color(1, 70, 80, 90, 128) == 0 && backlight == 0x64 && hp_kbd_backlight_state() == 0);
    backlight = 0x80 | 50; /* A key with levels: any level counts as on. */
    assert(hp_kbd_backlight_state() == 1);
    backlight_status = 3;
    assert(hp_kbd_backlight_state() == -EIO);
    backlight_status = 0;

    /* Switched off as a whole, the colours stay for the key to bring back. */
    u8 kept[128]; memcpy(kept, table, 128);
    assert(hp_kbd_backlight_off() == 0 && backlight == 0x64);
    for (int z = 0; z < 4; z++) assert(hp_kbd_set_brightness(&hp_kbd_rgb.leds[z].led_cdev, 0) == 0);
    assert(!memcmp(kept, table, 128) && backlight == 0x64);
    /* A brightness lights it again, although the level is the old one. */
    assert(color(1, 70, 80, 90, 128) == 0 && backlight == 0xE4);

    /* Firmware that ignores the switch is reported, not trusted. */
    ignore_switch = true;
    assert(hp_kbd_backlight_off() == -EIO);
    return 0;
}
"#));
}
