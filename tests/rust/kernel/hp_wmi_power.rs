use super::hp_wmi_fan_runtime_tests::{extract_function, run_c};

fn driver_source() -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel/hp-wmi/hp-wmi.c")).unwrap()
}

/// Source text from `start` up to and including the next `end`.
fn piece<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let at = source.find(start).unwrap_or_else(|| panic!("{start}"));
    &source[at..at + source[at..].find(end).unwrap_or_else(|| panic!("{end}")) + end.len()]
}

const LIMIT_MOCKS: &str = r#"
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
typedef uint8_t u8;
typedef uint64_t u64;
#define ARRAY_SIZE(a) ((int)(sizeof(a) / sizeof((a)[0])))
#define GENMASK_ULL(h, l) (((~0ULL) << (l)) & (~0ULL >> (63 - (h))))
#define DMI_BOARD_NAME 0
#define HP_POWER_LIMIT_DEFAULT 0
#define MSR_PKG_POWER_LIMIT 0x610
#define X86_VENDOR_INTEL 0
#define pr_warn(...) ((void)0)
static struct { int x86_vendor; } boot_cpu_data;
static const char *board = "8C9C";
static u64 msr;
static int resets, sleeps, collapse_after = -1;
static const char *dmi_get_system_info(int field) { (void)field; return board; }
static int match_string(const char * const *list, int count, const char *name)
{ for (int i = 0; i < count; i++) if (!strcmp(list[i], name)) return i; return -22; }
static int rdmsrq_safe(int reg, u64 *value) { assert(reg == 0x610); *value = msr; return 0; }
static int wrmsrq_safe(int reg, u64 value) { assert(reg == 0x610); msr = value; return 0; }
static void msleep(int ms) { (void)ms; if (++sleeps == collapse_after) msr = 0; }
static int victus_s_set_cpu_pl1_pl2(u8 pl1, u8 pl2)
{ assert(!pl1 && !pl2); resets++; if (!collapse_after) msr &= ~0x7fffULL; return 0; }
"#;

const LIMIT_TEST: &str = r#"
int main(void)
{
    const u64 limits = 0x00428320001a8208ULL;
    /* Firmware that means it: the limits it chose stay. */
    msr = limits;
    assert(victus_s_reset_cpu_power_limits() == 0 && resets == 1 && msr == limits);
    /* A listed board is never asked. */
    board = "8D40";
    assert(victus_s_reset_cpu_power_limits() == 0 && resets == 1);
    /* An AMD CPU has no such register to check, and is asked as before. */
    board = "8C9C"; boot_cpu_data.x86_vendor = 2; collapse_after = 0;
    assert(victus_s_reset_cpu_power_limits() == 0 && resets == 2 && msr != limits);
    /* 0 W a moment later: the old limits return, and it is not asked again. */
    boot_cpu_data.x86_vendor = X86_VENDOR_INTEL;
    msr = limits; collapse_after = sleeps + 1;
    assert(victus_s_reset_cpu_power_limits() == 0 && resets == 3 && msr == limits);
    assert(victus_s_reset_cpu_power_limits() == 0 && resets == 3);
    return 0;
}
"#;

#[test]
fn a_power_limit_reset_never_leaves_the_cpu_at_zero_watts() {
    let source = driver_source();
    run_c(&[
        LIMIT_MOCKS,
        piece(&source, "static const char * const literal_power_limit_boards[]", "};"),
        piece(&source, "#define RAPL_PL_POWER", "RAPL_PL2_SHIFT\t\t32\n"),
        &extract_function(&source, "victus_s_limits_collapsed"),
        &extract_function(&source, "victus_s_reset_cpu_power_limits"),
        LIMIT_TEST,
    ].join("\n"));
}

