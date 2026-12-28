use super::*;
use crate::ui::readout::{Settings, Spot};

#[test]
fn settings_survive_saving_beside_the_readouts() {
    let root = victus_core::offline_scratch("graphs");
    let path = root.join("victus-hub/overlay.conf");
    let default = GraphSettings { sensors: vec![], shown: false, pinned: false, x: 24, y: 160, width: 460, height: 80 };
    assert_eq!(GraphSettings::load(&path), default);
    let readout = Settings { pinned: true, spot: Spot::BottomRight, background: 25, ..Settings::default() };
    readout.save(&path).unwrap();
    let ours = GraphSettings { sensors: vec!["cpu-temp", "ram-usage"], shown: true, pinned: true, x: 5, y: 6, width: 700, height: 120 };
    ours.save(&path).unwrap();
    assert_eq!(Settings::load(&path), readout, "saving the graphs lost the readout");
    readout.save(&path).unwrap();
    assert_eq!(GraphSettings::load(&path), ours, "saving the readout lost the graphs");
    std::fs::write(&path, "[graphs]\nsensors=gpu-temp,nonsense,cpu-temp\npinned=perhaps\nx=-4\ny=a\nwidth=3\nheight=0\n").unwrap();
    assert_eq!(GraphSettings::load(&path), GraphSettings { sensors: vec!["cpu-temp", "gpu-temp"], ..default });
    std::fs::write(&path, "[graphs]\npinned=true\n").unwrap();
    assert!(GraphSettings::load(&path).shown, "pinned graphs are shown");
    let _ = std::fs::remove_dir_all(root);
}
