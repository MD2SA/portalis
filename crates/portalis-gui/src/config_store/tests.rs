use std::sync::Mutex;

use super::*;

// An empty portal is rejected because `Config::connect_target` cannot use it.
fn apply_connection(config: &mut Config, draft: &ConnectionDraft) -> Result<(), String> {
    draft.validate().map_err(|error| error.message)?;
    write_connection(config, draft);
    Ok(())
}

trait StoreExt {
    fn view(&self) -> &ConfigView;
    fn profile_display(&self) -> &str;
    fn connection_is_dirty(&self, draft: &ConnectionDraft) -> bool;
    fn save_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String>;
}

impl StoreExt for ConfigStore {
    fn view(&self) -> &ConfigView {
        &self.view
    }

    fn profile_display(&self) -> &str {
        self.view.profile_display()
    }

    fn connection_is_dirty(&self, draft: &ConnectionDraft) -> bool {
        self.connection() != *draft
    }

    fn save_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        let mut next = self.view.config().clone();
        apply_connection(&mut next, draft)?;
        self.commit(next)
    }
}

trait ViewExt {
    fn profile_display(&self) -> &str;
}

impl ViewExt for ConfigView {
    fn profile_display(&self) -> &str {
        self.profile.as_deref().unwrap_or("No profile")
    }
}

fn profile_config() -> Config {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config
}

fn view(config: Config) -> ConfigView {
    ConfigView::from_owned_config(config, None)
}

fn draft(portal: &str) -> ConnectionDraft {
    ConnectionDraft {
        portal: portal.to_string(),
        username: " alice ".to_string(),
        gateway: " https://gw.example.com/ ".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Windows,
        backend: BackendPreference::Gpclient,
        options: OptionsDraft::default(),
    }
}

#[derive(Default)]
struct MemoryState {
    config: Config,
    notice: Option<String>,
    saves: usize,
    fail_saves: bool,
}

#[derive(Clone, Default)]
struct MemoryBackend(Arc<Mutex<MemoryState>>);

impl MemoryBackend {
    fn new(config: Config, notice: Option<String>) -> Self {
        Self(Arc::new(Mutex::new(MemoryState {
            config,
            notice,
            saves: 0,
            fail_saves: false,
        })))
    }

    fn config(&self) -> Config {
        self.0.lock().unwrap().config.clone()
    }

    fn saves(&self) -> usize {
        self.0.lock().unwrap().saves
    }

    fn set_config(&self, config: Config) {
        self.0.lock().unwrap().config = config;
    }

    fn set_notice(&self, notice: Option<String>) {
        self.0.lock().unwrap().notice = notice;
    }

    fn set_fail_saves(&self, fail: bool) {
        self.0.lock().unwrap().fail_saves = fail;
    }
}

impl ConfigBackend for MemoryBackend {
    fn load(&self) -> (Config, Option<String>) {
        let state = self.0.lock().unwrap();
        (state.config.clone(), state.notice.clone())
    }

    fn save(&self, config: &Config) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        if state.fail_saves {
            return Err("Could not save config: disk is full".to_string());
        }
        state.config = config.clone();
        state.saves += 1;
        Ok(())
    }
}

fn store(config: Config) -> (ConfigStore, MemoryBackend) {
    store_with_notice(config, None)
}

fn store_with_notice(config: Config, notice: Option<String>) -> (ConfigStore, MemoryBackend) {
    let backend = MemoryBackend::new(config, notice);
    let store = ConfigStore::with_backend(Arc::new(backend.clone()));
    (store, backend)
}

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
fn save_manual_as_profile_creates_and_activates_a_profile() {
    let (mut store, backend) = store(Config::default());
    let mut manual = draft("vpn.example.com");
    manual.mode = ConnectMode::Portal;
    manual.options.no_dtls = true;
    store.save_connection(&manual).unwrap();
    assert!(store.is_no_profile());

    store.save_manual_as_profile("office").unwrap();
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "office");
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.portal, "vpn.example.com");
    assert!(profile.options.no_dtls);

    let revision = store.revision();
    assert!(store.save_manual_as_profile("other").is_err());
    assert_eq!(store.revision(), revision);
}

