//! Create file/folder with validated names.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::events::{FsError, OpError, OpKind, OpOutcome, OpStatus};

use super::{Job, OpContext, PlanPair, map_io};

/// Reasons a file name is rejected before touching the disk.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum NameError {
    #[error("the name is empty")]
    Empty,
    #[error("the name is reserved")]
    Reserved,
    #[error("the name contains an invalid character {0:?}")]
    InvalidChar(char),
    #[error("the name is too long")]
    TooLong,
    #[error("the name ends with a dot or a space")]
    // Only Windows names can end with a dot or a space; the variant stays in the
    // public error enum on every platform for a uniform API.
    #[cfg_attr(not(windows), allow(dead_code))]
    TrailingDotOrSpace,
}

/// Validate one path component for the current platform.
///
/// Always rejected: empty, `.`, `..`, `/` and NUL. On Windows also `\ : * ? " < > |`,
/// reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`) and a
/// trailing dot or space.
pub fn validate_name(name: &OsStr) -> Result<(), NameError> {
    let text = name.to_string_lossy();
    if text.is_empty() {
        return Err(NameError::Empty);
    }
    if text == "." || text == ".." {
        return Err(NameError::Reserved);
    }
    for character in text.chars() {
        if character == '/' || character == '\0' {
            return Err(NameError::InvalidChar(character));
        }
        #[cfg(windows)]
        {
            if matches!(character, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                return Err(NameError::InvalidChar(character));
            }
            if (character as u32) < 0x20 {
                return Err(NameError::InvalidChar(character));
            }
        }
    }

    #[cfg(windows)]
    {
        if text.ends_with('.') || text.ends_with(' ') {
            return Err(NameError::TrailingDotOrSpace);
        }
        let base = text.split('.').next().unwrap_or(&text).to_ascii_uppercase();
        let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((base.starts_with("COM") || base.starts_with("LPT"))
                && base.len() == 4
                && base.as_bytes()[3].is_ascii_digit()
                && base.as_bytes()[3] != b'0');
        if reserved {
            return Err(NameError::Reserved);
        }
        if text.encode_utf16().count() > 255 {
            return Err(NameError::TooLong);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if name.as_bytes().len() > 255 {
            return Err(NameError::TooLong);
        }
    }

    Ok(())
}

impl Job<'_> {
    pub(crate) fn create_pair(&mut self, pairs: &[PlanPair], kind: OpKind) {
        let Some(pair) = pairs.first() else {
            return;
        };
        self.set_current(&pair.target);
        if fs::symlink_metadata(&pair.target).is_ok() {
            self.fail(FsError::Io {
                path: pair.target.clone(),
                source: std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "an entry with that name already exists",
                ),
            });
            return;
        }

        let result = match kind {
            OpKind::CreateDir => fs::create_dir(&pair.target),
            OpKind::CreateFile => OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pair.target)
                .map(|_| ()),
            _ => Ok(()),
        };

        match result {
            Ok(()) => {
                self.changes.created(&pair.target);
                self.progress.files_done += 1;
                self.emit(true);
            }
            Err(error) => {
                let error = map_io(&pair.target, error);
                self.fail(error);
            }
        }
    }
}

