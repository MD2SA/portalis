use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod linux;

pub use linux::command::{command_exists, LinuxChild, LinuxCommandRunner};
pub use linux::distro::{
    detect_distro_family, distro_family_from_os_release, DistroFamily, InstallMethod, InstallPlan,
    ARCH_INSTALL_COMMAND, INSTALL_GUIDE_URL,
};
pub use linux::events::LinuxSystemEvents;
pub use linux::net::{parse_tun_ip, LinuxNetworkProbe};
pub use linux::paths::PlatformPaths;
pub use linux::privilege::{
    detect_privilege_broker, DoasPrivilegeBroker, NoPrivilegeBroker, SudoPrivilegeBroker,
};
pub use linux::probe::{CapabilityReport, Platform, PrivilegeReport, ServiceReport, ToolReport};
pub use linux::process::{LinuxProcessControl, LinuxProcessInspector};
pub use linux::service::{
    detect_service_manager, NoServiceManager, OpenRcServiceManager, RunitServiceManager,
    SystemdServiceManager,
};
pub use linux::tools::LinuxToolLocator;
mod command;
mod env;
mod events;
mod network;
mod privilege;
mod process;
mod service;
mod tools;

pub use command::*;
pub use env::*;
pub use events::*;
pub use network::*;
pub use privilege::*;
pub use process::*;
pub use service::*;
pub use tools::*;

pub(crate) fn format_duration_short(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{:.3}s", duration.as_secs_f64())
    }
}
