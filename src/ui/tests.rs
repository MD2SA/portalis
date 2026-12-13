use super::*;
use crate::app::{App, Field, Modal, NoticeKind, SudoAction, SudoPrompt};
use crate::client::Backend;
use crate::config::{Config, Profile};
use crate::model::{Page, VpnState};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::Terminal;
use std::time::{Duration, Instant};

fn test_app() -> App {
    let mut config = Config::default();
    config
        .add_profile("default".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let mut app = App::new(config);
    // Keep the fixture independent of what happens to be installed on the
    // machine running the tests.
    app.installed = true;
    app.backend = Backend::Official;
    app.connection.reset(VpnState::Disconnected);
    app
}

fn status_app(state: VpnState) -> App {
    let mut app = test_app();
    app.connection.reset(state);
    app
}

fn render(app: &App, width: u16, height: u16) -> String {
    render_rows(app, width, height).concat()
}

fn render_rows(app: &App, width: u16, height: u16) -> Vec<String> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame, app)).unwrap();
    let cells: Vec<String> = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol().to_string())
        .collect();
    cells
        .chunks(width as usize)
        .map(|row| row.concat())
        .collect()
}

#[test]
fn renders_tabs_at_80x24() {
    let mut app = test_app();
    app.page = Page::Profiles;
    let text = render(&app, 80, 24);
    assert!(text.contains("Home"));
    assert!(text.contains("Servers"));
    assert!(text.contains("Logs"));
    assert!(!text.contains("Profiles"));
}

#[test]
fn home_is_a_standalone_card_without_the_tab_header() {
    let text = render(&test_app(), 80, 24);
    assert!(!text.contains("? help"), "{text}");
    assert!(text.contains("gp-tui"), "{text}");
    assert!(text.contains("Server address"), "{text}");
}

#[test]
fn renders_wide_layout_with_details() {
    let mut app = status_app(VpnState::Connected);
    app.details.ip = "10.22.32.92".to_string();
    let text = render(&app, 120, 40);
    assert!(text.contains("Details"));
    assert!(text.contains("10.22.32.92"));
}

#[test]
fn keeps_state_action_and_footer_visible_at_supported_sizes() {
    for (width, height) in [(60, 16), (80, 24), (120, 40)] {
        let app = status_app(VpnState::Disconnected);
        let rows = render_rows(&app, width, height);
        let text = rows.concat();
        assert!(
            text.contains("Disconnected"),
            "state missing at {width}x{height}"
        );
        assert!(
            text.contains("Connect"),
            "primary action missing at {width}x{height}"
        );
        let footer = rows.last().unwrap();
        assert!(
            footer.contains("? all keys") || footer.contains("? more"),
            "help hint missing at {width}x{height}: {footer:?}"
        );
        if width >= 80 {
            assert!(
                footer.contains("1/2/3 pages"),
                "page hint missing at {width}x{height}: {footer:?}"
            );
        }
        assert!(
            display_width(footer) <= width as usize,
            "footer overflows at {width}x{height}"
        );
    }
}

#[test]
fn error_action_uses_direct_logs_key() {
    let mut app = status_app(VpnState::Error);
    app.error = Some("gpclient exited with status 2".to_string());
    let text = render(&app, 100, 32);
    assert!(text.contains("Retry"));
    assert!(text.contains("3 logs"));
    assert!(!text.contains("[l] Logs"));
}

#[test]
fn help_reaches_final_content_at_common_sizes() {
    for (width, height) in [(60, 16), (80, 24), (100, 32), (120, 40)] {
        let mut app = test_app();
        app.modal = Modal::Help;
        let text = render(&app, width, height);
        assert!(
            text.contains("Pages"),
            "help pages missing at {width}x{height}"
        );
        assert!(
            text.contains("Servers"),
            "help server group missing at {width}x{height}"
        );
        assert!(
            text.contains("L load"),
            "help log keys missing at {width}x{height}"
        );
        assert!(
            text.contains("MFA stays in"),
            "help MFA note missing at {width}x{height}"
        );
        assert!(
            text.contains("Esc or ? to close"),
            "final help line missing at {width}x{height}"
        );
    }
}

#[test]
fn no_backend_and_error_states_are_semantically_distinct() {
    assert_eq!(state_hue(VpnState::Error), Color::Red);
    assert_ne!(state_hue(VpnState::NoBackend), state_hue(VpnState::Error));
    assert_ne!(state_dot(VpnState::NoBackend), state_dot(VpnState::Error));
}

