//! XDG autostart entry (`$XDG_CONFIG_HOME/autostart/portalis.desktop`).
//!

use std::fs;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "portalis.desktop";

pub fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("autostart").join(FILE_NAME))
}

pub fn is_enabled() -> bool {
    path().is_some_and(|path| is_enabled_at(&path))
}

// `Hidden=true` is how desktops disable autostart without deleting the file.
fn is_enabled_at(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| {
        !text
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case("Hidden=true"))
    })
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let path = path().ok_or("No config directory is available")?;
    if enabled {
        let exe = std::env::current_exe()
            .map_err(|error| format!("Could not find the portalis binary: {error}"))?;
        write_entry(&path, &exe)
    } else {
        remove_entry(&path)
    }
}

fn write_entry(path: &Path, exe: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| format!("Could not enable autostart: {error}"))?;
    }
    fs::write(path, desktop_entry(exe))
        .map_err(|error| format!("Could not enable autostart: {error}"))
}

fn remove_entry(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not disable autostart: {error}")),
    }
}

fn exec_arg(exe: &Path) -> String {
    let raw = exe.to_string_lossy();
    if raw
        .chars()
        .any(|c| c.is_whitespace() || "\"'\\$`<>~|&;*?#()".contains(c))
    {
        let mut quoted = String::from("\"");
        for c in raw.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted.push('"');
        quoted
    } else {
        raw.into_owned()
    }
    // `%` must be doubled in every Exec value.
    .replace('%', "%%")
}

fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=portalis\n\
         Comment=Unofficial GlobalProtect desktop client\n\
         Exec={}\n\
         Icon=portalis\n\
         Terminal=false\n\
         StartupWMClass=portalis\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_arg(exe)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_uses_the_absolute_binary_and_quotes_when_needed() {
        let plain = desktop_entry(Path::new("/usr/local/bin/portalis"));
        assert!(plain.contains("\nExec=/usr/local/bin/portalis\n"));
        assert!(plain.starts_with("[Desktop Entry]\nType=Application\n"));

        assert_eq!(
            exec_arg(Path::new("/home/a b/bin/portalis")),
            "\"/home/a b/bin/portalis\""
        );
        assert_eq!(
            exec_arg(Path::new("/opt/100%/portalis")),
            "/opt/100%%/portalis"
        );
    }

    #[test]
    fn write_detect_and_remove_the_entry() {
        let dir = std::env::temp_dir().join(format!("portalis-autostart-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("autostart").join(FILE_NAME);
        assert!(!is_enabled_at(&path));

        write_entry(&path, Path::new("/usr/bin/portalis")).unwrap();
        assert!(is_enabled_at(&path));

        fs::write(&path, "[Desktop Entry]\nHidden=true\n").unwrap();
        assert!(!is_enabled_at(&path));

        remove_entry(&path).unwrap();
        remove_entry(&path).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
