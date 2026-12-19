use super::*;
use crate::platform::linux::test_support::TempDir;
use std::os::unix::fs::symlink;

fn snapshot(interfaces: &[(&str, &[&str])]) -> UplinkSnapshot {
    let interfaces = interfaces
        .iter()
        .map(|(name, addresses)| UplinkInterface {
            name: (*name).to_string(),
            addresses: addresses
                .iter()
                .map(|address| address.parse().expect("valid test address"))
                .collect(),
        })
        .collect();
    UplinkSnapshot::new(interfaces)
}

fn sysfs_fixture(dir: &TempDir) -> PathBuf {
    let sys = dir.join("sys");
    fs::create_dir_all(dir.join("sys/class/net")).expect("create class net");
    fs::create_dir_all(dir.join("sys/devices/virtual/net")).expect("create virtual net");
    sys
}

fn add_link(sys: &Path, name: &str, operstate: &str, physical: bool) {
    let target = if physical {
        sys.join("devices/pci0000:00/net").join(name)
    } else {
        sys.join("devices/virtual/net").join(name)
    };
    fs::create_dir_all(&target).expect("create device directory");
    fs::write(target.join("operstate"), format!("{operstate}\n")).expect("write operstate");
    symlink(&target, sys.join("class/net").join(name)).expect("link interface");
}

fn reader(sys: &Path, addresses: &[(&str, &str)]) -> UplinkReader {
    let addresses = addresses
        .iter()
        .map(|(name, address)| InterfaceAddress {
            name: (*name).to_string(),
            address: address.parse().expect("valid test address"),
        })
        .collect::<Vec<_>>();
    UplinkReader {
        sysfs_root: sys.to_path_buf(),
        read_addresses: Box::new(move || Some(addresses.clone())),
    }
}

#[test]
fn wifi_off_with_docker_and_veth_present_reports_network_down() {
    let dir = TempDir::new("uplink-wifi-off");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "wlp1s0", "up", true);
    add_link(&sys, "docker0", "up", false);
    add_link(&sys, "veth1234", "up", false);
    let addresses = [
        ("wlp1s0", "192.168.1.20"),
        ("docker0", "172.17.0.1"),
        ("veth1234", "172.17.0.2"),
    ];

    let previous = reader(&sys, &addresses)
        .snapshot()
        .expect("read initial snapshot");
    fs::write(
        sys.join("devices/pci0000:00/net/wlp1s0/operstate"),
        "down\n",
    )
    .expect("write down operstate");
    let current = reader(
        &sys,
        &[("docker0", "172.17.0.1"), ("veth1234", "172.17.0.2")],
    )
    .snapshot()
    .expect("read down snapshot");

    assert_eq!(
        classify(&previous, &current),
        vec![SystemEvent::NetworkDown]
    );
}

#[test]
fn wifi_back_reports_network_up() {
    let dir = TempDir::new("uplink-wifi-back");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "wlp1s0", "down", true);
    add_link(&sys, "docker0", "up", false);

    let previous = reader(&sys, &[("docker0", "172.17.0.1")])
        .snapshot()
        .expect("read down snapshot");
    fs::write(sys.join("devices/pci0000:00/net/wlp1s0/operstate"), "up\n")
        .expect("write up operstate");
    let current = reader(
        &sys,
        &[("wlp1s0", "192.168.1.20"), ("docker0", "172.17.0.1")],
    )
    .snapshot()
    .expect("read up snapshot");

    assert_eq!(classify(&previous, &current), vec![SystemEvent::NetworkUp]);
}

#[test]
fn link_local_only_address_is_not_an_uplink() {
    let dir = TempDir::new("uplink-link-local");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "eth0", "up", true);

    let current = reader(&sys, &[("eth0", "169.254.10.2"), ("eth0", "fe80::1")])
        .snapshot()
        .expect("read snapshot");

    assert_eq!(current, UplinkSnapshot::default());
}

#[test]
fn vpn_interfaces_appearing_do_not_change_the_snapshot() {
    let dir = TempDir::new("uplink-vpn");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "wlp1s0", "up", true);
    let addresses = [("wlp1s0", "192.168.1.20")];
    let previous = reader(&sys, &addresses)
        .snapshot()
        .expect("read initial snapshot");

    add_link(&sys, "tun0", "up", false);
    add_link(&sys, "wg0", "up", false);
    let current = reader(
        &sys,
        &[
            ("wlp1s0", "192.168.1.20"),
            ("tun0", "10.8.0.2"),
            ("wg0", "10.9.0.1"),
        ],
    )
    .snapshot()
    .expect("read vpn snapshot");

    assert_eq!(current, previous);
    assert!(classify(&previous, &current).is_empty());
}

