//! Per-user default file manager integration. All operations may block.
use std::io;

/// Returns whether Cajonera currently handles folders for this account.
pub fn is_default() -> io::Result<bool> {
    platform::is_default()
}
/// Set Cajonera as the default after the caller obtains confirmation.
pub fn set_default() -> io::Result<()> {
    platform::set_default()
}
/// Restore the previous default after the caller obtains confirmation.
pub fn restore() -> io::Result<()> {
    platform::restore()
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use crate::desktop::mimeapps::{self, MimeApps};
    use serde::{Deserialize, Serialize};
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
    };
    const MIME: &str = "inode/directory";
    const ID: &str = "cajonera.desktop";
    const BACKUP: &str = "cajonera-default-file-manager.json";

    #[derive(Serialize, Deserialize)]
    struct Backup {
        path: PathBuf,
        value: Option<String>,
    }

    fn config() -> io::Result<PathBuf> {
        crate::platform::config_home()
            .ok_or_else(|| io::Error::other("XDG config directory unavailable"))
    }
    fn current() -> Option<String> {
        Command::new("xdg-mime")
            .args(["query", "default", MIME])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| MimeApps::from_env().default_for(MIME).map(str::to_owned))
    }
    pub fn is_default() -> io::Result<bool> {
        Ok(current().as_deref() == Some(ID))
    }
    fn target(config: &Path) -> PathBuf {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let name = desktop.split(':').next().unwrap_or("").to_ascii_lowercase();
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            config.join(format!("{name}-mimeapps.list"))
        } else {
            config.join("mimeapps.list")
        }
    }
    fn read(path: &Path) -> io::Result<String> {
        match fs::read_to_string(path) {
            Ok(s) => Ok(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }
    fn value(text: &str) -> Option<String> {
        let mut section = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                section = line == "[Default Applications]";
            } else if section
                && let Some((key, val)) = line.split_once('=')
                && key.trim() == MIME
            {
                return Some(val.trim().to_owned());
            }
        }
        None
    }
    fn write(path: &Path, text: &str) -> io::Result<()> {
        use std::io::Write;
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("invalid association path"))?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
    fn replace(text: &str, previous: Option<&str>) -> String {
        let mut section = false;
        let mut result = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                section = trimmed == "[Default Applications]";
            }
            if section
                && trimmed
                    .split_once('=')
                    .is_some_and(|(key, _)| key.trim() == MIME)
            {
                continue;
            }
            result.push(line);
        }
        let text = if result.is_empty() {
            String::new()
        } else {
            format!("{}\n", result.join("\n"))
        };
        match previous {
            Some(v) => {
                // set_key_in_text adds the final semicolon; preserve the full ordered list.
                mimeapps::set_key_in_text(&text, MIME, v.trim_end_matches(';'))
            }
            None => text,
        }
    }
    fn set_at(config: &Path, path: &Path) -> io::Result<()> {
        fs::create_dir_all(config)?;
        let text = read(path)?;
        let backup_path = config.join(BACKUP);
        if mimeapps::default_in_text(&text, MIME).as_deref() != Some(ID) {
            let backup = Backup {
                path: path.to_owned(),
                value: value(&text),
            };
            write(
                &backup_path,
                &serde_json::to_string(&backup).map_err(io::Error::other)?,
            )?;
            if path.exists() {
                fs::copy(path, config.join("cajonera-mimeapps.list.bak"))?;
            }
        }
        write(path, &mimeapps::set_key_in_text(&text, MIME, ID))
    }
    fn restore_at(config: &Path, fallback: &Path) -> io::Result<()> {
        let backup_path = config.join(BACKUP);
        let backup = match fs::read(&backup_path) {
            Ok(bytes) => Some(serde_json::from_slice::<Backup>(&bytes).map_err(io::Error::other)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let path = backup.as_ref().map_or(fallback, |b| b.path.as_path());
        if path.parent() != Some(config) {
            return Err(io::Error::other("invalid default file manager backup path"));
        }
        let text = read(path)?;
        if mimeapps::default_in_text(&text, MIME).as_deref() == Some(ID) {
            write(
                path,
                &replace(&text, backup.as_ref().and_then(|b| b.value.as_deref())),
            )?;
        }
        if backup.is_some() {
            fs::remove_file(backup_path)?;
        } else {
            // Installers can have registered the generic XDG file even on KDE.
            let generic = config.join("mimeapps.list");
            if generic != path {
                let text = read(&generic)?;
                if mimeapps::default_in_text(&text, MIME).as_deref() == Some(ID) {
                    write(&generic, &replace(&text, None))?;
                }
            }
        }
        Ok(())
    }
    fn refresh() {
        let _ = Command::new("kbuildsycoca6").output();
    }
    pub fn set_default() -> io::Result<()> {
        let config = config()?;
        let path = target(&config);
        set_at(&config, &path)?;
        refresh();
        if !is_default()? {
            return Err(io::Error::other(
                "the desktop did not select cajonera.desktop; check Default Applications",
            ));
        }
        Ok(())
    }
    pub fn restore() -> io::Result<()> {
        let config = config()?;
        let path = target(&config);
        restore_at(&config, &path)?;
        refresh();
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn restores_only_directory_association_and_keeps_other_changes() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mimeapps.list");
            fs::write(&path, "[Default Applications]\ninode/directory=old.desktop;other.desktop;\ntext/plain=old.txt;\n").unwrap();
            set_at(dir.path(), &path).unwrap();
            let changed = fs::read_to_string(&path)
                .unwrap()
                .replace("text/plain=old.txt;", "text/plain=new.txt;");
            fs::write(&path, changed).unwrap();
            restore_at(dir.path(), &path).unwrap();
            let restored = fs::read_to_string(path).unwrap();
            assert!(restored.contains("inode/directory=old.desktop;other.desktop;"));
            assert!(restored.contains("text/plain=new.txt;"));
        }
        #[test]
        fn restoration_does_not_override_an_external_change() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mimeapps.list");
            set_at(dir.path(), &path).unwrap();
            fs::write(
                &path,
                "[Default Applications]\ninode/directory=external.desktop;\n",
            )
            .unwrap();
            restore_at(dir.path(), &path).unwrap();
            assert_eq!(
                mimeapps::default_in_text(&fs::read_to_string(path).unwrap(), MIME).as_deref(),
                Some("external.desktop")
            );
        }
        #[test]
        fn installer_association_is_removed_from_generic_file_on_kde() {
            let dir = tempfile::tempdir().unwrap();
            let generic = dir.path().join("mimeapps.list");
            let kde = dir.path().join("kde-mimeapps.list");
            fs::write(&generic, "[Default Applications]\ninode/directory=cajonera.desktop;\ntext/plain=editor.desktop;\n").unwrap();
            restore_at(dir.path(), &kde).unwrap();
            let text = fs::read_to_string(generic).unwrap();
            assert_eq!(mimeapps::default_in_text(&text, MIME), None);
            assert!(text.contains("text/plain=editor.desktop;"));
        }
        #[test]
        fn repeated_activation_preserves_original_backup() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mimeapps.list");
            fs::write(
                &path,
                "[Default Applications]\ninode/directory=old.desktop;\n",
            )
            .unwrap();
            set_at(dir.path(), &path).unwrap();
            set_at(dir.path(), &path).unwrap();
            restore_at(dir.path(), &path).unwrap();
            assert_eq!(
                mimeapps::default_in_text(&fs::read_to_string(path).unwrap(), MIME).as_deref(),
                Some("old.desktop")
            );
        }
        #[test]
        fn restoration_without_backup_removes_only_cajonera() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mimeapps.list");
            fs::write(&path, "[Default Applications]\ninode/directory=cajonera.desktop;\ntext/plain=editor.desktop;\n").unwrap();
            restore_at(dir.path(), &path).unwrap();
            let text = fs::read_to_string(path).unwrap();
            assert_eq!(mimeapps::default_in_text(&text, MIME), None);
            assert!(text.contains("text/plain=editor.desktop;"));
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
        process::Command,
    };

    const BUNDLE_ID: &str = "com.github.javicordero.cajonera";
    const BACKUP_FILE: &str = "default-file-manager-backup.json";

    #[derive(Debug, Default, Serialize, Deserialize)]
    struct Backup {
        #[serde(default)]
        previous_ns_file_viewer: Option<String>,
    }

    fn backup_path() -> io::Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("HOME directory unavailable"))?;
        Ok(home
            .join("Library")
            .join("Application Support")
            .join("cajonera")
            .join(BACKUP_FILE))
    }

    fn read_viewer() -> io::Result<Option<String>> {
        let output = Command::new("/usr/bin/defaults")
            .args(["read", "-g", "NSFileViewer"])
            .output()?;
        if !output.status.success() {
            return Ok(None);
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((!value.is_empty()).then_some(value))
    }

    fn write_viewer(bundle_id: &str) -> io::Result<()> {
        let status = Command::new("/usr/bin/defaults")
            .args(["write", "-g", "NSFileViewer", "-string", bundle_id])
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "defaults write NSFileViewer exited with {status}"
            )));
        }
        Ok(())
    }

    fn delete_viewer() -> io::Result<()> {
        let status = Command::new("/usr/bin/defaults")
            .args(["delete", "-g", "NSFileViewer"])
            .status()?;
        if !status.success() && read_viewer()?.is_some() {
            return Err(io::Error::other(format!(
                "defaults delete NSFileViewer exited with {status}"
            )));
        }
        Ok(())
    }

    fn write_backup(path: &Path, backup: &Backup) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("invalid backup path"))?;
        fs::create_dir_all(dir)?;
        let text = serde_json::to_string_pretty(backup).map_err(io::Error::other)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    fn read_backup(path: &Path) -> io::Result<Option<Backup>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn save_backup_if_needed(path: &Path, current: Option<&str>) -> io::Result<()> {
        if path.exists() || current == Some(BUNDLE_ID) {
            return Ok(());
        }
        write_backup(
            path,
            &Backup {
                previous_ns_file_viewer: current.map(str::to_owned),
            },
        )
    }

    pub fn is_default() -> io::Result<bool> {
        Ok(read_viewer()?.as_deref() == Some(BUNDLE_ID))
    }

    pub fn set_default() -> io::Result<()> {
        let current = read_viewer()?;
        let path = backup_path()?;
        save_backup_if_needed(&path, current.as_deref())?;
        write_viewer(BUNDLE_ID)
    }

    pub fn restore() -> io::Result<()> {
        let path = backup_path()?;
        let backup = read_backup(&path)?;
        if read_viewer()?.as_deref() == Some(BUNDLE_ID) {
            match backup
                .as_ref()
                .and_then(|b| b.previous_ns_file_viewer.as_deref())
                .filter(|v| !v.is_empty() && *v != BUNDLE_ID)
            {
                Some(prev) => write_viewer(prev)?,
                None => delete_viewer()?,
            }
        }
        if backup.is_some() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn repeated_backup_preserves_original_viewer() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(BACKUP_FILE);
            save_backup_if_needed(&path, Some("com.apple.finder")).unwrap();
            save_backup_if_needed(&path, Some(BUNDLE_ID)).unwrap();
            save_backup_if_needed(&path, Some("com.example.other")).unwrap();
            let saved = read_backup(&path).unwrap().unwrap();
            assert_eq!(
                saved.previous_ns_file_viewer.as_deref(),
                Some("com.apple.finder")
            );
        }

        #[test]
        fn backup_handles_installer_extra_fields() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(BACKUP_FILE);
            fs::write(
                &path,
                r#"{"previous_ns_file_viewer": null, "previous_public_folder_handlers": []}"#,
            )
            .unwrap();
            let saved = read_backup(&path).unwrap().unwrap();
            assert_eq!(saved.previous_ns_file_viewer, None);
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::*;
    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "default file manager integration is unavailable",
        )
    }
    pub fn is_default() -> io::Result<bool> {
        Err(unsupported())
    }
    pub fn set_default() -> io::Result<()> {
        Err(unsupported())
    }
    pub fn restore() -> io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows_registry::{CURRENT_USER, Key};
    const BACKUP: &str = r"Software\Cajonera\Installer";
    const SHELLS: [(&str, &str, &str); 2] = [
        (
            r"Software\Classes\Directory\shell",
            "PrevDirectoryShellHadValue",
            "PrevDirectoryShellDefault",
        ),
        (
            r"Software\Classes\Drive\shell",
            "PrevDriveShellHadValue",
            "PrevDriveShellDefault",
        ),
    ];
    fn err(e: windows::core::Error) -> io::Error {
        io::Error::other(e.to_string())
    }
    fn missing(e: &windows::core::Error) -> bool {
        e.code().0 as u32 == 0x80070002
    }
    fn string(key: &Key, name: &str) -> io::Result<Option<String>> {
        match key.get_string(name) {
            Ok(s) => Ok(Some(s)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }
    fn open(path: &str) -> io::Result<Option<Key>> {
        match CURRENT_USER.open(path) {
            Ok(k) => Ok(Some(k)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }
    fn is_cajonera(value: Option<&str>) -> bool {
        value.is_some_and(|s| s.eq_ignore_ascii_case("cajonera"))
    }
    pub fn is_default() -> io::Result<bool> {
        Ok(is_cajonera(
            open(SHELLS[0].0)?
                .as_ref()
                .map(|k| string(k, ""))
                .transpose()?
                .flatten()
                .as_deref(),
        ))
    }
    pub fn set_default() -> io::Result<()> {
        let exe = std::env::current_exe()?;
        let exe = exe
            .to_str()
            .ok_or_else(|| io::Error::other("executable path is not valid Unicode"))?;
        let backup = CURRENT_USER.create(BACKUP).map_err(err)?;
        for (path, had, prev) in SHELLS {
            let shell = CURRENT_USER.create(path).map_err(err)?;
            let existing = string(&shell, "")?;
            match backup.get_u32(had) {
                Ok(_) => {}
                Err(e) if missing(&e) => {
                    if !is_cajonera(existing.as_deref()) {
                        if let Some(value) = &existing {
                            backup.set_string(prev, value).map_err(err)?;
                        }
                        backup
                            .set_u32(had, u32::from(existing.is_some()))
                            .map_err(err)?;
                    }
                }
                Err(e) => return Err(err(e)),
            }
            let verb = CURRENT_USER
                .create(format!(r"{path}\cajonera"))
                .map_err(err)?;
            verb.set_string("", "Open with Cajonera").map_err(err)?;
            verb.set_string("Icon", format!("\"{exe}\",0"))
                .map_err(err)?;
            let command = CURRENT_USER
                .create(format!(r"{path}\cajonera\command"))
                .map_err(err)?;
            command
                .set_string("", format!("\"{exe}\" \"%1\""))
                .map_err(err)?;
            shell.set_string("", "cajonera").map_err(err)?;
        }
        cajonera_winshare::notify_associations_changed();
        Ok(())
    }
    pub fn restore() -> io::Result<()> {
        let backup = open(BACKUP)?;
        for (path, had, prev) in SHELLS {
            if open(path)?.is_some() {
                let shell = CURRENT_USER.create(path).map_err(err)?;
                if is_cajonera(string(&shell, "")?.as_deref()) {
                    let saved = match backup.as_ref().map(|b| b.get_u32(had)) {
                        Some(Ok(1)) => Some(
                            backup
                                .as_ref()
                                .map(|b| string(b, prev))
                                .transpose()?
                                .flatten()
                                .ok_or_else(|| {
                                    io::Error::other("missing previous shell default in backup")
                                })?,
                        ),
                        Some(Ok(_)) | None => None,
                        Some(Err(e)) if missing(&e) => None,
                        Some(Err(e)) => return Err(err(e)),
                    };
                    if let Some(value) = saved {
                        shell.set_string("", value).map_err(err)?;
                    } else {
                        shell.remove_value("").map_err(err)?;
                    }
                }
                match shell.remove_tree("cajonera") {
                    Ok(()) => {}
                    Err(e) if missing(&e) => {}
                    Err(e) => return Err(err(e)),
                }
            }
        }
        // Delete only the four values shared with the installer, not unrelated data.
        if backup.is_some() {
            let key = CURRENT_USER.create(BACKUP).map_err(err)?;
            for name in SHELLS.into_iter().flat_map(|(_, h, p)| [h, p]) {
                match key.remove_value(name) {
                    Ok(()) => {}
                    Err(e) if missing(&e) => {}
                    Err(e) => return Err(err(e)),
                }
            }
        }
        cajonera_winshare::notify_associations_changed();
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn compares_verb_case_insensitively() {
            assert!(is_cajonera(Some("Cajonera")));
            assert!(!is_cajonera(Some("open")));
            assert!(!is_cajonera(None));
        }
    }
}
