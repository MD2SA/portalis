use super::*;
use crate::client::AUTH_CANCELLED;
use crate::connection::ChildGuard;
use crossterm::event::{KeyCode, KeyEvent};
use std::path::Path;
use std::process::Command;

#[test]
fn first_run_opens_the_portal_editor_on_the_settings_page() {
    let app = App::new(Config::default());

    assert_eq!(app.page, Page::Config);
    assert!(matches!(app.modal, Modal::Edit(Field::Portal)));
    assert_eq!(app.config_index, 0);
}

#[test]
fn maps_snapshot_status_to_state() {
    assert_eq!(VpnState::from_snapshot("Connected"), VpnState::Connected);
    assert_eq!(
        VpnState::from_snapshot("Disconnected"),
        VpnState::Disconnected
    );
    assert_eq!(
        VpnState::from_snapshot("Not installed"),
        VpnState::NoBackend
    );
    assert_eq!(VpnState::from_snapshot("nonsense"), VpnState::Unknown);
}

#[test]
fn keeps_connect_error_after_disconnected_snapshot() {
    let mut config = Config::default();
    config
        .add_profile("default".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let mut app = App::new(config);
    app.backend = Backend::Official;
    app.installed = true;
    app.connection.failed();
    app.error = Some("connect failed".to_string());

    app.handle_msg(Msg::Snapshot(
        app.poll_epoch,
        app.connection.epoch(),
        Snapshot {
            backend: Backend::Official,
            installed: true,
            status: "Disconnected".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
        },
    ));

    assert_eq!(app.state(), VpnState::Error);
    assert_eq!(app.error.as_deref(), Some("connect failed"));
}

#[test]
fn ignores_a_snapshot_from_the_previous_backend() {
    let mut app = test_app();
    app.backend = Backend::Gpclient;
    app.poll_epoch = 2;
    app.poll_inflight = true;

    app.handle_msg(Msg::Snapshot(
        1,
        app.connection.epoch(),
        Snapshot {
            backend: Backend::Official,
            installed: true,
            status: "Connected".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
        },
    ));

    assert_eq!(app.backend, Backend::Gpclient);
    assert!(app.poll_inflight);
}

#[test]
fn ignores_snapshot_from_before_a_connection_transition() {
    let mut app = test_app();
    app.connection.begin_official_connect();
    let current_epoch = app.connection.epoch();
    app.poll_epoch = 1;
    app.poll_inflight = true;

    app.handle_msg(Msg::Snapshot(
        1,
        current_epoch.wrapping_sub(1),
        Snapshot {
            backend: Backend::Official,
            installed: true,
            status: "Connected".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
        },
    ));

    assert_eq!(app.state(), VpnState::WaitingBrowser);
    assert!(!app.poll_inflight);
}

#[test]
fn ignores_a_connect_result_from_an_old_transition() {
    let mut app = test_app();
    let old_epoch = app.connection.begin_official_connect();
    app.connection.begin_disconnect();

    app.handle_msg(Msg::ConnectDone(
        old_epoch,
        Ok(vec!["connected".to_string()]),
    ));

    assert_eq!(app.state(), VpnState::Disconnecting);
}

fn snapshot(status: &str, error: Option<&str>) -> Snapshot {
    Snapshot {
        backend: Backend::Gpclient,
        installed: true,
        status: status.to_string(),
        details: Details::default(),
        gpa_active: false,
        error: error.map(str::to_string),
    }
}

#[test]
fn a_successful_snapshot_clears_its_own_transient_polling_error() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.poll_epoch = 7;

    app.poll_inflight = true;
    app.handle_msg(Msg::Snapshot(
        7,
        app.connection.epoch(),
        snapshot("Unknown", Some("pgrep timed out")),
    ));
    assert_eq!(app.error.as_deref(), Some("pgrep timed out"));

    app.poll_inflight = true;
    app.handle_msg(Msg::Snapshot(
        7,
        app.connection.epoch(),
        snapshot("Disconnected", None),
    ));
    assert!(app.error.is_none());
}

