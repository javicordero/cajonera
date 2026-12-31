//! The status bar: item and selection counts, the active operation's mini progress,
//! clipboard and task-center affordances (design §2.1 and §3.1).

use super::{Ink, icons, metrics, mono, txt};
use crate::i18n::{self, plural, plural_key, t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_MICRO, TYPE_MONO_SMALL, TYPE_SMALL};
use rune::{El, Tx, el, row};

/// An operation waiting for a disk or share to return.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct OpWaitingView {
    /// Volume or share name.
    pub device: String,
    /// Where it was mounted.
    pub root: std::path::PathBuf,
    /// Another volume is mounted in its place.
    pub another: bool,
}

/// A running operation, compacted for the status bar.
#[derive(Clone, Debug, Default, Hash)]
pub struct OpProgressView {
    /// Operation id, for cancel.
    pub id: u64,
    /// Already-translated operation name ("Copy", "Move to Trash").
    pub operation: String,
    /// Files completed.
    pub done: u64,
    /// Files planned, while planning is still unknown.
    pub total: Option<u64>,
    /// Percentage 0..=100, when known.
    pub percent: Option<u32>,
    /// Bytes done and planned, when the operation writes them.
    pub bytes: Option<(u64, u64)>,
    /// Speed and time left, as far as they are known.
    pub pace: cajonera_core::Pace,
    /// File being processed.
    pub current: Option<String>,
    /// Whether the operation can be cancelled.
    pub cancellable: bool,
    /// Set while the operation waits for a disconnected volume or share.
    pub waiting: Option<OpWaitingView>,
}

impl OpProgressView {
    /// The percentage, derived from done/total when it was not supplied.
    pub fn resolved_percent(&self) -> Option<u32> {
        self.percent.or_else(|| {
            self.total
                .filter(|t| *t > 0)
                .map(|t| ((self.done.saturating_mul(100) / t).min(100)) as u32)
        })
    }

    /// "120 MiB/s · 2 min left", or what is known of it.
    pub fn pace_text(&self) -> Option<String> {
        let speed = self.pace.bytes_per_second.map(i18n::speed).or_else(|| {
            self.pace.files_per_second.map(|rate| {
                let count = if rate == 0 {
                    "<1".into()
                } else {
                    rate.to_string()
                };
                t_args(
                    &i18n::plural_key("ops.progress.rate", rate.max(1)),
                    &[("count", count)],
                )
            })
        });
        let left = self.pace.remaining.map(i18n::time_left);
        match (speed, left) {
            (Some(speed), Some(left)) => Some(format!("{speed} · {left}")),
            (speed, left) => speed.or(left),
        }
    }

    /// "1.2 GiB of 10 GiB".
    pub fn bytes_text(&self) -> Option<String> {
        self.bytes.map(|(done, total)| {
            t_args(
                "ops.progress.bytes",
                &[("done", i18n::size(done)), ("total", i18n::size(total))],
            )
        })
    }
}

/// The status bar's state.
#[derive(Clone, Debug, Default, Hash)]
pub struct StatusView {
    /// Entries in the active pane.
    pub items: u64,
    /// The active pane shows the home page: there are no items to count.
    pub home: bool,
    /// Listing size before active filters.
    pub unfiltered_items: Option<u64>,
    /// Results while a search replaces the listing.
    pub search_results: Option<u64>,
    /// Selected entries.
    pub selected: u64,
    /// Sum of selected file sizes (folders contribute 0).
    pub selected_size: u64,
    /// The operation to show in the middle slot.
    pub operation: Option<OpProgressView>,
    /// Operations waiting behind the running one.
    pub queued: u32,
    /// Items in the clipboard.
    pub clipboard: u32,
    /// Free bytes on the current filesystem.
    pub free: Option<u64>,
    /// Current filesystem is mounted read-only.
    pub read_only: bool,
    /// Icon zoom, when the icons view is active.
    pub zoom_percent: Option<u32>,
    /// Running and queued tasks.
    pub tasks: u32,
    /// Operations currently waiting for a disconnected disk or share.
    pub waiting_tasks: u32,
    /// Interrupted operations recovered from a previous run.
    pub recovered_tasks: u32,
    /// Items in the trash, while the trash is shown.
    pub trash_count: Option<u64>,
    /// Transient inline message (an error keeps the listing visible).
    pub message: Option<String>,
    /// The open folder has a saved view, its own or an inherited one.
    pub folder_view: Option<crate::folder_views::Hint>,
    /// The button that tags the selection.
    pub tags: super::shell::tag_panel::TagButton,
    /// The shortcut that does the same.
    pub tags_shortcut: String,
    /// Narrow window: no center slot, no clipboard.
    pub narrow: bool,
}

