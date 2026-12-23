use super::*;

#[test]
fn classifies_known_outputs_without_guessing_unknown_ones() {
    assert_eq!(
        classify_output(
            "Unable to establish a new GlobalProtect connection as a GlobalProtect connection is already established from this Linux system by the same user or another user."
        ),
        FailureKind::SessionConflict
    );
    assert_eq!(
        classify_output("Could not resolve host: vpn.example.com"),
        FailureKind::ServerUnavailable
    );
    assert_eq!(
        classify_output("connect: Connection refused"),
        FailureKind::ServerUnavailable
    );
    assert_eq!(
        classify_output("SSL certificate problem: self signed certificate"),
        FailureKind::TlsCertificate
    );
    assert_eq!(
        classify_output("Certificate verify failed"),
        FailureKind::TlsCertificate
    );
    assert_eq!(
        classify_output(
            "[2026-12-23T15:31:01Z ERROR rustls_platform_verifier::verification::others] failed to verify TLS certificate: invalid peer certificate: UnknownIssuer"
        ),
        FailureKind::TlsCertificate
    );
    assert_eq!(
        classify_output(
            "Failed to connect portal with prelogin: The server's certificate could not be verified: https://127.0.0.1:43717"
        ),
        FailureKind::TlsCertificate
    );
    assert_eq!(
        classify_output("Invalid username or password"),
        FailureKind::WrongCredentials
    );
    assert_eq!(
        classify_output("Wrong username or password"),
        FailureKind::WrongCredentials
    );
    assert_eq!(
        classify_output("Gateway login failed"),
        FailureKind::SignInRejected
    );
    assert_eq!(
        classify_output("Authentication failed for user alice"),
        FailureKind::SignInRejected
    );
    assert_eq!(
        classify_output("Failed to authenticate"),
        FailureKind::SignInRejected
    );
    assert_eq!(
        classify_output("invalid credentials"),
        FailureKind::SignInRejected
    );
    assert_eq!(
        classify_output("Authentication timed out"),
        FailureKind::SignInTimedOut
    );
    assert_eq!(
        classify_output("Polkit authorization was dismissed"),
        FailureKind::AuthorizationDismissed
    );
    assert_eq!(
        classify_output("Polkit did not authorize the Portalis helper"),
        FailureKind::AuthorizationDismissed
    );
    assert_eq!(
        classify_output("no usable backend for 'auto'"),
        FailureKind::NoBackend
    );
    assert_eq!(classify_output("auth failed"), FailureKind::Unknown);
    assert_eq!(classify_output("something broke"), FailureKind::Unknown);
    assert_eq!(
        classify_output("pgrep timed out"),
        FailureKind::Unknown,
        "an unrelated timeout is not a sign-in timeout"
    );
    assert_eq!(
        classify_output("certificate: file is missing or not allowed"),
        FailureKind::Unknown,
        "a missing client certificate file is not a TLS verification error"
    );
    assert_eq!(
        classify_output("No such file or directory"),
        FailureKind::Unknown
    );
}

#[test]
fn unknown_detail_keeps_the_original_text_under_a_generic_summary() {
    let failure = Failure::from_output("something unexpected from the CLI");
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not connect to the VPN.");
    assert_eq!(
        failure.detail.as_deref(),
        Some("something unexpected from the CLI")
    );
    assert_eq!(failure.action, None);
    assert_eq!(
        failure.technical_text(),
        "something unexpected from the CLI"
    );
}

#[test]
fn session_conflict_offers_the_switch_only_when_gpclient_is_installed() {
    let raw = "Unable to establish a new GlobalProtect connection";
    let with_gpclient = Failure::session_conflict(raw, true);
    assert_eq!(with_gpclient.kind, FailureKind::SessionConflict);
    assert_eq!(
        with_gpclient.summary,
        "The VPN client is already in use on this computer, maybe by another user."
    );
    assert_eq!(with_gpclient.action, Some(FailureAction::SwitchToGpclient));
    assert_eq!(with_gpclient.detail.as_deref(), Some(raw));

    let without_gpclient = Failure::session_conflict(raw, false);
    assert_eq!(without_gpclient.kind, FailureKind::SessionConflict);
    assert_eq!(
        without_gpclient.summary,
        "The VPN client is already in use on this computer, maybe by another user. Ask other users to sign out, or restart the computer."
    );
    assert_eq!(without_gpclient.action, None);
    assert_eq!(without_gpclient.detail.as_deref(), Some(raw));
}

