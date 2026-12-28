use super::*;

#[test]
fn the_overlay_is_started_from_the_trays_own_release() {
    let root = victus_core::offline_scratch("tray-overlay");
    let tray = root.join("victus-hub-tray");
    assert_eq!(program(Some(&tray)), PathBuf::from(INSTALLED_PROGRAM));
    let sibling = root.join("victus-hub-overlay");
    std::fs::write(&sibling, b"").unwrap();
    assert_eq!(program(Some(&tray)), sibling);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_key_is_what_qt_calls_shift_f2() {
    assert_eq!(SHIFT_F2, 50_331_697);
}
