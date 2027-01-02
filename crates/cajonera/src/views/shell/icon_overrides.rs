//! Custom sidebar icons: image chooser, normalized own copy, config map.
//!
//! Choosing an image renders it through the core thumbnail pipeline
//! ([`cajonera_core::thumb::render_thumbnail`]) on a worker, stores the PNG
//! under `<state_dir>/icons/<content-hash>.png`, and records
//! key -> file name in `[icon-overrides]` of `config.toml`. Removing the
//! last reference to a file deletes it. Folder overrides are shared by the sidebar, listing and Properties.

pub(crate) mod folder;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cajonera_core::ToastLevel;
use cajonera_core::config::icon_overrides::{device_key, favorite_key, section_key};
use cajonera_core::thumb::{DecodeLimits, ThumbClass, render_thumbnail};
use rune::Pixels;

use crate::i18n::t;
use crate::state::AppState;
use crate::windows::Ask;

use super::folder_picker::Wanted;

static NEXT_DIALOG_IMAGE_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Where a finished custom-icon normalization job delivers its PNG file name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IconJobTarget {
    /// Persist immediately into `[icon-overrides]` under this key.
    Direct(String),
    /// Stage into the currently open `NameDialog` whose `pending_image_token` matches.
    NameDialog(u64),
}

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

/// Stored normalized PNG file name for `key`, when assigned.
pub(crate) fn override_file_name(s: &AppState, key: &str) -> Option<String> {
    s.config
        .as_ref()?
        .config()
        .icon_overrides
        .get(key)
        .map(str::to_owned)
}

/// Decoded pixels of a normalized icon file in the app's `icons/` directory.
pub(crate) fn load_file_pixels(s: &AppState, file_name: &str) -> Option<Pixels> {
    let dir = icons_dir(s)?;
    decode(dir.join(file_name))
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

/// Sidebar section override key (`"section:<view-id>"`).
pub(crate) fn section_icon_key(view_id: &str) -> Option<String> {
    section_key(view_id)
}

/// Choose an image for `key` in a window of our own; the answer starts normalization.
pub(crate) fn open_change_icon(s: &AppState, key: String) {
    let ask = Ask {
        wanted: Wanted::ICON,
        start: s.home.clone(),
        title: t("ops.change_icon"),
        button: t("picker.action.choose"),
        over_settings: false,
    };
    crate::windows::pick(s, ask, move |s, path, _| {
        start_icon_job(s, IconJobTarget::Direct(key), path);
    });
}

/// Cancel any in-flight image normalization job targeting the open `NameDialog`.
/// The worker reply stays in `s.icon_jobs` so `poll_icon_job` cleans up its
/// unreferenced PNG once it completes.
pub(crate) fn cancel_dialog_image_job(s: &mut AppState) {
    if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
        dialog.pending_image_token = None;
    }
}

/// Choose an image to stage into the open section/folder editor dialog.
pub(crate) fn open_pick_dialog_image(s: &mut AppState) {
    let token = NEXT_DIALOG_IMAGE_TOKEN.fetch_add(1, Ordering::Relaxed);
    if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
        dialog.pending_image_token = Some(token);
    } else {
        return;
    }
    let ask = Ask {
        wanted: Wanted::ICON,
        start: s.home.clone(),
        title: t("ops.change_icon"),
        button: t("picker.action.choose"),
        over_settings: false,
    };
    crate::windows::pick(s, ask, move |s, path, _| {
        let still_valid = s
            .shell
            .overlays
            .name_dialog
            .as_ref()
            .is_some_and(|d| d.pending_image_token == Some(token));
        if still_valid {
            start_icon_job(s, IconJobTarget::NameDialog(token), path);
        }
    });
}

