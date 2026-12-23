use crate::backend::{
    clean_output, lines, plain_command, run_controlled_child, tool_unavailable_error, AuthResult,
    Backend, BackendError, ControlledError, GpclientEarlyExit, GpclientStart, Snapshot, VpnBackend,
};
use crate::config::{
    AuthBrowser, AuthMethod, ClientOs, ConnectMode, ConnectTarget, ConnectionOptions, CscMode,
    KnownGateway,
};
use crate::connection::{process_identity, AuthControl, ChildGuard, ProcessIdentity};
use crate::failure::Failure;
use crate::helper::{
    encode_hex, find_pkexec, helper_available_for, ConnectRequest, HelperChild, HELPER_PATH,
    MAX_PAYLOAD_BYTES,
};
use crate::options::expand_home;
use crate::platform::{
    CommandError, CommandSpec, ManagedChild, Platform, PrivilegeError, ProcessError, ProcessInfo,
    SpawnOptions, SpawnSpec, SpawnStdio, StdioConfig, ToolId,
};
use crate::session::{
    clear_credential_locations, parse_gpclient_gateways, parse_gpclient_session_info,
    CredentialClearReport, CredentialLocation, GatewayInfo, SessionInfo,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub struct GpclientBackend {
    platform: Arc<Platform>,
    lock_candidates: Option<Vec<PathBuf>>,
    helper_path: Option<PathBuf>,
}

impl GpclientBackend {
    pub fn new(platform: Arc<Platform>) -> Self {
        let helper_path = helper_available_for(&platform.env, &*platform.tools)
            .then(|| PathBuf::from(HELPER_PATH));
        Self {
            platform,
            lock_candidates: None,
            helper_path,
        }
    }

    pub fn platform(&self) -> &Platform {
        &self.platform
    }

    pub fn with_lock_candidates(mut self, candidates: Vec<PathBuf>) -> Self {
        self.lock_candidates = Some(candidates);
        self
    }

    pub fn with_helper_path(mut self, helper: impl Into<PathBuf>) -> Self {
        self.helper_path = Some(helper.into());
        self
    }

    pub fn helper_path(&self) -> Option<&Path> {
        self.helper_path.as_deref()
    }

    pub fn lock_candidates(&self) -> Vec<PathBuf> {
        self.lock_candidates
            .clone()
            .unwrap_or_else(|| self.platform.paths.gpclient_lock_candidates())
    }

    pub fn is_installed(&self) -> bool {
        self.platform.tools.is_available(ToolId::Gpclient)
            && self.platform.tools.is_available(ToolId::Gpauth)
    }

    fn resolve_tool(&self, tool: ToolId, action: &str) -> Result<PathBuf, BackendError> {
        self.platform
            .tools
            .resolve(tool)
            .map(|resolved| resolved.path)
            .map_err(|error| tool_unavailable_error(action, error))
    }

    fn resolve_gpclient(&self) -> Result<PathBuf, BackendError> {
        self.resolve_tool(ToolId::Gpclient, "gpclient")
    }

    pub fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        let program = self
            .platform
            .tools
            .resolve(ToolId::Gpauth)
            .map(|tool| tool.path.display().to_string())
            .unwrap_or_else(|_| "gpauth".to_string());
        plain_command(&program, &gpauth_args(target))
    }

    pub fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        if let Some(helper) = &self.helper_path {
            let mut text = format!("pkexec {} connect (gpclient", helper.display());
            for arg in gpclient_connect_args(target) {
                text.push(' ');
                text.push_str(&arg);
            }
            text.push(')');
            return text;
        }
        let program = self
            .platform
            .tools
            .resolve(ToolId::Gpclient)
            .map(|tool| tool.path)
            .unwrap_or_else(|_| PathBuf::from("gpclient"));
        self.platform
            .privileges
            .describe(&program, &gpclient_connect_args(target))
    }
}

impl VpnBackend for GpclientBackend {
    fn kind(&self) -> Backend {
        Backend::Gpclient
    }

    fn is_installed(&self) -> bool {
        GpclientBackend::is_installed(self)
    }

    fn snapshot(&self) -> Snapshot {
        GpclientBackend::snapshot(self)
    }

    fn connect(
        &self,
        _portal: &str,
        _username: &str,
        _control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        Err(BackendError::unsupported(
            "gpclient backend uses gpclient_auth + gpclient_start instead of connect",
        ))
    }

    fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        GpclientBackend::gpclient_disconnect(self).map(|()| Vec::new())
    }

    fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        GpclientBackend::gpclient_auth(self, target, control)
    }

    fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        GpclientBackend::gpclient_start(self, cookie, target)
    }

    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        GpclientBackend::gpclient_disconnect(self)
    }

    fn disconnect_detached(&self) -> Result<(), BackendError> {
        GpclientBackend::gpclient_disconnect_detached(self)
    }

    fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        GpclientBackend::sudo_authenticate(self, password)
    }

    fn sudo_connect_ready(&self) -> bool {
        GpclientBackend::sudo_connect_ready(self)
    }

    fn sudo_connect_ready_for(&self, options: &ConnectionOptions) -> bool {
        GpclientBackend::sudo_connect_ready_for(self, options)
    }

    fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        GpclientBackend::describe_gpauth(self, target)
    }

    fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        GpclientBackend::describe_gpclient(self, target)
    }

    fn gpclient_log_path(&self) -> Option<PathBuf> {
        GpclientBackend::gpclient_log_path(self)
    }

    fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        GpclientBackend::gpclient_log_tail(self, max)
    }

    fn session_info(&self) -> Option<SessionInfo> {
        GpclientBackend::session_info(self)
    }

    fn known_gateways(&self) -> Vec<GatewayInfo> {
        GpclientBackend::known_gateways(self)
    }

    fn credential_locations(&self) -> Vec<CredentialLocation> {
        GpclientBackend::credential_locations(self)
    }

    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        Ok(GpclientBackend::clear_credentials(self))
    }
}

mod args;
mod disconnect;
mod launch;
mod logs;
mod probe;
#[cfg(test)]
mod tests;

use args::*;
#[cfg(test)]
use launch::{gpauth_failure, wait_for_early_exit};
use logs::*;
use probe::*;

pub use args::{current_username, gpclient_args};
pub(crate) use args::{gpauth_args, gpclient_connect_args, gpclient_connect_args_for};
pub use logs::{parse_gateway_log, GatewayLog};
#[cfg(test)]
pub use probe::parse_tun_ip;
