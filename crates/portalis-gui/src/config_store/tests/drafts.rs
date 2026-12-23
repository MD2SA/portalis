use super::*;

#[test]
fn save_session_persists_only_real_changes() {
    let (mut store, backend) = store(profile_config());
    store.save_session(SessionSettings::default()).unwrap();
    assert_eq!(backend.saves(), 0);
    assert_eq!(store.revision(), 0);

    let enabled = SessionSettings {
        auto_reconnect: true,
        reconnect_on_network_change: true,
    };
    store.save_session(enabled).unwrap();
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.revision(), 1);
    assert_eq!(store.config().session, enabled);
    assert_eq!(backend.config().session, enabled);

    backend.set_fail_saves(true);
    assert!(store.save_session(SessionSettings::default()).is_err());
    assert_eq!(store.config().session, enabled);
    assert_eq!(store.revision(), 1);
}

#[test]
fn connection_view_reports_the_active_profile() {
    let mut config = profile_config();
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_backend("gpclient".to_string());
    config.set_username("alice".to_string());

    let view = view(config);
    let draft = view.connection();

    assert_eq!(view.profile_display(), "work");
    assert_eq!(draft.portal, "vpn.example.com");
    assert_eq!(draft.username, "alice");
    assert_eq!(draft.gateway, "");
    assert_eq!(draft.mode, ConnectMode::Gateway);
    assert_eq!(draft.client_os, ClientOs::Mac);
    assert_eq!(draft.backend, BackendPreference::Gpclient);
}

#[test]
fn apply_connection_normalizes_and_updates_only_the_active_profile() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert!(config.select_profile("work"));

    apply_connection(&mut config, &draft(" https://vpn.example.com/ ")).unwrap();

    let work = config.active_profile().unwrap();
    assert_eq!(work.portal, "vpn.example.com");
    assert_eq!(work.username, "alice");
    assert_eq!(work.gateway, "gw.example.com");
    assert_eq!(work.mode, ConnectMode::Gateway);
    assert_eq!(work.client_os, ClientOs::Windows);
    assert_eq!(work.backend, "gpclient");

    let other = config
        .profiles
        .iter()
        .find(|profile| profile.name == "other")
        .unwrap();
    assert_eq!(other.portal, "other.example.com");
    assert_eq!(other.mode, ConnectMode::Portal);
    assert_eq!(other.backend, "auto");
}

#[test]
fn apply_connection_rejects_an_empty_portal_without_writing() {
    let mut config = profile_config();

    for portal in ["", "   ", "https://", "http:///"] {
        let mut draft = draft(portal);
        draft.mode = ConnectMode::Portal;
        let error = apply_connection(&mut config, &draft).unwrap_err();
        assert!(error.contains("Portal cannot be empty"), "{error}");
        assert_eq!(config.portal(), "vpn.example.com");
        assert_eq!(config.gateway(), "");
        assert_eq!(config.mode(), ConnectMode::Portal);
    }
}

#[test]
fn validate_reports_the_offending_field() {
    let mut portal_empty = draft("https://");
    portal_empty.mode = ConnectMode::Portal;
    let error = portal_empty.validate().unwrap_err();
    assert_eq!(error.field, ConnectionField::Portal);
    assert!(error.message.contains("Portal cannot be empty"));

    let mut gateway_empty = draft("https://");
    gateway_empty.gateway = "https://".to_string();
    let error = gateway_empty.validate().unwrap_err();
    assert_eq!(error.field, ConnectionField::Gateway);
    assert!(error.message.contains("Gateway cannot be empty"));

    draft("vpn.example.com").validate().unwrap();

    let mut gateway_only = draft("");
    gateway_only.mode = ConnectMode::Gateway;
    gateway_only.gateway = "gw.example.com".to_string();
    gateway_only.validate().unwrap();
}

#[test]
fn apply_connection_allows_an_empty_gateway() {
    let mut config = profile_config();
    let mut draft = draft("vpn.example.com");
    draft.gateway = " https:// ".to_string();

    apply_connection(&mut config, &draft).unwrap();

    assert_eq!(config.portal(), "vpn.example.com");
    assert_eq!(config.gateway(), "");
    assert_eq!(config.effective_gateway(None), "vpn.example.com");
}

#[test]
fn save_persists_the_draft_and_bumps_the_revision() {
    let (mut store, backend) = store_with_notice(
        profile_config(),
        Some("migrated legacy settings".to_string()),
    );

    store
        .save_connection(&draft(" https://vpn.example.com/ "))
        .unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(store.connection().username, "alice");
    assert_eq!(store.connection().gateway, "gw.example.com");
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(store.notice(), Some("migrated legacy settings"));

    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.portal, "vpn.example.com");
    assert_eq!(profile.gateway, "gw.example.com");
    assert_eq!(profile.username, "alice");
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert_eq!(profile.client_os, ClientOs::Windows);
    assert_eq!(profile.backend, "gpclient");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn profile_options_save_through_the_draft_and_keep_known_gateways() {
    let mut config = profile_config();
    let gateway = KnownGateway {
        name: "East".to_string(),
        address: "gw1.example.com".to_string(),
    };
    config.remember_gateways(std::slice::from_ref(&gateway));
    let (mut store, backend) = store(config);

    let mut next = draft("vpn.example.com");
    next.options = OptionsDraft {
        hip: true,
        ignore_tls_errors: true,
        client_version: " 6.2.4-49 ".to_string(),
        mtu: "1400".to_string(),
        dpd_interval: "".to_string(),
        reconnect_timeout: "60".to_string(),
        no_dtls: true,
        extra_args: " --hidpi   -q ".to_string(),
        selected_gateway: "gw1.example.com".to_string(),
        ..OptionsDraft::default()
    };
    store.save_connection(&next).unwrap();

    let saved = backend.config().options();
    assert!(saved.hip && saved.ignore_tls_errors && saved.no_dtls);
    assert_eq!(saved.client_version, "6.2.4-49");
    assert_eq!(saved.mtu, Some(1400));
    assert_eq!(saved.dpd_interval, None);
    assert_eq!(saved.reconnect_timeout, Some(60));
    assert_eq!(saved.extra_args, vec!["--hidpi", "-q"]);
    assert_eq!(saved.selected_gateway, "gw1.example.com");
    assert_eq!(saved.known_gateways, vec![gateway]);

    let reloaded = store.connection();
    assert_eq!(reloaded.options.extra_args, "--hidpi -q");
    assert_eq!(reloaded.options.mtu, "1400");
    assert!(!store.connection_is_dirty(&reloaded));
}

