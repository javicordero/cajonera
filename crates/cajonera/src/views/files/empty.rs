//! Empty, loading and error states for the file area (design §5.18).

use rune::{El, LiveRegion, Tx, col, el, row, text};

use super::{FilesHost, ListingUi, tr};
use crate::theme::{Palette, TYPE_BODY, TYPE_HEADING, TYPE_MONO, TYPE_SMALL};
use crate::views::{glyph, icons};

/// Which empty message to show.
#[derive(Clone, Copy, Debug)]
pub enum EmptyKind<'a> {
    /// A directory with no entries.
    Folder,
    /// A virtual file-kind category with no remaining files.
    Category,
    /// A search or filter with no matches.
    NoResults(&'a str),
}

/// Headline and body for an empty kind.
fn empty_text(kind: EmptyKind<'_>) -> (String, String) {
    match kind {
        EmptyKind::Folder => (
            tr("view.empty", "This folder is empty"),
            tr("view.empty.body", "Drop files here or paste to add them."),
        ),
        EmptyKind::Category => (
            tr("view.kind.empty", "No files in this category"),
            tr("view.empty.body", "Drop files here or paste to add them."),
        ),
        EmptyKind::NoResults(query) => (
            tr("view.no_results", "No matches for \"{{query}}\".").replace("{{query}}", query),
            tr(
                "view.no_results.body",
                "Try a different search or clear the filters.",
            ),
        ),
    }
}

/// Shared empty pane. Keep text readable in narrow splits and very wide windows.
pub(crate) fn empty_pane(
    p: &Palette,
    icon: &'static rune::Icon,
    title: String,
    hint: Option<String>,
) -> El {
    let mut pane = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .center()
        .gap(10.0)
        .padding(20.0)
        .role("status")
        .live_region(LiveRegion::Polite)
        .child(glyph(icon, 40.0, p.accent.to_rune()).a11y_hidden())
        .child(
            text(title)
                .font(TYPE_HEADING.rune())
                .color(p.text_primary.to_rune())
                .max_w(400.0)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .max_lines(3),
        );
    if let Some(hint) = hint {
        pane = pane.child(
            text(hint)
                .font(TYPE_BODY.rune())
                .color(p.text_secondary.to_rune())
                .max_w(340.0)
                .align(rune::Align::Center)
                .wrap(),
        );
    }
    pane
}

pub fn empty_state(p: &Palette, kind: EmptyKind<'_>) -> El {
    let icon = match kind {
        EmptyKind::Folder => &icons::EMPTY,
        EmptyKind::Category => &icons::GROUP_BY_KIND,
        EmptyKind::NoResults(_) => &icons::SEARCH,
    };
    let (headline, body) = empty_text(kind);
    empty_pane(p, icon, headline, Some(body)).key("files/empty")
}

/// Empty folder message.
pub fn empty_folder(p: &Palette) -> El {
    empty_state(p, EmptyKind::Folder)
}

/// No-results message for an active search or filter.
///
/// [`render`] can only see entries and listing state, so the host picks this when it
/// knows a filter is active.
pub fn no_results(p: &Palette, query: &str) -> El {
    empty_state(p, EmptyKind::NoResults(query))
}

/// Eight skeleton rows while the first page is on its way.
pub fn loading_skeletons(p: &Palette, rows: usize) -> El {
    let mut content = col()
        .key("files/loading")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .py(4.0)
        .role("status")
        .busy(true)
        .label(tr("view.loading", "Loading folder."));
    for i in 0..rows {
        content = content.child(skeleton_row(p, i));
    }
    content
}

fn skeleton_row(p: &Palette, i: usize) -> El {
    let bar = |w: f32| {
        el().h(12.0)
            .w(w)
            .radius(3.0)
            .fill(p.skeleton_base.to_rune())
    };
    row()
        .key(format!("skeleton/{i}"))
        .h(28.0)
        .w_full()
        .px(10.0)
        .gap(12.0)
        .center_y()
        .a11y_hidden()
        .child(
            el().size(16.0, 16.0)
                .radius(3.0)
                .fill(p.skeleton_base.to_rune()),
        )
        .child(bar(if i.is_multiple_of(3) { 220.0 } else { 160.0 }))
        .child(bar(64.0))
}

/// Keep the loading announcement out of layout while rows stream in.
pub fn loading_status() -> El {
    el().key("files/loading-status")
        .pin(Some(0.0), Some(0.0), None, None)
        .size(1.0, 1.0)
        .role("progressbar")
        .label(tr("common.loading", "Loading."))
}

/// Which notice (if any) the file area shows for a listing state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NoticeKind {
    None,
    Skeletons,
    ErrorPanel,
    ErrorBanner,
    AwayPanel,
    AwayBanner,
    Empty,
    NoResults,
}

