//! XDG autostart entry (`$XDG_CONFIG_HOME/autostart/gp-tui.desktop`).
//!
//! The file itself is the source of truth: the toggle reflects whether it
//! exists, so removing it by hand or through a desktop's startup manager is
//! picked up on the next launch.

use std::fs;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "gp-tui.desktop";

pub fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("autostart").join(FILE_NAME))
}

pub fn is_enabled() -> bool {
    path().is_some_and(|path| is_enabled_at(&path))
}

/// A `Hidden=true` entry is how desktops disable autostart without deleting
/// the file, so it counts as off.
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
            .map_err(|error| format!("Could not find the gp-gui binary: {error}"))?;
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

/// Quote an `Exec` argument per the Desktop Entry spec when needed.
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
         Name=gp-tui\n\
         Comment=Unofficial GlobalProtect desktop client\n\
         Exec={}\n\
         Icon=gp-tui\n\
         Terminal=false\n\
         StartupWMClass=gp-tui\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_arg(exe)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_uses_the_absolute_binary_and_quotes_when_needed() {
        let plain = desktop_entry(Path::new("/usr/local/bin/gp-gui"));
        assert!(plain.contains("\nExec=/usr/local/bin/gp-gui\n"));
        assert!(plain.starts_with("[Desktop Entry]\nType=Application\n"));

        assert_eq!(
            exec_arg(Path::new("/home/a b/bin/gp-gui")),
            "\"/home/a b/bin/gp-gui\""
        );
        assert_eq!(exec_arg(Path::new("/opt/100%/gp-gui")), "/opt/100%%/gp-gui");
    }

    #[test]
    fn write_detect_and_remove_the_entry() {
        let dir = std::env::temp_dir().join(format!("gp-gui-autostart-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("autostart").join(FILE_NAME);
        assert!(!is_enabled_at(&path));

        write_entry(&path, Path::new("/usr/bin/gp-gui")).unwrap();
        assert!(is_enabled_at(&path));

        fs::write(&path, "[Desktop Entry]\nHidden=true\n").unwrap();
        assert!(!is_enabled_at(&path));

        remove_entry(&path).unwrap();
        remove_entry(&path).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
