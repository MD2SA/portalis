//! Native Linux network probing via `libc::getifaddrs`.
//!
//! The `ip` binary is not required; a pure parser for `ip -brief addr` output
//! is available as a fallback for tests or diagnostics.

use std::ffi::CStr;
use std::net::Ipv4Addr;
use std::ptr;

use crate::platform::{NetworkError, NetworkProbe, TunnelAddress};

/// True for interface names matching `tun` followed by one or more ASCII
/// digits (`tun0`, `tun12`; not `tunnel0` or `tun`).
pub fn is_tun_interface(name: &str) -> bool {
    let Some(suffix) = name.strip_prefix("tun") else {
        return false;
    };
    !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
}

/// Linux [`NetworkProbe`] backed by `getifaddrs(3)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxNetworkProbe;

impl LinuxNetworkProbe {
    /// Create a native `getifaddrs` probe.
    pub fn new() -> Self {
        Self
    }
}

struct IfAddrsGuard(*mut libc::ifaddrs);

impl Drop for IfAddrsGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 came from a successful getifaddrs call and is
            // freed exactly once here.
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
}

impl NetworkProbe for LinuxNetworkProbe {
    fn list_tunnel_addresses(&self) -> Result<Vec<TunnelAddress>, NetworkError> {
        let mut head: *mut libc::ifaddrs = ptr::null_mut();
        // SAFETY: getifaddrs writes a linked list into head and returns 0 on
        // success; on failure head is not dereferenced.
        let result = unsafe { libc::getifaddrs(&mut head) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            return Err(NetworkError::Io {
                operation: "getifaddrs",
                raw_os_error: error.raw_os_error(),
                detail: error.to_string(),
            });
        }
        let _guard = IfAddrsGuard(head);

        let mut addresses = Vec::new();
        let mut current = head;
        while !current.is_null() {
            // SAFETY: current points to an entry in the list returned by
            // getifaddrs and remains valid until the guard is dropped.
            let entry = unsafe { &*current };
            current = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_name.is_null() {
                continue;
            }
            // SAFETY: ifa_addr is non-null and points to a sockaddr whose
            // family field is valid.
            let family = unsafe { (*entry.ifa_addr).sa_family };
            if family as u16 != libc::AF_INET as u16 {
                continue;
            }
            // SAFETY: ifa_name is a non-null NUL-terminated C string valid for
            // the lifetime of the ifaddrs list.
            let name = match unsafe { CStr::from_ptr(entry.ifa_name) }.to_str() {
                Ok(name) => name,
                Err(_) => continue,
            };
            if !is_tun_interface(name) {
                continue;
            }
            // SAFETY: family is AF_INET, so ifa_addr points to a sockaddr_in.
            let sockaddr = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
            let octets = sockaddr.sin_addr.s_addr.to_ne_bytes();
            addresses.push(TunnelAddress {
                interface: name.to_string(),
                address: Ipv4Addr::from(octets),
            });
        }
        Ok(addresses)
    }
}

/// Fallback parser for `ip -brief addr` output: returns the first IPv4
/// address on a `tun<digits>` interface, without `/prefix`.
pub fn parse_tun_ip(text: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(interface) = parts.next() else {
            continue;
        };
        if !is_tun_interface(interface) {
            continue;
        }
        for part in parts {
            let Some(address) = part.split('/').next() else {
                continue;
            };
            if part.contains('/')
                && !address.contains(':')
                && address.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                return Some(address.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_tun_digit_interfaces() {
        assert!(is_tun_interface("tun0"));
        assert!(is_tun_interface("tun12"));
        assert!(!is_tun_interface("tun"));
        assert!(!is_tun_interface("tunnel0"));
        assert!(!is_tun_interface("tun0a"));
        assert!(!is_tun_interface("TUN0"));
        assert!(!is_tun_interface("utun0"));
        assert!(!is_tun_interface(""));
    }

    #[test]
    fn parses_tun_addresses_and_ignores_unrelated_interfaces() {
        assert_eq!(
            parse_tun_ip("tun0             UP             10.8.0.2/24\n").as_deref(),
            Some("10.8.0.2")
        );
        assert_eq!(
            parse_tun_ip(
                "eth0 UP 192.168.1.20/24\nwg0 UNKNOWN 10.9.0.1/24\ntun12 UP 172.16.0.5/16\n"
            )
            .as_deref(),
            Some("172.16.0.5")
        );
        assert_eq!(
            parse_tun_ip("lo UNKNOWN 127.0.0.1/8\nwg0 UNKNOWN 10.9.0.1/24\n"),
            None
        );
        assert_eq!(parse_tun_ip("tunnel0 UP 10.8.0.2/24\n"), None);
        assert_eq!(parse_tun_ip("tun0 UP 2001:db8::1/64\n"), None);
    }

    #[test]
    fn getifaddrs_probe_runs_without_ip_binary() {
        let probe = LinuxNetworkProbe::new();
        let addresses = probe
            .list_tunnel_addresses()
            .expect("getifaddrs should succeed on Linux");
        for address in addresses {
            assert!(is_tun_interface(&address.interface));
        }
        // Safe smoke check that the default methods work too.
        probe.tunnel_address().expect("probe does not panic");
        probe.tunnel_ipv4().expect("tunnel_ipv4 does not panic");
    }
}