/// Save PNG bytes read from the clipboard into `directory` under a collision-free name
/// (`<stem>.png`, `<stem>-2.png`, ...).
///
/// Creation uses `create_new(true)` so concurrent or repeated saves in the same second never
/// overwrite an existing file. If writing fails, the partial file is removed. On success the
/// created path is recorded in `ctx.changes` so undo moves it to the trash like `CreateFile`.
pub fn save_clipboard_image(
    directory: &Path,
    stem: &str,
    png: &[u8],
    ctx: &mut OpContext<'_>,
) -> (OpOutcome, Option<PathBuf>) {
    const MAX_COLLISIONS: u32 = 10_000;
    let start = Instant::now();
    let fail = |path: PathBuf, error: FsError| {
        (
            OpOutcome {
                id: ctx.id,
                status: OpStatus::Failed,
                files_done: 0,
                bytes_done: 0,
                errors: vec![OpError::new(path, error)],
                elapsed: start.elapsed(),
            },
            None,
        )
    };

    if ctx.cancel.is_cancelled() {
        return (
            OpOutcome {
                id: ctx.id,
                status: OpStatus::Cancelled,
                files_done: 0,
                bytes_done: 0,
                errors: Vec::new(),
                elapsed: start.elapsed(),
            },
            None,
        );
    }

    if png.is_empty() {
        return fail(
            directory.to_path_buf(),
            FsError::Io {
                path: directory.to_path_buf(),
                source: io::Error::new(io::ErrorKind::InvalidInput, "clipboard image is empty"),
            },
        );
    }

    if let Err(err) = super::validate::ensure_destination(directory) {
        return fail(directory.to_path_buf(), err.into_fs_error());
    }

    let safe_stem = stem.trim();
    let base_stem = if safe_stem.is_empty()
        || validate_name(OsStr::new(&format!("{safe_stem}.png"))).is_err()
    {
        "clipboard"
    } else {
        safe_stem
    };

    for n in 1..=MAX_COLLISIONS {
        if ctx.cancel.is_cancelled() {
            return (
                OpOutcome {
                    id: ctx.id,
                    status: OpStatus::Cancelled,
                    files_done: 0,
                    bytes_done: 0,
                    errors: Vec::new(),
                    elapsed: start.elapsed(),
                },
                None,
            );
        }
        let name = if n == 1 {
            format!("{base_stem}.png")
        } else {
            format!("{base_stem}-{n}.png")
        };
        let target = directory.join(&name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(png).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&target);
                    return fail(target.clone(), map_io(&target, err));
                }
                ctx.changes.created(&target);
                return (
                    OpOutcome {
                        id: ctx.id,
                        status: OpStatus::Completed,
                        files_done: 1,
                        bytes_done: png.len() as u64,
                        errors: Vec::new(),
                        elapsed: start.elapsed(),
                    },
                    Some(target),
                );
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return fail(target.clone(), map_io(&target, err)),
        }
    }

    fail(
        directory.join(format!("{base_stem}.png")),
        FsError::Io {
            path: directory.join(format!("{base_stem}.png")),
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "could not pick a unique filename for the clipboard image",
            ),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::ffi::OsString;

    #[test]
    fn rejects_empty_dot_and_separators() {
        assert_eq!(validate_name(OsStr::new("")), Err(NameError::Empty));
        assert_eq!(validate_name(OsStr::new(".")), Err(NameError::Reserved));
        assert_eq!(validate_name(OsStr::new("..")), Err(NameError::Reserved));
        assert!(matches!(
            validate_name(OsStr::new("a/b")),
            Err(NameError::InvalidChar('/'))
        ));
        assert!(validate_name(OsStr::new("a\0b")).is_err());
    }

    #[test]
    fn accepts_unicode_and_spaces() {
        assert!(validate_name(OsStr::new("café con leche.txt")).is_ok());
        assert!(validate_name(OsStr::new("项目")).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_specific_rules() {
        assert!(validate_name(OsStr::new("a:b")).is_err());
        assert_eq!(validate_name(OsStr::new("CON")), Err(NameError::Reserved));
        assert_eq!(
            validate_name(OsStr::new("con.txt")),
            Err(NameError::Reserved)
        );
        assert_eq!(validate_name(OsStr::new("COM0")), Ok(()));
        assert_eq!(
            validate_name(OsStr::new("trailing.")),
            Err(NameError::TrailingDotOrSpace)
        );
        assert_eq!(
            validate_name(&OsString::from("x".repeat(256))),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn save_clipboard_image_writes_png_and_avoids_collisions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let png = b"\x89PNG\r\n\x1a\nfake-png-data";
        let mut resolver = crate::fsops::PolicyResolver::new(crate::events::ConflictPolicy::Skip);
        let mut progress = |_| {};
        let mut ctx = OpContext::new(
            crate::ids::OpId(1),
            crate::ids::CancelToken::default(),
            &mut resolver,
            &mut progress,
        );

        let (out1, path1) =
            save_clipboard_image(dir.path(), "clipboard-20261229-120000", png, &mut ctx);
        assert_eq!(out1.status, OpStatus::Completed);
        assert_eq!(out1.files_done, 1);
        assert_eq!(out1.bytes_done, png.len() as u64);
        let path1 = path1.expect("first path");
        assert_eq!(
            path1.file_name().and_then(|n| n.to_str()),
            Some("clipboard-20261229-120000.png")
        );
        assert_eq!(fs::read(&path1).expect("read first"), png);

        let (out2, path2) =
            save_clipboard_image(dir.path(), "clipboard-20261229-120000", png, &mut ctx);
        assert_eq!(out2.status, OpStatus::Completed);
        let path2 = path2.expect("second path");
        assert_eq!(
            path2.file_name().and_then(|n| n.to_str()),
            Some("clipboard-20261229-120000-2.png")
        );
        assert_eq!(fs::read(&path2).expect("read second"), png);
        assert_eq!(ctx.changes.items.len(), 2);
    }

    #[test]
    fn save_clipboard_image_rejects_empty_and_sanitizes_stem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut resolver = crate::fsops::PolicyResolver::new(crate::events::ConflictPolicy::Skip);
        let mut progress = |_| {};
        let mut ctx = OpContext::new(
            crate::ids::OpId(2),
            crate::ids::CancelToken::default(),
            &mut resolver,
            &mut progress,
        );

        let (empty_out, empty_path) = save_clipboard_image(dir.path(), "ok", &[], &mut ctx);
        assert_eq!(empty_out.status, OpStatus::Failed);
        assert!(empty_path.is_none());

        let png = b"\x89PNG\r\n\x1a\nok";
        let (out, path) = save_clipboard_image(dir.path(), "bad/name", png, &mut ctx);
        assert_eq!(out.status, OpStatus::Completed);
        assert_eq!(
            path.and_then(|p| p.file_name().map(|n| n.to_owned())),
            Some(std::ffi::OsString::from("clipboard.png"))
        );
    }
}
