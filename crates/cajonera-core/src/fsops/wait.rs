//! Waiting for a disk or a share that went away in the middle of a copy or a move.
//!
//! An error alone does not say that a device left: a missing path is also what a deleted
//! file answers. So an error that *could* mean it makes the job ask for the volumes it
//! works with ([`Place`], which remembers their identity). When one is missing, the job
//! waits for that same one and then repeats the step that failed; anything else is an
//! ordinary error.
//!
//! What makes repeating safe:
//! - a file only takes its final name when it is complete, so what is half written is a
//!   temporary file that is deleted and copied again from the start;
//! - the source is read again after the wait, and a target that appeared or changed
//!   meanwhile goes through the conflict rules once more;
//! - a move compares the copy with its source again before removing anything.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::events::{Destination, FailedStep, FsError, FsOpRequest, OpError, OpKind, StepAction};
use crate::ids::CancelToken;
use crate::mounts::{Place, Presence};

use super::{FlowError, Job, Plan, Stop, TargetAction, map_io};

/// How often one step is repeated on a device that answers, when its error can only come
/// from a connection: a network that drops requests must not repeat them for ever.
const MAX_GLITCHES: u32 = 3;
#[cfg(not(test))]
const GLITCH_PAUSE: Duration = Duration::from_millis(300);
#[cfg(test)]
const GLITCH_PAUSE: Duration = Duration::ZERO;

/// How a wait ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitEnd {
    /// The same volume is back.
    Back,
    /// Finish now, reporting what is pending.
    Skip,
    Cancel,
}

/// What a job asks about the volumes it works with.
pub trait Devices {
    /// The volume that holds `path`, when it can be recognised later.
    fn place(&mut self, path: &Path) -> Option<Place> {
        Place::of(path)
    }

    /// Whether `place` can be used now. It answers in a bounded time: a volume that takes
    /// too long is away.
    fn presence(&mut self, place: &Place) -> Presence;

    /// Block until `place` is back or the user decides otherwise.
    fn wait(&mut self, place: &Place, presence: Presence, cancel: &CancelToken) -> WaitEnd;
}

/// The moments where a device can go away, so tests can take it away at each one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Touch {
    /// Looking at an entry or listing a folder.
    Look,
    /// Creating a folder.
    CreateDir,
    /// About to write a file.
    Open,
    /// Between two blocks of a file.
    Block,
    /// The copy is complete under its temporary name.
    Publish,
    /// The copy of a move is about to be verified and take its final name.
    Install,
    /// About to remove the source of a move.
    RemoveSource,
    /// Deleting a temporary file.
    Discard,
}

/// Whether an error can come from a device that went away.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Suspicion {
    No,
    /// Also the answer of a healthy device about a missing or damaged file.
    Maybe,
    /// Only a lost device or connection answers this.
    Sure,
}

/// The system code of an error, also when a library wrapped it.
fn raw_code(error: &io::Error) -> Option<i32> {
    if let Some(code) = error.raw_os_error() {
        return Some(code);
    }
    let mut inner: Option<&(dyn std::error::Error + 'static)> =
        error.get_ref().map(|inner| inner as _);
    while let Some(error) = inner {
        if let Some(code) = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::raw_os_error)
        {
            return Some(code);
        }
        inner = error.source();
    }
    None
}

/// Whether an IO error can only mean that the disk or the share went away.
pub(crate) fn device_gone(error: &io::Error) -> bool {
    let Some(code) = raw_code(error) else {
        return false;
    };
    #[cfg(windows)]
    {
        cajonera_winshare::fast_fs::device_gone(&io::Error::from_raw_os_error(code))
    }
    #[cfg(target_os = "linux")]
    {
        matches!(
            code,
            6 // ENXIO
            | 19 // ENODEV
            | 100 // ENETDOWN
            | 101 // ENETUNREACH
            | 103 // ECONNABORTED
            | 104 // ECONNRESET
            | 107 // ENOTCONN: a FUSE filesystem whose process ended
            | 108 // ESHUTDOWN
            | 110 // ETIMEDOUT
            | 111 // ECONNREFUSED
            | 112 // EHOSTDOWN
            | 113 // EHOSTUNREACH
            | 116 // ESTALE
            | 121 // EREMOTEIO
            | 123 // ENOMEDIUM
        )
    }
    #[cfg(target_os = "macos")]
    {
        matches!(
            code,
            6 // ENXIO
            | 19 // ENODEV
            | 50 // ENETDOWN
            | 51 // ENETUNREACH
            | 53 // ECONNABORTED
            | 54 // ECONNRESET
            | 57 // ENOTCONN
            | 60 // ETIMEDOUT
            | 61 // ECONNREFUSED
            | 64 // EHOSTDOWN
            | 65 // EHOSTUNREACH
            | 70 // ESTALE
        )
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = code;
        false
    }
}

