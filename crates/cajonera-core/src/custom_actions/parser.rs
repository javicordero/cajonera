//! Parser and serializer for `.action` / `.nemo_action` INI files.

use std::path::PathBuf;

use super::{ActionIssue, CustomAction, Dependency, ExtensionToken, IssueKind, SelectionRule};

/// Parse a `.action` / `.nemo_action` INI document.
///
/// Tolerant of extra whitespace and comments (`#` or `;`). Records syntax and
/// semantic warnings in `action.issues` rather than discarding the file, so Settings
/// can still show and fix broken files.
pub fn parse_action_str(input: &str, id: String, path: PathBuf) -> CustomAction {
    let mut action = CustomAction::new_draft();
    action.id = id;
    action.path = path;

    let mut in_action_section = false;
    let mut saw_any_section = false;
    let mut has_name = false;

    // Notepad may have written a byte order mark.
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    for (idx, raw_line) in input.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') {
                action.issues.push(ActionIssue {
                    line: Some(line_no),
                    kind: IssueKind::InvalidLine(line.to_owned()),
                });
                continue;
            }
            let section = line[1..line.len() - 1].trim();
            saw_any_section = true;
            in_action_section = is_action_section(section);
            continue;
        }

        // If a file omits a section header, still parse keys but note the missing header
        // only when it's completely absent at the end, or allow headerless files smoothly.
        if saw_any_section && !in_action_section {
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            action.issues.push(ActionIssue {
                line: Some(line_no),
                kind: IssueKind::InvalidLine(line.to_owned()),
            });
            continue;
        };

        let key = raw_key.trim();
        let val = raw_val.trim();

        // Ignore localized keys like `Name[es]=...` unless base Name is still empty.
        if let Some((base_key, _locale)) = key.split_once('[') {
            if base_key.eq_ignore_ascii_case("Name") && !has_name && action.name.is_empty() {
                action.name = val.to_owned();
            }
            continue;
        }

        match key.to_ascii_lowercase().as_str() {
            "name" => {
                has_name = true;
                action.name = val.to_owned();
            }
            "exec" => {
                action.exec = val.to_owned();
            }
            "selection" => match parse_selection(val) {
                Some(rule) => action.selection = rule,
                None => action.issues.push(ActionIssue {
                    line: Some(line_no),
                    kind: IssueKind::InvalidValue {
                        key: "Selection",
                        value: val.to_owned(),
                    },
                }),
            },
            "extensions" => {
                action.extensions = parse_extensions(val);
            }
            "mimetypes" => {
                action.mimetypes = parse_list(val)
                    .into_iter()
                    .map(|m| m.to_ascii_lowercase())
                    .collect();
            }
            "dependencies" => {
                action.dependencies = parse_dependencies(val);
            }
            "terminal" => match parse_bool(val) {
                Some(v) => action.terminal = v,
                None => action.issues.push(ActionIssue {
                    line: Some(line_no),
                    kind: IssueKind::InvalidValue {
                        key: "Terminal",
                        value: val.to_owned(),
                    },
                }),
            },
            "active" => match parse_bool(val) {
                Some(v) => action.active = v,
                None => action.issues.push(ActionIssue {
                    line: Some(line_no),
                    kind: IssueKind::InvalidValue {
                        key: "Active",
                        value: val.to_owned(),
                    },
                }),
            },
            "group" => {
                action.group = (!val.is_empty()).then(|| val.to_owned());
            }
            "icon" | "icon-name" => {
                action.icon = (!val.is_empty()).then(|| val.to_owned());
            }
            // Other keys of the format are kept in the file and not used.
            _ => {}
        }
    }

    action
}

