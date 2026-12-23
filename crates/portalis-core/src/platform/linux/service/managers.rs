use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::platform::linux::tools::is_executable_file;
use crate::platform::{
    CommandOutput, CommandRunner, CommandSpec, Service, ServiceBackendKind, ServiceError,
    ServiceManager, ServiceState, StdioConfig,
};

use super::{
    combined_message, is_bus_unavailable, map_runner_error, parse_openrc_status,
    parse_runit_status, parse_systemctl_is_active, ACTION_TIMEOUT, PROBE_TIMEOUT, STATUS_TIMEOUT,
};

pub struct SystemdServiceManager {
    runner: Arc<dyn CommandRunner>,
    systemctl: PathBuf,
    usable: OnceLock<bool>,
}

impl SystemdServiceManager {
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

pub struct OpenRcServiceManager {
    runner: Arc<dyn CommandRunner>,
    rc_service: PathBuf,
}

impl OpenRcServiceManager {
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

pub struct RunitServiceManager {
    runner: Arc<dyn CommandRunner>,
    sv: PathBuf,
}

impl RunitServiceManager {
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

pub struct NoServiceManager {
    guidance: String,
}

impl NoServiceManager {
    pub fn new(guidance: impl Into<String>) -> Self {
        Self {
            guidance: guidance.into(),
        }
    }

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
