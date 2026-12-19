use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::platform::{SystemEvent, SystemEventSink};

const SYSFS_ROOT: &str = "/sys";
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
struct InterfaceAddress {
    name: String,
    address: IpAddr,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct UplinkInterface {
    name: String,
    addresses: Vec<IpAddr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct UplinkSnapshot {
    interfaces: Vec<UplinkInterface>,
}

impl UplinkSnapshot {
    fn new(interfaces: Vec<UplinkInterface>) -> Self {
        let mut interfaces = interfaces;
        interfaces.sort();
        Self { interfaces }
    }

    // IPv6 privacy addresses rotate every few hours on a stable network, so only
    // interface names and IPv4 addresses decide whether the network changed.
    fn identity(&self) -> Vec<(&str, Vec<&IpAddr>)> {
        self.interfaces
            .iter()
            .map(|interface| {
                let ipv4 = interface
                    .addresses
                    .iter()
                    .filter(|address| address.is_ipv4())
                    .collect();
                (interface.name.as_str(), ipv4)
            })
            .collect()
    }
}

pub(super) fn classify(previous: &UplinkSnapshot, current: &UplinkSnapshot) -> Vec<SystemEvent> {
    let was_online = !previous.interfaces.is_empty();
    let is_online = !current.interfaces.is_empty();
    match (was_online, is_online) {
        (false, false) => Vec::new(),
        (false, true) => vec![SystemEvent::NetworkUp],
        (true, false) => vec![SystemEvent::NetworkDown],
        (true, true) if previous.identity() == current.identity() => Vec::new(),
        (true, true) => vec![SystemEvent::NetworkDown, SystemEvent::NetworkUp],
    }
}

#[derive(Debug)]
struct DebouncedUplinks {
    confirmed: UplinkSnapshot,
    pending: Option<UplinkSnapshot>,
}

impl DebouncedUplinks {
    fn new(initial: UplinkSnapshot) -> Self {
        Self {
            confirmed: initial,
            pending: None,
        }
    }

    fn observe(&mut self, current: UplinkSnapshot) -> Vec<SystemEvent> {
        if current == self.confirmed {
            self.pending = None;
            return Vec::new();
        }
        if self.pending.as_ref() == Some(&current) {
            let events = classify(&self.confirmed, &current);
            self.confirmed = current;
            self.pending = None;
            events
        } else {
            self.pending = Some(current);
            Vec::new()
        }
    }
}

type AddressReader = Box<dyn Fn() -> Option<Vec<InterfaceAddress>> + Send>;

struct UplinkReader {
    sysfs_root: PathBuf,
    read_addresses: AddressReader,
}

impl UplinkReader {
    fn new() -> Self {
        Self {
            sysfs_root: PathBuf::from(SYSFS_ROOT),
            read_addresses: Box::new(read_interface_addresses),
        }
    }

    fn snapshot(&self) -> Option<UplinkSnapshot> {
        let addresses = (self.read_addresses)()?;
        Some(snapshot_from(&self.sysfs_root, &addresses))
    }
}

pub(super) struct UplinkMonitor {
    stop: Option<mpsc::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl UplinkMonitor {
    pub(super) fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for UplinkMonitor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(super) fn spawn(sink: SystemEventSink) -> Option<UplinkMonitor> {
    let reader = UplinkReader::new();
    let initial = reader.snapshot().unwrap_or_default();
    let (stop, stop_rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("portalis-uplink-monitor".to_string())
        .spawn(move || {
            let mut debounced = DebouncedUplinks::new(initial);
            loop {
                match stop_rx.recv_timeout(POLL_INTERVAL) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                let Some(current) = reader.snapshot() else {
                    continue;
                };
                for event in debounced.observe(current) {
                    sink(event);
                }
            }
        })
        .ok()?;
    Some(UplinkMonitor {
        stop: Some(stop),
        handle: Some(handle),
    })
}

fn snapshot_from(sysfs_root: &Path, addresses: &[InterfaceAddress]) -> UplinkSnapshot {
    let mut addresses_by_name: BTreeMap<&str, Vec<IpAddr>> = BTreeMap::new();
    for entry in addresses {
        if is_usable_address(entry.address) {
            addresses_by_name
                .entry(entry.name.as_str())
                .or_default()
                .push(entry.address);
        }
    }

    let net_dir = sysfs_root.join("class").join("net");
    let Ok(entries) = fs::read_dir(net_dir) else {
        return UplinkSnapshot::default();
    };
    let virtual_root = resolved_virtual_root(sysfs_root);
    let mut interfaces = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(resolved) = fs::canonicalize(&path) else {
            continue;
        };
        if resolved.starts_with(&virtual_root) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Ok(operstate) = fs::read_to_string(path.join("operstate")) else {
            continue;
        };
        let Some(mut interface_addresses) = addresses_by_name.remove(name) else {
            continue;
        };
        if !link_is_usable(operstate.trim(), &interface_addresses) {
            continue;
        }
        interface_addresses.sort();
        interface_addresses.dedup();
        interfaces.push(UplinkInterface {
            name: name.to_string(),
            addresses: interface_addresses,
        });
    }
    UplinkSnapshot::new(interfaces)
}

fn resolved_virtual_root(sysfs_root: &Path) -> PathBuf {
    let virtual_dir = sysfs_root.join("devices").join("virtual");
    fs::canonicalize(&virtual_dir).unwrap_or(virtual_dir)
}

fn link_is_usable(operstate: &str, addresses: &[IpAddr]) -> bool {
    !addresses.is_empty() && matches!(operstate, "up" | "unknown")
}

fn is_usable_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            !address.is_loopback()
                && !address.is_link_local()
                && !address.is_unspecified()
                && !address.is_multicast()
        }
        IpAddr::V6(address) => {
            !address.is_loopback()
                && !address.is_unspecified()
                && !address.is_multicast()
                && !is_ipv6_link_local(address)
        }
    }
}

fn is_ipv6_link_local(address: Ipv6Addr) -> bool {
    (address.segments()[0] & 0xffc0) == 0xfe80
}

struct IfAddrsGuard(*mut libc::ifaddrs);

impl Drop for IfAddrsGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 came from a successful getifaddrs call and is freed once here.
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
}

