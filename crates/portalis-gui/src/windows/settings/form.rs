use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Field {
    Portal,
    Username,
    Gateway,
    HipScript,
    Certificate,
    SslKey,
    ClientVersion,
    Mtu,
    DpdInterval,
    ReconnectTimeout,
    LocalHostname,
    Interface,
    VpncScript,
    ExtraArgs,
}

impl Field {
    pub(super) const ALL: [Field; 14] = [
        Field::Portal,
        Field::Username,
        Field::Gateway,
        Field::HipScript,
        Field::Certificate,
        Field::SslKey,
        Field::ClientVersion,
        Field::Mtu,
        Field::DpdInterval,
        Field::ReconnectTimeout,
        Field::LocalHostname,
        Field::Interface,
        Field::VpncScript,
        Field::ExtraArgs,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Field::Portal => "Portal",
            Field::Username => "User",
            Field::Gateway => "Gateway",
            Field::HipScript => "HIP script",
            Field::Certificate => "Client certificate",
            Field::SslKey => "Private key",
            Field::ClientVersion => "Client version",
            Field::Mtu => "MTU",
            Field::DpdInterval => "DPD interval",
            Field::ReconnectTimeout => "Reconnect timeout",
            Field::LocalHostname => "Local hostname",
            Field::Interface => "Tunnel interface",
            Field::VpncScript => "VPNC script",
            Field::ExtraArgs => "Extra arguments",
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Field::Portal => "connection-portal",
            Field::Username => "connection-user",
            Field::Gateway => "connection-gateway",
            Field::HipScript => "hip-script",
            Field::Certificate => "auth-certificate",
            Field::SslKey => "auth-ssl-key",
            Field::ClientVersion => "auth-client-version",
            Field::Mtu => "openconnect-mtu",
            Field::DpdInterval => "openconnect-dpd",
            Field::ReconnectTimeout => "openconnect-reconnect",
            Field::LocalHostname => "openconnect-local-hostname",
            Field::Interface => "openconnect-interface",
            Field::VpncScript => "openconnect-vpnc-script",
            Field::ExtraArgs => "openconnect-extra-args",
        }
    }

    pub(super) fn placeholder(self) -> &'static str {
        match self {
            Field::Portal => "vpn.example.com",
            Field::Username => "Optional username",
            Field::Gateway => "Empty uses the portal host",
            Field::HipScript => "Empty uses gpclient's built-in report",
            Field::Certificate => "/path/to/client.p12 or client.pem",
            Field::SslKey => "Only for a PEM certificate",
            Field::ClientVersion => "Backend default, e.g. 6.2.4-49",
            Field::Mtu => "Default",
            Field::DpdInterval => "Server default",
            Field::ReconnectTimeout => "300",
            Field::LocalHostname => "my-laptop",
            Field::Interface => "tun0",
            Field::VpncScript => "/usr/libexec/gpclient/vpnc-script",
            Field::ExtraArgs => "--hidpi",
        }
    }

    pub(super) fn tab(self) -> ServerTab {
        match self {
            Field::Portal
            | Field::Username
            | Field::Gateway
            | Field::Mtu
            | Field::DpdInterval
            | Field::ReconnectTimeout
            | Field::LocalHostname
            | Field::Interface
            | Field::VpncScript
            | Field::ExtraArgs => ServerTab::Connection,
            Field::HipScript => ServerTab::Hip,
            Field::Certificate | Field::SslKey | Field::ClientVersion => ServerTab::Authentication,
        }
    }

    pub(super) fn from_connection_field(field: ConnectionField) -> Self {
        match field {
            ConnectionField::Portal => Field::Portal,
            ConnectionField::Gateway => Field::Gateway,
            ConnectionField::Option(field) => match field {
                OptionField::HipScript => Field::HipScript,
                OptionField::Certificate => Field::Certificate,
                OptionField::SslKey => Field::SslKey,
                OptionField::ClientVersion => Field::ClientVersion,
                OptionField::Mtu => Field::Mtu,
                OptionField::DpdInterval => Field::DpdInterval,
                OptionField::ReconnectTimeout => Field::ReconnectTimeout,
                OptionField::LocalHostname => Field::LocalHostname,
                OptionField::Interface => Field::Interface,
                OptionField::VpncScript => Field::VpncScript,
                OptionField::ExtraArgs => Field::ExtraArgs,
            },
        }
    }
}

