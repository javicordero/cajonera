//! Colours for code, configuration files and logs in the preview.
//!
//! The lexers are compiled code: nothing is loaded or kept until a file is coloured, which
//! happens on the preview's own thread. A line too long to be code and a file a lexer gives up
//! on stay in one colour.

use cajonera_core::CancelToken;
use rune_highlights::{HighlightSession, Lang, StepBudget, Token};
use std::path::Path;

/// What a run of text is, as far as its colour goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Comment,
    Keyword,
    /// Also what a patch adds.
    Text,
    /// Numbers and constants, and warnings in a log.
    Number,
    /// Functions, properties, attributes and tags.
    Name,
    Type,
    /// Errors in a log and what a patch removes.
    Bad,
}

/// Bytes `start..end` of the text drawn in `ink`. In order and never overlapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub start: u32,
    pub end: u32,
    pub ink: Ink,
}

/// How a file is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Code(Lang),
    Log,
}

impl Language {
    /// The language of a file by its name, or by its first line when the name says nothing.
    /// `None` for prose and for what is not known.
    pub fn of(path: &Path, text: &str) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        let lexer = |name: &str| {
            Lang::from_name(name)
                .filter(|lang| *lang != Lang::PLAIN)
                .map(Self::Code)
        };
        match name.as_str() {
            "dockerfile" | "containerfile" => return lexer("dockerfile"),
            "makefile" | "gnumakefile" => return lexer("make"),
            "cmakelists.txt" => return lexer("cmake"),
            "cargo.lock" | "poetry.lock" | "uv.lock" => return lexer("toml"),
            "pkgbuild" | "apkbuild" | ".bashrc" | ".bash_profile" | ".bash_aliases"
            | ".profile" | ".zshrc" | ".zprofile" | ".zshenv" | ".xinitrc" | ".xprofile" => {
                return lexer("bash");
            }
            ".gitconfig" | ".gitmodules" | ".editorconfig" | ".npmrc" => return lexer("ini"),
            _ => {}
        }
        if name.starts_with(".env") {
            return lexer("dotenv");
        }
        match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("log") => Some(Self::Log),
            Some(
                "conf" | "cfg" | "cnf" | "inf" | "iss" | "reg" | "url" | "theme" | "service"
                | "socket" | "timer" | "mount" | "target" | "desktop" | "directory",
            ) => lexer("ini"),
            Some(
                "csproj" | "fsproj" | "vbproj" | "vcxproj" | "props" | "targets" | "plist" | "resx"
                | "xaml" | "qrc" | "ui" | "config" | "manifest" | "kml" | "gpx" | "rss" | "atom",
            ) => lexer("xml"),
            Some("ndjson") => lexer("jsonl"),
            Some("geojson" | "har" | "ipynb" | "webmanifest") => lexer("json"),
            Some("pyw" | "pyi") => lexer("python"),
            // A delimited file as text keeps one colour.
            Some("csv" | "tsv" | "tab" | "txt" | "text") => None,
            Some(ext) => lexer(ext).or_else(|| Self::of_first_line(text)),
            None => Self::of_first_line(text),
        }
    }

    fn of_first_line(text: &str) -> Option<Self> {
        let line = text.lines().next()?;
        if line.starts_with("<?xml") {
            return Lang::from_name("xml").map(Self::Code);
        }
        let mut words = line.strip_prefix("#!")?.split_whitespace();
        let mut program = words.next()?.rsplit('/').next()?;
        if program == "env" {
            program = words.find(|word| !word.starts_with('-'))?;
        }
        let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        let name = if program == "node" { "js" } else { program };
        Lang::from_name(name)
            .filter(|lang| *lang != Lang::PLAIN)
            .map(Self::Code)
    }

    /// The runs of `text` that are not in the plain colour. Empty once cancelled.
    pub fn marks(self, text: &str, cancel: &CancelToken) -> Vec<Mark> {
        match self {
            Self::Code(lang) => code_marks(lang, text, cancel),
            Self::Log => log_marks(text),
        }
    }
}

