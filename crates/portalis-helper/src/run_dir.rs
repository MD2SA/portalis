use super::*;

pub(super) const OWNER_FILE_NAME: &str = "owner";
const CONNECT_LOCK_FILE_NAME: &str = "connect.lock";
pub(super) const STAGED_CREDENTIAL_PREFIX: &str = ".portalis-credential-";
const OWNER_TEMP_PREFIX: &str = ".portalis-owner-";
const RUN_DIR_MODE: u32 = 0o755;
const MAX_OWNER_FILE_BYTES: u64 = 64;

#[cfg(test)]
pub(super) fn owner_path(base: &Path) -> PathBuf {
    base.join(OWNER_FILE_NAME)
}

#[cfg(test)]
pub(super) fn connect_lock_path(base: &Path) -> PathBuf {
    base.join(CONNECT_LOCK_FILE_NAME)
}

#[cfg(test)]
pub(super) fn current_euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

pub(super) fn c_string(name: &str) -> io::Result<CString> {
    CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name"))
}

pub(super) fn fchmod_fd(fd: RawFd, mode: u32) -> io::Result<()> {
    // SAFETY: fchmod only operates on the valid open descriptor.
    let result = unsafe { libc::fchmod(fd, mode as libc::mode_t) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn openat(
    dir_fd: RawFd,
    name: &CStr,
    flags: libc::c_int,
    mode: u32,
) -> io::Result<fs::File> {
    // SAFETY: dir_fd is a valid directory descriptor, name is NUL-terminated, and a new fd is returned.
    let fd = unsafe {
        libc::openat(
            dir_fd,
            name.as_ptr(),
            flags | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: fd is a newly opened descriptor owned by this File.
        Ok(unsafe { fs::File::from_raw_fd(fd) })
    }
}

pub(super) fn unlinkat(dir_fd: RawFd, name: &CStr) -> io::Result<()> {
    // SAFETY: dir_fd and name are valid for unlinkat.
    let result = unsafe { libc::unlinkat(dir_fd, name.as_ptr(), 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn renameat(dir_fd: RawFd, from: &CStr, to: &CStr) -> io::Result<()> {
    // SAFETY: dir_fd and both NUL-terminated names are valid for renameat.
    let result = unsafe { libc::renameat(dir_fd, from.as_ptr(), dir_fd, to.as_ptr()) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn random_suffix() -> io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        // SAFETY: the remaining slice is writable for the length passed to getrandom.
        let result = unsafe {
            libc::getrandom(bytes[filled..].as_mut_ptr().cast(), bytes.len() - filled, 0)
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if result == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "random source returned no data",
            ));
        }
        filled += result as usize;
    }
    let mut suffix = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        suffix.push(HEX[usize::from(byte >> 4)] as char);
        suffix.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    Ok(suffix)
}

#[derive(Debug)]
pub(super) struct RunDir {
    pub(super) base: PathBuf,
    dir: fs::File,
}

impl RunDir {
    pub(super) fn open(base: &Path, owner_uid: u32, create: bool) -> io::Result<Self> {
        if create {
            match fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(base)
            {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(base)?;
        let metadata = dir.metadata()?;
        if !metadata.is_dir() || metadata.uid() != owner_uid || metadata.mode() & 0o022 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "run directory is not secure",
            ));
        }
        fchmod_fd(dir.as_raw_fd(), RUN_DIR_MODE)?;
        Ok(Self {
            base: base.to_path_buf(),
            dir,
        })
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            base: self.base.clone(),
            dir: self.dir.try_clone()?,
        })
    }

    pub(super) fn fd(&self) -> RawFd {
        self.dir.as_raw_fd()
    }

    pub(super) fn write_owner(&self, uid: u32) -> io::Result<()> {
        let temp = format!("{OWNER_TEMP_PREFIX}{}", random_suffix()?);
        let temp_name = c_string(&temp)?;
        let owner_name = c_string(OWNER_FILE_NAME)?;
        let mut file = openat(
            self.fd(),
            &temp_name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
            0o600,
        )?;
        let result = (|| -> io::Result<()> {
            fchmod_fd(file.as_raw_fd(), 0o644)?;
            writeln!(file, "{uid}")?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        if let Err(error) = result {
            let _ = unlinkat(self.fd(), &temp_name);
            return Err(error);
        }
        if let Err(error) = renameat(self.fd(), &temp_name, &owner_name) {
            let _ = unlinkat(self.fd(), &temp_name);
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn read_owner(&self) -> io::Result<Option<u32>> {
        let owner_name = c_string(OWNER_FILE_NAME)?;
        let mut file = match openat(
            self.fd(),
            &owner_name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0,
        ) {
            Ok(file) => file,
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_OWNER_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tunnel owner file is invalid",
            ));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        text.trim()
            .parse::<u32>()
            .map(Some)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "tunnel owner file is invalid"))
    }

    pub(super) fn remove_owner(&self) -> io::Result<()> {
        let owner_name = c_string(OWNER_FILE_NAME)?;
        match unlinkat(self.fd(), &owner_name) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn unlink_name(&self, name: &str) -> io::Result<()> {
        let name = c_string(name)?;
        match unlinkat(self.fd(), &name) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn cleanup_stale(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.base)? {
            let entry = entry?;
            let name = entry.file_name();
            let bytes = name.as_bytes();
            let stale = bytes.starts_with(STAGED_CREDENTIAL_PREFIX.as_bytes())
                || bytes.starts_with(OWNER_TEMP_PREFIX.as_bytes());
            if !stale {
                continue;
            }
            let Ok(name) = CString::new(bytes) else {
                continue;
            };
            match unlinkat(self.fd(), &name) {
                Ok(()) => {}
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn write_owner_at(base: &Path, uid: u32) -> io::Result<()> {
    RunDir::open(base, current_euid(), true)?.write_owner(uid)
}

#[cfg(test)]
pub(super) fn read_owner_at(base: &Path) -> io::Result<Option<u32>> {
    match RunDir::open(base, current_euid(), false) {
        Ok(dir) => dir.read_owner(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub(super) fn remove_owner_at(base: &Path) -> io::Result<()> {
    match RunDir::open(base, current_euid(), false) {
        Ok(dir) => dir.remove_owner(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) struct OwnerGuard {
    dir: RunDir,
}

impl OwnerGuard {
    pub(super) fn write_in(dir: &RunDir, uid: u32) -> io::Result<Self> {
        let held = dir.try_clone()?;
        held.write_owner(uid)?;
        Ok(Self { dir: held })
    }

    #[cfg(test)]
    pub(super) fn write(base: &Path, uid: u32) -> io::Result<Self> {
        let dir = RunDir::open(base, current_euid(), true)?;
        Self::write_in(&dir, uid)
    }
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        if let Err(error) = self.dir.remove_owner() {
            eprintln!("portalis-helper: failed to remove tunnel owner: {error}");
        }
    }
}

#[derive(Debug)]
pub(super) struct ConnectLock {
    _lock: fs::File,
    pub(super) dir: RunDir,
}

pub(super) fn acquire_connect_lock_for(base: &Path, owner_uid: u32) -> Result<ConnectLock, String> {
    let dir = RunDir::open(base, owner_uid, true)
        .map_err(|error| format!("cannot prepare run directory: {error}"))?;
    let name = c_string(CONNECT_LOCK_FILE_NAME)
        .map_err(|error| format!("cannot open connection lock: {error}"))?;
    let file = openat(
        dir.fd(),
        &name,
        libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        0o600,
    )
    .map_err(|error| format!("cannot open connection lock: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot open connection lock: {error}"))?;
    if !metadata.is_file() {
        return Err("cannot open connection lock: not a regular file".to_string());
    }
    fchmod_fd(file.as_raw_fd(), 0o600)
        .map_err(|error| format!("cannot secure connection lock: {error}"))?;
    // SAFETY: flock only operates on the valid open file descriptor.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result != 0 {
        let error = io::Error::last_os_error();
        if matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
        ) {
            return Err("another connection is already running".to_string());
        }
        return Err(format!("cannot lock connection file: {error}"));
    }
    Ok(ConnectLock { _lock: file, dir })
}

#[cfg(test)]
pub(super) fn acquire_connect_lock_at(base: &Path) -> Result<ConnectLock, String> {
    acquire_connect_lock_for(base, current_euid())
}
