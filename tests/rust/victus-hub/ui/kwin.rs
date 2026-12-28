use super::*;

#[test]
fn the_script_knows_the_overlay() {
    let script = fill_in(STACKING, ":1.42", 77);
    assert!(script.contains("\":1.42\"") && script.contains("Number(\"77\")") && !script.contains('@'));
}

#[test]
fn kwin_tells_what_its_panels_leave() {
    let areas = parse_areas("eDP-1\t0\t0\t1920\t1036\nHDMI-A-1\t48.5\t0\t2511.5\t1440\nbroken\t1\t2\n");
    assert_eq!(areas.len(), 2);
    assert_eq!(areas["eDP-1"], Area { x: 0, y: 0, width: 1920, height: 1036 });
    assert_eq!(areas["HDMI-A-1"].width, 2512);
    assert!(parse_areas("").is_empty());
}
