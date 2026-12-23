use std::sync::Arc;
use std::time::Duration;

use crate::platform::{
    format_duration_short, CommandError, CommandOutput, CommandRunner, EnvSnapshot, ServiceError,
    ServiceManager, ServiceState, ToolId, ToolLocator,
};
#[cfg(test)]
use crate::platform::{CommandSpec, Service, ServiceBackendKind};
#[cfg(test)]
use std::ffi::OsString;
#[cfg(test)]
use std::path::{Path, PathBuf};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const ACTION_TIMEOUT: Duration = Duration::from_secs(30);

mod managers;
pub use managers::{
    NoServiceManager, OpenRcServiceManager, RunitServiceManager, SystemdServiceManager,
};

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

// Unrecognized output is None so failure text is never mistaken for Active.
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
        // `sv status` exits nonzero for stopped services.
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
