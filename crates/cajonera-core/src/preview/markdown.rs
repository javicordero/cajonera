//! Bounded Markdown loader and AST parser for Quick Look and the Preview panel.
//!
//! Supports headings (ATX `#`..`######` and Setext), paragraphs, bold/italic/bold-italic,
//! inline code, strikethrough, links, fenced and indented code blocks, ordered/unordered
//! lists including GFM task checkboxes (`- [x]` / `- [ ]`), blockquotes, thematic breaks,
//! and basic GFM pipe tables.

use std::io::Read;
use std::path::Path;

use crate::ids::CancelToken;

use super::PreviewError;

/// Maximum Markdown file size read for rich preview (1 MiB).
pub const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;
/// Most source text shown, formatted or plain: the UI thread lays it all out.
pub const MAX_SHOWN_MARKDOWN_BYTES: usize = 64 * 1024;
/// Farthest a closing marker is looked for, so a paragraph full of unpaired ones stays linear.
const MAX_INLINE_SPAN: usize = 4 * 1024;

/// Style attributes applied to a UTF-8 byte span inside [`StyledText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    /// Strong emphasis (`**...**` or `__...__`).
    pub bold: bool,
    /// Emphasis (`*...*` or `_..._`).
    pub italic: bool,
    /// Inline code (`` `...` ``).
    pub code: bool,
    /// Strikethrough (`~~...~~`).
    pub strikethrough: bool,
    /// Link label (`[text](url)`).
    pub link: bool,
}

impl InlineStyle {
    /// Returns true when no formatting flag is set.
    pub const fn is_plain(self) -> bool {
        !self.bold && !self.italic && !self.code && !self.strikethrough && !self.link
    }
}

/// A styled UTF-8 byte range inside [`StyledText::text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineSpan {
    /// Inclusive UTF-8 byte start offset.
    pub start: usize,
    /// Exclusive UTF-8 byte end offset.
    pub end: usize,
    /// Style flags for this range.
    pub style: InlineStyle,
}

/// Flattened plain text paired with non-overlapping styled byte ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyledText {
    /// Rendered plain text with Markdown syntax markers stripped.
    pub text: String,
    /// Styled byte ranges into [`Self::text`].
    pub spans: Vec<InlineSpan>,
}

/// Column alignment in a Markdown pipe table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableAlign {
    /// Left-aligned (default).
    #[default]
    Left,
    /// Centered (`:---:`).
    Center,
    /// Right-aligned (`---:`).
    Right,
}

/// One rendered block of a Markdown document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownBlock {
    /// Heading level 1..=6.
    Heading { level: u8, content: StyledText },
    /// Standard text paragraph.
    Paragraph(StyledText),
    /// Fenced or indented code block.
    CodeBlock {
        language: Option<String>,
        code: String,
    },
    /// Unordered, ordered, or task list item.
    ListItem {
        /// Zero-based nesting depth.
        depth: u8,
        /// `Some(n)` for ordered lists, `None` for bullet lists.
        ordered: Option<u32>,
        /// `Some(true)` for `[x]`, `Some(false)` for `[ ]`, `None` for regular items.
        checked: Option<bool>,
        content: StyledText,
    },
    /// Blockquote paragraph (`> ...`).
    Blockquote {
        /// One-based quote nesting depth.
        depth: u8,
        content: StyledText,
    },
    /// Horizontal rule (`---`, `***`, `___`).
    ThematicBreak,
    /// GFM pipe table.
    Table {
        headers: Vec<StyledText>,
        alignments: Vec<TableAlign>,
        rows: Vec<Vec<StyledText>>,
    },
}

/// A parsed Markdown document along with its raw UTF-8 source for toggling views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownDoc {
    /// Parsed structural blocks.
    pub blocks: Vec<MarkdownBlock>,
    /// The source of [`Self::blocks`] (for the plain-text toggle), ending in `…` when cut.
    pub raw: String,
    /// True when the file goes on past [`MAX_SHOWN_MARKDOWN_BYTES`].
    pub truncated: bool,
}