const PROFILE_MOCKS: &str = r#"
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
typedef uint8_t u8;
enum platform_profile_option {
    PLATFORM_PROFILE_LOW_POWER, PLATFORM_PROFILE_COOL, PLATFORM_PROFILE_BALANCED, PLATFORM_PROFILE_PERFORMANCE,
};
#define HP_EC_OFFSET_UNKNOWN 1
#define HP_NO_THERMAL_PROFILE_OFFSET 2
#define pr_err(...) ((void)0)
#define pr_warn_once(...) ((void)0)
struct thermal_profile_params { u8 performance, balanced, low_power, ec_tp_offset; };
static const struct thermal_profile_params victus_s_thermal_params = {1, 0, 0, HP_EC_OFFSET_UNKNOWN};
static const struct thermal_profile_params omen_v1_thermal_params = {0x31, 0x30, 0x30, 0x59};
struct hp_wmi_board_params { bool firmware_gpu_power; };
static const struct hp_wmi_board_params board_params;
static const struct hp_wmi_board_params *active_board_params = &board_params;
static enum platform_profile_option active_platform_profile;
enum hp_gpu_power { HP_GPU_POWER_AUTO, HP_GPU_POWER_BASE, HP_GPU_POWER_BOOST, HP_GPU_POWER_MAX };
static enum hp_gpu_power gpu_power_choice;
static u8 mode;
static bool ctgp, ppab;
static int gpu_status, mode_status, gpu_writes;
static const struct thermal_profile_params *hp_wmi_thermal_profile(void) { return &omen_v1_thermal_params; }
static int ec_read(u8 offset, u8 *value) { assert(offset == 0x59); *value = mode; return 0; }
static int hp_wmi_get_fan_count_userdefine_trigger(void) { return 2; }
static int omen_thermal_profile_set(int value) { if (!mode_status) mode = value; return mode_status; }
static int victus_s_gpu_thermal_profile_get(bool *c, bool *p, u8 *dstate, u8 *temp)
{ if (gpu_status) return gpu_status; *c = ctgp; *p = ppab; *dstate = 1; *temp = 87; return 0; }
static int victus_s_gpu_thermal_profile_set(bool c, bool p, u8 dstate)
{ assert(dstate == 1); if (gpu_status) return gpu_status; gpu_writes++; ctgp = c; ppab = p; return 0; }
"#;

const PROFILE_TEST: &str = r#"
int main(void)
{
    enum platform_profile_option profile;
    for (int p = PLATFORM_PROFILE_LOW_POWER; p <= PLATFORM_PROFILE_PERFORMANCE; p++) {
        if (p == PLATFORM_PROFILE_COOL) continue;
        assert(platform_profile_victus_s_set_ec(p) == 0);
        assert(platform_profile_victus_s_get_ec(&profile) == 0 && (int)profile == p);
    }
    assert(mode == 0x31 && ctgp && ppab && gpu_writes == 3);
    /* A chosen GPU level outlives profile changes and does not disguise them. */
    for (gpu_power_choice = HP_GPU_POWER_BASE; gpu_power_choice <= HP_GPU_POWER_MAX; gpu_power_choice++) {
        for (int p = PLATFORM_PROFILE_LOW_POWER; p <= PLATFORM_PROFILE_PERFORMANCE; p++) {
            if (p == PLATFORM_PROFILE_COOL) continue;
            assert(platform_profile_victus_s_set_ec(p) == 0);
            active_platform_profile = p;
            assert(platform_profile_victus_s_get_ec(&profile) == 0 && (int)profile == p);
            assert(ctgp == (gpu_power_choice == HP_GPU_POWER_MAX) && ppab == (gpu_power_choice != HP_GPU_POWER_BASE));
        }
    }
    gpu_power_choice = HP_GPU_POWER_AUTO;
    /* The GPU is off: every profile still works, and one can be read. */
    for (gpu_status = -EINVAL; gpu_status <= 3; gpu_status += 3 + EINVAL) {
        assert(platform_profile_victus_s_set_ec(PLATFORM_PROFILE_BALANCED) == 0 && mode == 0x30);
        assert(platform_profile_victus_s_get_ec(&profile) == 0 && profile == PLATFORM_PROFILE_BALANCED);
        assert(platform_profile_victus_s_set_ec(PLATFORM_PROFILE_PERFORMANCE) == 0 && mode == 0x31);
    }
    /* A refused mode is still an error. */
    mode_status = -EINVAL;
    assert(platform_profile_victus_s_set_ec(PLATFORM_PROFILE_BALANCED) == -EINVAL);
    return 0;
}
"#;