pub(crate) fn suspicion(error: &FsError) -> Suspicion {
    match error {
        // A filesystem that lost its disk turns read-only before it disappears.
        FsError::NotFound { .. } | FsError::ReadOnly { .. } => Suspicion::Maybe,
        FsError::Io { source, .. } if device_gone(source) => Suspicion::Sure,
        FsError::Io { source, .. } => match raw_code(source) {
            #[cfg(unix)]
            Some(5) => Suspicion::Maybe, // EIO
            // ERROR_PATH_NOT_FOUND, ERROR_GEN_FAILURE, ERROR_IO_DEVICE.
            #[cfg(windows)]
            Some(3 | 31 | 1117) => Suspicion::Maybe,
            _ => Suspicion::No,
        },
        FsError::Disconnected { .. }
        | FsError::PasswordRequired { .. }
        | FsError::SecretFolder { .. }
        | FsError::PermissionDenied { .. }
        | FsError::NotADirectory { .. }
        | FsError::NoSpace
        | FsError::Busy { .. }
        | FsError::NameTooLong { .. } => Suspicion::No,
    }
}

/// Identity and content marks of a target, to notice that it changed during a wait.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Seen {
    is_file: bool,
    len: u64,
    modified: Option<SystemTime>,
}

impl Seen {
    pub(crate) fn of(meta: &fs::Metadata) -> Self {
        Self {
            is_file: meta.is_file(),
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }
}

/// What the volumes of a job are, and what a wait left to do.
#[derive(Default)]
pub(crate) struct WaitState {
    /// The volumes of the sources and of the destination, without repeats.
    pub places: Vec<Place>,
    /// The volume every target is on.
    pub target: Option<Place>,
    /// Device number of the destination folder when the job started, and that folder.
    #[cfg(unix)]
    mounted: Option<(PathBuf, u64)>,
    /// Temporary entries whose device went away before they could be deleted.
    leftovers: Vec<PathBuf>,
    glitches: u32,
    /// How many times something was repeated because of a device, to notice that anything
    /// checked before may have changed.
    count: u64,
    /// The step that was running when the user chose to finish is already reported.
    reported: bool,
}

impl Job<'_> {
    /// Remember which volumes the operation needs, before it changes anything.
    pub(crate) fn note_places(&mut self, plan: &Plan) {
        let Some(devices) = self.devices.as_deref_mut() else {
            return;
        };
        let target_dir = plan.pairs.first().and_then(|pair| pair.target.parent());
        let mut asked: Vec<&Path> = Vec::new();
        let sources = plan.pairs.iter().filter_map(|pair| pair.source.parent());
        for folder in target_dir.into_iter().chain(sources) {
            if asked.contains(&folder) {
                continue;
            }
            asked.push(folder);
            let Some(place) = devices.place(folder) else {
                continue;
            };
            if Some(folder) == target_dir {
                self.wait.target = Some(place.clone());
            }
            if !place.system
                && !self
                    .wait
                    .places
                    .iter()
                    .any(|known| known.root == place.root)
            {
                self.wait.places.push(place);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            self.wait.mounted = target_dir.and_then(|dir| {
                let meta = fs::metadata(dir).ok()?;
                Some((dir.to_path_buf(), meta.dev()))
            });
        }
    }

    /// Whether this job can wait for a device at all.
    pub(crate) fn can_wait(&self) -> bool {
        !self.wait.places.is_empty()
    }

    /// The volume the copies go to can be unplugged or lose its connection.
    pub(crate) fn detachable_target(&self) -> bool {
        self.wait
            .target
            .as_ref()
            .is_some_and(|place| place.detachable)
    }

    /// Tests take the device away here. Outside them it does nothing.
    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn touch(&mut self, _at: Touch, _path: &Path) -> io::Result<()> {
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn touch(&mut self, at: Touch, path: &Path) -> io::Result<()> {
        match self.fault.as_deref_mut() {
            Some(fault) => fault(at, path),
            None => Ok(()),
        }
    }

    /// The first volume that cannot be used now.
    fn absent(&mut self) -> Option<(Place, Presence)> {
        let devices = self.devices.as_deref_mut()?;
        self.wait.places.iter().find_map(|place| {
            let presence = devices.presence(place);
            (presence != Presence::Here).then(|| (place.clone(), presence))
        })
    }

    /// Decide what `error` means. `Ok(true)`: the device had gone, it is back and the step
    /// has to be repeated. `Ok(false)`: an ordinary error, handled as always.
    pub(crate) fn wait_out(&mut self, error: &FsError) -> Result<bool, FlowError> {
        if !self.can_wait() || self.cancel.is_cancelled() {
            return Ok(false);
        }
        let suspicion = suspicion(error);
        if suspicion == Suspicion::No {
            return Ok(false);
        }
        let mut waited = false;
        while let Some((place, presence)) = self.absent() {
            waited = true;
            self.emit(true);
            let Some(devices) = self.devices.as_deref_mut() else {
                return Ok(false);
            };
            tracing::info!(device = %place.label, "an operation waits for its device");
            match devices.wait(&place, presence, &self.cancel) {
                WaitEnd::Back => {}
                WaitEnd::Cancel => {
                    self.stop(Stop::Cancelled);
                    return Err(FlowError::Cancel);
                }
                WaitEnd::Skip => {
                    let path =
                        super::error_path(error).unwrap_or_else(|| self.progress.current.clone());
                    return Err(FlowError::Skip(FsError::Disconnected {
                        path,
                        device: place.label,
                    }));
                }
            }
        }
        if waited {
            self.wait.count += 1;
            self.wait.glitches = 0;
            self.discard_leftovers();
            return Ok(true);
        }
        // Everything answers, so the connection came back on its own, or it never failed.
        let brief = match (suspicion, error) {
            (Suspicion::Sure, _) => true,
            (_, FsError::NotFound { path }) => fs::symlink_metadata(path).is_ok(),
            _ => false,
        };
        if brief && self.wait.glitches < MAX_GLITCHES {
            self.wait.glitches += 1;
            self.wait.count += 1;
            std::thread::sleep(GLITCH_PAUSE);
            return Ok(true);
        }
        Ok(false)
    }

    /// Whether one of these errors comes from a device that is not there now. It does not
    /// wait: the caller stops what it was doing and lets its own caller do it.
    pub(crate) fn lost_device(&mut self, errors: &[FsError]) -> bool {
        let worst = errors.iter().map(suspicion);
        match worst.max() {
            Some(Suspicion::Sure) => self.can_wait(),
            Some(Suspicion::Maybe) => self.can_wait() && self.absent().is_some(),
            _ => false,
        }
    }

    /// Grows each time the job repeats something because of a device.
    pub(crate) fn waits(&self) -> u64 {
        self.wait.count
    }

    /// Rename an entry to a free name of its own volume, waiting for it.
    pub(crate) fn rename_patiently(&mut self, from: &Path, to: &Path) -> Result<(), FlowError> {
        let durable = self.detachable_target();
        let mut tried = false;
        self.patiently(Touch::Publish, to, || {
            // The first try may have worked and only its answer got lost.
            if std::mem::replace(&mut tried, true) && fs::symlink_metadata(to).is_ok() {
                return match fs::symlink_metadata(from) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    _ => Err(io::ErrorKind::AlreadyExists.into()),
                };
            }
            rename_entry(from, to, durable)
        })
    }

    /// Replace `target` with `source` without losing the old one: it waits under a reserved
    /// name, which is returned so the caller deletes it, and goes back if the swap fails.
    pub(crate) fn swap_patiently(
        &mut self,
        source: &Path,
        target: &Path,
        prefix: &str,
    ) -> Result<PathBuf, FlowError> {
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        let backup = self.patiently(Touch::Publish, parent, || {
            super::reserved_temp_path(parent, prefix, ".bak")
        })?;
        // Record it before the target moves into it: a crash between the two renames must
        // not lose track of the only copy of the old target. Recovery reports it but never
        // deletes a `.bak`.
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&backup);
        }
        let swapped = self
            .rename_patiently(target, &backup)
            .and_then(|()| self.rename_patiently(source, target));
        let Err(flow) = swapped else {
            return Ok(backup);
        };
        // Never through `journal_temp_removed`, which would delete it later: what cannot be
        // put back now stays, and the journal says where.
        let free = matches!(
            fs::symlink_metadata(target),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        );
        if free {
            let _ = fs::rename(&backup, target);
        }
        let back = matches!(
            fs::symlink_metadata(&backup),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        ) && fs::metadata(parent).is_ok();
        if back && let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_removed(&backup);
        }
        Err(flow)
    }

    /// The same for the error that ended a step; the others go through unchanged.
    pub(crate) fn wait_out_flow(&mut self, flow: FlowError) -> Result<(), FlowError> {
        let again = match &flow {
            FlowError::Io(error) | FlowError::Fatal(error) => self.wait_out(error)?,
            FlowError::Cancel | FlowError::Skip(_) => false,
        };
        if again { Ok(()) } else { Err(flow) }
    }

    /// A step went well: the next one has its own attempts.
    pub(crate) fn step_done(&mut self) {
        self.wait.glitches = 0;
    }

    /// Run one IO step, waiting for its device and repeating it as often as it goes away.
    /// The step must be safe to repeat.
    pub(crate) fn patiently<T>(
        &mut self,
        at: Touch,
        path: &Path,
        mut step: impl FnMut() -> io::Result<T>,
    ) -> Result<T, FlowError> {
        loop {
            let error = match self.touch(at, path).and_then(|()| step()) {
                Ok(value) => return Ok(value),
                Err(error) => map_io(path, error),
            };
            if !self.wait_out(&error)? {
                return Err(FlowError::Io(error));
            }
        }
    }

    /// Metadata of `path`, or `None` when it is free. A device that went away is not a free
    /// name: that is waited for.
    pub(crate) fn look(&mut self, path: &Path) -> Result<Option<fs::Metadata>, FlowError> {
        let watched = self.can_wait();
        self.patiently(Touch::Look, path, || match fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(meta)),
            Err(error) if !watched => {
                let _ = error;
                Ok(None)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match path.parent().map(fs::metadata) {
                    Some(Err(_)) => Err(error),
                    _ => Ok(None),
                }
            }
            Err(error) if suspicion(&map_io(path, clone_error(&error))) == Suspicion::No => {
                Ok(None)
            }
            Err(error) => Err(error),
        })
        .or_else(|flow| match flow {
            // The destination folder itself is gone: the write reports it.
            FlowError::Io(_) => Ok(None),
            flow => Err(flow),
        })
    }

    /// Stop before writing when the destination folder is no longer on the filesystem the
    /// job started with. On Unix, an unmounted disk leaves an ordinary folder in its place,
    /// and the copy would go on into the system disk.
    pub(crate) fn guard_target(&mut self) -> Result<(), FlowError> {
        #[cfg(unix)]
        if self.can_wait()
            && let Some((dir, device)) = self.wait.mounted.clone()
        {
            use std::os::unix::fs::MetadataExt;
            loop {
                let error = match fs::metadata(&dir) {
                    Ok(meta) if meta.dev() == device => return Ok(()),
                    Ok(_) => io::ErrorKind::NotFound.into(),
                    Err(error) => error,
                };
                let error = map_io(&dir, error);
                let absent = self.absent().is_some();
                if absent {
                    self.wait_out(&FsError::NotFound { path: dir.clone() })?;
                } else if let Ok(meta) = fs::metadata(&dir) {
                    // The same volume, mounted again: it has another device number.
                    self.wait.mounted = Some((dir.clone(), meta.dev()));
                    return Ok(());
                } else {
                    return Err(FlowError::Fatal(error));
                }
            }
        }
        Ok(())
    }

    /// Note that a temporary entry could not be deleted yet, so it is once its device is
    /// back. Its journal entry stays until then.
    pub(crate) fn left_behind(&mut self, path: PathBuf) {
        if !self.wait.leftovers.contains(&path) {
            self.wait.leftovers.push(path);
        }
    }

    /// Delete the temporary entries a device took with it.
    pub(crate) fn discard_leftovers(&mut self) {
        for path in std::mem::take(&mut self.wait.leftovers) {
            super::remove_path_best_effort(&path);
            self.journal_temp_removed(&path);
        }
    }

    /// The user chose to finish: report the step that was waiting, once, and then every
    /// entry of `rest`, none of which was started.
    pub(crate) fn report_pending(
        &mut self,
        error: FsError,
        rest: impl IntoIterator<Item = (PathBuf, PathBuf)>,
    ) {
        self.stop(Stop::Skipped);
        let device = match &error {
            FsError::Disconnected { device, .. } => device.clone(),
            _ => String::new(),
        };
        if !std::mem::replace(&mut self.wait.reported, true) {
            let path = match &self.step {
                Some(step) => step.source.clone(),
                None => self.progress.current.clone(),
            };
            let step = self.step.clone();
            self.pend(path, &device, step);
        }
        if self.step_pinned {
            return;
        }
        for (source, target) in rest {
            let step = FailedStep {
                source: source.clone(),
                target,
                action: StepAction::Create,
            };
            self.pend(source, &device, Some(step));
        }
    }

    /// Unlike the errors of a job, pending entries have no limit: a retry that forgot some
    /// would look like a complete copy.
    pub(crate) fn pend(&mut self, path: PathBuf, device: &str, step: Option<FailedStep>) {
        self.errors.push(OpError {
            path: path.clone(),
            error: FsError::Disconnected {
                path,
                device: device.to_owned(),
            },
            step,
        });
        self.progress.errors = self.progress.errors.saturating_add(1);
    }

    /// Whether what is being written is not at its final name yet, so everything there
    /// belongs to this job.
    pub(crate) fn in_staging(&self) -> bool {
        self.step_pinned || self.staged.is_some()
    }

    /// Copy one file or link with `copy`, waiting for its devices. After a wait everything
    /// is looked at again: the entry starts from scratch with the source as it is now, and
    /// a target that changed meanwhile needs a new decision.
    pub(crate) fn copy_leaf(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
        meta: &fs::Metadata,
        copy: impl Fn(&mut Self, &Path, &Path, bool, &fs::Metadata) -> Result<(), FlowError>,
    ) -> Result<(), FlowError> {
        self.guard_target()?;
        let mut target = target.to_path_buf();
        let mut overwrite = overwrite;
        let mut meta = meta.clone();
        let followed = !meta.file_type().is_symlink();
        let accepted = if overwrite && self.can_wait() {
            self.look(&target)?.as_ref().map(Seen::of)
        } else {
            None
        };
        let (files, bytes) = (self.progress.files_done, self.progress.bytes_done);
        loop {
            let flow = match copy(self, source, &target, overwrite, &meta) {
                Ok(()) => {
                    self.step_done();
                    return Ok(());
                }
                Err(flow) => flow,
            };
            self.wait_out_flow(flow)?;
            (self.progress.files_done, self.progress.bytes_done) = (files, bytes);
            self.guard_target()?;
            meta = self.patiently(Touch::Look, source, || {
                if followed {
                    fs::metadata(source)
                } else {
                    fs::symlink_metadata(source)
                }
            })?;
            let Some(found) = self.look(&target)? else {
                overwrite = false;
                continue;
            };
            if overwrite && accepted == Some(Seen::of(&found)) {
                continue;
            }
            // The rename may have worked and only its answer got lost.
            if self.same_content(source, &meta, &target, &found)? {
                self.record_copied(&target, overwrite);
                self.progress.files_done += 1;
                self.progress.bytes_done += meta.len();
                self.emit(false);
                return Ok(());
            }
            if self.in_staging() {
                overwrite = true;
                continue;
            }
            match self.decide_again(source, &target)? {
                TargetAction::Create(free) => (target, overwrite) = (free, false),
                TargetAction::Overwrite(taken) => (target, overwrite) = (taken, true),
                TargetAction::Merge(_) | TargetAction::Skip => return Ok(()),
            }
        }
    }

    /// Ask about a target that appeared or changed during a wait. A decision given for the
    /// whole job does not cover it: the user has not seen what is there now.
    pub(crate) fn decide_again(
        &mut self,
        source: &Path,
        target: &Path,
    ) -> Result<TargetAction, FlowError> {
        let earlier = self.apply_to_all.take();
        let action = self.resolve_target(source, target);
        self.apply_to_all = self.apply_to_all.or(earlier);
        let action = action?;
        self.begin_decided_step(source, &action);
        Ok(action)
    }

    /// Whether what is at `target` is already the complete copy of `source`, so a resumed
    /// copy does not repeat it.
    pub(crate) fn is_copied(
        &mut self,
        source: &Path,
        source_meta: &fs::Metadata,
        target: &Path,
        target_meta: &fs::Metadata,
    ) -> Result<bool, FlowError> {
        if self.options.preserve_metadata
            && !self.options.verify_after_copy
            && source_meta.is_file()
            && target_meta.is_file()
            && source_meta.len() == target_meta.len()
            && super::move_op::same_time(source_meta, target_meta)
        {
            return Ok(true);
        }
        self.same_content(source, source_meta, target, target_meta)
    }

    /// Whether two files have the same bytes, or two links the same text.
    fn same_content(
        &mut self,
        source: &Path,
        source_meta: &fs::Metadata,
        target: &Path,
        target_meta: &fs::Metadata,
    ) -> Result<bool, FlowError> {
        if source_meta.file_type().is_symlink() {
            return Ok(target_meta.file_type().is_symlink()
                && fs::read_link(source).ok() == fs::read_link(target).ok());
        }
        if !target_meta.is_file() || source_meta.len() != target_meta.len() {
            return Ok(false);
        }
        let cancel = self.cancel.clone();
        let same = self.patiently(Touch::Look, target, || {
            let mut files = [fs::File::open(source)?, fs::File::open(target)?];
            let mut blocks = [vec![0u8; super::copy::CHUNK], vec![0u8; super::copy::CHUNK]];
            loop {
                if cancel.is_cancelled() {
                    return Ok(false);
                }
                let [a, b] = &mut files;
                let [left, right] = &mut blocks;
                let (read, other) = (read_block(a, left)?, read_block(b, right)?);
                if left[..read] != right[..other] {
                    return Ok(false);
                }
                if read == 0 {
                    return Ok(true);
                }
            }
        });
        self.check_cancel()?;
        match same {
            // A file that cannot be compared is not the same file.
            Err(FlowError::Io(_)) => Ok(false),
            same => same,
        }
    }
}