pub(super) struct ConnectionForm {
    portal: TextField,
    username: TextField,
    gateway: TextField,
    pub(super) mode: ConnectMode,
    pub(super) client_os: ClientOs,
    pub(super) backend: BackendPreference,
    pub(super) hip: bool,
    hip_script: TextField,
    certificate: TextField,
    ssl_key: TextField,
    pub(super) ignore_tls_errors: bool,
    client_version: TextField,
    mtu: TextField,
    dpd_interval: TextField,
    reconnect_timeout: TextField,
    pub(super) no_dtls: bool,
    pub(super) disable_ipv6: bool,
    pub(super) no_xmlpost: bool,
    local_hostname: TextField,
    interface: TextField,
    vpnc_script: TextField,
    pub(super) csc: CscMode,
    pub(super) verbose: bool,
    pub(super) browser: AuthBrowser,
    pub(super) fix_openssl: bool,
    pub(super) auth_method: AuthMethod,
    extra_args: TextField,
    pub(super) selected_gateway: String,
}

impl ConnectionForm {
    pub(super) fn from_draft(draft: ConnectionDraft) -> Self {
        let options = draft.options;
        Self {
            portal: TextField::new(draft.portal),
            username: TextField::new(draft.username),
            gateway: TextField::new(draft.gateway),
            mode: draft.mode,
            client_os: draft.client_os,
            backend: draft.backend,
            hip: options.hip,
            hip_script: TextField::new(options.hip_script),
            certificate: TextField::new(options.certificate),
            ssl_key: TextField::new(options.ssl_key),
            ignore_tls_errors: options.ignore_tls_errors,
            client_version: TextField::new(options.client_version),
            mtu: TextField::new(options.mtu),
            dpd_interval: TextField::new(options.dpd_interval),
            reconnect_timeout: TextField::new(options.reconnect_timeout),
            no_dtls: options.no_dtls,
            disable_ipv6: options.disable_ipv6,
            no_xmlpost: options.no_xmlpost,
            local_hostname: TextField::new(options.local_hostname),
            interface: TextField::new(options.interface),
            vpnc_script: TextField::new(options.vpnc_script),
            csc: options.csc,
            verbose: options.verbose,
            browser: options.browser,
            fix_openssl: options.fix_openssl,
            auth_method: options.auth_method,
            extra_args: TextField::new(options.extra_args),
            selected_gateway: options.selected_gateway,
        }
    }

    pub(super) fn apply_draft(&mut self, draft: ConnectionDraft) {
        let options = draft.options;
        self.portal.set(draft.portal);
        self.username.set(draft.username);
        self.gateway.set(draft.gateway);
        self.mode = draft.mode;
        self.client_os = draft.client_os;
        self.backend = draft.backend;
        self.hip = options.hip;
        self.hip_script.set(options.hip_script);
        self.certificate.set(options.certificate);
        self.ssl_key.set(options.ssl_key);
        self.ignore_tls_errors = options.ignore_tls_errors;
        self.client_version.set(options.client_version);
        self.mtu.set(options.mtu);
        self.dpd_interval.set(options.dpd_interval);
        self.reconnect_timeout.set(options.reconnect_timeout);
        self.no_dtls = options.no_dtls;
        self.disable_ipv6 = options.disable_ipv6;
        self.no_xmlpost = options.no_xmlpost;
        self.local_hostname.set(options.local_hostname);
        self.interface.set(options.interface);
        self.vpnc_script.set(options.vpnc_script);
        self.csc = options.csc;
        self.verbose = options.verbose;
        self.browser = options.browser;
        self.fix_openssl = options.fix_openssl;
        self.auth_method = options.auth_method;
        self.extra_args.set(options.extra_args);
        self.selected_gateway = options.selected_gateway;
    }

    pub(super) fn username_is_empty(&self) -> bool {
        self.username.value.trim().is_empty()
    }

