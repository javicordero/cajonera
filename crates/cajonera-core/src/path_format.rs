//! A path written the way another program expects it: only the name, quoted for a terminal,
//! relative to a folder, or as a URI, a network path or a WSL path.
//!
//! Everything here is text in, text out. What depends on the computer (the network share
//! behind a drive letter, whether WSL is installed) arrives in [`Surroundings`], so nothing
//! waits for a disk or a server, and the rules of each system are tested on all of them.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::events::Volume;

/// A way to write a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathFormat {
    /// The last component.
    Name,
    /// The name without its last extension. Folders keep their dots.
    Stem,
    /// The whole path as one argument of a command.
    Quoted,
    /// From [`Surroundings::base`].
    Relative,
    /// `file://`, percent-encoded.
    Uri,
    /// `\\server\share\…` of a path on a mapped drive (Windows).
    Network,
    /// The path as Linux sees it inside WSL (Windows).
    Wsl,
}

impl PathFormat {
    /// In the order they are offered.
    pub const ALL: [Self; 7] = [
        Self::Name,
        Self::Stem,
        Self::Quoted,
        Self::Relative,
        Self::Uri,
        Self::Network,
        Self::Wsl,
    ];
}

/// An item whose path is copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// A drive letter and what is behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// Uppercase.
    pub letter: char,
    /// The share it is mapped to.
    pub share: Option<String>,
    /// A disk of this computer that stays in it, the kind WSL mounts by itself.
    pub fixed: bool,
}

/// What the formats need to know about the computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Surroundings {
    /// The rules of Windows for separators, drives and quotes, instead of those of Unix.
    pub windows: bool,
    /// The folder of [`PathFormat::Relative`].
    pub base: Option<PathBuf>,
    pub drives: Vec<Drive>,
    /// WSL has at least one distribution.
    pub wsl: bool,
}

/// Where a path starts. Two paths are related only if they start at the same place.
#[derive(Clone, Copy, Debug)]
enum Root<'a> {
    Unix,
    Drive(char),
    Share(&'a str, &'a str),
}

/// An absolute path in pieces.
struct Parts<'a> {
    root: Root<'a>,
    names: Vec<&'a str>,
}

impl Surroundings {
    /// This computer, with the drives of a volume list.
    pub fn new(volumes: &[Volume]) -> Self {
        Self {
            windows: cfg!(windows),
            base: None,
            drives: drives(volumes),
            wsl: crate::platform::has_wsl(),
        }
    }

    /// `source` written as `format`, or `None` where that says nothing true about it.
    pub fn write(&self, format: PathFormat, source: &Source) -> Option<String> {
        if format == PathFormat::Uri && !self.windows {
            // The only format that can carry a name that is not valid text.
            let bytes = source.path.as_os_str().as_encoded_bytes();
            return bytes
                .starts_with(b"/")
                .then(|| format!("file://{}", percent_encode(bytes)));
        }
        let text = source.path.to_str()?;
        if format == PathFormat::Quoted {
            return Some(if self.windows {
                quote_windows(text)
            } else {
                crate::terminal::posix_quote(text)
            });
        }
        let text = self.plain(text);
        let path = self.split(&text)?;
        let name = || path.names.last().copied();
        match format {
            PathFormat::Name => name().map(str::to_owned),
            PathFormat::Stem => {
                let name = name()?;
                let stem = extension_at(source.is_dir, name).map_or(name, |dot| &name[..dot]);
                Some(stem.to_owned())
            }
            PathFormat::Relative => {
                let base = self.plain(self.base.as_ref()?.to_str()?);
                self.relative(&self.split(&base)?, &path)
            }
            PathFormat::Uri => windows_uri(&path),
            PathFormat::Network => self.network(&path),
            PathFormat::Wsl => self.wsl(&path),
            PathFormat::Quoted => None,
        }
    }

    /// Every source written as `format`, one per line. `None` when one of them cannot be.
    pub fn write_all(&self, format: PathFormat, sources: &[Source]) -> Option<String> {
        let lines: Option<Vec<String>> = sources
            .iter()
            .map(|source| self.write(format, source))
            .collect();
        lines
            .filter(|lines| !lines.is_empty())
            .map(|lines| lines.join("\n"))
    }