fn selection(profile: Option<&str>, gateway: &str) -> GatewaySelection {
    GatewaySelection {
        profile: profile.map(str::to_string),
        portal: "vpn.example.com".to_string(),
        mode: ConnectMode::Portal,
        gateway: gateway.to_string(),
    }
}

#[test]
fn gateway_switch_needs_a_changed_named_gateway_on_the_same_connection() {
    let before = selection(Some("work"), "gw1.example.com");
    let after = selection(Some("work"), " https://gw2.example.com/ ");
    let switch = |previous: &GatewaySelection, next: &GatewaySelection, live, can| {
        gateway_to_switch_to(previous, next, live, can)
    };

    assert_eq!(
        switch(&before, &after, "gw1.example.com", true),
        Some("gw2.example.com".to_string())
    );
    assert_eq!(
        switch(&selection(Some("work"), ""), &after, "", true),
        Some("gw2.example.com".to_string())
    );

    assert_eq!(switch(&before, &after, "gw1.example.com", false), None);
    assert_eq!(switch(&before, &before, "gw1.example.com", true), None);
    assert_eq!(
        switch(
            &before,
            &selection(Some("work"), "GW1.example.com"),
            "",
            true
        ),
        None
    );
    assert_eq!(
        switch(
            &before,
            &selection(Some("work"), ""),
            "gw1.example.com",
            true
        ),
        None
    );
    assert_eq!(switch(&before, &after, "gw2.example.com", true), None);
    assert_eq!(
        switch(
            &before,
            &selection(Some("home"), "gw2.example.com"),
            "",
            true
        ),
        None
    );
}

#[test]
fn gateway_switch_ignores_portal_and_mode_changes() {
    for profile in [Some("work"), None] {
        let before = selection(profile, "gw1.example.com");
        let mut portal_changed = selection(profile, "gw2.example.com");
        portal_changed.portal = "other.example.com".to_string();
        let mut mode_changed = selection(profile, "gw2.example.com");
        mode_changed.mode = ConnectMode::Gateway;
        let same = selection(profile, "gw2.example.com");

        assert_eq!(
            gateway_to_switch_to(&before, &portal_changed, "", true),
            None
        );
        assert_eq!(gateway_to_switch_to(&before, &mode_changed, "", true), None);
        assert_eq!(
            gateway_to_switch_to(&before, &same, "", true),
            Some("gw2.example.com".to_string())
        );
    }
}

#[test]
fn saving_a_new_selected_gateway_changes_the_store_selection() {
    let (mut store, _) = store(profile_config());
    store.save_connection(&draft("vpn.example.com")).unwrap();
    let before = store.gateway_selection();
    store.save_connection(&draft("vpn.example.com")).unwrap();
    assert_eq!(store.gateway_selection(), before);

    let mut next = draft("vpn.example.com");
    next.options.selected_gateway = "gw2.example.com".to_string();
    store.save_connection(&next).unwrap();

    let after = store.gateway_selection();
    assert_eq!(
        gateway_to_switch_to(&before, &after, "gw1.example.com", true),
        Some("gw2.example.com".to_string())
    );
    assert_eq!(
        gateway_to_switch_to(&before, &after, "gw1.example.com", false),
        None
    );
}

#[test]
fn remember_gateways_writes_only_new_gateways() {
    let (mut store, backend) = store(profile_config());
    let gateways = vec![KnownGateway {
        name: "East".to_string(),
        address: "gw1.example.com".to_string(),
    }];
    assert_eq!(store.remember_gateways(&[]), Ok(false));
    assert_eq!(store.remember_gateways(&gateways), Ok(true));
    assert_eq!(store.remember_gateways(&gateways), Ok(false));
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.known_gateways(), gateways);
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

