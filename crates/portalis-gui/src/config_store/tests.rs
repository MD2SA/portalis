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

fn selection(profile: Option<&str>, gateway: &str) -> GatewaySelection {
    GatewaySelection {
        profile: profile.map(str::to_string),
        portal: "vpn.example.com".to_string(),
        mode: ConnectMode::Portal,
        gateway: gateway.to_string(),
    }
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

mod drafts;
mod gateway;
mod no_profile;
mod profiles;