#[test]
fn profiles_use_one_width_aware_row_on_narrow_terminals() {
    let mut app = test_app();
    app.page = Page::Profiles;
    app.installed = true;
    app.backend = Backend::Official;
    app.connection.reset(VpnState::Disconnected);
    app.cfg.profiles[0].name = "a-long-profile-name".to_string();
    let rows = render_rows(&app, 60, 16);
    let row = rows
        .iter()
        .find(|row| row.contains("a-long"))
        .expect("profile row should be visible");
    assert!(row.contains("vpn.example.com"));
    assert!(row.contains("auto"));
}

#[test]
fn footer_hints_fit_narrow_terminal_on_every_page() {
    for page in [Page::Status, Page::Profiles, Page::Config, Page::Logs] {
        let mut app = status_app(VpnState::Disconnected);
        app.page = page;
        let rows = render_rows(&app, 60, 16);
        let footer = rows.last().unwrap();
        assert!(
            display_width(footer) <= 60,
            "footer overflows on {page:?}: {footer:?}"
        );
        // Some pages cannot fit every hint at 60 columns; the overflow marker
        // must still point at the help overlay.
        assert!(
            footer.contains("? all keys") || footer.contains("? more"),
            "help hint missing on {page:?}: {footer:?}"
        );
    }
}

#[test]
fn notices_show_a_symbol_matching_their_severity() {
    let success_symbol = if ascii_mode() { "*" } else { "✓" };
    for (kind, symbol, message) in [
        (NoticeKind::Success, success_symbol, "Connected"),
        (NoticeKind::Info, "i", "Authentication cancelled"),
        (NoticeKind::Warning, "!", "Config warning"),
        (NoticeKind::Error, "x", "Disconnect failed"),
    ] {
        let mut app = status_app(VpnState::Disconnected);
        app.set_notice_kind(message, kind);
        let footer = render_rows(&app, 80, 24).pop().unwrap();
        assert!(
            footer.contains(symbol) && footer.contains(message),
            "notice {kind:?} should have {symbol:?}: {footer:?}"
        );
    }
}

#[test]
fn warns_when_terminal_is_too_small() {
    let app = test_app();
    let text = render(&app, 40, 10);
    assert!(text.contains("Terminal too small"));
}

#[test]
fn long_active_name_keeps_the_selected_profile_visible() {
    let mut app = test_app();
    app.page = Page::Profiles;
    app.installed = true;
    app.backend = Backend::Official;
    app.connection.reset(VpnState::Disconnected);
    for index in 0..19 {
        app.cfg
            .add_profile(format!("profile-{index:02}"), "vpn.example.com".to_string())
            .unwrap();
    }
    app.cfg
        .add_profile(
            format!("profile-19-{}", "x".repeat(200)),
            "vpn.example.com".to_string(),
        )
        .unwrap();
    app.profile_index = app.cfg.profiles.len() - 1;

    let rows = render_rows(&app, 60, 16);

    assert!(
        rows.iter().any(|row| row.contains("profile-19")),
        "selected profile was pushed off-screen by the active line"
    );
}

#[test]
fn renders_servers_page() {
    let mut app = test_app();
    app.page = Page::Profiles;
    let text = render(&app, 100, 30);
    assert!(text.contains("Servers"));
    assert!(text.contains("Active server:"));
    assert!(!text.contains("Profiles"));
}

#[test]
fn servers_page_shows_an_empty_state() {
    let mut app = test_app();
    app.cfg.profiles.clear();
    app.cfg.active.clear();
    app.page = Page::Profiles;
    app.modal = Modal::None;
    let text = render(&app, 80, 24);
    assert!(text.contains("No saved servers yet."));
    assert!(text.contains("Press n to create one, then fill the portal."));
}

#[test]
fn server_rows_show_the_type_when_width_allows() {
    let mut app = test_app();
    app.page = Page::Profiles;
    app.cfg.profiles[0].mode = crate::config::ConnectMode::Gateway;
    let wide = render_rows(&app, 100, 30);
    let row = wide
        .iter()
        .find(|row| row.contains("vpn.example.com"))
        .expect("server row");
    assert!(row.contains("Gateway"), "{row}");
    assert!(row.contains("auto"), "{row}");

    let narrow = render_rows(&app, 60, 16);
    let row = narrow
        .iter()
        .find(|row| row.contains("vpn.example.com"))
        .expect("server row");
    assert!(!row.contains("Gateway"), "{row}");
}

#[test]
fn renders_config_page_with_ssl_only() {
    let mut app = test_app();
    app.page = Page::Config;
    app.backend = Backend::Official;
    app.installed = true;
    app.connection.reset(VpnState::Disconnected);
    let text = render(&app, 100, 32);
    assert!(text.contains("Server settings"));
    assert!(text.contains("Connection"));
    assert!(text.contains("Identity"));
    assert!(text.contains("Backend"));
    assert!(text.contains("SSL-only"));
    assert!(text.contains("Portal"));
}

