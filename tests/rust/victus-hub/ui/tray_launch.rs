use super::*;

#[test]
fn other_programs_are_found_beside_the_ui_binary() {
    let root = victus_core::offline_scratch("tray-launch");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let exe = root.join("bin/victus-hub");
    std::fs::write(&exe, b"").unwrap();
    assert_eq!(program_path(Some(&exe), "victus-hub-made-up"), None);
    for name in ["victus-hub-tray", "victus-hub-overlay"] {
        let sibling = root.join("bin").join(name);
        std::fs::write(&sibling, b"").unwrap();
        assert_eq!(program_path(Some(&exe), name), Some(sibling));
    }
    let _ = std::fs::remove_dir_all(root);
}