/// Start rendering/copying the chosen image on a worker.
fn start_icon_job(s: &mut AppState, target: IconJobTarget, source: PathBuf) {
    let Some(dir) = icons_dir(s) else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    match rune::task::spawn_reply("icon-normalize", s.wake.clone(), move || {
        normalize_icon(&source, &dir)
    }) {
        Ok(task) => s.icon_jobs.push((target, task)),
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

/// Poll normalization workers; on success persist direct mappings (rolling
/// back on save failure, like favorites) and rebuild the sidebar icons, or
/// stage the preview into the matching open editor dialog. Stale dialog
/// completions clean up their unreferenced PNG files.
pub(crate) fn poll_icon_job(s: &mut AppState) -> bool {
    if s.icon_jobs.is_empty() {
        return false;
    }
    let mut pending = Vec::new();
    let mut finished = Vec::new();
    for (target, mut task) in std::mem::take(&mut s.icon_jobs) {
        if let Some(result) = task.take() {
            finished.push((target, result));
        } else {
            pending.push((target, task));
        }
    }
    s.icon_jobs = pending;
    if finished.is_empty() {
        return false;
    }
    let mut stale_files = Vec::new();
    for (target, result) in finished {
        match result.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(file_name) => match target {
                IconJobTarget::Direct(key) => {
                    apply_icon(s, &key, file_name, true);
                }
                IconJobTarget::NameDialog(token) => {
                    let matches_dialog = s
                        .shell
                        .overlays
                        .name_dialog
                        .as_ref()
                        .is_some_and(|d| d.pending_image_token == Some(token));
                    if matches_dialog {
                        let pixels = load_file_pixels(s, &file_name);
                        if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
                            dialog.pending_image_token = None;
                            if !dialog.staged_images.contains(&file_name) {
                                dialog.staged_images.push(file_name.clone());
                            }
                            dialog.custom_image_file = Some(file_name);
                            dialog.custom_image_preview =
                                pixels.map(crate::views::sidebar::RowIcon);
                        }
                    } else {
                        stale_files.push(file_name);
                    }
                }
            },
            Err(error) => {
                let show_error = match target {
                    IconJobTarget::Direct(_) => true,
                    IconJobTarget::NameDialog(token) => {
                        let matches_dialog = s
                            .shell
                            .overlays
                            .name_dialog
                            .as_ref()
                            .is_some_and(|d| d.pending_image_token == Some(token));
                        if matches_dialog
                            && let Some(dialog) = s.shell.overlays.name_dialog.as_mut()
                        {
                            dialog.pending_image_token = None;
                        }
                        matches_dialog
                    }
                };
                if show_error {
                    s.push_toast(
                        ToastLevel::Error,
                        format!("{}: {error}", t("ops.icon_invalid")),
                    );
                }
            }
        }
    }
    cleanup_unreferenced_files(s, &stale_files);
    true
}

fn apply_icon(s: &mut AppState, key: &str, file_name: String, defer_cleanup: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().icon_overrides.clone();
    let replaced = previous.get(key).map(str::to_owned);
    if !file.config_mut().icon_overrides.set(key, &file_name) {
        if replaced.as_deref() == Some(file_name.as_str()) {
            refresh_sidebar_icons(s);
            return true;
        }
        return false;
    }
    match file.save() {
        Ok(()) => {
            if let Some(old) = replaced
                && old != file_name
            {
                if defer_cleanup {
                    if !s.icon_cleanup_queue.contains(&old) {
                        s.icon_cleanup_queue.push(old);
                    }
                } else {
                    cleanup_unreferenced_files(s, &[old]);
                }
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

/// Persist `file_name` for `key`, or remove the override when `file_name` is `None`.
pub(crate) fn apply_file_or_reset(s: &mut AppState, key: &str, file_name: Option<&str>) -> bool {
    match file_name {
        Some(name) => apply_icon(s, key, name.to_owned(), false),
        None => reset_icon(s, key),
    }
}

/// Delete any candidate (and previously deferred) files in `icons/` that are
/// not referenced by `config.toml`, deferring while `icon_jobs` are in flight
/// or while the open editor dialog is still previewing the file.
pub(crate) fn cleanup_unreferenced_files(s: &mut AppState, candidates: &[String]) {
    for name in candidates {
        if !s.icon_cleanup_queue.contains(name) {
            s.icon_cleanup_queue.push(name.clone());
        }
    }
    if s.icon_cleanup_queue.is_empty() || !s.icon_jobs.is_empty() {
        return;
    }
    let Some(dir) = icons_dir(s) else {
        s.icon_cleanup_queue.clear();
        return;
    };
    let queued = std::mem::take(&mut s.icon_cleanup_queue);
    let active_dialog_file = s
        .shell
        .overlays
        .name_dialog
        .as_ref()
        .and_then(|d| d.custom_image_file.clone());
    let mut deferred = Vec::new();
    for file_name in queued {
        if active_dialog_file.as_deref() == Some(file_name.as_str()) {
            deferred.push(file_name);
            continue;
        }
        let referenced = s.config.as_ref().is_some_and(|file| {
            file.config()
                .icon_overrides
                .referenced_files()
                .contains(file_name.as_str())
        });
        if !referenced {
            let _ = std::fs::remove_file(dir.join(&file_name));
        }
    }
    s.icon_cleanup_queue = deferred;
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
            cleanup_unreferenced_files(s, &[removed]);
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
