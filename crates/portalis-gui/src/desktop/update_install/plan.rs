use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::error_detail;
use crate::desktop::update_check::Version;

pub(crate) const RELEASES_DOWNLOAD_BASE: &str =
    "https://github.com/MD2SA/portalis/releases/download";
pub(super) const ROOT_INSTALL_SCRIPT: &str = include_str!("root_install.sh");
const SYSTEM_TOOL_DIRS: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Deb,
    RpmDnf,
    RpmZypper,
    Pacman,
    TarballSystem,
    TarballUser,
}

impl Method {
    fn root_name(self) -> Option<&'static str> {
        match self {
            Method::Deb => Some("deb"),
            Method::RpmDnf => Some("dnf"),
            Method::RpmZypper => Some("zypper"),
            Method::Pacman => Some("pacman"),
            Method::TarballSystem => Some("tarball"),
            Method::TarballUser => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstallPlan {
    pub(crate) method: Method,
    pub(crate) version: Version,
    pub(crate) asset: String,
    pub(crate) checksums_url: String,
    pub(crate) asset_url: String,
}

impl InstallPlan {
    pub(crate) fn new(method: Method, version: Version) -> Self {
        let asset = asset_name(method, version);
        let base = format!("{RELEASES_DOWNLOAD_BASE}/v{version}");
        Self {
            method,
            version,
            checksums_url: format!("{base}/SHA256SUMS"),
            asset_url: format!("{base}/{asset}"),
            asset,
        }
    }
}

fn asset_name(method: Method, version: Version) -> String {
    match method {
        Method::Deb => format!("portalis_{version}-1_amd64.deb"),
        Method::RpmDnf | Method::RpmZypper => format!("portalis-{version}-1.x86_64.rpm"),
        Method::Pacman => format!("portalis-{version}-1-x86_64.pkg.tar.zst"),
        Method::TarballSystem | Method::TarballUser => {
            format!("portalis-{version}-x86_64-linux-gnu.tar.gz")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PathKind {
    Packaged,
    TarballSystem,
    TarballUser,
    Other,
}

pub(super) fn classify_path(
    exe: &Path,
    home: Option<&Path>,
    xdg_bin_home: Option<&Path>,
) -> PathKind {
    if exe.file_name().and_then(|name| name.to_str()) != Some("portalis") {
        return PathKind::Other;
    }
    let Some(dir) = exe.parent() else {
        return PathKind::Other;
    };
    if dir == Path::new("/usr/bin") || dir == Path::new("/bin") {
        return PathKind::Packaged;
    }
    if dir == Path::new("/usr/local/bin") {
        return PathKind::TarballSystem;
    }
    let home_bin = home.map(|home| home.join(".local/bin"));
    if xdg_bin_home.is_some_and(|bin| bin == dir) || home_bin.as_deref() == Some(dir) {
        return PathKind::TarballUser;
    }
    PathKind::Other
}

pub(crate) fn detect(version: Version) -> Result<InstallPlan, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not find the portalis binary: {error}"))?;
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_bin_home = std::env::var_os("XDG_BIN_HOME").map(PathBuf::from);
    let method = match classify_path(&exe, home.as_deref(), xdg_bin_home.as_deref()) {
        PathKind::Packaged => detect_packaged()?,
        PathKind::TarballSystem => {
            require_tool("pkexec")?;
            Method::TarballSystem
        }
        PathKind::TarballUser => Method::TarballUser,
        PathKind::Other => {
            return Err(
                "Updates from the app are not available for this copy. Use the release page."
                    .to_string(),
            );
        }
    };
    require_tool("curl")?;
    if matches!(method, Method::TarballSystem | Method::TarballUser) {
        require_tool("sh")?;
        require_tool("tar")?;
    }
    Ok(InstallPlan::new(method, version))
}

fn detect_packaged() -> Result<Method, String> {
    if command_output("dpkg-query", &["-W", "-f=${Status}", "portalis"])
        .is_some_and(|output| output.trim() == "install ok installed")
    {
        require_tool("apt-get")?;
        require_tool("pkexec")?;
        return Ok(Method::Deb);
    }
    if command_success("rpm", &["-q", "portalis"]) {
        let method = if tool_exists("zypper") {
            Method::RpmZypper
        } else if tool_exists("dnf") {
            Method::RpmDnf
        } else {
            return Err(
                "zypper and dnf are missing. Use the release page to update portalis.".to_string(),
            );
        };
        require_tool("pkexec")?;
        return Ok(method);
    }
    if command_success("pacman", &["-Q", "portalis-git"]) {
        return Err("This copy is managed by portalis-git. Update it with pacman.".to_string());
    }
    if command_success("pacman", &["-Q", "portalis"]) {
        require_tool("pkexec")?;
        return Ok(Method::Pacman);
    }
    Err(
        "This copy is not managed by a system package. Use the release page to update portalis."
            .to_string(),
    )
}

pub(crate) fn run_install(
    plan: &InstallPlan,
    asset_path: &Path,
    work_dir: &Path,
    expected_sha256: &str,
) -> Result<(), String> {
    if plan.method == Method::TarballUser {
        let installer = extract_installer(plan, asset_path, work_dir)?;
        let args = vec![installer.into_os_string(), OsString::from("--user")];
        return run_program("sh", &args, "Install script");
    }
    let top_dir = (plan.method == Method::TarballSystem).then(|| tarball_top_dir(plan.version));
    run_root_install(
        plan.method,
        expected_sha256,
        &plan.asset,
        asset_path,
        top_dir.as_deref(),
    )
}

pub(super) fn root_install_args(
    method: Method,
    expected_sha256: &str,
    asset: &str,
    source_path: &Path,
    top_dir: Option<&str>,
) -> Result<Vec<OsString>, String> {
    let method = method
        .root_name()
        .ok_or_else(|| "This update does not need elevation.".to_string())?;
    let mut args = vec![
        OsString::from("/bin/sh"),
        OsString::from("-c"),
        OsString::from(ROOT_INSTALL_SCRIPT),
        OsString::from("portalis-update"),
        OsString::from(method),
        OsString::from(expected_sha256),
        OsString::from(asset),
        source_path.as_os_str().to_os_string(),
    ];
    if method == "tarball" {
        let top_dir = top_dir.ok_or_else(|| "The update directory is missing.".to_string())?;
        args.push(OsString::from(top_dir));
    }
    Ok(args)
}

fn run_root_install(
    method: Method,
    expected_sha256: &str,
    asset: &str,
    source_path: &Path,
    top_dir: Option<&str>,
) -> Result<(), String> {
    let pkexec = require_tool("pkexec")?;
    let args = root_install_args(method, expected_sha256, asset, source_path, top_dir)?;
    let output = Command::new(pkexec)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run pkexec: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    if output.status.code() == Some(126) {
        return Err("Update authorization was cancelled.".to_string());
    }
    if output.status.code() == Some(127) {
        return Err("Update authorization failed. Check polkit and try again.".to_string());
    }
    Err(format!("Update install failed: {}", error_detail(&output)))
}

fn run_program(program: &str, args: &[OsString], label: &str) -> Result<(), String> {
    let path = require_tool(program)?;
    let output = Command::new(&path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run {program}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!("{label} failed: {}", error_detail(&output)))
}

fn tarball_top_dir(version: Version) -> String {
    format!("portalis-{version}-x86_64-linux-gnu")
}

fn extract_installer(
    plan: &InstallPlan,
    asset_path: &Path,
    work_dir: &Path,
) -> Result<PathBuf, String> {
    let tar = require_tool("tar")?;
    let extract = work_dir.join("extract");
    fs::create_dir_all(&extract)
        .map_err(|error| format!("Could not prepare the update: {error}"))?;
    let output = Command::new(tar)
        .arg("-xzf")
        .arg(asset_path)
        .arg("-C")
        .arg(&extract)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run tar: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not extract the update: {}",
            error_detail(&output)
        ));
    }
    let installer = extract
        .join(tarball_top_dir(plan.version))
        .join("install.sh");
    let metadata = fs::symlink_metadata(&installer)
        .map_err(|_| "The update archive does not contain install.sh.".to_string())?;
    if !metadata.file_type().is_file() {
        return Err("The update archive does not contain install.sh.".to_string());
    }
    Ok(installer)
}

pub(crate) fn require_tool(name: &str) -> Result<PathBuf, String> {
    find_tool(name).ok_or_else(|| {
        format!("{name} is required to update portalis. Use the release page instead.")
    })
}

fn tool_exists(name: &str) -> bool {
    find_tool(name).is_some()
}

pub(super) fn find_tool(name: &str) -> Option<PathBuf> {
    SYSTEM_TOOL_DIRS
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| {
        metadata.is_file() && metadata.uid() == 0 && metadata.permissions().mode() & 0o111 != 0
    })
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let path = find_tool(program)?;
    let output = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn command_success(program: &str, args: &[&str]) -> bool {
    command_output(program, args).is_some()
}
