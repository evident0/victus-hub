use super::*;

#[test]
fn the_script_knows_the_overlay() {
    let script = fill_in(STACKING, ":1.42", 77);
    assert!(script.contains("Number(\"77\")") && !script.contains('@'));
}
