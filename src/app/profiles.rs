use super::{App, Backend, BackendPreference, Details, Field, Modal, NoticeKind, Page, VpnState};
use crate::client;
use crossterm::event::{KeyCode, KeyEvent};

impl App {
    pub(super) fn selected_profile_name(&self) -> Option<String> {
        self.cfg
            .profiles
            .get(self.profile_index)
            .map(|profile| profile.name.clone())
    }

    pub(super) fn next_profile(&mut self) {
        if self.cfg.profiles.is_empty() {
            return;
        }
        self.profile_index = (self.profile_index + 1) % self.cfg.profiles.len();
    }

    pub(super) fn previous_profile(&mut self) {
        if self.cfg.profiles.is_empty() {
            return;
        }
        self.profile_index =
            (self.profile_index + self.cfg.profiles.len() - 1) % self.cfg.profiles.len();
    }

    pub(super) fn refresh_active_profile(&mut self) {
        self.preference = BackendPreference::parse(self.cfg.backend());
        self.backend = client::detect_backend(self.preference);
        self.installed = self.backend != Backend::None;
        self.connection.reset(if self.installed {
            VpnState::Unknown
        } else {
            VpnState::NoBackend
        });
        self.ssl_only = None;
        self.ssl_only_inflight = false;
        self.ssl_only_attempted = false;
        self.error = None;
        self.details = Details::default();
        self.gpa_active = false;
        self.gpclient_log = None;
        self.poll_epoch = self.poll_epoch.wrapping_add(1);
        self.poll_inflight = false;
        self.spawn_refresh();
    }

    pub(super) fn block_profile_change_if_active(&mut self, notice: &str, action: &str) -> bool {
        if self.connection.is_active() || self.log_collect_inflight || self.connection.has_child() {
            self.set_notice_kind(format!("Disconnect before {notice}"), NoticeKind::Warning);
            self.push_log(format!("cannot {action} while connected/busy"));
            return true;
        }
        false
    }

    pub(super) fn activate_selected_profile(&mut self) {
        let Some(name) = self.selected_profile_name() else {
            return;
        };
        if name == self.cfg.active {
            self.set_notice(format!("Profile '{name}' is already active"));
            return;
        }
        if self.block_profile_change_if_active("switching profiles", "switch profiles") {
            return;
        }
        let previous = self.cfg.clone();
        if !self.cfg.select_profile(&name) {
            return;
        }
        if !self.save_config() {
            self.cfg = previous;
            return;
        }
        self.refresh_active_profile();
        self.page = Page::Profiles;
        self.set_notice(format!("Active profile: {name}"));
        self.push_log(format!("active profile: {name}"));
    }

    pub(super) fn new_profile(&mut self) {
        if self.block_profile_change_if_active("creating a profile", "create a profile") {
            return;
        }
        let name = self.cfg.unique_profile_name();
        let previous = self.cfg.clone();
        if let Err(error) = self.cfg.add_profile(name.clone(), String::new()) {
            self.set_notice_kind(error, NoticeKind::Warning);
            return;
        }
        if !self.save_config() {
            self.cfg = previous;
            return;
        }
        self.profile_index = self.cfg.profiles.len().saturating_sub(1);
        self.page = Page::Config;
        self.config_index = 0;
        self.begin_edit(Field::Portal);
        self.refresh_active_profile();
        self.set_notice(format!("Profile '{name}' created"));
    }

    pub(super) fn begin_rename_profile(&mut self) {
        let Some(name) = self.selected_profile_name() else {
            return;
        };
        self.input = name;
        self.modal = Modal::RenameProfile;
        self.page = Page::Profiles;
    }

