use super::*;

#[test]
fn dragging_one_point_cannot_raise_its_neighbors() {
    let mut points = vec![FanPoint { temp: 30, speed: 20 }, FanPoint { temp: 60, speed: 40 }, FanPoint { temp: 100, speed: 80 }];
    move_point(&mut points, 1, 70, 95);
    assert_eq!(points[1], FanPoint { temp: 70, speed: 80 });
    assert_eq!(points[2], FanPoint { temp: 100, speed: 80 });
    assert!(insert_point(&mut points, 70, 20).is_none());
    let index = insert_point(&mut points, 50, 100).unwrap();
    assert_eq!(points[index].speed, 50);
}

#[test]
fn every_key_of_a_per_key_keyboard_can_be_clicked() {
    let keys = victus_hw::sample_keys();
    for (width, height) in [(900.0, 260.0), (420.0, 400.0)] {
        for (index, (x, y, w, h)) in spot_boxes(width, height, false, &keys).into_iter().enumerate() {
            assert!(x >= 0.0 && y >= 0.0 && x + w <= width && y + h <= height);
            assert_eq!(key_at(width, height, &keys, x + w / 2.0, y + h / 2.0), Some(index));
        }
        assert_eq!(key_at(width, height, &keys, -5.0, -5.0), None);
    }
}