#[test]
fn server_settings_navigation_follows_the_grouped_row_order() {
    let mut app = test_app();
    app.page = Page::Config;
    app.modal = Modal::None;
    let mut seen = Vec::new();
    for _ in 0..7 {
        seen.push(app.config_index);
        press(&mut app, KeyCode::Char('j'));
    }
    assert_eq!(seen, vec![0, 2, 3, 4, 1, 5, 6]);
    assert_eq!(app.config_index, 0);
}

#[test]
fn about_hint_is_available_at_wide_terminals_on_every_page() {
    for page in [Page::Status, Page::Profiles, Page::Config, Page::Logs] {
        let mut app = status_app(VpnState::Disconnected);
        app.page = page;
        let footer = render_rows(&app, 120, 32).pop().unwrap();
        assert!(
            footer.contains("a about"),
            "about hint missing on {page:?} at 120 columns: {footer:?}"
        );
    }
}

#[test]
fn server_settings_keep_the_description_and_config_path_at_minimum_size() {
    let mut app = test_app();
    app.page = Page::Config;
    app.modal = Modal::None;
    let text = render(&app, 60, 16);
    assert!(text.contains("Server settings"));
    assert!(text.contains("Portal host"));
    assert!(text.contains("Saved in ~/.config/gp-tui/config.toml"));
}

#[test]
fn server_settings_descriptions_are_truncated_with_an_ellipsis() {
    let mut app = test_app();
    app.page = Page::Config;
    app.modal = Modal::None;
    app.config_index = 4;
    let text = render(&app, 60, 16);
    assert!(text.contains("Windows/Mac"), "{text}");
    assert!(
        text.contains('…') || text.contains("..."),
        "description should signal truncation: {text}"
    );
}

#[test]
fn config_sections_and_navigation_order_stay_in_sync() {
    let mut flattened = Vec::new();
    for (_, rows) in crate::app::CONFIG_SECTIONS {
        flattened.extend_from_slice(rows);
    }
    assert_eq!(flattened, crate::app::CONFIG_ROW_ORDER);
}

#[test]
fn renders_gateway_direct_settings() {
    let mut app = test_app();
    app.cfg.set_gateway("gateway.example.com".to_string());
    app.cfg.set_mode(crate::config::ConnectMode::Gateway);
    app.cfg.set_client_os(crate::config::ClientOs::Windows);
    app.page = Page::Config;
    let text = render(&app, 100, 32);
    assert!(text.contains("Mode"));
    assert!(text.contains("gateway only"));
    assert!(text.contains("Gateway"));
    assert!(text.contains("gateway.example.com"));
    assert!(text.contains("Client OS"));
    assert!(text.contains("Windows"));
}

#[test]
fn renders_logs_and_search_title() {
    let mut app = test_app();
    app.page = Page::Logs;
    app.logs.push_back("hello world".to_string());
    app.log_search = Some("hello".to_string());
    let text = render(&app, 100, 30);
    assert!(text.contains("Logs"));
    assert!(text.contains("hello"));
}

#[test]
fn renders_quit_modal() {
    let mut app = status_app(VpnState::Connected);
    app.modal = Modal::Quit;
    let text = render(&app, 100, 32);
    assert!(text.contains("Quit?"));
    assert!(text.contains("Disconnect and quit"));
}

#[test]
fn renders_profile_delete_modal() {
    let mut app = test_app();
    app.page = Page::Profiles;
    app.modal = Modal::DeleteProfile("default".to_string());
    let text = render(&app, 100, 32);
    assert!(text.contains("Delete server?"));
}

#[test]
fn renders_about_with_existing_information_at_supported_sizes() {
    for (width, height) in [(60, 16), (80, 24)] {
        let mut app = test_app();
        app.modal = Modal::About;
        let rows = render_rows(&app, width, height);
        let text = rows.concat();
        let version = format!("gp-tui v{}", env!("CARGO_PKG_VERSION"));
        assert!(
            text.contains(&version),
            "about version missing at {width}x{height}: {text}"
        );
        for expected in [
            "Unofficial TUI for GlobalProtect on Arch Linux.",
            "Backend:",
            "official globalprotect CLI",
            "Preference: auto",
            "MIT License.",
            "https://github.com/MD2SA/gp-arch",
            "Not affiliated with Palo Alto Networks.",
        ] {
            assert!(
                text.contains(expected),
                "about copy {expected:?} missing at {width}x{height}: {text}"
            );
        }
        let footer = rows.last().unwrap();
        assert!(footer.contains("a, Esc or ? close"), "{footer:?}");
    }
}