fn notice_kind(empty: bool, listing: &ListingUi, filter: Option<&str>) -> NoticeKind {
    match listing {
        ListingUi::Loading if empty => NoticeKind::Skeletons,
        ListingUi::Failed { .. } if empty => NoticeKind::ErrorPanel,
        ListingUi::Failed { .. } => NoticeKind::ErrorBanner,
        ListingUi::Away { .. } if empty => NoticeKind::AwayPanel,
        ListingUi::Away { .. } => NoticeKind::AwayBanner,
        ListingUi::Ready if empty => match filter {
            Some(query) if !query.is_empty() => NoticeKind::NoResults,
            _ => NoticeKind::Empty,
        },
        _ => NoticeKind::None,
    }
}

/// The state to show instead of (or above) rows, if any.
pub fn render<S: FilesHost>(s: &S) -> Option<El> {
    match notice_kind(s.entries().is_empty(), &s.files().listing, s.filter_query()) {
        // Do not flash list-shaped placeholders between two grids.
        NoticeKind::Skeletons
            if matches!(
                s.files().mode,
                cajonera_core::ViewMode::Grid | cajonera_core::ViewMode::Photos
            ) =>
        {
            Some(loading_skeletons(&s.palette(), 0))
        }
        NoticeKind::Skeletons => Some(loading_skeletons(&s.palette(), 8)),
        NoticeKind::ErrorPanel => Some(error_panel(s)),
        NoticeKind::ErrorBanner => Some(error_banner(s)),
        NoticeKind::AwayPanel => Some(away_panel(&s.palette(), away_device(&s.files().listing))),
        NoticeKind::AwayBanner => Some(away_banner(&s.palette(), away_device(&s.files().listing))),
        NoticeKind::Empty => {
            if s.files().mode == cajonera_core::ViewMode::Grid
                && s.files().grid.active_kind().is_some()
            {
                Some(empty_state(&s.palette(), EmptyKind::Category))
            } else if s.files().mode == cajonera_core::ViewMode::Photos {
                Some(super::photos::no_photos(&s.palette()))
            } else {
                Some(empty_folder(&s.palette()))
            }
        }
        NoticeKind::NoResults => {
            let query = s.filter_query().unwrap_or_default();
            Some(no_results(&s.palette(), query))
        }
        NoticeKind::None => None,
    }
}

fn error_parts<S: FilesHost>(s: &S) -> Option<(String, String)> {
    match &s.files().listing {
        ListingUi::Failed { path, reason } => Some((path.display().to_string(), reason.clone())),
        _ => None,
    }
}

/// Why a folder could not be listed, in the user's language when the reason is known.
pub(crate) fn listing_error(error: &cajonera_core::FsError) -> String {
    use cajonera_core::FsError;
    match error {
        FsError::NotFound { .. } => crate::i18n::t("view.error.missing"),
        FsError::PermissionDenied { .. } => crate::i18n::t("ops.error.permission"),
        FsError::PasswordRequired { .. } => crate::i18n::t("view.error.password"),
        other => other.to_string(),
    }
}

fn away_device(listing: &ListingUi) -> &str {
    match listing {
        ListingUi::Away { device } => device,
        _ => "",
    }
}

fn away_title(device: &str) -> String {
    crate::i18n::t_args("ops.error.disconnected", &[("device", device.to_owned())])
}

/// Instead of the files of a disconnected disk that an operation waits for. It is no error
/// and there is nothing to press: the folder comes back with the disk.
pub(crate) fn away_panel(p: &Palette, device: &str) -> El {
    col()
        .key("files/away")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(8.0)
        .padding(32.0)
        .role("status")
        .child(glyph(&icons::WARNING, 48.0, p.warning.to_rune()).a11y_hidden())
        .child(
            text(away_title(device))
                .max_w(440.0)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .max_lines(3)
                .font(TYPE_HEADING.rune())
                .color(p.text_primary.to_rune()),
        )
        .child(
            text(crate::i18n::t("view.away.hint"))
                .max_w(440.0)
                .align(rune::Align::Center)
                .max_lines(3)
                .font(TYPE_BODY.rune())
                .color(p.text_secondary.to_rune()),
        )
}

