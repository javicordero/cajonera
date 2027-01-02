//! Asking for an archive password while listing, extracting or opening a file.
//!
//! The password never leaves memory except to the decoder that needs it. Debug output
//! redacts it, and dropping it overwrites the bytes.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::ids::CancelToken;

/// A password the user typed. Never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct ArchivePassword(Zeroizing<String>);

impl ArchivePassword {
    pub fn new(password: impl Into<String>) -> Self {
        Self(Zeroizing::new(password.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for ArchivePassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ArchivePassword([REDACTED])")
    }
}

/// The UI is waiting for this password.
#[derive(Clone, Debug)]
pub struct PasswordAsk {
    /// Identifies the wait, so a late answer is dropped.
    pub wait: u64,
    pub archive: PathBuf,
    /// True when the last password did not open the archive.
    pub wrong: bool,
}

/// What the user answered.
#[derive(Clone, Debug)]
pub enum PasswordAnswer {
    Password(ArchivePassword),
    Cancel,
}

/// Caller-provided bridge to the password dialog.
///
/// Implementations must return `Cancel` when the operation is cancelled while waiting.
pub trait PasswordAsker {
    fn ask(&mut self, archive: &Path, wrong: bool, cancel: &CancelToken) -> PasswordAnswer;
}

/// Answers passwords from a script; useful in tests. Exhausted scripts cancel.
#[derive(Default)]
pub struct ScriptedPasswords {
    answers: VecDeque<PasswordAnswer>,
    pub asked: Vec<(PathBuf, bool)>,
}

impl ScriptedPasswords {
    pub fn new(passwords: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            answers: passwords
                .into_iter()
                .map(|password| PasswordAnswer::Password(ArchivePassword::new(password)))
                .collect(),
            asked: Vec::new(),
        }
    }
}

impl PasswordAsker for ScriptedPasswords {
    fn ask(&mut self, archive: &Path, wrong: bool, cancel: &CancelToken) -> PasswordAnswer {
        if cancel.is_cancelled() {
            return PasswordAnswer::Cancel;
        }
        self.asked.push((archive.to_path_buf(), wrong));
        self.answers.pop_front().unwrap_or(PasswordAnswer::Cancel)
    }
}

/// Run `attempt` with one password after another until it stops needing a new one. The same one
/// given twice means that the file is damaged, unless the user insists on a mistake.
pub(crate) fn with_password<T>(
    asker: &mut dyn PasswordAsker,
    archive: &Path,
    mut password: Option<ArchivePassword>,
    mut attempt: impl FnMut(Option<&ArchivePassword>) -> Result<T, crate::FsError>,
) -> Result<T, crate::FsError> {
    let mut insisted = false;
    loop {
        let error = match attempt(password.as_ref()) {
            Err(error @ crate::FsError::PasswordRequired { .. }) => error,
            result => return result,
        };
        if insisted {
            return Err(crate::FsError::Io {
                path: archive.to_path_buf(),
                source: io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the password is wrong or the file is damaged",
                ),
            });
        }
        match asker.ask(archive, password.is_some(), &CancelToken::default()) {
            PasswordAnswer::Password(given) => {
                insisted = password.as_ref() == Some(&given);
                password = Some(given);
            }
            PasswordAnswer::Cancel => return Err(error),
        }
    }
}

/// Whether `error` means the archive needs a password, or the one given was wrong.
pub fn needs_password(error: &super::ArchiveError) -> bool {
    matches!(
        error,
        super::ArchiveError::PasswordRequired { .. } | super::ArchiveError::WrongPassword { .. }
    )
}

pub(super) fn required(path: &Path) -> super::ArchiveError {
    super::ArchiveError::PasswordRequired {
        path: path.to_path_buf(),
    }
}

pub(super) fn wrong(path: &Path) -> super::ArchiveError {
    super::ArchiveError::WrongPassword {
        path: path.to_path_buf(),
    }
}

pub(super) fn zip_needs_password(error: &zip::result::ZipError) -> bool {
    matches!(
        error,
        zip::result::ZipError::UnsupportedArchive(message)
            if *message == zip::result::ZipError::PASSWORD_REQUIRED
    ) || zip_wrong_password(error)
}

pub(super) fn zip_wrong_password(error: &zip::result::ZipError) -> bool {
    match error {
        zip::result::ZipError::InvalidPassword => true,
        zip::result::ZipError::Io(source) => {
            let text = source.to_string();
            text.contains("invalid password")
                || text.contains("Invalid authentication code")
                || text.contains("Password required")
        }
        zip::result::ZipError::InvalidArchive(message) => {
            message.contains("password") || message.contains("authentication")
        }
        _ => false,
    }
}

pub(super) fn sevenz_needs_password(error: &sevenz_rust2::Error) -> bool {
    matches!(
        error,
        sevenz_rust2::Error::PasswordRequired | sevenz_rust2::Error::MaybeBadPassword(_)
    )
}

pub(super) fn rar_needs_password(error: &rars::Error) -> bool {
    matches!(
        error.kind(),
        rars::ErrorKind::PasswordRequired | rars::ErrorKind::BadPassword
    )
}

/// What the RAR decoder says, through a reader, when it refuses a password.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(super) struct Refused {
    message: String,
    /// The password opens other files of the archive, but not this one.
    only_here: bool,
}

impl Refused {
    /// `error` for a reader. Only a refused password is a [`Refused`].
    pub(super) fn from_rar(error: &rars::Error) -> io::Error {
        let message = error.to_string();
        if rar_needs_password(error) {
            let only_here = matches!(error.root_cause(), rars::Error::WrongMemberPassword);
            io::Error::new(io::ErrorKind::InvalidData, Self { message, only_here })
        } else {
            io::Error::new(io::ErrorKind::InvalidData, message)
        }
    }

    pub(super) fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}

/// Remembers whether reading failed, to tell it from a failure to write what was read.
pub(super) struct Watched<'a> {
    inner: &'a mut dyn Read,
    pub failed: bool,
    /// The password opens other files of the archive, but not this one.
    pub only_here: bool,
}

impl<'a> Watched<'a> {
    pub(super) fn new(inner: &'a mut dyn Read) -> Self {
        Self {
            inner,
            failed: false,
            only_here: false,
        }
    }
}

impl Read for Watched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf).inspect_err(|error| {
            if error.kind() != io::ErrorKind::Interrupted {
                self.failed = true;
                self.only_here = Refused::of(error).is_some_and(|refused| refused.only_here);
            }
        })
    }
}
