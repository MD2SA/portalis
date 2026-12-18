use super::*;

/// IPv4 address on a `tun<digits>` interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelAddress {
    pub interface: String,
    pub address: std::net::Ipv4Addr,
}

/// Typed failure from network probing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    Unsupported {
        detail: String,
    },
    Io {
        operation: &'static str,
        raw_os_error: Option<i32>,
        detail: String,
    },
}

impl fmt::Display for NetworkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
            Self::Io {
                operation,
                raw_os_error,
                detail,
            } => {
                write!(formatter, "{operation}: {detail}")?;
                if let Some(code) = raw_os_error {
                    write!(formatter, " (errno {code})")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for NetworkError {}

/// Network interface probe (Linux: `getifaddrs`; no `ip` binary required).
pub trait NetworkProbe: Send + Sync {
    fn list_tunnel_addresses(&self) -> Result<Vec<TunnelAddress>, NetworkError>;

    fn tunnel_address(&self) -> Result<Option<TunnelAddress>, NetworkError> {
        Ok(self.list_tunnel_addresses()?.into_iter().next())
    }

    fn tunnel_ipv4(&self) -> Result<Option<std::net::Ipv4Addr>, NetworkError> {
        Ok(self.tunnel_address()?.map(|address| address.address))
    }
}