#[test]
fn about_opens_with_a_from_every_page_but_not_while_another_modal_is_active() {
    for page in [Page::Status, Page::Profiles, Page::Config, Page::Logs] {
        let mut app = status_app(VpnState::Disconnected);
        app.page = page;
        app.modal = Modal::None;
        press(&mut app, KeyCode::Char('a'));
        assert!(
            matches!(app.modal, Modal::About),
            "a must open About from {page:?}"
        );
    }

    let mut edit = status_app(VpnState::Disconnected);
    edit.page = Page::Config;
    edit.modal = Modal::Edit(Field::Portal);
    press(&mut edit, KeyCode::Char('a'));
    assert!(matches!(edit.modal, Modal::Edit(Field::Portal)));

    let mut search = status_app(VpnState::Disconnected);
    search.page = Page::Logs;
    search.modal = Modal::Search;
    press(&mut search, KeyCode::Char('a'));
    assert!(matches!(search.modal, Modal::Search));

    let mut help = status_app(VpnState::Disconnected);
    help.modal = Modal::Help;
    press(&mut help, KeyCode::Char('a'));
    assert!(matches!(help.modal, Modal::Help));
}

#[test]
fn about_closes_with_a_escape_and_question_mark_and_ignores_other_keys() {
    for close in [KeyCode::Char('a'), KeyCode::Esc, KeyCode::Char('?')] {
        let mut app = status_app(VpnState::Disconnected);
        app.modal = Modal::About;
        press(&mut app, close);
        assert!(
            matches!(app.modal, Modal::None),
            "{close:?} must close About"
        );
    }

    let mut app = status_app(VpnState::Disconnected);
    app.modal = Modal::About;
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.modal, Modal::About));
}

#[test]
fn renders_no_backend_setup() {
    let mut app = test_app();
    app.backend = Backend::None;
    app.installed = false;
    app.connection.reset(VpnState::NoBackend);
    let text = render(&app, 100, 30);
    assert!(text.contains("No GlobalProtect backend installed"));
}

#[test]
fn no_backend_setup_fits_minimum_terminal() {
    let mut app = test_app();
    app.backend = Backend::None;
    app.installed = false;
    app.connection.reset(VpnState::NoBackend);
    let text = render(&app, 60, 16);
    assert!(text.contains("No GlobalProtect backend installed"));
    assert!(text.contains("gp_install_arch.sh"));
    assert!(text.contains("globalprotect-openconnect"));
    assert!(text.contains("[2] Servers"));
}

#[test]
fn setup_action_stays_visible_with_long_note() {
    let mut app = test_app();
    app.backend = Backend::None;
    app.installed = false;
    app.connection.reset(VpnState::NoBackend);
    app.error =
        Some("backend 'official' is not installed; install it or choose another backend".repeat(3));
    let text = render(&app, 60, 16);
    assert!(text.contains("[2] Servers"));
}

#[test]
fn renders_sudo_modal_without_echoing_the_password() {
    let mut app = status_app(VpnState::WaitingSudo);
    let mut prompt = SudoPrompt::new();
    prompt.password = b"hunter2".to_vec();
    app.connection
        .begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    app.modal = Modal::Sudo(prompt);

    let text = render(&app, 80, 24);
    assert!(text.contains("sudo authentication"));
    assert!(text.contains("*******"));
    assert!(!text.contains("hunter2"));
    assert!(text.contains("[Enter] Authenticate"));
}

#[test]
fn sudo_modal_fits_minimum_terminal() {
    let mut app = status_app(VpnState::WaitingSudo);
    app.connection.begin_waiting_sudo(SudoAction::Quit, None);
    app.modal = Modal::Sudo(SudoPrompt::new());
    let text = render(&app, 60, 16);
    assert!(text.contains("sudo authentication"));
    assert!(text.contains("before quitting"));
    assert!(text.contains("[Esc] Cancel"));
}

#[test]
fn test_fixture_does_not_depend_on_host_backends() {
    let app = test_app();
    assert_eq!(app.backend, Backend::Official);
    assert!(app.installed);
    assert_eq!(app.state(), VpnState::Disconnected);
}

