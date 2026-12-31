//! JSON as a flat list of values in document order, for a tree that opens and closes.
//!
//! The reader keeps its own stack, so deep nesting cannot overflow the thread's, and each value
//! is a place in the text: numbers, repeated names and escapes are shown as they are written.

use std::sync::Arc;

use crate::ids::CancelToken;

use super::{PreviewError, SourceText};

/// Values kept for the tree; the file is still checked to its end.
pub const MAX_JSON_VALUES: usize = 100_000;
/// Nesting past this is shown as text.
const MAX_DEPTH: usize = 1024;

/// What a value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonKind {
    Object,
    Array,
    String,
    Number,
    /// `true`, `false` or `null`.
    Word,
}

/// What a value goes by in the object or array that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonLabel {
    Root,
    /// Where the name is in the text, quotes included.
    Name(u32, u32),
    /// Its place in an array.
    Index(u32),
}

/// One value of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonNode {
    pub kind: JsonKind,
    pub label: JsonLabel,
    pub depth: u16,
    /// Where it is in the text.
    pub start: u32,
    pub end: u32,
    /// Values directly inside.
    pub children: u32,
    /// The place in the list after everything inside.
    pub next: u32,
}

/// A valid JSON document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonTree {
    /// The text it was read from.
    pub source: SourceText,
    /// The root and what it holds, each value before those inside it.
    pub nodes: Arc<[JsonNode]>,
    /// Whether the document has more values than these.
    pub truncated: bool,
}

/// Where the text stops being JSON, both counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub line: usize,
    /// In characters.
    pub column: usize,
}

/// What reading a file as JSON gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonOutcome {
    Tree(JsonTree),
    Invalid(JsonError),
    /// Too deep for a tree.
    TooDeep,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Option<()> {
        (self.peek() == Some(byte)).then(|| self.at += 1)
    }

    fn string(&mut self) -> Option<()> {
        self.eat(b'"')?;
        loop {
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    return Some(());
                }
                b'\\' => {
                    self.at += 1;
                    match self.peek()? {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => self.at += 1,
                        b'u' => {
                            self.at += 1;
                            for _ in 0..4 {
                                self.peek().filter(u8::is_ascii_hexdigit)?;
                                self.at += 1;
                            }
                        }
                        _ => return None,
                    }
                }
                0..0x20 => return None,
                _ => self.at += 1,
            }
        }
    }

    fn digits(&mut self) -> Option<()> {
        self.peek().filter(u8::is_ascii_digit)?;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        Some(())
    }

    fn number(&mut self) -> Option<()> {
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.eat(b'0').is_none() {
            self.digits()?;
        }
        if self.eat(b'.').is_some() {
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        Some(())
    }

    fn word(&mut self, word: &[u8]) -> Option<()> {
        for byte in word {
            self.eat(*byte)?;
        }
        Some(())
    }

    /// A value with nothing inside.
    fn scalar(&mut self) -> Option<JsonKind> {
        let kind = match self.peek()? {
            b'"' => {
                self.string()?;
                JsonKind::String
            }
            b'-' | b'0'..=b'9' => {
                self.number()?;
                JsonKind::Number
            }
            b't' => {
                self.word(b"true")?;
                JsonKind::Word
            }
            b'f' => {
                self.word(b"false")?;
                JsonKind::Word
            }
            b'n' => {
                self.word(b"null")?;
                JsonKind::Word
            }
            _ => return None,
        };
        Some(kind)
    }
}

/// An object or array being read.
struct Open {
    object: bool,
    children: u32,
    /// Its place in the list, unless the list was already full.
    node: Option<usize>,
}

enum Stop {
    Invalid,
    TooDeep,
    Cancelled,
}