/// Reads and parses a Markdown file from disk, enforcing [`MAX_MARKDOWN_BYTES`].
pub fn load_markdown(path: &Path, cancel: &CancelToken) -> Result<MarkdownDoc, PreviewError> {
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    let meta = std::fs::metadata(path).map_err(|e| PreviewError::Failed(e.to_string()))?;
    let len = meta.len();
    if len > MAX_MARKDOWN_BYTES as u64 {
        return Err(PreviewError::TooLarge(len));
    }
    let mut file = std::fs::File::open(path).map_err(|e| PreviewError::Failed(e.to_string()))?;
    let mut bytes = Vec::with_capacity(len.min(MAX_MARKDOWN_BYTES as u64) as usize);
    file.by_ref()
        .take((MAX_MARKDOWN_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| PreviewError::Failed(e.to_string()))?;
    if bytes.len() > MAX_MARKDOWN_BYTES {
        return Err(PreviewError::TooLarge(bytes.len() as u64));
    }
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    if bytes.contains(&0) {
        return Err(PreviewError::Unavailable);
    }
    let text = String::from_utf8(bytes).map_err(|_| PreviewError::Unavailable)?;
    Ok(parse_markdown(&text))
}

/// Parses a UTF-8 Markdown string into a [`MarkdownDoc`].
pub fn parse_markdown(input: &str) -> MarkdownDoc {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let truncated = normalized.len() > MAX_SHOWN_MARKDOWN_BYTES;
    let shown = if truncated {
        let head = &normalized[..normalized.floor_char_boundary(MAX_SHOWN_MARKDOWN_BYTES)];
        head.rfind('\n').map_or(head, |end| &head[..end])
    } else {
        normalized.as_str()
    };
    let lines: Vec<&str> = shown.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~).
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if is_fence_close(lines[i].trim(), fence_char, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language: lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Thematic break (---, ***, ___).
        if is_thematic_break(trimmed) {
            blocks.push(MarkdownBlock::ThematicBreak);
            i += 1;
            continue;
        }

        // ATX heading (# .. ######).
        if let Some((level, heading_text)) = parse_atx_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                content: parse_inlines(heading_text),
            });
            i += 1;
            continue;
        }

        // Blockquote (> ...).
        if let Some((depth, first_text)) = parse_blockquote_line(line) {
            let mut parts = vec![first_text.to_owned()];
            i += 1;
            while i < lines.len() {
                if let Some((next_depth, next_text)) = parse_blockquote_line(lines[i])
                    && next_depth == depth
                    && !next_text.trim().is_empty()
                {
                    parts.push(next_text.to_owned());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::Blockquote {
                depth,
                content: parse_inlines(&parts.join(" ")),
            });
            continue;
        }

        // List item (unordered, ordered, or task checkbox).
        if let Some(item) = parse_list_item(line) {
            blocks.push(item);
            i += 1;
            continue;
        }

        // GFM pipe table (header row + delimiter row).
        if i + 1 < lines.len()
            && line.contains('|')
            && let Some(alignments) = parse_table_delimiter(lines[i + 1])
        {
            let header_cells = split_table_row(line);
            if !header_cells.is_empty() {
                let col_count = alignments.len().max(header_cells.len());
                let mut headers: Vec<StyledText> = header_cells
                    .into_iter()
                    .map(|cell| parse_inlines(cell.trim()))
                    .collect();
                headers.resize_with(col_count, StyledText::default);
                let mut alignments = alignments;
                alignments.resize(col_count, TableAlign::Left);

                i += 2;
                let mut rows = Vec::new();
                while i < lines.len() {
                    let row_line = lines[i];
                    if row_line.trim().is_empty() || !row_line.contains('|') {
                        break;
                    }
                    let mut cells: Vec<StyledText> = split_table_row(row_line)
                        .into_iter()
                        .take(col_count)
                        .map(|cell| parse_inlines(cell.trim()))
                        .collect();
                    cells.resize_with(col_count, StyledText::default);
                    rows.push(cells);
                    i += 1;
                }
                blocks.push(MarkdownBlock::Table {
                    headers,
                    alignments,
                    rows,
                });
                continue;
            }
        }

        // Indented code block (4+ leading spaces or tab).
        if line.starts_with("    ") || line.starts_with('\t') {
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let cur = lines[i];
                if let Some(stripped) = cur.strip_prefix("    ") {
                    code_lines.push(stripped);
                    i += 1;
                } else if let Some(stripped) = cur.strip_prefix('\t') {
                    code_lines.push(stripped);
                    i += 1;
                } else if cur.trim().is_empty() {
                    code_lines.push("");
                    i += 1;
                } else {
                    break;
                }
            }
            while code_lines.last().is_some_and(|l| l.is_empty()) {
                code_lines.pop();
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language: None,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Setext heading (paragraph line followed by === or ---).
        if i + 1 < lines.len()
            && let Some(level) = parse_setext_underline(lines[i + 1].trim())
        {
            blocks.push(MarkdownBlock::Heading {
                level,
                content: parse_inlines(trimmed),
            });
            i += 2;
            continue;
        }

        // Standard paragraph: collect consecutive non-block lines.
        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            let next_trimmed = next.trim();
            if next_trimmed.is_empty()
                || parse_fence_open(next_trimmed).is_some()
                || is_thematic_break(next_trimmed)
                || parse_atx_heading(next_trimmed).is_some()
                || parse_blockquote_line(next).is_some()
                || parse_list_item(next).is_some()
                || (i + 1 < lines.len()
                    && next.contains('|')
                    && parse_table_delimiter(lines[i + 1]).is_some())
            {
                break;
            }
            para_lines.push(next_trimmed);
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph(parse_inlines(
            &para_lines.join(" "),
        )));
    }

    MarkdownDoc {
        blocks,
        raw: if truncated {
            format!("{shown}\n…")
        } else {
            normalized
        },
        truncated,
    }
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let info = trimmed[count..].trim();
    // Backtick fences cannot contain backticks in the info string.
    if first == '`' && info.contains('`') {
        return None;
    }
    let language = info
        .split_whitespace()
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some((first, count, language))
}

