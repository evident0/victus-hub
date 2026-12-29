use super::*;
use victus_core::offline_scratch;

#[test]
fn battery_telemetry_does_not_trigger_profile_queries() {
    use gio::glib::variant::ToVariant;
    let parameters = |key: &str| ("org.freedesktop.UPower", std::collections::HashMap::from([(key.to_owned(), true.to_variant())]), Vec::<String>::new()).to_variant();
    assert!(relevant_host_properties("/org/freedesktop/UPower", &parameters("OnBattery")));
    assert!(!relevant_host_properties("/org/freedesktop/UPower", &parameters("Percentage")));
    assert!(!relevant_host_properties("/org/freedesktop/UPower/devices/battery_BAT0", &parameters("Percentage")));
    assert!(relevant_host_properties("/net/hadess/PowerProfiles", &parameters("ActiveProfile")));
    let invalidated = ("net.hadess.PowerProfiles", std::collections::HashMap::<String, gio::glib::Variant>::new(), vec!["ActiveProfile"]).to_variant();
    assert!(relevant_host_properties("/net/hadess/PowerProfiles", &invalidated));
}

#[test]
fn host_readers_use_the_scratch_tree() {
    let root = offline_scratch("host");
    assert!(root.starts_with(std::env::temp_dir()));
    let tuned = root.join("active_profile");
    std::fs::write(&tuned, "performance\n").unwrap();
    assert_eq!(profile_from_active_file(&tuned), Some(2));
    assert!(!cpu_is_intel(&root.join("missing-cpuinfo")));
    std::fs::write(root.join("cpuinfo"), "vendor_id : AuthenticAMD\n").unwrap();
    assert!(!cpu_is_intel(&root.join("cpuinfo")));
    let supply = root.join("power_supply/AC");
    std::fs::create_dir_all(&supply).unwrap();
    std::fs::write(supply.join("type"), "Mains\n").unwrap();
    std::fs::write(supply.join("online"), "0\n").unwrap();
    assert_eq!(victus_hw::ac_online(&root.join("power_supply")), Some(false));
    let pci = root.join("pci/0000:01:00.0");
    std::fs::create_dir_all(&pci).unwrap();
    std::fs::write(pci.join("vendor"), "0x10de\n").unwrap();
    std::fs::write(pci.join("class"), "0x030200\n").unwrap();
    std::fs::create_dir_all(pci.join("power")).unwrap();
    std::fs::write(pci.join("power/runtime_status"), "active\n").unwrap();
    let status = find_nvidia_runtime(&root.join("pci")).unwrap();
    assert!(status.starts_with(&root));
    assert!(status.ends_with("runtime_status"));
    let (program, args, _) = profile_command(0, Some(Path::new("/usr/sbin/tuned-adm")), &["powersave".into()], None).unwrap();
    assert_eq!(args, vec!["profile".to_owned(), "powersave".to_owned()]);
    assert_eq!(program, Path::new("/usr/sbin/tuned-adm"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ac_online_follows_mains_then_battery_status() {
    let root = offline_scratch("ac-online");
    let supply = root.join("power");
    std::fs::create_dir_all(supply.join("AC")).unwrap();
    std::fs::write(supply.join("AC/type"), "Mains\n").unwrap();
    std::fs::write(supply.join("AC/online"), "1\n").unwrap();
    assert_eq!(victus_hw::ac_online(&supply), Some(true));
    std::fs::remove_dir_all(supply.join("AC")).unwrap();
    std::fs::create_dir_all(supply.join("BAT0")).unwrap();
    std::fs::write(supply.join("BAT0/type"), "Battery\n").unwrap();
    for (status, expected) in [("Discharging", Some(false)), ("Full", Some(true)), ("Charging", Some(true)), ("Not charging", Some(true)), ("Unknown", None)] {
        std::fs::write(supply.join("BAT0/status"), status).unwrap();
        assert_eq!(victus_hw::ac_online(&supply), expected, "{status}");
    }
    std::fs::write(root.join("cpuinfo"), "vendor_id : GenuineIntel\n").unwrap();
    assert!(cpu_is_intel(&root.join("cpuinfo")));
    let _ = std::fs::remove_dir_all(root);
}

/// A `dbus-daemon` of our own, so nothing here can reach the host's buses.
struct PrivateBus(std::process::Child, String);

impl PrivateBus {
    fn start(root: &Path) -> Option<Self> {
        use std::io::BufRead;
        let config = root.join("bus.conf");
        std::fs::write(&config, format!(
            "<busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            root.join("bus").display(),
        )).unwrap();
        let mut child = std::process::Command::new("dbus-daemon").arg("--nofork").arg("--print-address")
            .arg(format!("--config-file={}", config.display()))
            .stdout(std::process::Stdio::piped()).spawn().ok()?;
        let mut address = String::new();
        std::io::BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
        Some(Self(child, address.trim().to_owned()))
    }

    fn connect(&self) -> gio::DBusConnection {
        gio::DBusConnection::for_address_sync(&self.1,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None, None::<&gio::Cancellable>).unwrap()
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_running_power_profiles_service_is_asked_before_tuned() {
    use gio::glib::variant::ToVariant;
    use std::sync::{mpsc, Mutex};
    const NAME: &str = "net.hadess.PowerProfiles";
    let root = offline_scratch("ppd");
    let tuned = root.join("active_profile");
    std::fs::write(&tuned, "balanced-battery\n").unwrap();
    let Some(bus) = PrivateBus::start(&root) else { return };
    let client = bus.connect();

    // Nothing owns the name: leave the switch to tuned-adm, and read its file.
    assert!(set_bus_profile(&client, 2).is_none());
    assert_eq!(read_bus_profile(&tuned, Some(&client)), Some(0));

    let active = Arc::new(Mutex::new("balanced".to_owned()));
    let (ready, started) = mpsc::channel();
    let server = bus.connect();
    let shared = Arc::clone(&active);
    let service = std::thread::spawn(move || {
        let context = gio::glib::MainContext::new();
        context.with_thread_default(|| {
            let node = gio::DBusNodeInfo::for_xml("<node><interface name='net.hadess.PowerProfiles'><property name='ActiveProfile' type='s' access='readwrite'/></interface></node>").unwrap();
            let get = Arc::clone(&shared);
            let _object = server.register_object("/net/hadess/PowerProfiles", &node.lookup_interface(NAME).unwrap())
                .property(move |_, _, _, _, _| get.lock().unwrap().to_variant())
                .set_property(move |_, _, _, _, _, value| {
                    let name = value.get::<String>().unwrap();
                    // Hardware without a performance driver refuses that profile.
                    let known = name != "performance";
                    if known { *shared.lock().unwrap() = name; }
                    known
                }).build().unwrap();
            server.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName",
                Some(&(NAME, 0_u32).to_variant()), None, gio::DBusCallFlags::NONE, 2000, None::<&gio::Cancellable>).unwrap();
            let main_loop = gio::glib::MainLoop::new(Some(&context), false);
            ready.send(main_loop.clone()).unwrap();
            main_loop.run();
        }).unwrap();
    });
    let main_loop = started.recv().unwrap();

    // tuned-ppd shows Balanced on battery as `balanced-battery`; the service is right.
    assert_eq!(read_bus_profile(&tuned, Some(&client)), Some(1));
    assert!(set_bus_profile(&client, 0).unwrap().is_ok());
    assert_eq!(*active.lock().unwrap(), "power-saver");
    assert_eq!(read_bus_profile(&tuned, Some(&client)), Some(0));
    assert!(set_bus_profile(&client, 2).unwrap().is_err());

    // A profile outside the three (tuned-ppd's "unknown") falls back to the file.
    *active.lock().unwrap() = "unknown".into();
    std::fs::write(&tuned, "throughput-performance\n").unwrap();
    assert_eq!(read_bus_profile(&tuned, Some(&client)), Some(2));
    main_loop.quit();
    service.join().unwrap();
    drop(bus);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_profile_the_firmware_refused_is_noticed() {
    let root = offline_scratch("firmware-profile");
    let check = |index| firmware_profile_mismatch(&root, index);
    assert_eq!(check(2), None);
    // amd-pmf accepts every profile and changes nothing.
    for (dir, name, choices, profile) in [
        ("platform-profile-0", "amd-pmf", "low-power balanced performance", "performance"),
        ("platform-profile-1", "hp-wmi", "cool balanced performance", "balanced"),
    ] {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in [("name", name), ("choices", choices), ("profile", profile)] { std::fs::write(dir.join(file), format!("{text}\n")).unwrap(); }
    }
    assert_eq!(check(2).as_deref(), Some("balanced"));
    assert_eq!(check(0).as_deref(), Some("balanced"));
    assert_eq!(check(1), None);
    let hp = root.join("platform-profile-1");
    std::fs::write(hp.join("profile"), "cool\n").unwrap();
    assert_eq!(check(0), None);
    std::fs::write(hp.join("profile"), "custom\n").unwrap();
    assert_eq!(check(0), None);
    // A mode this laptop does not have cannot have been refused.
    std::fs::write(hp.join("choices"), "balanced performance\n").unwrap();
    std::fs::write(hp.join("profile"), "balanced\n").unwrap();
    assert_eq!(check(0), None);
    let _ = std::fs::remove_dir_all(root);
}
