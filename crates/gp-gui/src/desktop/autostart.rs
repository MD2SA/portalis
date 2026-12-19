//! XDG autostart entry (`$XDG_CONFIG_HOME/autostart/portalis.desktop`).
//!

use std::fs;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "portalis.desktop";
const BIN_NAME: &str = "portalis";

pub(crate) fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("autostart").join(FILE_NAME))
}

pub(crate) fn is_enabled() -> bool {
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

pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    let path = path().ok_or("No config directory is available")?;
    if enabled {
        write_entry(&path, &exec_target()?)
    } else {
        remove_entry(&path)
    }
}

/// Bare `portalis` when the running binary is the one on PATH and lives in a standard system
/// directory (the graphical session's autostart PATH may lack `~/.cargo/bin` or `~/.local/bin`),
/// so the entry survives upgrades and moves; otherwise the absolute path.
fn exec_target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not find the portalis binary: {error}"))?;
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let on_path = std::env::split_paths(&path_var).map(|dir| dir.join(BIN_NAME));
    Ok(choose_target(&exe, on_path))
}

const SYSTEM_BIN_DIRS: &[&str] = &["/usr/bin", "/usr/local/bin", "/bin"];

fn choose_target(exe: &Path, path_candidates: impl IntoIterator<Item = PathBuf>) -> PathBuf {
    choose_target_in(exe, path_candidates, SYSTEM_BIN_DIRS)
}

fn choose_target_in(
    exe: &Path,
    path_candidates: impl IntoIterator<Item = PathBuf>,
    system_dirs: &[&str],
) -> PathBuf {
    let exe_real = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let found = path_candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .and_then(|candidate| fs::canonicalize(candidate).ok());
    let in_system_dir = exe_real
        .parent()
        .is_some_and(|dir| system_dirs.iter().any(|system| dir == Path::new(system)));
    if in_system_dir && found.as_deref() == Some(exe_real.as_path()) {
        PathBuf::from(BIN_NAME)
    } else {
        exe.to_path_buf()
    }
}

/// Split an `Exec=` value into its unquoted command word and the verbatim remainder.
fn split_command(value: &str) -> Option<(String, &str)> {
    let value = value.trim_start();
    let (command, rest) = if let Some(quoted) = value.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = quoted.char_indices();
        let mut end = quoted.len();
        while let Some((index, c)) = chars.next() {
            match c {
                '"' => {
                    end = index + 1;
                    break;
                }
                '\\' => out.extend(chars.next().map(|(_, c)| c)),
                c => out.push(c),
            }
        }
        (out, &quoted[end..])
    } else {
        let end = value.find(char::is_whitespace).unwrap_or(value.len());
        (value[..end].to_string(), &value[end..])
    };
    (!command.is_empty()).then(|| (command.replace("%%", "%"), rest))
}

/// The `Exec=` command word of an entry, unquoted; `None` if there is no usable `Exec=` line.
fn stored_command(text: &str) -> Option<String> {
    let value = text.lines().find_map(|line| line.strip_prefix("Exec="))?;
    split_command(value).map(|(command, _)| command)
}

/// A bare command is resolved through PATH by the desktop, so only absolute paths can go stale.
fn entry_is_stale(text: &str, exists: impl Fn(&Path) -> bool) -> bool {
    match stored_command(text) {
        Some(command) if command.starts_with('/') => !exists(Path::new(&command)),
        Some(_) => false,
        None => true,
    }
}

/// Rewrite an enabled entry whose absolute `Exec=` no longer exists. Other lines are kept.
pub(crate) fn repair_if_stale() {
    let Some(path) = path() else { return };
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    if !is_enabled_at(&path) || !entry_is_stale(&text, Path::is_file) {
        return;
    }
    let Ok(target) = exec_target() else { return };
    let rewritten = replace_exec(&text, &target);
    if rewritten != text {
        if let Err(error) = fs::write(&path, rewritten) {
            eprintln!("portalis: could not update the autostart entry: {error}");
        }
    }
}

