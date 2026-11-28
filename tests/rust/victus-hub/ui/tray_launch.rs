use super::*;

#[test]
fn tray_binary_is_resolved_as_the_ui_binary_sibling() {
    assert_eq!(
        tray_path_for(Path::new("/opt/victus-hub-app/releases/x/bin/victus-hub")),
        PathBuf::from("/opt/victus-hub-app/releases/x/bin/victus-hub-tray")
    );
    assert_eq!(
        tray_path_for(Path::new("/home/u/hp_qt/target/debug/victus-hub")),
        PathBuf::from("/home/u/hp_qt/target/debug/victus-hub-tray")
    );
}

#[test]
fn tray_path_prefers_the_existing_sibling_binary() {
    let root = victus_core::offline_scratch("tray-launch");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let exe = root.join("bin/victus-hub");
    std::fs::write(&exe, b"").unwrap();
    let sibling = root.join("bin/victus-hub-tray");
    std::fs::write(&sibling, b"").unwrap();
    assert_eq!(tray_path(Some(&exe)), Some(sibling));
}