impl StatusView {
    /// A representative status bar for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        Self {
            items: 12,
            home: false,
            unfiltered_items: None,
            search_results: None,
            selected: 3,
            selected_size: 1_258_291,
            operation: Some(OpProgressView {
                id: 1,
                operation: t("ops.copy"),
                done: 2,
                total: Some(5),
                percent: Some(48),
                bytes: None,
                pace: Default::default(),
                current: None,
                cancellable: true,
                waiting: None,
            }),
            queued: 0,
            clipboard: 2,
            free: Some(128 * 1024 * 1024 * 1024),
            read_only: false,
            zoom_percent: Some(100),
            tasks: 3,
            waiting_tasks: 0,
            recovered_tasks: 0,
            trash_count: None,
            message: None,
            folder_view: None,
            tags: Default::default(),
            tags_shortcut: String::new(),
            narrow: false,
        }
    }
}

/// The status bar, 30px tall with a 1px top border (design §3.1).
pub fn status_bar(m: &StatusView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();

    let mut left_text = if m.selected > 0 {
        t_args(
            &plural_key("view.status.selected", m.selected),
            &[
                ("count", m.selected.to_string()),
                ("size", i18n::size(m.selected_size)),
            ],
        )
    } else if let Some(results) = m.search_results {
        plural("search.results", results)
    } else if m.home {
        t("home.title")
    } else {
        plural("view.status.items", m.items)
    };

    if let Some(total) = m.unfiltered_items {
        let visible = t_args(
            "filter_row.visible",
            &[
                ("count", m.search_results.unwrap_or(m.items).to_string()),
                ("total", total.to_string()),
            ],
        );
        left_text = if m.selected > 0 {
            format!("{visible}  ·  {left_text}")
        } else {
            visible
        };
    }

    let mut left = row().key("status/left").shrink().gap(8.0).center_y().child(
        txt(
            left_text,
            if m.selected > 0 {
                TYPE_MICRO
            } else {
                theme::TYPE_CAPTION
            },
            if m.selected > 0 {
                p.accent.ink()
            } else {
                p.text_secondary.ink()
            },
        )
        .shrink()
        .truncate(),
    );
    if let Some(message) = &m.message {
        left = left.child(
            txt(message.clone(), TYPE_SMALL, p.danger.ink())
                .shrink()
                .truncate(),
        );
    }

    let center = if m.narrow {
        el().grow(1.0)
    } else {
        operation_slot(m, appearance)
    };

    let mut right = row().key("status/right").shrink().gap(10.0).center_y();
    if let Some(hint) = &m.folder_view {
        right = right.child(folder_view_button(hint, m.narrow, appearance));
    }
    if !m.narrow && m.clipboard > 0 {
        right = right.child(
            row()
                .key("status/clipboard")
                .gap(4.0)
                .center_y()
                .label(t("ops.paste"))
                .help(t("ops.paste"))
                .child(super::glyph(&icons::CLIPBOARD, 12.0, p.text_muted.ink()))
                .child(txt(
                    m.clipboard.to_string(),
                    TYPE_MICRO,
                    p.text_secondary.ink(),
                )),
        );
    }
    if let Some(free) = m.free.filter(|_| !m.narrow) {
        right = right.child(
            row()
                .gap(6.0)
                .center_y()
                .child(super::glyph(&icons::DRIVE, 14.0, p.text_muted.ink()))
                .child(txt(
                    t_args("view.status.free_space", &[("size", i18n::size(free))]),
                    TYPE_SMALL,
                    p.text_muted.ink(),
                )),
        );
    }
    if m.read_only {
        right = right.child(
            super::glyph(&icons::WARNING, 12.0, p.warning.ink()).help(t("ops.error.read_only")),
        );
    }
    if let Some(zoom) = m.zoom_percent {
        right = right.child(mono(
            format!("{zoom}%"),
            TYPE_MONO_SMALL,
            p.text_muted.ink(),
        ));
    }
    if let Some(trash) = m.trash_count {
        right = right.child(
            super::badge(appearance, trash.min(u32::MAX as u64) as u32, false)
                .label(t("nav.sidebar.trash")),
        );
    }
    let has_recovered = m.recovered_tasks > 0;
    let total_tasks = m.tasks.saturating_add(m.recovered_tasks);
    right = right.child(
        row()
            .key("status/tasks")
            .h(20.0)
            .px(4.0)
            .gap(4.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .focusable(true)
            .role("button")
            .label(t("tasks.open"))
            .help(t("tasks.open"))
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, _: &mut Tx| {
                s.shell.overlays.task_center = !s.shell.overlays.task_center;
            })
            .child(super::glyph(
                if (has_recovered && m.tasks == 0) || m.waiting_tasks > 0 {
                    &icons::WARNING
                } else {
                    &icons::TASK
                },
                12.0,
                if m.waiting_tasks > 0 {
                    p.warning.ink()
                } else if m.tasks > 0 {
                    p.accent.ink()
                } else if has_recovered {
                    p.warning.ink()
                } else {
                    p.text_muted.ink()
                },
            ))
            .child(txt(
                total_tasks.to_string(),
                TYPE_MICRO,
                if (has_recovered && m.tasks == 0) || m.waiting_tasks > 0 {
                    p.warning.ink()
                } else {
                    p.text_secondary.ink()
                },
            )),
    );
    if let Some(button) = super::shell::tag_panel::button(m.tags, &m.tags_shortcut, appearance) {
        right = right.child(button);
    }

    row()
        .key("status-bar")
        .w_full()
        .h(super::sizing::px(super::sizing::Status, metrics::STATUS))
        .on_secondary_press(|s: &mut AppState, _, tx| {
            super::sizing::open(s, tx, super::sizing::Status)
        })
        .px(14.0)
        .gap(8.0)
        .center_y()
        .role("status")
        .fill(crate::theme::window_fill(p.surface).ink())
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle.ink())
        .child(left)
        .child(center)
        .child(right)
}