#[test]
fn a_polling_error_does_not_replace_a_local_connect_error() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.connection.failed();
    app.error = Some("connect failed".to_string());
    app.poll_epoch = 3;

    app.poll_inflight = true;
    app.handle_msg(Msg::Snapshot(
        3,
        app.connection.epoch(),
        snapshot("Unknown", Some("ip -brief addr timed out")),
    ));
    assert_eq!(app.error.as_deref(), Some("connect failed"));

    app.poll_inflight = true;
    app.handle_msg(Msg::Snapshot(
        3,
        app.connection.epoch(),
        snapshot("Disconnected", None),
    ));
    assert_eq!(app.error.as_deref(), Some("connect failed"));
}

#[test]
fn a_snapshot_captured_before_connect_completion_cannot_regress_it() {
    let mut app = test_app();
    app.backend = Backend::Official;
    app.installed = true;
    app.connection.reset(VpnState::Disconnected);

    let connect_epoch = app.connection.begin_official_connect();
    let stale_generation = app.connection.epoch();

    app.handle_msg(Msg::ConnectDone(
        connect_epoch,
        Ok(vec!["connected".to_string()]),
    ));
    assert_eq!(app.state(), VpnState::Connected);
    assert_ne!(app.connection.epoch(), stale_generation);

    app.poll_epoch = 42;
    app.poll_inflight = true;
    app.handle_msg(Msg::Snapshot(
        42,
        stale_generation,
        Snapshot {
            backend: Backend::Official,
            installed: true,
            status: "Disconnected".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
        },
    ));

    assert_eq!(app.state(), VpnState::Connected);
    assert!(!app.poll_inflight);
}

#[test]
fn gpclient_process_keeps_a_disconnected_snapshot_in_connecting_state() {
    let mut connection = Connection::new(VpnState::Disconnected);
    connection.reconcile(VpnState::Disconnected, true);
    assert_eq!(connection.state(), VpnState::Connecting);
}

#[test]
fn normalizes_portal() {
    assert_eq!(
        normalize_portal(" https://vpn.example.com/ "),
        "vpn.example.com"
    );
    assert_eq!(
        normalize_portal("http://vpn.example.com"),
        "vpn.example.com"
    );
    assert_eq!(
        normalize_portal("vpn.example.com:443"),
        "vpn.example.com:443"
    );
}

fn test_app() -> App {
    let mut config = Config::default();
    config
        .add_profile("default".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let mut app = App::new(config);
    app.backend = Backend::Gpclient;
    app
}

#[test]
fn sudo_prompt_edits_a_masked_password() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.open_sudo_prompt();

    for character in "pä".chars() {
        app.handle_sudo_key(KeyEvent::from(KeyCode::Char(character)));
    }
    app.handle_sudo_key(KeyEvent::from(KeyCode::Backspace));

    let prompt = app.sudo_prompt().unwrap();
    assert_eq!(prompt.password, b"p");
    assert!(prompt.error.is_none());
}

#[test]
fn empty_sudo_password_is_rejected_inline() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.open_sudo_prompt();
    app.submit_sudo();

    let prompt = app.sudo_prompt().unwrap();
    assert_eq!(prompt.error.as_deref(), Some("password cannot be empty"));
    assert!(!prompt.inflight);
}

#[test]
fn cancelling_connect_prompt_drops_the_cookie_and_resets_state() {
    let mut app = test_app();
    app.begin_sudo_connect("cookie".to_string());

    app.handle_sudo_key(KeyEvent::from(KeyCode::Esc));

    assert!(app.sudo_prompt().is_none());
    assert_eq!(app.state(), VpnState::Disconnected);
}