fn code_marks(lang: Lang, text: &str, cancel: &CancelToken) -> Vec<Mark> {
    let mut session = HighlightSession::new(lang, text);
    while session.is_pending() {
        if cancel.is_cancelled() {
            return Vec::new();
        }
        let all = 0..session.line_count();
        let step = session.step(all, StepBudget::DEFAULT);
        if step.lines_processed == 0 && step.bytes_processed == 0 {
            break;
        }
    }
    let inks: Vec<Option<Ink>> = Token::all().map(|token| ink_of(token.name())).collect();
    let mut marks: Vec<Mark> = Vec::new();
    for (range, token) in session.doc_tokens_in_lines(0..session.line_count()) {
        let Some(ink) = inks[token.index()] else {
            continue;
        };
        // The view cuts the text at these places.
        if text.get(range.clone()).is_none() {
            return Vec::new();
        }
        let (start, end) = (range.start as u32, range.end as u32);
        match marks.last_mut() {
            Some(last) if last.end == start && last.ink == ink => last.end = end,
            _ => marks.push(Mark { start, end, ink }),
        }
    }
    marks.shrink_to_fit();
    marks
}

/// The colour of a token by its capture name, or `None` for the plain one.
fn ink_of(token: &str) -> Option<Ink> {
    let family = token.split('.').next().unwrap_or(token);
    Some(match family {
        "comment" => Ink::Comment,
        "keyword" | "preproc" | "title" => Ink::Keyword,
        "string" | "link_text" | "link_uri" => Ink::Text,
        "number" | "boolean" | "constant" => Ink::Number,
        "attribute" | "function" | "label" | "property" | "selector" | "tag" => Ink::Name,
        "constructor" | "enum" | "namespace" | "type" => Ink::Type,
        "diff" if token == "diff.plus" => Ink::Text,
        "diff" => Ink::Bad,
        "text" if token == "text.literal" => Ink::Text,
        _ => return None,
    })
}

