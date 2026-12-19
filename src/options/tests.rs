use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn default_options_are_default_and_supported_everywhere() {
    let options = ConnectionOptions::default();
    assert!(options.is_default());
    assert!(options.unsupported_by_official().is_empty());
    assert!(options.validate().is_ok());
}

#[test]
fn numbers_parse_with_ranges() {
    assert_eq!(
        parse_optional_number(" ", MTU_RANGE, OptionField::Mtu, "MTU"),
        Ok(None)
    );
    assert_eq!(
        parse_optional_number("1400", MTU_RANGE, OptionField::Mtu, "MTU"),
        Ok(Some(1400))
    );
    let error = parse_optional_number("abc", MTU_RANGE, OptionField::Mtu, "MTU").unwrap_err();
    assert_eq!(error.field, OptionField::Mtu);
    assert!(parse_optional_number("100", MTU_RANGE, OptionField::Mtu, "MTU").is_err());
    assert!(parse_optional_number("-5", DPD_RANGE, OptionField::DpdInterval, "DPD").is_err());
}

#[test]
fn validate_rejects_out_of_range_numbers_from_hand_edited_configs() {
    let options = ConnectionOptions {
        dpd_interval: Some(0),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.validate().unwrap_err().field,
        OptionField::DpdInterval
    );
    let options = ConnectionOptions {
        reconnect_timeout: Some(100_000),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.validate().unwrap_err().field,
        OptionField::ReconnectTimeout
    );
}

#[test]
fn extra_args_must_be_plain_options_and_not_managed_flags() {
    let ok = ConnectionOptions {
        extra_args: split_extra_args("-v -vv -vvv -q --hidpi --clean"),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        ok.extra_args,
        vec!["-v", "-vv", "-vvv", "-q", "--hidpi", "--clean"]
    );
    assert!(ok.validate().is_ok());

    for bad in [
        "vpn.evil.example",
        "--some-flag",
        "--other=value",
        "--",
        "-",
        "--cookie-on-stdin",
        "--gateway=x",
        "--key-password=secret",
        "-p",
        "--browser",
        "--disable-ipv6",
        "--no-xmlpost",
        "--local-hostname=host",
        "--interface=tun0",
        "-i",
        "--script=/tmp/vpnc.sh",
        "-s",
        "--csc=yes",
    ] {
        let options = ConnectionOptions {
            extra_args: vec![bad.to_string()],
            ..ConnectionOptions::default()
        };
        let error = options.validate().unwrap_err();
        assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
    }

    for unsupported in [
        "--some-flag",
        "--other=value",
        "--csd-wrapper=/tmp/x",
        "--csd-user=root",
        "--background-worker-fd=3",
    ] {
        let options = ConnectionOptions {
            extra_args: vec![unsupported.to_string()],
            ..ConnectionOptions::default()
        };
        let error = options.validate().unwrap_err();
        assert_eq!(error.field, OptionField::ExtraArgs, "{unsupported}");
        assert!(
            error.message.contains("not supported as an extra argument"),
            "{unsupported}: {}",
            error.message
        );
    }

    let options = ConnectionOptions {
        extra_args: vec!["--a b".to_string()],
        ..ConnectionOptions::default()
    };
    assert!(options.validate().is_err());
    let options = ConnectionOptions {
        extra_args: vec!["--a\nb".to_string()],
        ..ConnectionOptions::default()
    };
    assert!(options.validate().is_err());
}

#[test]
fn extra_args_reject_attached_short_options_and_manage_new_flags() {
    for bad in [
        "-s/tmp/evil.sh",
        "-psecret",
        "-i/tun0",
        "-gGW",
        "-ualice",
        "-cfile",
        "-kfile",
        "--script-tun",
        "-S",
        "--os=Windows",
        "--client-version=6.2.4-49",
        "--mtu=1400",
        "-m1400",
        "--force-dpd=10",
        "--reconnect-timeout=30",
        "--no-dtls",
        "--ignore-tls-errors",
        "--fix-openssl",
    ] {
        let options = ConnectionOptions {
            extra_args: vec![bad.to_string()],
            ..ConnectionOptions::default()
        };
        let error = options.validate().unwrap_err();
        assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
        assert!(
            error.message.contains("managed by Portalis"),
            "{bad}: {}",
            error.message
        );
    }

    for bad in [
        "-vs/tmp/evil.sh",
        "--csd-wrapper=/tmp/x",
        "--csd-user=root",
        "--background-worker-fd=3",
    ] {
        let options = ConnectionOptions {
            extra_args: vec![bad.to_string()],
            ..ConnectionOptions::default()
        };
        let error = options.validate().unwrap_err();
        assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
        assert!(
            error.message.contains("not supported as an extra argument"),
            "{bad}: {}",
            error.message
        );
    }

    let options = ConnectionOptions {
        extra_args: split_extra_args("-v -vv -vvv -q --hidpi --clean"),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.extra_args,
        vec!["-v", "-vv", "-vvv", "-q", "--hidpi", "--clean"]
    );
    assert!(options.validate().is_ok());
}

