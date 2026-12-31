//! Tables out of delimited text (CSV, TSV and their variants), for the preview.
//!
//! The cells are places in the text rather than copies of it, and there are limits on how much
//! text is read and how many cells are kept.

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use crate::ids::CancelToken;

use super::{PreviewError, SourceText};

/// Most of a data file (a table or JSON) read for its preview.
pub const MAX_DATA_BYTES: usize = 4 * 1024 * 1024;
/// Columns a table view has room for; [`Table::columns`] counts them all.
pub const MAX_SHOWN_COLUMNS: usize = 100;
const MAX_CELLS: usize = 400_000;
/// Text and records looked at to find the delimiter.
const SAMPLE_BYTES: usize = 64 * 1024;
const SAMPLE_RECORDS: usize = 200;
const DELIMITERS: [u8; 4] = *b",;\t|";

/// Rows and columns of a delimited file. The first record is the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// The text it was read from.
    pub source: SourceText,
    pub delimiter: char,
    /// Cells of the longest record.
    pub columns: usize,
    /// Characters of the widest cell in each shown column, going by the first records.
    pub widths: Vec<usize>,
    /// Whether the file has more rows than these.
    pub truncated: bool,
    quoted: bool,
    /// Where each cell starts and ends in the text, quotes included.
    cells: Arc<[(u32, u32)]>,
    /// The first cell of each record, and then the end of the last one.
    records: Arc<[u32]>,
}

impl Table {
    /// How many rows there are under the header.
    pub fn rows(&self) -> usize {
        self.records.len().saturating_sub(2)
    }

    /// The text of a cell; row 0 is the header. Short records have no cells at their end.
    pub fn cell(&self, row: usize, column: usize) -> Option<Cow<'_, str>> {
        let (first, end) = (*self.records.get(row)?, *self.records.get(row + 1)?);
        let at = (first as usize).checked_add(column)?;
        if at >= end as usize {
            return None;
        }
        let (start, end) = self.cells[at];
        let raw = &self.source.text[start as usize..end as usize];
        Some(if self.quoted {
            unquote(raw)
        } else {
            raw.into()
        })
    }
}

fn unquote(raw: &str) -> Cow<'_, str> {
    let Some(inner) = raw.strip_prefix('"') else {
        return raw.into();
    };
    let inner = inner.strip_suffix('"').unwrap_or(inner);
    if inner.contains("\"\"") {
        inner.replace("\"\"", "\"").into()
    } else {
        inner.into()
    }
}

struct Records {
    cells: Vec<(u32, u32)>,
    /// First cell of each record.
    starts: Vec<u32>,
    /// The limits stopped it before the end of the text.
    capped: bool,
    /// The text ends inside quotes.
    open: bool,
}

/// Splits `text` from byte `from` on. Blank lines are not records.
fn split(
    text: &str,
    from: usize,
    delimiter: u8,
    quoted: bool,
    max_records: usize,
    cancel: &CancelToken,
) -> Result<Records, PreviewError> {
    let bytes = text.as_bytes();
    let mut out = Records {
        cells: Vec::new(),
        starts: Vec::new(),
        capped: false,
        open: false,
    };
    let mut at = from;
    while at < bytes.len() {
        if out.starts.len().is_multiple_of(1024) && cancel.is_cancelled() {
            return Err(PreviewError::Cancelled);
        }
        if out.starts.len() == max_records {
            out.capped = true;
            break;
        }
        let first = out.cells.len();
        loop {
            let start = at;
            if quoted && bytes.get(at) == Some(&b'"') {
                at += 1;
                loop {
                    match bytes[at..].iter().position(|b| *b == b'"') {
                        // A doubled quote is one of the text.
                        Some(n) if bytes.get(at + n + 1) == Some(&b'"') => at += n + 2,
                        Some(n) => {
                            at += n + 1;
                            break;
                        }
                        None => {
                            at = bytes.len();
                            out.open = true;
                            break;
                        }
                    }
                }
            }
            while bytes
                .get(at)
                .is_some_and(|b| *b != delimiter && !matches!(b, b'\n' | b'\r'))
            {
                at += 1;
            }
            if out.cells.len() == MAX_CELLS {
                out.cells.truncate(first);
                out.capped = true;
                return Ok(out);
            }
            out.cells.push((start as u32, at as u32));
            match bytes.get(at) {
                Some(b) if *b == delimiter => at += 1,
                Some(b'\r') if bytes.get(at + 1) == Some(&b'\n') => {
                    at += 2;
                    break;
                }
                Some(_) => {
                    at += 1;
                    break;
                }
                None => break,
            }
        }
        if matches!(out.cells[first..], [(start, end)] if start == end) {
            out.cells.truncate(first);
        } else {
            out.starts.push(first as u32);
        }
    }
    Ok(out)
}