fn is_fence_close(trimmed: &str, fence_char: char, fence_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= fence_len && trimmed[count..].trim().is_empty()
}

fn is_thematic_break(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3 && matches!(chars[0], '-' | '*' | '_') && chars.iter().all(|&c| c == chars[0])
}

fn parse_atx_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let content = rest.trim().trim_end_matches('#').trim();
    Some((hashes as u8, content))
}

fn parse_setext_underline(trimmed: &str) -> Option<u8> {
    if trimmed.len() < 2 {
        return None;
    }
    if trimmed.bytes().all(|b| b == b'=') {
        Some(1)
    } else if trimmed.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

fn parse_blockquote_line(line: &str) -> Option<(u8, &str)> {
    let mut rest = line.trim_start();
    let mut depth: u8 = 0;
    while let Some(after) = rest.strip_prefix('>') {
        depth = depth.saturating_add(1);
        rest = after.strip_prefix(' ').unwrap_or(after).trim_start();
    }
    (depth > 0).then_some((depth, rest))
}

fn parse_list_item(line: &str) -> Option<MarkdownBlock> {
    let indent_spaces = line
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .map(|c| if c == '\t' { 4usize } else { 1usize })
        .sum::<usize>();
    let depth = (indent_spaces / 2).min(6) as u8;
    let rest = line.trim_start();

    let (ordered, after_marker) = if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        (None, after)
    } else {
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 || digits_len > 9 {
            return None;
        }
        let after_digits = &rest[digits_len..];
        let after = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))?;
        let num = rest[..digits_len].parse::<u32>().ok()?;
        (Some(num), after)
    };

    let (checked, text) = if let Some(after) = after_marker
        .strip_prefix("[x] ")
        .or_else(|| after_marker.strip_prefix("[X] "))
    {
        (Some(true), after)
    } else if let Some(after) = after_marker.strip_prefix("[ ] ") {
        (Some(false), after)
    } else if after_marker == "[x]" || after_marker == "[X]" {
        (Some(true), "")
    } else if after_marker == "[ ]" {
        (Some(false), "")
    } else {
        (None, after_marker)
    };

    Some(MarkdownBlock::ListItem {
        depth,
        ordered,
        checked,
        content: parse_inlines(text.trim()),
    })
}

