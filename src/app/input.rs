use super::{
    config_row_neighbor, App, Backend, Field, Modal, NoticeKind, Page, PendingQuit, VpnState,
};
use crate::client;
use crate::keymap::{self, Action as KeyAction};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

const SIGNAL_QUIT_TIMEOUT: Duration = Duration::from_secs(10);
const USER_QUIT_TIMEOUT: Duration = Duration::from_secs(90);

// The log viewport height is only known while drawing, and `App` has no
// terminal-dimension fields. Keys therefore use a fixed page-sized fallback:
// page keys move 20 rendered rows and Ctrl+u/Ctrl+d move half of that. The
// renderer clamps the result to the real visual-row count.
const LOG_PAGE_ROWS: isize = 20;
const LOG_HALF_PAGE_ROWS: isize = 10;

// The log page only has `log_follow` and `log_from_bottom` to remember its
// scroll position. While paused, `log_from_bottom` stores an absolute anchor
// (the number of filtered log lines before the viewport's bottom edge) plus a
// biased visual-row delta. The anchor keeps a paused view frozen when new log
// lines arrive; the delta lets up/down and page keys move by rendered rows.
// Keep these constants in sync with `src/ui/logs.rs`.
const LOG_SCROLL_DELTA_BITS: u32 = 16;
const LOG_SCROLL_DELTA_BIAS: isize = 1 << (LOG_SCROLL_DELTA_BITS - 1);
const LOG_SCROLL_DELTA_MASK: usize = (1 << LOG_SCROLL_DELTA_BITS) - 1;

fn encode_log_scroll(anchor: usize, delta: isize) -> usize {
    let delta = delta.clamp(
        -LOG_SCROLL_DELTA_BIAS,
        LOG_SCROLL_DELTA_BIAS.saturating_sub(1),
    );
    let biased = (delta + LOG_SCROLL_DELTA_BIAS) as usize;
    (anchor << LOG_SCROLL_DELTA_BITS) | (biased & LOG_SCROLL_DELTA_MASK)
}

fn decode_log_scroll(value: usize) -> (usize, isize) {
    let anchor = value >> LOG_SCROLL_DELTA_BITS;
    let biased = (value & LOG_SCROLL_DELTA_MASK) as isize;
    (anchor, biased - LOG_SCROLL_DELTA_BIAS)
}