#[test]
fn client_version_and_paths_are_checked() {
    let options = ConnectionOptions {
        client_version: "6.2.4-49".to_string(),
        ..ConnectionOptions::default()
    };
    assert!(options.validate().is_ok());
    let options = ConnectionOptions {
        client_version: "6.2 --hip".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.validate().unwrap_err().field,
        OptionField::ClientVersion
    );
    let options = ConnectionOptions {
        certificate: "relative/cert.pem".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.validate().unwrap_err().field,
        OptionField::Certificate
    );
    let options = ConnectionOptions {
        ssl_key: "/k.pem".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(options.validate().unwrap_err().field, OptionField::SslKey);
    let options = ConnectionOptions {
        certificate: "/c.P12".to_string(),
        ssl_key: "/k.pem".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(options.validate().unwrap_err().field, OptionField::SslKey);
}

#[test]
fn hostname_interface_and_vpnc_script_are_checked() {
    let options = ConnectionOptions {
        local_hostname: "host.example.com".to_string(),
        interface: "tun0".to_string(),
        vpnc_script: "/opt/vpnc.sh".to_string(),
        ..ConnectionOptions::default()
    };
    assert!(options.validate().is_ok());

    for hostname in [
        "-host".to_string(),
        "host name".to_string(),
        "host_name".to_string(),
        "a".repeat(254),
    ] {
        let options = ConnectionOptions {
            local_hostname: hostname,
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::LocalHostname
        );
    }

    for interface in [
        "-tun0".to_string(),
        "tun 0".to_string(),
        "tun/0".to_string(),
        "a".repeat(16),
    ] {
        let options = ConnectionOptions {
            interface,
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::Interface
        );
    }

    for script in ["script.sh", "./script.sh", "~"] {
        let options = ConnectionOptions {
            vpnc_script: script.to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::VpncScript
        );
    }

    let options = ConnectionOptions {
        vpnc_script: "~/vpnc.sh".to_string(),
        ..ConnectionOptions::default()
    };
    assert!(options.validate().is_ok());
}

#[test]
fn file_checks_report_missing_and_non_executable_files() {
    let dir = std::env::temp_dir().join(format!(
        "portalis-options-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let cert = dir.join("client.pem");
    std::fs::write(&cert, "cert").unwrap();
    let script = dir.join("hip.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();

    let mut options = ConnectionOptions {
        certificate: cert.display().to_string(),
        ..ConnectionOptions::default()
    };
    assert!(options.validate_with_files().is_ok());

    options.ssl_key = dir.join("missing.key").display().to_string();
    let error = options.validate_with_files().unwrap_err();
    assert_eq!(error.field, OptionField::SslKey);
    assert!(error.message.contains("does not exist"));
    options.ssl_key.clear();

    options.hip = true;
    options.hip_script = script.display().to_string();
    assert_eq!(
        options.validate_with_files().unwrap_err().field,
        OptionField::HipScript
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(options.validate_with_files().is_ok());

    options.vpnc_script = dir.join("missing-vpnc.sh").display().to_string();
    let error = options.validate_with_files().unwrap_err();
    assert_eq!(error.field, OptionField::VpncScript);
    assert!(error.message.contains("does not exist"));
    options.vpnc_script = script.display().to_string();
    let error = options.validate_with_files().unwrap_err();
    assert_eq!(error.field, OptionField::VpncScript);
    assert_eq!(
        error.message,
        "The VPNC script runs as root, so it must be owned by root and not writable by other users."
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        options.validate_with_files().unwrap_err().message,
        "The VPNC script runs as root, so it must be owned by root and not writable by other users."
    );
    options.hip = false;
    options.vpnc_script = dir.display().to_string();
    assert!(options
        .validate_with_files()
        .unwrap_err()
        .message
        .contains("not a regular file"));
    options.vpnc_script.clear();

    options.certificate = dir.display().to_string();
    assert!(options
        .validate_with_files()
        .unwrap_err()
        .message
        .contains("not a regular file"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn root_protected_predicate_requires_root_owner_and_no_group_or_world_write() {
    assert!(root_protected(0, 0o755));
    assert!(root_protected(0, 0o700));
    assert!(root_protected(0, 0o555));
    assert!(!root_protected(0, 0o775));
    assert!(!root_protected(0, 0o757));
    assert!(!root_protected(0, 0o777));
    assert!(!root_protected(1000, 0o755));
}

#[test]
fn vpnc_script_allowlist_accepts_installed_and_etc_vpnc_scripts_only() {
    for allowed in VPNC_SCRIPT_ALLOWLIST {
        assert!(
            vpnc_script_path_allowed(Path::new(allowed)),
            "{allowed} should be allowed"
        );
    }
    assert!(vpnc_script_path_allowed(Path::new("/etc/vpnc/custom.sh")));
    assert!(vpnc_script_path_allowed(Path::new(
        "/etc/vpnc/company-vpnc-script"
    )));

    for rejected in [
        "/bin/sh",
        "/usr/bin/bash",
        "/usr/bin/python3",
        "/usr/local/bin/evil.sh",
        "/etc/vpnc",
        "/etc/vpnc/",
        "/etc/vpnc/sub/script",
        "/etc/vpnc/../vpnc/script",
        "/tmp/vpnc-script",
        "/usr/libexec/gpclient/vpnc-script/extra",
        "etc/vpnc/script",
        "",
    ] {
        assert!(
            !vpnc_script_path_allowed(Path::new(rejected)),
            "{rejected} should be rejected"
        );
    }
}

#[test]
fn validate_with_files_rejects_non_vpnc_scripts_with_the_allowlist_message() {
    let options = ConnectionOptions {
        vpnc_script: "/bin/sh".to_string(),
        ..ConnectionOptions::default()
    };
    let error = options.validate_with_files().unwrap_err();
    assert_eq!(error.field, OptionField::VpncScript);
    assert_eq!(
        error.message,
        "The VPNC script must be a vpnc-script installed by your system or placed in /etc/vpnc/."
    );
}

#[test]
fn unsupported_by_official_lists_active_options() {
    let options = ConnectionOptions {
        hip: true,
        no_dtls: true,
        selected_gateway: "gw.example.com".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.unsupported_by_official(),
        vec!["HIP report", "disable DTLS", "gateway selection"]
    );
}

#[test]
fn unsupported_by_official_lists_new_options_but_not_auth_method() {
    let options = ConnectionOptions {
        disable_ipv6: true,
        no_xmlpost: true,
        local_hostname: "host.example.com".to_string(),
        interface: "tun0".to_string(),
        vpnc_script: "/opt/vpnc.sh".to_string(),
        csc: CscMode::Yes,
        verbose: true,
        browser: AuthBrowser::Firefox,
        fix_openssl: true,
        auth_method: AuthMethod::Password,
        ..ConnectionOptions::default()
    };
    assert_eq!(
        options.unsupported_by_official(),
        vec![
            "disable IPv6",
            "disable XML POST",
            "local hostname",
            "interface name",
            "VPNC script",
            "CSC mode",
            "verbose logging",
            "browser choice",
            "OpenSSL fix",
        ]
    );
    let defaults = ConnectionOptions::default();
    assert!(defaults.unsupported_by_official().is_empty());
}

#[test]
fn remember_gateways_dedupes_by_address_and_fills_names() {
    let mut options = ConnectionOptions::default();
    assert!(options.remember_gateways(&[KnownGateway {
        name: String::new(),
        address: "gw1.example.com".to_string(),
    }]));
    assert!(options.remember_gateways(&[
        KnownGateway {
            name: "US East".to_string(),
            address: "GW1.example.com".to_string(),
        },
        KnownGateway {
            name: "EU".to_string(),
            address: "gw2.example.com".to_string(),
        },
    ]));
    assert!(!options.remember_gateways(&[KnownGateway {
        name: "EU".to_string(),
        address: "gw2.example.com".to_string(),
    }]));
    assert_eq!(options.known_gateways.len(), 2);
    assert_eq!(
        options.known_gateways[0].label(),
        "US East (gw1.example.com)"
    );
    assert_eq!(options.known_gateways[1].label(), "EU (gw2.example.com)");
}