#[test]
fn destructive_modals_show_every_action_at_supported_sizes() {
    for (width, height) in [(60, 16), (80, 24)] {
        let mut quit = status_app(VpnState::Connected);
        quit.modal = Modal::Quit;
        let rows = render_rows(&quit, width, height);
        let text = rows.concat();
        for action in ["Disconnect and quit", "Quit anyway", "[Esc] Stay"] {
            assert!(
                text.contains(action),
                "quit action {action:?} missing at {width}x{height}"
            );
        }
        let footer = rows.last().unwrap();
        assert!(
            footer.contains("d disconnect and quit"),
            "quit modal footer missing at {width}x{height}: {footer:?}"
        );
        assert!(
            !footer.contains("Enter activate"),
            "page footer leaked under quit modal at {width}x{height}: {footer:?}"
        );

        let mut delete = status_app(VpnState::Disconnected);
        delete.page = Page::Profiles;
        delete.modal = Modal::DeleteProfile(
            "a-profile-with-a-name-long-enough-to-need-truncating".to_string(),
        );
        let rows = render_rows(&delete, width, height);
        let text = rows.concat();
        for action in ["[y] Delete server", "[n] / [Esc] Cancel"] {
            assert!(
                text.contains(action),
                "delete action {action:?} missing at {width}x{height}"
            );
        }
        let footer = rows.last().unwrap();
        assert!(
            footer.contains("y delete server"),
            "delete modal footer missing at {width}x{height}: {footer:?}"
        );
        assert!(
            !footer.contains("Enter activate"),
            "page footer leaked under delete modal at {width}x{height}: {footer:?}"
        );
    }
}

#[test]
fn footer_primary_hint_survives_at_supported_widths_for_every_page_and_modal() {
    for (width, height) in [(60, 16), (80, 24)] {
        for state in [
            VpnState::NoBackend,
            VpnState::Disconnected,
            VpnState::WaitingBrowser,
            VpnState::WaitingSudo,
            VpnState::Connecting,
            VpnState::Connected,
            VpnState::Disconnecting,
            VpnState::Error,
            VpnState::Unknown,
        ] {
            assert_primary_footer(&status_app(state), width, height);
        }

        for page in [Page::Status, Page::Profiles, Page::Config, Page::Logs] {
            let mut app = status_app(VpnState::Disconnected);
            app.page = page;
            assert_primary_footer(&app, width, height);
        }

        let mut quit = status_app(VpnState::Connected);
        quit.modal = Modal::Quit;
        assert_primary_footer(&quit, width, height);

        let mut delete = status_app(VpnState::Disconnected);
        delete.page = Page::Profiles;
        delete.modal = Modal::DeleteProfile("default".to_string());
        assert_primary_footer(&delete, width, height);

        let mut sudo = status_app(VpnState::WaitingSudo);
        sudo.modal = Modal::Sudo(SudoPrompt::new());
        assert_primary_footer(&sudo, width, height);

        let mut edit = status_app(VpnState::Disconnected);
        edit.page = Page::Config;
        edit.modal = Modal::Edit(Field::Portal);
        assert_primary_footer(&edit, width, height);

        let mut rename = status_app(VpnState::Disconnected);
        rename.page = Page::Profiles;
        rename.modal = Modal::RenameProfile;
        assert_primary_footer(&rename, width, height);

        let mut search = status_app(VpnState::Disconnected);
        search.page = Page::Logs;
        search.modal = Modal::Search;
        assert_primary_footer(&search, width, height);

        let mut help = status_app(VpnState::Disconnected);
        help.modal = Modal::Help;
        assert_eq!(logs::footer_hints(&help).first(), Some(&"Esc or ? close"));

        let mut about = status_app(VpnState::Disconnected);
        about.modal = Modal::About;
        assert_primary_footer(&about, width, height);
    }
}

#[test]
fn status_footer_primary_hint_tracks_the_current_state() {
    for (state, primary) in [
        (VpnState::Disconnected, "c connect"),
        (VpnState::Connected, "d disconnect"),
        (VpnState::Error, "c retry"),
        (VpnState::Unknown, "r refresh"),
        (VpnState::NoBackend, "2 servers"),
        (VpnState::WaitingBrowser, "Esc cancel auth"),
        (VpnState::WaitingSudo, "3 logs"),
    ] {
        let app = status_app(state);
        assert_eq!(
            logs::footer_hints(&app).first(),
            Some(&primary),
            "wrong primary hint for {state:?}"
        );
    }
}

#[test]
fn modal_footer_hints_replace_page_shortcuts() {
    let mut app = status_app(VpnState::Disconnected);
    app.page = Page::Profiles;
    for modal in [
        Modal::Quit,
        Modal::DeleteProfile("default".to_string()),
        Modal::Sudo(SudoPrompt::new()),
        Modal::Edit(Field::Portal),
        Modal::RenameProfile,
        Modal::Search,
        Modal::Help,
        Modal::About,
    ] {
        app.modal = modal;
        let hints = logs::footer_hints(&app);
        for page_hint in [
            "Enter activate",
            "n/R/D servers",
            "e settings",
            "1/2/3 pages",
            "j/k move/scroll",
        ] {
            assert!(
                !hints.contains(&page_hint),
                "page hint {page_hint:?} leaked into modal footer: {hints:?}"
            );
        }
    }
}

