//! Optional Linux integration with `xdg-desktop-portal-termfilechooser`.
//!
//! Never runs automatically on install: only invoked after explicit user confirmation
//! in Settings -> General -> System integration when `xdg-desktop-portal-termfilechooser`
//! is detected on the system. Keeps a reversible backup of previous portal settings and
//! preserves unrelated keys and later external changes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;

const PORTAL_SECTION: &str = "[preferred]";
const PORTAL_KEY: &str = "org.freedesktop.impl.portal.FileChooser";
const PORTAL_VALUE: &str = "termfilechooser";

const TFC_SECTION: &str = "[filechooser]";
const TFC_CMD_KEY: &str = "cmd";

const WRAPPER_NAME: &str = "cajonera-wrapper.sh";
const BACKUP_NAME: &str = "cajonera-termfilechooser-backup.json";

#[derive(Debug, Serialize, Deserialize)]
struct PortalBackup {
    portals_conf: PathBuf,
    portals_existed: bool,
    previous_file_chooser: Option<String>,
    /// Text the new file started from when the user had none of their own.
    #[serde(default)]
    portals_seed: String,
    tfc_config: PathBuf,
    tfc_existed: bool,
    previous_cmd: Option<String>,
    wrapper: PathBuf,
}

/// Returns whether `xdg-desktop-portal-termfilechooser` is installed on this machine.
///
/// Always `false` outside Linux.
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        detect_linux_termfilechooser()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Returns whether Cajonera is currently configured as the `termfilechooser` backend.
pub fn is_enabled() -> io::Result<bool> {
    #[cfg(target_os = "linux")]
    {
        let config_home = linux_config_home()?;
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        is_enabled_at(&config_home, desktop.as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(false)
    }
}

/// Configure `xdg-desktop-portal-termfilechooser` to launch Cajonera in `--pick` mode.
///
/// Must only be called after explicit user confirmation.
pub fn enable() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let config_home = linux_config_home()?;
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let exe = program()?;
        let seed = portals_seed(&portals_search_dirs(&config_home), desktop.as_deref())?;
        enable_at(&config_home, desktop.as_deref(), &exe, &seed)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "termfilechooser integration is only available on Linux",
        ))
    }
}

/// Restore the previous portal and `termfilechooser` configuration from backup.
pub fn restore() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let config_home = linux_config_home()?;
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        restore_at(&config_home, desktop.as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "termfilechooser integration is only available on Linux",
        ))
    }
}

/// The program other parts of the desktop should start for Cajonera.
#[cfg(target_os = "linux")]
pub(super) fn program() -> io::Result<PathBuf> {
    resolve_program(
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("CAJONERA_EXE").as_deref(),
        std::env::current_exe,
    )
}

#[cfg(any(target_os = "linux", test))]
fn resolve_program(
    appimage: Option<&std::ffi::OsStr>,
    wrapper: Option<&std::ffi::OsStr>,
    current_exe: impl FnOnce() -> io::Result<PathBuf>,
) -> io::Result<PathBuf> {
    // An AppImage runs from a mount that disappears on exit: point at the image itself.
    if let Some(image) = appimage.filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(image));
    }
    // Wrapped installs (such as Nix's makeWrapper) run a hidden sibling binary
    // whose current_exe() bypasses the wrapper's runtime environment. Require
    // the wrapper to sit in the same directory as current_exe so an inherited
    // CAJONERA_EXE never redirects an unrelated build launched from a child shell.
    let exe = current_exe()?;
    if let Some(wrapper) = wrapper
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file() && path.parent() == exe.parent())
    {
        return Ok(wrapper);
    }
    Ok(exe)
}

#[cfg(target_os = "linux")]
fn linux_config_home() -> io::Result<PathBuf> {
    crate::platform::config_home()
        .ok_or_else(|| io::Error::other("XDG config directory unavailable"))
}

