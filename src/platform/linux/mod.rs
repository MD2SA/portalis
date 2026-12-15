//! Native Linux implementations of the platform ports.
//!
//! No distribution or package-manager detection is performed here; each
//! adapter probes runtime capabilities (resolved tools, procfs, `getifaddrs`,
//! service bus) and returns typed availability errors.

pub mod command;
pub mod events;
pub mod net;
pub mod paths;
pub mod privilege;
pub mod probe;
pub mod process;
pub mod service;
pub mod tools;

#[cfg(test)]
pub(crate) mod test_support;

pub use command::{command_exists, LinuxChild, LinuxCommandRunner};
pub use events::LinuxSystemEvents;
pub use net::{parse_tun_ip, LinuxNetworkProbe};
pub use paths::PlatformPaths;
pub use privilege::{
    detect_privilege_broker, DoasPrivilegeBroker, NoPrivilegeBroker, SudoPrivilegeBroker,
};
pub use probe::{CapabilityReport, Platform, PrivilegeReport, ServiceReport, ToolReport};
pub use process::{LinuxProcessControl, LinuxProcessInspector};
pub use service::{
    detect_service_manager, NoServiceManager, OpenRcServiceManager, RunitServiceManager,
    SystemdServiceManager,
};
pub use tools::LinuxToolLocator;
