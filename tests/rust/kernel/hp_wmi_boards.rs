use std::collections::BTreeMap;

fn driver_source() -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel/hp-wmi/hp-wmi.c")).unwrap()
}

fn string_table(source: &str, name: &str) -> Vec<String> {
    let start = source.find(&format!("{name}[] = {{")).unwrap_or_else(|| panic!("{name}"));
    let body = &source[start..start + source[start..].find("};").unwrap()];
    body.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

/// Board id to parameter set, in table order.
fn feature_boards(source: &str) -> Vec<(String, String)> {
    let start = source.find("hp_wmi_feature_boards[] __initconst = {").unwrap();
    let body = &source[start..start + source[start..].find("\n};").unwrap()];
    body.split("DMI_MATCH(DMI_BOARD_NAME, \"").skip(1).map(|entry| {
        let params = entry.split("(void *)&").nth(1).unwrap().split(',').next().unwrap();
        (entry[..4].to_owned(), params.to_owned())
    }).collect()
}

#[test]
fn every_board_is_listed_once_with_its_verified_thermal_layout() {
    let source = driver_source();
    let entries = feature_boards(&source);
    let boards: BTreeMap<_, _> = entries.iter().cloned().collect();
    assert_eq!(boards.len(), entries.len(), "duplicate feature board");
    let omen = string_table(&source, "omen_thermal_profile_boards");
    assert!(string_table(&source, "omen_gpu_power_boards").iter().all(|board| omen.contains(board)));
    let victus = string_table(&source, "victus_thermal_profile_boards");
    assert!(victus.iter().all(|board| !omen.contains(board) && !boards.contains_key(board)));
    for (board, params) in [
        // Thermal policy v0: modes 0x00 and 0x01.
        ("8A50", "victus_s_board_params"),
        ("8C2E", "victus_s_board_params"),
        ("8C30", "victus_s_board_params"),
        ("8C2F", "victus_s_firmware_gpu_board_params"),
        // Thermal policy v1: modes 0x30 and 0x31.
        ("8C9D", "omen_v1_unknown_ec_board_params"),
        ("8CC0", "omen_v1_unknown_ec_board_params"),
        ("8F21", "omen_v1_unknown_ec_board_params"),
        ("8C74", "omen_v1_unknown_ec_board_params"),
        ("8F1E", "omen_v1_firmware_gpu_board_params"),
        // As in the mainline driver.
        ("8DE1", "victus_s_board_params"),
        ("8F1C", "omen_v1_legacy_board_params"),
    ] {
        assert_eq!(boards.get(board).map(String::as_str), Some(params), "{board}");
    }
    for board in ["88EE", "88F9", "8A26"] {
        assert!(victus.iter().any(|item| item == board), "{board}");
    }
}