#[test]
fn reentering_sudo_connect_keeps_the_typed_password() {
    let mut app = test_app();
    app.begin_sudo_connect("first".to_string());
    app.handle_sudo_key(KeyEvent::from(KeyCode::Char('x')));

    // The run loop used to call this again on every tick.
    app.begin_sudo_connect("second".to_string());

    let prompt = app.sudo_prompt().unwrap();
    assert_eq!(prompt.password, b"x");
    assert_eq!(app.state(), VpnState::WaitingSudo);
    assert_eq!(app.connection.sudo_action(), Some(SudoAction::Connect));
}

#[test]
fn expired_sudo_on_disconnect_opens_the_password_prompt() {
    let mut app = test_app();
    let epoch = app.connection.begin_disconnect();

    app.handle_msg(Msg::GpclientDisconnected(
        epoch,
        Err("sudo: a password is required".to_string()),
    ));

    assert_eq!(app.state(), VpnState::WaitingSudo);
    assert!(app.state().is_busy());
    assert_eq!(app.connection.sudo_action(), Some(SudoAction::Disconnect));
}

#[test]
fn cancelling_disconnect_prompt_keeps_the_tunnel_state() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Disconnect, None);
    app.open_sudo_prompt();

    app.handle_sudo_key(KeyEvent::from(KeyCode::Esc));

    assert_eq!(app.state(), VpnState::Connected);
}

fn spawn_sleeper() -> (ChildGuard, u32) {
    let child = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn test child");
    let pid = child.id();
    (ChildGuard::new(child), pid)
}

fn exited(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

fn app_with_connected_child() -> (App, u32) {
    let mut app = test_app();
    let (child, pid) = spawn_sleeper();
    app.connection.start_gpclient(child);
    app.connection.connected();
    (app, pid)
}

#[test]
fn stale_sudo_auth_clears_the_prompt_spinner() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.open_sudo_prompt();
    app.sudo_prompt_mut().unwrap().inflight = true;

    let stale = app.connection.begin_sudo_auth().wrapping_sub(1);
    app.handle_msg(Msg::SudoAuth(stale, Err("old result".to_string())));

    let prompt = app.sudo_prompt().expect("prompt stays open");
    assert!(!prompt.inflight);
    assert!(prompt.error.is_none());
}

#[test]
fn sudo_submit_is_ignored_when_the_phase_has_moved_on() {
    let mut app = test_app();
    app.modal = Modal::Sudo(SudoPrompt::new());
    app.sudo_prompt_mut().unwrap().password = b"secret".to_vec();

    app.submit_sudo();

    assert!(app.sudo_prompt().is_none());
    assert_ne!(app.state(), VpnState::WaitingSudo);
}

#[test]
fn sudo_prompt_does_not_overwrite_another_modal() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.modal = Modal::Help;
    app.open_sudo_prompt();

    assert!(matches!(app.modal, Modal::Help));

    app.modal = Modal::None;
    app.sync_sudo_prompt();
    assert!(app.sudo_prompt().is_some());
}

#[test]
fn sudo_prompt_closes_when_the_phase_leaves_waiting_sudo() {
    let mut app = test_app();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.open_sudo_prompt();
    app.connection.disconnected();

    app.sync_sudo_prompt();

    assert!(app.sudo_prompt().is_none());
}

#[test]
fn official_connected_blocks_connect_and_backend_changes() {
    let mut app = test_app();
    app.backend = Backend::Official;
    app.installed = true;
    app.connection.reset(VpnState::Connected);
    let preference = app.preference;
    let epoch = app.connection.epoch();

    app.spawn_connect();
    app.cycle_backend();

    assert_eq!(app.state(), VpnState::Connected);
    assert_eq!(app.connection.epoch(), epoch);
    assert_eq!(app.preference, preference);
}

#[test]
fn stale_ssl_only_reply_clears_the_inflight_flag() {
    let mut app = test_app();
    app.ssl_only_inflight = true;
    let stale = app.connection.epoch().wrapping_sub(1);

    app.handle_msg(Msg::SslOnlyLoaded(stale, Ok(true)));

    assert!(!app.ssl_only_inflight);
    assert!(app.ssl_only.is_none());
}

