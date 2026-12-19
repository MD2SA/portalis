//! Service manager adapters for systemd, OpenRC and runit.
//!

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::platform::linux::tools::is_executable_file;
use crate::platform::{
    format_duration_short, CommandError, CommandOutput, CommandRunner, CommandSpec, EnvSnapshot,
    Service, ServiceBackendKind, ServiceError, ServiceManager, ServiceState, StdioConfig, ToolId,
    ToolLocator,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const ACTION_TIMEOUT: Duration = Duration::from_secs(30);

/// systemd adapter (`systemctl --user` for Gpa, system `systemctl` for Gpd).
pub struct SystemdServiceManager {
    runner: Arc<dyn CommandRunner>,
    systemctl: PathBuf,
    usable: OnceLock<bool>,
}

impl SystemdServiceManager {
    /// Create a systemd adapter using a resolved `systemctl` path.
    pub fn new(runner: Arc<dyn CommandRunner>, systemctl: PathBuf) -> Self {
        Self {
            runner,
            systemctl,
            usable: OnceLock::new(),
        }
    }

    pub fn systemctl(&self) -> &Path {
        &self.systemctl
    }

    /// Probe the user manager bus once and cache the result.
    pub fn is_usable(&self) -> bool {
        *self.usable.get_or_init(|| self.probe_bus())
    }

    fn probe_bus(&self) -> bool {
        let spec = CommandSpec::new(&self.systemctl)
            .args(["--user", "show-environment"])
            .timeout(PROBE_TIMEOUT)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        self.runner
            .run(&spec)
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    fn command_args(service: Service, action: &str) -> Vec<OsString> {
        if service.is_user() {
            vec![
                OsString::from("--user"),
                OsString::from(action),
                OsString::from(service.unit()),
            ]
        } else {
            vec![OsString::from(action), OsString::from(service.unit())]
        }
    }

    fn run_action(
        &self,
        service: Service,
        action: &str,
        timeout: Duration,
    ) -> Result<CommandOutput, ServiceError> {
        let spec = CommandSpec::new(&self.systemctl)
            .args(Self::command_args(service, action))
            .timeout(timeout)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        self.runner
            .run(&spec)
            .map_err(|error| map_runner_error(error, &format!("systemctl {action}")))
    }

    fn check_action(&self, service: Service, action: &str) -> Result<(), ServiceError> {
        if !self.supports(service) {
            return Err(ServiceError::Unsupported {
                service: Some(service),
                backend: ServiceBackendKind::Systemd,
                message: format!("systemd cannot manage {} on this session", service.unit()),
            });
        }
        let output = self.run_action(service, action, ACTION_TIMEOUT)?;
        if output.status.success() {
            return Ok(());
        }
        let message = combined_message(&output)
            .unwrap_or_else(|| format!("systemctl {action} failed ({})", output.status));
        if is_bus_unavailable(&message) {
            Err(ServiceError::Unavailable { message })
        } else {
            Err(ServiceError::Failed {
                message,
                exit_code: output.status.code(),
            })
        }
    }
}

impl ServiceManager for SystemdServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::Systemd
    }

    fn supports(&self, _service: Service) -> bool {
        true
    }

    fn is_usable(&self) -> bool {
        SystemdServiceManager::is_usable(self)
    }

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError> {
        if !self.supports(service) {
            return Ok(ServiceState::Unavailable);
        }
        let output = self.run_action(service, "is-active", STATUS_TIMEOUT)?;
        let stdout = output.stdout_lossy();
        if let Some(state) = parse_systemctl_is_active(&stdout) {
            return Ok(state);
        }
        let message = combined_message(&output)
            .unwrap_or_else(|| format!("systemctl is-active failed ({})", output.status));
        if is_bus_unavailable(&message) {
            return Err(ServiceError::Unavailable { message });
        }
        if output.status.success() {
            // Never report Active without an explicit active/started result.
            Ok(ServiceState::Unknown)
        } else {
            Err(ServiceError::Failed {
                message,
                exit_code: output.status.code(),
            })
        }
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "start")
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "stop")
    }
}

