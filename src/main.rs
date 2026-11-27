//! Command-line entry point for the TUI and the --status helper.

mod app;
mod client;
mod config;
mod connection;
mod keymap;
mod model;
mod ui;

use anyhow::Result;
use app::{App, LaunchOptions, VpnState};
use client::BackendPreference;
use config::{Config, ConnectMode};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const HELP: &str = "gp-tui {version}

Usage:
  gp-tui [options]

Options:
  --status             print status as JSON (for Waybar/scripts)
  --gateway [HOST]     connect directly to the gateway (one SAML on many VPNs)
  --gateway=HOST       same, with an explicit gateway host
  --portal             force the portal -> gateway flow for this launch
  --version            print version
  --help               show this help

With no HOST, --gateway uses the profile's gateway or, if empty, its portal.
CLI overrides last only for this launch and are never saved to config.toml.

Environment:
  GP_TUI_ASCII=1      ASCII-only symbols/borders
  NO_COLOR=1          disable colours
";

#[derive(Debug, Default, PartialEq, Eq)]
struct Cli {
    status: bool,
    options: LaunchOptions,
    gateway_seen: bool,
    portal_seen: bool,
}

enum CliAction {
    Help,
    Version,
    Run(Cli),
}

fn parse_args(args: &[String]) -> Result<CliAction, String> {
    if args.len() == 1 {
        match args[0].as_str() {
            "--help" | "-h" => return Ok(CliAction::Help),
            "--version" | "-V" => return Ok(CliAction::Version),
            _ => {}
        }
    }

    let mut cli = Cli::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--status" => cli.status = true,
            "--portal" => {
                if cli.gateway_seen {
                    return Err("cannot combine --portal and --gateway".to_string());
                }
                cli.portal_seen = true;
                cli.options.mode = Some(ConnectMode::Portal);
            }
            "--gateway" => {
                if cli.portal_seen {
                    return Err("cannot combine --portal and --gateway".to_string());
                }
                cli.gateway_seen = true;
                cli.options.mode = Some(ConnectMode::Gateway);
                if let Some(next) = args.get(index + 1) {
                    if !next.starts_with('-') {
                        cli.options.gateway = Some(next.clone());
                        index += 1;
                    }
                }
            }
            _ => {
                let Some(host) = arg.strip_prefix("--gateway=") else {
                    return Err(format!("unknown argument: {arg} (try --help)"));
                };
                if cli.portal_seen {
                    return Err("cannot combine --portal and --gateway".to_string());
                }
                if host.trim().is_empty() {
                    return Err("gateway host cannot be empty".to_string());
                }
                cli.gateway_seen = true;
                cli.options.mode = Some(ConnectMode::Gateway);
                cli.options.gateway = Some(host.to_string());
            }
        }
        index += 1;
    }
    Ok(CliAction::Run(cli))
}

fn print_help() {
    println!("{}", HELP.replace("{version}", env!("CARGO_PKG_VERSION")));
}

fn print_status(cli: &Cli) -> Result<()> {
    let (config, warning) = Config::load();
    if let Some(warning) = warning {
        eprintln!("gp-tui: {warning}");
    }
    let preference = BackendPreference::parse(config.backend());
    let snapshot = client::snapshot(preference);
    let state = VpnState::from_snapshot(&snapshot.status).label();
    let profile = config.active_profile();
    let mode = config.effective_mode(cli.options.mode);
    let value = serde_json::json!({
        "state": state,
        "installed": snapshot.installed,
        "backend": snapshot.backend.label(),
        "profile": config.active,
        "portal": profile.map(|p| p.portal.clone()).unwrap_or_default(),
        "username": profile.map(|p| p.username.clone()).unwrap_or_default(),
        "connect_mode": mode.as_str(),
        "connect_gateway": config.effective_gateway(cli.options.gateway.as_deref()),
        "ip": snapshot.details.ip,
        "gateway": snapshot.details.gateway,
        "gateway_ip": snapshot.details.gateway_ip,
        "protocol": snapshot.details.protocol,
        "uptime": snapshot.details.uptime,
        "gpa_active": snapshot.gpa_active,
        "error": snapshot.error,
    });
    println!("{}", serde_json::to_string(&value)?);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse_args(&args).map_err(anyhow::Error::msg)? {
        CliAction::Help => {
            print_help();
            return Ok(());
        }
        CliAction::Version => {
            println!("gp-tui {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        CliAction::Run(cli) => cli,
    };
    if cli.status {
        return print_status(&cli);
    }

    let (config, warning) = Config::load();
    let shutdown = Arc::new(AtomicBool::new(false));
    for signal in [SIGHUP, SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&shutdown))
            .map_err(|error| anyhow::anyhow!("cannot install signal handler: {error}"))?;
    }

    let mut app = if cli.options == LaunchOptions::default() {
        App::new(config)
    } else {
        App::new_with_options(config, cli.options)
    };
    if let Some(warning) = warning {
        app.report_startup_warning(warning);
    }
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal, shutdown);
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn parses_help_and_version_only_when_alone() {
        assert!(matches!(
            parse_args(&args(&["--help"])),
            Ok(CliAction::Help)
        ));
        assert!(matches!(parse_args(&args(&["-V"])), Ok(CliAction::Version)));
        assert!(parse_args(&args(&["--help", "--status"])).is_err());
    }

    #[test]
    fn parses_gateway_override_with_and_without_host() {
        let CliAction::Run(cli) = parse_args(&args(&["--gateway", "vpn.example.com"])).unwrap()
        else {
            panic!("expected a run action");
        };
        assert_eq!(cli.options.mode, Some(ConnectMode::Gateway));
        assert_eq!(cli.options.gateway.as_deref(), Some("vpn.example.com"));

        let CliAction::Run(cli) = parse_args(&args(&["--gateway", "--status"])).unwrap() else {
            panic!("expected a run action");
        };
        assert!(cli.status);
        assert_eq!(cli.options.mode, Some(ConnectMode::Gateway));
        assert_eq!(cli.options.gateway, None);

        let CliAction::Run(cli) = parse_args(&args(&["--gateway=vpn.example.org"])).unwrap() else {
            panic!("expected a run action");
        };
        assert_eq!(cli.options.gateway.as_deref(), Some("vpn.example.org"));
    }

    #[test]
    fn rejects_conflicting_and_empty_gateway_arguments() {
        assert!(parse_args(&args(&["--portal", "--gateway", "host"])).is_err());
        assert!(parse_args(&args(&["--gateway", "--portal"])).is_err());
        assert!(parse_args(&args(&["--gateway="])).is_err());
        assert!(parse_args(&args(&["--nope"])).is_err());
    }
}
