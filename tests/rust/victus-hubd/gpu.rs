use super::*;

fn fields(keys: &[&str]) -> NvidiaWanted {
    NvidiaWanted::from_keys(&keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>())
}

#[test]
fn the_app_and_the_overlay_do_not_cancel_each_other() {
    let now = Instant::now();
    let mut demand = Demand::default();
    assert!(demand.ask(fields(&["gpu-temp", "gpu-clock"]), now));
    // The app asks for another reading, then for none at all.
    assert!(demand.ask(fields(&["gpu-power"]), now + Duration::from_secs(1)));
    assert!(!demand.ask(fields(&["cpu-temp"]), now + Duration::from_secs(1)));
    assert_eq!(demand.wanted(now + Duration::from_secs(2)), fields(&["gpu-temp", "gpu-clock", "gpu-power"]));
    // Each counts for as long as it is repeated, without piling up.
    for second in 2..9 { assert!(!demand.ask(fields(&["gpu-temp", "gpu-clock"]), now + Duration::from_secs(second)) || second == 4); }
    assert_eq!(demand.display.len(), 1);
    assert_eq!(demand.wanted(now + Duration::from_secs(9)), fields(&["gpu-temp", "gpu-clock"]));
    assert!(!demand.wanted(now + Duration::from_secs(12)).any(), "the GPU can never sleep");
}

#[test]
fn the_fans_only_need_the_temperature_and_a_switched_off_gpu_nothing() {
    let now = Instant::now();
    let mut demand = Demand { fan: true, ..Demand::default() };
    assert_eq!(demand.wanted(now), fields(&["gpu-temp"]));
    demand.ask(fields(&["gpu-memory"]), now);
    assert_eq!(demand.wanted(now), fields(&["gpu-temp", "gpu-memory"]));
    demand.disabled = true;
    assert!(!demand.wanted(now).any());
}