fn read(reader: &mut Reader, cancel: &CancelToken) -> Result<(Vec<JsonNode>, bool), Stop> {
    use Stop::Invalid;
    let mut nodes: Vec<JsonNode> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut truncated = false;
    let mut count = 0_usize;
    loop {
        count += 1;
        if count.is_multiple_of(4096) && cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        reader.space();
        let mut label = JsonLabel::Root;
        if let Some(parent) = stack.last_mut() {
            label = JsonLabel::Index(parent.children);
            if parent.object {
                let start = reader.at as u32;
                reader.string().ok_or(Invalid)?;
                label = JsonLabel::Name(start, reader.at as u32);
                reader.space();
                reader.eat(b':').ok_or(Invalid)?;
                reader.space();
            }
            parent.children += 1;
        }
        let start = reader.at as u32;
        let open = match reader.peek() {
            Some(b'{') => Some(JsonKind::Object),
            Some(b'[') => Some(JsonKind::Array),
            _ => None,
        };
        let kind = match open {
            Some(kind) => {
                reader.at += 1;
                kind
            }
            None => reader.scalar().ok_or(Invalid)?,
        };
        let node = (nodes.len() < MAX_JSON_VALUES).then_some(nodes.len());
        truncated |= node.is_none();
        if let Some(at) = node {
            nodes.push(JsonNode {
                kind,
                label,
                depth: stack.len() as u16,
                start,
                end: reader.at as u32,
                children: 0,
                next: at as u32 + 1,
            });
        }
        if open.is_some() {
            if stack.len() == MAX_DEPTH {
                return Err(Stop::TooDeep);
            }
            let object = kind == JsonKind::Object;
            stack.push(Open {
                object,
                children: 0,
                node,
            });
            reader.space();
            if reader.peek() != Some(if object { b'}' } else { b']' }) {
                continue;
            }
        }
        // After a value: what it closes, up to the comma before the next one.
        loop {
            reader.space();
            let Some(parent) = stack.last() else {
                return match reader.peek() {
                    None => Ok((nodes, truncated)),
                    Some(_) => Err(Invalid),
                };
            };
            match reader.peek() {
                Some(b',') if parent.children > 0 => {
                    reader.at += 1;
                    break;
                }
                Some(byte) if byte == if parent.object { b'}' } else { b']' } => {
                    reader.at += 1;
                    if let Some(at) = parent.node {
                        nodes[at].end = reader.at as u32;
                        nodes[at].children = parent.children;
                        nodes[at].next = nodes.len() as u32;
                    }
                    stack.pop();
                }
                _ => return Err(Invalid),
            }
        }
    }
}