/// OpenRC adapter for system services (`rc-service gpd status/start/stop`).
pub struct OpenRcServiceManager {
    runner: Arc<dyn CommandRunner>,
    rc_service: PathBuf,
}

impl OpenRcServiceManager {
    /// Create an OpenRC adapter using a resolved `rc-service` path.
    pub fn new(runner: Arc<dyn CommandRunner>, rc_service: PathBuf) -> Self {
        Self { runner, rc_service }
    }

    pub fn rc_service(&self) -> &Path {
        &self.rc_service
    }

    fn run_action(
        &self,
        service: Service,
        action: &str,
        timeout: Duration,
    ) -> Result<CommandOutput, ServiceError> {
        let spec = CommandSpec::new(&self.rc_service)
            .args([service.base_name(), action])
            .timeout(timeout)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        self.runner
            .run(&spec)
            .map_err(|error| map_runner_error(error, &format!("rc-service {action}")))
    }
}

impl ServiceManager for OpenRcServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::OpenRc
    }

    fn supports(&self, service: Service) -> bool {
        matches!(service, Service::Gpd)
    }

    fn is_usable(&self) -> bool {
        is_executable_file(&self.rc_service)
    }

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError> {
        if !self.supports(service) {
            return Ok(ServiceState::Unavailable);
        }
        let output = self.run_action(service, "status", STATUS_TIMEOUT)?;
        let text = format!("{}\n{}", output.stdout_lossy(), output.stderr_lossy());
        Ok(parse_openrc_status(output.status.success(), &text))
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "start")
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "stop")
    }
}

impl OpenRcServiceManager {
    fn check_action(&self, service: Service, action: &str) -> Result<(), ServiceError> {
        if !self.supports(service) {
            return Err(ServiceError::Unsupported {
                service: Some(service),
                backend: ServiceBackendKind::OpenRc,
                message: format!(
                    "OpenRC does not manage user service {}. Only the system service gpd is supported",
                    service.unit()
                ),
            });
        }
        let output = self.run_action(service, action, ACTION_TIMEOUT)?;
        if output.status.success() {
            Ok(())
        } else {
            let message = combined_message(&output)
                .unwrap_or_else(|| format!("rc-service {action} failed ({})", output.status));
            Err(ServiceError::Failed {
                message,
                exit_code: output.status.code(),
            })
        }
    }
}

/// runit adapter for system services (`sv status/start/stop gpd`).
pub struct RunitServiceManager {
    runner: Arc<dyn CommandRunner>,
    sv: PathBuf,
}

impl RunitServiceManager {
    /// Create a runit adapter using a resolved `sv` path.
    pub fn new(runner: Arc<dyn CommandRunner>, sv: PathBuf) -> Self {
        Self { runner, sv }
    }

    pub fn sv(&self) -> &Path {
        &self.sv
    }

    fn run_action(
        &self,
        service: Service,
        action: &str,
        timeout: Duration,
    ) -> Result<CommandOutput, ServiceError> {
        let spec = CommandSpec::new(&self.sv)
            .args([action, service.base_name()])
            .timeout(timeout)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        self.runner
            .run(&spec)
            .map_err(|error| map_runner_error(error, &format!("sv {action}")))
    }

    fn check_action(&self, service: Service, action: &str) -> Result<(), ServiceError> {
        if !self.supports(service) {
            return Err(ServiceError::Unsupported {
                service: Some(service),
                backend: ServiceBackendKind::Runit,
                message: format!(
                    "runit does not manage user service {}. Only the system service gpd is supported",
                    service.unit()
                ),
            });
        }
        let output = self.run_action(service, action, ACTION_TIMEOUT)?;
        if output.status.success() {
            Ok(())
        } else {
            let message = combined_message(&output)
                .unwrap_or_else(|| format!("sv {action} failed ({})", output.status));
            Err(ServiceError::Failed {
                message,
                exit_code: output.status.code(),
            })
        }
    }
}