    pub(super) fn commit_profile_rename(&mut self) {
        let Some(old) = self.selected_profile_name() else {
            self.modal = Modal::None;
            return;
        };
        let new = self.input.trim().to_string();
        let previous = self.cfg.clone();
        match self.cfg.rename_profile(&old, &new) {
            Ok(()) => {
                if !self.save_config() {
                    self.cfg = previous;
                    return;
                }
                if let Some(index) = self
                    .cfg
                    .profiles
                    .iter()
                    .position(|profile| profile.name == new)
                {
                    self.profile_index = index;
                }
                self.modal = Modal::None;
                self.error = None;
                self.set_notice("Profile renamed");
            }
            Err(error) => self.set_notice_kind(error, NoticeKind::Warning),
        }
    }

    pub(super) fn request_delete_profile(&mut self) {
        if self.cfg.profiles.len() <= 1 {
            self.set_notice_kind("At least one profile is required", NoticeKind::Warning);
            return;
        }
        let Some(name) = self.selected_profile_name() else {
            return;
        };
        if self.cfg.active == name
            && self.block_profile_change_if_active(
                "deleting the active profile",
                "delete the active profile",
            )
        {
            return;
        }
        self.modal = Modal::DeleteProfile(name);
    }

    pub(super) fn handle_profile_delete(&mut self, key: KeyEvent) -> bool {
        let name = match &self.modal {
            Modal::DeleteProfile(name) => name.clone(),
            _ => return false,
        };
        match key.code {
            // Enter activates a profile elsewhere, so deletion only accepts
            // the explicit y confirmation. The modal documents n/Esc to cancel.
            KeyCode::Char('y') => {
                let previous = self.cfg.clone();
                if !self.cfg.delete_profile(&name) {
                    self.modal = Modal::None;
                    return false;
                }
                if !self.save_config() {
                    self.cfg = previous;
                    return false;
                }
                self.modal = Modal::None;
                self.profile_index = self
                    .profile_index
                    .min(self.cfg.profiles.len().saturating_sub(1));
                if previous.active != self.cfg.active {
                    self.refresh_active_profile();
                }
                self.error = None;
                self.set_notice(format!("Profile '{name}' deleted"));
                self.push_log(format!("profile '{name}' deleted"));
            }
            KeyCode::Char('n') | KeyCode::Esc => self.modal = Modal::None,
            _ => {}
        }
        false
    }

    pub(super) fn edit_selected_profile(&mut self) {
        let selected = self.selected_profile_name();
        if selected
            .as_deref()
            .is_some_and(|name| name != self.cfg.active)
        {
            self.activate_selected_profile();
            if selected.as_deref() != Some(self.cfg.active.as_str()) {
                return;
            }
        }
        self.page = Page::Config;
        self.config_index = 0;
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
            std::env::temp_dir().join(format!("gp-tui-app-profiles-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (dir.clone(), dir.join("config.toml"))
    }

    fn app_with_profiles(path: &Path, names: &[&str]) -> App {
        let (mut cfg, warning) = Config::load_from(path);
        assert!(warning.is_none());
        for name in names {
            cfg.add_profile((*name).to_string(), format!("{name}.example.com"))
                .unwrap();
        }
        App::new(cfg)
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleting_a_non_active_profile_keeps_the_active_connection() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work", "other"]);
        assert!(app.cfg.select_profile("work"));
        app.profile_index = 1;
        app.backend = Backend::Gpclient;
        app.installed = true;
        app.connection.reset(VpnState::Connected);
        let poll_epoch = app.poll_epoch;
        let connection_epoch = app.connection.epoch();

        app.request_delete_profile();
        assert!(matches!(&app.modal, Modal::DeleteProfile(name) if name == "other"));
        assert!(!app.handle_profile_delete(KeyEvent::from(KeyCode::Char('y'))));

        assert_eq!(app.cfg.active, "work");
        assert!(app
            .cfg
            .profiles
            .iter()
            .all(|profile| profile.name != "other"));
        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.backend, Backend::Gpclient);
        assert_eq!(app.connection.state(), VpnState::Connected);
        assert_eq!(app.connection.epoch(), connection_epoch);
        assert_eq!(app.poll_epoch, poll_epoch);
        assert_eq!(app.profile_index, 0);
        assert_eq!(app.notice(), Some("Profile 'other' deleted"));
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.active, "work");
        assert_eq!(loaded.profiles.len(), 1);
        cleanup(&dir);
    }

