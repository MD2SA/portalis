//! Passwordless sudo setup through the packaged polkit helper.

use std::path::Path;
use std::process::{Command, Stdio};

use portalis_vpn::backend::{current_username, default_catalog, default_platform};
use portalis_vpn::helper::helper_available;
use portalis_vpn::platform::{command_exists, PrivilegeKind, ToolId};

pub const HELPER: &str = "/usr/libexec/portalis/portalis-privilege-setup";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Helper,
    Enabled,
    NotSetUp,
    Unavailable(String),
}

pub fn status() -> Status {
    // Same detection the backend uses, so the card and the connect path agree.
    if helper_available() {
        return Status::Helper;
    }
    if !Path::new(HELPER).exists() {
        return Status::Unavailable("Install the Portalis package to enable this".to_string());
    }
    if !command_exists(Path::new("pkexec")) {
        return Status::Unavailable("pkexec (polkit) is not installed".to_string());
    }
    let catalog = default_catalog();
    if catalog.platform().privileges.kind() != PrivilegeKind::Sudo {
        return Status::Unavailable("sudo is not the privilege helper in use".to_string());
    }
    if catalog.gpclient().sudo_connect_ready() {
        Status::Enabled
    } else {
        Status::NotSetUp
    }
}

pub fn enable() -> Result<(), String> {
    let platform = default_platform();
    let gpclient = platform
        .tools
        .resolve(ToolId::Gpclient)
        .map(|tool| tool.path)
        .map_err(|error| format!("Could not find gpclient: {error}"))?;
    let user =
        current_username().ok_or_else(|| "Could not determine the current user".to_string())?;
    let argv = helper_argv("enable", &user, Some(&gpclient));
    run_helper(&argv)
}

pub fn disable() -> Result<(), String> {
    let user =
        current_username().ok_or_else(|| "Could not determine the current user".to_string())?;
    let argv = helper_argv("disable", &user, None);
    run_helper(&argv)
}

fn helper_argv(action: &str, user: &str, path: Option<&Path>) -> Vec<String> {
    let mut argv = vec![HELPER.to_string(), action.to_string(), user.to_string()];
    if let Some(path) = path {
        argv.push(path.display().to_string());
    }
    argv
}

fn run_helper(argv: &[String]) -> Result<(), String> {
    let output = Command::new("pkexec")
        .args(argv)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not run pkexec: {error}"))?;
    map_exit_status(
        output.status.code(),
        &String::from_utf8_lossy(&output.stderr),
    )
}

fn map_exit_status(code: Option<i32>, stderr: &str) -> Result<(), String> {
    let message = stderr.trim();
    match code {
        Some(0) => Ok(()),
        Some(126) => Err("Cancelled".to_string()),
        Some(127) => Err("Not authorized".to_string()),
        Some(code) => Err(if message.is_empty() {
            format!("Privilege setup failed (exit {code})")
        } else {
            message.to_string()
        }),
        None => Err(if message.is_empty() {
            "Privilege setup was terminated".to_string()
        } else {
            message.to_string()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_argv_builds_enable_and_disable_commands() {
        assert_eq!(
            helper_argv("enable", "alice", Some(Path::new("/usr/bin/gpclient"))),
            vec![
                HELPER.to_string(),
                "enable".to_string(),
                "alice".to_string(),
                "/usr/bin/gpclient".to_string(),
            ]
        );
        assert_eq!(
            helper_argv("disable", "alice", None),
            vec![
                HELPER.to_string(),
                "disable".to_string(),
                "alice".to_string(),
            ]
        );
    }

    #[test]
    fn exit_codes_map_to_user_facing_results() {
        assert_eq!(map_exit_status(Some(0), ""), Ok(()));
        assert_eq!(map_exit_status(Some(126), ""), Err("Cancelled".to_string()));
        assert_eq!(
            map_exit_status(Some(127), ""),
            Err("Not authorized".to_string())
        );
        assert_eq!(
            map_exit_status(Some(1), "  bad user name\n"),
            Err("bad user name".to_string())
        );
        assert_eq!(
            map_exit_status(Some(2), "visudo rejected the rule"),
            Err("visudo rejected the rule".to_string())
        );
        assert_eq!(
            map_exit_status(Some(2), ""),
            Err("Privilege setup failed (exit 2)".to_string())
        );
        assert!(map_exit_status(None, "").is_err());
    }
}
