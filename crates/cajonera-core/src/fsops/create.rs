//! Create file/folder with validated names.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};

use crate::events::{FsError, OpKind};

use super::{Job, PlanPair, map_io};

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
}
