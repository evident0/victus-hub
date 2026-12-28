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
fn no_frames_are_not_a_rate() {
    assert_eq!(parse("144"), Some(144));
    for text in ["0", "", "-1", "12.5"] { assert_eq!(parse(text), None, "{text}"); }
}