#[test]
fn typed_failures_keep_the_raw_detail() {
    let cases = [
        (
            Failure::server_unavailable("raw unreachable"),
            FailureKind::ServerUnavailable,
        ),
        (
            Failure::tls_certificate("raw certificate"),
            FailureKind::TlsCertificate,
        ),
        (
            Failure::wrong_credentials("raw invalid login"),
            FailureKind::WrongCredentials,
        ),
        (
            Failure::sign_in_rejected("raw rejected login"),
            FailureKind::SignInRejected,
        ),
        (
            Failure::sign_in_timed_out("raw timeout"),
            FailureKind::SignInTimedOut,
        ),
        (
            Failure::client_not_responding("raw client timeout"),
            FailureKind::ClientNotResponding,
        ),
        (
            Failure::authorization_not_granted("raw polkit"),
            FailureKind::AuthorizationDismissed,
        ),
        (
            Failure::no_backend("raw missing backend"),
            FailureKind::NoBackend,
        ),
    ];
    for (failure, kind) in cases {
        assert_eq!(failure.kind, kind);
        assert_eq!(failure.action, None);
        assert!(!failure.summary.is_empty());
        assert!(failure.summary.len() < 150);
        assert!(failure
            .detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with("raw ")));
    }
}

#[test]
fn classified_output_uses_the_kind_summary_and_original_detail() {
    let wrong = Failure::from_output("Invalid username or password");
    assert_eq!(wrong.kind, FailureKind::WrongCredentials);
    assert_eq!(
        wrong.summary,
        "Wrong username or password. Check both and try again."
    );
    assert_eq!(
        wrong.detail.as_deref(),
        Some("Invalid username or password")
    );

    let rejected = Failure::from_output("Authentication failed");
    assert_eq!(rejected.kind, FailureKind::SignInRejected);
    assert_eq!(
        rejected.summary,
        "The server did not accept the sign-in. Try again."
    );
    assert_eq!(rejected.detail.as_deref(), Some("Authentication failed"));
}

#[test]
fn local_messages_are_their_own_summary_without_detail() {
    let failure = Failure::local("gpclient process 42 survived cancellation");
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(failure.summary, "Gpclient process 42 survived cancellation");
    assert_eq!(failure.detail, None);
    assert_eq!(failure.action, None);
    assert_eq!(
        failure.technical_text(),
        "Gpclient process 42 survived cancellation"
    );

    let already_capitalized = Failure::local("Password sign-in needs a username.");
    assert_eq!(
        already_capitalized.summary,
        "Password sign-in needs a username."
    );
}

#[test]
fn disconnect_failures_get_a_disconnect_summary_unless_a_specific_kind_applies() {
    let unknown = Failure::unknown("raw socket closed")
        .for_disconnect()
        .for_disconnect();
    assert_eq!(unknown.kind, FailureKind::Unknown);
    assert_eq!(unknown.summary, "Could not disconnect from the VPN.");
    assert_eq!(unknown.detail.as_deref(), Some("raw socket closed"));

    let specific = Failure::client_not_responding("gpclient disconnect timed out").for_disconnect();
    assert_eq!(specific.kind, FailureKind::ClientNotResponding);
    assert_eq!(
        specific.summary,
        "The VPN client is not responding. Try again or restart the computer."
    );
}

#[test]
fn action_labels_are_short_plain_text() {
    assert_eq!(
        FailureAction::SwitchToGpclient.label(),
        "Switch to gpclient"
    );
}
