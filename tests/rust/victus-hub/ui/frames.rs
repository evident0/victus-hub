use super::*;

#[test]
fn the_script_knows_whom_to_tell() {
    let script = crate::ui::kwin::fill_in(SCRIPT, ":1.42", 77);
    assert!(script.contains("\":1.42\"") && script.contains("Number(\"77\")") && !script.contains('@'));
    for name in [PATH, "io.github.evident0.VictusHub.Frames", "\"Show\""] {
        assert!(script.contains(name), "{name}");
    }
}

#[test]
fn reports_are_read_or_refused() {
    assert_eq!(parse("3 5000 40 20 0"), Some(Report { window: 3, now: 5000.0, times: vec![4960.0, 4980.0, 5000.0] }));
    assert_eq!(parse("3 5000"), Some(Report { window: 3, now: 5000.0, times: vec![] }));
    for text in ["", "3", "3 x", "-1 5000", "3 5000 x", "3 5000 -4", "3 NaN"] { assert_eq!(parse(text), None, "{text}"); }
}

fn steady(count: usize, length: f64) -> FrameTimes {
    let mut frames = FrameTimes::default();
    for index in 0..count { frames.add(index as f64 * length); }
    frames
}

#[test]
fn a_steady_game_has_the_same_rate_everywhere() {
    let mut frames = steady(1001, 10.0);
    let rates = frames.read(10_000.0);
    assert!((rates.fps.unwrap() - 100.0).abs() < 0.01 && (rates.low.unwrap() - 100.0).abs() < 0.01, "{rates:?}");
    assert_eq!(rates.graph.len(), SLICES);
    assert!(rates.graph.iter().all(|slice| *slice == Some(10.0)));
}

#[test]
fn stutters_lower_the_low_and_stand_out() {
    let mut frames = FrameTimes::default();
    let mut time = 0.0;
    for index in 1..=1000 {
        time += if index % 50 == 0 { 50.0 } else { 10.0 };
        frames.add(time);
    }
    let rates = frames.read(time);
    assert!((rates.low.unwrap() - 20.0).abs() < 0.01, "{:?}", rates.low);
    assert!(rates.fps.unwrap() > 80.0);
    assert!(rates.graph.iter().flatten().any(|length| (*length - 50.0).abs() < 0.01));
}

#[test]
fn too_little_is_not_a_rate() {
    assert_eq!(FrameTimes::default().read(0.0), Rates::default());
    assert_eq!(steady(1, 10.0).read(0.0), Rates::default());
    assert_eq!(steady(300, 10.0).read(3000.0).low, None, "a 1% low from three frames");
    assert_eq!(steady(1001, 10.0).read(12_000.0), Rates::default(), "a game that stopped still had a rate");
    // Ten seconds of loading are no frame, and frames older than a minute go.
    let mut frames = steady(1001, 10.0);
    for index in 0..=1000 { frames.add(20_000.0 + f64::from(index) * 10.0); }
    assert!((frames.read(30_000.0).low.unwrap() - 100.0).abs() < 0.01);
    assert_eq!(frames.read(90_000.0), Rates::default());
}

#[test]
fn the_low_is_that_of_the_sorted_lengths() {
    // Uneven lengths, over more than the minute and the frames that are kept.
    for (count, base) in [(4_000_u32, 14.0), (30_000, 3.5), (80_000, 0.9)] {
        let (mut frames, mut times, mut time) = (FrameTimes::default(), Vec::new(), 0.0);
        for index in 0..count {
            time += base + f64::from(index.wrapping_mul(7919) % 997) / 200.0;
            frames.add(time);
            times.push(time);
        }
        let low = frames.read(time).low.unwrap();
        times.retain(|kept| *kept >= time - KEPT);
        let times = &times[times.len().saturating_sub(MOST)..];
        let mut lengths = times.windows(2).map(|pair| pair[1] - pair[0]).collect::<Vec<_>>();
        lengths.sort_by(f64::total_cmp);
        let exact = 1000.0 / lengths[lengths.len() * 99 / 100];
        assert!((low / exact - 1.0).abs() < 0.005, "{count}: {low} is not {exact}");
        // Nothing is left behind by frames that went.
        assert_eq!(frames.counts.iter().map(|count| *count as usize).sum::<usize>(), lengths.len());
        frames.read(time + 2.0 * KEPT);
        assert!(frames.lengths == 0 && frames.counts.iter().all(|count| *count == 0));
    }
}
