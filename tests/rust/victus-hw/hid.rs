use super::*;
use std::os::unix::fs::symlink;
use victus_core::offline_scratch;

/// Usage page FF13, one 64-byte input and output report without an id.
const VENDOR: &[u8] = &[0x06, 0x13, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x75, 0x08, 0x95, 0x40, 0x09, 0x01, 0x81, 0x02, 0x09, 0x02, 0x91, 0x02, 0xc0];

#[test]
fn descriptors_give_collections_and_report_lengths() {
    let (collections, numbered) = parse_descriptor(VENDOR);
    assert!(!numbered);
    assert_eq!(collections.len(), 1);
    let item = &collections[0];
    assert_eq!((item.usage_page, item.usage, item.input_len, item.output_len), (0xff13, 1, 65, 65));

    // A keyboard and a lighting collection that share an interface, a long item
    // to skip, pushed globals, and feature reports of different lengths.
    let mut data = vec![0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x09, 0x75, 0x01, 0x95, 0x0c, 0x81, 0x02, 0xc0];
    data.extend([0xfe, 0x02, 0x00, 0xaa, 0xbb]);
    data.extend([0x05, 0x59, 0x09, 0x01, 0xa1, 0x01, 0x75, 0x08]);
    data.extend([0x85, 0x01, 0x95, 0x16, 0xb1, 0x03]);
    data.extend([0xa4, 0x85, 0x04, 0x95, 0x02, 0xa1, 0x02, 0xb1, 0x02, 0x95, 0x30, 0xb1, 0x02, 0xc0, 0xb4, 0xb1, 0x02, 0xc0]);
    let (collections, numbered) = parse_descriptor(&data);
    assert!(numbered);
    assert_eq!(collections.len(), 2);
    assert_eq!(collections[0].input_len, 3);
    assert_eq!((collections[1].usage_page, collections[1].usage), (0x59, 1));
    assert_eq!(collections[1].features, BTreeMap::from([(1, 45), (4, 51)]));
}

#[test]
fn broken_descriptors_do_not_panic() {
    for end in 0..VENDOR.len() { parse_descriptor(&VENDOR[..end]); }
    parse_descriptor(&[0xfe]);
    parse_descriptor(&[0xfe, 0xff, 0x00]);
    parse_descriptor(&[0xc0, 0xb4, 0x81, 0x02]);
    // Report size and count of four billion, twice.
    let huge = [0xa1, 0x01, 0x77, 0xff, 0xff, 0xff, 0xff, 0x97, 0xff, 0xff, 0xff, 0xff, 0x81, 0x02, 0x81, 0x02, 0xc0];
    parse_descriptor(&huge);
}

#[test]
fn devices_are_read_from_sysfs_with_their_usb_interface() {
    let root = offline_scratch("hidraw");
    let class = root.join("class");
    fs::create_dir_all(&class).unwrap();
    let add = |name: &str, interface: Option<&str>, id: &str| {
        let parent = root.join("devices").join(name);
        let device = parent.join("0003:0461:4E9A.0001");
        let node = device.join("hidraw").join(name);
        fs::create_dir_all(&node).unwrap();
        fs::write(device.join("uevent"), format!("DRIVER=hid-generic\nHID_ID={id}\nHID_NAME=x\n")).unwrap();
        fs::write(device.join("report_descriptor"), VENDOR).unwrap();
        if let Some(interface) = interface { fs::write(parent.join("bInterfaceNumber"), interface).unwrap(); }
        symlink("../..", node.join("device")).unwrap();
        symlink(&node, class.join(name)).unwrap();
    };
    add("hidraw0", Some("02\n"), "0003:00000461:00004E9A");
    add("hidraw1", None, "0018:000004F3:00003195");
    add("hidraw2", None, "nonsense");
    let found = hid_devices(&class, Path::new("/dev"));
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].vendor, found[0].product, found[0].interface), (0x0461, 0x4e9a, Some(2)));
    assert_eq!(found[0].node, Path::new("/dev/hidraw0"));
    assert_eq!((found[1].vendor, found[1].interface), (0x04f3, None));
    assert!(hid_devices(&root.join("missing"), Path::new("/dev")).is_empty());
    let _ = fs::remove_dir_all(root);
}