fn read_interface_addresses() -> Option<Vec<InterfaceAddress>> {
    let mut head: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: getifaddrs writes a linked list into head on success and leaves it unchanged on failure.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return None;
    }
    let _guard = IfAddrsGuard(head);
    let mut addresses = Vec::new();
    let mut current = head;
    while !current.is_null() {
        // SAFETY: current is an entry in the list freed by the guard when it drops.
        let entry = unsafe { &*current };
        current = entry.ifa_next;
        if entry.ifa_addr.is_null() || entry.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_addr is non-null and points to a valid sockaddr for the list lifetime.
        let family = unsafe { (*entry.ifa_addr).sa_family } as i32;
        // SAFETY: ifa_name is a valid NUL-terminated string for the list lifetime.
        let Ok(name) = unsafe { CStr::from_ptr(entry.ifa_name) }.to_str() else {
            continue;
        };
        let address = match family {
            libc::AF_INET => {
                // SAFETY: family is AF_INET so ifa_addr points to a sockaddr_in.
                let sockaddr = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
                IpAddr::V4(Ipv4Addr::from(u32::from_be(sockaddr.sin_addr.s_addr)))
            }
            libc::AF_INET6 => {
                // SAFETY: family is AF_INET6 so ifa_addr points to a sockaddr_in6.
                let sockaddr = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in6) };
                IpAddr::V6(Ipv6Addr::from(sockaddr.sin6_addr.s6_addr))
            }
            _ => continue,
        };
        addresses.push(InterfaceAddress {
            name: name.to_string(),
            address,
        });
    }
    Some(addresses)
}

#[cfg(test)]
mod tests;
