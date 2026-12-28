//! Custom sidebar icons: native chooser, normalized own copy, config map.
//!
//! Choosing an image renders it through the core thumbnail pipeline
//! ([`cajonera_core::thumb::render_thumbnail`]) on a worker, stores the PNG
//! under `<state_dir>/icons/<content-hash>.png`, and records
//! key -> file name in `[icon-overrides]` of `config.toml`. Removing the
//! last reference to a file deletes it. Folder overrides are shared by the sidebar, listing and Properties.

pub(crate) mod folder;

use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::config::icon_overrides::{device_key, favorite_key};
use cajonera_core::thumb::{DecodeLimits, ThumbClass, render_thumbnail};
use rune::{FileDialogOptions, Pixels, Tx};

use crate::i18n::t;
use crate::state::AppState;

/// AppState directory holding the normalized icon copies (state `icons/`).
pub(crate) fn icons_dir(s: &AppState) -> Option<PathBuf> {
    s.paths.as_ref().map(|paths| paths.icons_dir())
}

/// Whether `key` currently has an override in the loaded config.
pub(crate) fn has_override(s: &AppState, key: &str) -> bool {
    s.config
        .as_ref()
        .is_some_and(|file| file.config().icon_overrides.contains(key))
}

/// Decoded pixels of the override for `key`, when its file exists and decodes.
/// Missing or corrupt copies fall back to the drawn glyph (never a panic).
pub(crate) fn load_override_pixels(s: &AppState, key: &str) -> Option<Pixels> {
    let dir = icons_dir(s)?;
    let file = s.config.as_ref()?;
    let name = file.config().icon_overrides.get(key)?;
    decode(dir.join(name))
}

pub(crate) type FolderIcons = std::collections::HashMap<PathBuf, Pixels>;

/// Keep filesystem reads out of virtualized rows and property headers.
pub(crate) fn refresh_folder_icons(s: &mut AppState) {
    s.folder_icons.clear();
    s.folder_icon_job = None;
    let (Some(dir), Some(file)) = (icons_dir(s), s.config.as_ref()) else {
        return;
    };
    let paths: Vec<_> = file
        .config()
        .icon_overrides
        .0
        .iter()
        .filter_map(|(k, f)| Some((PathBuf::from(k.strip_prefix("path:")?), dir.join(f))))
        .collect();
    if paths.is_empty() {
        return;
    }
    s.folder_icon_job = rune::task::spawn_reply("folder-icons", s.wake.clone(), move || {
        paths
            .into_iter()
            .filter_map(|(path, file)| Some((path, decode(file)?)))
            .collect()
    })
    .ok();
}

pub(crate) fn poll_folder_icons(s: &mut AppState) -> bool {
    let Some(result) = s.folder_icon_job.as_mut().and_then(|job| job.take()) else {
        return false;
    };
    s.folder_icon_job = None;
    s.folder_icons = result.unwrap_or_default();
    true
}

fn decode(path: PathBuf) -> Option<Pixels> {
    let bytes = std::fs::read(path).ok()?;
    let (width, height, rgba) = rune::image::png_rgba_bytes(&bytes)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some(Pixels::from_rgba(width, height, rgba))
}

/// Favorite-folder override key for `path` (normalized absolute path).
pub(crate) fn favorite_icon_key(path: &Path) -> Option<String> {
    favorite_key(path)
}

/// Device override key: UUID when known, mount point otherwise.
pub(crate) fn device_icon_key(uuid: Option<&str>, mount_point: &Path) -> String {
    device_key(uuid, mount_point)
}

/// Show the native image chooser for `key`; the answer starts normalization.
pub(crate) fn open_change_icon(s: &mut AppState, key: String, tx: &mut Tx) {
    let directory = s.home.clone();
    let options = FileDialogOptions {
        title: t("ops.change_icon"),
        directory,
        ..Default::default()
    }
    .filter(
        t("dialog.icon.filter"),
        &[
            "png", "jpg", "jpeg", "svg", "webp", "gif", "bmp", "ico", "tiff",
        ],
    );
    tx.open_file(options, move |s: &mut AppState, result, _tx| match result {
        Ok(Some(path)) => start_icon_job(s, key, path),
        Ok(None) => {}
        Err(error) => {
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    });
}

/// Start rendering/copying the chosen image on a worker.
fn start_icon_job(s: &mut AppState, key: String, source: PathBuf) {
    let Some(dir) = icons_dir(s) else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    match rune::task::spawn_reply("icon-normalize", s.wake.clone(), move || {
        normalize_icon(&source, &dir)
    }) {
        Ok(task) => s.icon_job = Some((key, task)),
        Err(error) => {
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    }
}

/// Normalize `source` to a PNG of at most 256 px in `dir/<content-hash>.png`
/// (atomic write) and return the file name. Runs on a worker: decoding
/// hostile input stays behind the thumbnail pipeline's limits.
pub(crate) fn normalize_icon(source: &Path, dir: &Path) -> Result<String, String> {
    let rendered = render_thumbnail(source, ThumbClass::Px256, &DecodeLimits::default(), &|| {
        false
    })
    .map_err(|error| error.to_string())?;
    let name = format!("{:016x}.png", fnv1a64(&rendered.bytes));
    cajonera_core::config::atomic_write(&dir.join(&name), &rendered.bytes)
        .map_err(|error| error.to_string())?;
    Ok(name)
}

/// FNV-1a 64-bit over the PNG bytes: stable content addressing for copies.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

/// Poll the normalization worker; on success persist the mapping (rolling
/// back on save failure, like favorites) and rebuild the sidebar icons.
/// On failure report and leave the config untouched.
pub(crate) fn poll_icon_job(s: &mut AppState) -> bool {
    let Some((key, mut task)) = s.icon_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.icon_job = Some((key, task));
        return false;
    };
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(file_name) => apply_icon(s, &key, file_name),
        Err(error) => s.push_toast(
            ToastLevel::Error,
            format!("{}: {error}", t("ops.icon_invalid")),
        ),
    }
    true
}

