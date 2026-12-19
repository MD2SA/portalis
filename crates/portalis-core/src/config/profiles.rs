use super::*;

impl Config {
    pub fn active_profile(&self) -> Option<&Profile> {
        if self.no_profile {
            return None;
        }
        self.profiles
            .iter()
            .find(|profile| profile.name == self.active)
    }

    pub fn is_no_profile(&self) -> bool {
        self.no_profile || self.active_profile().is_none()
    }

    fn manual_mut(&mut self) -> &mut ManualConnection {
        self.no_profile = true;
        self.manual.get_or_insert_with(ManualConnection::default)
    }

    pub fn ensure_profile(&mut self) -> &mut Profile {
        self.no_profile = false;
        if self.active_profile().is_none() {
            if self.profiles.is_empty() {
                self.profiles.push(Profile::new("default"));
                self.active = "default".to_string();
            } else {
                self.active = self.profiles[0].name.clone();
            }
        }
        let active = self.active.clone();
        self.profiles
            .iter_mut()
            .find(|profile| profile.name == active)
            .expect("active profile must exist")
    }

    pub fn portal(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.portal.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.portal.as_str())
                .unwrap_or("")
        }
    }

    pub fn username(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.username.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.username.as_str())
                .unwrap_or("")
        }
    }

    pub fn backend(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.backend.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.backend.as_str())
                .filter(|backend| !backend.is_empty())
                .unwrap_or("auto")
        }
    }

    pub fn mode(&self) -> ConnectMode {
        if let Some(profile) = self.active_profile() {
            profile.mode
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.mode)
                .unwrap_or_default()
        }
    }

    pub fn gateway(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.gateway.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.gateway.as_str())
                .unwrap_or("")
        }
    }

    pub fn client_os(&self) -> ClientOs {
        if let Some(profile) = self.active_profile() {
            profile.client_os
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.client_os)
                .unwrap_or_default()
        }
    }

    pub fn options(&self) -> ConnectionOptions {
        if let Some(profile) = self.active_profile() {
            profile.options.clone()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.options.clone())
                .unwrap_or_default()
        }
    }

    pub fn set_options(&mut self, options: ConnectionOptions) {
        if self.is_no_profile() {
            self.manual_mut().options = options;
        } else {
            self.ensure_profile().options = options;
        }
    }

    pub fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> bool {
        let mut options = self.options();
        if !options.remember_gateways(gateways) {
            return false;
        }
        self.set_options(options);
        true
    }

    pub fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        let manual = self.manual.clone().unwrap_or_default();
        self.add_profile(name.to_string(), String::new())?;
        let profile = self.ensure_profile();
        manual.apply_to(profile);
        Ok(())
    }

    pub fn suggested_profile_name(&self) -> String {
        let host = self
            .manual
            .as_ref()
            .map(|manual| {
                let gateway = normalize_server(&manual.gateway);
                if manual.mode == ConnectMode::Gateway && !gateway.is_empty() {
                    gateway
                } else {
                    normalize_server(&manual.portal)
                }
            })
            .unwrap_or_default();
        if host.is_empty() {
            return self.unique_profile_name();
        }
        let taken = |name: &str| self.profiles.iter().any(|profile| profile.name == name);
        if !taken(&host) {
            return host;
        }
        (2..)
            .map(|index| format!("{host}-{index}"))
            .find(|name| !taken(name))
            .expect("an unused suffix exists")
    }

    // An empty gateway means the portal host (single-host deployments).
    pub fn effective_gateway(&self, override_gateway: Option<&str>) -> String {
        if let Some(host) = override_gateway {
            let host = normalize_server(host);
            if !host.is_empty() {
                return host;
            }
        }
        let gateway = normalize_server(self.gateway());
        if !gateway.is_empty() {
            return gateway;
        }
        normalize_server(self.portal())
    }

    pub fn connect_target(
        &self,
        mode: ConnectMode,
        gateway_override: Option<&str>,
    ) -> Result<ConnectTarget, String> {
        let host = match mode {
            ConnectMode::Portal => normalize_server(self.portal()),
            ConnectMode::Gateway => self.effective_gateway(gateway_override),
        };
        if host.is_empty() {
            return Err(match mode {
                ConnectMode::Portal => "Portal is empty. Set it in Settings.".to_string(),
                ConnectMode::Gateway => "Gateway is empty. Set it in Settings.".to_string(),
            });
        }
        let options = self.options();
        options
            .validate()
            .map_err(|error| format!("invalid connection option: {error}"))?;
        Ok(ConnectTarget {
            mode,
            host,
            username: self.username().to_string(),
            client_os: self.client_os(),
            options,
        })
    }

    pub fn set_portal(&mut self, portal: String) {
        if self.is_no_profile() {
            self.manual_mut().portal = portal;
        } else {
            self.ensure_profile().portal = portal;
        }
    }

    pub fn set_gateway(&mut self, gateway: String) {
        if self.is_no_profile() {
            self.manual_mut().gateway = gateway;
        } else {
            self.ensure_profile().gateway = gateway;
        }
    }

    pub fn set_mode(&mut self, mode: ConnectMode) {
        if self.is_no_profile() {
            self.manual_mut().mode = mode;
        } else {
            self.ensure_profile().mode = mode;
        }
    }

    pub fn set_client_os(&mut self, client_os: ClientOs) {
        if self.is_no_profile() {
            self.manual_mut().client_os = client_os;
        } else {
            self.ensure_profile().client_os = client_os;
        }
    }

    pub fn set_username(&mut self, username: String) {
        if self.is_no_profile() {
            self.manual_mut().username = username;
        } else {
            self.ensure_profile().username = username;
        }
    }

    pub fn set_backend(&mut self, backend: String) {
        if self.is_no_profile() {
            self.manual_mut().backend = backend;
        } else {
            self.ensure_profile().backend = backend;
        }
    }

    pub fn select_profile(&mut self, name: &str) -> bool {
        if self.profiles.iter().any(|profile| profile.name == name) {
            self.no_profile = false;
            self.active = name.to_string();
            true
        } else {
            false
        }
    }

    pub fn unique_profile_name(&self) -> String {
        let mut index = 1;
        loop {
            let name = format!("server-{index}");
            if !self.profiles.iter().any(|profile| profile.name == name) {
                return name;
            }
            index += 1;
        }
    }

    pub fn add_profile(&mut self, name: String, portal: String) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("server name cannot be empty".to_string());
        }
        if self.profiles.iter().any(|profile| profile.name == name) {
            return Err(format!("server '{name}' already exists"));
        }
        self.profiles.push(Profile {
            name: name.clone(),
            portal,
            gateway: String::new(),
            mode: ConnectMode::default(),
            client_os: ClientOs::default(),
            username: String::new(),
            backend: default_backend(),
            options: ConnectionOptions::default(),
        });
        self.active = name;
        self.no_profile = false;
        Ok(())
    }

    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("server name cannot be empty".to_string());
        }
        if new != old && self.profiles.iter().any(|profile| profile.name == new) {
            return Err(format!("server '{new}' already exists"));
        }
        let Some(profile) = self.profiles.iter_mut().find(|profile| profile.name == old) else {
            return Err(format!("server '{old}' not found"));
        };
        profile.name = new.to_string();
        if self.active == old {
            self.active = new.to_string();
        }
        Ok(())
    }

    pub fn delete_profile(&mut self, name: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|profile| profile.name != name);
        if self.profiles.len() == before {
            return false;
        }
        if self.active == name {
            self.active = self
                .profiles
                .first()
                .map(|profile| profile.name.clone())
                .unwrap_or_default();
        }
        true
    }
}