#[test]
fn select_profile_activates_and_persists_a_saved_profile() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert_eq!(config.active, "other");
    let (mut store, backend) = store(config);

    store.select_profile("work").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "work");
    assert_eq!(backend.saves(), 1);
    let active = backend.config().active_profile().cloned().unwrap();
    assert_eq!(active.portal, "vpn.example.com");
}

#[test]
fn select_profile_rejects_an_unknown_name_without_writing() {
    let (mut store, backend) = store(profile_config());

    let error = store.select_profile("missing").unwrap_err();

    assert!(error.contains("not found"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().active, "work");
}

#[test]
fn select_profile_bumps_the_revision_on_every_successful_switch() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    store.select_profile("work").unwrap();
    assert_eq!(store.revision(), 1);
    store.select_profile("other").unwrap();

    assert_eq!(store.revision(), 2);
    assert_eq!(store.profile_display(), "other");
    assert_eq!(store.connection().portal, "other.example.com");
    assert_eq!(backend.config().active, "other");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn add_profile_normalizes_persists_and_activates_the_new_profile() {
    let (mut store, backend) = store(profile_config());

    store
        .add_profile(" lab ", " https://lab.example.com/ ")
        .unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "lab");
    assert_eq!(store.connection().portal, "lab.example.com");
    assert_eq!(store.connection().backend, BackendPreference::Auto);

    let saved = backend.config();
    assert_eq!(saved.active, "lab");
    assert_eq!(saved.profiles.len(), 2);
    let added = saved.active_profile().unwrap();
    assert_eq!(added.name, "lab");
    assert_eq!(added.portal, "lab.example.com");
    assert_eq!(added.mode, ConnectMode::Portal);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn add_profile_allows_an_empty_portal() {
    let (mut store, backend) = store(profile_config());

    store.add_profile("new", "").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "new");
    assert_eq!(store.connection().portal, "");
    assert_eq!(backend.config().active_profile().unwrap().portal, "");
}

#[test]
fn add_profile_rejects_invalid_names_without_writing() {
    let (mut store, backend) = store(profile_config());

    for name in ["", "   "] {
        let error = store.add_profile(name, "vpn.example.com").unwrap_err();
        assert!(error.contains("Server name cannot be empty"), "{error}");
    }

    let error = store.add_profile(" work ", "vpn.example.com").unwrap_err();
    assert!(error.contains("already exists"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 1);
}

#[test]
fn rename_profile_updates_the_active_name_and_persists_it() {
    let (mut store, backend) = store(profile_config());

    store.rename_profile("work", " office ").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "office");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "office");
    assert_eq!(backend.config().profiles[0].name, "office");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn rename_profile_rejects_invalid_names_without_writing() {
    let (mut store, backend) = store(profile_config());

    let error = store.rename_profile("work", "  ").unwrap_err();
    assert!(error.contains("Server name cannot be empty"), "{error}");

    let error = store.rename_profile("missing", "other").unwrap_err();
    assert!(error.contains("not found"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 1);
}

#[test]
fn rename_profile_rejects_a_duplicate_name_without_writing() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    let error = store.rename_profile("work", "other").unwrap_err();

    assert!(error.contains("already exists"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "other");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
}

#[test]
fn delete_profile_refuses_the_last_profile_without_writing() {
    let (mut store, backend) = store(profile_config());

    let error = store.delete_profile("work").unwrap_err();

    assert_eq!(error, LAST_SERVER_ERROR);
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 1);
}

#[test]
fn delete_profile_removes_a_profile_and_selects_the_first_remaining() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);
    assert_eq!(store.profile_display(), "home");

    store.delete_profile("home").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "work");
    assert_eq!(backend.config().profiles.len(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn delete_profile_rejects_an_unknown_name_without_writing() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    let error = store.delete_profile("missing").unwrap_err();

    assert!(error.contains("not found"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "home");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
}

#[test]
fn failed_profile_writes_keep_the_snapshot_and_revision() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);
    backend.set_fail_saves(true);

    for error in [
        store.add_profile("lab", "lab.example.com").unwrap_err(),
        store.rename_profile("work", "office").unwrap_err(),
        store.delete_profile("home").unwrap_err(),
    ] {
        assert!(error.contains("Could not save config"), "{error}");
    }

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "home");
    assert_eq!(store.connection().portal, "home.example.com");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
    assert_eq!(backend.config().active, "home");
}

