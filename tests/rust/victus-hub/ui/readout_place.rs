use super::*;

const MONITOR: (i32, i32) = (1920, 1080);
const SIZE: (i32, i32) = (260, 280);

#[test]
fn the_edges_are_those_of_the_monitor() {
    let places = Spot::EDGES.map(|(spot, _)| place(spot, SIZE, MONITOR));
    assert_eq!(places, [(0, 0), (830, 0), (1660, 0), (0, 400), (1660, 400), (0, 800), (830, 800), (1660, 800)]);
}

#[test]
fn a_moved_readout_stays_on_the_monitor() {
    assert_eq!(place(Spot::At(700, 790), SIZE, MONITOR), (700, 790));
    assert_eq!(place(Spot::At(1900, 1070), SIZE, MONITOR), (1660, 800));
    assert_eq!(place(Spot::At(-5, 40), SIZE, MONITOR), (0, 40));
    assert_eq!(place(Spot::At(50, 50), (3000, 100), MONITOR), (0, 50), "wider than the monitor");
}

#[test]
fn the_middle_of_the_monitor_is_not_a_place() {
    let middle = ((1920 - 260) / 2, (1080 - 280) / 2);
    assert!(closest(middle, SIZE, MONITOR).2 > NEAR * NEAR);
    let (spot, at, distance) = closest((1640, 392), SIZE, MONITOR);
    assert_eq!((spot, at, distance), (Spot::Right, (1660, 400), 464));
}

#[test]
fn it_makes_room_for_the_panel_and_the_box_beside_it() {
    let panel = Area { x: 1515, y: 25, width: 380, height: 540 };
    let side = Area { x: 1240, y: 25, width: 263, height: 400 };
    assert_eq!(beside((1660, 0), SIZE, &[panel]), (1255, 0));
    assert_eq!(beside((1660, 0), SIZE, &[panel, side]), (980, 0));
    assert_eq!(beside((1660, 756), SIZE, &[panel, side]), (1660, 756));
    assert_eq!(beside((300, 0), (1300, 60), &[panel]), (215, 0));
    assert_eq!(beside((1660, 0), SIZE, &[Area { x: 100, y: 0, width: 1800, height: 500 }]), (0, 0));
}

#[test]
fn dragging_snaps_and_comes_loose_again() {
    let to = |by| drag((0, 0), by, SIZE, MONITOR);
    assert_eq!(to((20.0, 20.0)), Moved { spot: Spot::TopLeft, at: (0, 0), outline: Some((0, 0)) });
    assert_eq!(to((22.0, 22.0)), Moved { spot: Spot::At(22, 22), at: (22, 22), outline: Some((0, 0)) });
    assert_eq!(to((400.0, 150.0)), Moved { spot: Spot::At(400, 150), at: (400, 150), outline: None });
    assert_eq!(to((845.0, 8.0)).spot, Spot::Top);
    assert_eq!(to((5000.0, 5000.0)).spot, Spot::BottomRight);
}
