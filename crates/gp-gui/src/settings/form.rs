use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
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
    ExtraArgs,
}

impl Field {
    const ALL: [Field; 11] = [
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
        Field::ExtraArgs,
    ];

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
            Field::ExtraArgs => "--disable-ipv6 --local-hostname=host",
        }
    }

    pub(super) fn section(self) -> Section {
        match self {
            Field::Portal
            | Field::Username
            | Field::Gateway
            | Field::Mtu
            | Field::DpdInterval
            | Field::ReconnectTimeout
            | Field::ExtraArgs => Section::Connection,
            Field::HipScript => Section::Hip,
            Field::Certificate | Field::SslKey | Field::ClientVersion => Section::Authentication,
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
                // TODO(ui): dedicated field
                OptionField::LocalHostname | OptionField::Interface | OptionField::VpncScript => {
                    Field::ExtraArgs
                }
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
    extra_args: TextField,
    pub(super) selected_gateway: String,
    // Options without form controls yet; preserved until dedicated fields exist.
    preserved_options: OptionsDraft,
}

impl ConnectionForm {
    pub(super) fn from_draft(draft: ConnectionDraft) -> Self {
        let options = draft.options;
        let preserved_options = options.clone();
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
            extra_args: TextField::new(options.extra_args),
            selected_gateway: options.selected_gateway,
            preserved_options,
        }
    }

    pub(super) fn apply_draft(&mut self, draft: ConnectionDraft) {
        let options = draft.options;
        self.preserved_options = options.clone();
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
        self.extra_args.set(options.extra_args);
        self.selected_gateway = options.selected_gateway;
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
                extra_args: self.extra_args.value.clone(),
                selected_gateway: self.selected_gateway.clone(),
                ..self.preserved_options.clone()
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackKind {
    Info,
    Success,
    Error,
}

pub(super) struct Feedback {
    pub(super) kind: FeedbackKind,
    pub(super) message: String,
}

impl Feedback {
    pub(super) fn info(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Info,
            message: message.into(),
        }
    }

    pub(super) fn success(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Success,
            message: message.into(),
        }
    }

    pub(super) fn error(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Error,
            message: message.into(),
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
