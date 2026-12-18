//! Passwordless sudo setup through the packaged polkit helper.

use std::path::Path;
use std::process::{Command, Stdio};

use portalis_vpn::backend::{current_username, default_catalog, default_platform};
use portalis_vpn::helper::HELPER_PATH;
use portalis_vpn::platform::{command_exists, PrivilegeKind, ToolId};

pub const HELPER: &str = "/usr/libexec/portalis/portalis-privilege-setup";
pub const POLICY: &str = "/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Helper,
    Enabled,
    NotSetUp,
    Unavailable(String),
}

pub fn status() -> Status {
    let helper_installed = Path::new(HELPER_PATH).is_file();
    let policy_installed = Path::new(POLICY).exists();
    let pkexec_found = command_exists(Path::new("pkexec"));
    let env = std::env::var_os("PORTALIS_PRIVILEGE");
    let env = env
        .as_deref()
        .map(|value| value.to_string_lossy().into_owned());
    let catalog = default_catalog();
    let sudo_ready = catalog.gpclient().sudo_connect_ready();
    let decision = decide(
        helper_installed,
        policy_installed,
        pkexec_found,
        env.as_deref(),
        sudo_ready,
    );
    if decision == Status::Helper {
        return decision;
    }
    if !Path::new(HELPER).exists() {
        return Status::Unavailable("Install the Portalis package to enable this".to_string());
    }
    if !pkexec_found {
        return Status::Unavailable("pkexec (polkit) is not installed".to_string());
    }
    if catalog.platform().privileges.kind() != PrivilegeKind::Sudo {
        return Status::Unavailable("sudo is not the privilege helper in use".to_string());
    }
    decision
}

fn decide(
    helper_installed: bool,
    policy_installed: bool,
    pkexec_found: bool,
    env: Option<&str>,
    sudo_ready: bool,
) -> Status {
    if helper_installed && policy_installed && pkexec_found && !privilege_overridden(env) {
        return Status::Helper;
    }
    if !pkexec_found {
        return Status::Unavailable("pkexec (polkit) is not installed".to_string());
    }
    if sudo_ready {
        Status::Enabled
    } else {
        Status::NotSetUp
    }
}

fn privilege_overridden(env: Option<&str>) -> bool {
    matches!(
        env.map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Some("sudo" | "doas" | "none")
    )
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
    fn status_precedence_prefers_the_root_helper() {
        // The packaged helper wins over both sudo readiness states.
        assert_eq!(decide(true, true, true, None, true), Status::Helper);
        assert_eq!(decide(true, true, true, None, false), Status::Helper);
        // Missing policy falls back to the sudo rule check.
        assert_eq!(decide(true, false, true, None, true), Status::Enabled);
        assert_eq!(decide(true, false, true, None, false), Status::NotSetUp);
        // pkexec is needed by both mechanisms.
        assert_eq!(
            decide(true, true, false, None, true),
            Status::Unavailable("pkexec (polkit) is not installed".to_string())
        );
        assert_eq!(
            decide(true, true, false, None, false),
            Status::Unavailable("pkexec (polkit) is not installed".to_string())
        );
        assert_eq!(decide(false, true, true, None, true), Status::Enabled);
        assert_eq!(decide(false, true, true, None, false), Status::NotSetUp);
        assert_eq!(
            decide(false, true, false, None, false),
            Status::Unavailable("pkexec (polkit) is not installed".to_string())
        );
    }

    #[test]
    fn helper_status_respects_privilege_override_and_missing_policy() {
        assert_eq!(decide(true, false, true, None, true), Status::Enabled);
        for value in ["sudo", "doas", "none", " SUDO ", "DoAs"] {
            assert_eq!(
                decide(true, true, true, Some(value), false),
                Status::NotSetUp,
                "PORTALIS_PRIVILEGE={value:?} must disable the helper"
            );
            assert_eq!(
                decide(true, true, true, Some(value), true),
                Status::Enabled,
                "PORTALIS_PRIVILEGE={value:?} must disable the helper"
            );
        }
        for value in ["", "   ", "sudo-ish", "custom"] {
            assert_eq!(
                decide(true, true, true, Some(value), false),
                Status::Helper,
                "PORTALIS_PRIVILEGE={value:?} must not disable the helper"
            );
        }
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
