//! Says which program keeps an entry open after an operation failed because of it.
//!
//! The summary opens at once with what is known; the search runs on a worker, fills in the
//! names when it ends and stops when the summary closes.

use std::path::Path;
use std::sync::{Arc, Weak};

use cajonera_core::in_use::{self, Holder, HolderKind, InUse, Suspect, Unknown};
use cajonera_core::{CancelToken, FsError, OpError, OpKind};

use super::OpErrorEntry;
use crate::i18n::{plural_key, t, t_args};
use crate::state::AppState;

/// Programs named before the rest are only counted.
const MAX_NAMES: usize = 4;

/// Held by the summary that waits for the answer: closing it stops the search.
#[derive(Default)]
pub struct Lookup(CancelToken);

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lookup")
    }
}

impl Drop for Lookup {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// A search on its worker.
pub struct Job {
    lookup: Weak<Lookup>,
    /// The entry of the summary behind each answer.
    entries: Vec<usize>,
    task: rune::task::Reply<Vec<Option<InUse>>>,
}

/// The text of a failure. The other kinds keep the words of the core.
pub(crate) fn error_text(error: &FsError) -> String {
    match error {
        FsError::Busy { .. } => t("ops.error.locked"),
        FsError::PasswordRequired { .. } => t("view.error.password"),
        FsError::SecretFolder { .. } => t("secret.read_only"),
        other => other.to_string(),
    }
}

/// The entries of a summary, without asking who is behind them.
pub(crate) fn entries(errors: &[OpError]) -> Vec<OpErrorEntry> {
    errors
        .iter()
        .map(|error| OpErrorEntry {
            path: error.path.clone(),
            message: error_text(&error.error),
            note: None,
        })
        .collect()
}

/// Ask who has the failed entries open, when that can be the reason.
pub(crate) fn look_up(
    s: &mut AppState,
    kind: Option<OpKind>,
    errors: &[OpError],
    entries: &mut [OpErrorEntry],
) -> Option<Arc<Lookup>> {
    let (rows, suspects): (Vec<usize>, Vec<Suspect>) = errors
        .iter()
        .enumerate()
        .take(in_use::MAX_SUSPECTS)
        .filter_map(|(row, error)| Some((row, in_use::suspect(kind, error)?)))
        .unzip();
    if suspects.is_empty() {
        return None;
    }
    let certain: Vec<usize> = rows
        .iter()
        .zip(&suspects)
        .filter(|(_, suspect)| suspect.certain)
        .map(|(row, _)| *row)
        .collect();
    let lookup = Arc::new(Lookup::default());
    let cancel = lookup.0.clone();
    let task = rune::task::spawn_reply("in-use", s.wake.clone(), move || {
        in_use::find(suspects, &cancel)
    })
    .ok()?;
    for row in certain {
        entries[row].note = Some(t("ops.in_use.searching"));
    }
    s.in_use_job = Some(Job {
        lookup: Arc::downgrade(&lookup),
        entries: rows,
        task,
    });
    Some(lookup)
}

/// Put the answers in the summary that asked for them, if it is still open.
pub(crate) fn poll(s: &mut AppState) -> bool {
    let Some(mut job) = s.in_use_job.take() else {
        return false;
    };
    let Some(lookup) = job.lookup.upgrade() else {
        return false;
    };
    let Some(answers) = job.task.take() else {
        s.in_use_job = Some(job);
        return false;
    };
    let Some(summary) = s
        .shell
        .overlays
        .op_error_summary
        .as_mut()
        .filter(|summary| {
            summary
                .lookup
                .as_ref()
                .is_some_and(|own| Arc::ptr_eq(own, &lookup))
        })
    else {
        return false;
    };
    let mut answers = answers.unwrap_or_default().into_iter();
    for row in job.entries {
        let answer = answers.next().flatten();
        if let Some(entry) = summary.errors.get_mut(row) {
            fill_in(entry, answer);
        }
    }
    true
}

fn fill_in(entry: &mut OpErrorEntry, answer: Option<InUse>) {
    entry.note = None;
    match answer {
        Some(InUse::By { path, holders }) => {
            entry.message = used_by(&entry.path, &path, &holders);
        }
        Some(InUse::Unknown(why)) => entry.note = Some(unknown(why)),
        None => {}
    }
}

/// An answered entry for the scenes.
pub(crate) fn sample(path: std::path::PathBuf, answer: InUse) -> OpErrorEntry {
    let error = FsError::Busy { path: path.clone() };
    let mut entry = entries(&[OpError::new(path, error)]).remove(0);
    fill_in(&mut entry, Some(answer));
    entry
}

/// "Word is using it", or which file when it is not the entry that failed.
fn used_by(entry: &Path, open: &Path, holders: &[Holder]) -> String {
    let count = holders.len() as u64;
    let names = ("names", names(holders));
    if entry == open {
        return t_args(&plural_key("ops.in_use.by", count), &[names]);
    }
    let file = open.strip_prefix(entry).unwrap_or(open);
    t_args(
        &plural_key("ops.in_use.inside", count),
        &[names, ("file", file.display().to_string())],
    )
}

fn names(holders: &[Holder]) -> String {
    let shown: Vec<String> = holders
        .iter()
        .take(MAX_NAMES)
        .map(|holder| {
            let name = holder.name.clone();
            match holder.kind {
                HolderKind::App => name,
                HolderKind::Background => t_args("ops.in_use.background", &[("name", name)]),
                HolderKind::Service => t_args("ops.in_use.service", &[("name", name)]),
            }
        })
        .collect();
    let shown = shown.join(", ");
    match holders.len().saturating_sub(MAX_NAMES) {
        0 => shown,
        more => t_args(
            "ops.in_use.more",
            &[("names", shown), ("count", more.to_string())],
        ),
    }
}

fn unknown(why: Unknown) -> String {
    t(match why {
        Unknown::Nobody => "ops.in_use.nobody",
        Unknown::NoAccess => "ops.in_use.no_access",
        Unknown::Network => "ops.in_use.network",
        Unknown::Limit => "ops.in_use.limit",
    })
}

/// Why a disk could not be unmounted or ejected. Blocks while it looks for the programs.
pub(crate) fn disk_error(
    mount_point: Option<&Path>,
    error: &cajonera_core::mounts::MountError,
) -> String {
    let Some(mount_point) = mount_point.filter(|_| error.is_busy()) else {
        return error.to_string();
    };
    let name = mount_point.file_name().map_or_else(
        || mount_point.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let suspect = Suspect::disk(mount_point.to_path_buf());
    let reason = match in_use::find(vec![suspect], &CancelToken::default()).pop() {
        // Several programs may have different files open; the disk is what they share.
        Some(Some(InUse::By { path, holders })) => used_by(mount_point, &path, &holders),
        Some(Some(InUse::Unknown(why))) => unknown(why),
        _ => String::new(),
    };
    let busy = t_args("nav.device.busy", &[("name", name)]);
    format!("{busy} {reason}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn holder(name: &str, kind: HolderKind) -> Holder {
        Holder {
            name: name.to_owned(),
            kind,
        }
    }

    #[test]
    fn the_text_names_the_programs_and_the_file_inside() {
        let folder = std::env::temp_dir().join("folder");
        let word = [holder("Word", HolderKind::App)];
        let text = used_by(&folder, &folder, &word);
        assert_eq!(text, "Word is using it");
        let inside = PathBuf::from("2026").join("report.docx");
        let both = [
            holder("Word", HolderKind::App),
            holder("Backup", HolderKind::Service),
        ];
        assert_eq!(
            used_by(&folder, &folder.join(&inside), &both),
            format!("Word, Backup (service) are using “{}”", inside.display())
        );
        let many: Vec<Holder> = (0..6)
            .map(|n| holder(&format!("P{n}"), HolderKind::App))
            .collect();
        assert_eq!(names(&many), "P0, P1, P2, P3 and 2 more");
    }

    #[test]
    fn a_failure_is_only_called_in_use_when_it_is() {
        let path = PathBuf::from("a");
        let busy = FsError::Busy { path: path.clone() };
        assert_eq!(error_text(&busy), t("ops.error.locked"));
        let denied = FsError::PermissionDenied { path };
        assert_eq!(error_text(&denied), denied.to_string());
    }

    #[test]
    fn closing_the_summary_stops_the_search() {
        let lookup = Arc::new(Lookup::default());
        let cancel = lookup.0.clone();
        let shown = Arc::clone(&lookup);
        drop(lookup);
        assert!(!cancel.is_cancelled());
        drop(shown);
        assert!(cancel.is_cancelled());
    }
}
