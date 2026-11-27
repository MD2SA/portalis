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
            Field::Username => 1,
        };
        self.modal = Modal::Edit(field);
        self.input = match field {
            Field::Portal => self.cfg.portal().to_string(),
            Field::Username => self.cfg.username().to_string(),
        };
    }

    pub(super) fn commit_edit(&mut self) {
        let field = match &self.modal {
            Modal::Edit(field) => *field,
            _ => return,
        };
        let mut value = self.input.trim().to_string();
        if field == Field::Portal {
            value = normalize_portal(&value);
            if value.is_empty() {
                self.error = Some("Portal cannot be empty".to_string());
                self.set_notice_kind("Portal cannot be empty", NoticeKind::Warning);
                return;
            }
        }
        let previous = self.cfg.clone();
        match field {
            Field::Portal => self.cfg.set_portal(value),
            Field::Username => self.cfg.set_username(value),
        }
        if !self.save_config() {
            self.cfg = previous;
            return;
        }
        self.push_log("config saved".to_string());
        self.error = None;
        self.set_notice("Config saved");
        self.modal = Modal::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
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
}
