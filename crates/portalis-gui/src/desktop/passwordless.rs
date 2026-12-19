//! Passwordless connect status and cleanup of the retired sudoers rule.
//!
//! Packaged installs connect through the polkit-launched portalis-helper. The
//! setup script can only remove an old sudoers rule left by previous versions.

use std::path::Path;
use std::process::{Command, Stdio};

use portalis_core::backend::{current_username, default_platform};
use portalis_core::helper::helper_available;
use portalis_core::platform::ToolId;

pub(crate) const HELPER: &str = "/usr/libexec/portalis/portalis-privilege-setup";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) helper: bool,
    pub(crate) legacy_rule: bool,
}

pub(crate) fn status() -> Status {
    let helper = helper_available();
    let setup_script_exists = Path::new(HELPER).exists();
    let gpclient = if setup_script_exists {
        default_platform()
            .tools
            .resolve(ToolId::Gpclient)
            .ok()
            .map(|tool| tool.path)
    } else {
        None
    };
    let legacy_rule =
        legacy_rule_present(setup_script_exists, gpclient.as_deref(), probe_legacy_rule);
    Status {
        helper,
        legacy_rule,
    }
}

fn legacy_rule_present(
    setup_script_exists: bool,
    gpclient: Option<&Path>,
    probe: impl FnOnce(&Path) -> bool,
) -> bool {
    if !setup_script_exists {
        return false;
    }
    gpclient.is_some_and(probe)
}

// `sudo -l <command>` succeeds for anyone with a password-protected `(ALL) ALL`
// rule, so it cannot tell the retired rule apart. List the user's rules
// instead and look for a NOPASSWD entry that covers `<gpclient> connect`.
fn listing_has_legacy_rule(listing: &str, gpclient: &Path) -> bool {
    let connect = format!("{} connect", gpclient.display());
    listing
        .lines()
        .any(|line| line.contains("NOPASSWD:") && line.contains(&connect))
}

fn probe_legacy_rule(gpclient: &Path) -> bool {
    let Ok(output) = Command::new("sudo")
        .args(["-n", "-l"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    output.status.success()
        && listing_has_legacy_rule(&String::from_utf8_lossy(&output.stdout), gpclient)
}

pub(crate) fn disable() -> Result<(), String> {
    let user =
        current_username().ok_or_else(|| "Could not determine the current user".to_string())?;
    let argv = helper_argv("disable", &user);
    run_helper(&argv)
}

fn helper_argv(action: &str, user: &str) -> Vec<String> {
    vec![HELPER.to_string(), action.to_string(), user.to_string()]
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
    fn helper_argv_builds_disable_command() {
        assert_eq!(
            helper_argv("disable", "alice"),
            vec![
                HELPER.to_string(),
                "disable".to_string(),
                "alice".to_string(),
            ]
        );
    }

    #[test]
    fn legacy_rule_detection_is_skipped_without_script_or_gpclient() {
        let gpclient = Path::new("/usr/bin/gpclient");
        assert!(!legacy_rule_present(false, Some(gpclient), |_| {
            panic!("must not probe without the setup script")
        }));
        assert!(!legacy_rule_present(true, None, |_| {
            panic!("must not probe without gpclient")
        }));
        assert!(legacy_rule_present(true, Some(gpclient), |path| {
            assert_eq!(path, gpclient);
            true
        }));
        assert!(!legacy_rule_present(true, Some(gpclient), |_| false));
    }

    #[test]
    fn legacy_rule_needs_a_nopasswd_gpclient_connect_entry() {
        let gpclient = Path::new("/usr/bin/gpclient");
        let general = "User manas may run the following commands on host:\n    (ALL) ALL\n    (ALL) NOPASSWD: /usr/bin/reboot\n";
        assert!(!listing_has_legacy_rule(general, gpclient));
        let legacy = format!(
            "{general}    (root) NOPASSWD: /usr/bin/gpclient connect *, /usr/bin/gpclient --fix-openssl connect *, /usr/bin/gpclient disconnect\n"
        );
        assert!(listing_has_legacy_rule(&legacy, gpclient));
        assert!(!listing_has_legacy_rule(
            &legacy,
            Path::new("/usr/local/bin/gpclient")
        ));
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