/// The same as a slim strip over the rows known before the disk left.
pub(crate) fn away_banner(p: &Palette, device: &str) -> El {
    row()
        .key("files/away-banner")
        .w_full()
        .h(36.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(p.warning.to_rune().alpha(0.10))
        .border(1.0, p.warning.to_rune().alpha(0.28))
        .role("status")
        .child(glyph(&icons::WARNING, 14.0, p.warning.to_rune()).a11y_hidden())
        .child(
            text(away_title(device))
                .font(TYPE_SMALL.rune())
                .color(p.text_primary.to_rune())
                .max_lines(1)
                .shrink(),
        )
        .child(
            text(crate::i18n::t("view.away.hint"))
                .font(TYPE_SMALL.rune())
                .color(p.text_secondary.to_rune())
                .max_lines(1)
                .grow(1.0)
                .shrink(),
        )
}

/// Full-pane error panel with Retry and Open parent (design §5.18).
pub fn error_panel<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let (path, reason) = error_parts(s).unwrap_or_default();
    col()
        .key("files/error")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(8.0)
        .padding(32.0)
        .role("alert")
        .child(glyph(&icons::WARNING, 48.0, p.danger.to_rune()).a11y_hidden())
        .child(
            text(tr("view.error.title", "Can't open this folder"))
                .font(TYPE_HEADING.rune())
                .color(p.text_primary.to_rune()),
        )
        .child(
            text(reason)
                .max_w(440.0)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .max_lines(4)
                .font(TYPE_BODY.rune())
                .color(p.text_secondary.to_rune()),
        )
        .child(
            text(path.clone())
                .font(mono_style())
                .color(p.text_muted.to_rune())
                .max_w(480.0)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .max_lines(3)
                .help(path),
        )
        .child(
            row()
                .gap(8.0)
                .mt(8.0)
                .child(
                    button(tr("view.open_parent", "Open Parent Folder"), false, &p)
                        .on_press(|s: &mut S, tx: &mut Tx| s.open_parent(tx)),
                )
                .child(
                    button(tr("common.retry", "Retry"), true, &p)
                        .on_press(|s: &mut S, tx: &mut Tx| s.retry_listing(tx)),
                ),
        )
}

/// Slim error strip over partial rows.
pub fn error_banner<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let (path, reason) = error_parts(s).unwrap_or_default();
    row()
        .key("files/error-banner")
        .w_full()
        .h(36.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(p.danger_muted.to_rune())
        .border(1.0, p.danger.to_rune())
        .role("alert")
        .child(glyph(&icons::WARNING, 14.0, p.danger.to_rune()).a11y_hidden())
        .child(
            text(crate::i18n::t_args("view.error.read", &[("error", reason)]))
                .font(TYPE_SMALL.rune())
                .color(p.text_secondary.to_rune())
                .max_lines(1)
                .grow(1.0)
                .shrink(),
        )
        .child(
            text(path)
                .font(mono_style())
                .color(p.text_muted.to_rune())
                .max_lines(1)
                .shrink(),
        )
        .child(
            crate::views::look(&p)
                .small(&tr("common.retry", "Retry"), rune_settings::Tone::Soft)
                .on_press(|s: &mut S, tx: &mut Tx| s.retry_listing(tx)),
        )
}

fn mono_style() -> rune::tok::TextStyle {
    TYPE_MONO.rune().mono()
}

fn button(label: String, primary: bool, p: &Palette) -> El {
    crate::views::look(p).button(&label, primary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn no_results_text_keeps_the_query_and_drops_the_placeholder() {
        let (headline, body) = empty_text(EmptyKind::NoResults("*.rs"));
        assert!(headline.contains("*.rs"));
        assert!(!headline.contains("{{query}}"));
        assert!(!body.is_empty());
    }

    #[test]
    fn notice_selection_follows_listing_state() {
        assert_eq!(
            notice_kind(true, &ListingUi::Loading, None),
            NoticeKind::Skeletons
        );
        assert_eq!(
            notice_kind(false, &ListingUi::Loading, None),
            NoticeKind::None
        );
        let failed = ListingUi::Failed {
            path: PathBuf::from("/nope"),
            reason: "denied".into(),
        };
        assert_eq!(notice_kind(true, &failed, None), NoticeKind::ErrorPanel);
        assert_eq!(notice_kind(false, &failed, None), NoticeKind::ErrorBanner);
        let away = ListingUi::Away {
            device: "USB".into(),
        };
        assert_eq!(notice_kind(true, &away, None), NoticeKind::AwayPanel);
        assert_eq!(notice_kind(false, &away, None), NoticeKind::AwayBanner);
        assert_eq!(
            notice_kind(true, &ListingUi::Ready, None),
            NoticeKind::Empty
        );
        assert_eq!(
            notice_kind(false, &ListingUi::Ready, None),
            NoticeKind::None
        );
        // An active filter with no matches is a search state, not an empty folder.
        assert_eq!(
            notice_kind(true, &ListingUi::Ready, Some("*.rs")),
            NoticeKind::NoResults
        );
        assert_eq!(
            notice_kind(true, &ListingUi::Ready, Some("")),
            NoticeKind::Empty
        );
    }
}