#[test]
fn new_connection_options_save_through_the_store_and_reload() {
    let (mut store, backend) = store(profile_config());
    let mut next = draft("vpn.example.com");
    next.options = OptionsDraft {
        disable_ipv6: true,
        no_xmlpost: true,
        local_hostname: " host.example.com ".to_string(),
        interface: " tun9 ".to_string(),
        vpnc_script: " /opt/vpnc.sh ".to_string(),
        csc: CscMode::Yes,
        verbose: true,
        browser: AuthBrowser::Firefox,
        fix_openssl: true,
        auth_method: AuthMethod::Password,
        ..OptionsDraft::default()
    };
    store.save_connection(&next).unwrap();

    let saved = backend.config().options();
    assert!(saved.disable_ipv6);
    assert!(saved.no_xmlpost);
    assert_eq!(saved.local_hostname, "host.example.com");
    assert_eq!(saved.interface, "tun9");
    assert_eq!(saved.vpnc_script, "/opt/vpnc.sh");
    assert_eq!(saved.csc, CscMode::Yes);
    assert!(saved.verbose);
    assert_eq!(saved.browser, AuthBrowser::Firefox);
    assert!(saved.fix_openssl);
    assert_eq!(saved.auth_method, AuthMethod::Password);

    let reloaded = ConfigStore::with_backend(Arc::new(backend.clone()));
    let persisted = reloaded.config().options();
    assert_eq!(persisted, saved);
    let draft = reloaded.connection();
    assert!(draft.options.disable_ipv6);
    assert!(draft.options.no_xmlpost);
    assert_eq!(draft.options.local_hostname, "host.example.com");
    assert_eq!(draft.options.interface, "tun9");
    assert_eq!(draft.options.vpnc_script, "/opt/vpnc.sh");
    assert_eq!(draft.options.csc, CscMode::Yes);
    assert!(draft.options.verbose);
    assert_eq!(draft.options.browser, AuthBrowser::Firefox);
    assert!(draft.options.fix_openssl);
    assert_eq!(draft.options.auth_method, AuthMethod::Password);
}

#[test]
fn invalid_options_are_rejected_with_their_field_and_nothing_is_written() {
    let (mut store, backend) = store(profile_config());
    for (options, field) in [
        (
            OptionsDraft {
                mtu: "big".to_string(),
                ..OptionsDraft::default()
            },
            OptionField::Mtu,
        ),
        (
            OptionsDraft {
                reconnect_timeout: "0".to_string(),
                ..OptionsDraft::default()
            },
            OptionField::ReconnectTimeout,
        ),
        (
            OptionsDraft {
                extra_args: "--no-dtls evil.example".to_string(),
                ..OptionsDraft::default()
            },
            OptionField::ExtraArgs,
        ),
        (
            OptionsDraft {
                certificate: "cert.pem".to_string(),
                ..OptionsDraft::default()
            },
            OptionField::Certificate,
        ),
    ] {
        let mut next = draft("vpn.example.com");
        next.options = options;
        let error = next.validate().unwrap_err();
        assert_eq!(error.field, ConnectionField::Option(field));
        assert!(store.save_connection(&next).is_err());
    }
    assert_eq!(backend.saves(), 0);
    assert_eq!(store.revision(), 0);

    let mut next = draft("vpn.example.com");
    next.options.certificate = "/nonexistent/portalis/cert.pem".to_string();
    assert!(next.validate().is_ok());
    assert_eq!(
        next.validate_with_files().unwrap_err().field,
        ConnectionField::Option(OptionField::Certificate)
    );
}

#[test]
fn invalid_save_keeps_the_snapshot_and_revision() {
    let (mut store, backend) = store(profile_config());
    let mut invalid = draft("https://");
    invalid.mode = ConnectMode::Portal;

    let error = store.save_connection(&invalid).unwrap_err();

    assert!(error.contains("Portal cannot be empty"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().backend, BackendPreference::Auto);
    assert_eq!(backend.saves(), 0);
}

#[test]
fn dirty_state_tracks_the_saved_connection_fields() {
    let (mut store, _backend) = store(profile_config());
    let saved = store.connection();
    assert!(!store.connection_is_dirty(&saved));

    let mut edited = saved.clone();
    edited.portal = "other.example.com".to_string();
    assert!(store.connection_is_dirty(&edited));

    let mut mode_only = saved.clone();
    mode_only.mode = ConnectMode::Gateway;
    assert!(store.connection_is_dirty(&mode_only));

    store.save_connection(&edited).unwrap();
    let normalized = store.connection();
    assert!(!store.connection_is_dirty(&normalized));
    assert!(!store.connection_is_dirty(&edited));
}
