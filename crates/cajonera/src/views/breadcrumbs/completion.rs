use super::{AppState, El, Ink, PathEdit, TYPE_BODY, col, icons, metrics, row, theme, txt};
use cajonera_core::{PaneId, nav};
use std::path::{MAIN_SEPARATOR, Path, PathBuf, is_separator};

const LIMIT: usize = 7;

#[derive(Clone, Debug, Default)]
pub(crate) struct Suggestions {
    rows: Vec<(String, String)>,
    selected: Option<usize>,
}

struct Query {
    pane: PaneId,
    base: PathBuf,
    text: String,
    home: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Lookup {
    running: Option<rune::task::Reply<(Query, Suggestions)>>,
    pending: Option<Query>,
    discard: bool,
}

impl Lookup {
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
        self.discard = true;
    }
}

fn scan(base: &Path, text: &str, home: Option<&Path>) -> Suggestions {
    let mut result = Suggestions::default();
    let split = text.rfind(is_separator).map_or(0, |i| i + 1);
    let (parent, prefix) = text.split_at(split);
    let separator = parent.chars().last().unwrap_or(MAIN_SEPARATOR);
    let path = Path::new(parent);
    let dir = home.map_or_else(|| path.to_owned(), |home| nav::expand_home(path, home));
    let Ok(entries) = std::fs::read_dir(nav::normalize_path(&base.join(dir))) else {
        return result;
    };
    let prefix = prefix.to_lowercase();
    let mut names = std::collections::BTreeSet::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') && !prefix.starts_with('.') {
            continue;
        }
        let folded = name.to_lowercase();
        if !folded.starts_with(&prefix) || !entry.path().is_dir() {
            continue;
        }
        names.insert((folded, name));
        if names.len() > LIMIT {
            names.pop_last();
        }
    }
    result.rows = names
        .into_iter()
        .map(|(_, name)| {
            let value = format!("{parent}{name}{separator}");
            (name, value)
        })
        .collect();
    result
}

/// Folders that continue `text`, as `(name, whole text)`. Reads the disk: call it from a
/// worker.
pub(crate) fn folders(home: &Path, text: &str) -> Vec<(String, String)> {
    scan(home, text, Some(home)).rows
}

fn editor(s: &mut AppState) -> Option<&mut PathEdit> {
    s.shell.active_toolbar_mut()?.path.editing.as_mut()
}

pub(super) fn request(s: &mut AppState) {
    s.path_completion.cancel();
    let Some(edit) = editor(s) else { return };
    edit.suggestions = Suggestions::default();
    let text = edit.text.text.clone();
    if text.is_empty() {
        return;
    }
    let Some(pane) = s.workspace.active_pane() else {
        return;
    };
    // The home page has no folder: a relative path hangs from the personal one.
    let Some(base) = pane.nav.current.folder().or(s.home.as_deref()) else {
        return;
    };
    s.path_completion.pending = Some(Query {
        pane: pane.id,
        base: base.to_path_buf(),
        text,
        home: s.home.clone(),
    });
    start(s);
}

fn start(s: &mut AppState) {
    let lookup = &mut s.path_completion;
    if lookup.running.is_some() {
        return;
    }
    let Some(query) = lookup.pending.take() else {
        return;
    };
    lookup.discard = false;
    lookup.running = rune::task::spawn_reply("path-completion", s.wake.clone(), move || {
        let rows = scan(&query.base, &query.text, query.home.as_deref());
        (query, rows)
    })
    .ok();
}

pub(crate) fn poll(s: &mut AppState) -> bool {
    let Some(reply) = s
        .path_completion
        .running
        .as_mut()
        .and_then(|job| job.take())
    else {
        return false;
    };
    s.path_completion.running = None;
    if s.path_completion.discard {
        start(s);
        return false;
    }
    if let Ok((query, suggestions)) = reply
        && s.workspace.active_pane().is_some_and(|p| {
            p.id == query.pane
                && p.nav.current.folder().or(s.home.as_deref()) == Some(query.base.as_path())
        })
        && let Some(edit) = editor(s)
        && edit.text.text == query.text
    {
        edit.suggestions = suggestions;
        return true;
    }
    false
}

fn accept(s: &mut AppState, index: usize) {
    let Some(edit) = editor(s) else { return };
    let Some((_, value)) = edit.suggestions.rows.get(index) else {
        return;
    };
    edit.text.anchor = 0;
    edit.text.focus = edit.text.text.len();
    edit.text.insert(value);
    edit.error = Default::default();
    s.path_check = None;
    request(s);
}

pub(super) fn key(s: &mut AppState, ev: &rune::KeyEvent) -> bool {
    if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt || ev.mods.shift {
        return false;
    }
    let Some(edit) = editor(s) else { return false };
    let list = &mut edit.suggestions;
    let n = list.rows.len();
    if n == 0 {
        return false;
    }
    match ev.key {
        rune::Key::Down => list.selected = Some(list.selected.map_or(0, |i| (i + 1) % n)),
        rune::Key::Up => list.selected = Some(list.selected.map_or(n - 1, |i| (i + n - 1) % n)),
        rune::Key::Right
            if edit.text.anchor == edit.text.focus && edit.text.focus == edit.text.text.len() =>
        {
            let i = list.selected.unwrap_or(0);
            accept(s, i);
        }
        rune::Key::Enter if list.selected.is_some() => {
            let i = list.selected.unwrap();
            accept(s, i);
            s.submit_path();
        }
        _ => return false,
    }
    true
}