    #[test]
    fn enter_does_not_confirm_profile_deletion() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work", "other"]);
        app.modal = Modal::DeleteProfile("other".to_string());

        app.handle_profile_delete(KeyEvent::from(KeyCode::Enter));

        assert!(matches!(&app.modal, Modal::DeleteProfile(name) if name == "other"));
        assert_eq!(app.cfg.profiles.len(), 2);
        assert!(!path.exists());

        app.handle_profile_delete(KeyEvent::from(KeyCode::Esc));
        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.cfg.profiles.len(), 2);
        cleanup(&dir);
    }

    #[test]
    fn failed_profile_delete_rolls_back_and_keeps_the_confirmation_open() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work", "other"]);
        // A directory at the config path makes the atomic rename fail.
        std::fs::create_dir(&path).unwrap();
        app.modal = Modal::DeleteProfile("other".to_string());

        app.handle_profile_delete(KeyEvent::from(KeyCode::Char('y')));

        assert!(matches!(&app.modal, Modal::DeleteProfile(name) if name == "other"));
        assert_eq!(app.cfg.profiles.len(), 2);
        assert!(app
            .cfg
            .profiles
            .iter()
            .any(|profile| profile.name == "other"));
        assert_eq!(app.cfg.active, "other");
        assert!(app
            .error
            .as_deref()
            .is_some_and(|error| error.contains("could not save config")));
        cleanup(&dir);
    }

    #[test]
    fn failed_profile_activation_rolls_back_the_active_profile() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work", "other"]);
        app.profile_index = 0;
        let epoch = app.poll_epoch;
        std::fs::create_dir(&path).unwrap();

        app.activate_selected_profile();

        assert_eq!(app.cfg.active, "other");
        assert_eq!(app.poll_epoch, epoch);
        assert!(app
            .error
            .as_deref()
            .is_some_and(|error| error.contains("could not save config")));
        cleanup(&dir);
    }

    #[test]
    fn failed_new_profile_rolls_back_and_keeps_the_profile_list() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work"]);
        let epoch = app.poll_epoch;
        std::fs::create_dir(&path).unwrap();

        app.new_profile();

        assert_eq!(app.cfg.profiles.len(), 1);
        assert_eq!(app.cfg.active, "work");
        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.poll_epoch, epoch);
        assert!(app
            .error
            .as_deref()
            .is_some_and(|error| error.contains("could not save config")));
        cleanup(&dir);
    }

    #[test]
    fn profile_rename_saves_and_closes_the_modal() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work"]);
        app.begin_rename_profile();
        app.input = "renamed".to_string();

        app.commit_profile_rename();

        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.cfg.profiles[0].name, "renamed");
        assert_eq!(app.cfg.active, "renamed");
        assert_eq!(app.notice(), Some("Profile renamed"));
        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.active, "renamed");
        assert_eq!(loaded.profiles[0].name, "renamed");
        cleanup(&dir);
    }

    #[test]
    fn failed_profile_rename_keeps_the_modal_and_old_name() {
        let (dir, path) = temp_config();
        let mut app = app_with_profiles(&path, &["work"]);
        app.begin_rename_profile();
        app.input = "renamed".to_string();
        std::fs::create_dir(&path).unwrap();

        app.commit_profile_rename();

        assert!(matches!(app.modal, Modal::RenameProfile));
        assert_eq!(app.input, "renamed");
        assert_eq!(app.cfg.profiles[0].name, "work");
        assert_eq!(app.cfg.active, "work");
        assert!(app
            .error
            .as_deref()
            .is_some_and(|error| error.contains("could not save config")));
        cleanup(&dir);
    }
}