    pub(super) fn ensure_focus(&mut self, cx: &App) {
        for field in Field::ALL {
            self.field_mut(field).ensure_focus(cx);
        }
    }

    pub(super) fn field(&self, field: Field) -> &TextField {
        match field {
            Field::Portal => &self.portal,
            Field::Username => &self.username,
            Field::Gateway => &self.gateway,
            Field::HipScript => &self.hip_script,
            Field::Certificate => &self.certificate,
            Field::SslKey => &self.ssl_key,
            Field::ClientVersion => &self.client_version,
            Field::Mtu => &self.mtu,
            Field::DpdInterval => &self.dpd_interval,
            Field::ReconnectTimeout => &self.reconnect_timeout,
            Field::LocalHostname => &self.local_hostname,
            Field::Interface => &self.interface,
            Field::VpncScript => &self.vpnc_script,
            Field::ExtraArgs => &self.extra_args,
        }
    }

    pub(super) fn field_mut(&mut self, field: Field) -> &mut TextField {
        match field {
            Field::Portal => &mut self.portal,
            Field::Username => &mut self.username,
            Field::Gateway => &mut self.gateway,
            Field::HipScript => &mut self.hip_script,
            Field::Certificate => &mut self.certificate,
            Field::SslKey => &mut self.ssl_key,
            Field::ClientVersion => &mut self.client_version,
            Field::Mtu => &mut self.mtu,
            Field::DpdInterval => &mut self.dpd_interval,
            Field::ReconnectTimeout => &mut self.reconnect_timeout,
            Field::LocalHostname => &mut self.local_hostname,
            Field::Interface => &mut self.interface,
            Field::VpncScript => &mut self.vpnc_script,
            Field::ExtraArgs => &mut self.extra_args,
        }
    }

    pub(super) fn draft(&self) -> ConnectionDraft {
        ConnectionDraft {
            portal: self.portal.value.clone(),
            username: self.username.value.clone(),
            gateway: self.gateway.value.clone(),
            mode: self.mode,
            client_os: self.client_os,
            backend: self.backend,
            options: OptionsDraft {
                hip: self.hip,
                hip_script: self.hip_script.value.clone(),
                certificate: self.certificate.value.clone(),
                ssl_key: self.ssl_key.value.clone(),
                ignore_tls_errors: self.ignore_tls_errors,
                client_version: self.client_version.value.clone(),
                mtu: self.mtu.value.clone(),
                dpd_interval: self.dpd_interval.value.clone(),
                reconnect_timeout: self.reconnect_timeout.value.clone(),
                no_dtls: self.no_dtls,
                disable_ipv6: self.disable_ipv6,
                no_xmlpost: self.no_xmlpost,
                local_hostname: self.local_hostname.value.clone(),
                interface: self.interface.value.clone(),
                vpnc_script: self.vpnc_script.value.clone(),
                csc: self.csc,
                verbose: self.verbose,
                browser: self.browser,
                fix_openssl: self.fix_openssl,
                auth_method: self.auth_method,
                extra_args: self.extra_args.value.clone(),
                selected_gateway: self.selected_gateway.clone(),
            },
        }
    }
}

pub(super) fn draft_is_dirty(form: &ConnectionForm, baseline: &ConnectionDraft) -> bool {
    form.draft() != *baseline
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum FeedbackKind {
    Info,
    Success,
    Error,
}

pub(super) struct Feedback {
    pub(super) kind: FeedbackKind,
    pub(super) message: String,
    pub(super) dismissal: Option<Task<()>>,
}

impl Feedback {
    pub(super) fn info(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Info,
            message: message.into(),
            dismissal: None,
        }
    }

    pub(super) fn success(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Success,
            message: message.into(),
            dismissal: None,
        }
    }

    pub(super) fn error(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Error,
            message: message.into(),
            dismissal: None,
        }
    }

    pub(super) fn tone(&self) -> Hsla {
        match self.kind {
            FeedbackKind::Info => theme::accent(),
            FeedbackKind::Success => theme::success(),
            FeedbackKind::Error => theme::error(),
        }
    }
}