pub(crate) fn menu(edit: &PathEdit, appearance: theme::Appearance) -> Option<El> {
    let p = appearance.palette();
    let list = &edit.suggestions;
    if list.rows.is_empty() {
        return None;
    }
    Some(
        col()
            .key("path-field/results")
            .anchored_fit(
                "path-field/container",
                rune::Side::Bottom,
                rune::Align::Start,
                4.0,
            )
            .w(300.0)
            .shadow(5.0, 18.0, p.shadow.ink().alpha(0.14))
            .padding(4.0)
            .radius(theme::RADIUS_LG)
            .fill(p.surface_overlay.ink())
            .border(1.0, p.border.ink())
            .role("listbox")
            .preserve_focus_on_press(true)
            .children(list.rows.iter().enumerate().map(|(i, (name, value))| {
                let mut item = row()
                    .key(format!("path-field/result/{i}"))
                    .h(metrics::MENU_ROW)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(theme::RADIUS_SM)
                    .focusable(false)
                    .preserve_focus_on_press(true)
                    .role("option")
                    .a11y_selected(list.selected == Some(i))
                    .label(value.clone())
                    .cursor(rune::Cursor::Pointer)
                    .hover_fill(p.surface_hover.ink())
                    .on_press(move |s: &mut AppState| {
                        accept(s, i);
                    })
                    .child(super::super::glyph(
                        &icons::FOLDER,
                        14.0,
                        p.text_muted.ink(),
                    ))
                    .child(
                        txt(name.clone(), TYPE_BODY, p.text_primary.ink())
                            .shrink()
                            .truncate(),
                    );
                if list.selected == Some(i) {
                    item = item.fill(p.surface_active.ink());
                }
                item
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_completion_filters_and_preserves_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir_all(base.join("sub/Árbol")).unwrap();
        std::fs::write(base.join("sub/árchivo"), b"").unwrap();
        assert_eq!(
            scan(base, "sub/á", None).rows,
            [("Árbol".into(), "sub/Árbol/".into())]
        );
        assert_eq!(scan(base, "~/sub/", Some(base)).rows[0].1, "~/sub/Árbol/");
        assert!(scan(base, "missing/", None).rows.is_empty());
    }

    #[test]
    fn path_completion_limits_sorted_results() {
        let tmp = tempfile::tempdir().unwrap();
        for i in (0..10).rev() {
            std::fs::create_dir(tmp.path().join(format!("dir{i}"))).unwrap();
        }
        let rows = scan(tmp.path(), "di", None).rows;
        assert_eq!(rows.len(), LIMIT);
        assert_eq!(rows[0].0, "dir0");
        assert_eq!(rows[LIMIT - 1].0, "dir6");
    }
    #[test]
    fn path_completion_pointer_keyboard_and_blur() {
        use crate::views::shell::{self, ShellView};
        use rune::{Key, KeyEvent, Mods};
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let tmp = tempfile::tempdir().unwrap();
                std::fs::create_dir(tmp.path().join("alpha")).unwrap();
                std::fs::create_dir(tmp.path().join("alpine")).unwrap();
                let mut state = AppState {
                    shell: ShellView::sample(),
                    ..Default::default()
                };
                state
                    .workspace
                    .open_tab(tmp.path(), cajonera_core::ViewMode::Details);
                state.sync_shell();
                let mut rt = rune::Runtime::new(
                    state,
                    |s: &AppState, _| shell::view(s, &s.shell),
                    (1180., 760.),
                    rune::Env::new(true, 1.),
                );
                let _ = rt.frame(0.);
                for mouse in [false, true] {
                    rt.click("breadcrumbs/edit-target");
                    let _ = rt.frame(0.016);
                    for ch in ["a", "l"] {
                        rt.key(KeyEvent {
                            key: Key::Text(ch.into()),
                            mods: Mods::NONE,
                        });
                        let _ = rt.frame(0.016);
                    }
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                    while !poll(&mut rt.state) {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "{:?}",
                            editor(&mut rt.state)
                        );
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    rt.update(|_, _| {});
                    let _ = rt.frame(0.016);
                    assert!(rt.find("path-field/result/1").is_some());
                    if mouse {
                        let (x, y) = rt.find("path-field/result/1").unwrap();
                        assert_eq!(rt.presented_focus_key(), Some("path-field"));
                        rt.pointer_move(x, y);
                        let _ = rt.frame(0.016);
                        assert_eq!(rt.presented_focus_key(), Some("path-field"), "after move");
                        rt.pointer_down(x, y);
                        let _ = rt.frame(0.016);
                        assert_eq!(rt.presented_focus_key(), Some("path-field"));
                        rt.pointer_up(x, y);
                    } else {
                        for key in [Key::Up, Key::Right] {
                            rt.key(KeyEvent {
                                key,
                                mods: Mods::NONE,
                            });
                            let _ = rt.frame(0.016);
                        }
                    }
                    let _ = rt.frame(0.016);
                    assert_eq!(
                        editor(&mut rt.state)
                            .unwrap_or_else(|| panic!("editor lost, mouse={mouse}"))
                            .text
                            .text,
                        format!("alpine{MAIN_SEPARATOR}")
                    );
                    assert_eq!(rt.presented_focus_key(), Some("path-field"));
                    rt.click("toolbar/search");
                    let _ = rt.frame(0.016);
                    assert!(editor(&mut rt.state).is_none());
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