fn apply_icon(s: &mut AppState, key: &str, file_name: String) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let previous = file.config().icon_overrides.clone();
    file.config_mut().icon_overrides.set(key, &file_name);
    match file.save() {
        Ok(()) => refresh_sidebar_icons(s),
        Err(error) => {
            file.config_mut().icon_overrides = previous;
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    }
}

/// Remove the override for `key`, persist, and delete the PNG when no other
/// key references it. Returns whether an override existed.
pub(crate) fn reset_icon(s: &mut AppState, key: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().icon_overrides.clone();
    let Some(removed) = file.config_mut().icon_overrides.remove(key) else {
        return false;
    };
    match file.save() {
        Ok(()) => {
            let still_referenced = file
                .config()
                .icon_overrides
                .referenced_files()
                .contains(removed.as_str());
            if !still_referenced && let Some(dir) = icons_dir(s) {
                let _ = std::fs::remove_file(dir.join(&removed));
            }
            refresh_sidebar_icons(s);
            true
        }
        Err(error) => {
            file.config_mut().icon_overrides = previous;
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
            false
        }
    }
}

/// Rebuild all sidebar icon sources from the current config and volumes.
pub(crate) fn refresh_sidebar_icons(s: &mut AppState) {
    refresh_folder_icons(s);
    super::sidebar_sections::rebuild_sections(s);
    let volumes = std::mem::take(&mut s.volumes);
    crate::poll::apply_volumes(s, &volumes);
    s.volumes = volumes;
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::config::{ConfigFile, Paths};

    fn state_with_icons(root: &Path) -> AppState {
        std::fs::create_dir_all(root.join("icons")).unwrap();
        AppState {
            config: Some(ConfigFile::load(root.join("config.toml"))),
            paths: Some(Paths::with_roots(
                root.join("cfg"),
                root.join("state"),
                root.join("cache"),
            )),
            ..AppState::default()
        }
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("cajonera-icons-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn hash_names_are_content_stable() {
        assert_eq!(fnv1a64(b"abc"), fnv1a64(b"abc"));
        assert_ne!(fnv1a64(b"abc"), fnv1a64(b"abd"));
        assert_eq!(format!("{:016x}.png", fnv1a64(b"")), "cbf29ce484222325.png");
    }

    #[test]
    fn reset_deletes_unreferenced_file_but_keeps_shared_one() {
        let root = temp_root("reset");
        let icons = root.join("state").join("icons");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("shared.png"), b"x").unwrap();
        std::fs::write(icons.join("solo.png"), b"y").unwrap();
        let mut s = state_with_icons(&root);
        {
            let file = s.config.as_mut().unwrap();
            file.config_mut()
                .icon_overrides
                .set("path:/a", "shared.png");
            file.config_mut()
                .icon_overrides
                .set("uuid:U1", "shared.png");
            file.config_mut().icon_overrides.set("path:/b", "solo.png");
            file.save().unwrap();
        }
        assert!(reset_icon(&mut s, "path:/b"));
        assert!(
            !icons.join("solo.png").exists(),
            "unreferenced copy is deleted"
        );
        assert!(reset_icon(&mut s, "path:/a"));
        assert!(
            icons.join("shared.png").exists(),
            "uuid:U1 still references it"
        );
        assert!(reset_icon(&mut s, "uuid:U1"));
        assert!(
            !icons.join("shared.png").exists(),
            "last reference removed it"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn normalize_rejects_non_images_without_touching_dir() {
        let root = temp_root("bad");
        let source = root.join("note.txt");
        std::fs::write(&source, b"definitely not an image").unwrap();
        let dir = root.join("icons");
        assert!(normalize_icon(&source, &dir).is_err());
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
