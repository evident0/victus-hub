use super::*;
use victus_core::offline_scratch;

#[test]
fn two_samples_become_watts_inside_the_scratch_tree() {
    let root = offline_scratch("rapl");
    let package = root.join("intel-rapl:0");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("energy_uj"), "1000000\n").unwrap();
    std::fs::write(package.join("max_energy_range_uj"), "100000000\n").unwrap();
    let mut sampler = RaplSampler::default();
    assert!(matches!(sampler.read(&root, Duration::from_secs(0)), CpuPowerSample::Sampling { .. }));
    std::fs::write(package.join("energy_uj"), "3000000\n").unwrap();
    match sampler.read(&root, Duration::from_secs(1)) {
        CpuPowerSample::Watts { watts, .. } => assert!((watts - 2.0).abs() < 1e-9),
        other => panic!("{other:?}"),
    }
    // Another program asks right after this one.
    std::fs::write(package.join("energy_uj"), "3100000\n").unwrap();
    assert!(matches!(sampler.read(&root, Duration::from_millis(1005)), CpuPowerSample::Watts { watts, .. } if (watts - 2.0).abs() < 1e-9));
    std::fs::write(package.join("energy_uj"), "9000000\n").unwrap();
    assert!(matches!(sampler.read(&root, Duration::from_secs(3)), CpuPowerSample::Watts { watts, .. } if (watts - 3.0).abs() < 1e-9));
    assert!(matches!(sampler.read(&root, Duration::from_secs(3600)), CpuPowerSample::Sampling { .. }), "the power of the last hour");
    let _ = std::fs::remove_dir_all(root);
}