    /// The formats every source can be written in, each with the first one as an example.
    pub fn available(&self, sources: &[Source]) -> Vec<(PathFormat, String)> {
        let Some(first) = sources.first() else {
            return Vec::new();
        };
        // What is possible depends on the folder, so one item of each run is enough.
        let mut folder = None;
        let samples: Vec<&Source> = sources
            .iter()
            .filter(|source| {
                let parent = source.path.parent();
                let repeated = parent.is_some() && parent == folder;
                folder = parent;
                !repeated || source.path.to_str().is_none()
            })
            .collect();
        PathFormat::ALL
            .into_iter()
            .filter(|format| {
                samples
                    .iter()
                    .all(|source| self.write(*format, source).is_some())
                    // Without an extension anywhere it only repeats the name.
                    && (*format != PathFormat::Stem || sources.iter().any(has_extension))
            })
            .filter_map(|format| Some((format, self.write(format, first)?)))
            .collect()
    }

    /// Whether `path` is inside the base folder, not the base itself.
    pub fn is_inside_base(&self, path: &Path) -> bool {
        let source = Source {
            path: path.to_path_buf(),
            is_dir: false,
        };
        self.write(PathFormat::Relative, &source)
            .is_some_and(|text| !matches!(text.split(['/', '\\']).next(), Some("." | "..")))
    }

    /// Without the `\\?\` that Windows needs only to open a long path.
    fn plain<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let Some(rest) = text.strip_prefix(r"\\?\").filter(|_| self.windows) else {
            return Cow::Borrowed(text);
        };
        match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => {
                Cow::Owned(format!(r"\\{}", &rest[4..]))
            }
            _ if drive_letter(rest).is_some() => Cow::Borrowed(rest),
            // A volume without a letter has no other name.
            _ => Cow::Borrowed(text),
        }
    }

    fn split<'a>(&self, text: &'a str) -> Option<Parts<'a>> {
        let (root, rest) = if !self.windows {
            (Root::Unix, text.strip_prefix('/')?)
        } else if let Some(rest) = text.strip_prefix(r"\\") {
            let mut parts = rest.splitn(3, '\\');
            let host = parts
                .next()
                .filter(|host| !matches!(*host, "" | "?" | "."))?;
            let share = parts.next().filter(|share| !share.is_empty())?;
            (Root::Share(host, share), parts.next().unwrap_or_default())
        } else {
            (Root::Drive(drive_letter(text)?), &text[2..])
        };
        let separator = |c| c == '/' || (self.windows && c == '\\');
        Some(Parts {
            root,
            names: rest
                .split(separator)
                .filter(|name| !name.is_empty())
                .collect(),
        })
    }

    fn same_name(&self, a: &str, b: &str) -> bool {
        a == b || (self.windows && a.to_lowercase() == b.to_lowercase())
    }

    fn relative(&self, from: &Parts, to: &Parts) -> Option<String> {
        let related = match (from.root, to.root) {
            (Root::Unix, Root::Unix) => true,
            (Root::Drive(a), Root::Drive(b)) => a == b,
            (Root::Share(host_a, share_a), Root::Share(host_b, share_b)) => {
                self.same_name(host_a, host_b) && self.same_name(share_a, share_b)
            }
            _ => false,
        };
        if !related {
            return None;
        }
        let shared = from
            .names
            .iter()
            .zip(&to.names)
            .take_while(|(a, b)| self.same_name(a, b))
            .count();
        let steps: Vec<&str> = std::iter::repeat_n("..", from.names.len() - shared)
            .chain(to.names[shared..].iter().copied())
            .collect();
        Some(if steps.is_empty() {
            ".".to_owned()
        } else {
            steps.join(if self.windows { r"\" } else { "/" })
        })
    }

    fn drive(&self, letter: char) -> Option<&Drive> {
        self.drives.iter().find(|drive| drive.letter == letter)
    }

    fn network(&self, path: &Parts) -> Option<String> {
        let Root::Drive(letter) = path.root else {
            return None;
        };
        let share = self.drive(letter)?.share.as_deref()?;
        let mut text = share.trim_end_matches('\\').to_owned();
        for name in &path.names {
            text.push('\\');
            text.push_str(name);
        }
        Some(text)
    }

    fn wsl(&self, path: &Parts) -> Option<String> {
        match path.root {
            Root::Unix => None,
            // The files of a distribution. A path of its own, whatever others see.
            Root::Share(host, _) => is_wsl_host(host).then(|| format!("/{}", path.names.join("/"))),
            Root::Drive(letter) => {
                let drive = self.drive(letter)?;
                if drive.share.is_some() {
                    // A letter can also be mapped to the files of a distribution.
                    let share = self.network(path)?;
                    let share = self.split(&share)?;
                    return matches!(share.root, Root::Share(..))
                        .then(|| self.wsl(&share))
                        .flatten();
                }
                (self.wsl && drive.fixed).then(|| {
                    let mut text = format!("/mnt/{}", letter.to_ascii_lowercase());
                    for name in &path.names {
                        text.push('/');
                        text.push_str(name);
                    }
                    text
                })
            }
        }
    }
}

/// The drive letters of a volume list. Volumes without one do not need an entry.
fn drives(volumes: &[Volume]) -> Vec<Drive> {
    volumes
        .iter()
        .filter_map(|volume| {
            let network = crate::mounts::network::is_network(volume);
            Some(Drive {
                letter: drive_letter(volume.mount_point.to_str()?)?,
                share: volume
                    .source
                    .as_ref()
                    .filter(|_| network)
                    .and_then(|share| share.to_str())
                    .map(str::to_owned),
                fixed: !network && !volume.removable,
            })
        })
        .collect()
}

/// The uppercase letter of `C:` or `C:\…`.
fn drive_letter(text: &str) -> Option<char> {
    match text.as_bytes() {
        [letter, b':'] | [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic() => {
            Some(letter.to_ascii_uppercase() as char)
        }
        _ => None,
    }
}

fn is_wsl_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")
}

/// Where the extension of a file name starts, its dot included.
fn extension_at(is_dir: bool, name: &str) -> Option<usize> {
    name.rfind('.').filter(|dot| !is_dir && *dot > 0)
}

fn has_extension(source: &Source) -> bool {
    source
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| extension_at(source.is_dir, name).is_some())
}

