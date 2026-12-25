//! The native trash is queried only while its panel is open. Mutations consume
//! the displayed snapshot; they never empty a newer listing implicitly.
use super::layout::text_button;
use super::*;
use cajonera_core::fsops::bin::{self, Item};
use rune::task::Reply;
use rune_kit::ScrollBar as _;

#[derive(Default)]
pub struct Trash {
    pub open: bool,
    confirm: bool,
    items: Vec<Item>,
    job: Option<Reply<Result<Vec<Item>, String>>>,
    error: Option<String>,
    mutating: bool,
}

enum Action {
    List,
    Restore(usize),
    Empty,
}

pub fn open(s: &mut AppState) {
    s.trash.open = true;
    start(s, Action::List);
}

fn close(s: &mut AppState) {
    if s.trash.mutating {
        s.trash.open = false;
    } else {
        s.trash = Trash::default();
    }
}

fn start(s: &mut AppState, action: Action) {
    let trash = &mut s.trash;
    if trash.job.is_some() {
        return;
    }
    if matches!(action, Action::Empty) && !trash.confirm {
        return;
    }
    let snapshot = std::mem::take(&mut trash.items);
    trash.confirm = false;
    trash.error = None;
    trash.mutating = !matches!(action, Action::List);
    match rune::task::spawn_reply("native-trash", s.wake.clone(), move || {
        match action {
            Action::List => {}
            Action::Restore(index) => {
                if let Some(item) = snapshot.into_iter().nth(index) {
                    bin::restore(item)?;
                }
            }
            Action::Empty => bin::empty(snapshot)?,
        }
        bin::list()
    }) {
        Ok(job) => trash.job = Some(job),
        Err(e) => {
            trash.error = Some(e.to_string());
            trash.mutating = false;
        }
    }
}

pub fn poll(s: &mut AppState) -> bool {
    let Some(reply) = s.trash.job.as_mut().and_then(Reply::take) else {
        return false;
    };
    s.trash.job = None;
    if std::mem::take(&mut s.trash.mutating) {
        s.dirty_panes.extend(s.visible_panes());
    }
    match reply.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(items) => {
            s.shell.sidebar.trash_count = items.len() as u32;
            if s.trash.open {
                s.trash.items = items;
            }
        }
        Err(error) => {
            if s.trash.open {
                s.trash.error = Some(error);
            } else {
                s.push_toast(ToastLevel::Error, error);
            }
        }
    }
    true
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let trash = &s.trash;
    let count = trash.items.len();
    let mut body = col()
        .key("trash")
        .w(580.0)
        .padding(20.0)
        .gap(14.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("trash.title"))
        .modal(true, close)
        .child(txt(t("trash.title"), TYPE_HEADING, p.text_primary.ink()));
    let mut buttons = row().justify_end().gap(10.0);
    if trash.confirm {
        body = body
            .child(txt(
                t("trash.empty_confirm"),
                TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            ))
            .child(txt(
                i18n::plural("trash.empty_message", count as u64),
                TYPE_BODY,
                p.danger.ink(),
            ));
        buttons = buttons
            .child(
                text_button(t("common.cancel"), a, false, |s, _| s.trash.confirm = false)
                    .key("trash/cancel")
                    .autofocus()
                    .default_button(),
            )
            .child(
                text_button(t("trash.empty"), a, false, |s, _| start(s, Action::Empty))
                    .key("trash/confirm"),
            );
    } else {
        if trash.job.is_some() {
            body = body.child(txt(t("common.loading"), TYPE_BODY, p.text_muted.ink()));
        } else if let Some(error) = &trash.error {
            body = body.child(txt(error.clone(), TYPE_BODY, p.danger.ink()).wrap());
        } else if count == 0 {
            body = body.child(txt(t("trash.empty_state"), TYPE_BODY, p.text_muted.ink()));
        } else {
            let rows = col()
                .key("trash/items")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    52.0,
                    |s: &AppState, i| {
                        s.trash
                            .items
                            .get(i)
                            .map(|item| item.id.to_string_lossy())
                            .unwrap_or_default()
                    },
                    move |s: &AppState, i| {
                        let Some(item) = s.trash.items.get(i) else {
                            return row().h(52.0);
                        };
                        let origin = item.original_parent.display().to_string();
                        row()
                            .w_full()
                            .h(52.0)
                            .center_y()
                            .gap(12.0)
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(3.0)
                                    .child(
                                        txt(
                                            item.name.to_string_lossy(),
                                            TYPE_BODY_MEDIUM,
                                            p.text_primary.ink(),
                                        )
                                        .truncate(),
                                    )
                                    .child(
                                        txt(origin.clone(), TYPE_SMALL, p.text_muted.ink())
                                            .truncate()
                                            .help(origin),
                                    ),
                            )
                            .child(
                                text_button(t("ops.restore"), a, false, move |s, _| {
                                    start(s, Action::Restore(i))
                                })
                                .key(format!("trash/restore/{i}")),
                            )
                    },
                );
            body = body.child(
                col()
                    .key("trash/viewport")
                    .w_full()
                    .h((count as f32 * 52.0).min(312.0))
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(rows)
                    .scroll_bar_styled(p.scroll_bar_style()),
            );
            buttons = buttons.child(
                text_button(t("trash.empty"), a, false, |s, _| s.trash.confirm = true)
                    .key("trash/empty"),
            );
        }
        if trash.job.is_none() {
            buttons = buttons.child(
                text_button(t("nav.reload"), a, false, |s, _| start(s, Action::List))
                    .key("trash/reload"),
            );
        }
        buttons = buttons.child(
            text_button(t("common.close"), a, true, |s, _| close(s))
                .key("trash/close")
                .autofocus(),
        );
    }
    el().key("overlay/trash")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG))
        .child(body.child(buttons))
}