fn assert_primary_footer(app: &App, width: u16, height: u16) {
    let primary = logs::footer_hints(app)
        .into_iter()
        .next()
        .expect("footer must have at least one hint");
    let rows = render_rows(app, width, height);
    let footer = rows.last().unwrap();
    assert!(
        footer.contains(primary),
        "primary hint {primary:?} missing at {width}x{height}: {footer:?}"
    );
    assert!(
        display_width(footer) <= width as usize,
        "footer overflows at {width}x{height}: {footer:?}"
    );
}

#[test]
fn search_modal_shows_typed_text_cursor_and_match_count() {
    let mut app = test_app();
    app.page = Page::Logs;
    app.logs.push_back("alpha one".to_string());
    app.logs.push_back("beta".to_string());
    app.logs.push_back("alpha two".to_string());
    app.modal = Modal::Search;
    app.input = "alpha".to_string();

    let rows = render_rows(&app, 80, 24);
    let text = rows.concat();
    assert!(text.contains("Search: alpha"));
    assert!(text.contains(cursor()));
    assert!(text.contains("2 matches"));
    assert!(!rows.last().unwrap().contains("/ logs"));
    assert!(rows.last().unwrap().contains("Enter apply"));
}

#[test]
fn long_search_input_keeps_the_tail_and_cursor_visible() {
    let mut app = test_app();
    app.page = Page::Logs;
    app.modal = Modal::Search;
    app.input = format!("{}search-tail", "very-long-query-".repeat(8));

    let text = render(&app, 60, 16);
    assert!(text.contains("search-tail"));
    assert!(text.contains(cursor()));
}

#[test]
fn long_settings_value_keeps_the_tail_and_cursor_visible() {
    let mut app = test_app();
    app.page = Page::Config;
    app.modal = Modal::Edit(Field::Portal);
    app.input = format!("{}portal-tail.example", "very-long-portal-".repeat(8));

    let text = render(&app, 60, 16);
    assert!(text.contains("portal-tail.example"));
    assert!(text.contains(cursor()));
}

#[test]
fn long_rename_value_keeps_the_tail_and_cursor_visible() {
    let mut app = test_app();
    app.page = Page::Profiles;
    app.modal = Modal::RenameProfile;
    app.input = format!("{}rename-tail", "very-long-name-".repeat(8));

    let text = render(&app, 60, 16);
    assert!(text.contains("rename-tail"));
    assert!(text.contains(cursor()));
}

#[test]
fn unicode_width_is_used_for_truncation_padding_and_profile_rows() {
    assert_eq!(display_width("你好"), 4);
    assert_eq!(display_width("e\u{301}"), 1);

    let truncated = truncate("你好世界", 5);
    assert_eq!(display_width(&truncated), 5);
    if super::shared::ascii_mode() {
        assert_eq!(truncated, "你...");
    } else {
        assert!(truncated.starts_with("你好"));
        assert!(truncated.ends_with('…'));
    }

    let padded = pad_to("你好".to_string(), 6);
    assert_eq!(display_width(&padded), 6);

    let combined = truncate("e\u{301}cole", 4);
    if super::shared::ascii_mode() {
        assert_eq!(combined, "e\u{301}...");
    } else {
        assert_eq!(combined, "e\u{301}co…");
    }
    assert_eq!(display_width(&combined), 4);

    let emoji = truncate("😀😀😀", 4);
    assert!(display_width(&emoji) <= 4);

    let profile = Profile {
        name: "很长的配置名称with-emoji😀".to_string(),
        portal: "vpn.example.com".to_string(),
        gateway: String::new(),
        mode: crate::config::ConnectMode::Portal,
        client_os: crate::config::ClientOs::Linux,
        username: String::new(),
        backend: "auto".to_string(),
    };
    let row = profiles::profile_row(&profile, true, false, None, 50);
    assert!(row.width() <= 50);
}

#[test]
fn profiles_keep_the_selected_row_visible_when_the_list_overflows() {
    let mut config = Config::default();
    for index in 0..20 {
        config
            .add_profile(
                format!("profile-{index:02}"),
                format!("vpn{index}.example.com"),
            )
            .unwrap();
    }
    let mut app = App::new(config);
    app.installed = true;
    app.backend = Backend::Official;
    app.connection.reset(VpnState::Disconnected);
    app.page = Page::Profiles;
    app.profile_index = 19;

    let text = render(&app, 60, 16);
    assert!(text.contains("profile-19"));
    assert!(text.contains("/20"));
    assert!(!text.contains("profile-00"));
}

