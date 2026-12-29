//! Optional `bsdtar` backend (libarchive) for `.rar`, `.iso`, and fallback reads.
//!
//! On Windows, `%SystemRoot%\System32\tar.exe` is Microsoft's bundled libarchive `bsdtar`.
//! On Linux/macOS, `bsdtar` is looked up on `PATH`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::OnceLock;

use crate::model::EntryKind;

use super::ArchiveError;
use super::list::{RawArchiveEntry, list_tar};
use super::safety::sanitize_archive_path;

/// Resolve the `bsdtar` executable path on this platform, if available.
pub fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            #[cfg(windows)]
            {
                let sys = std::env::var_os("SystemRoot")
                    .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
                    .join(r"System32\tar.exe");
                if sys.is_file() {
                    return Some(sys);
                }
                None
            }
            #[cfg(not(windows))]
            {
                let path = std::env::var_os("PATH")?;
                std::env::split_paths(&path)
                    .map(|dir| dir.join("bsdtar"))
                    .find(|program| program.is_file())
            }
        })
        .as_deref()
}

pub fn is_available() -> bool {
    program().is_some()
}

/// `bsdtar` reading `archive` from its standard input, so the path never goes through the
/// code page of the command line.
fn command_for(archive: &Path) -> Result<Command, ArchiveError> {
    let prog = program().ok_or_else(|| ArchiveError::MissingTool {
        path: archive.to_path_buf(),
    })?;
    let mut cmd = Command::new(prog);
    cmd.stdin(File::open(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?);
    // The listing is parsed: fixed date columns, UTF-8 names.
    #[cfg(not(windows))]
    cmd.env("LC_ALL", "C.UTF-8");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// What `bsdtar -tvf` prints about an archive.
pub struct Table {
    pub entries: Vec<RawArchiveEntry>,
    /// The names are the real ones. Windows prints them in the code page of the user.
    exact: bool,
    /// The complaint about names that Windows leaves out because its code page lacks them.
    pub missing: Option<String>,
}

impl Table {
    pub fn read(archive: &Path) -> Result<Self, ArchiveError> {
        let output = command_for(archive)?
            .args(["-tvf", "-"])
            .output()
            .map_err(|source| ArchiveError::Io {
                path: archive.to_path_buf(),
                source,
            })?;
        let mut entries: Vec<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(parse_tvf_line)
            .collect();
        let failed = (!output.status.success()).then(|| failure(output.status, &output.stderr));
        if let Some(message) = &failed
            && entries.is_empty()
        {
            return Err(ArchiveError::Corrupt {
                path: archive.to_path_buf(),
                message: message.clone(),
            });
        }
        let exact = failed.is_none() && is_exact(&output.stdout);
        let missing = failed.filter(|message| message.contains("unreadable filename"));
        if missing.is_some() {
            entries.retain(|entry| !entry.raw_name.contains(char::REPLACEMENT_CHARACTER));
        }
        Ok(Self {
            entries,
            exact,
            missing,
        })
    }

    /// The entries with their real names. When those are in doubt the contents are read as a
    /// tar, which has them in UTF-8.
    pub fn into_entries(
        self,
        archive: &Path,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
        // The conversion crashes on the names that are missing, so there is no better answer.
        if self.exact || self.missing.is_some() {
            return Ok(self.entries);
        }
        list_tar(open_stream(archive)?, archive, cancel)
    }
}

/// Whether the names of a listing are the real ones: in a known encoding, with nothing
/// replaced or escaped, and without hard links, which are printed as part of the name.
fn is_exact(listing: &[u8]) -> bool {
    let encoding = listing.is_ascii() || (cfg!(not(windows)) && str::from_utf8(listing).is_ok());
    encoding
        && !listing.iter().any(|byte| matches!(byte, b'?' | b'\\'))
        && !listing
            .split(|&byte| byte == b'\n')
            .any(|line| line.starts_with(b"h"))
}

/// List all entries in `archive`.
pub fn list_entries(
    archive: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    Table::read(archive)?.into_entries(archive, cancel)
}

fn failure(status: ExitStatus, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.trim() {
        "" => format!("bsdtar failed with {status}"),
        text => text.to_owned(),
    }
}

/// Parse one line of `bsdtar -tvf` output.
///
/// Typical format:
/// `-rw-r--r--  0 user group     1234 Jan  1  2025 path/to/file.txt`
/// `drwxr-xr-x  0 user group        0 Jan  1  2025 path/to/dir/`
/// `lrwxrwxrwx  0 user group        0 Jan  1  2025 link -> target`
fn parse_tvf_line(line: &str) -> Option<RawArchiveEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mode_char = trimmed.chars().next()?;
    let kind = match mode_char {
        'd' => EntryKind::Dir,
        'l' => EntryKind::Symlink,
        '-' => EntryKind::File,
        _ => EntryKind::Other,
    };
    // Skip 8 whitespace-separated columns: mode, links, user, group, size, mon, day, time/year.
    let mut fields = trimmed.split_whitespace();
    let _mode = fields.next()?;
    let _links = fields.next()?;
    let _user = fields.next()?;
    let _group = fields.next()?;
    let size = fields.next()?.parse::<u64>().unwrap_or(0);
    let _mon = fields.next()?;
    let _day = fields.next()?;
    let time_or_year = fields.next()?;

    // Find the rest of the line after `time_or_year` to preserve spaces in file names.
    let offset = time_or_year.as_ptr() as usize - trimmed.as_ptr() as usize + time_or_year.len();
    let rest = trimmed.get(offset..)?.trim_start();
    if rest.is_empty() {
        return None;
    }
    let (raw_path, link_target) = if kind == EntryKind::Symlink {
        match rest.split_once(" -> ") {
            Some((p, t)) => (p, Some(t.to_owned())),
            None => (rest, None),
        }
    } else {
        (rest, None)
    };
    let clean = sanitize_archive_path(raw_path).ok()?;
    Some(RawArchiveEntry {
        raw_name: raw_path.to_owned(),
        path: clean,
        kind,
        size,
        modified: None,
        link_target,
    })
}

/// The output of a `bsdtar` process. Reports a failed exit as a read error at the end of the
/// stream, and stops the process when dropped early.
pub struct ProcessReader {
    child: Child,
    stdout: ChildStdout,
    stderr: File,
    /// Complaints about other entries, which do not make this output wrong when it has
    /// this size.
    known: Option<(String, u64)>,
    read: u64,
    finished: bool,
}

impl ProcessReader {
    fn start(mut command: Command, archive: &Path) -> Result<Self, ArchiveError> {
        let io_error = |source| ArchiveError::Io {
            path: archive.to_path_buf(),
            source,
        };
        // A file never fills up like a pipe nobody reads.
        let stderr = tempfile::tempfile().map_err(io_error)?;
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(stderr.try_clone().map_err(io_error)?)
            .spawn()
            .map_err(io_error)?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io_error(std::io::Error::other("bsdtar gave no output")));
        };
        Ok(Self {
            child,
            stdout,
            stderr,
            known: None,
            read: 0,
            finished: false,
        })
    }
}