/// Replace the command word of the `[Desktop Entry]` `Exec=` line, keeping its arguments and every
/// other group untouched. A missing line is inserted at the end of that group.
fn replace_exec(text: &str, exe: &Path) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_entry = false;
    let mut found = false;
    let mut insert_at = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_entry = trimmed == "[Desktop Entry]";
            out.push(line.to_string());
            if in_entry {
                insert_at = Some(out.len());
            }
            continue;
        }
        if in_entry && !found && line.starts_with("Exec=") {
            found = true;
            let rest = split_command(&line["Exec=".len()..]).map_or("", |(_, rest)| rest);
            out.push(format!("Exec={}{rest}", exec_arg(exe)));
        } else {
            out.push(line.to_string());
        }
        if in_entry && !trimmed.is_empty() {
            insert_at = Some(out.len());
        }
    }
    if !found {
        let exec = format!("Exec={}", exec_arg(exe));
        match insert_at {
            Some(index) => out.insert(index, exec),
            None => out.extend(["[Desktop Entry]".to_string(), exec]),
        }
    }
    out.join("\n") + "\n"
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
    fn entry_uses_the_given_binary_and_quotes_when_needed() {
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
    fn target_is_bare_only_when_the_running_binary_is_on_path() {
        let dir = std::env::temp_dir().join(format!("portalis-target-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (bin, other) = (dir.join("bin"), dir.join("other"));
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(bin.join("portalis"), "").unwrap();
        fs::write(other.join("portalis"), "").unwrap();

        let on_path = vec![dir.join("missing").join("portalis"), bin.join("portalis")];
        // Not a system directory: PATH may differ in the graphical session.
        assert_eq!(
            choose_target(&bin.join("portalis"), on_path.clone()),
            bin.join("portalis")
        );
        let bin_real = fs::canonicalize(&bin).unwrap();
        let system = [bin_real.to_str().unwrap()];
        assert_eq!(
            choose_target_in(&bin.join("portalis"), on_path.clone(), &system),
            Path::new("portalis")
        );
        assert_eq!(
            choose_target_in(&other.join("portalis"), on_path, &system),
            other.join("portalis")
        );
        assert_eq!(
            choose_target(&other.join("portalis"), Vec::new()),
            other.join("portalis")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stored_command_unquotes_and_staleness_ignores_bare_names() {
        assert_eq!(
            stored_command("[Desktop Entry]\nExec=/usr/bin/portalis --x\n").as_deref(),
            Some("/usr/bin/portalis")
        );
        assert_eq!(
            stored_command("Exec=\"/home/a b/portalis\" %%u\n").as_deref(),
            Some("/home/a b/portalis")
        );
        assert_eq!(stored_command("Name=x\n"), None);

        assert!(entry_is_stale("Exec=/gone/portalis\n", |_| false));
        assert!(!entry_is_stale("Exec=/here/portalis\n", |_| true));
        assert!(!entry_is_stale("Exec=portalis\n", |_| false));
        assert!(entry_is_stale("Name=x\n", |_| true));
    }

    #[test]
    fn replace_exec_changes_only_the_exec_line() {
        let old = desktop_entry(Path::new("/old/portalis"));
        let new = replace_exec(&old, Path::new("portalis"));
        assert_eq!(new, desktop_entry(Path::new("portalis")));
        let custom = "[Desktop Entry]\nExec=/old/p\nX-Custom=1\n";
        assert_eq!(
            replace_exec(custom, Path::new("/new/p")),
            "[Desktop Entry]\nExec=/new/p\nX-Custom=1\n"
        );
    }

    #[test]
    fn replace_exec_keeps_arguments_and_other_groups() {
        let text = "[Desktop Entry]\nExec=\"/old dir/p\" --hidden %%u\nName=x\n\n\
                    [Desktop Action new]\nExec=/old/p --new\n";
        assert_eq!(
            replace_exec(text, Path::new("/new/p")),
            "[Desktop Entry]\nExec=/new/p --hidden %%u\nName=x\n\n\
             [Desktop Action new]\nExec=/old/p --new\n"
        );
        assert_eq!(
            replace_exec(
                "[Desktop Entry]\nExec=/old/p --a  b\n",
                Path::new("portalis")
            ),
            "[Desktop Entry]\nExec=portalis --a  b\n"
        );
    }

    #[test]
    fn replace_exec_inserts_into_the_desktop_entry_group() {
        let text = "[Desktop Entry]\nName=x\n\n[Desktop Action new]\nExec=/a\n";
        assert_eq!(
            replace_exec(text, Path::new("/new/p")),
            "[Desktop Entry]\nName=x\nExec=/new/p\n\n[Desktop Action new]\nExec=/a\n"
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
