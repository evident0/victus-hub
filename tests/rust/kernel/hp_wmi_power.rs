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