fn parse_table_delimiter(line: &str) -> Option<Vec<TableAlign>> {
    let trimmed = line.trim();
    if !trimmed.contains('-') || !trimmed.contains('|') {
        return None;
    }
    let cells = split_table_row(trimmed);
    if cells.is_empty() {
        return None;
    }
    let mut alignments = Vec::with_capacity(cells.len());
    for cell in cells {
        let c = cell.trim();
        if c.is_empty() {
            return None;
        }
        let left_colon = c.starts_with(':');
        let right_colon = c.ends_with(':');
        let inner = c.trim_start_matches(':').trim_end_matches(':');
        if inner.is_empty() || !inner.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left_colon, right_colon) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        alignments.push(align);
    }
    Some(alignments)
}

fn split_table_row(line: &str) -> Vec<&str> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (i, b) in inner.bytes().enumerate() {
        if b == b'|' && !escaped {
            cells.push(&inner[start..i]);
            start = i + 1;
        }
        escaped = b == b'\\' && !escaped;
    }
    // The closing pipe is optional.
    if start < inner.len() {
        cells.push(&inner[start..]);
    }
    cells
}

/// The start of `text`, as far as a closing marker is looked for.
fn span_window(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_INLINE_SPAN)]
}

/// Parses inline Markdown syntax (bold, italic, inline code, strikethrough, links)
/// into plain text plus non-overlapping byte-range spans.
pub fn parse_inlines(input: &str) -> StyledText {
    let mut out = StyledText::default();
    parse_inline_segment(input, InlineStyle::default(), &mut out);
    out
}

fn push_styled(out: &mut StyledText, text: &str, style: InlineStyle) {
    if text.is_empty() {
        return;
    }
    let start = out.text.len();
    out.text.push_str(text);
    let end = out.text.len();
    if !style.is_plain() {
        if let Some(last) = out.spans.last_mut()
            && last.end == start
            && last.style == style
        {
            last.end = end;
        } else {
            out.spans.push(InlineSpan { start, end, style });
        }
    }
}

fn parse_inline_segment(input: &str, base: InlineStyle, out: &mut StyledText) {
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Backslash escape for ASCII punctuation.
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
            push_styled(out, &input[i + 1..i + 2], base);
            i += 2;
            continue;
        }

        // Inline code: `...` or ``...``
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            let rest = &input[i + ticks..];
            let needle = &input[i..i + ticks];
            if let Some(close) = span_window(rest).find(needle) {
                let code_content = rest[..close].trim_matches(' ');
                let code_text = if code_content.is_empty() {
                    &rest[..close]
                } else {
                    code_content
                };
                push_styled(out, code_text, InlineStyle { code: true, ..base });
                i += ticks + close + ticks;
            } else {
                push_styled(out, needle, base);
                i += ticks;
            }
            continue;
        }

        // Image: ![alt](url) -> render alt text in italic.
        if bytes[i] == b'!'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'['
            && let Some((label, consumed)) = parse_link(span_window(&input[i + 1..]))
        {
            let text = if label.is_empty() { "image" } else { label };
            push_styled(
                out,
                text,
                InlineStyle {
                    italic: true,
                    ..base
                },
            );
            i += 1 + consumed;
            continue;
        }

        // Link: [label](url)
        if bytes[i] == b'['
            && let Some((label, consumed)) = parse_link(span_window(&input[i..]))
        {
            let link_style = InlineStyle { link: true, ..base };
            parse_inline_segment(label, link_style, out);
            i += consumed;
            continue;
        }

        // Bold + Italic: ***...*** or ___...___
        if (input[i..].starts_with("***") || input[i..].starts_with("___"))
            && let Some((inner, consumed)) =
                find_delimited(span_window(&input[i..]), &input[i..i + 3])
        {
            parse_inline_segment(
                inner,
                InlineStyle {
                    bold: true,
                    italic: true,
                    ..base
                },
                out,
            );
            i += consumed;
            continue;
        }

        // Bold: **...** or __...__
        if (input[i..].starts_with("**") || input[i..].starts_with("__"))
            && let Some((inner, consumed)) =
                find_delimited(span_window(&input[i..]), &input[i..i + 2])
        {
            parse_inline_segment(inner, InlineStyle { bold: true, ..base }, out);
            i += consumed;
            continue;
        }

        // Strikethrough: ~~...~~
        if input[i..].starts_with("~~")
            && let Some((inner, consumed)) = find_delimited(span_window(&input[i..]), "~~")
        {
            parse_inline_segment(
                inner,
                InlineStyle {
                    strikethrough: true,
                    ..base
                },
                out,
            );
            i += consumed;
            continue;
        }

        // Italic: *...* or _..._ (avoid mid-word underscores like foo_bar_baz).
        if (bytes[i] == b'*'
            || (bytes[i] == b'_' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())))
            && let Some((inner, consumed)) =
                find_single_delimited(span_window(&input[i..]), bytes[i])
        {
            parse_inline_segment(
                inner,
                InlineStyle {
                    italic: true,
                    ..base
                },
                out,
            );
            i += consumed;
            continue;
        }

        // Regular UTF-8 character.
        let ch = input[i..].chars().next().unwrap();
        let len = ch.len_utf8();
        push_styled(out, &input[i..i + len], base);
        i += len;
    }
}