#[cfg(target_os = "linux")]
fn detect_linux_termfilechooser() -> bool {
    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from("/usr/local/share:/usr/share"));
    for dir in std::env::split_paths(&data_dirs) {
        if dir
            .join("xdg-desktop-portal/portals/termfilechooser.portal")
            .is_file()
        {
            return true;
        }
    }
    for bin in [
        "/usr/lib/xdg-desktop-portal-termfilechooser",
        "/usr/libexec/xdg-desktop-portal-termfilechooser",
        "/usr/lib64/xdg-desktop-portal-termfilechooser",
    ] {
        if Path::new(bin).is_file() {
            return true;
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join("xdg-desktop-portal-termfilechooser").is_file() {
                return true;
            }
        }
    }
    false
}

/// Resolve `~/.config/xdg-desktop-portal/<desktop>-portals.conf` (or `portals.conf`).
pub fn portals_conf_path(config_home: &Path, xdg_current_desktop: Option<&str>) -> PathBuf {
    let dir = config_home.join("xdg-desktop-portal");
    let desktop = xdg_current_desktop
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if valid_desktop(&desktop) {
        dir.join(format!("{desktop}-portals.conf"))
    } else {
        dir.join("portals.conf")
    }
}

/// Folders xdg-desktop-portal reads its configuration from, highest priority first.
#[cfg(target_os = "linux")]
fn portals_search_dirs(config_home: &Path) -> Vec<PathBuf> {
    let list = |key: &str, default: &str| {
        let value = std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| default.into());
        std::env::split_paths(&value).collect::<Vec<_>>()
    };
    let mut dirs = vec![config_home.to_path_buf()];
    dirs.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
    dirs.push(PathBuf::from("/etc"));
    dirs.extend(crate::platform::data_home());
    dirs.extend(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    dirs
}

/// The portal configuration in effect across `dirs`, or empty when there is none.
///
/// The portal uses the first file it finds and never merges them, so a new user file
/// has to start from this text or it would drop every other portal preference.
pub fn portals_seed(dirs: &[PathBuf], xdg_current_desktop: Option<&str>) -> io::Result<String> {
    let mut names: Vec<String> = xdg_current_desktop
        .unwrap_or_default()
        .split(':')
        .map(|desktop| desktop.trim().to_ascii_lowercase())
        .filter(|desktop| valid_desktop(desktop))
        .map(|desktop| format!("{desktop}-portals.conf"))
        .collect();
    names.push("portals.conf".to_owned());
    for dir in dirs {
        for name in &names {
            let (found, text) = read_optional(&dir.join("xdg-desktop-portal").join(name))?;
            if found {
                return Ok(text);
            }
        }
    }
    Ok(String::new())
}