/// Rename an entry. On a volume that can be unplugged it returns once the change is there.
fn rename_entry(from: &Path, to: &Path, durable: bool) -> io::Result<()> {
    #[cfg(windows)]
    if durable {
        return cajonera_winshare::fast_fs::move_durable(from, to);
    }
    fs::rename(from, to)?;
    if durable && let Some(parent) = to.parent() {
        super::fsync_parent(parent);
    }
    Ok(())
}

fn read_block(file: &mut fs::File, block: &mut [u8]) -> io::Result<usize> {
    use std::io::Read;
    let mut filled = 0;
    while filled < block.len() {
        match file.read(&mut block[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn clone_error(error: &io::Error) -> io::Error {
    match raw_code(error) {
        Some(code) => io::Error::from_raw_os_error(code),
        None => error.kind().into(),
    }
}

/// Whether a request is of the kind that waits for its devices.
pub(crate) fn waits(kind: OpKind) -> bool {
    matches!(kind, OpKind::Copy | OpKind::Move | OpKind::Duplicate)
}

/// Whether a request reads from `place` or writes to it, judging by its paths alone.
pub(crate) fn uses(request: &FsOpRequest, place: &Place) -> bool {
    let target = match &request.destination {
        Destination::IntoDir(path) | Destination::Replace(path) => place.holds(path),
        Destination::Targets(paths) => paths.iter().any(|path| place.holds(path)),
    };
    target || request.sources.iter().any(|path| place.holds(path))
}

/// What to report when a request never started because its device was away: every source is
/// pending, and an error without a step makes a retry repeat all of it.
pub(crate) fn untouched(request: &FsOpRequest, place: &Place) -> Vec<OpError> {
    request
        .sources
        .iter()
        .map(|source| {
            OpError::new(
                source.clone(),
                FsError::Disconnected {
                    path: source.clone(),
                    device: place.label.clone(),
                },
            )
        })
        .collect()
}