impl ServiceManager for RunitServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::Runit
    }

    fn supports(&self, service: Service) -> bool {
        matches!(service, Service::Gpd)
    }

    fn is_usable(&self) -> bool {
        is_executable_file(&self.sv)
    }

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError> {
        if !self.supports(service) {
            return Ok(ServiceState::Unavailable);
        }
        let output = self.run_action(service, "status", STATUS_TIMEOUT)?;
        let text = format!("{}\n{}", output.stdout_lossy(), output.stderr_lossy());
        Ok(parse_runit_status(output.status.success(), &text))
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "start")
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        self.check_action(service, "stop")
    }
}

/// Fallback when no service manager is selected/usable.
pub struct NoServiceManager {
    guidance: String,
}

impl NoServiceManager {
    /// Create a fallback manager with guidance for Unsupported errors.
    pub fn new(guidance: impl Into<String>) -> Self {
        Self {
            guidance: guidance.into(),
        }
    }

    /// Guidance explaining why service management is unavailable.
    pub fn guidance(&self) -> &str {
        &self.guidance
    }
}

impl Default for NoServiceManager {
    fn default() -> Self {
        Self::new(
            "no supported service manager found (need systemctl with a reachable user bus, \
             rc-service, or sv)",
        )
    }
}

impl ServiceManager for NoServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::None
    }

    fn supports(&self, _service: Service) -> bool {
        false
    }

    fn is_usable(&self) -> bool {
        false
    }

    fn status(&self, _service: Service) -> Result<ServiceState, ServiceError> {
        Ok(ServiceState::Unavailable)
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported {
            service: Some(service),
            backend: ServiceBackendKind::None,
            message: self.guidance.clone(),
        })
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported {
            service: Some(service),
            backend: ServiceBackendKind::None,
            message: self.guidance.clone(),
        })
    }
}

/// Select a service manager based on `PORTALIS_SERVICE_MANAGER` and runtime probes.
pub fn detect_service_manager(
    env: &EnvSnapshot,
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Arc<dyn ServiceManager> {
    let requested = env
        .get_lossy("PORTALIS_SERVICE_MANAGER")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());

    match requested.as_deref() {
        Some("none") => Arc::new(NoServiceManager::new(
            "service management is disabled (PORTALIS_SERVICE_MANAGER=none)",
        )),
        Some("systemd") => match select_systemd(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "systemd was requested via PORTALIS_SERVICE_MANAGER=systemd but is unavailable: {error}"
            ))),
        },
        Some("openrc") => match select_openrc(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "OpenRC was requested via PORTALIS_SERVICE_MANAGER=openrc but is unavailable: {error}"
            ))),
        },
        Some("runit") => match select_runit(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "runit was requested via PORTALIS_SERVICE_MANAGER=runit but is unavailable: {error}"
            ))),
        },
        _ => {
            if let Ok(manager) = select_systemd(locator, runner.clone()) {
                return manager;
            }
            if let Ok(manager) = select_openrc(locator, runner.clone()) {
                return manager;
            }
            if let Ok(manager) = select_runit(locator, runner) {
                return manager;
            }
            Arc::new(NoServiceManager::default())
        }
    }
}