#[test]
fn docker_bridge_appearing_or_disappearing_do_not_emit_events() {
    let dir = TempDir::new("uplink-bridge");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "wlp1s0", "up", true);
    let addresses = [
        ("wlp1s0", "192.168.1.20"),
        ("br-3b18b38d02c8", "172.18.0.1"),
        ("docker0", "172.17.0.1"),
    ];
    let without = reader(&sys, &addresses[..1])
        .snapshot()
        .expect("read without bridges");

    add_link(&sys, "br-3b18b38d02c8", "up", false);
    add_link(&sys, "docker0", "up", false);
    let with = reader(&sys, &addresses)
        .snapshot()
        .expect("read with bridges");
    assert_eq!(with, without);
    assert!(classify(&without, &with).is_empty());

    fs::remove_file(sys.join("class/net/br-3b18b38d02c8")).expect("remove bridge link");
    let after = reader(&sys, &addresses[..1])
        .snapshot()
        .expect("read after bridge removal");
    assert!(classify(&with, &after).is_empty());
}

#[test]
fn switching_wifi_to_ethernet_emits_down_then_up() {
    let previous = snapshot(&[("wlan0", &["192.168.1.20"])]);
    let current = snapshot(&[("eth0", &["10.0.0.15"])]);

    assert_eq!(
        classify(&previous, &current),
        vec![SystemEvent::NetworkDown, SystemEvent::NetworkUp]
    );
}

#[test]
fn changing_an_address_on_the_same_interface_emits_down_then_up() {
    let previous = snapshot(&[("wlan0", &["192.168.1.20"])]);
    let current = snapshot(&[("wlan0", &["192.168.1.21"])]);

    assert_eq!(
        classify(&previous, &current),
        vec![SystemEvent::NetworkDown, SystemEvent::NetworkUp]
    );
}

#[test]
fn rotating_ipv6_privacy_addresses_emit_nothing() {
    let previous = snapshot(&[("wlan0", &["192.168.1.20", "2001:db8::1"])]);
    let current = snapshot(&[("wlan0", &["192.168.1.20", "2001:db8::2"])]);

    assert!(classify(&previous, &current).is_empty());
}

#[test]
fn flap_shorter_than_the_debounce_emits_nothing() {
    let online = snapshot(&[("wlan0", &["192.168.1.20"])]);
    let offline = UplinkSnapshot::default();
    let mut debounced = DebouncedUplinks::new(online.clone());

    assert!(debounced.observe(offline.clone()).is_empty());
    assert!(debounced.observe(online.clone()).is_empty());
    assert!(debounced.observe(online).is_empty());
}

#[test]
fn stable_change_emits_events_after_two_reads() {
    let online = snapshot(&[("wlan0", &["192.168.1.20"])]);
    let offline = UplinkSnapshot::default();
    let mut debounced = DebouncedUplinks::new(online);

    assert!(debounced.observe(offline.clone()).is_empty());
    assert_eq!(debounced.observe(offline), vec![SystemEvent::NetworkDown]);
}

#[test]
fn unknown_operstate_with_an_address_counts_as_up() {
    let dir = TempDir::new("uplink-unknown");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "eth0", "unknown", true);

    let current = reader(&sys, &[("eth0", "10.0.0.15")])
        .snapshot()
        .expect("read snapshot");

    assert_eq!(current, snapshot(&[("eth0", &["10.0.0.15"])]));
}

#[test]
fn unknown_operstate_without_an_address_is_not_an_uplink() {
    let dir = TempDir::new("uplink-unknown-empty");
    let sys = sysfs_fixture(&dir);
    add_link(&sys, "eth0", "unknown", true);

    let current = reader(&sys, &[]).snapshot().expect("read snapshot");

    assert_eq!(current, UplinkSnapshot::default());
}

#[test]
fn filters_loopback_link_local_and_multicast_addresses() {
    assert!(is_usable_address("192.168.1.20".parse().unwrap()));
    assert!(is_usable_address("2001:db8::1".parse().unwrap()));
    assert!(!is_usable_address("127.0.0.1".parse().unwrap()));
    assert!(!is_usable_address("169.254.1.1".parse().unwrap()));
    assert!(!is_usable_address("fe80::1".parse().unwrap()));
    assert!(!is_usable_address("::1".parse().unwrap()));
    assert!(!is_usable_address("224.0.0.1".parse().unwrap()));
}

#[test]
#[ignore = "prints the live system uplink snapshot for manual inspection"]
fn prints_current_uplink_snapshot() {
    let snapshot = UplinkReader::new()
        .snapshot()
        .expect("read live uplink snapshot");
    println!("{snapshot:#?}");
}