/// One argument for PowerShell and, whenever it can be, for the Command Prompt as well.
///
/// Double quotes work in both. PowerShell still reads `$`, a backtick and typographic double
/// quotes inside them, so a path with any of those gets single quotes, which only PowerShell
/// understands. The Command Prompt has no way to protect a `%`.
fn quote_windows(text: &str) -> String {
    if text.contains(['$', '`', '“', '”', '„']) {
        let mut quoted = String::with_capacity(text.len() + 2);
        quoted.push('\'');
        for c in text.chars() {
            // PowerShell closes the text with any of these, and takes two as one.
            if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
                quoted.push(c);
            }
            quoted.push(c);
        }
        quoted.push('\'');
        return quoted;
    }
    // Programs read `\"` as a quote that belongs to the text.
    let end = if text.ends_with('\\') { r"\" } else { "" };
    format!("\"{text}{end}\"")
}

fn windows_uri(path: &Parts) -> Option<String> {
    let mut uri = match path.root {
        Root::Unix => return None,
        Root::Drive(letter) => format!("file:///{letter}:"),
        Root::Share(host, share) => {
            let host = if is_wsl_host(host) {
                "wsl.localhost"
            } else {
                host
            };
            // Nothing else can be written in the host of a URI (`server@SSL`).
            if !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            {
                return None;
            }
            format!("file://{host}/{}", percent_encode(share.as_bytes()))
        }
    };
    for name in &path.names {
        uri.push('/');
        uri.push_str(&percent_encode(name.as_bytes()));
    }
    if path.names.is_empty() {
        uri.push('/');
    }
    Some(uri)
}

