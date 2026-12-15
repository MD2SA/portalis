//! Service manager adapters for systemd, OpenRC and runit.
//!
//! Selection is runtime-only: `GP_TUI_SERVICE_MANAGER` override, then a usable
//! systemd (binary + short user-bus probe), then OpenRC (`rc-service`), then
//! runit (`sv`), then [`NoServiceManager`]. No distro or package-manager files
//! are inspected.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::platform::linux::tools::is_executable_file;
use crate::platform::{
    CommandError, CommandOutput, CommandRunner, CommandSpec, EnvSnapshot, Service,
    ServiceBackendKind, ServiceError, ServiceManager, ServiceState, StdioConfig, ToolId,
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
    /// Create a systemd adapter using a resolved `systemctl` path. The bus
    /// probe runs lazily on the first [`Self::is_usable`] call and is cached.
    pub fn new(runner: Arc<dyn CommandRunner>, systemctl: PathBuf) -> Self {
        Self {
            runner,
            systemctl,
            usable: OnceLock::new(),
        }
    }

    /// Configured `systemctl` executable path.
    pub fn systemctl(&self) -> &Path {
        &self.systemctl
    }

    /// Probe the user manager bus once and cache the result. Uses
    /// `systemctl --user show-environment` with a short deadline.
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
/// The user `gpa.service` is not supported on OpenRC.
pub struct OpenRcServiceManager {
    runner: Arc<dyn CommandRunner>,
    rc_service: PathBuf,
}

impl OpenRcServiceManager {
    /// Create an OpenRC adapter using a resolved `rc-service` path.
    pub fn new(runner: Arc<dyn CommandRunner>, rc_service: PathBuf) -> Self {
        Self { runner, rc_service }
    }

    /// Configured `rc-service` executable path.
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
                    "OpenRC does not manage user service {}; only system service gpd is supported",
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

/// runit adapter for system services (`sv status/start/stop gpd`). The user
/// `gpa.service` is not supported on runit.
pub struct RunitServiceManager {
    runner: Arc<dyn CommandRunner>,
    sv: PathBuf,
}

impl RunitServiceManager {
    /// Create a runit adapter using a resolved `sv` path.
    pub fn new(runner: Arc<dyn CommandRunner>, sv: PathBuf) -> Self {
        Self { runner, sv }
    }

    /// Configured `sv` executable path.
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
                    "runit does not manage user service {}; only system service gpd is supported",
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

/// Select a service manager based on `GP_TUI_SERVICE_MANAGER` and runtime
/// probes.
pub fn detect_service_manager(
    env: &EnvSnapshot,
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Arc<dyn ServiceManager> {
    let requested = env
        .get_lossy("GP_TUI_SERVICE_MANAGER")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());

    match requested.as_deref() {
        Some("none") => Arc::new(NoServiceManager::new(
            "service management is disabled (GP_TUI_SERVICE_MANAGER=none)",
        )),
        Some("systemd") => match select_systemd(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "systemd was requested via GP_TUI_SERVICE_MANAGER=systemd but is unavailable: {error}"
            ))),
        },
        Some("openrc") => match select_openrc(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "OpenRC was requested via GP_TUI_SERVICE_MANAGER=openrc but is unavailable: {error}"
            ))),
        },
        Some("runit") => match select_runit(locator, runner) {
            Ok(manager) => manager,
            Err(error) => Arc::new(NoServiceManager::new(format!(
                "runit was requested via GP_TUI_SERVICE_MANAGER=runit but is unavailable: {error}"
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

/// Parse `systemctl is-active` output. Returns `None` for empty/unrecognized
/// output so callers never mistake failure text for `Active`.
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

fn format_duration_short(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{:.3}s", duration.as_secs_f64())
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
mod tests {
    use super::*;
    use crate::platform::linux::test_support::{
        fake_output, write_fake_executable, FakeRunner, TempDir,
    };
    use crate::platform::linux::tools::LinuxToolLocator;
    use std::ffi::OsStr;

    fn args_of(spec: &CommandSpec) -> Vec<String> {
        spec.args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn locator(path_dir: &Path) -> LinuxToolLocator {
        LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.to_path_buf()])
            .with_common_dirs(Vec::<PathBuf>::new())
            .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
    }

    fn probe_runner(systemd_probe_ok: bool) -> Arc<FakeRunner> {
        FakeRunner::new(move |spec| {
            let args = args_of(spec);
            if args == ["--user", "show-environment"] {
                if systemd_probe_ok {
                    Ok(fake_output(0, "", ""))
                } else {
                    Ok(fake_output(1, "", "Failed to connect to bus"))
                }
            } else {
                Ok(fake_output(1, "", "unexpected command"))
            }
        })
    }

    #[test]
    fn systemd_status_and_actions_use_expected_commands() {
        let runner = FakeRunner::new(|spec| {
            let args = args_of(spec);
            match args
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice()
            {
                ["--user", "show-environment"] => Ok(fake_output(0, "", "")),
                ["--user", "is-active", "gpa.service"] => Ok(fake_output(0, "active\n", "")),
                ["is-active", "gpd.service"] => Ok(fake_output(3, "inactive\n", "")),
                ["--user", "start", "gpa.service"] => Ok(fake_output(0, "", "")),
                ["stop", "gpd.service"] => Ok(fake_output(0, "", "")),
                _ => Ok(fake_output(1, "", "unexpected")),
            }
        });
        let manager =
            SystemdServiceManager::new(runner.clone(), PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(manager.backend(), ServiceBackendKind::Systemd);
        assert!(manager.supports(Service::Gpa));
        assert!(manager.supports(Service::Gpd));
        assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Active);
        assert_eq!(
            manager.status(Service::Gpd).unwrap(),
            ServiceState::Inactive
        );
        manager.start(Service::Gpa).expect("start gpa");
        manager.stop(Service::Gpd).expect("stop gpd");

        let calls = runner.calls();
        let status_gpa = &calls[0];
        assert_eq!(status_gpa.program, PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(
            args_of(status_gpa),
            vec!["--user", "is-active", "gpa.service"]
        );
        assert_eq!(status_gpa.timeout, STATUS_TIMEOUT);
        assert_eq!(
            status_gpa.env.get(OsStr::new("LC_ALL")),
            Some(&OsString::from("C"))
        );
        assert_eq!(args_of(&calls[1]), vec!["is-active", "gpd.service"]);
        assert_eq!(args_of(&calls[2]), vec!["--user", "start", "gpa.service"]);
        assert_eq!(args_of(&calls[3]), vec!["stop", "gpd.service"]);
        assert_eq!(calls[2].timeout, ACTION_TIMEOUT);
    }

    #[test]
    fn systemd_probe_is_cached_and_uses_short_bus_check() {
        let runner = probe_runner(true);
        let manager =
            SystemdServiceManager::new(runner.clone(), PathBuf::from("/usr/bin/systemctl"));
        assert!(manager.is_usable());
        assert!(manager.is_usable());
        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].program, PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(args_of(&calls[0]), vec!["--user", "show-environment"]);
        assert_eq!(calls[0].timeout, PROBE_TIMEOUT);

        let failed = probe_runner(false);
        let manager = SystemdServiceManager::new(failed, PathBuf::from("/usr/bin/systemctl"));
        assert!(!manager.is_usable());
    }

    #[test]
    fn systemd_never_reports_active_from_failures_or_unknown_output() {
        let bus_failure = FakeRunner::new(|spec| {
            if args_of(spec) == ["--user", "show-environment"] {
                Ok(fake_output(0, "", ""))
            } else {
                Ok(fake_output(1, "", "Failed to connect to bus"))
            }
        });
        let manager = SystemdServiceManager::new(bus_failure, PathBuf::from("/usr/bin/systemctl"));
        let error = manager.status(Service::Gpa).unwrap_err();
        assert!(matches!(error, ServiceError::Unavailable { .. }));
        assert_ne!(
            manager.status(Service::Gpa).ok(),
            Some(ServiceState::Active)
        );

        let empty_failure = FakeRunner::new(|_| Ok(fake_output(1, "", "")));
        let manager =
            SystemdServiceManager::new(empty_failure, PathBuf::from("/usr/bin/systemctl"));
        let error = manager.status(Service::Gpa).unwrap_err();
        assert!(matches!(error, ServiceError::Failed { .. }));

        let empty_success = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
        let manager =
            SystemdServiceManager::new(empty_success, PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Unknown);

        let activating = FakeRunner::new(|_| Ok(fake_output(0, "activating\n", "")));
        let manager = SystemdServiceManager::new(activating, PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Unknown);

        let failed_state = FakeRunner::new(|_| Ok(fake_output(3, "failed\n", "")));
        let manager = SystemdServiceManager::new(failed_state, PathBuf::from("/usr/bin/systemctl"));
        assert_eq!(
            manager.status(Service::Gpd).unwrap(),
            ServiceState::Inactive
        );
    }

    #[test]
    fn systemd_start_failure_timeout_and_parser() {
        assert_eq!(
            parse_systemctl_is_active("active\n"),
            Some(ServiceState::Active)
        );
        assert_eq!(
            parse_systemctl_is_active("inactive\n"),
            Some(ServiceState::Inactive)
        );
        assert_eq!(
            parse_systemctl_is_active("activating\n"),
            Some(ServiceState::Unknown)
        );
        assert_eq!(parse_systemctl_is_active(""), None);
        assert_eq!(parse_systemctl_is_active("Failed to connect"), None);

        let failed = FakeRunner::new(|_| Ok(fake_output(1, "", "Unit gpa.service not found.")));
        let manager = SystemdServiceManager::new(failed, PathBuf::from("/usr/bin/systemctl"));
        let error = manager.start(Service::Gpa).unwrap_err();
        match error {
            ServiceError::Failed { message, exit_code } => {
                assert!(message.contains("not found"));
                assert_eq!(exit_code, Some(1));
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let timeout = FakeRunner::new(|spec| {
            Err(CommandError::Timeout {
                program: spec.program.clone(),
                timeout: spec.timeout,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        let manager = SystemdServiceManager::new(timeout, PathBuf::from("/usr/bin/systemctl"));
        assert!(matches!(
            manager.status(Service::Gpa),
            Err(ServiceError::Timeout { .. })
        ));
        assert!(matches!(
            manager.start(Service::Gpa),
            Err(ServiceError::Timeout { .. })
        ));
    }

    #[test]
    fn openrc_adapter_handles_system_service_and_rejects_user_service() {
        assert_eq!(
            parse_openrc_status(true, " * status: started\n"),
            ServiceState::Active
        );
        assert_eq!(
            parse_openrc_status(false, " * status: stopped\n"),
            ServiceState::Inactive
        );
        assert_eq!(
            parse_openrc_status(false, " * status: crashed\n"),
            ServiceState::Inactive
        );
        assert_eq!(
            parse_openrc_status(false, "\x1b[31m * status: stopped\x1b[0m\n"),
            ServiceState::Inactive
        );
        assert_eq!(parse_openrc_status(true, ""), ServiceState::Unknown);
        assert_eq!(parse_openrc_status(false, ""), ServiceState::Inactive);

        let dir = TempDir::new("service-openrc");
        let rc_service = write_fake_executable(dir.path(), "rc-service");
        let runner = FakeRunner::new(|spec| {
            let args = args_of(spec);
            match args.as_slice() {
                [svc, action] if svc == "gpd" && action == "status" => {
                    Ok(fake_output(0, " * status: started\n", ""))
                }
                [svc, action] if svc == "gpd" && action == "start" => Ok(fake_output(0, "", "")),
                _ => Ok(fake_output(1, "", "unexpected")),
            }
        });
        let manager = OpenRcServiceManager::new(runner.clone(), rc_service.clone());
        assert_eq!(manager.backend(), ServiceBackendKind::OpenRc);
        assert!(!manager.supports(Service::Gpa));
        assert!(manager.supports(Service::Gpd));
        assert!(manager.is_usable());
        assert_eq!(
            manager.status(Service::Gpa).unwrap(),
            ServiceState::Unavailable
        );
        assert!(matches!(
            manager.start(Service::Gpa),
            Err(ServiceError::Unsupported { .. })
        ));
        assert_eq!(manager.status(Service::Gpd).unwrap(), ServiceState::Active);
        manager.start(Service::Gpd).expect("start gpd");
        let calls = runner.calls();
        assert_eq!(calls[0].program, rc_service);
        assert_eq!(args_of(&calls[0]), vec!["gpd", "status"]);
        assert_eq!(args_of(&calls[1]), vec!["gpd", "start"]);
    }

    #[test]
    fn runit_adapter_handles_system_service_and_rejects_user_service() {
        assert_eq!(
            parse_runit_status(true, "run: gpd: (pid 123) 5s; run: log: (pid 124) 5s\n"),
            ServiceState::Active
        );
        assert_eq!(
            parse_runit_status(false, "down: gpd: 3s\n"),
            ServiceState::Inactive
        );
        assert_eq!(
            parse_runit_status(false, "fail: gpd: unable to start\n"),
            ServiceState::Inactive
        );
        assert_eq!(parse_runit_status(true, ""), ServiceState::Unknown);
        assert_eq!(parse_runit_status(false, ""), ServiceState::Inactive);

        let dir = TempDir::new("service-runit");
        let sv_path = write_fake_executable(dir.path(), "sv");
        let runner = FakeRunner::new(|spec| {
            let args = args_of(spec);
            match args.as_slice() {
                [action, svc] if action == "status" && svc == "gpd" => {
                    Ok(fake_output(0, "run: gpd: (pid 42) 1s\n", ""))
                }
                [action, svc] if action == "start" && svc == "gpd" => Ok(fake_output(0, "", "")),
                _ => Ok(fake_output(1, "", "unexpected")),
            }
        });
        let manager = RunitServiceManager::new(runner.clone(), sv_path.clone());
        assert_eq!(manager.backend(), ServiceBackendKind::Runit);
        assert!(!manager.supports(Service::Gpa));
        assert!(manager.supports(Service::Gpd));
        assert!(manager.is_usable());
        assert_eq!(
            manager.status(Service::Gpa).unwrap(),
            ServiceState::Unavailable
        );
        assert!(matches!(
            manager.start(Service::Gpa),
            Err(ServiceError::Unsupported { .. })
        ));
        assert_eq!(manager.status(Service::Gpd).unwrap(), ServiceState::Active);
        manager.start(Service::Gpd).expect("start gpd");
        let calls = runner.calls();
        assert_eq!(calls[0].program, sv_path);
        assert_eq!(args_of(&calls[0]), vec!["status", "gpd"]);
        assert_eq!(args_of(&calls[1]), vec!["start", "gpd"]);
    }

    #[test]
    fn selection_prefers_systemd_then_openrc_then_runit_and_honours_override() {
        let bin = TempDir::new("service-select");
        let _ = write_fake_executable(bin.path(), "systemctl");
        let _ = write_fake_executable(bin.path(), "rc-service");
        let _ = write_fake_executable(bin.path(), "sv");

        let loc = locator(bin.path());
        let ok_runner: Arc<dyn CommandRunner> = probe_runner(true);
        let broker = detect_service_manager(&EnvSnapshot::new(), &loc, ok_runner);
        assert_eq!(broker.backend(), ServiceBackendKind::Systemd);
        assert!(broker.is_usable());

        // Systemd binary present but bus unavailable -> OpenRC fallback.
        let failing_runner: Arc<dyn CommandRunner> = probe_runner(false);
        let broker = detect_service_manager(&EnvSnapshot::new(), &loc, failing_runner);
        assert_eq!(broker.backend(), ServiceBackendKind::OpenRc);
        assert!(broker.is_usable());

        // Only runit binary present.
        let only_sv = TempDir::new("service-select-sv");
        write_fake_executable(only_sv.path(), "sv");
        let runner: Arc<dyn CommandRunner> = probe_runner(false);
        let broker = detect_service_manager(&EnvSnapshot::new(), &locator(only_sv.path()), runner);
        assert_eq!(broker.backend(), ServiceBackendKind::Runit);

        // No binaries -> NoServiceManager.
        let empty = TempDir::new("service-select-empty");
        let runner: Arc<dyn CommandRunner> = probe_runner(false);
        let broker = detect_service_manager(&EnvSnapshot::new(), &locator(empty.path()), runner);
        assert_eq!(broker.backend(), ServiceBackendKind::None);
        assert!(!broker.is_usable());
        assert_eq!(
            broker.status(Service::Gpd).unwrap(),
            ServiceState::Unavailable
        );
        assert!(matches!(
            broker.start(Service::Gpd),
            Err(ServiceError::Unsupported { .. })
        ));

        // Explicit overrides.
        let env = EnvSnapshot::new().with("GP_TUI_SERVICE_MANAGER", "none");
        let runner: Arc<dyn CommandRunner> = probe_runner(true);
        let broker = detect_service_manager(&env, &loc, runner);
        assert_eq!(broker.backend(), ServiceBackendKind::None);

        let env = EnvSnapshot::new().with("GP_TUI_SERVICE_MANAGER", "openrc");
        let runner: Arc<dyn CommandRunner> = probe_runner(true);
        let broker = detect_service_manager(&env, &loc, runner);
        assert_eq!(broker.backend(), ServiceBackendKind::OpenRc);

        let env = EnvSnapshot::new().with("GP_TUI_SERVICE_MANAGER", "runit");
        let runner: Arc<dyn CommandRunner> = probe_runner(false);
        let broker = detect_service_manager(&env, &loc, runner);
        assert_eq!(broker.backend(), ServiceBackendKind::Runit);

        // Forced systemd with a failing probe does not fall back to OpenRC.
        let env = EnvSnapshot::new().with("GP_TUI_SERVICE_MANAGER", "systemd");
        let runner: Arc<dyn CommandRunner> = probe_runner(false);
        let broker = detect_service_manager(&env, &loc, runner);
        assert_eq!(broker.backend(), ServiceBackendKind::None);

        // Unknown override falls back to automatic selection.
        let env = EnvSnapshot::new().with("GP_TUI_SERVICE_MANAGER", "bogus");
        let runner: Arc<dyn CommandRunner> = probe_runner(true);
        let broker = detect_service_manager(&env, &loc, runner);
        assert_eq!(broker.backend(), ServiceBackendKind::Systemd);
    }
}
