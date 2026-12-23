use super::*;

#[test]
fn sudo_required_opens_the_prompt_and_errors_keep_it_open() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        }],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Opened);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.kind, PromptKind::Sudo);
    assert_eq!(prompt.purpose, SudoPurpose::Connect);
    assert!(prompt.password.is_empty());
    assert!(!prompt.busy);

    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoAuthFailed(
            "incorrect password".to_string(),
        )],
        &mut logs,
    );
    assert_eq!(change, PromptChange::None);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.error.as_deref(), Some("incorrect password"));
    assert!(!prompt.busy);

    assert_eq!(
        events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[],
            &mut logs,
        ),
        PromptChange::None
    );
    assert_eq!(
        events.prompt.as_ref().unwrap().error.as_deref(),
        Some("incorrect password")
    );
}

#[test]
fn password_required_opens_the_vpn_password_prompt() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    let change = events.apply_update(
        VpnState::WaitingBrowser,
        None,
        &[
            EngineEvent::AuthStarted,
            EngineEvent::PasswordRequired,
            EngineEvent::StateChanged(VpnState::WaitingBrowser),
        ],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Opened);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.kind, PromptKind::VpnPassword);
    assert!(prompt.password.is_empty());
    assert!(!prompt.busy);
    assert_eq!(
        events.apply_update(
            VpnState::WaitingBrowser,
            None,
            &[],
            &mut LogBuffer::default(),
        ),
        PromptChange::None
    );
    assert_eq!(
        events.prompt.as_ref().unwrap().kind,
        PromptKind::VpnPassword
    );

    let change = events.apply_update(
        VpnState::Disconnected,
        None,
        &[
            EngineEvent::StateChanged(VpnState::Disconnected),
            EngineEvent::Disconnected,
        ],
        &mut logs,
    );
    assert_eq!(change, PromptChange::Closed);
    assert!(events.prompt.is_none());
}

#[test]
fn vpn_password_prompt_titles_browser_waiting_as_password() {
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, false, true),
        "Waiting for password"
    );
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, false, false),
        VpnState::WaitingBrowser.label()
    );
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, true, true),
        "Cancelling…"
    );
    assert_eq!(
        state_title_label_for(VpnState::Connecting, false, true),
        "Connecting"
    );
}

#[test]
fn poll_only_waiting_sudo_opens_a_prompt() {
    let mut events = HomeEvents::default();
    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Disconnect),
        &[],
        &mut LogBuffer::default(),
    );

    assert_eq!(change, PromptChange::Opened);
    assert_eq!(
        events.prompt.as_ref().unwrap().purpose,
        SudoPurpose::Disconnect
    );
}

#[test]
fn leaving_waiting_sudo_closes_the_prompt() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        }],
        &mut logs,
    );

    let change = events.apply_update(
        VpnState::Connected,
        None,
        &[
            EngineEvent::StateChanged(VpnState::Connected),
            EngineEvent::Connected,
        ],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Closed);
    assert!(events.prompt.is_none());
    assert_eq!(
        logs.merged().last().map(|entry| entry.text.as_str()),
        Some("Tunnel connected")
    );
}