impl App {
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> bool {
        self.sync_sudo_prompt();
        if self.sudo_prompt().is_some() {
            return self.handle_sudo_key(key);
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return self.request_quit();
        }

        if matches!(&self.modal, Modal::Help) {
            if matches!(key.code, KeyCode::Char('?') | KeyCode::Esc) {
                self.modal = Modal::None;
            }
            return false;
        }

        if matches!(&self.modal, Modal::About) {
            if matches!(
                key.code,
                KeyCode::Char('a') | KeyCode::Char('?') | KeyCode::Esc
            ) {
                self.modal = Modal::None;
            }
            return false;
        }

        if matches!(&self.modal, Modal::Quit) {
            return self.handle_quit_modal(key);
        }

        if matches!(&self.modal, Modal::DeleteProfile(_)) {
            return self.handle_profile_delete(key);
        }

        if matches!(&self.modal, Modal::Search) {
            match key.code {
                KeyCode::Enter => {
                    let query = self.input.trim().to_string();
                    self.log_search = if query.is_empty() { None } else { Some(query) };
                    self.log_follow = true;
                    self.log_from_bottom = 0;
                    self.modal = Modal::None;
                }
                KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                KeyCode::Backspace => {
                    self.input.pop();
                }
                KeyCode::Char(character) => self.input.push(character),
                _ => {}
            }
            return false;
        }

        if matches!(&self.modal, Modal::RenameProfile) {
            match key.code {
                KeyCode::Enter => self.commit_profile_rename(),
                KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                KeyCode::Backspace => {
                    self.input.pop();
                }
                KeyCode::Char(character) => self.input.push(character),
                _ => {}
            }
            return false;
        }

        if matches!(&self.modal, Modal::Edit(_)) {
            match key.code {
                KeyCode::Enter => self.commit_edit(),
                KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                KeyCode::Backspace => {
                    self.input.pop();
                }
                KeyCode::Char(character) => self.input.push(character),
                _ => {}
            }
            return false;
        }

        let Some(action) = keymap::action_for(key, self.page) else {
            return false;
        };

        match action {
            KeyAction::Help => self.modal = Modal::Help,
            KeyAction::About => self.modal = Modal::About,
            KeyAction::NextPage => self.page = self.page.next_visible(),
            KeyAction::PreviousPage => self.page = self.page.previous_visible(),
            KeyAction::StatusPage => self.page = Page::Status,
            KeyAction::ProfilesPage => self.page = Page::Profiles,
            KeyAction::LogsPage => self.page = Page::Logs,
            KeyAction::Quit => return self.request_quit(),
            KeyAction::Escape => self.handle_escape(),
            KeyAction::NewProfile => self.new_profile(),
            KeyAction::RenameProfile => self.begin_rename_profile(),
            KeyAction::EditProfile => self.edit_selected_profile(),
            KeyAction::DeleteProfile => self.request_delete_profile(),
            KeyAction::ActivateProfile => self.activate_selected_profile(),
            KeyAction::Connect => self.connect_active_backend(),
            KeyAction::Disconnect => self.disconnect_active_backend(),
            KeyAction::ToggleConnect => self.toggle_connection(),
            KeyAction::Refresh => self.spawn_refresh(),
            KeyAction::Diagnostics => self.write_diagnostics(),
            KeyAction::CycleBackend => self.cycle_backend(),
            KeyAction::StartGpa => self.spawn_start_gpa(),
            KeyAction::SearchLogs => {
                self.page = Page::Logs;
                self.modal = Modal::Search;
                self.input = self.log_search.clone().unwrap_or_default();
            }
            KeyAction::CollectLogs => {
                self.page = Page::Logs;
                self.spawn_collect_log();
            }
            KeyAction::EditPortal => {
                self.page = Page::Config;
                self.config_index = 0;
                self.begin_edit(Field::Portal);
            }
            KeyAction::EditGateway => {
                self.page = Page::Config;
                self.config_index = 3;
                self.begin_edit(Field::Gateway);
            }
            KeyAction::ToggleMode => {
                self.page = Page::Config;
                self.config_index = 2;
                self.toggle_mode();
            }
            KeyAction::CycleClientOs => {
                self.page = Page::Config;
                self.config_index = 4;
                self.cycle_client_os();
            }
            KeyAction::EditUsername => {
                self.page = Page::Config;
                self.config_index = 1;
                self.begin_edit(Field::Username);
            }
            KeyAction::MoveDown => self.move_down(),
            KeyAction::MoveUp => self.move_up(),
            KeyAction::LogsTop => {
                self.log_follow = false;
                self.log_from_bottom = encode_log_scroll(0, 0);
            }
            KeyAction::LogsBottom => {
                self.log_follow = true;
                self.log_from_bottom = 0;
            }
            KeyAction::ToggleLogFollow => {
                if self.log_follow {
                    // Anchor the current bottom so later log lines cannot
                    // move the paused viewport.
                    let anchor = self.filtered_log_count();
                    self.log_follow = false;
                    self.log_from_bottom = encode_log_scroll(anchor, 0);
                } else {
                    self.log_follow = true;
                    self.log_from_bottom = 0;
                }
            }
            KeyAction::ToggleLogWrap => {
                self.log_wrap = !self.log_wrap;
                self.set_notice_kind(
                    if self.log_wrap {
                        "Log wrap on"
                    } else {
                        "Log wrap off"
                    },
                    NoticeKind::Info,
                );
            }
            KeyAction::LogPageUp => self.scroll_logs(LOG_PAGE_ROWS),
            KeyAction::LogPageDown => self.scroll_logs(-LOG_PAGE_ROWS),
            KeyAction::ConfigActivate => match self.config_index {
                0 => self.begin_edit(Field::Portal),
                1 => self.begin_edit(Field::Username),
                2 => self.toggle_mode(),
                3 => self.begin_edit(Field::Gateway),
                4 => self.cycle_client_os(),
                5 => self.cycle_backend(),
                _ => self.toggle_ssl_only(),
            },
            KeyAction::LogHalfPageDown => self.scroll_logs(-LOG_HALF_PAGE_ROWS),
            KeyAction::LogHalfPageUp => self.scroll_logs(LOG_HALF_PAGE_ROWS),
        }
        false
    }