#[test]
fn ssl_only_loads_once_per_config_page_visit() {
    let mut app = test_app();
    app.backend = Backend::Official;
    app.installed = true;
    app.connection.reset(VpnState::Disconnected);
    app.page = Page::Config;
    app.track_page_change();

    assert!(app.ssl_only_needs_load());

    // A failed attempt marks the visit as spent, so the run loop does not
    // retry several times per second.
    app.ssl_only_attempted = true;
    assert!(!app.ssl_only_needs_load());

    // Leaving and re-entering the page allows exactly one new attempt.
    app.page = Page::Profiles;
    app.track_page_change();
    assert!(!app.ssl_only_needs_load());
    app.page = Page::Config;
    app.track_page_change();
    assert!(app.ssl_only_needs_load());
}

#[test]
fn successful_quit_disconnect_reaps_the_child_and_exits() {
    let (mut app, pid) = app_with_connected_child();
    app.start_pending_quit(false);
    let epoch = app.connection.begin_disconnect();

    app.handle_msg(Msg::GpclientDisconnected(epoch, Ok(())));

    assert!(app.should_quit);
    assert!(app.pending_quit.is_none());
    assert!(!app.connection.has_child());
    assert!(exited(pid));
}

#[test]
fn child_death_during_disconnect_does_not_cancel_pending_quit() {
    let mut app = test_app();
    let child = Command::new("false").spawn().expect("spawn failing child");
    app.connection.start_gpclient(ChildGuard::new(child));
    app.connection.connected();
    app.start_pending_quit(false);
    let epoch = app.connection.begin_disconnect();

    for _ in 0..100 {
        app.reap_gpclient();
        if !app.connection.has_child() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    assert!(app.pending_quit.is_some());
    app.handle_msg(Msg::GpclientDisconnected(epoch, Ok(())));
    assert!(app.should_quit);
    assert!(app.pending_quit.is_none());
}

#[test]
fn pending_quit_clears_when_the_child_dies_at_the_prompt() {
    let mut app = test_app();
    let child = Command::new("false").spawn().expect("spawn failing child");
    app.connection.start_gpclient(ChildGuard::new(child));
    app.connection.connected();
    app.start_pending_quit(false);
    app.connection.begin_waiting_sudo(SudoAction::Quit, None);
    app.open_sudo_prompt();

    for _ in 0..100 {
        app.reap_gpclient();
        if app.pending_quit.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.sync_sudo_prompt();

    assert!(app.pending_quit.is_none());
    assert!(!app.should_quit);
    assert!(app.sudo_prompt().is_none());
}

#[test]
fn quit_and_disconnect_waits_for_an_existing_disconnect() {
    let (mut app, pid) = app_with_connected_child();
    let epoch = app.connection.begin_disconnect();

    app.quit_and_disconnect();

    assert!(app.pending_quit.is_some());
    assert_eq!(app.connection.operation_epoch(), epoch);

    app.handle_msg(Msg::GpclientDisconnected(epoch, Ok(())));

    assert!(app.should_quit);
    assert!(app.pending_quit.is_none());
    assert!(!app.connection.has_child());
    assert!(exited(pid));
}

#[test]
fn failed_quit_disconnect_keeps_the_child_and_reports_the_failure() {
    let (mut app, pid) = app_with_connected_child();
    app.start_pending_quit(false);
    let epoch = app.connection.begin_disconnect();

    app.handle_msg(Msg::GpclientDisconnected(
        epoch,
        Err("disconnect failed".to_string()),
    ));

    assert!(!app.should_quit);
    assert!(app.pending_quit.is_none());
    assert!(app.connection.has_child());
    assert!(app
        .error
        .as_deref()
        .is_some_and(|error| error.contains("disconnect failed")));
    app.connection.terminate_child();
    assert!(exited(pid));
}

#[test]
fn quit_disconnect_opens_a_quit_sudo_prompt_and_can_be_cancelled() {
    let (mut app, pid) = app_with_connected_child();
    app.start_pending_quit(false);
    let epoch = app.connection.begin_disconnect();

    app.handle_msg(Msg::GpclientDisconnected(
        epoch,
        Err("sudo: a password is required".to_string()),
    ));

    assert!(app.pending_quit.is_some());
    assert_eq!(app.connection.sudo_action(), Some(SudoAction::Quit));
    assert!(app.sudo_prompt().is_some());

    app.cancel_sudo_prompt();

    assert!(app.pending_quit.is_none());
    assert!(!app.should_quit);
    assert!(app.connection.has_child());
    app.connection.terminate_child();
    assert!(exited(pid));
}

#[test]
fn quit_anyway_terminates_the_tracked_child() {
    let (mut app, pid) = app_with_connected_child();

    app.quit_anyway();

    assert!(app.should_quit);
    assert!(!app.connection.has_child());
    assert!(exited(pid));
}

#[test]
fn a_cancelled_connect_result_never_looks_like_a_failure() {
    let mut app = test_app();
    app.backend = Backend::Official;
    let epoch = app.connection.begin_official_connect();

    app.handle_msg(Msg::ConnectDone(epoch, Err(AUTH_CANCELLED.to_string())));

    assert_eq!(app.state(), VpnState::Disconnected);
    assert!(app.error.is_none());
}

#[test]
fn signal_during_official_auth_waits_for_the_process_before_exiting() {
    let mut app = test_app();
    app.backend = Backend::Official;
    app.installed = true;
    let epoch = app.connection.begin_official_connect();

    app.shutdown_from_signal();

    assert!(!app.should_quit);
    assert!(app
        .pending_quit
        .as_ref()
        .is_some_and(|pending| pending.signal));
    assert!(app.connection.auth_cancel_reason().is_some());

    app.handle_msg(Msg::ConnectDone(epoch, Err(AUTH_CANCELLED.to_string())));

    assert!(app.should_quit);
    assert!(app.pending_quit.is_none());
    assert_eq!(app.state(), VpnState::Disconnected);
}

#[test]
fn signal_during_a_pending_sudo_quit_terminates_the_child_and_exits() {
    let (mut app, pid) = app_with_connected_child();
    app.start_pending_quit(false);
    let epoch = app.connection.begin_disconnect();
    app.handle_msg(Msg::GpclientDisconnected(
        epoch,
        Err("sudo: a password is required".to_string()),
    ));
    assert!(app.sudo_prompt().is_some());

    app.shutdown_from_signal();

    assert!(app.should_quit);
    assert!(app.sudo_prompt().is_none());
    assert!(!app.connection.has_child());
    assert!(exited(pid));
}

#[test]
fn signal_without_an_active_operation_exits_immediately() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);

    app.shutdown_from_signal();

    assert!(app.should_quit);
}