#[test]
fn status_error_color_is_consistent_across_setup_wide_and_narrow_layouts() {
    let mut setup = test_app();
    setup.backend = Backend::None;
    setup.installed = false;
    setup.connection.reset(VpnState::NoBackend);
    setup.error = Some("ZERRORZ".to_string());

    let mut wide = test_app();
    wide.error = Some("ZERRORZ".to_string());
    wide.connection.failed();

    let mut narrow = test_app();
    narrow.error = Some("ZERRORZ".to_string());
    narrow.connection.failed();

    let setup_color = error_color(&setup, 100, 30);
    let wide_color = error_color(&wide, 120, 40);
    let narrow_color = error_color(&narrow, 80, 24);

    assert!(setup_color.is_some());
    assert_eq!(setup_color, wide_color);
    assert_eq!(setup_color, narrow_color);
    assert_eq!(setup_color, Some(tint(Color::Red)));
}

fn error_color(app: &App, width: u16, height: u16) -> Option<Color> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .find(|cell| cell.symbol() == "Z")
        .map(|cell| cell.fg)
}

fn log_app(lines: &[String]) -> App {
    let mut app = test_app();
    app.page = Page::Logs;
    app.logs.clear();
    for line in lines {
        app.logs.push_back(line.clone());
    }
    app.log_follow = true;
    app.log_wrap = false;
    app.log_from_bottom = 0;
    app
}

fn numbered_logs(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("line {index:02}")).collect()
}

fn press(app: &mut App, code: KeyCode) {
    let _ = app.handle_key(KeyEvent::from(code));
}

fn press_ctrl(app: &mut App, character: char) {
    let _ = app.handle_key(KeyEvent::new(
        KeyCode::Char(character),
        KeyModifiers::CONTROL,
    ));
}

fn log_view(app: &App, width: u16, height: u16) -> logs::LogView {
    // The app reserves four header rows and one footer row.
    logs::log_view(
        app,
        ratatui::layout::Rect::new(0, 0, width, height.saturating_sub(5)),
    )
}

#[test]
fn pausing_follow_with_f_freezes_visible_logs_when_new_lines_arrive() {
    let lines = numbered_logs(30);
    let mut app = log_app(&lines);
    let following = render_rows(&app, 80, 24);
    assert!(following.concat().contains("Logs (following)"));

    press(&mut app, KeyCode::Char('f'));
    assert!(!app.log_follow);
    let paused = render_rows(&app, 80, 24);
    assert!(paused.concat().contains("Logs (paused)"));
    assert!(paused.concat().contains("line 29"));

    app.logs.push_back("line 30".to_string());
    app.logs.push_back("line 31".to_string());
    let after = render_rows(&app, 80, 24);
    let paused_content: Vec<String> = paused
        .iter()
        .skip(5)
        .take(17)
        .map(|row| row.chars().take(79).collect())
        .collect();
    let after_content: Vec<String> = after
        .iter()
        .skip(5)
        .take(17)
        .map(|row| row.chars().take(79).collect())
        .collect();
    assert_eq!(
        paused_content, after_content,
        "a paused log view must not move when new entries arrive"
    );
    assert!(!after.concat().contains("line 30"));

    press(&mut app, KeyCode::Char('f'));
    assert!(app.log_follow);
    assert!(render(&app, 80, 24).contains("line 31"));
}

#[test]
fn home_and_end_move_to_the_visual_extremes_and_clamp() {
    let lines = numbered_logs(50);
    let mut app = log_app(&lines);
    let bottom = log_view(&app, 80, 24);
    assert_eq!(bottom.offset, bottom.max_offset);

    press(&mut app, KeyCode::Home);
    assert!(!app.log_follow);
    let top = log_view(&app, 80, 24);
    assert_eq!(top.offset, 0);
    let text = render(&app, 80, 24);
    assert!(text.contains("line 00"));
    assert!(!text.contains("line 49"));

    press(&mut app, KeyCode::Up);
    assert_eq!(log_view(&app, 80, 24).offset, 0);

    press(&mut app, KeyCode::End);
    assert!(app.log_follow);
    let end = log_view(&app, 80, 24);
    assert_eq!(end.offset, end.max_offset);
    assert!(render(&app, 80, 24).contains("line 49"));

    press(&mut app, KeyCode::Down);
    assert!(app.log_follow);
    assert_eq!(log_view(&app, 80, 24).offset, end.max_offset);
}

