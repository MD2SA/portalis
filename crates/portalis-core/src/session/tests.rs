use super::*;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

#[test]
fn parses_gpclient_session_info_with_user_expires() {
    let log = lines(
        "[2026-12-15T15:19:31Z INFO  openconnect::vpn] Connected to VPN, pipe_fd: 12\n\
         [2026-12-15T15:19:31Z INFO  gpclient::connect::gateway] VPN session info: lifetime_secs=2591999 (29days 23h 59m 59s), user_expires=1799939970 (2027-01-14 15:19:30, in 29days 23h 59m 59s), lifetime_warning_prior=1800 (30m), allow_extend_session=false",
    );
    let info = parse_gpclient_session_info(&log).expect("session info");
    assert_eq!(
        info.expires_at,
        UNIX_EPOCH + Duration::from_secs(1_799_939_970)
    );
    assert_eq!(info.lifetime, Some(Duration::from_secs(2_591_999)));
    assert_eq!(info.warning_prior, Some(Duration::from_secs(1800)));
    assert!(!info.gateway_allows_extension);
}

#[test]
fn falls_back_to_log_timestamp_plus_lifetime() {
    let log = lines(
        "[2026-12-15T15:19:31Z INFO  gpclient] VPN session info: lifetime_secs=3600, allow_extend_session=true",
    );
    let info = parse_gpclient_session_info(&log).expect("session info");
    // 2026-12-15T15:19:31Z == 1797347971.
    assert_eq!(
        info.expires_at,
        UNIX_EPOCH + Duration::from_secs(1_797_347_971 + 3600)
    );
    assert!(info.gateway_allows_extension);
}

#[test]
fn missing_or_malformed_session_info_is_none() {
    assert!(parse_gpclient_session_info(&lines("no session here")).is_none());
    assert!(parse_gpclient_session_info(&lines("VPN session info: nothing")).is_none());
}

#[test]
fn parses_attempted_gateways_without_duplicates() {
    let log = lines(
        "x Auto-gateway: attempting gateway VPN ISCTE-IUL (vpn.iscte-iul.pt)\n\
         x Auto-gateway: attempting gateway Backup (gw2.example.com)\n\
         x Auto-gateway: attempting gateway VPN ISCTE-IUL (vpn.iscte-iul.pt)\n\
         x Auto-gateway: attempting gateway bare.example.com",
    );
    assert_eq!(
        parse_gpclient_gateways(&log),
        vec![
            GatewayInfo {
                name: "VPN ISCTE-IUL".to_string(),
                host: "vpn.iscte-iul.pt".to_string()
            },
            GatewayInfo {
                name: "Backup".to_string(),
                host: "gw2.example.com".to_string()
            },
            GatewayInfo {
                name: "bare.example.com".to_string(),
                host: "bare.example.com".to_string()
            },
        ]
    );
}

#[test]
fn expiry_warning_thresholds_and_backoff_schedule() {
    assert_eq!(ExpiryWarning::for_remaining(Duration::from_secs(601)), None);
    assert_eq!(
        ExpiryWarning::for_remaining(Duration::from_secs(600)),
        Some(ExpiryWarning::TenMinutes)
    );
    assert_eq!(
        ExpiryWarning::for_remaining(Duration::from_secs(120)),
        Some(ExpiryWarning::TwoMinutes)
    );
    assert!(ExpiryWarning::TwoMinutes > ExpiryWarning::TenMinutes);

    assert_eq!(reconnect_delay(0), None);
    assert_eq!(reconnect_delay(1), Some(Duration::from_secs(5)));
    assert_eq!(reconnect_delay(5), Some(Duration::from_secs(60)));
    assert_eq!(reconnect_delay(MAX_RECONNECT_ATTEMPTS + 1), None);
}

#[test]
fn formats_remaining_time_compactly() {
    assert_eq!(
        format_remaining(Duration::from_secs(2 * 86_400 + 4 * 3_600)),
        "2d 4h"
    );
    assert_eq!(
        format_remaining(Duration::from_secs(3 * 3_600 + 12 * 60)),
        "3h 12m"
    );
    assert_eq!(format_remaining(Duration::from_secs(9 * 60 + 5)), "9m");
    assert_eq!(format_remaining(Duration::from_secs(42)), "42s");
}

#[test]
fn clearing_removes_dirs_files_and_symlinks_without_following() {
    let base = std::env::temp_dir().join(format!(
        "portalis-clear-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let data = base.join("com.yuezk.gpauth");
    fs::create_dir_all(data.join("storage")).unwrap();
    fs::write(data.join("cookies"), "secret").unwrap();
    let outside = base.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    let link = base.join("cookie.json");
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    let report = clear_credential_locations(&[
        CredentialLocation {
            path: data.clone(),
            description: "gpauth",
        },
        CredentialLocation {
            path: link.clone(),
            description: "link",
        },
        CredentialLocation {
            path: base.join("missing"),
            description: "missing",
        },
        CredentialLocation {
            path: PathBuf::from("relative"),
            description: "relative",
        },
    ]);

    assert_eq!(report.removed, vec![data.clone(), link.clone()]);
    assert_eq!(report.failed.len(), 1);
    assert!(!data.exists());
    assert!(fs::symlink_metadata(&link).is_err());
    assert!(outside.join("keep").exists(), "symlink target must survive");
    assert!(report.summary().contains("removed 2"));
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn settings_default_off_and_round_trip() {
    let settings = SessionSettings::default();
    assert!(settings.is_default());
    let text = toml::to_string(&SessionSettings {
        auto_reconnect: true,
        reconnect_on_network_change: false,
    })
    .unwrap();
    let parsed: SessionSettings = toml::from_str(&text).unwrap();
    assert!(parsed.auto_reconnect);
    assert!(!parsed.reconnect_on_network_change);
}