#[test]
fn profile_errors_are_presented_as_sentences() {
    assert_eq!(
        profile_error("server name cannot be empty".to_string()),
        "Server name cannot be empty."
    );
    assert_eq!(
        profile_error("server 'work' already exists".to_string()),
        "Server 'work' already exists."
    );
    assert_eq!(
        profile_error("already punctuated.".to_string()),
        "Already punctuated."
    );
}

fn assert_profile_eq(
    actual: &portalis_core::config::Profile,
    expected: &portalis_core::config::Profile,
) {
    assert_eq!(actual.name, expected.name);
    assert_eq!(actual.portal, expected.portal);
    assert_eq!(actual.gateway, expected.gateway);
    assert_eq!(actual.mode, expected.mode);
    assert_eq!(actual.client_os, expected.client_os);
    assert_eq!(actual.username, expected.username);
    assert_eq!(actual.backend, expected.backend);
}

#[test]
fn connection_view_reports_the_ad_hoc_connection_in_no_profile_mode() {
    let mut config = Config::default();
    config.set_portal("manual.example.com".to_string());
    config.set_gateway("manual-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.set_username("alice".to_string());
    config.set_backend("gpclient".to_string());

    let view = view(config);
    let draft = view.connection();

    assert!(view.no_profile);
    assert!(view.profile.is_none());
    assert_eq!(view.profile_display(), "No profile");
    assert_eq!(draft.portal, "manual.example.com");
    assert_eq!(draft.username, "alice");
    assert_eq!(draft.gateway, "manual-gw.example.com");
    assert_eq!(draft.mode, ConnectMode::Gateway);
    assert_eq!(draft.client_os, ClientOs::Windows);
    assert_eq!(draft.backend, BackendPreference::Gpclient);
}

#[test]
fn apply_connection_in_no_profile_mode_updates_manual_without_creating_profiles() {
    let mut config = Config::default();

    apply_connection(&mut config, &draft(" https://vpn.example.com/ ")).unwrap();

    assert!(config.is_no_profile());
    assert!(config.no_profile);
    assert!(config.profiles.is_empty());
    let manual = config.manual.as_ref().expect("manual connection created");
    assert_eq!(manual.portal, "vpn.example.com");
    assert_eq!(manual.gateway, "gw.example.com");
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Windows);
    assert_eq!(manual.backend, "gpclient");
    assert_eq!(config.portal(), "vpn.example.com");
}