#[test]
fn page_keys_move_a_full_page_and_ctrl_keys_move_half_a_page() {
    let lines = numbered_logs(100);
    let mut app = log_app(&lines);
    let max_offset = log_view(&app, 80, 24).max_offset;
    assert_eq!(max_offset, 83);

    press(&mut app, KeyCode::PageUp);
    assert!(!app.log_follow);
    let page_up = log_view(&app, 80, 24);
    assert_eq!(page_up.offset, max_offset - 20);

    press(&mut app, KeyCode::PageDown);
    assert!(app.log_follow);
    assert_eq!(log_view(&app, 80, 24).offset, max_offset);

    press_ctrl(&mut app, 'u');
    assert!(!app.log_follow);
    let half_up = log_view(&app, 80, 24);
    assert_eq!(half_up.offset, max_offset - 10);
    assert!(
        page_up.offset < half_up.offset,
        "page scrolling must move further than half-page scrolling"
    );

    press_ctrl(&mut app, 'd');
    assert!(app.log_follow);
    assert_eq!(log_view(&app, 80, 24).offset, max_offset);
}

#[test]
fn wrapped_logs_follow_and_scroll_by_visual_rows() {
    let lines: Vec<String> = (0..30)
        .map(|index| format!("line{index:02}-{}-END{index:02}", "x".repeat(80)))
        .collect();
    let mut app = log_app(&lines);
    app.log_wrap = true;

    let view = log_view(&app, 80, 24);
    assert_eq!(view.max_offset, 43);
    assert_eq!(view.offset, 43);
    assert!(render(&app, 80, 24).contains("END29"));

    press(&mut app, KeyCode::Up);
    assert!(!app.log_follow);
    let scrolled = log_view(&app, 80, 24);
    assert_eq!(scrolled.offset, 42);
    let text = render(&app, 80, 24);
    assert!(
        text.contains("line29"),
        "one Up must move exactly one visual row, not a whole logical line"
    );
    assert!(
        !text.contains("END29"),
        "the wrapped tail should have scrolled off"
    );
}

#[test]
fn wrapped_scroll_metrics_use_filtered_visual_rows() {
    let lines: Vec<String> = (0..20)
        .map(|index| {
            let marker = if index % 2 == 0 { "keep" } else { "drop" };
            format!("{marker}-{index:02}-{}", "x".repeat(80))
        })
        .collect();
    let mut app = log_app(&lines);
    app.log_wrap = true;
    app.log_search = Some("keep".to_string());

    let view = log_view(&app, 80, 24);
    assert_eq!(view.max_offset, 3);
    assert_eq!(view.offset, 3);
    let text = render(&app, 80, 24);
    assert!(text.contains("Logs — search: keep"));
    assert!(text.contains("keep-18"));
}

#[test]
fn status_shows_one_filled_primary_action() {
    let text = render(&status_app(VpnState::Disconnected), 80, 24);
    assert!(text.contains("Connect"));
    assert!(text.contains("2 Servers"));
    assert!(!text.contains("[2] Servers"));
    assert!(!text.contains("[r] Refresh"));
}

#[test]
fn backend_details_are_a_single_secondary_line() {
    let text = render(&status_app(VpnState::Disconnected), 120, 40);
    let expected = format!("official{}pref auto", separator());
    assert!(text.contains(&expected), "{text}");
    assert!(!text.contains("Backend:"));
    assert!(!text.contains("Helper:"));
    assert!(!text.contains("Agent:"));
}

#[test]
fn unknown_state_reports_the_age_of_the_last_update() {
    let mut app = status_app(VpnState::Unknown);
    app.last_snapshot = Some(Instant::now() - Duration::from_secs(12));
    let text = render(&app, 80, 24);
    assert!(text.contains("last update 12s ago"), "{text}");
}

#[test]
fn narrow_footer_marks_hints_that_do_not_fit() {
    let mut app = status_app(VpnState::Disconnected);
    app.page = Page::Profiles;
    let footer = render_rows(&app, 60, 16).pop().unwrap();
    assert!(footer.contains("? more"), "{footer:?}");
    assert!(display_width(&footer) <= 60, "{footer:?}");
}

#[test]
fn wide_footer_does_not_show_the_overflow_marker() {
    for page in [Page::Status, Page::Profiles, Page::Config, Page::Logs] {
        let mut app = status_app(VpnState::Disconnected);
        app.page = page;
        let footer = render_rows(&app, 120, 40).pop().unwrap();
        assert!(
            !footer.contains("more"),
            "unexpected marker on {page:?}: {footer:?}"
        );
    }
}

#[test]
fn busy_states_show_a_spinner_instead_of_please_wait() {
    let app = status_app(VpnState::Connecting);
    let text = render(&app, 80, 24);
    assert!(text.contains("Working"), "{text}");
    assert!(!text.contains("Please wait"));
}