fn valid_desktop(desktop: &str) -> bool {
    !desktop.is_empty()
        && desktop
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Resolve `~/.config/xdg-desktop-portal-termfilechooser/config`.
pub fn termfilechooser_config_path(config_home: &Path) -> PathBuf {
    config_home
        .join("xdg-desktop-portal-termfilechooser")
        .join("config")
}

/// Resolve `~/.config/xdg-desktop-portal-termfilechooser/cajonera-wrapper.sh`.
pub fn wrapper_script_path(config_home: &Path) -> PathBuf {
    config_home
        .join("xdg-desktop-portal-termfilechooser")
        .join(WRAPPER_NAME)
}

fn backup_file_path(config_home: &Path) -> PathBuf {
    config_home
        .join("xdg-desktop-portal-termfilechooser")
        .join(BACKUP_NAME)
}

/// POSIX single-quote escaping for shell scripts.
fn shell_quote(raw: &str) -> String {
    let mut quoted = String::with_capacity(raw.len() + 2);
    quoted.push('\'');
    for ch in raw.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Render the `xdg-desktop-portal-termfilechooser` wrapper script invoking `cajonera --pick`.
pub fn render_wrapper_script(cajonera_exe: &Path) -> String {
    let exe = shell_quote(&cajonera_exe.to_string_lossy());
    format!(
        "#!/bin/sh\n\
         # Generated by Cajonera (Settings -> General -> System integration).\n\
         # Invoked by xdg-desktop-portal-termfilechooser with:\n\
         #   $1=multiple $2=directory $3=save $4=path $5=out\n\
         set -eu\n\
         multiple=\"${{1:-0}}\"\n\
         directory=\"${{2:-0}}\"\n\
         save=\"${{3:-0}}\"\n\
         path=\"${{4:-}}\"\n\
         out=\"${{5:-}}\"\n\
         if [ \"$save\" = \"1\" ]; then\n\
         \tmode=\"save\"\n\
         elif [ \"$directory\" = \"1\" ]; then\n\
         \tmode=\"dir\"\n\
         elif [ \"$multiple\" = \"1\" ]; then\n\
         \tmode=\"files\"\n\
         else\n\
         \tmode=\"file\"\n\
         fi\n\
         if [ -n \"$path\" ]; then\n\
         \texec {exe} --pick \"$mode\" --out \"$out\" \"$path\"\n\
         else\n\
         \texec {exe} --pick \"$mode\" --out \"$out\"\n\
         fi\n"
    )
}

/// Read an INI key inside a specific `[section]`.
fn get_ini_key(text: &str, section: &str, key: &str) -> Option<String> {
    let mut in_section = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == section;
        } else if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

/// Set or remove an INI key inside a specific `[section]`, preserving all other lines.
fn set_ini_key(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let mut in_section = false;
    let mut section_found = false;
    let mut key_written = false;
    let mut out: Vec<String> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section
                && !key_written
                && let Some(v) = value
            {
                out.push(format!("{key}={v}"));
                key_written = true;
            }
            in_section = trimmed == section;
            if in_section {
                section_found = true;
            }
            out.push(line.to_owned());
            continue;
        }
        if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == key
        {
            if let Some(v) = value
                && !key_written
            {
                out.push(format!("{key}={v}"));
                key_written = true;
            }
            continue;
        }
        out.push(line.to_owned());
    }

    if let Some(v) = value
        && !key_written
    {
        if !section_found {
            if !out.is_empty() && !out.last().is_some_and(|l| l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(section.to_owned());
        }
        out.push(format!("{key}={v}"));
    }

    if out.is_empty() {
        String::new()
    } else {
        format!("{}\n", out.join("\n"))
    }
}

fn read_optional(path: &Path) -> io::Result<(bool, String)> {
    match fs::read_to_string(path) {
        Ok(text) => Ok((true, text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((false, String::new())),
        Err(e) => Err(e),
    }
}

fn write_atomic_str(path: &Path, text: &str) -> io::Result<()> {
    atomic_write(path, text.as_bytes()).map_err(|e| io::Error::other(e.to_string()))
}

fn only_empty_section(text: &str, section: &str) -> bool {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .all(|l| l == section)
}

/// Testable status check against an explicit XDG config root.
pub fn is_enabled_at(config_home: &Path, xdg_current_desktop: Option<&str>) -> io::Result<bool> {
    let portals = portals_conf_path(config_home, xdg_current_desktop);
    let tfc = termfilechooser_config_path(config_home);
    let wrapper = wrapper_script_path(config_home);

    let (_, portals_text) = read_optional(&portals)?;
    let (_, tfc_text) = read_optional(&tfc)?;
    let portal_ok =
        get_ini_key(&portals_text, PORTAL_SECTION, PORTAL_KEY).as_deref() == Some(PORTAL_VALUE);
    let cmd_ok = get_ini_key(&tfc_text, TFC_SECTION, TFC_CMD_KEY)
        .is_some_and(|cmd| Path::new(&cmd) == wrapper);
    Ok(portal_ok && cmd_ok && wrapper.is_file())
}

/// Testable enable against an explicit XDG config root. `seed` is the text a new
/// `portals.conf` starts from (see [`portals_seed`]).
pub fn enable_at(
    config_home: &Path,
    xdg_current_desktop: Option<&str>,
    cajonera_exe: &Path,
    seed: &str,
) -> io::Result<()> {
    let portals = portals_conf_path(config_home, xdg_current_desktop);
    let tfc = termfilechooser_config_path(config_home);
    let wrapper = wrapper_script_path(config_home);
    let backup_path = backup_file_path(config_home);

    let (portals_existed, mut portals_text) = read_optional(&portals)?;
    if !portals_existed {
        portals_text = seed.to_owned();
    }
    let (tfc_existed, tfc_text) = read_optional(&tfc)?;

    // Save a reversible backup only if we haven't already backed up an active setup.
    if !backup_path.exists() {
        let backup = PortalBackup {
            portals_conf: portals.clone(),
            portals_existed,
            previous_file_chooser: get_ini_key(&portals_text, PORTAL_SECTION, PORTAL_KEY),
            portals_seed: if portals_existed {
                String::new()
            } else {
                portals_text.clone()
            },
            tfc_config: tfc.clone(),
            tfc_existed,
            previous_cmd: get_ini_key(&tfc_text, TFC_SECTION, TFC_CMD_KEY),
            wrapper: wrapper.clone(),
        };
        let json = serde_json::to_string_pretty(&backup).map_err(io::Error::other)?;
        write_atomic_str(&backup_path, &format!("{json}\n"))?;
    }

    let script = render_wrapper_script(cajonera_exe);
    write_atomic_str(&wrapper, &script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))?;
    }

    let updated_tfc = set_ini_key(
        &tfc_text,
        TFC_SECTION,
        TFC_CMD_KEY,
        Some(&wrapper.to_string_lossy()),
    );
    write_atomic_str(&tfc, &updated_tfc)?;

    let updated_portals = set_ini_key(
        &portals_text,
        PORTAL_SECTION,
        PORTAL_KEY,
        Some(PORTAL_VALUE),
    );
    write_atomic_str(&portals, &updated_portals)?;
    Ok(())
}

/// Testable restore against an explicit XDG config root.
pub fn restore_at(config_home: &Path, xdg_current_desktop: Option<&str>) -> io::Result<()> {
    let backup_path = backup_file_path(config_home);
    let backup = match fs::read(&backup_path) {
        Ok(bytes) => {
            Some(serde_json::from_slice::<PortalBackup>(&bytes).map_err(io::Error::other)?)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };

    let portals = backup
        .as_ref()
        .map(|b| b.portals_conf.clone())
        .unwrap_or_else(|| portals_conf_path(config_home, xdg_current_desktop));
    let tfc = backup
        .as_ref()
        .map(|b| b.tfc_config.clone())
        .unwrap_or_else(|| termfilechooser_config_path(config_home));
    let wrapper = backup
        .as_ref()
        .map(|b| b.wrapper.clone())
        .unwrap_or_else(|| wrapper_script_path(config_home));

    // Only touch portals.conf if FileChooser still points to termfilechooser.
    let (portals_present, portals_text) = read_optional(&portals)?;
    if portals_present
        && get_ini_key(&portals_text, PORTAL_SECTION, PORTAL_KEY).as_deref() == Some(PORTAL_VALUE)
    {
        let prev = backup
            .as_ref()
            .and_then(|b| b.previous_file_chooser.as_deref());
        let restored = set_ini_key(&portals_text, PORTAL_SECTION, PORTAL_KEY, prev);
        // Remove the file only when it holds nothing beyond what it started from.
        let untouched = backup.as_ref().is_some_and(|b| {
            !b.portals_existed
                && (only_empty_section(&restored, PORTAL_SECTION)
                    || restored.trim_end() == b.portals_seed.trim_end())
        });
        if untouched {
            let _ = fs::remove_file(&portals);
        } else {
            write_atomic_str(&portals, &restored)?;
        }
    }

    // Only touch termfilechooser/config if cmd still points to our wrapper.
    let (tfc_present, tfc_text) = read_optional(&tfc)?;
    if tfc_present
        && get_ini_key(&tfc_text, TFC_SECTION, TFC_CMD_KEY)
            .is_some_and(|cmd| Path::new(&cmd) == wrapper)
    {
        let prev = backup.as_ref().and_then(|b| b.previous_cmd.as_deref());
        let restored = set_ini_key(&tfc_text, TFC_SECTION, TFC_CMD_KEY, prev);
        let created_by_us = backup.as_ref().is_some_and(|b| !b.tfc_existed);
        if created_by_us && only_empty_section(&restored, TFC_SECTION) {
            let _ = fs::remove_file(&tfc);
        } else {
            write_atomic_str(&tfc, &restored)?;
        }
    }

    if wrapper.is_file() {
        let _ = fs::remove_file(&wrapper);
    }
    if backup.is_some() {
        let _ = fs::remove_file(&backup_path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portals_conf_uses_first_desktop_component_or_generic_fallback() {
        let cfg = Path::new("/home/u/.config");
        assert_eq!(
            portals_conf_path(cfg, Some("KDE:Plasma")),
            cfg.join("xdg-desktop-portal/kde-portals.conf")
        );
        assert_eq!(
            portals_conf_path(cfg, Some("Hyprland")),
            cfg.join("xdg-desktop-portal/hyprland-portals.conf")
        );
        assert_eq!(
            portals_conf_path(cfg, None),
            cfg.join("xdg-desktop-portal/portals.conf")
        );
        assert_eq!(
            portals_conf_path(cfg, Some("../bad")),
            cfg.join("xdg-desktop-portal/portals.conf")
        );
    }

    #[test]
    fn wrapper_script_quotes_executable_and_maps_all_modes() {
        let script = render_wrapper_script(Path::new("/opt/my 'cajonera'/cajonera"));
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(
            script
                .contains("'/opt/my '\\''cajonera'\\''/cajonera' --pick \"$mode\" --out \"$out\"")
        );
        assert!(script.contains("mode=\"save\""));
        assert!(script.contains("mode=\"dir\""));
        assert!(script.contains("mode=\"files\""));
        assert!(script.contains("mode=\"file\""));
    }

    #[test]
    fn enable_and_restore_from_clean_config_removes_created_files() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = temp.path();
        let exe = Path::new("/usr/bin/cajonera");

        assert!(!is_enabled_at(cfg, Some("KDE")).unwrap());
        enable_at(cfg, Some("KDE"), exe, "").unwrap();
        assert!(is_enabled_at(cfg, Some("KDE")).unwrap());

        let portals = portals_conf_path(cfg, Some("KDE"));
        let portals_text = fs::read_to_string(&portals).unwrap();
        assert!(
            portals_text
                .contains("[preferred]\norg.freedesktop.impl.portal.FileChooser=termfilechooser\n")
        );

        restore_at(cfg, Some("KDE")).unwrap();
        assert!(!is_enabled_at(cfg, Some("KDE")).unwrap());
        assert!(!portals.exists());
        assert!(!termfilechooser_config_path(cfg).exists());
        assert!(!wrapper_script_path(cfg).exists());
    }

    #[test]
    fn enable_and_restore_preserves_existing_portal_and_tfc_keys() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = temp.path();
        let portals = portals_conf_path(cfg, Some("KDE"));
        let tfc = termfilechooser_config_path(cfg);
        fs::create_dir_all(portals.parent().unwrap()).unwrap();
        fs::create_dir_all(tfc.parent().unwrap()).unwrap();

        fs::write(
            &portals,
            "[preferred]\ndefault=kde\norg.freedesktop.impl.portal.FileChooser=kde\n",
        )
        .unwrap();
        fs::write(
            &tfc,
            "[filechooser]\ncmd=/usr/share/xdg-desktop-portal-termfilechooser/yazi-wrapper.sh\ndefault_dir=$HOME\n",
        )
        .unwrap();

        enable_at(cfg, Some("KDE"), Path::new("/usr/bin/cajonera"), "").unwrap();
        assert!(is_enabled_at(cfg, Some("KDE")).unwrap());

        // Simulate user adding another portal preference while Cajonera is active.
        let modified = format!(
            "{}org.freedesktop.impl.portal.ScreenCast=kde\n",
            fs::read_to_string(&portals).unwrap()
        );
        fs::write(&portals, modified).unwrap();

        restore_at(cfg, Some("KDE")).unwrap();
        assert!(!is_enabled_at(cfg, Some("KDE")).unwrap());

        let portals_after = fs::read_to_string(&portals).unwrap();
        assert!(portals_after.contains("default=kde"));
        assert!(portals_after.contains("org.freedesktop.impl.portal.FileChooser=kde"));
        assert!(portals_after.contains("org.freedesktop.impl.portal.ScreenCast=kde"));

        let tfc_after = fs::read_to_string(&tfc).unwrap();
        assert!(
            tfc_after.contains("cmd=/usr/share/xdg-desktop-portal-termfilechooser/yazi-wrapper.sh")
        );
        assert!(tfc_after.contains("default_dir=$HOME"));
    }

    #[test]
    fn a_new_portals_file_keeps_the_system_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = temp.path().join("config");
        let system = temp.path().join("system");
        let conf = system.join("xdg-desktop-portal/kde-portals.conf");
        fs::create_dir_all(conf.parent().unwrap()).unwrap();
        let text = "[preferred]\ndefault=kde\norg.freedesktop.impl.portal.Settings=kde;gtk\n";
        fs::write(&conf, text).unwrap();

        let seed = portals_seed(&[cfg.clone(), system], Some("KDE")).unwrap();
        assert_eq!(seed, text);
        enable_at(&cfg, Some("KDE"), Path::new("/usr/bin/cajonera"), &seed).unwrap();
        let portals = portals_conf_path(&cfg, Some("KDE"));
        let written = fs::read_to_string(&portals).unwrap();
        assert!(written.contains("default=kde\n"));
        assert!(written.contains("Settings=kde;gtk\n"));
        assert!(is_enabled_at(&cfg, Some("KDE")).unwrap());

        restore_at(&cfg, Some("KDE")).unwrap();
        assert!(!portals.exists(), "the system file applies again");
        assert_eq!(fs::read_to_string(&conf).unwrap(), text);
    }

    #[test]
    fn restore_does_not_clobber_external_portal_change() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = temp.path();
        enable_at(cfg, Some("sway"), Path::new("/usr/bin/cajonera"), "").unwrap();

        let portals = portals_conf_path(cfg, Some("sway"));
        fs::write(
            &portals,
            "[preferred]\norg.freedesktop.impl.portal.FileChooser=gtk\n",
        )
        .unwrap();

        restore_at(cfg, Some("sway")).unwrap();
        assert_eq!(
            get_ini_key(
                &fs::read_to_string(&portals).unwrap(),
                PORTAL_SECTION,
                PORTAL_KEY
            )
            .as_deref(),
            Some("gtk")
        );
    }

    #[test]
    fn resolve_program_prefers_appimage_then_existing_wrapper_then_current_exe() {
        let temp = tempfile::tempdir().unwrap();
        let wrapper = temp.path().join("cajonera");
        fs::write(&wrapper, "#!/bin/sh\n").unwrap();
        let fallback = temp.path().join(".cajonera-wrapped");
        let appimage = temp.path().join("Cajonera.AppImage");

        let resolved = resolve_program(
            Some(appimage.as_os_str()),
            Some(wrapper.as_os_str()),
            || Ok(fallback.clone()),
        )
        .unwrap();
        assert_eq!(resolved, appimage);

        let resolved =
            resolve_program(None, Some(wrapper.as_os_str()), || Ok(fallback.clone())).unwrap();
        assert_eq!(resolved, wrapper);

        let missing = temp.path().join("missing-wrapper");
        let resolved =
            resolve_program(None, Some(missing.as_os_str()), || Ok(fallback.clone())).unwrap();
        assert_eq!(resolved, fallback);

        let resolved = resolve_program(
            None,
            Some(std::ffi::OsStr::new("relative/cajonera")),
            || Ok(fallback.clone()),
        )
        .unwrap();
        assert_eq!(resolved, fallback);

        let other_dir = tempfile::tempdir().unwrap();
        let other_build = other_dir.path().join("cajonera");
        let resolved =
            resolve_program(None, Some(wrapper.as_os_str()), || Ok(other_build.clone())).unwrap();
        assert_eq!(resolved, other_build);
    }
}