fn parse_link(s: &str) -> Option<(&str, usize)> {
    let rest = s.strip_prefix('[')?;
    let close_bracket = rest.find(']')?;
    let label = &rest[..close_bracket];
    let after_bracket = &rest[close_bracket + 1..];
    let url_part = after_bracket.strip_prefix('(')?;
    let close_paren = url_part.find(')')?;
    let consumed = 1 + close_bracket + 1 + 1 + close_paren + 1;
    Some((label, consumed))
}

fn find_delimited<'a>(s: &'a str, delim: &str) -> Option<(&'a str, usize)> {
    let after = s.strip_prefix(delim)?;
    if after.starts_with(char::is_whitespace) {
        return None;
    }
    let close = after.find(delim)?;
    if close == 0 {
        return None;
    }
    let inner = &after[..close];
    if inner.ends_with(char::is_whitespace) {
        return None;
    }
    Some((inner, delim.len() + close + delim.len()))
}

fn find_single_delimited(s: &str, delim: u8) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if bytes.len() < 3 || bytes[0] != delim || bytes[1] == delim {
        return None;
    }
    let after = &s[1..];
    if after.starts_with(char::is_whitespace) {
        return None;
    }
    let mut pos = 0;
    while let Some(rel) = after[pos..].find(delim as char) {
        let idx = pos + rel;
        // Skip double delimiter inside.
        let ab = after.as_bytes();
        if idx + 1 < ab.len() && ab[idx + 1] == delim {
            pos = idx + 2;
            continue;
        }
        // For '_', don't close in the middle of an alphanumeric word.
        if delim == b'_' && idx + 1 < ab.len() && ab[idx + 1].is_ascii_alphanumeric() {
            pos = idx + 1;
            continue;
        }
        let inner = &after[..idx];
        if !inner.is_empty() && !inner.ends_with(char::is_whitespace) {
            return Some((inner, 1 + idx + 1));
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_paragraphs_and_inlines() {
        let doc = parse_markdown(
            "# Title\n\nHello **bold**, *italic*, `code`, ~~gone~~ and [link](https://example.com).\n",
        );
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(
            doc.blocks[0],
            MarkdownBlock::Heading {
                level: 1,
                content: StyledText {
                    text: "Title".into(),
                    spans: vec![],
                }
            }
        );
        let MarkdownBlock::Paragraph(para) = &doc.blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(para.text, "Hello bold, italic, code, gone and link.");
        assert!(
            para.spans
                .iter()
                .any(|s| &para.text[s.start..s.end] == "bold" && s.style.bold)
        );
        assert!(
            para.spans
                .iter()
                .any(|s| &para.text[s.start..s.end] == "italic" && s.style.italic)
        );
        assert!(
            para.spans
                .iter()
                .any(|s| &para.text[s.start..s.end] == "code" && s.style.code)
        );
        assert!(
            para.spans
                .iter()
                .any(|s| &para.text[s.start..s.end] == "gone" && s.style.strikethrough)
        );
        assert!(
            para.spans
                .iter()
                .any(|s| &para.text[s.start..s.end] == "link" && s.style.link)
        );
    }

    #[test]
    fn preserves_snake_case_identifiers_without_italic() {
        let styled = parse_inlines("use foo_bar_baz here");
        assert_eq!(styled.text, "use foo_bar_baz here");
        assert!(styled.spans.is_empty());
    }

    #[test]
    fn parses_lists_checkboxes_quotes_rules_and_code_blocks() {
        let md = "\
- [x] Done task
- [ ] Open task
  - Nested bullet
1. First step

> Quoted **wisdom**

---

```rust
fn main() {}
```
";
        let doc = parse_markdown(md);
        assert!(matches!(
            &doc.blocks[0],
            MarkdownBlock::ListItem {
                depth: 0,
                ordered: None,
                checked: Some(true),
                content
            } if content.text == "Done task"
        ));
        assert!(matches!(
            &doc.blocks[1],
            MarkdownBlock::ListItem {
                depth: 0,
                ordered: None,
                checked: Some(false),
                content
            } if content.text == "Open task"
        ));
        assert!(matches!(
            &doc.blocks[2],
            MarkdownBlock::ListItem {
                depth: 1,
                ordered: None,
                checked: None,
                content
            } if content.text == "Nested bullet"
        ));
        assert!(matches!(
            &doc.blocks[3],
            MarkdownBlock::ListItem {
                depth: 0,
                ordered: Some(1),
                checked: None,
                content
            } if content.text == "First step"
        ));
        assert!(matches!(
            &doc.blocks[4],
            MarkdownBlock::Blockquote { depth: 1, content } if content.text == "Quoted wisdom"
        ));
        assert_eq!(doc.blocks[5], MarkdownBlock::ThematicBreak);
        assert_eq!(
            doc.blocks[6],
            MarkdownBlock::CodeBlock {
                language: Some("rust".into()),
                code: "fn main() {}".into(),
            }
        );
    }

    #[test]
    fn parses_gfm_pipe_tables() {
        let md = "\
| Name | Count | Ratio |
| :--- | :---: | ---: |
| Alpha | **2** | 50% |
| Beta | 4 | 100% |
";
        let doc = parse_markdown(md);
        assert_eq!(doc.blocks.len(), 1);
        let MarkdownBlock::Table {
            headers,
            alignments,
            rows,
        } = &doc.blocks[0]
        else {
            panic!("expected table");
        };
        assert_eq!(headers.len(), 3);
        assert_eq!(headers[0].text, "Name");
        assert_eq!(
            alignments,
            &[TableAlign::Left, TableAlign::Center, TableAlign::Right]
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][1].text, "2");
        assert!(rows[0][1].spans[0].style.bold);
    }

    #[test]
    fn load_markdown_enforces_size_limit_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("huge.md");
        std::fs::write(&big, vec![b'a'; MAX_MARKDOWN_BYTES + 1]).unwrap();
        let cancel = CancelToken::default();
        assert!(matches!(
            load_markdown(&big, &cancel),
            Err(PreviewError::TooLarge(_))
        ));

        let small = dir.path().join("ok.md");
        std::fs::write(&small, "# Hi\n").unwrap();
        cancel.cancel();
        assert!(matches!(
            load_markdown(&small, &cancel),
            Err(PreviewError::Cancelled)
        ));
    }

    #[test]
    fn a_long_file_is_cut_at_the_end_of_a_line() {
        let line = "Some **bold** text\n";
        let doc = parse_markdown(&line.repeat(MAX_SHOWN_MARKDOWN_BYTES / line.len() + 50));
        assert!(doc.truncated && doc.raw.ends_with("**bold** text\n…"));
        assert!(doc.raw.len() <= MAX_SHOWN_MARKDOWN_BYTES + "\n…".len());
        assert!(!parse_markdown(line).truncated);
    }

    #[test]
    fn unpaired_markers_stay_as_text() {
        for marker in ["`", "*", "_", "[", "~~", "![", "``` ` "] {
            let text = marker.repeat(MAX_SHOWN_MARKDOWN_BYTES / marker.len());
            parse_inlines(&text);
        }
        assert_eq!(parse_inlines("a `` b [c *d").text, "a `` b [c *d");
    }

    #[test]
    fn an_escaped_pipe_stays_inside_its_cell() {
        let doc = parse_markdown("| a | b |\n|---|---|\n| x \\| y | z |\n");
        let MarkdownBlock::Table { rows, .. } = &doc.blocks[0] else {
            panic!("expected table");
        };
        assert_eq!(rows[0][0].text, "x | y");
        assert_eq!(rows[0][1].text, "z");
    }
}