fn is_action_section(name: &str) -> bool {
    ["Nemo Action", "Action", "Cajonera Action"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

/// Every key Cajonera writes with its value, or `None` when the default needs no line.
fn fields(action: &CustomAction) -> [(&'static str, Option<String>); 10] {
    let list = |text: String| (!text.is_empty()).then(|| format!("{text};"));
    // A line break in a value would start another key.
    let line = |text: &str| text.trim().replace(['\r', '\n'], " ");
    let optional = |text: &Option<String>| text.as_deref().map(line).filter(|t| !t.is_empty());
    [
        ("Name", Some(line(&action.name))),
        ("Exec", Some(line(&action.exec))),
        ("Selection", Some(action.selection.as_str())),
        ("Extensions", list(line(&action.extensions_text()))),
        ("Mimetypes", list(line(&action.mimetypes_text()))),
        ("Dependencies", list(line(&action.dependencies_text()))),
        ("Terminal", action.terminal.then(|| "true".to_owned())),
        ("Group", optional(&action.group)),
        ("Icon", optional(&action.icon)),
        ("Active", Some(action.active.to_string())),
    ]
}

/// Serialize a [`CustomAction`] into `.action` (`.nemo_action`-compatible) INI text.
pub fn serialize_action(action: &CustomAction) -> String {
    let mut out = String::from("[Nemo Action]\n");
    for (key, value) in fields(action) {
        if let Some(value) = value {
            out.push_str(&format!("{key}={value}\n"));
        }
    }
    out
}

/// Write the changes of `action` into the text of its file, leaving comments, translated
/// names and the keys Cajonera does not use as they are.
///
/// `repair` also replaces what the parser could not read: invalid values and lines.
pub fn update_action_text(original: &str, action: &CustomAction, repair: bool) -> String {
    let before = parse_action_str(original, action.id.clone(), action.path.clone());
    let invalid = |key: &str| {
        before
            .issues
            .iter()
            .any(|i| matches!(&i.kind, IssueKind::InvalidValue { key: k, .. } if *k == key))
    };
    let mut pending: Vec<(&str, Option<String>)> = fields(action)
        .into_iter()
        .zip(fields(&before))
        .filter(|((key, new), (_, old))| new != old || (repair && invalid(key)))
        .map(|(field, _)| field)
        .collect();
    let bad_lines: Vec<usize> = before
        .issues
        .iter()
        .filter(|i| repair && matches!(i.kind, IssueKind::InvalidLine(_)))
        .filter_map(|i| i.line)
        .collect();

    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let has_section = original
        .trim_start_matches('\u{feff}')
        .lines()
        .any(|line| line.trim().starts_with('['));
    let mut lines: Vec<String> = Vec::new();
    let mut in_section = !has_section;
    // Where the missing keys go: after the last line with text of the section.
    let mut end = None;
    let mut written: Vec<&str> = Vec::new();
    for (idx, raw) in original.lines().enumerate() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if bad_lines.contains(&(idx + 1)) {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_section = is_action_section(section.trim());
        } else if in_section
            && !line.starts_with(['#', ';'])
            && let Some((key, _)) = line.split_once('=')
        {
            let key = match key.trim() {
                key if key.eq_ignore_ascii_case("Icon-Name") => "Icon",
                key => key,
            };
            if let Some((name, value)) = pending.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                if let Some(value) = value
                    && !written.contains(name)
                {
                    written.push(name);
                    lines.push(format!("{name}={value}"));
                    end = Some(lines.len());
                }
                continue;
            }
        }
        lines.push(raw.to_owned());
        if in_section && !line.is_empty() {
            end = Some(lines.len());
        }
    }
    pending.retain(|(key, value)| value.is_some() && !written.contains(key));
    if !pending.is_empty() {
        let at = end.unwrap_or_else(|| {
            lines.push("[Nemo Action]".to_owned());
            lines.len()
        });
        let missing = pending
            .into_iter()
            .filter_map(|(key, value)| Some(format!("{key}={}", value?)));
        lines.splice(at..at, missing);
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

/// Parse a `Selection=` value.
pub fn parse_selection(raw: &str) -> Option<SelectionRule> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(SelectionRule::Any);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "s" | "single" => Some(SelectionRule::Single),
        "m" | "multiple" => Some(SelectionRule::Multiple),
        "any" | "notnone" => Some(SelectionRule::Any),
        "none" => Some(SelectionRule::None),
        other => other.parse::<usize>().ok().map(|n| {
            if n == 0 {
                SelectionRule::None
            } else {
                SelectionRule::Exact(n)
            }
        }),
    }
}

/// Parse a semicolon-separated `Extensions=` string.
pub fn parse_extensions(raw: &str) -> Vec<ExtensionToken> {
    parse_list(raw)
        .into_iter()
        .filter_map(|token| {
            let lower = token.to_ascii_lowercase();
            let stripped = lower.trim_start_matches('.');
            if stripped.is_empty() {
                return None;
            }
            Some(match stripped {
                "dir" => ExtensionToken::Dir,
                "nodirs" => ExtensionToken::NoDirs,
                "none" => ExtensionToken::NoExtension,
                "any" => ExtensionToken::Any,
                other => ExtensionToken::Ext(other.to_owned()),
            })
        })
        .collect()
}

/// Parse a semicolon-separated `Dependencies=` string.
pub fn parse_dependencies(raw: &str) -> Vec<Dependency> {
    parse_list(raw)
        .into_iter()
        .filter_map(|token| {
            if let Some(rest) = token.strip_prefix('!') {
                let target = rest.trim();
                (!target.is_empty()).then(|| Dependency {
                    target: target.to_owned(),
                    negated: true,
                })
            } else {
                Some(Dependency {
                    target: token,
                    negated: false,
                })
            }
        })
        .collect()
}

/// Parse a semicolon-separated list, dropping empty entries.
pub fn parse_list(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}
