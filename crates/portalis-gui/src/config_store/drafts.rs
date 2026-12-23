use portalis_core::backend_api::BackendPreference;
use portalis_core::config::{
    normalize_server, AuthBrowser, AuthMethod, ClientOs, ConnectMode, ConnectionOptions, CscMode,
    OptionError, OptionField, Profile,
};
use portalis_core::options::{
    parse_optional_number, split_extra_args, DPD_RANGE, MTU_RANGE, RECONNECT_RANGE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectionDraft {
    pub(crate) portal: String,
    pub(crate) username: String,
    pub(crate) gateway: String,
    pub(crate) mode: ConnectMode,
    pub(crate) client_os: ClientOs,
    pub(crate) backend: BackendPreference,
    pub(crate) options: OptionsDraft,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OptionsDraft {
    pub(crate) hip: bool,
    pub(crate) hip_script: String,
    pub(crate) certificate: String,
    pub(crate) ssl_key: String,
    pub(crate) ignore_tls_errors: bool,
    pub(crate) client_version: String,
    pub(crate) mtu: String,
    pub(crate) dpd_interval: String,
    pub(crate) reconnect_timeout: String,
    pub(crate) no_dtls: bool,
    pub(crate) disable_ipv6: bool,
    pub(crate) no_xmlpost: bool,
    pub(crate) local_hostname: String,
    pub(crate) interface: String,
    pub(crate) vpnc_script: String,
    pub(crate) csc: CscMode,
    pub(crate) verbose: bool,
    pub(crate) browser: AuthBrowser,
    pub(crate) fix_openssl: bool,
    pub(crate) auth_method: AuthMethod,
    pub(crate) extra_args: String,
    pub(crate) selected_gateway: String,
}

fn number_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

pub(super) fn connection_from_profile(profile: &Profile) -> ConnectionDraft {
    ConnectionDraft {
        portal: profile.portal.clone(),
        username: profile.username.clone(),
        gateway: profile.gateway.clone(),
        mode: profile.mode,
        client_os: profile.client_os,
        backend: BackendPreference::parse(&profile.backend),
        options: OptionsDraft::from_options(&profile.options),
    }
}

impl OptionsDraft {
    pub(crate) fn from_options(options: &ConnectionOptions) -> Self {
        Self {
            hip: options.hip,
            hip_script: options.hip_script.clone(),
            certificate: options.certificate.clone(),
            ssl_key: options.ssl_key.clone(),
            ignore_tls_errors: options.ignore_tls_errors,
            client_version: options.client_version.clone(),
            mtu: number_text(options.mtu),
            dpd_interval: number_text(options.dpd_interval),
            reconnect_timeout: number_text(options.reconnect_timeout),
            no_dtls: options.no_dtls,
            disable_ipv6: options.disable_ipv6,
            no_xmlpost: options.no_xmlpost,
            local_hostname: options.local_hostname.clone(),
            interface: options.interface.clone(),
            vpnc_script: options.vpnc_script.clone(),
            csc: options.csc,
            verbose: options.verbose,
            browser: options.browser,
            fix_openssl: options.fix_openssl,
            auth_method: options.auth_method,
            extra_args: options.extra_args.join(" "),
            selected_gateway: options.selected_gateway.clone(),
        }
    }

    /// Parse the draft onto `base`, keeping fields the form does not edit (the remembered gateway list).
    pub(crate) fn to_options(
        &self,
        base: &ConnectionOptions,
    ) -> Result<ConnectionOptions, OptionError> {
        let options = ConnectionOptions {
            hip: self.hip,
            hip_script: self.hip_script.trim().to_string(),
            certificate: self.certificate.trim().to_string(),
            ssl_key: self.ssl_key.trim().to_string(),
            ignore_tls_errors: self.ignore_tls_errors,
            client_version: self.client_version.trim().to_string(),
            mtu: parse_optional_number(&self.mtu, MTU_RANGE, OptionField::Mtu, "MTU")?,
            dpd_interval: parse_optional_number(
                &self.dpd_interval,
                DPD_RANGE,
                OptionField::DpdInterval,
                "DPD interval",
            )?,
            reconnect_timeout: parse_optional_number(
                &self.reconnect_timeout,
                RECONNECT_RANGE,
                OptionField::ReconnectTimeout,
                "Reconnect timeout",
            )?,
            no_dtls: self.no_dtls,
            disable_ipv6: self.disable_ipv6,
            no_xmlpost: self.no_xmlpost,
            local_hostname: self.local_hostname.trim().to_string(),
            interface: self.interface.trim().to_string(),
            vpnc_script: self.vpnc_script.trim().to_string(),
            csc: self.csc,
            verbose: self.verbose,
            browser: self.browser,
            fix_openssl: self.fix_openssl,
            auth_method: self.auth_method,
            extra_args: split_extra_args(&self.extra_args),
            selected_gateway: self.selected_gateway.trim().to_string(),
            known_gateways: base.known_gateways.clone(),
        };
        options.validate()?;
        Ok(options)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionField {
    Portal,
    Gateway,
    Option(OptionField),
}

impl From<OptionError> for ConnectionValidationError {
    fn from(error: OptionError) -> Self {
        Self {
            field: ConnectionField::Option(error.field),
            message: error.message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectionValidationError {
    pub(crate) field: ConnectionField,
    pub(crate) message: String,
}

impl ConnectionDraft {
    pub(crate) fn validate(&self) -> Result<(), ConnectionValidationError> {
        let portal = normalize_server(&self.portal);
        let gateway = normalize_server(&self.gateway);
        match self.mode {
            ConnectMode::Portal if portal.is_empty() => Err(ConnectionValidationError {
                field: ConnectionField::Portal,
                message: "Portal cannot be empty. Enter a portal host before saving.".to_string(),
            }),
            ConnectMode::Gateway if gateway.is_empty() && portal.is_empty() => {
                Err(ConnectionValidationError {
                    field: ConnectionField::Gateway,
                    message: "Gateway cannot be empty. Enter a gateway host before saving."
                        .to_string(),
                })
            }
            _ => {
                self.options.to_options(&ConnectionOptions::default())?;
                Ok(())
            }
        }
    }

    pub(crate) fn validate_with_files(&self) -> Result<(), ConnectionValidationError> {
        self.validate()?;
        self.options
            .to_options(&ConnectionOptions::default())?
            .validate_with_files()?;
        Ok(())
    }
}