/// Says that this folder has a saved view and opens the menu to change it.
fn folder_view_button(
    hint: &crate::folder_views::Hint,
    narrow: bool,
    appearance: theme::Appearance,
) -> El {
    const KEY: &str = "status-bar/status/right/folder-view";
    let p = appearance.palette();
    let text = if hint.changed {
        t_args("folder_view.hint.changed", &[("view", hint.label.clone())])
    } else {
        hint.label.clone()
    };
    let mut button = row()
        .key("folder-view")
        .h(20.0)
        .px(4.0)
        .gap(5.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(text.clone())
        .help(t("folder_view.menu"))
        .cursor(rune::Cursor::Pointer)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(|_: &mut AppState, tx: &mut Tx| {
            tx.read_layout(KEY, |s: &mut AppState, rect: Option<[f32; 4]>, tx| {
                let point = rect.map(|r| (r[0], r[1]));
                super::shell::open_folder_view_menu(s, point, KEY.into(), tx);
            });
        })
        .child(super::glyph(&icons::FOLDER_VIEW, 12.0, p.text_muted.ink()));
    if !narrow {
        button = button.child(txt(text, TYPE_SMALL, p.text_secondary.ink()).truncate());
    }
    button
}

fn operation_slot(m: &StatusView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let Some(op) = &m.operation else {
        if m.queued > 0 {
            return row()
                .grow(1.0)
                .justify_center()
                .child(super::badge(appearance, m.queued, false));
        }
        return el().grow(1.0);
    };
    if let Some(waiting) = &op.waiting {
        let key = if waiting.another {
            "ops.waiting.another"
        } else {
            "ops.waiting.device"
        };
        let label = t_args(key, &[("device", waiting.device.clone())]);
        let id = op.id;
        let mut slot = row()
            .key("status/operation")
            .grow(1.0)
            .min_w(0.0)
            .justify_center()
            .gap(8.0)
            .center_y()
            .child(super::glyph(&icons::WARNING, 12.0, p.warning.ink()))
            .child(
                txt(label.clone(), TYPE_SMALL, p.text_primary.ink())
                    .shrink()
                    .truncate()
                    .help(label),
            )
            .child(
                row()
                    .key("status/operation/skip-finish")
                    .h(20.0)
                    .px(8.0)
                    .center()
                    .radius(theme::RADIUS_SM)
                    .focusable(true)
                    .role("button")
                    .cursor(rune::Cursor::Pointer)
                    .label(t("ops.waiting.skip_finish"))
                    .fill(p.surface_hover.ink())
                    .hover_fill(p.surface_active.ink())
                    .press_fill(p.surface_active.ink())
                    .focus_ring(2.0, 1.0, p.focus_ring.ink())
                    .on_press(move |s: &mut AppState, _: &mut Tx| s.finish_waiting_operation(id))
                    .child(txt(
                        t("ops.waiting.skip_finish"),
                        TYPE_MICRO,
                        p.text_primary.ink(),
                    )),
            );
        if op.cancellable {
            slot = slot.child(
                row()
                    .key("status/operation/cancel")
                    .size(16.0, 16.0)
                    .center()
                    .radius(theme::RADIUS_XS)
                    .focusable(true)
                    .role("button")
                    .label(t("ops.progress.cancel"))
                    .hover_fill(p.surface_active.ink())
                    .press_fill(p.surface_hover.ink())
                    .focus_ring(2.0, 1.0, p.focus_ring.ink())
                    .on_press(move |s: &mut AppState, _: &mut Tx| s.cancel_operation(id))
                    .child(super::glyph(&icons::CLOSE, 10.0, p.text_muted.ink())),
            );
        }
        return slot;
    }
    let mut name = txt(op.operation.clone(), TYPE_SMALL, p.text_primary.ink()).truncate();
    if let Some(current) = &op.current {
        name = name.help(t_args("ops.progress.current", &[("name", current.clone())]));
    }
    let mut slot = row()
        .key("status/operation")
        .grow(1.0)
        .min_w(0.0)
        .justify_center()
        .gap(8.0)
        .center_y()
        .child(name);
    if let Some(percent) = op.resolved_percent() {
        slot = slot.child(progress_bar(percent, appearance)).child(mono(
            format!("{percent}%"),
            TYPE_MONO_SMALL,
            p.text_secondary.ink(),
        ));
    } else if let Some(total) = op.total {
        slot = slot.child(txt(
            t_args(
                &plural_key("ops.progress.files", total),
                &[("done", op.done.to_string()), ("total", total.to_string())],
            ),
            TYPE_MONO_SMALL,
            p.text_secondary.ink(),
        ));
    }
    if let Some(pace) = op.pace_text() {
        slot = slot.child(
            txt(pace, TYPE_SMALL, p.text_secondary.ink())
                .key("status/operation/pace")
                .shrink()
                .truncate(),
        );
    }
    if op.cancellable {
        slot = slot.child(
            row()
                .key("status/operation/cancel")
                .size(16.0, 16.0)
                .center()
                .radius(theme::RADIUS_XS)
                .focusable(true)
                .role("button")
                .label(t("ops.progress.cancel"))
                .hover_fill(p.surface_active.ink())
                .press_fill(p.surface_hover.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press({
                    let id = op.id;
                    move |s: &mut AppState, _: &mut Tx| s.cancel_operation(id)
                })
                .child(super::glyph(&icons::CLOSE, 10.0, p.text_muted.ink())),
        );
    }
    slot
}

fn progress_bar(percent: u32, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let ratio = percent.min(100) as f32 / 100.0;
    row()
        .key("status/operation/bar")
        .w(64.0)
        .h(4.0)
        .radius(2.0)
        .fill(p.surface_active.ink())
        .child(
            el().h_full()
                .grow(ratio * 100.0)
                .radius(2.0)
                .fill(p.accent.ink()),
        )
        .child(el().h_full().grow((1.0 - ratio) * 100.0))
}