/// The date that starts each line of a log, and the first word that says how serious it is.
fn log_marks(text: &str) -> Vec<Mark> {
    /// The level comes early; what follows is the message.
    const HEAD: usize = 160;
    let mut marks = Vec::new();
    let mut next = 0;
    for line in text.split_inclusive('\n') {
        let start = next;
        next += line.len();
        let head = line.as_bytes();
        let head = &head[..head.len().min(HEAD)];
        let mut mark = |from: usize, to: usize, ink| {
            marks.push(Mark {
                start: (start + from) as u32,
                end: (start + to) as u32,
                ink,
            });
        };
        let mut at = 0;
        if matches!(head, [b'0'..=b'9', ..] | [b'[', b'0'..=b'9', ..]) {
            let date = |b: &u8| b.is_ascii_digit() || b" -:.,/+[]TZ".contains(b);
            let length = head.iter().take_while(|b| date(b)).count();
            // `at` stays inside the brackets of a level that follows.
            at = head[..length]
                .iter()
                .rposition(|b| b.is_ascii_digit() || matches!(b, b'Z' | b']'))
                .map_or(0, |last| last + 1);
            mark(0, at, Ink::Comment);
        }
        while at < head.len() {
            if !head[at].is_ascii_alphabetic() {
                at += 1;
                continue;
            }
            let word = &head[at..];
            let length = word.iter().take_while(|b| b.is_ascii_alphabetic()).count();
            let word = &word[..length];
            let before = at.checked_sub(1).map(|i| head[i]);
            let marked = word.iter().all(u8::is_ascii_uppercase)
                || matches!(before, Some(b'[' | b'=' | b'<' | b'(' | b'"'));
            let ink = match word.to_ascii_lowercase().as_slice() {
                _ if !marked => None,
                b"error" | b"err" | b"fatal" | b"panic" | b"critical" | b"crit" | b"alert"
                | b"emerg" | b"severe" => Some(Ink::Bad),
                b"warning" | b"warn" => Some(Ink::Number),
                b"info" | b"notice" => Some(Ink::Name),
                b"debug" | b"trace" | b"verbose" => Some(Ink::Comment),
                _ => None,
            };
            if let Some(ink) = ink {
                mark(at, at + length, ink);
                break;
            }
            at += length;
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn<'a>(name: &str, text: &'a str) -> Vec<(&'a str, Ink)> {
        let language = Language::of(Path::new(name), text).unwrap_or_else(|| panic!("{name}"));
        language
            .marks(text, &CancelToken::default())
            .into_iter()
            .map(|mark| (&text[mark.start as usize..mark.end as usize], mark.ink))
            .collect()
    }

    #[test]
    fn common_languages_are_coloured() {
        for (name, text, run, ink) in [
            ("a.rs", "let ñ = \"é\"; // sí", "// sí", Ink::Comment),
            ("a.py", "def f():\n  return 1", "def", Ink::Keyword),
            ("a.ts", "const a: string = 'x'", "'x'", Ink::Text),
            ("a.c", "int main() { return 42; }", "42", Ink::Number),
            ("a.sh", "# note\necho hi", "# note", Ink::Comment),
            ("a.ps1", "# note\nGet-Item", "# note", Ink::Comment),
            ("a.toml", "[a]\nb = true # c", "# c", Ink::Comment),
            ("a.yaml", "a: 1 # c", "# c", Ink::Comment),
            ("a.html", "<!-- c --><p>x</p>", "<!-- c -->", Ink::Comment),
            ("a.css", "/* c */ a { color: red }", "/* c */", Ink::Comment),
            ("a.sql", "select 1 -- c", "-- c", Ink::Comment),
            ("a.json", "{\"a\": \"b\"}", "\"b\"", Ink::Text),
            ("a.conf", "; note\na=1", "; note", Ink::Comment),
            ("a.service", "[Unit]\n# note", "# note", Ink::Comment),
            ("a.csproj", "<!-- c --><a/>", "<!-- c -->", Ink::Comment),
            ("Dockerfile", "# note\nFROM a", "# note", Ink::Comment),
            ("Makefile", "# note\nall:", "# note", Ink::Comment),
            (".bashrc", "# note", "# note", Ink::Comment),
            (
                "run",
                "#!/usr/bin/env python3\n# note",
                "# note",
                Ink::Comment,
            ),
        ] {
            let runs = drawn(name, text);
            let found = |(shown, of): &(&str, Ink)| shown.trim() == run && *of == ink;
            assert!(runs.iter().any(found), "{name}: {runs:?}");
        }
    }

    #[test]
    fn prose_and_unknown_files_keep_one_colour() {
        for name in ["a.txt", "README", "a.csv", "a.xyzzy", "notes"] {
            assert_eq!(Language::of(Path::new(name), "a, b"), None, "{name}");
        }
    }

    #[test]
    fn logs_show_their_dates_and_levels() {
        let text = "2026-12-31T04:15:00.120Z  WARN disk: 3 ERROR pages\n\
                    [12:01:02] [error] no route\n\
                    level=info ready\n\
                    an error in prose\n";
        assert_eq!(
            drawn("a.log", text),
            [
                ("2026-12-31T04:15:00.120Z", Ink::Comment),
                ("WARN", Ink::Number),
                ("[12:01:02]", Ink::Comment),
                ("error", Ink::Bad),
                ("info", Ink::Name),
            ]
        );
    }

    #[test]
    fn hostile_text_ends_soon_and_in_order() {
        let budget = std::time::Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 2 });
        let started = std::time::Instant::now();
        let size = cajonera_core::preview::MAX_SHOWN_TEXT_BYTES;
        for (name, piece) in [
            ("a.json", "["),
            ("a.rs", "/*"),
            ("a.js", "`${"),
            ("a.html", "<a "),
            ("a.py", "'"),
            ("a.md", "*_"),
            ("a.log", "[1"),
            ("a.cpp", "R\"("),
            ("a.yaml", "- "),
        ] {
            let text = piece.repeat(size / piece.len());
            let language = Language::of(Path::new(name), &text).unwrap();
            let marks = language.marks(&text, &CancelToken::default());
            assert!(
                marks.windows(2).all(|two| two[0].end <= two[1].start),
                "{name}"
            );
        }
        assert!(started.elapsed() < budget, "{:?}", started.elapsed());
    }

    #[test]
    fn a_cancelled_file_is_not_coloured() {
        let cancel = CancelToken::default();
        cancel.cancel();
        let code = Language::of(Path::new("a.rs"), "").unwrap();
        assert!(code.marks("fn main() {}", &cancel).is_empty());
    }
}
