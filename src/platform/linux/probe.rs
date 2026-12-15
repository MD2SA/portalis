//! Linux platform facade and cached capability report.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::platform::linux::command::LinuxCommandRunner;
use crate::platform::linux::net::LinuxNetworkProbe;
use crate::platform::linux::paths::PlatformPaths;
use crate::platform::linux::privilege::detect_privilege_broker;
use crate::platform::linux::process::{LinuxProcessControl, LinuxProcessInspector};
use crate::platform::linux::service::detect_service_manager;
use crate::platform::linux::tools::LinuxToolLocator;
use crate::platform::{
    CommandRunner, EnvSnapshot, NetworkProbe, PrivilegeBroker, PrivilegeKind, ProcessControl,
    ProcessInspector, ResolvedTool, ServiceBackendKind, ServiceManager, ToolId, ToolLocator,
    ToolSource, Unavailable,
};

/// Resolution result for one tool in [`CapabilityReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolReport {
    pub tool: ToolId,
    pub result: Result<ResolvedTool, Unavailable>,
}

impl ToolReport {
    /// True when the tool resolved to an executable.
    pub fn available(&self) -> bool {
        self.result.is_ok()
    }

    /// Resolved executable path when available.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.result.as_ref().ok().map(|tool| tool.path.as_path())
    }

    /// Resolution source when available.
    pub fn source(&self) -> Option<ToolSource> {
        self.result.as_ref().ok().map(|tool| tool.source)
    }
}

/// Privilege adapter summary in [`CapabilityReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivilegeReport {
    pub kind: PrivilegeKind,
    pub executable: Option<PathBuf>,
    pub supports_password_auth: bool,
}

/// Service manager summary in [`CapabilityReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceReport {
    pub backend: ServiceBackendKind,
    pub usable: bool,
}

/// Cacheable summary of the selected platform adapters and resolved paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityReport {
    pub os: &'static str,
    pub tools: Vec<ToolReport>,
    pub privilege: PrivilegeReport,
    pub service: ServiceReport,
    pub process_inspector: &'static str,
    pub process_control: &'static str,
    pub network_probe: &'static str,
    pub command_runner: &'static str,
    pub lock_candidates: Vec<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub config_file: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub gpclient_log_file: Option<PathBuf>,
    pub diagnostics_file: Option<PathBuf>,
}

impl CapabilityReport {
    /// Look up one tool's report.
    pub fn tool(&self, tool: ToolId) -> Option<&ToolReport> {
        self.tools.iter().find(|report| report.tool == tool)
    }

    /// Available tools in [`ToolId::ALL`] order.
    pub fn available_tools(&self) -> Vec<ToolId> {
        self.tools
            .iter()
            .filter(|report| report.available())
            .map(|report| report.tool)
            .collect()
    }

    /// Multi-line diagnostics useful for error reports and logs.
    pub fn render_text(&self) -> String {
        let mut text = String::new();
        text.push_str(&format!("os: {}\n", self.os));
        text.push_str("tools:\n");
        for report in &self.tools {
            let name = report.tool.binary_name();
            match &report.result {
                Ok(resolved) => text.push_str(&format!(
                    "  {name}: {} ({})\n",
                    resolved.path.display(),
                    resolved.source
                )),
                Err(unavailable) => {
                    text.push_str(&format!("  {name}: unavailable: {unavailable}\n"));
                }
            }
        }
        text.push_str(&format!(
            "privilege: kind={} executable={} password_auth={}\n",
            self.privilege.kind,
            self.privilege
                .executable
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "none".to_string()),
            self.privilege.supports_password_auth
        ));
        text.push_str(&format!(
            "service: backend={} usable={}\n",
            self.service.backend, self.service.usable
        ));
        text.push_str(&format!(
            "adapters: command={} process={} control={} network={}\n",
            self.command_runner, self.process_inspector, self.process_control, self.network_probe
        ));
        text.push_str("lock_candidates:");
        if self.lock_candidates.is_empty() {
            text.push_str(" none");
        } else {
            for path in &self.lock_candidates {
                text.push(' ');
                text.push_str(&path.display().to_string());
            }
        }
        text.push('\n');
        text.push_str(&format!(
            "config_dir: {}\n",
            display_optional(self.config_dir.as_ref())
        ));
        text.push_str(&format!(
            "config_file: {}\n",
            display_optional(self.config_file.as_ref())
        ));
        text.push_str(&format!(
            "cache_dir: {}\n",
            display_optional(self.cache_dir.as_ref())
        ));
        text.push_str(&format!(
            "gpclient_log: {}\n",
            display_optional(self.gpclient_log_file.as_ref())
        ));
        text.push_str(&format!(
            "diagnostics: {}\n",
            display_optional(self.diagnostics_file.as_ref())
        ));
        text
    }
}

fn display_optional(path: Option<&PathBuf>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|| "none".to_string())
}

impl fmt::Display for CapabilityReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.render_text())
    }
}

/// Platform facade bundling the selected OS adapters.
///
/// Bridge/domain code should depend on the traits held here instead of calling
/// external programs directly. `capabilities()` caches its report; tool
/// resolution and the systemd bus probe are cached inside their adapters too.
pub struct Platform {
    pub env: EnvSnapshot,
    pub tools: Arc<dyn ToolLocator>,
    pub commands: Arc<dyn CommandRunner>,
    pub processes: Arc<dyn ProcessInspector>,
    pub process_control: Arc<dyn ProcessControl>,
    pub network: Arc<dyn NetworkProbe>,
    pub privileges: Arc<dyn PrivilegeBroker>,
    pub services: Arc<dyn ServiceManager>,
    pub paths: PlatformPaths,
    report: OnceLock<CapabilityReport>,
}