fn select_systemd(
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Result<Arc<dyn ServiceManager>, String> {
    let resolved = locator
        .resolve(ToolId::Systemctl)
        .map_err(|error| error.to_string())?;
    if !resolved.path.is_absolute() {
        return Err(format!(
            "systemctl path {} is not absolute",
            resolved.path.display()
        ));
    }
    let manager = SystemdServiceManager::new(runner, resolved.path);
    if manager.is_usable() {
        Ok(Arc::new(manager))
    } else {
        Err(format!(
            "systemctl at {} could not reach a user systemd bus",
            manager.systemctl().display()
        ))
    }
}

fn select_openrc(
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Result<Arc<dyn ServiceManager>, String> {
    let resolved = locator
        .resolve(ToolId::RcService)
        .map_err(|error| error.to_string())?;
    if !resolved.path.is_absolute() {
        return Err(format!(
            "rc-service path {} is not absolute",
            resolved.path.display()
        ));
    }
    let manager = OpenRcServiceManager::new(runner, resolved.path);
    if manager.is_usable() {
        Ok(Arc::new(manager))
    } else {
        Err("rc-service is not executable".to_string())
    }
}

fn select_runit(
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Result<Arc<dyn ServiceManager>, String> {
    let resolved = locator
        .resolve(ToolId::Sv)
        .map_err(|error| error.to_string())?;
    if !resolved.path.is_absolute() {
        return Err(format!(
            "sv path {} is not absolute",
            resolved.path.display()
        ));
    }
    let manager = RunitServiceManager::new(runner, resolved.path);
    if manager.is_usable() {
        Ok(Arc::new(manager))
    } else {
        Err("sv is not executable".to_string())
    }
}

// Unrecognized output yields `None` so failure text is never mistaken for Active.
pub fn parse_systemctl_is_active(text: &str) -> Option<ServiceState> {
    let first = text.lines().next()?.trim().to_ascii_lowercase();
    match first.as_str() {
        "active" => Some(ServiceState::Active),
        "inactive" | "failed" | "dead" | "stopped" => Some(ServiceState::Inactive),
        "activating" | "deactivating" | "reloading" | "refreshing" | "unknown" | "maintenance" => {
            Some(ServiceState::Unknown)
        }
        _ => None,
    }
}

/// Parse OpenRC `rc-service <name> status` output (best effort).
pub fn parse_openrc_status(success: bool, text: &str) -> ServiceState {
    let lower = text.to_ascii_lowercase();
    if lower.contains("stopped")
        || lower.contains("crashed")
        || lower.contains("inactive")
        || lower.contains("not running")
        || lower.contains("not started")
    {
        return ServiceState::Inactive;
    }
    if lower.contains("started") || lower.contains("running") || lower.contains("active") {
        return ServiceState::Active;
    }
    if !success {
        ServiceState::Inactive
    } else {
        ServiceState::Unknown
    }
}

/// Parse runit `sv status <name>` output (best effort).
pub fn parse_runit_status(success: bool, text: &str) -> ServiceState {
    let mut saw_inactive = false;
    for line in text.lines() {
        let line = line.trim_start().to_ascii_lowercase();
        if line.starts_with("run:") {
            return ServiceState::Active;
        }
        if line.starts_with("down:")
            || line.starts_with("fail:")
            || line.starts_with("finish:")
            || line.starts_with("warn:")
        {
            saw_inactive = true;
        }
    }
    if saw_inactive {
        return ServiceState::Inactive;
    }
    if !success {
        // `sv status` exits nonzero for stopped/not-running services.
        ServiceState::Inactive
    } else {
        ServiceState::Unknown
    }
}

fn map_runner_error(error: CommandError, action: &str) -> ServiceError {
    match error {
        CommandError::Timeout { timeout, .. } => ServiceError::Timeout {
            message: format!(
                "{action} timed out after {}",
                format_duration_short(timeout)
            ),
        },
        CommandError::NotFound { program } => ServiceError::Unavailable {
            message: format!("{action} helper not found: {}", program.display()),
        },
        CommandError::PermissionDenied { program, detail } => ServiceError::Unavailable {
            message: format!(
                "{action} helper {} cannot be executed: {detail}",
                program.display()
            ),
        },
        CommandError::Spawn {
            program, detail, ..
        } => ServiceError::Io {
            message: format!("failed to run {action} ({}): {detail}", program.display()),
        },
        CommandError::Io {
            program,
            operation,
            detail,
            ..
        } => ServiceError::Io {
            message: format!("{operation} {action} ({}): {detail}", program.display()),
        },
    }
}

fn combined_message(output: &CommandOutput) -> Option<String> {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_bus_unavailable(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("failed to connect to bus")
        || lower.contains("failed to connect to system bus")
        || lower.contains("cannot connect to bus")
        || lower.contains("not booted with systemd")
        || lower.contains("system has not been booted")
}

#[cfg(test)]
mod tests;