#[test]
fn profiles_work_while_the_gpu_is_switched_off() {
    let source = driver_source();
    run_c(&[
        PROFILE_MOCKS,
        &extract_function(&source, "platform_profile_victus_s_get_ec"),
        &extract_function(&source, "hp_wmi_write_gpu_power"),
        &extract_function(&source, "hp_wmi_set_gpu_power"),
        &extract_function(&source, "platform_profile_victus_s_set_ec"),
        PROFILE_TEST,
    ].join("\n"));
}

const GAIN_MOCKS: &str = r#"
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
typedef uint8_t u8;
#define ARRAY_SIZE(a) ((int)(sizeof(a) / sizeof((a)[0])))
#define DMI_BOARD_NAME 0
#define U8_MAX UINT8_MAX
#define HP_POWER_LIMIT_NO_CHANGE 0xff
#define HPWMI_GET_SYSTEM_DESIGN_DATA 0x28
#define HPWMI_SET_POWER_LIMITS_QUERY 0x29
#define HPWMI_GM 0
#define pr_warn_once(...) ((void)0)
static const char *board = "8BD4";
static u8 base = 45, sent[4], power_gain_choice;
static int calls, refusal;
static bool known = true;
static const char *dmi_get_system_info(int field) { (void)field; return board; }
static int match_string(const char * const *list, int count, const char *name)
{ for (int i = 0; i < count; i++) if (!strcmp(list[i], name)) return i; return -22; }
static bool is_victus_s_thermal_profile(void) { return known; }
static bool is_omen_thermal_profile(void) { return false; }
static bool is_victus_thermal_profile(void) { return false; }
static int hp_wmi_perform_query(int query, int command, void *data, int in, int out)
{
    (void)command; assert(in == 4);
    if (query == HPWMI_GET_SYSTEM_DESIGN_DATA) { assert(out == 128); ((u8 *)data)[8] = base; return 0; }
    assert(query == HPWMI_SET_POWER_LIMITS_QUERY && !out);
    calls++; memcpy(sent, data, 4); return refusal;
}
"#;

const GAIN_TEST: &str = r#"
int main(void)
{
    static const u8 plus_ten[4] = {0xff, 0xff, 0xff, 55}, none[4] = {0xff, 0xff, 0xff, 45};
    hp_wmi_reapply_power_gain();
    assert(!calls);
    assert(hp_wmi_write_power_gain(10) == 0 && !memcmp(sent, plus_ten, 4));
    power_gain_choice = 10;
    hp_wmi_reapply_power_gain();
    assert(calls == 2 && !memcmp(sent, plus_ten, 4));
    assert(hp_wmi_write_power_gain(0) == 0 && !memcmp(sent, none, 4));
    refusal = 3;
    assert(hp_wmi_write_power_gain(5) == -EOPNOTSUPP);
    calls = 0; refusal = 0;
    /* No budget, a nonsensical one, a board known not to use it, an unknown one. */
    base = 0; assert(hp_wmi_write_power_gain(5) == -EOPNOTSUPP);
    base = 250; assert(hp_wmi_write_power_gain(5) == -EOPNOTSUPP);
    base = 45; board = "8D26"; assert(hp_wmi_write_power_gain(5) == -EOPNOTSUPP);
    board = "8BD4"; known = false; assert(hp_wmi_write_power_gain(5) == -EOPNOTSUPP);
    assert(!calls);
    return 0;
}
"#;

#[test]
fn power_gain_raises_only_the_shared_budget() {
    let source = driver_source();
    run_c(&[
        GAIN_MOCKS,
        piece(&source, "struct victus_power_limits {", "};"),
        "#define HP_POWER_GAIN_MAX 15",
        piece(&source, "static const char * const no_power_gain_boards[]", "};"),
        &extract_function(&source, "hp_wmi_shared_power_budget"),
        &extract_function(&source, "hp_wmi_write_power_gain"),
        &extract_function(&source, "hp_wmi_reapply_power_gain"),
        GAIN_TEST,
    ].join("\n"));
}
