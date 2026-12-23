use super::*;
use zeroize::Zeroize;

pub(crate) const MAX_CREDENTIAL_BYTES: usize = 1024 * 1024;

pub(super) struct StagedFiles {
    dir: RunDir,
    pub(super) names: Vec<String>,
}

impl StagedFiles {
    pub(super) fn new(dir: &RunDir) -> io::Result<Self> {
        Ok(Self {
            dir: dir.try_clone()?,
            names: Vec::new(),
        })
    }

    pub(super) fn stage_credential(
        &mut self,
        source: &Path,
        label: &str,
        invoking_uid: u32,
        allow_root_readable: bool,
    ) -> Result<PathBuf, String> {
        let rejected = || format!("{label}: file is missing or not allowed");
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(source)
            .map_err(|_| rejected())?;
        let metadata = file.metadata().map_err(|_| rejected())?;
        if !metadata.is_file()
            || metadata.len() > MAX_CREDENTIAL_BYTES as u64
            || !owner_allowed(
                metadata.uid(),
                metadata.mode(),
                invoking_uid,
                allow_root_readable,
            )
        {
            return Err(rejected());
        }
        let mut contents = Vec::new();
        let read_result = (&mut file)
            .take(MAX_CREDENTIAL_BYTES as u64 + 1)
            .read_to_end(&mut contents);
        drop(file);
        match read_result {
            Ok(_) if contents.len() <= MAX_CREDENTIAL_BYTES => {}
            _ => {
                contents.zeroize();
                return Err(rejected());
            }
        }
        let extension = credential_extension(source);
        let (name, mut staged) = match self.create_staged(&extension) {
            Ok(created) => created,
            Err(error) => {
                contents.zeroize();
                return Err(format!("cannot stage {label}: {error}"));
            }
        };
        let write_result = staged.write_all(&contents).and_then(|()| staged.sync_all());
        drop(staged);
        contents.zeroize();
        if let Err(error) = write_result {
            let _ = self.dir.unlink_name(&name);
            return Err(format!("cannot stage {label}: {error}"));
        }
        let path = self.dir.base.join(&name);
        self.names.push(name);
        Ok(path)
    }

    fn create_staged(&self, extension: &str) -> io::Result<(String, fs::File)> {
        for _ in 0..8 {
            let name = format!(
                "{STAGED_CREDENTIAL_PREFIX}{}{}",
                random_suffix()?,
                extension
            );
            let c_name = c_string(&name)?;
            match openat(
                self.dir.fd(),
                &c_name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
                0o600,
            ) {
                Ok(file) => {
                    if let Err(error) = fchmod_fd(file.as_raw_fd(), 0o600) {
                        let _ = unlinkat(self.dir.fd(), &c_name);
                        return Err(error);
                    }
                    return Ok((name, file));
                }
                Err(error) if error.raw_os_error() == Some(libc::EEXIST) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "cannot allocate staged credential name",
        ))
    }
}

impl Drop for StagedFiles {
    fn drop(&mut self) {
        for name in &self.names {
            if let Err(error) = self.dir.unlink_name(name) {
                eprintln!("portalis-helper: failed to remove staged credential: {error}");
            }
        }
    }
}

fn credential_extension(path: &Path) -> String {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension)
            if !extension.is_empty()
                && extension.len() <= 32
                && extension
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) =>
        {
            format!(".{extension}")
        }
        _ => String::new(),
    }
}

pub(super) fn verify_hip_script(path: &Path, invoking_uid: u32) -> Result<(), String> {
    let rejected = || file_error("hip_script");
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| rejected())?;
    let metadata = file.metadata().map_err(|_| rejected())?;
    if !metadata.is_file() || !owner_allowed(metadata.uid(), metadata.mode(), invoking_uid, false) {
        return Err(rejected());
    }
    Ok(())
}
