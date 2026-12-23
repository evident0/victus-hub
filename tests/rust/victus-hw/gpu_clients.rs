use std::os::unix::fs::symlink;

use super::*;
use victus_core::offline_scratch;

fn process(root: &Path, pid: u32, name: &str, target: &str) -> PathBuf {
    let dir = root.join(pid.to_string());
    std::fs::create_dir_all(dir.join("fd")).unwrap();
    std::fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
    let file = dir.join("fd/7");
    symlink(target, &file).unwrap();
    file
}

#[test]
fn only_programs_working_on_the_gpu_count_as_clients() {
    let root = offline_scratch("gpu-clients");
    let mut clients = GpuClients::new(&root);
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    // Nothing readable: do not claim the GPU is unused.
    assert!(clients.in_use(at(0)));
    process(&root, 100, "gnome-shell", "/dev/nvidia0");
    process(&root, 101, "firefox", "/dev/nvidiactl");
    process(&root, 102, "nvidia-persiste", "/dev/nvidia0");
    process(&root, std::process::id(), "test", "/dev/nvidia0");
    assert!(!clients.in_use(at(10)));
    let game = process(&root, 200, "game", "/dev/nvidia0");
    assert!(!clients.in_use(at(11)), "/proc is not searched on every sample");
    assert!(clients.in_use(at(13)));
    assert!(clients.in_use(at(14)));
    // After it exits the temperature is followed a little longer.
    std::fs::remove_file(game).unwrap();
    assert!(clients.in_use(at(15)));
    assert!(clients.in_use(at(40)));
    assert!(!clients.in_use(at(44)));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_gpu_that_never_sleeps_is_always_measured() {
    let root = offline_scratch("gpu-sleep");
    let power = root.join("power");
    std::fs::create_dir_all(&power).unwrap();
    let status = power.join("runtime_status");
    assert!(!gpu_can_sleep(None));
    std::fs::write(power.join("control"), "on\n").unwrap();
    assert!(!gpu_can_sleep(Some(&status)));
    std::fs::write(power.join("control"), "auto\n").unwrap();
    assert!(gpu_can_sleep(Some(&status)));
    let output = root.join("drm/card1/card1-HDMI-A-1");
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("enabled"), "disabled\n").unwrap();
    assert!(gpu_can_sleep(Some(&status)));
    std::fs::write(output.join("enabled"), "enabled\n").unwrap();
    assert!(!gpu_can_sleep(Some(&status)));
    let _ = std::fs::remove_dir_all(root);
}