/// How well `delimiter` explains the sample: the share of records with the usual number of
/// cells, and that number. `None` when it does not make a table.
fn fit(sample: &Records) -> Option<(f32, usize)> {
    let ends = sample.starts.iter().skip(1).copied();
    let ends = ends.chain([sample.cells.len() as u32]);
    let sizes: Vec<usize> = sample
        .starts
        .iter()
        .zip(ends)
        .map(|(start, end)| (end - start) as usize)
        .collect();
    let mut sorted = sizes.clone();
    sorted.sort_unstable();
    let usual = sorted
        .chunk_by(|a, b| a == b)
        .max_by_key(|run| run.len())
        .map(|run| (run.len(), run[0]))?;
    let share = usual.0 as f32 / sizes.len() as f32;
    (sizes[0] > 1 && usual.1 > 1 && share > 0.5).then_some((share, usual.1))
}

/// The delimiter that gives the most regular records, if any does.
fn detect(
    text: &str,
    from: usize,
    preferred: Option<u8>,
    quoted: bool,
    cancel: &CancelToken,
) -> Result<Option<u8>, PreviewError> {
    let end = text.floor_char_boundary(from + SAMPLE_BYTES);
    // A record cut by the end of the sample would look irregular.
    let end = if end < text.len() {
        text[from..end].rfind('\n').map_or(end, |n| from + n)
    } else {
        end
    };
    let mut best: Option<(u8, (f32, usize))> = None;
    for delimiter in DELIMITERS {
        let sample = split(
            &text[..end],
            from,
            delimiter,
            quoted,
            SAMPLE_RECORDS,
            cancel,
        )?;
        let Some(fit) = fit(&sample) else {
            continue;
        };
        if preferred == Some(delimiter) {
            return Ok(Some(delimiter));
        }
        if best.is_none_or(|(_, other)| fit > other) {
            best = Some((delimiter, fit));
        }
    }
    Ok(best.map(|(delimiter, _)| delimiter))
}

/// Reads `source` as a table. `None` when it does not look like one.
pub fn parse_table(
    source: &SourceText,
    path: &Path,
    cancel: &CancelToken,
) -> Result<Option<Table>, PreviewError> {
    let text = &*source.text;
    let mut from = 0;
    let mut preferred = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tsv") || ext.eq_ignore_ascii_case("tab"))
        .then_some(b'\t');
    // Some spreadsheets name the delimiter in a line of its own.
    if let [b's' | b'S', b'e' | b'E', b'p' | b'P', b'=', mark, rest @ ..] = text.as_bytes()
        && mark.is_ascii()
        && matches!(rest, [b'\n', ..] | [b'\r', b'\n', ..])
    {
        preferred = Some(*mark).filter(|mark| DELIMITERS.contains(mark));
        from = 5 + rest.iter().position(|b| *b == b'\n').unwrap_or(0) + 1;
    }
    // A quote nobody closes is part of the text, not the start of a cell that never ends.
    for quoted in [true, false] {
        let Some(delimiter) = detect(text, from, preferred, quoted, cancel)? else {
            continue;
        };
        let mut records = split(text, from, delimiter, quoted, usize::MAX, cancel)?;
        if records.open && !source.truncated {
            continue;
        }
        // The last record of a cut file is cut too.
        if source.truncated
            && !records.capped
            && records.starts.len() > 1
            && let Some(last) = records.starts.pop()
        {
            records.cells.truncate(last as usize);
        }
        if records.starts.is_empty() {
            return Ok(None);
        }
        let truncated = source.truncated || records.capped;
        records.starts.push(records.cells.len() as u32);
        let columns = records
            .starts
            .windows(2)
            .map(|ends| (ends[1] - ends[0]) as usize)
            .max()
            .unwrap_or(0);
        let mut table = Table {
            source: source.clone(),
            delimiter: char::from(delimiter),
            columns,
            widths: vec![0; columns.min(MAX_SHOWN_COLUMNS)],
            truncated,
            quoted,
            cells: records.cells.into(),
            records: records.starts.into(),
        };
        let mut widths = std::mem::take(&mut table.widths);
        for row in 0..=table.rows().min(SAMPLE_RECORDS) {
            for (column, width) in widths.iter_mut().enumerate() {
                let Some(cell) = table.cell(row, column) else {
                    break;
                };
                *width = (*width).max(cell.chars().take(200).map(cells_of).sum());
            }
        }
        table.widths = widths;
        return Ok(Some(table));
    }
    Ok(None)
}