#[test]
fn save_home_connection_detaches_from_the_active_profile_and_preserves_it() {
    let mut config = profile_config();
    config.set_gateway("old-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("old-user".to_string());
    config.set_backend("official".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) =
        store_with_notice(config, Some("migrated legacy settings".to_string()));

    let edit = ConnectionDraft {
        portal: " https://new.example.com/ ".to_string(),
        username: " new-user ".to_string(),
        gateway: " https://new-gw.example.com/ ".to_string(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Auto,
        options: Default::default(),
    };
    store.save_home_connection(&edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    assert!(store.view().no_profile);
    assert!(store.view().profile.is_none());
    assert_eq!(store.notice(), Some("migrated legacy settings"));
    let connection = store.connection();
    assert_eq!(connection.portal, "new.example.com");
    assert_eq!(connection.gateway, "new-gw.example.com");
    assert_eq!(connection.username, "new-user");
    assert_eq!(connection.mode, ConnectMode::Portal);
    assert_eq!(connection.client_os, ClientOs::Linux);
    assert_eq!(connection.backend, BackendPreference::Auto);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.is_no_profile());
    assert!(saved.active_profile().is_none());
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "new.example.com");
    assert_eq!(manual.gateway, "new-gw.example.com");
    assert_eq!(manual.username, "new-user");
    assert_eq!(manual.mode, ConnectMode::Portal);
    assert_eq!(manual.client_os, ClientOs::Linux);
    assert_eq!(manual.backend, "auto");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn subsequent_home_edits_update_manual_without_touching_saved_profiles() {
    let (mut store, backend) = store(profile_config());
    let profile_before = backend.config().profiles[0].clone();

    store
        .save_home_connection(&draft("first.example.com"))
        .unwrap();
    let mut second = ConnectionDraft {
        portal: " second.example.com ".to_string(),
        username: " bob ".to_string(),
        gateway: String::new(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Mac,
        backend: BackendPreference::Official,
        options: Default::default(),
    };
    store.save_home_connection(&second).unwrap();

    second.portal = "second.example.com".to_string();
    second.username = "bob".to_string();
    assert_eq!(store.revision(), 2);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    assert_eq!(store.connection(), second);

    let saved = backend.config();
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert!(saved.no_profile);
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "second.example.com");
    assert_eq!(manual.username, "bob");
    assert_eq!(manual.gateway, "");
    assert_eq!(manual.mode, ConnectMode::Portal);
    assert_eq!(manual.client_os, ClientOs::Mac);
    assert_eq!(manual.backend, "official");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn select_no_profile_seeds_manual_only_when_absent_and_is_idempotent() {
    let mut config = profile_config();
    config.set_gateway("gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("old-user".to_string());
    config.set_backend("gpclient".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    store.select_no_profile().unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let connection = store.connection();
    assert_eq!(connection.portal, "vpn.example.com");
    assert_eq!(connection.gateway, "gw.example.com");
    assert_eq!(connection.username, "old-user");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Mac);
    assert_eq!(connection.backend, BackendPreference::Gpclient);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.active_profile().is_none());
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert_eq!(saved.manual, Some(ManualConnection::from(&profile_before)));

    store.select_no_profile().unwrap();
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn select_no_profile_preserves_existing_manual_values() {
    let mut config = profile_config();
    let profile_before = config.profiles[0].clone();
    let custom = ManualConnection {
        portal: "manual.example.com".to_string(),
        gateway: "manual-gw.example.com".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Windows,
        username: "manual-user".to_string(),
        backend: "gpclient".to_string(),
        ..ManualConnection::default()
    };
    config.manual = Some(custom.clone());
    let (mut store, backend) = store(config);

    store.select_no_profile().unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    let connection = store.connection();
    assert_eq!(connection.portal, "manual.example.com");
    assert_eq!(connection.gateway, "manual-gw.example.com");
    assert_eq!(connection.username, "manual-user");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Windows);
    assert_eq!(connection.backend, BackendPreference::Gpclient);
    let saved = backend.config();
    assert_eq!(saved.manual, Some(custom));
    assert_profile_eq(&saved.profiles[0], &profile_before);
}

#[test]
fn selecting_a_saved_profile_restores_it_and_no_profile_restores_manual() {
    let mut config = profile_config();
    config.set_gateway("work-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("work-user".to_string());
    config.set_backend("official".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    let edit = ConnectionDraft {
        portal: "manual.example.com".to_string(),
        username: "manual-user".to_string(),
        gateway: String::new(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Gpclient,
        options: Default::default(),
    };
    store.save_home_connection(&edit).unwrap();
    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());

    store.select_profile("work").unwrap();
    assert_eq!(store.revision(), 2);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    let profile_connection = store.connection();
    assert_eq!(profile_connection.portal, "vpn.example.com");
    assert_eq!(profile_connection.gateway, "work-gw.example.com");
    assert_eq!(profile_connection.username, "work-user");
    assert_eq!(profile_connection.mode, ConnectMode::Gateway);
    assert_eq!(profile_connection.client_os, ClientOs::Mac);
    assert_eq!(profile_connection.backend, BackendPreference::Official);
    let saved = backend.config();
    assert!(!saved.no_profile);
    assert_eq!(saved.active, "work");
    assert_profile_eq(&saved.profiles[0], &profile_before);
    let manual = saved.manual.clone().expect("manual values preserved");
    assert_eq!(manual.portal, "manual.example.com");
    assert_eq!(manual.username, "manual-user");

    store.select_no_profile().unwrap();
    assert_eq!(store.revision(), 3);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let manual_connection = store.connection();
    assert_eq!(manual_connection.portal, "manual.example.com");
    assert_eq!(manual_connection.gateway, "");
    assert_eq!(manual_connection.username, "manual-user");
    assert_eq!(manual_connection.mode, ConnectMode::Portal);
    assert_eq!(manual_connection.client_os, ClientOs::Linux);
    assert_eq!(manual_connection.backend, BackendPreference::Gpclient);
    let saved = backend.config();
    assert!(saved.no_profile);
    assert_eq!(saved.manual, Some(manual));
    assert_profile_eq(&saved.profiles[0], &profile_before);
}

#[test]
fn save_connection_edits_manual_in_no_profile_mode() {
    let (mut store, backend) = store(Config::default());

    store
        .save_connection(&draft(" https://manual.example.com/ "))
        .unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let connection = store.connection();
    assert_eq!(connection.portal, "manual.example.com");
    assert_eq!(connection.gateway, "gw.example.com");
    assert_eq!(connection.username, "alice");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Windows);
    assert_eq!(connection.backend, BackendPreference::Gpclient);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.profiles.is_empty());
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "manual.example.com");
    assert_eq!(manual.gateway, "gw.example.com");
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Windows);
    assert_eq!(manual.backend, "gpclient");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn no_profile_validation_and_failed_saves_leave_state_untouched() {
    let (mut store, backend) = store(Config::default());
    store
        .save_connection(&draft("initial.example.com"))
        .unwrap();
    let connection_before = store.connection();
    let config_before = backend.config();

    let mut invalid_portal = draft("https://");
    invalid_portal.mode = ConnectMode::Portal;
    let error = store.save_connection(&invalid_portal).unwrap_err();
    assert!(error.contains("Portal cannot be empty"), "{error}");
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection(), connection_before);
    assert_eq!(backend.config().manual, config_before.manual);
    assert!(store.is_no_profile());

    backend.set_fail_saves(true);
    let error = store
        .save_connection(&draft("changed.example.com"))
        .unwrap_err();
    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection(), connection_before);
    assert_eq!(backend.config().manual, config_before.manual);
    assert!(store.is_no_profile());
}

