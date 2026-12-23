use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    SessionConflict,
    ServerUnavailable,
    TlsCertificate,
    WrongCredentials,
    SignInRejected,
    SignInTimedOut,
    ClientNotResponding,
    AuthorizationDismissed,
    NoBackend,
    OwnMessage,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureAction {
    SwitchToGpclient,
}

impl FailureAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::SwitchToGpclient => "Switch to gpclient",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub summary: String,
    pub detail: Option<String>,
    pub action: Option<FailureAction>,
}

impl Failure {
    pub fn unknown(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::Unknown, detail)
    }

    pub fn local(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::OwnMessage,
            summary: capitalize_first(message.into().trim()),
            detail: None,
            action: None,
        }
    }

    pub fn session_conflict(detail: impl Into<String>, gpclient_available: bool) -> Self {
        let base = summary_for(FailureKind::SessionConflict);
        let summary = if gpclient_available {
            base.to_string()
        } else {
            format!("{base} Ask other users to sign out, or restart the computer.")
        };
        let action = gpclient_available.then_some(FailureAction::SwitchToGpclient);
        Self::typed(FailureKind::SessionConflict, summary, detail, action)
    }

    pub fn server_unavailable(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::ServerUnavailable, detail)
    }

    pub fn tls_certificate(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::TlsCertificate, detail)
    }

    pub fn wrong_credentials(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::WrongCredentials, detail)
    }

    pub fn sign_in_rejected(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::SignInRejected, detail)
    }

    pub fn sign_in_timed_out(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::SignInTimedOut, detail)
    }

    pub fn client_not_responding(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::ClientNotResponding, detail)
    }

    pub fn authorization_not_granted(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::AuthorizationDismissed, detail)
    }

    pub fn no_backend(detail: impl Into<String>) -> Self {
        Self::of_kind(FailureKind::NoBackend, detail)
    }

    pub fn from_output(output: &str) -> Self {
        Self::from_output_with_detail(output, output)
    }

    pub fn from_output_with_detail(output: &str, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        match classify_output(output) {
            FailureKind::Unknown => Self::unknown(detail),
            FailureKind::SessionConflict => Self::session_conflict(detail, false),
            kind => Self::of_kind(kind, detail),
        }
    }

    pub fn for_disconnect(mut self) -> Self {
        if self.kind == FailureKind::Unknown {
            self.summary = "Could not disconnect from the VPN.".to_string();
        }
        self
    }

    pub fn technical_text(&self) -> &str {
        self.detail.as_deref().unwrap_or(&self.summary)
    }

    fn of_kind(kind: FailureKind, detail: impl Into<String>) -> Self {
        Self::typed(kind, summary_for(kind).to_string(), detail, None)
    }

    fn typed(
        kind: FailureKind,
        summary: String,
        detail: impl Into<String>,
        action: Option<FailureAction>,
    ) -> Self {
        Self {
            kind,
            summary,
            detail: non_empty(detail.into()),
            action,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.technical_text())
    }
}

fn summary_for(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::SessionConflict => {
            "The VPN client is already in use on this computer, maybe by another user."
        }
        FailureKind::ServerUnavailable => {
            "Could not reach the VPN server. Check the server address and your network."
        }
        FailureKind::TlsCertificate => {
            "The VPN server certificate is not trusted. Update the system certificates or ask your IT team."
        }
        FailureKind::WrongCredentials => "Wrong username or password. Check both and try again.",
        FailureKind::SignInRejected => "The server did not accept the sign-in. Try again.",
        FailureKind::SignInTimedOut => "Sign-in timed out. Try again.",
        FailureKind::ClientNotResponding => {
            "The VPN client is not responding. Try again or restart the computer."
        }
        FailureKind::AuthorizationDismissed => {
            "Authorization was not granted. Connect again and approve the prompt."
        }
        FailureKind::NoBackend => {
            "No VPN client is installed. Install the official client or globalprotect-openconnect."
        }
        FailureKind::OwnMessage | FailureKind::Unknown => "Could not connect to the VPN.",
    }
}

fn capitalize_first(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut output = String::with_capacity(value.len());
    output.extend(first.to_uppercase());
    output.push_str(chars.as_str());
    output
}

fn non_empty(detail: String) -> Option<String> {
    (!detail.trim().is_empty()).then_some(detail)
}

// Patterns come from openconnect/gpclient output, gpclient log parsing and messages generated in this repo.
pub fn classify_output(output: &str) -> FailureKind {
    let lower = output.to_ascii_lowercase();
    if lower.contains("already established from this linux system")
        || lower.contains("connection is already established")
    {
        return FailureKind::SessionConflict;
    }
    if lower.contains("polkit authorization was dismissed")
        || lower.contains("polkit did not authorize")
        || lower.contains("authorization was dismissed")
        || lower.contains("authorization was not granted")
    {
        return FailureKind::AuthorizationDismissed;
    }
    if is_tls_certificate_error(&lower) {
        return FailureKind::TlsCertificate;
    }
    if is_wrong_credentials(&lower) {
        return FailureKind::WrongCredentials;
    }
    if is_sign_in_rejected(&lower) {
        return FailureKind::SignInRejected;
    }
    if is_sign_in_timeout(&lower) {
        return FailureKind::SignInTimedOut;
    }
    if is_server_unavailable(&lower) {
        return FailureKind::ServerUnavailable;
    }
    if lower.contains("no usable backend")
        || lower.contains("no vpn backend")
        || lower.contains("backend not installed")
        || lower.contains("globalprotect: command not found")
        || lower.contains("gpclient: command not found")
        || lower.contains("gpauth: command not found")
    {
        return FailureKind::NoBackend;
    }
    FailureKind::Unknown
}

fn is_tls_certificate_error(lower: &str) -> bool {
    [
        "certificate verify failed",
        "certificate verification failed",
        "unable to get local issuer certificate",
        "self signed certificate",
        "self-signed certificate",
        "ssl certificate problem",
        "certificate has expired",
        "certificate is not yet valid",
        "certificate does not match",
        "x509: certificate",
        "the server's certificate could not be verified",
        "invalid peer certificate: unknownissuer",
        "failed to verify tls certificate",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

fn is_wrong_credentials(lower: &str) -> bool {
    [
        "invalid username or password",
        "incorrect username or password",
        "wrong username or password",
        "username or password is incorrect",
        "invalid password",
        "incorrect password",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

fn is_sign_in_rejected(lower: &str) -> bool {
    [
        "authentication failed",
        "failed to authenticate",
        "invalid credentials",
        "login failed",
        "sign-in failed",
        "cookie rejected",
        "cookie is invalid",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

fn is_sign_in_timeout(lower: &str) -> bool {
    [
        "authentication timed out",
        "authentication timeout",
        "sign-in timed out",
        "sign in timed out",
        "login timed out",
        "timed out waiting for authentication",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

fn is_server_unavailable(lower: &str) -> bool {
    [
        "could not resolve host",
        "could not resolve hostname",
        "name or service not known",
        "temporary failure in name resolution",
        "nodename nor servname",
        "no such host",
        "connection refused",
        "network is unreachable",
        "no route to host",
        "connection timed out",
        "gateway not found",
        "portal not found",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

#[cfg(test)]
mod tests;
