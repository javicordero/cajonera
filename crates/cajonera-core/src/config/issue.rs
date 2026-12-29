//! Structured, non-fatal problems found while loading configuration or sessions.
//!
//! Nothing here aborts startup: a broken file yields defaults plus an [`ErrorReport`]
//! the UI can show as a toast. [`Severity::Info`] issues only belong in the log.

use std::fmt;
use std::path::PathBuf;

/// How much a problem matters: errors mean the file could not be interpreted at all,
/// warnings mean a single value was rejected and its default was used, and infos mean
/// nothing was lost and there is nothing to fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One problem with one file location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    /// The file the problem came from, when known.
    pub file: Option<PathBuf>,
    /// 1-based line, when the parser could locate it.
    pub line: Option<usize>,
    /// Dotted TOML key, e.g. `appearance.icon_size`, for per-value problems.
    pub key: Option<String>,
    pub message: String,
}

impl Issue {
    /// A rejected value: the key keeps its default.
    pub fn warning(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            file: None,
            line: None,
            key: Some(key.into()),
            message: message.into(),
        }
    }

    /// Something noticed that changes nothing, such as a key from another version.
    pub fn info(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Info,
            ..Self::warning(key, message)
        }
    }

    /// A file-level problem (unreadable or unparseable).
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            file: None,
            line: None,
            key: None,
            message: message.into(),
        }
    }

    #[must_use]
    pub fn at(mut self, file: impl Into<PathBuf>) -> Self {
        self.file = Some(file.into());
        self
    }

    #[must_use]
    pub fn on_line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "{}", file.display())?;
            if let Some(line) = self.line {
                write!(f, ":{line}")?;
            }
            write!(f, ": ")?;
        } else if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        if let Some(key) = &self.key {
            write!(f, "[{key}] ")?;
        }
        write!(f, "{}", self.message)
    }
}

/// Every issue from one load, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErrorReport {
    issues: Vec<Issue>,
}

impl ErrorReport {
    pub fn new(issues: Vec<Issue>) -> Self {
        Self { issues }
    }

    pub fn is_empty(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn len(&self) -> usize {
        self.issues.len()
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }

    pub fn push(&mut self, issue: Issue) {
        self.issues.push(issue);
    }
}

impl fmt::Display for ErrorReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for issue in &self.issues {
            writeln!(f, "{issue}")?;
        }
        Ok(())
    }
}

impl FromIterator<Issue> for ErrorReport {
    fn from_iter<T: IntoIterator<Item = Issue>>(iter: T) -> Self {
        Self {
            issues: iter.into_iter().collect(),
        }
    }
}

/// 1-based line for a byte offset into `source`, used to locate TOML error spans.
pub(crate) fn line_number(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_display_includes_file_line_and_key() {
        let issue = Issue::warning("appearance.icon_size", "out of range")
            .at("config.toml")
            .on_line(7);
        assert_eq!(
            issue.to_string(),
            "config.toml:7: [appearance.icon_size] out of range"
        );
    }

    #[test]
    fn line_number_counts_newlines() {
        let source = "a = 1\nb = 2\nc = 3";
        assert_eq!(line_number(source, 0), 1);
        assert_eq!(line_number(source, 6), 2);
        assert_eq!(line_number(source, 12), 3);
        assert_eq!(line_number(source, usize::MAX), 3);
    }

    #[test]
    fn report_flags_errors_only() {
        let report = ErrorReport::new(vec![Issue::warning("k", "w")]);
        assert!(!report.has_errors());
        let report = ErrorReport::new(vec![Issue::error("e")]);
        assert!(report.has_errors());
    }
}
