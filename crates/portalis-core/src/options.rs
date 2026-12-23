// No key passphrase: gpclient/gpauth only take `--key-password`, visible to others via /proc.
mod types;
mod validation;

pub use types::{
    AuthBrowser, AuthMethod, ConnectionOptions, CscMode, KnownGateway, OptionError, OptionField,
};
pub(crate) use validation::validate_extra_arg;
pub use validation::{
    expand_home, parse_optional_number, root_protected, split_extra_args, vpnc_script_path_allowed,
    DPD_RANGE, MTU_RANGE, RECONNECT_RANGE, VPNC_SCRIPT_ALLOWLIST,
};

#[cfg(test)]
use std::path::Path;

#[cfg(test)]
mod tests;