#[test]
fn free_backend_log_collection_runs_in_a_worker() {
    let mut app = test_app();
    app.backend = Backend::Gpclient;

    app.spawn_collect_log();

    assert!(app.log_collect_inflight);
}

#[test]
fn diagnostics_are_written_by_a_worker() {
    let mut app = test_app();

    app.write_diagnostics();

    assert!(app.diagnostics_inflight);
}

#[test]
fn diagnostics_results_are_delivered_through_messages() {
    let mut app = test_app();
    app.diagnostics_inflight = true;

    app.handle_msg(Msg::DiagnosticsDone(Ok(
        Path::new("/tmp/diagnostics.txt").to_path_buf()
    )));

    assert!(!app.diagnostics_inflight);
    assert!(app
        .notice()
        .is_some_and(|notice| notice.contains("diagnostics.txt")));

    app.diagnostics_inflight = true;
    app.handle_msg(Msg::DiagnosticsDone(Err(
        "cannot determine cache directory".to_string(),
    )));

    assert!(!app.diagnostics_inflight);
    assert_eq!(
        app.error.as_deref(),
        Some("cannot determine cache directory")
    );
}

#[test]
fn quit_anyway_from_a_snapshot_only_browser_phase_is_immediate() {
    let mut app = test_app();
    app.connection.reset(VpnState::WaitingBrowser);

    app.quit_anyway();

    assert!(app.should_quit);
    assert!(app.pending_quit.is_none());
}

