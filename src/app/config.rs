use super::{normalize_portal, App, Field, Modal, NoticeKind, Page};

impl App {
    pub(super) fn save_config(&mut self) -> bool {
        match self.cfg.save() {
            Ok(()) => true,
            Err(error) => {
                self.push_log(format!("could not save config: {error}"));
                self.error = Some(format!("could not save config: {error}"));
                self.set_notice_kind("Config not saved; see logs", NoticeKind::Error);
                false
            }
        }
    }

    pub(super) fn begin_edit(&mut self, field: Field) {
        self.page = Page::Config;
        self.config_index = match field {
            Field::Portal => 0,
            Field::Gateway => 3,
            Field::Username => 1,
        };
        self.modal = Modal::Edit(field);
        self.input = match field {
            Field::Portal => self.cfg.portal().to_string(),
            Field::Gateway if self.options.gateway.is_some() => self.effective_gateway(),
            Field::Gateway => self.cfg.gateway().to_string(),
            Field::Username => self.cfg.username().to_string(),
        };
    }

    pub(super) fn commit_edit(&mut self) {
        let field = match &self.modal {
            Modal::Edit(field) => *field,
            _ => return,
        };
        let mut value = self.input.trim().to_string();
        if matches!(field, Field::Portal | Field::Gateway) {
            value = normalize_portal(&value);
        }
        if field == Field::Portal && value.is_empty() {
            self.error = Some("Portal cannot be empty".to_string());
            self.set_notice_kind("Portal cannot be empty", NoticeKind::Warning);
            return;
        }
        if field == Field::Gateway && value.is_empty() && self.cfg.portal().trim().is_empty() {
            self.error = Some("Set a portal or a gateway".to_string());
            self.set_notice_kind("Set a portal or a gateway", NoticeKind::Warning);
            return;
        }
        let previous = self.cfg.clone();
        let cli_override = field == Field::Gateway && self.options.gateway.is_some();
        if cli_override {
            self.options.gateway = (!value.is_empty()).then_some(value);
        } else {
            match field {
                Field::Portal => self.cfg.set_portal(value),
                Field::Gateway => self.cfg.set_gateway(value),
                Field::Username => self.cfg.set_username(value),
            }
            if !self.save_config() {
                self.cfg = previous;
                return;
            }
            self.push_log("config saved".to_string());
        }
        self.error = None;
        self.set_notice(if cli_override {
            "CLI override updated (not saved)"
        } else {
            "Config saved"
        });
        self.modal = Modal::None;
    }

    pub(super) fn toggle_mode(&mut self) {
        if let Some(current) = self.options.mode {
            let next = current.next();
            self.options.mode = Some(next);
            self.push_log(format!(
                "CLI override: connect mode {} (not saved)",
                next.as_str()
            ));
            self.error = None;
            self.set_notice_kind(
                format!("Connect mode (CLI): {}", next.label()),
                NoticeKind::Info,
            );
            return;
        }
        let next = self.cfg.mode().next();
        let previous = self.cfg.clone();
        self.cfg.set_mode(next);
        if !self.save_config() {
            self.cfg = previous;
            return;
        }
        self.push_log(format!("connect mode: {}", next.label()));
        self.error = None;
        self.set_notice_kind(format!("Connect mode: {}", next.label()), NoticeKind::Info);
    }

    pub(super) fn cycle_client_os(&mut self) {
        let next = self.cfg.client_os().next();
        let previous = self.cfg.clone();
        self.cfg.set_client_os(next);
        if !self.save_config() {
            self.cfg = previous;
            return;
        }
        self.push_log(format!("client OS: {}", next.as_arg()));
        self.error = None;
        self.set_notice_kind(format!("Client OS: {}", next.as_arg()), NoticeKind::Info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ClientOs, Config, ConnectMode};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_config() -> (PathBuf, PathBuf) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gp-tui-app-config-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (dir.clone(), dir.join("config.toml"))
    }

    fn app_with_profile(path: &Path) -> App {
        let (mut cfg, warning) = Config::load_from(path);
        assert!(warning.is_none());
        cfg.add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        App::new(cfg)
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn commit_edit_saves_to_the_loaded_path_and_closes_the_modal() {
        let (dir, path) = temp_config();
        let mut app = app_with_profile(&path);
        app.modal = Modal::Edit(Field::Portal);
        app.input = " https://new.example.com/ ".to_string();

        app.commit_edit();

        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.cfg.portal(), "new.example.com");
        assert!(app.error.is_none());
        assert_eq!(app.notice(), Some("Config saved"));
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.portal(), "new.example.com");
        cleanup(&dir);
    }

    #[test]
    fn failed_edit_rolls_back_and_keeps_the_modal_open() {
        let (dir, path) = temp_config();
        let mut app = app_with_profile(&path);
        // A directory at the config path makes the atomic rename fail.
        std::fs::create_dir(&path).unwrap();
        app.modal = Modal::Edit(Field::Username);
        app.input = "new-user".to_string();

        app.commit_edit();

        assert!(matches!(app.modal, Modal::Edit(Field::Username)));
        assert_eq!(app.cfg.username(), "");
        assert_eq!(app.cfg.portal(), "vpn.example.com");
        assert!(app
            .error
            .as_deref()
            .is_some_and(|error| error.contains("could not save config")));
        assert_eq!(app.notice(), Some("Config not saved; see logs"));
        assert!(app
            .logs
            .iter()
            .any(|line| line.contains("could not save config")));
        cleanup(&dir);
    }

    #[test]
    fn failed_edit_can_be_retried_once_the_path_is_writable() {
        let (dir, path) = temp_config();
        let mut app = app_with_profile(&path);
        std::fs::create_dir(&path).unwrap();
        app.modal = Modal::Edit(Field::Portal);
        app.input = "new.example.com".to_string();
        app.commit_edit();
        assert!(matches!(app.modal, Modal::Edit(Field::Portal)));
        assert_eq!(app.cfg.portal(), "vpn.example.com");

        std::fs::remove_dir(&path).unwrap();
        app.commit_edit();

        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.cfg.portal(), "new.example.com");
        assert!(app.error.is_none());
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.portal(), "new.example.com");
        cleanup(&dir);
    }

    #[test]
    fn toggling_mode_and_os_persists_the_profile_settings() {
        let (dir, path) = temp_config();
        let mut app = app_with_profile(&path);

        app.toggle_mode();
        app.cycle_client_os();

        assert_eq!(app.cfg.mode(), ConnectMode::Gateway);
        assert_eq!(app.cfg.client_os(), ClientOs::Windows);
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.mode(), ConnectMode::Gateway);
        assert_eq!(loaded.client_os(), crate::config::ClientOs::Windows);
        cleanup(&dir);
    }

    #[test]
    fn cli_overrides_stay_out_of_the_saved_config() {
        let (dir, path) = temp_config();
        let (mut cfg, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        cfg.add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        cfg.save().unwrap();
        let options = crate::app::LaunchOptions {
            mode: Some(ConnectMode::Gateway),
            gateway: Some("gateway.example.com".to_string()),
        };
        let mut app = App::new_with_options(cfg, options);

        assert!(app.mode_display().contains("CLI override"));
        assert!(app.gateway_display().contains("CLI override"));
        app.toggle_mode();
        assert_eq!(app.effective_mode(), ConnectMode::Portal);

        app.modal = Modal::Edit(Field::Gateway);
        app.input = "https://new.example.org/".to_string();
        app.commit_edit();

        assert_eq!(app.effective_gateway(), "new.example.org");
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.mode(), ConnectMode::Portal);
        assert_eq!(loaded.gateway(), "");
        cleanup(&dir);
    }
}