/// Places a character takes in a monospaced line.
fn cells_of(ch: char) -> usize {
    if ch as u32 >= 0x2e80 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_of(text: &str, name: &str) -> Option<Table> {
        let source = SourceText {
            text: text.into(),
            truncated: false,
        };
        parse_table(&source, Path::new(name), &CancelToken::default()).unwrap()
    }

    fn row(table: &Table, row: usize) -> Vec<String> {
        (0..table.columns)
            .map_while(|column| table.cell(row, column).map(Cow::into_owned))
            .collect()
    }

    #[test]
    fn quotes_line_breaks_and_short_records() {
        let table = table_of(
            "name,note,n\r\n\"Díaz, Ana\",\"says \"\"hi\"\"\nand leaves\",1\r\n\r\nLuis,x\nEva,,3",
            "a.csv",
        )
        .unwrap();
        assert_eq!((table.rows(), table.columns), (3, 3));
        assert_eq!(row(&table, 0), ["name", "note", "n"]);
        assert_eq!(
            row(&table, 1),
            ["Díaz, Ana", "says \"hi\"\nand leaves", "1"]
        );
        assert_eq!(row(&table, 2), ["Luis", "x"]);
        assert_eq!(row(&table, 3), ["Eva", "", "3"]);
        assert_eq!(table.cell(4, 0), None);
        assert_eq!(table.widths[0], 9);
        assert!(!table.truncated);
    }

    #[test]
    fn finds_the_delimiter() {
        for (text, name, delimiter, columns) in [
            ("a,b\n1,2\n3,4\n", "a.csv", ',', 2),
            // Decimal commas are as regular as the delimiter, except in the header.
            ("x;y;z\n1,5;2,5;3,5\n4,5;5,5;6,5\n", "a.csv", ';', 3),
            ("a\tb\n1,2\t3\n4,5\t6\n", "a.csv", '\t', 2),
            ("a|b|c\n1|2|3\n", "a.csv", '|', 3),
            ("a,b\tc,d\n1,2\t3,4\n", "a.tsv", '\t', 2),
            ("sep=;\r\na;b\r\n1;2\r\n", "a.csv", ';', 2),
        ] {
            let table = table_of(text, name).unwrap_or_else(|| panic!("{text:?}"));
            assert_eq!(
                (table.delimiter, table.columns),
                (delimiter, columns),
                "{text:?}"
            );
        }
        assert_eq!(
            row(&table_of("sep=;\na;b\n1;2\n", "a.csv").unwrap(), 0),
            ["a", "b"]
        );
    }

    #[test]
    fn what_is_not_a_table_is_left_as_text() {
        for text in [
            "just a sentence\nand another, with a comma\n",
            "one\ntwo\nthree\n",
            "\n\n\n",
            "a,b\n1\n2\n3\n4\n",
        ] {
            assert_eq!(table_of(text, "a.csv"), None, "{text:?}");
        }
    }

    #[test]
    fn a_quote_nobody_closes_is_text() {
        let table = table_of("item\tsize\n\"disk\t3\ntape\t5\"\n", "a.tsv").unwrap();
        assert_eq!(table.rows(), 2);
        assert_eq!(row(&table, 1), ["\"disk", "3"]);
    }

    #[test]
    fn a_cut_file_drops_its_last_row() {
        let source = SourceText {
            text: "a,b\n1,2\n3,".into(),
            truncated: true,
        };
        let table = parse_table(&source, Path::new("a.csv"), &CancelToken::default())
            .unwrap()
            .unwrap();
        assert_eq!(table.rows(), 1);
        assert!(table.truncated);
    }

    #[test]
    fn hostile_tables_stay_within_the_limits() {
        // A single record with millions of cells, and as many rows as fit.
        let wide = ",".repeat(MAX_CELLS * 3);
        assert_eq!(table_of(&wide, "a.csv"), None);
        let long = "a,b\n".to_owned() + &"1,2\n".repeat(MAX_CELLS);
        let table = table_of(&long, "a.csv").unwrap();
        assert!(table.truncated);
        assert_eq!(table.rows(), MAX_CELLS / 2 - 1);
        let many = "x,".repeat(5_000) + "x\n";
        let table = table_of(&many.repeat(3), "a.csv").unwrap();
        assert_eq!(table.columns, 5_001);
        assert_eq!(table.widths.len(), MAX_SHOWN_COLUMNS);

        let cancel = CancelToken::default();
        cancel.cancel();
        let source = SourceText {
            text: long.into(),
            truncated: false,
        };
        assert_eq!(
            parse_table(&source, Path::new("a.csv"), &cancel),
            Err(PreviewError::Cancelled)
        );
    }

    proptest::proptest! {
        #[test]
        fn any_text_is_read_without_a_panic(text in "[a,;\t|\"\r\né=]{0,60}") {
            if let Some(table) = table_of(&text, "a.csv") {
                for r in 0..=table.rows() {
                    proptest::prop_assert!(!row(&table, r).is_empty());
                }
            }
        }
    }
}