#[test]
fn space_toggles_connect_and_disconnect_without_changing_c_and_d() {
    assert_eq!(
        VpnState::Connected.toggle_action(),
        crate::model::ToggleAction::Disconnect
    );
    for state in [
        VpnState::Disconnected,
        VpnState::Error,
        VpnState::Unknown,
        VpnState::NoBackend,
    ] {
        assert_eq!(
            state.toggle_action(),
            crate::model::ToggleAction::Connect,
            "Space should connect from {state:?}"
        );
    }
    for state in [
        VpnState::WaitingBrowser,
        VpnState::WaitingSudo,
        VpnState::Connecting,
        VpnState::Disconnecting,
    ] {
        assert_eq!(
            state.toggle_action(),
            crate::model::ToggleAction::Wait,
            "Space must not start a second operation from {state:?}"
        );
    }

    assert_eq!(
        crate::keymap::action_for(
            KeyEvent::from(KeyCode::Char(' ')),
            crate::model::Page::Status
        ),
        Some(crate::keymap::Action::ToggleConnect)
    );
    assert_eq!(
        crate::keymap::action_for(
            KeyEvent::from(KeyCode::Char('c')),
            crate::model::Page::Status
        ),
        Some(crate::keymap::Action::Connect)
    );
    assert_eq!(
        crate::keymap::action_for(
            KeyEvent::from(KeyCode::Char('d')),
            crate::model::Page::Status
        ),
        Some(crate::keymap::Action::Disconnect)
    );
}

#[test]
fn escape_on_the_status_page_never_quits() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.page = Page::Status;
    app.modal = Modal::None;

    assert!(!app.handle_key(KeyEvent::from(KeyCode::Esc)));
    assert!(!app.should_quit);
    assert_eq!(app.page, Page::Status);
}

#[test]
fn escape_from_settings_returns_to_profiles() {
    let mut app = test_app();
    app.page = Page::Config;

    assert!(!app.handle_key(KeyEvent::from(KeyCode::Esc)));
    assert_eq!(app.page, Page::Profiles);
}

#[test]
fn log_lines_are_stamped_with_local_time() {
    let mut app = test_app();
    app.logs.clear();
    app.push_log("hello world");

    let line = app.logs.back().expect("log line");
    assert!(line.ends_with(" hello world"), "{line:?}");
    let stamp = &line[..8];
    assert_eq!(stamp.as_bytes()[2], b':', "{line:?}");
    assert_eq!(stamp.as_bytes()[5], b':', "{line:?}");
    assert!(
        stamp
            .chars()
            .enumerate()
            .all(|(index, character)| index == 2 || index == 5 || character.is_ascii_digit()),
        "{line:?}"
    );
}

#[test]
fn a_snapshot_records_when_the_status_was_last_refreshed() {
    let mut app = test_app();
    assert!(app.refresh_age().is_none());

    app.connection.reset(VpnState::Disconnected);
    app.handle_msg(Msg::Snapshot(
        app.poll_epoch,
        app.connection.epoch(),
        snapshot("Disconnected", None),
    ));

    assert!(app.refresh_age().is_some());
}