    pub(super) fn handle_escape(&mut self) {
        if self.state() == VpnState::WaitingBrowser {
            self.cancel_auth(false);
        } else if self.page == Page::Logs && self.log_search.is_some() {
            self.log_search = None;
            self.log_follow = true;
            self.log_from_bottom = 0;
        } else if self.page == Page::Config {
            self.page = Page::Profiles;
        } else if self.page != Page::Status {
            self.page = Page::Status;
        }
        // On the Status page with nothing to close, Esc does nothing: quitting
        // is `q`/Ctrl+C so a stray Esc never drops the tunnel.
    }

    /// `Space` is the single "toggle" key: connect when idle, disconnect when
    /// connected. `c` and `d` keep their explicit meanings and never invert.
    pub(super) fn toggle_connection(&mut self) {
        match self.state().toggle_action() {
            crate::model::ToggleAction::Connect => self.connect_active_backend(),
            crate::model::ToggleAction::Disconnect => self.disconnect_active_backend(),
            crate::model::ToggleAction::Wait => self.set_notice_kind(
                format!("Busy: {} (wait or press Esc)", self.state().label()),
                NoticeKind::Info,
            ),
        }
    }

    pub(super) fn connect_active_backend(&mut self) {
        match self.backend {
            Backend::Gpclient => self.gpclient_connect(),
            Backend::Official => self.spawn_connect(),
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    pub(super) fn disconnect_active_backend(&mut self) {
        match self.backend {
            Backend::Gpclient => self.gpclient_disconnect(),
            Backend::Official => self.spawn_disconnect(),
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    pub(super) fn move_down(&mut self) {
        match self.page {
            Page::Profiles => self.next_profile(),
            Page::Config => self.config_index = config_row_neighbor(self.config_index, true),
            Page::Logs => self.scroll_logs(-1),
            Page::Status => {}
        }
    }

    pub(super) fn move_up(&mut self) {
        match self.page {
            Page::Profiles => self.previous_profile(),
            Page::Config => self.config_index = config_row_neighbor(self.config_index, false),
            Page::Logs => self.scroll_logs(1),
            Page::Status => {}
        }
    }

    pub(super) fn scroll_logs(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        let filtered_len = self.filtered_log_count();
        if self.log_follow {
            // Down at the live bottom is a no-op; up freezes the current
            // bottom edge first so later entries do not shift the view.
            if delta < 0 {
                return;
            }
            self.log_follow = false;
            self.log_from_bottom = encode_log_scroll(filtered_len, -delta);
            return;
        }

        let (anchor, current) = decode_log_scroll(self.log_from_bottom);
        let anchor = anchor.min(filtered_len);
        let mut next = current.saturating_sub(delta);
        if !self.log_wrap {
            // Without wrapping every filtered line is exactly one rendered
            // row, so the visual bounds are known here and overscroll can be
            // discarded instead of accumulating at the top or bottom.
            next = next.clamp(-(anchor as isize), filtered_len as isize - anchor as isize);
            if next >= filtered_len as isize - anchor as isize {
                self.log_follow = true;
                self.log_from_bottom = 0;
                return;
            }
        } else if anchor == 0 && next < 0 {
            next = 0;
        }
        // Reaching or passing the bottom edge of the filtered content resumes
        // following.
        if delta < 0 && anchor >= filtered_len && next >= 0 {
            self.log_follow = true;
            self.log_from_bottom = 0;
            return;
        }
        self.log_from_bottom = encode_log_scroll(anchor, next);
    }

    /// Number of log lines left after the applied search filter. `log_from_bottom`
    /// anchors to this count so a paused view does not move when new lines arrive.
    fn filtered_log_count(&self) -> usize {
        match self.log_search.as_deref().filter(|query| !query.is_empty()) {
            Some(query) => {
                let query = query.to_lowercase();
                self.logs
                    .iter()
                    .filter(|line| line.to_lowercase().contains(&query))
                    .count()
            }
            None => self.logs.len(),
        }
    }

    /// Best-effort cleanup when the terminal is closed or the process is
    /// signalled. There is no terminal left to prompt on, so this starts the
    /// same worker-based cleanup as a normal quit and lets the run loop finish
    /// it without blocking.
    pub(super) fn shutdown_from_signal(&mut self) {
        if let Some(pending) = &mut self.pending_quit {
            pending.signal = true;
            if self.state() == VpnState::WaitingSudo {
                // A signal cannot wait for a password prompt; stop the helper
                // process and leave.
                self.take_sudo_prompt();
                self.connection.terminate_child();
                self.finish_pending_quit();
            }
            return;
        }
        if self.should_quit {
            return;
        }
        if self.connection.auth_control().is_some() {
            self.start_pending_quit(true);
            self.cancel_auth(false);
            if self.connection.auth_cancel_reason().is_none() {
                self.finish_pending_quit();
            }
            return;
        }
        if self.state() == VpnState::WaitingSudo {
            // No terminal is available for a password prompt. Stop the tracked
            // helper process rather than leaving an untracked tunnel behind.
            if self.connection.has_child() {
                self.push_log("signal: terminating tracked gpclient".to_string());
                self.connection.terminate_child();
            }
            self.should_quit = true;
            return;
        }

        match self.backend {
            Backend::Gpclient if self.connection.has_child() || self.connection.is_active() => {
                self.start_pending_quit(true);
                self.begin_gpclient_disconnect();
            }
            Backend::Official if self.connection.is_active() => {
                self.start_pending_quit(true);
                self.begin_official_disconnect();
            }
            _ => self.should_quit = true,
        }
    }

    pub(super) fn request_quit(&mut self) -> bool {
        if self.pending_quit.is_some() {
            return false;
        }
        if self.connection.is_active() || self.connection.has_child() || self.log_collect_inflight {
            self.modal = Modal::Quit;
            return false;
        }
        true
    }

    pub(super) fn handle_quit_modal(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Char('d') => {
                self.modal = Modal::None;
                self.quit_and_disconnect();
                self.should_quit
            }
            KeyCode::Char('q') => {
                self.modal = Modal::None;
                self.quit_anyway();
                self.should_quit
            }
            KeyCode::Esc => {
                self.modal = Modal::None;
                false
            }
            _ => false,
        }
    }

    pub(super) fn quit_anyway(&mut self) {
        if self.state() == VpnState::WaitingBrowser {
            self.start_pending_quit(false);
            self.cancel_auth(false);
            if self.connection.auth_cancel_reason().is_none() {
                self.finish_pending_quit();
            }
            return;
        }
        if self.connection.has_child() {
            self.push_log("quit: terminating tracked gpclient".to_string());
            self.connection.terminate_child();
        }
        self.pending_quit = None;
        self.should_quit = true;
    }

    pub(super) fn quit_and_disconnect(&mut self) {
        if self.pending_quit.is_some() {
            return;
        }
        if self.state() == VpnState::Disconnecting {
            // A disconnect worker is already running; wait for its result
            // instead of starting a second one with a new epoch.
            self.start_pending_quit(false);
            return;
        }
        if self.state() == VpnState::WaitingSudo {
            // Cancel the pending sudo action, then decide whether a tunnel
            // still needs a disconnect. Do not start a second disconnect while
            // the prompt is open.
            self.cancel_sudo_prompt();
            if self.connection.has_child() || self.connection.is_active() {
                self.start_pending_quit(false);
                self.begin_gpclient_disconnect();
            } else {
                self.should_quit = true;
            }
            return;
        }
        if self.state() == VpnState::WaitingBrowser {
            self.start_pending_quit(false);
            self.cancel_auth(false);
            if self.connection.auth_cancel_reason().is_none() {
                self.finish_pending_quit();
            }
            return;
        }
        match self.backend {
            Backend::Gpclient => {
                if self.connection.has_child() || self.connection.is_active() {
                    self.start_pending_quit(false);
                    self.begin_gpclient_disconnect();
                } else {
                    self.should_quit = true;
                }
            }
            Backend::Official => {
                if self.connection.is_active() {
                    self.start_pending_quit(false);
                    self.begin_official_disconnect();
                } else {
                    self.should_quit = true;
                }
            }
            Backend::None => self.should_quit = true,
        }
    }

    pub(super) fn start_pending_quit(&mut self, signal: bool) {
        if self.pending_quit.is_none() {
            self.pending_quit = Some(PendingQuit {
                signal,
                started: Instant::now(),
            });
        }
    }

    pub(super) fn finish_pending_quit(&mut self) {
        self.pending_quit = None;
        self.should_quit = true;
    }

    pub(super) fn fail_pending_quit(&mut self) {
        let Some(pending) = self.pending_quit.take() else {
            return;
        };
        if pending.signal {
            self.push_log("cleanup before exit failed; terminating tracked processes".to_string());
            self.connection.terminate_child();
            self.should_quit = true;
        } else {
            self.set_notice_kind("Disconnect failed; not quitting", NoticeKind::Error);
        }
    }

    pub(super) fn check_pending_quit_timeout(&mut self) {
        let Some(pending) = &self.pending_quit else {
            return;
        };
        if self.state() == VpnState::WaitingSudo && !pending.signal {
            // The user is still entering a password; that wait is intentional.
            return;
        }
        let timeout = if pending.signal {
            SIGNAL_QUIT_TIMEOUT
        } else {
            USER_QUIT_TIMEOUT
        };
        if pending.started.elapsed() < timeout {
            return;
        }
        self.error = Some("cleanup timed out".to_string());
        self.push_log("quit cleanup timed out".to_string());
        self.fail_pending_quit();
    }

    pub(super) fn set_notice(&mut self, message: impl Into<String>) {
        self.set_notice_kind(message, NoticeKind::Success);
    }

    pub(crate) fn set_notice_kind(&mut self, message: impl Into<String>, kind: NoticeKind) {
        self.notice = Some((
            message.into(),
            kind,
            Instant::now() + Duration::from_secs(3),
        ));
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(_, _, until)| Instant::now() < *until)
            .map(|(message, _, _)| message.as_str())
    }

    pub fn notice_kind(&self) -> Option<NoticeKind> {
        self.notice
            .as_ref()
            .filter(|(_, _, until)| Instant::now() < *until)
            .map(|(_, kind, _)| *kind)
    }

    pub(super) fn clear_notice(&mut self) {
        if let Some((_, _, until)) = &self.notice {
            if Instant::now() >= *until {
                self.notice = None;
            }
        }
    }

    pub(super) fn cycle_backend(&mut self) {
        if self.log_collect_inflight
            || self.pending_quit.is_some()
            || self.connection.is_active()
            || self.connection.has_child()
        {
            self.push_log(
                "finish or disconnect the current operation before switching backends".to_string(),
            );
            return;
        }

        let previous_preference = self.preference;
        let previous_cfg = self.cfg.clone();
        self.preference = self.preference.next();
        self.cfg.set_backend(self.preference.as_str().to_string());
        if !self.save_config() {
            self.preference = previous_preference;
            self.cfg = previous_cfg;
            return;
        }

        self.backend = client::detect_backend(self.preference);
        self.installed = self.backend != Backend::None;
        self.ssl_only = None;
        self.ssl_only_inflight = false;
        self.ssl_only_attempted = false;
        self.details = client::Details::default();
        self.gpa_active = false;
        self.gpclient_log = None;
        self.connection.reset(if self.installed {
            VpnState::Unknown
        } else {
            VpnState::NoBackend
        });
        self.error = if self.installed {
            None
        } else {
            Some(format!(
                "backend '{}' is not installed",
                self.preference.as_str()
            ))
        };
        self.push_log(format!(
            "backend preference: {} ({})",
            self.preference.as_str(),
            self.preference.label()
        ));
        self.set_notice(format!("Backend: {}", self.preference.as_str()));
        // Ignore a poll that started with the old preference and allow the
        // replacement poll to run immediately.
        self.poll_epoch = self.poll_epoch.wrapping_add(1);
        self.poll_inflight = false;
        self.spawn_refresh();
    }
}
