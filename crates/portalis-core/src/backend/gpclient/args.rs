use super::*;

pub(crate) fn gpauth_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec![target.host.trim().to_string()];
    if target.options.browser == AuthBrowser::Auto {
        args.push("--browser".to_string());
    } else if target.options.browser != AuthBrowser::Embedded {
        args.push(format!("--browser={}", target.options.browser.as_arg()));
    }
    if target.mode == ConnectMode::Gateway {
        args.push("--gateway".to_string());
    }
    if target.client_os != ClientOs::Linux {
        args.push("--os".to_string());
        args.push(target.client_os.as_arg().to_string());
    }
    push_shared_option_args(&mut args, &target.options);
    if target.options.ignore_tls_errors {
        args.push("--ignore-tls-errors".to_string());
    }
    if target.options.fix_openssl {
        args.push("--fix-openssl".to_string());
    }
    args
}

// Use `--flag=value` so a path cannot parse as a separate argument or the positional server.
fn push_shared_option_args(args: &mut Vec<String>, options: &ConnectionOptions) {
    let version = options.client_version.trim();
    if !version.is_empty() {
        args.push(format!("--client-version={version}"));
    }
    let certificate = options.certificate.trim();
    if !certificate.is_empty() {
        args.push(format!("--certificate={}", expand_home(certificate)));
        let key = options.ssl_key.trim();
        if !key.is_empty() {
            args.push(format!("--sslkey={}", expand_home(key)));
        }
    }
}

// Expand `~/` as the invoking user before sending paths to the root helper.
pub(super) fn expand_target_paths(options: &mut ConnectionOptions) {
    for value in [
        &mut options.certificate,
        &mut options.ssl_key,
        &mut options.hip_script,
        &mut options.vpnc_script,
    ] {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            *value = expand_home(trimmed);
        }
    }
}

// Custom HIP scripts run as this user, not root.
pub fn current_username() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage; the name is copied before any other passwd call.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*entry).pw_name)
            .to_str()
            .ok()
            .map(str::to_string)
    }
}

// Top-level flags must precede `connect`; `gpclient connect *` sudoers rules do not match them.
pub(super) fn top_level_flags(options: &ConnectionOptions) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if options.ignore_tls_errors {
        flags.push("--ignore-tls-errors");
    }
    if options.fix_openssl {
        flags.push("--fix-openssl");
    }
    flags
}

pub(super) fn sudo_probe_args(options: &ConnectionOptions) -> Vec<String> {
    let mut args: Vec<String> = top_level_flags(options)
        .into_iter()
        .map(str::to_string)
        .collect();
    args.push("connect".to_string());
    args.push("--help".to_string());
    args
}

pub(crate) fn gpclient_connect_args(target: &ConnectTarget) -> Vec<String> {
    gpclient_connect_args_for(target, current_username())
}

pub(super) fn gpclient_sudo_connect_args(
    target: &ConnectTarget,
    hip_user: Option<String>,
) -> Result<Vec<String>, BackendError> {
    let hip_user = hip_user.filter(|user| !user.is_empty());
    if target.options.hip && !target.options.hip_script.trim().is_empty() && hip_user.is_none() {
        return Err(BackendError::failed(
            "Cannot determine the current user for the custom HIP script. Clear it in Settings › Servers.",
        ));
    }
    Ok(gpclient_connect_args_for(target, hip_user))
}

pub(crate) fn gpclient_connect_args_for(
    target: &ConnectTarget,
    hip_user: Option<String>,
) -> Vec<String> {
    let options = &target.options;
    let mut args: Vec<String> = top_level_flags(options)
        .into_iter()
        .map(str::to_string)
        .collect();
    args.push("connect".to_string());
    // Validated as single option tokens, never positionals or flow-managed flags.
    args.extend(options.extra_args.iter().cloned());
    if options.hip {
        let script = options.hip_script.trim();
        if script.is_empty() {
            // Bare `--hip` takes an optional value, so the stdin flag must follow it before the server.
            args.push("--hip".to_string());
        } else if let Some(user) = hip_user.filter(|user| !user.is_empty()) {
            args.push(format!("--hip={}", expand_home(script)));
            if user != "root" {
                args.push(format!("--hip-user={user}"));
            }
        }
    }
    let password_auth = options.auth_method == AuthMethod::Password;
    if password_auth {
        args.push("--passwd-on-stdin".to_string());
    } else {
        args.push("--cookie-on-stdin".to_string());
    }
    match target.mode {
        ConnectMode::Portal => {
            if !password_auth && options.browser != AuthBrowser::Embedded {
                args.push(format!("--browser={}", options.browser.as_arg()));
            }
            let gateway = options.selected_gateway.trim();
            if gateway.is_empty() {
                // Stdin carries the cookie, so try gateways in server priority order.
                args.push("--auto-gateway".to_string());
            } else {
                args.push(format!("--gateway={gateway}"));
            }
        }
        ConnectMode::Gateway => {
            // `--as-gateway` skips the portal and produces its own cookie.
            args.push("--as-gateway".to_string());
        }
    }
    if target.client_os != ClientOs::Linux {
        args.push("--os".to_string());
        args.push(target.client_os.as_arg().to_string());
    }
    push_shared_option_args(&mut args, options);
    if let Some(mtu) = options.mtu {
        args.push(format!("--mtu={mtu}"));
    }
    if let Some(dpd) = options.dpd_interval {
        args.push(format!("--force-dpd={dpd}"));
    }
    if let Some(timeout) = options.reconnect_timeout {
        args.push(format!("--reconnect-timeout={timeout}"));
    }
    if options.no_dtls {
        args.push("--no-dtls".to_string());
    }
    if options.disable_ipv6 {
        args.push("--disable-ipv6".to_string());
    }
    if options.no_xmlpost {
        args.push("--no-xmlpost".to_string());
    }
    let local_hostname = options.local_hostname.trim();
    if !local_hostname.is_empty() {
        args.push(format!("--local-hostname={local_hostname}"));
    }
    let interface = options.interface.trim();
    if !interface.is_empty() {
        args.push(format!("--interface={interface}"));
    }
    let vpnc_script = options.vpnc_script.trim();
    if !vpnc_script.is_empty() {
        args.push(format!("--script={}", expand_home(vpnc_script)));
    }
    if options.csc != CscMode::Auto {
        args.push(format!("--csc={}", options.csc.as_arg()));
    }
    if options.verbose {
        args.push("-v".to_string());
    }
    if !target.username.trim().is_empty() {
        args.push("--user".to_string());
        args.push(target.username.trim().to_string());
    }
    args.push(target.host.trim().to_string());
    if target.mode == ConnectMode::Gateway && !password_auth {
        // `--browser` takes an optional value, so place it after the server or clap eats the host.
        if options.browser == AuthBrowser::Auto {
            args.push("--browser".to_string());
        } else if options.browser != AuthBrowser::Embedded {
            args.push(format!("--browser={}", options.browser.as_arg()));
        }
    }
    args
}

pub fn gpclient_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec!["gpclient".to_string()];
    args.extend(gpclient_connect_args(target));
    args
}