impl fmt::Debug for Platform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Platform")
            .field("os", &"linux")
            .finish_non_exhaustive()
    }
}

impl Platform {
    /// Detect runtime capabilities on Linux and build the platform facade.
    ///
    /// Only tool resolution and the short systemd bus probe are performed
    /// here; process/network probes remain lazy and no service command is
    /// started.
    pub fn detect_linux() -> Self {
        Self::detect_linux_with_env(EnvSnapshot::from_process())
    }

    /// Like [`Self::detect_linux`] but with an injected environment snapshot
    /// (avoids reading process-global environment in tests/embedding).
    pub fn detect_linux_with_env(env: EnvSnapshot) -> Self {
        let path_dirs = env.path_dirs();
        let tools: Arc<dyn ToolLocator> = Arc::new(LinuxToolLocator::new(env.clone(), path_dirs));
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let privileges = detect_privilege_broker(&env, &*tools, Arc::clone(&commands));
        let services = detect_service_manager(&env, &*tools, Arc::clone(&commands));
        let paths = PlatformPaths::new(env.clone());
        Self {
            env,
            tools: Arc::clone(&tools),
            commands,
            processes: Arc::new(LinuxProcessInspector::new()),
            process_control: Arc::new(LinuxProcessControl::new()),
            network: Arc::new(LinuxNetworkProbe::new()),
            privileges,
            services,
            paths,
            report: OnceLock::new(),
        }
    }

    /// Build a platform facade from explicitly injected adapters (tests and
    /// embedding). Production code should prefer [`Self::detect_linux`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        env: EnvSnapshot,
        tools: Arc<dyn ToolLocator>,
        commands: Arc<dyn CommandRunner>,
        processes: Arc<dyn ProcessInspector>,
        process_control: Arc<dyn ProcessControl>,
        network: Arc<dyn NetworkProbe>,
        privileges: Arc<dyn PrivilegeBroker>,
        services: Arc<dyn ServiceManager>,
        paths: PlatformPaths,
    ) -> Self {
        Self {
            env,
            tools,
            commands,
            processes,
            process_control,
            network,
            privileges,
            services,
            paths,
            report: OnceLock::new(),
        }
    }

    /// Cached capability summary for diagnostics and error reports.
    pub fn capabilities(&self) -> &CapabilityReport {
        self.report.get_or_init(|| self.build_capabilities())
    }

    /// Owned clone of [`Self::capabilities`].
    pub fn capability_report(&self) -> CapabilityReport {
        self.capabilities().clone()
    }

    fn build_capabilities(&self) -> CapabilityReport {
        let tools = ToolId::ALL
            .iter()
            .map(|tool| ToolReport {
                tool: *tool,
                result: self.tools.resolve(*tool),
            })
            .collect();
        let privilege = PrivilegeReport {
            kind: self.privileges.kind(),
            executable: self.privileges.executable().map(PathBuf::from),
            supports_password_auth: self.privileges.supports_password_auth(),
        };
        let service = ServiceReport {
            backend: self.services.backend(),
            usable: self.services.is_usable(),
        };
        let paths = &self.paths;
        CapabilityReport {
            os: "linux",
            tools,
            privilege,
            service,
            process_inspector: "procfs",
            process_control: "libc-signals",
            network_probe: "getifaddrs",
            command_runner: "linux-process",
            lock_candidates: paths.gpclient_lock_candidates(),
            config_dir: paths.config_dir(),
            config_file: paths.config_file(),
            cache_dir: paths.cache_dir(),
            gpclient_log_file: paths.gpclient_log_file(),
            diagnostics_file: paths.diagnostics_file(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_linux_builds_complete_report_and_caches_it() {
        let platform = Platform::detect_linux();
        let report = platform.capabilities();
        assert_eq!(report.os, "linux");
        assert_eq!(report.tools.len(), ToolId::ALL.len());
        for tool in ToolId::ALL {
            let tool_report = report.tool(tool).expect("tool report present");
            assert_eq!(tool_report.tool, tool);
            assert_eq!(tool_report.available(), tool_report.result.is_ok());
        }
        assert!(report.process_inspector.contains("proc"));
        assert_eq!(report.process_control, "libc-signals");
        assert_eq!(report.network_probe, "getifaddrs");
        assert_eq!(report.command_runner, "linux-process");
        assert!(!report.lock_candidates.is_empty());
        assert_eq!(
            report.config_dir,
            platform.paths.config_dir(),
            "capability report should use platform paths"
        );

        let rendered = report.render_text();
        assert!(rendered.contains("os: linux"));
        assert!(rendered.contains("tools:"));
        assert!(rendered.contains("gpclient:"));
        assert!(rendered.contains("privilege:"));
        assert!(rendered.contains("service:"));
        assert!(rendered.contains("lock_candidates:"));
        assert!(!rendered.is_empty());

        // The report is cached: repeated calls return the same allocation.
        let second = platform.capabilities();
        assert!(std::ptr::eq(report, second));
        assert_eq!(platform.capability_report(), *report);
    }

    #[test]
    fn report_helpers_list_available_tools() {
        let platform = Platform::detect_linux();
        let report = platform.capabilities();
        let available = report.available_tools();
        let expected: Vec<ToolId> = ToolId::ALL
            .into_iter()
            .filter(|tool| report.tool(*tool).is_some_and(ToolReport::available))
            .collect();
        assert_eq!(available, expected);
        for tool in &available {
            let tool_report = report.tool(*tool).unwrap();
            assert!(tool_report.path().is_some());
            assert!(tool_report.source().is_some());
        }
    }
}