impl Read for ProcessReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.stdout.read(buf)?;
        self.read += n as u64;
        if n == 0 && !buf.is_empty() && !self.finished {
            let status = self.child.wait()?;
            self.finished = true;
            if !status.success() {
                let mut text = Vec::new();
                let _ = self.stderr.seek(SeekFrom::Start(0));
                let _ = self.stderr.read_to_end(&mut text);
                let message = failure(status, &text);
                let harmless = self.known.as_ref().is_some_and(|(known, size)| {
                    self.read == *size && only_repeats(&message, known)
                });
                if !harmless {
                    return Err(std::io::Error::other(message));
                }
            }
        }
        Ok(n)
    }
}

impl Drop for ProcessReader {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Whether every line of `message` is also in `known`.
fn only_repeats(message: &str, known: &str) -> bool {
    message
        .lines()
        .all(|line| known.lines().any(|other| other.trim() == line.trim()))
}

/// Names after `--` are glob patterns for bsdtar: quote what it would expand.
fn escape_pattern(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Open `entry`. `known` is what the listing already complained about:
/// `bsdtar` repeats it, and fails, for any entry of that archive.
pub fn open_entry(
    archive: &Path,
    entry: &RawArchiveEntry,
    known: Option<&str>,
) -> Result<ProcessReader, ArchiveError> {
    let mut command = command_for(archive)?;
    command
        .args(["-xOf", "-", "--"])
        .arg(escape_pattern(&entry.raw_name));
    let mut reader = ProcessReader::start(command, archive)?;
    reader.known = known.map(|known| (known.to_owned(), entry.size));
    Ok(reader)
}

/// The whole archive converted to a tar with UTF-8 names. Contents that cannot be read are
/// filled with zeros and only reported by the exit code: read it to the end.
pub fn open_stream(archive: &Path) -> Result<ProcessReader, ArchiveError> {
    let mut command = command_for(archive)?;
    command.args(["-cf", "-", "--format", "pax", "@-"]);
    ProcessReader::start(command, archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_with_spaces_and_link_targets() {
        let file =
            parse_tvf_line("-rw-r--r--  0 0      0        1234 Jan  1  2025 a dir/my file.txt")
                .unwrap();
        assert_eq!(file.raw_name, "a dir/my file.txt");
        assert_eq!((file.kind, file.size), (EntryKind::File, 1234));
        let link = parse_tvf_line("lrwxrwxrwx  0 u g 0 Jan  1 10:00 ln -> to/x").unwrap();
        assert_eq!(link.link_target.as_deref(), Some("to/x"));
        assert!(parse_tvf_line("-rw-r--r--  0 0 0 1 Jan  1  2025 ../up").is_none());
    }

    #[test]
    fn a_listing_in_doubt_is_not_trusted() {
        assert!(is_exact(
            b"-rw-r--r--  0 0 0 1 Jan  1  2025 a dir/x.txt\r\n"
        ));
        for doubtful in [
            &b"-rw-r--r--  0 0 0 1 dic. 29  2025 l\xe9eme.txt\r\n"[..],
            b"-rw-r--r--  0 0 0 1 Jan  1  2025 ???.txt\n",
            b"-rw-r--r--  0 0 0 1 Jan  1  2025 a\\303.txt\n",
            b"-rw-r--r--  0 0 0 1 Jan  1  2025 a\nhrw-r--r--  0 0 0 0 Jan  1  2025 b link to a\n",
        ] {
            assert!(!is_exact(doubtful));
        }
    }

    #[test]
    fn only_new_complaints_count() {
        let known = "tar.exe: skipping\r\n\r\ntar.exe: Error exit delayed";
        assert!(only_repeats(
            "tar.exe: skipping\ntar.exe: Error exit delayed",
            known
        ));
        assert!(!only_repeats("tar.exe: skipping\ntar.exe: Bad CRC", known));
        assert!(!only_repeats("bsdtar failed with exit code: 1", known));
    }

    #[test]
    fn patterns_are_quoted() {
        assert_eq!(escape_pattern("a[1]*?.txt"), r"a\[1\]\*\?.txt");
    }
}
