use super::*;

const NEW_FILE_MODE: u32 = 0o600;
const MAX_SYMLINK_DEPTH: usize = 32;
const TEMP_ATTEMPTS: u64 = 64;

impl Config {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("portalis").join("config.toml"))
    }

    pub fn load() -> (Self, Option<String>) {
        let Some(path) = Self::path() else {
            return (
                Self::default(),
                Some("cannot determine the config directory, using defaults".to_string()),
            );
        };
        Self::load_from(&path)
    }

    pub(crate) fn load_from(path: &Path) -> (Self, Option<String>) {
        let path = Self::resolve_destination(path);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Self::with_source(&path), None);
            }
            Err(error) => {
                return (
                    Self::with_source(&path),
                    Some(format!(
                        "could not read {}: {error}. Using defaults",
                        path.display()
                    )),
                );
            }
        };
        let contents = match String::from_utf8(bytes) {
            Ok(contents) => contents,
            Err(error) => {
                let backup_note = Self::backup_note(&path, error.as_bytes());
                return (
                    Self::with_source(&path),
                    Some(format!(
                        "could not parse {}: {}. Using defaults ({backup_note})",
                        path.display(),
                        error.utf8_error()
                    )),
                );
            }
        };

        match toml::from_str::<Self>(&contents) {
            Ok(mut config) => {
                config.source = Some(path.clone());
                let migration = config.migrate();
                if !migration.changed {
                    return (config, None);
                }
                let save_note = match Self::backup(&path, contents.as_bytes()) {
                    Ok(backup) => match config.save_to(&path) {
                        Ok(()) => format!(
                            "backup saved to {} and the normalized config was saved",
                            backup.display()
                        ),
                        Err(error) => format!(
                            "backup saved to {} but the normalized config could not be saved: {error}",
                            backup.display()
                        ),
                    },
                    // Never replace the config unless the original contents were backed up.
                    Err(error) => {
                        format!("could not back up the file: {error}. Normalized config not saved")
                    }
                };
                (
                    config,
                    Some(format!(
                        "{} ({}). {}",
                        migration.describe(),
                        path.display(),
                        save_note
                    )),
                )
            }
            Err(error) => {
                let backup_note = Self::backup_note(&path, contents.as_bytes());
                (
                    Self::with_source(&path),
                    Some(format!(
                        "could not parse {}: {error}. Using defaults ({backup_note})",
                        path.display()
                    )),
                )
            }
        }
    }

    fn backup_note(path: &Path, contents: &[u8]) -> String {
        match Self::backup(path, contents) {
            Ok(backup) => format!("backup saved to {}", backup.display()),
            Err(error) => format!("could not back up the file: {error}"),
        }
    }

    fn with_source(path: &Path) -> Self {
        Self {
            source: Some(path.to_path_buf()),
            ..Self::default()
        }
    }

    // Follow symlinks so saving updates the link target (stow/dotfiles); a missing target is kept.
    fn resolve_destination(path: &Path) -> PathBuf {
        let mut current = path.to_path_buf();
        for _ in 0..MAX_SYMLINK_DEPTH {
            let metadata = match std::fs::symlink_metadata(&current) {
                Ok(metadata) => metadata,
                Err(_) => break,
            };
            if !metadata.file_type().is_symlink() {
                break;
            }
            let target = match std::fs::read_link(&current) {
                Ok(target) => target,
                Err(_) => break,
            };
            current = if target.is_absolute() {
                target
            } else {
                match current.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent.join(target),
                    _ => target,
                }
            };
        }
        current
    }

    fn backup(path: &Path, contents: &[u8]) -> Result<PathBuf> {
        let backup = path.with_extension("toml.bak");
        Self::write_atomic(&backup, contents)?;
        Ok(backup)
    }

    pub fn save(&self) -> Result<()> {
        let path = self
            .source
            .clone()
            .or_else(Self::path)
            .context("cannot determine config directory")?;
        self.save_to(&path)
    }

    pub(super) fn save_to(&self, path: &Path) -> Result<()> {
        let destination = Self::resolve_destination(path);
        let mut config = self.clone();
        config.migrate();
        let contents = toml::to_string_pretty(&config)?;
        Self::write_atomic(&destination, contents.as_bytes())
    }

    // Atomic replace: temp file is created `create_new` beside the target with owner-only mode.
    fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;

        let mode = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => metadata.permissions().mode() & 0o7777,
            Ok(_) => bail!("{} is not a regular file", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => NEW_FILE_MODE,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("reading metadata for {}", path.display()))
            }
        };

        let (temp, mut file) = Self::create_temp_file(directory, path)?;
        let written = (|| -> std::io::Result<()> {
            file.write_all(contents)?;
            file.sync_all()?;
            Ok(())
        })();
        let result = written.and_then(|()| std::fs::rename(&temp, path));
        if let Err(error) = result {
            drop(file);
            let _ = std::fs::remove_file(&temp);
            return Err(error).with_context(|| format!("writing {}", path.display()));
        }

        // Apply the preserved mode only after contents are complete, so the temp file is never world-readable.
        file.set_permissions(Permissions::from_mode(mode))
            .with_context(|| format!("setting permissions on {}", path.display()))?;
        Ok(())
    }

    fn create_temp_file(directory: &Path, path: &Path) -> Result<(PathBuf, File)> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let stem = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.toml");
        for _ in 0..TEMP_ATTEMPTS {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let candidate = directory.join(format!(
                ".{stem}.{}.{counter}.{nanos}.tmp",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(NEW_FILE_MODE)
                .open(&candidate)
            {
                Ok(file) => return Ok((candidate, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("creating a temporary config next to {}", path.display())
                    })
                }
            }
        }
        bail!(
            "could not create a unique temporary config next to {}",
            path.display()
        )
    }
}
