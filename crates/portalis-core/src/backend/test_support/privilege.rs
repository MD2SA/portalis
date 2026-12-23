use crate::platform::linux::test_support::fake_output;
use crate::platform::{
    CommandOutput, CommandSpec, ManagedChild, PrivilegeBroker, PrivilegeError, PrivilegeKind,
    SpawnOptions, SpawnStdio,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StdioKind {
    Null,
    Piped,
    Inherit,
    File,
}

pub(crate) fn stdio_kind(stdio: &SpawnStdio) -> StdioKind {
    match stdio {
        SpawnStdio::Null => StdioKind::Null,
        SpawnStdio::Piped => StdioKind::Piped,
        SpawnStdio::Inherit => StdioKind::Inherit,
        SpawnStdio::File(_) => StdioKind::File,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrivilegeCall {
    Authenticate {
        password_len: usize,
    },
    RunPrivileged {
        timeout: Duration,
        program: PathBuf,
        args: Vec<String>,
    },
    SpawnPrivileged {
        program: PathBuf,
        args: Vec<String>,
        process_group: bool,
        stdin: StdioKind,
        stdout: StdioKind,
        stderr: StdioKind,
    },
    ProbeReady {
        program: PathBuf,
        args: Vec<String>,
    },
    Describe {
        program: PathBuf,
        args: Vec<String>,
    },
}

pub(crate) struct FakePrivilegeBroker {
    kind: PrivilegeKind,
    executable: Option<PathBuf>,
    supports_password_auth: bool,
    calls: Mutex<Vec<PrivilegeCall>>,
    authenticate_results: Mutex<VecDeque<Result<(), PrivilegeError>>>,
    run_results: Mutex<VecDeque<Result<CommandOutput, PrivilegeError>>>,
    spawn_error: Mutex<Option<PrivilegeError>>,
    probe_ready_result: Mutex<bool>,
}

impl FakePrivilegeBroker {
    pub fn new(kind: PrivilegeKind, executable: Option<PathBuf>) -> Self {
        Self {
            kind,
            executable,
            supports_password_auth: kind == PrivilegeKind::Sudo,
            calls: Mutex::new(Vec::new()),
            authenticate_results: Mutex::new(VecDeque::new()),
            run_results: Mutex::new(VecDeque::new()),
            spawn_error: Mutex::new(None),
            probe_ready_result: Mutex::new(false),
        }
    }

    pub fn with_authenticate_result(self, result: Result<(), PrivilegeError>) -> Self {
        self.authenticate_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn with_run_result(self, result: Result<CommandOutput, PrivilegeError>) -> Self {
        self.run_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn with_probe_ready(self, ready: bool) -> Self {
        *self
            .probe_ready_result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = ready;
        self
    }

    pub fn calls(&self) -> Vec<PrivilegeCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl PrivilegeBroker for FakePrivilegeBroker {
    fn kind(&self) -> PrivilegeKind {
        self.kind
    }

    fn executable(&self) -> Option<&Path> {
        self.executable.as_deref()
    }

    fn supports_password_auth(&self) -> bool {
        self.supports_password_auth
    }

    fn authenticate(&self, password: &[u8]) -> Result<(), PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::Authenticate {
                password_len: password.len(),
            });
        self.authenticate_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::RunPrivileged {
                timeout,
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        self.run_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .unwrap_or_else(|| Ok(fake_output(0, "", "")))
    }

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::SpawnPrivileged {
                program: program.to_path_buf(),
                args: args.to_vec(),
                process_group: options.process_group,
                stdin: stdio_kind(&options.stdin),
                stdout: stdio_kind(&options.stdout),
                stderr: stdio_kind(&options.stderr),
            });
        match self
            .spawn_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            Some(error) => Err(error),
            None => Err(PrivilegeError::Unsupported {
                message: "fake privilege broker does not spawn children".to_string(),
            }),
        }
    }

    fn prepare_command(
        &self,
        _program: &Path,
        _args: &[String],
    ) -> Result<CommandSpec, PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: "fake privilege broker does not prepare commands".to_string(),
        })
    }

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        PrivilegeError::Failed {
            message: output.stderr_lossy().trim().to_string(),
            exit_code: output.status.code(),
        }
    }

    fn describe(&self, program: &Path, args: &[String]) -> String {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::Describe {
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        let mut text = format!("{} -n {}", self.kind, program.display());
        for arg in args {
            text.push(' ');
            text.push_str(arg);
        }
        text
    }

    fn probe_ready(&self, program: &Path, args: &[String]) -> bool {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::ProbeReady {
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        *self
            .probe_ready_result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