/// Reads a whole file as JSON; a cut one is never valid.
pub fn parse_json(source: &SourceText, cancel: &CancelToken) -> Result<JsonOutcome, PreviewError> {
    let mut reader = Reader {
        bytes: source.text.as_bytes(),
        at: 0,
    };
    Ok(match read(&mut reader, cancel) {
        Ok((nodes, truncated)) => JsonOutcome::Tree(JsonTree {
            source: source.clone(),
            nodes: nodes.into(),
            truncated,
        }),
        Err(Stop::TooDeep) => JsonOutcome::TooDeep,
        Err(Stop::Cancelled) => return Err(PreviewError::Cancelled),
        Err(Stop::Invalid) => {
            let before = &source.text[..source.text.floor_char_boundary(reader.at)];
            let line = before.rfind('\n').map_or(0, |at| at + 1);
            JsonOutcome::Invalid(JsonError {
                line: before.matches('\n').count() + 1,
                column: before[line..].chars().count() + 1,
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> JsonOutcome {
        let source = SourceText {
            text: text.into(),
            truncated: false,
        };
        parse_json(&source, &CancelToken::default()).unwrap()
    }

    fn tree(text: &str) -> JsonTree {
        match parse(text) {
            JsonOutcome::Tree(tree) => tree,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn keeps_order_names_and_what_each_value_holds() {
        let text = r#"{"b": [1, {"x": null}, []], "a": "é\"", "b": -1.5e3}"#;
        let tree = tree(text);
        let drawn: Vec<_> = tree
            .nodes
            .iter()
            .map(|node| {
                let label = match node.label {
                    JsonLabel::Root => String::new(),
                    JsonLabel::Name(start, end) => text[start as usize..end as usize].to_owned(),
                    JsonLabel::Index(at) => at.to_string(),
                };
                let value = &text[node.start as usize..node.end as usize];
                (label, value, node.depth, node.children, node.next)
            })
            .collect();
        let expected = [
            ("", text, 0, 3, 8),
            ("\"b\"", r#"[1, {"x": null}, []]"#, 1, 3, 6),
            ("0", "1", 2, 0, 3),
            ("1", r#"{"x": null}"#, 2, 1, 5),
            ("\"x\"", "null", 3, 0, 5),
            ("2", "[]", 2, 0, 6),
            ("\"a\"", r#""é\"""#, 1, 0, 7),
            ("\"b\"", "-1.5e3", 1, 0, 8),
        ]
        .map(|(label, value, depth, children, next)| {
            (label.to_owned(), value, depth, children, next)
        });
        assert_eq!(drawn, expected);
    }

    #[test]
    fn says_where_it_stops_being_json() {
        for (text, line, column) in [
            ("{\n  \"a\": 1,\n}", 3, 1),
            ("{\"ñ\": tru}", 1, 10),
            ("[1, 2", 1, 6),
            ("{\"a\" 1}", 1, 6),
            ("// note\n{}", 1, 1),
            ("{} {}", 1, 4),
            ("[1,,2]", 1, 4),
            ("[,1]", 1, 2),
            ("\"a\nb\"", 1, 3),
            ("  ", 1, 3),
            ("[01]", 1, 3),
            ("[1}", 1, 3),
        ] {
            assert_eq!(
                parse(text),
                JsonOutcome::Invalid(JsonError { line, column }),
                "{text:?}"
            );
        }
    }

    #[test]
    fn hostile_nesting_and_sizes_stay_within_the_limits() {
        assert_eq!(parse(&"[".repeat(2_000_000)), JsonOutcome::TooDeep);
        assert_eq!(parse(&"{\"a\":".repeat(500_000)), JsonOutcome::TooDeep);
        let nested = "[".repeat(1000) + &"]".repeat(1000);
        assert_eq!(tree(&nested).nodes.len(), 1000);

        let many = format!("[{}0]", "0,".repeat(MAX_JSON_VALUES * 2));
        let cut = tree(&many);
        assert!(cut.truncated);
        assert_eq!(cut.nodes.len(), MAX_JSON_VALUES);
        assert_eq!(cut.nodes[0].children as usize, MAX_JSON_VALUES * 2 + 1);
        assert_eq!(cut.nodes[0].next as usize, MAX_JSON_VALUES);
        // What comes after the kept values is still checked.
        assert!(matches!(
            parse(&many.replace("0]", "x]")),
            JsonOutcome::Invalid(_)
        ));

        let cancel = CancelToken::default();
        cancel.cancel();
        let source = SourceText {
            text: many.into(),
            truncated: false,
        };
        assert_eq!(parse_json(&source, &cancel), Err(PreviewError::Cancelled));
    }

    proptest::proptest! {
        #[test]
        fn agrees_with_serde_on_what_is_valid(
            text in r#"[\[\]{}:, \n"\\untrefals0-3.eE+-]{0,14}"#,
        ) {
            let valid = serde_json::from_str::<serde::de::IgnoredAny>(&text).is_ok();
            proptest::prop_assert_eq!(matches!(parse(&text), JsonOutcome::Tree(_)), valid, "{}", text);
        }

        #[test]
        fn reads_what_serde_writes(names in proptest::collection::vec("\\PC{0,6}", 0..6), n: f64) {
            let value = serde_json::json!({ "names": names, "n": [n, { "deep": [names] }] });
            for text in [value.to_string(), serde_json::to_string_pretty(&value).unwrap()] {
                proptest::prop_assert!(matches!(parse(&text), JsonOutcome::Tree(_)));
            }
        }
    }
}