#[test]
fn home_connection_validation_and_failed_saves_keep_the_saved_profile() {
    let (mut store, backend) = store(profile_config());
    let config_before = backend.config();

    let mut invalid = draft("https://");
    invalid.gateway = "https://".to_string();
    let error = store.save_home_connection(&invalid).unwrap_err();
    assert!(error.contains("Gateway cannot be empty"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");

    backend.set_fail_saves(true);
    let error = store
        .save_home_connection(&draft("changed.example.com"))
        .unwrap_err();
    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    let config_after = backend.config();
    assert!(!config_after.no_profile);
    assert!(config_after.manual.is_none());
    assert_eq!(config_after.manual, config_before.manual);
    assert_eq!(config_after.profiles.len(), 1);
    assert_profile_eq(&config_after.profiles[0], &config_before.profiles[0]);
}

#[test]
fn failed_select_no_profile_leaves_the_active_profile_untouched() {
    let (mut store, backend) = store(profile_config());
    backend.set_fail_saves(true);

    let error = store.select_no_profile().unwrap_err();

    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert!(!backend.config().no_profile);
    assert!(backend.config().manual.is_none());
}

#[test]
fn no_profile_manual_survives_reloading_from_the_backend() {
    let backend = MemoryBackend::new(Config::default(), None);
    let mut store = ConfigStore::with_backend(Arc::new(backend.clone()));

    store
        .save_home_connection(&draft("manual.example.com"))
        .unwrap();
    let expected = store.connection();

    let reloaded = ConfigStore::with_backend(Arc::new(backend.clone()));
    assert!(reloaded.is_no_profile());
    assert_eq!(reloaded.profile_display(), "No profile");
    assert_eq!(reloaded.connection(), expected);
    assert!(backend.config().no_profile);
    assert!(backend.config().profiles.is_empty());
    assert_eq!(backend.saves(), 1);
}

#[test]
fn set_home_mode_detaches_a_saved_profile_without_validation() {
    let mut config = profile_config();
    config.set_mode(ConnectMode::Portal);
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    store.set_home_mode(ConnectMode::Gateway).unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.connection().mode, ConnectMode::Gateway);
    let saved = backend.config();
    assert!(saved.no_profile);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert_eq!(saved.manual.unwrap().mode, ConnectMode::Gateway);

    let (mut store, backend) = store_with_notice(profile_config(), None);
    store.set_home_mode(ConnectMode::Portal).unwrap();
    assert_eq!(store.revision(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(backend.saves(), 0);
}

#[test]
fn settings_can_save_a_gateway_only_connection_without_a_portal() {
    let (mut store, backend) = store(Config::default());
    let mut draft = ConnectionDraft {
        portal: String::new(),
        username: "alice".to_string(),
        gateway: " https://gw.example.com/ ".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Windows,
        backend: BackendPreference::Gpclient,
        options: Default::default(),
    };

    store.save_connection(&draft).unwrap();
    assert_eq!(store.connection().gateway, "gw.example.com");
    assert_eq!(store.connection().username, "alice");
    assert_eq!(backend.saves(), 1);

    draft.username = "bob".to_string();
    store.save_connection(&draft).unwrap();
    assert_eq!(store.connection().username, "bob");
    assert_eq!(store.connection().gateway, "gw.example.com");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn fresh_gateway_connection_can_switch_mode_and_enter_gateway_only_address() {
    let (mut store, backend) = store(Config::default());

    store.set_home_mode(ConnectMode::Gateway).unwrap();
    assert!(store.is_no_profile());
    assert_eq!(store.connection().mode, ConnectMode::Gateway);
    assert!(store.connection().portal.is_empty());

    let mut entry = store.connection();
    entry.gateway = " https://gw.example.com/ ".to_string();
    store.save_home_connection(&entry).unwrap();

    assert_eq!(store.connection().gateway, "gw.example.com");
    assert!(store.connection().portal.is_empty());
    assert_eq!(backend.config().manual.unwrap().gateway, "gw.example.com");
}

#[test]
fn reload_replaces_the_snapshot_and_bumps_the_revision() {
    let (mut store, backend) = store(profile_config());
    let mut external = profile_config();
    external.set_portal("new.example.com".to_string());
    external.set_backend("gpclient".to_string());
    backend.set_config(external);
    backend.set_notice(Some("reloaded from disk".to_string()));

    store.reload();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.connection().portal, "new.example.com");
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(store.notice(), Some("reloaded from disk"));

    backend.set_notice(None);
    store.reload();

    assert_eq!(store.revision(), 2);
    assert_eq!(store.notice(), None);
}

#[test]
fn save_connection_for_a_non_active_profile_leaves_the_active_one_untouched() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert!(config.select_profile("work"));
    let (mut store, backend) = store(config);
    let active_before = store.connection();
    let mut edit = store.connection_for("other").unwrap();
    edit.portal = " https://edited.example.com/ ".to_string();
    edit.username = " bob ".to_string();
    edit.gateway = "gw2.example.com".to_string();
    edit.mode = ConnectMode::Gateway;
    edit.backend = BackendPreference::Gpclient;

    store.save_connection_for("other", &edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection(), active_before);
    let saved = backend.config();
    let work = saved
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap();
    assert_eq!(work.portal, "vpn.example.com");
    assert_eq!(work.username, "");
    assert_eq!(work.mode, ConnectMode::Portal);
    let other = saved
        .profiles
        .iter()
        .find(|profile| profile.name == "other")
        .unwrap();
    assert_eq!(other.portal, "edited.example.com");
    assert_eq!(other.username, "bob");
    assert_eq!(other.gateway, "gw2.example.com");
    assert_eq!(other.mode, ConnectMode::Gateway);
    assert_eq!(other.backend, "gpclient");
    let reloaded = store.connection_for("other").unwrap();
    assert_eq!(reloaded.portal, "edited.example.com");
    assert_eq!(reloaded.username, "bob");
}

#[test]
fn save_connection_for_the_active_profile_updates_the_connection_view() {
    let (mut store, backend) = store(profile_config());
    let mut edit = store.connection_for("work").unwrap();
    edit.portal = "new.example.com".to_string();
    edit.username = "alice".to_string();

    store.save_connection_for("work", &edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection().portal, "new.example.com");
    assert_eq!(store.connection().username, "alice");
    assert_eq!(store.profile_display(), "work");
    let saved = backend.config();
    let work = saved.active_profile().unwrap();
    assert_eq!(work.portal, "new.example.com");
    assert_eq!(work.username, "alice");
}

#[test]
fn save_connection_for_rejects_unknown_profiles_and_invalid_drafts_without_writing() {
    let (mut store, backend) = store(profile_config());
    let valid = store.connection_for("work").unwrap();

    let error = store.save_connection_for("missing", &valid).unwrap_err();
    assert!(error.contains("not found"), "{error}");

    let mut invalid = valid;
    invalid.portal = "https://".to_string();
    invalid.mode = ConnectMode::Portal;
    let error = store.save_connection_for("work", &invalid).unwrap_err();
    assert!(error.contains("Portal cannot be empty"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert_eq!(store.connection().portal, "vpn.example.com");
}

#[test]
fn add_organisation_profile_stores_gateway_and_portal_settings() {
    let by_address = |address: &str| {
        portalis_core::organisations::all()
            .iter()
            .find(|organisation| organisation.address == address)
            .unwrap()
            .clone()
    };

    let (mut store, backend) = store(Config::default());
    let iscte = by_address("vpn.iscte-iul.pt");
    store.add_organisation_profile(&iscte.name, &iscte).unwrap();
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert_eq!(profile.gateway, "vpn.iscte-iul.pt");
    assert_eq!(profile.portal, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Sso);
    assert_eq!(store.connection().gateway, "vpn.iscte-iul.pt");
    assert_eq!(store.connection().mode, ConnectMode::Gateway);

    let uab = by_address("vpn.uab.pt");
    store.add_organisation_profile(&uab.name, &uab).unwrap();
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.mode, ConnectMode::Portal);
    assert_eq!(profile.portal, "vpn.uab.pt");
    assert_eq!(profile.gateway, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Password);
    assert_eq!(store.connection().portal, "vpn.uab.pt");
    assert_eq!(store.connection().mode, ConnectMode::Portal);

    let error = store.add_organisation_profile(&uab.name, &uab).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
}

#[test]
fn set_home_backend_updates_the_active_profile_without_detaching_or_connecting() {
    let mut config = profile_config();
    config.set_backend("official".to_string());
    let (mut store, backend) = store(config);

    store.set_home_backend(BackendPreference::Gpclient).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(store.config().active_profile().unwrap().backend, "gpclient");
    assert!(!store.is_no_profile());

    store.set_home_backend(BackendPreference::Gpclient).unwrap();
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn set_home_backend_updates_the_manual_connection_in_no_profile_mode() {
    let (mut store, backend) = store(Config::default());
    assert!(store.is_no_profile());

    store.set_home_backend(BackendPreference::Gpclient).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(backend.config().manual.unwrap().backend, "gpclient");
}