#[test]
fn poll_interval_covers_every_state_on_the_status_and_other_pages() {
    assert_eq!(POLL_ACTIVE, std::time::Duration::from_secs(2));
    assert_eq!(POLL_IDLE_STATUS, std::time::Duration::from_secs(5));
    assert_eq!(POLL_IDLE, std::time::Duration::from_secs(15));

    // (state, interval on Status, interval on every other page)
    let cases = [
        (VpnState::NoBackend, POLL_IDLE_STATUS, POLL_IDLE),
        (VpnState::Disconnected, POLL_IDLE_STATUS, POLL_IDLE),
        (VpnState::WaitingBrowser, POLL_ACTIVE, POLL_ACTIVE),
        (VpnState::WaitingSudo, POLL_ACTIVE, POLL_ACTIVE),
        (VpnState::Connecting, POLL_ACTIVE, POLL_ACTIVE),
        (VpnState::Connected, POLL_ACTIVE, POLL_ACTIVE),
        (VpnState::Disconnecting, POLL_ACTIVE, POLL_ACTIVE),
        (VpnState::Error, POLL_IDLE_STATUS, POLL_IDLE),
        (VpnState::Unknown, POLL_IDLE_STATUS, POLL_IDLE),
    ];
    for (state, on_status, elsewhere) in cases {
        assert_eq!(
            poll_interval(state, Page::Status),
            on_status,
            "{state:?} on the status page"
        );
        for page in [Page::Profiles, Page::Config, Page::Logs] {
            assert_eq!(
                poll_interval(state, page),
                elsewhere,
                "{state:?} on {page:?}"
            );
        }
    }
}

#[test]
fn entering_the_status_page_requests_an_immediate_poll() {
    let mut app = test_app();
    app.poll_now = false;
    app.last_poll = std::time::Instant::now();

    app.page = Page::Profiles;
    app.track_page_change();
    assert!(!app.poll_now);

    app.page = Page::Logs;
    app.track_page_change();
    assert!(!app.poll_now);

    app.page = Page::Config;
    app.track_page_change();
    assert!(!app.poll_now);

    app.page = Page::Status;
    app.track_page_change();
    assert!(app.poll_now);
}

#[test]
fn the_first_config_page_visit_keeps_the_initial_poll_request() {
    let mut app = App::new(Config::default());
    assert_eq!(app.page, Page::Config);
    assert!(app.poll_now, "startup fetches a snapshot immediately");

    app.poll_now = false;
    app.track_page_change();

    assert!(!app.poll_now, "navigating to Config queues no extra poll");
}

#[test]
fn idle_polling_is_faster_on_the_status_page() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.poll_now = false;
    let six_seconds_ago = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(6))
        .expect("instant in the past");
    app.last_poll = six_seconds_ago;

    app.page = Page::Status;
    assert!(app.poll_due(true));

    app.page = Page::Profiles;
    assert!(!app.poll_due(true));
}

#[test]
fn entering_status_with_a_stale_interval_starts_only_one_poll() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.poll_now = false;
    app.page = Page::Profiles;
    app.last_page = Page::Profiles;
    app.last_poll = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(20))
        .expect("instant in the past");

    // A key handler changes the page, then the run loop checks again before
    // scheduling. The queued request must be consumed by the first poll.
    app.page = Page::Status;
    app.track_page_change();
    assert!(app.poll_now);
    assert!(app.poll_due(true));

    // spawn_refresh() clears the request and advances the cadence anchor.
    app.poll_now = false;
    app.poll_inflight = true;
    app.last_poll = std::time::Instant::now();
    assert!(!app.poll_due(true));

    app.poll_inflight = false;
    assert!(
        !app.poll_due(true),
        "no second poll after the immediate one"
    );
}

#[test]
fn an_in_flight_poll_is_not_duplicated_and_the_request_waits() {
    let mut app = test_app();
    app.connection.reset(VpnState::Disconnected);
    app.poll_now = true;
    app.poll_inflight = true;
    app.last_poll = std::time::Instant::now();

    assert!(!app.poll_due(true));
    assert!(app.poll_now, "the immediate request is kept for later");

    app.poll_inflight = false;
    assert!(!app.poll_due(false));
    assert!(app.poll_now, "the request waits out a pending quit");

    assert!(app.poll_due(true));
    assert!(!app.poll_now);
}