/// The bytes of a path as they go in a URI (RFC 3986). Slashes and colons stay.
pub(crate) fn percent_encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() + 16);
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"/-_.~:".contains(&byte) {
            text.push(byte as char);
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::PathFormat as F;
    use super::*;

    fn unix() -> Surroundings {
        Surroundings::default()
    }

    /// C: is a disk, E: a memory stick, N: a share and W: the files of a distribution.
    fn windows() -> Surroundings {
        let drive = |letter, share: Option<&str>, fixed| Drive {
            letter,
            share: share.map(str::to_owned),
            fixed,
        };
        Surroundings {
            windows: true,
            base: None,
            drives: vec![
                drive('C', None, true),
                drive('E', None, false),
                drive('N', Some(r"\\nas\Media\"), false),
                drive('W', Some(r"\\wsl.localhost\Arch"), false),
            ],
            wsl: true,
        }
    }

    fn from(mut around: Surroundings, base: &str) -> Surroundings {
        around.base = Some(base.into());
        around
    }

    fn file(path: &str) -> Source {
        Source {
            path: path.into(),
            is_dir: false,
        }
    }

    fn dir(path: &str) -> Source {
        Source {
            is_dir: true,
            ..file(path)
        }
    }

    #[track_caller]
    fn check(around: &Surroundings, format: F, cases: &[(&str, Option<&str>)]) {
        for (path, expected) in cases {
            assert_eq!(
                around.write(format, &file(path)).as_deref(),
                *expected,
                "{format:?} of {path}"
            );
        }
    }

    #[test]
    fn names_and_names_without_extension() {
        check(
            &unix(),
            F::Name,
            &[
                ("/home/ana/informe final.pdf", Some("informe final.pdf")),
                ("/srv/写真 100%.jpg", Some("写真 100%.jpg")),
                // A backslash is one more character there.
                (r"/tmp/a\b", Some(r"a\b")),
                ("/", None),
            ],
        );
        check(
            &windows(),
            F::Name,
            &[
                (r"C:\Users\ana\it's.txt", Some("it's.txt")),
                (r"\\nas\Media\Música", Some("Música")),
                (r"C:\", None),
                (r"\\nas\Media\", None),
            ],
        );
        for around in [unix(), windows()] {
            let root = if around.windows { r"C:\" } else { "/" };
            for (name, stem) in [
                ("report.pdf", "report"),
                ("backup.tar.gz", "backup.tar"),
                (".bashrc", ".bashrc"),
                ("Makefile", "Makefile"),
                ("ends with.", "ends with"),
                ("отчёт 2026.docx", "отчёт 2026"),
            ] {
                let path = format!("{root}{name}");
                assert_eq!(
                    around.write(F::Stem, &file(&path)).as_deref(),
                    Some(stem),
                    "{path}"
                );
                assert_eq!(
                    around.write(F::Stem, &dir(&path)).as_deref(),
                    Some(name),
                    "a folder has no extension: {path}"
                );
            }
        }
    }

    #[test]
    fn quotes_for_a_posix_shell() {
        check(
            &unix(),
            F::Quoted,
            &[
                ("/home/ana/notes.txt", Some("'/home/ana/notes.txt'")),
                ("/home/ana/my notes", Some("'/home/ana/my notes'")),
                ("/tmp/it's", Some(r"'/tmp/it'\''s'")),
                ("/tmp/$(rm -rf ~)`x`\"!", Some("'/tmp/$(rm -rf ~)`x`\"!'")),
                ("/tmp/100% ñ 写真", Some("'/tmp/100% ñ 写真'")),
                ("/tmp/two\nlines", Some("'/tmp/two\nlines'")),
            ],
        );
    }

    #[test]
    fn quotes_for_the_terminals_of_windows() {
        check(
            &windows(),
            F::Quoted,
            &[
                (r"C:\Users\ana\a.txt", Some(r#""C:\Users\ana\a.txt""#)),
                (r"C:\R&D (new)\it's", Some(r#""C:\R&D (new)\it's""#)),
                (r"C:\100% ñ 写真", Some(r#""C:\100% ñ 写真""#)),
                // PowerShell would replace what follows the dollar.
                (r"C:\$Recycle.Bin", Some(r"'C:\$Recycle.Bin'")),
                (r"C:\it's $5", Some(r"'C:\it''s $5'")),
                ("C:\\`a ‘b’", Some("'C:\\`a ‘‘b’’'")),
                ("C:\\“a”", Some("'C:\\“a”'")),
                // The last backslash would hide the closing quote.
                (r"C:\", Some(r#""C:\\""#)),
                // The prefix stays: a program cannot open the path without it.
                (r"\\?\C:\long\a b", Some(r#""\\?\C:\long\a b""#)),
            ],
        );
    }

    #[test]
    fn relative_to_a_folder() {
        check(
            &from(unix(), "/home/ana/work"),
            F::Relative,
            &[
                ("/home/ana/work/a b.txt", Some("a b.txt")),
                ("/home/ana/work/x/y", Some("x/y")),
                ("/home/ana/photos/写真.jpg", Some("../photos/写真.jpg")),
                ("/home/ana/Work/a", Some("../Work/a")),
                ("/etc/hosts", Some("../../../etc/hosts")),
                ("/home/ana/work", Some(".")),
                // Not inside, though the text starts the same.
                ("/home/ana/workshop", Some("../workshop")),
            ],
        );
        check(&unix(), F::Relative, &[("/etc/hosts", None)]);
        check(
            &from(windows(), r"C:\Users\ana\Work"),
            F::Relative,
            &[
                (r"C:\Users\ana\Work\100%.txt", Some("100%.txt")),
                (r"c:\users\ANA\work\x", Some("x")),
                (r"C:\Users\ana\Fotos\ñ.jpg", Some(r"..\Fotos\ñ.jpg")),
                (r"\\?\C:\Users\ana\Work\x\y", Some(r"x\y")),
                (r"D:\Users\ana\Work\x", None),
                (r"\\nas\Media\x", None),
            ],
        );
        check(
            &from(windows(), r"\\?\UNC\nas\Media\Music"),
            F::Relative,
            &[
                (r"\\NAS\media\Films\a.mkv", Some(r"..\Films\a.mkv")),
                (r"\\nas\Backup\a", None),
            ],
        );
    }

    #[test]
    fn inside_the_base_folder() {
        let around = from(unix(), "/home/ana");
        assert!(around.is_inside_base(Path::new("/home/ana/a/b")));
        assert!(around.is_inside_base(Path::new("/home/ana/..hidden")));
        for outside in ["/home/ana", "/home", "/home/anabel"] {
            assert!(!around.is_inside_base(Path::new(outside)), "{outside}");
        }
    }

    #[test]
    fn uris_are_percent_encoded() {
        check(
            &unix(),
            F::Uri,
            &[
                ("/home/ana/a.txt", Some("file:///home/ana/a.txt")),
                (
                    "/tmp/it's 100% #1?.txt",
                    Some("file:///tmp/it%27s%20100%25%20%231%3F.txt"),
                ),
                ("/tmp/ñ写", Some("file:///tmp/%C3%B1%E5%86%99")),
                (r"/tmp/a\b", Some("file:///tmp/a%5Cb")),
                ("/", Some("file:///")),
            ],
        );
        check(
            &windows(),
            F::Uri,
            &[
                (
                    r"C:\Mis fotos\ñ.jpg",
                    Some("file:///C:/Mis%20fotos/%C3%B1.jpg"),
                ),
                (r"\\?\c:\100%", Some("file:///C:/100%25")),
                (r"C:\", Some("file:///C:/")),
                (r"\\nas\C$\a b", Some("file://nas/C%24/a%20b")),
                (r"\\?\UNC\nas\Media\a", Some("file://nas/Media/a")),
                (r"\\wsl$\Arch\home", Some("file://wsl.localhost/Arch/home")),
                // No URI can name these.
                (r"\\dav@SSL\DavWWWRoot\a", None),
                (r"\\?\Volume{0f1c}\a", None),
            ],
        );
    }

    #[test]
    fn network_paths_of_mapped_drives() {
        check(
            &windows(),
            F::Network,
            &[
                (r"N:\Films\a b.mkv", Some(r"\\nas\Media\Films\a b.mkv")),
                (r"n:\", Some(r"\\nas\Media")),
                (r"\\?\N:\Música", Some(r"\\nas\Media\Música")),
                (r"C:\Users", None),
                (r"X:\unknown", None),
                // It is one already.
                (r"\\nas\Media\a", None),
            ],
        );
        check(&unix(), F::Network, &[("/mnt/nas/a", None)]);
    }

    #[test]
    fn wsl_paths_in_both_directions() {
        check(
            &windows(),
            F::Wsl,
            &[
                (
                    r"C:\Users\ana\it's 100%.txt",
                    Some("/mnt/c/Users/ana/it's 100%.txt"),
                ),
                (r"\\?\C:\写真", Some("/mnt/c/写真")),
                (r"C:\", Some("/mnt/c")),
                (r"\\wsl.localhost\Arch\home\ana\a b", Some("/home/ana/a b")),
                (r"\\WSL$\Arch\etc", Some("/etc")),
                (r"\\?\UNC\wsl.localhost\Arch\mnt\c\x", Some("/mnt/c/x")),
                (r"\\wsl.localhost\Arch", Some("/")),
                (r"W:\home\ana", Some("/home/ana")),
                // WSL does not mount these by itself.
                (r"E:\a", None),
                (r"N:\a", None),
                (r"X:\a", None),
                (r"\\nas\Media\a", None),
            ],
        );
        let without = Surroundings {
            wsl: false,
            ..windows()
        };
        check(
            &without,
            F::Wsl,
            &[(r"C:\a", None), (r"\\wsl.localhost\Arch\etc", Some("/etc"))],
        );
        check(&unix(), F::Wsl, &[("/mnt/c/a", None)]);
    }

    fn offered(around: &Surroundings, sources: &[Source]) -> Vec<F> {
        around
            .available(sources)
            .into_iter()
            .map(|(format, _)| format)
            .collect()
    }

    #[test]
    fn only_what_fits_every_item_is_offered() {
        let around = from(unix(), "/home/ana");
        let sources = [file("/home/ana/a.txt"), dir("/home/ana/b"), file("/srv/c")];
        assert_eq!(
            around.available(&sources),
            [
                (F::Name, "a.txt".to_owned()),
                (F::Stem, "a".to_owned()),
                (F::Quoted, "'/home/ana/a.txt'".to_owned()),
                (F::Relative, "a.txt".to_owned()),
                (F::Uri, "file:///home/ana/a.txt".to_owned()),
            ]
        );
        assert_eq!(
            around.write_all(F::Relative, &sources).as_deref(),
            Some("a.txt\nb\n../../srv/c")
        );
        assert_eq!(
            offered(&unix(), &[dir("/srv/v1.2")]),
            [F::Name, F::Quoted, F::Uri]
        );
        assert_eq!(offered(&unix(), &[dir("/")]), [F::Quoted, F::Uri]);
        assert!(offered(&unix(), &[]).is_empty());
        assert_eq!(unix().write_all(F::Name, &[]), None);
    }

    /// The path rules of the standard library, which group the items, need Windows.
    #[cfg(windows)]
    #[test]
    fn items_on_another_drive_take_formats_away() {
        let around = windows();
        assert_eq!(
            offered(&around, &[file(r"C:\a"), file(r"C:\b")]),
            [F::Name, F::Quoted, F::Uri, F::Wsl]
        );
        assert_eq!(
            offered(&around, &[file(r"N:\a")]),
            [F::Name, F::Quoted, F::Uri, F::Network]
        );
        assert_eq!(
            offered(&around, &[file(r"C:\a"), file(r"N:\b")]),
            [F::Name, F::Quoted, F::Uri]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_text_only_has_a_uri() {
        use std::os::unix::ffi::OsStrExt as _;
        let odd = Source {
            path: Path::new(std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9")).to_path_buf(),
            is_dir: false,
        };
        assert_eq!(
            unix().available(std::slice::from_ref(&odd)),
            [(F::Uri, "file:///tmp/caf%E9".to_owned())]
        );
        assert_eq!(offered(&unix(), &[file("/tmp/a.b"), odd]), [F::Uri]);
    }

    #[test]
    fn drives_come_from_the_volume_list() {
        let mut volumes = crate::mounts::network::windows_locations(
            vec![r"N:\".to_owned(), r"O:\".to_owned()],
            vec![
                (Some("N:".to_owned()), r"\\nas\Media".to_owned()),
                (None, r"\\nas\Backup".to_owned()),
            ],
        );
        let disk = |root: &str, removable| Volume {
            id: root.to_owned(),
            label: root.to_owned(),
            mount_point: root.into(),
            fs_type: None,
            total_bytes: None,
            free_bytes: None,
            removable,
            uuid: None,
            source: None,
            health: None,
        };
        volumes.extend([disk(r"C:\", false), disk(r"E:\", true), disk("/", false)]);
        let drive = |letter, share: Option<&str>, fixed| Drive {
            letter,
            share: share.map(str::to_owned),
            fixed,
        };
        assert_eq!(
            drives(&volumes),
            [
                drive('N', Some(r"\\nas\Media"), false),
                drive('O', None, false),
                drive('C', None, true),
                drive('E', None, false),
            ]
        );
    }
}
