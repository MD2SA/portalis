use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::platform::{
    CommandError, CommandOutput, CommandRunner, CommandSpec, ManagedChild, SpawnSpec,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "portalis-platform-{}-{seq}-{label}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.path.join(relative)
    }

    pub fn mkdir(&self, relative: impl AsRef<Path>) -> PathBuf {
        let path = self.join(relative);
        fs::create_dir_all(&path).expect("create nested test directory");
        path
    }

    pub fn write_file(&self, relative: impl AsRef<Path>, contents: &[u8], mode: u32) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent test directory");
        }
        let sequence = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file");
        let temp = path.with_file_name(format!(".{name}.{}-{sequence}.tmp", std::process::id()));
        fs::write(&temp, contents).expect("write test file");
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode)).expect("chmod test file");
        fs::rename(&temp, &path).expect("publish test file");
        path
    }

    pub fn write_script(&self, relative: impl AsRef<Path>, body: &str) -> PathBuf {
        self.write_file(relative, format!("#!/bin/sh\n{body}\n").as_bytes(), 0o755)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn fake_output(code: i32, stdout: &str, stderr: &str) -> CommandOutput {
    use std::os::unix::process::ExitStatusExt;
    CommandOutput {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

type FakeHandler = Box<dyn Fn(&CommandSpec) -> Result<CommandOutput, CommandError> + Send + Sync>;

pub struct FakeRunner {
    calls: Mutex<Vec<CommandSpec>>,
    spawn_calls: Mutex<Vec<(PathBuf, Vec<OsString>)>>,
    detached_calls: Mutex<Vec<CommandSpec>>,
    handler: FakeHandler,
}

impl FakeRunner {
    pub fn new<F>(handler: F) -> Arc<Self>
    where
        F: Fn(&CommandSpec) -> Result<CommandOutput, CommandError> + Send + Sync + 'static,
    {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            spawn_calls: Mutex::new(Vec::new()),
            detached_calls: Mutex::new(Vec::new()),
            handler: Box::new(handler),
        })
    }

    pub fn calls(&self) -> Vec<CommandSpec> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn spawn_calls(&self) -> Vec<(PathBuf, Vec<OsString>)> {
        self.spawn_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn detached_calls(&self) -> Vec<CommandSpec> {
        self.detached_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, CommandError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(spec.clone());
        (self.handler)(spec)
    }

    fn spawn(&self, spec: &SpawnSpec) -> Result<Box<dyn ManagedChild>, CommandError> {
        self.spawn_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((spec.program.clone(), spec.args.clone()));
        Err(CommandError::Spawn {
            program: spec.program.clone(),
            raw_os_error: None,
            detail: "fake runner does not spawn real children".to_string(),
        })
    }

    fn spawn_detached(&self, spec: &CommandSpec) -> Result<(), CommandError> {
        self.detached_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(spec.clone());
        Ok(())
    }
}

pub fn write_fake_executable(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(&path, b"#!/bin/sh\nexit 0\n").expect("write fake executable");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
    path
}
