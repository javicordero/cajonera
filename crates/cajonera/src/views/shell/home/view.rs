//! Drawing the home page. Reads memory only: see the parent module.

use super::*;
use rune_kit::ScrollBar as _;

/// The page stays readable on very wide panes.
const MAX_WIDTH: f32 = 940.0;
const PADDING: f32 = 24.0;
const PADDING_NARROW: f32 = 14.0;
/// Below this pane width the page uses its small padding.
const NARROW: f32 = 520.0;
const GAP: f32 = 8.0;
const BLOCK_GAP: f32 = 22.0;
/// A pin: big icon above its name.
const TILE_MIN: f32 = 92.0;
const TILE_HEIGHT: f32 = 104.0;
const TILE_ICON: f32 = 44.0;
/// Everything else: icon, name and a line of detail.
const CARD_MIN: f32 = 200.0;
const CARD_HEIGHT: f32 = 48.0;
const CARD_ICON: f32 = 24.0;
/// A tag: a dot and its name.
const CHIP_HEIGHT: f32 = 32.0;
const SEARCH_HEIGHT: f32 = 44.0;
/// The page never gets narrower than this.
const MIN_WIDTH: f32 = 120.0;
/// Width assumed until the first page is measured.
const FIRST_WIDTH: f32 = 720.0;

/// How the items of a block are drawn.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Tile,
    Card,
    Chip,
}

/// Width of one cell so that whole cells fill `width`.
fn cell_width(width: f32, min: f32) -> f32 {
    let columns = ((width + GAP) / (min + GAP)).floor().max(1.0);
    ((width - GAP * (columns - 1.0)) / columns).floor()
}

pub(in crate::views::shell) fn view(s: &AppState, pane: u32, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let measured = s.home_page.widths.get(&pane).copied();
    let outer = measured.or(s.home_page.last_width).unwrap_or(FIRST_WIDTH);
    let padding = if outer < NARROW {
        PADDING_NARROW
    } else {
        PADDING
    };
    let width = (outer - padding * 2.0).clamp(MIN_WIDTH, MAX_WIDTH);

    let mut page = col()
        .key(format!("home/{pane}/page"))
        .w(width)
        .gap(BLOCK_GAP)
        .child(search_field(s, pane, appearance));
    let found = results(s, pane);
    if found.is_empty() {
        if first_time(s) && !disks_first(s, pane) {
            page = page.child(welcome(&p));
        }
        for block in blocks(s, pane) {
            page = page.child(block_view(s, pane, &block, width, appearance));
        }
        page = page.child(customize_button(pane, &p));
    } else {
        page = page.child(results_view(s, pane, &found, appearance));
    }

    let content = col().w_full().py(padding).items_center().child(page);
    let mut root = col()
        .key(format!("home/{pane}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .role("region")
        .label(t("home.title"))
        // Arrows move between items as they are laid out; Tab goes in reading order.
        .directional_focus()
        .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
            let width = rect[2].round();
            if s.home_page.widths.get(&pane) != Some(&width) {
                s.home_page.widths.insert(pane, width);
                s.home_page.last_width = Some(width);
            }
        })
        .on_focus_within_change(move |s: &mut AppState, inside, _| {
            if inside {
                activate_pane(s, pane);
            }
        })
        .child(
            col()
                .key(format!("home/{pane}/scroll"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(content)
                .scroll_bar_styled(p.scroll_bar_style()),
        );
    root = drop_target(root, pane);
    if s.home_page.drop.is_some_and(|(over, _)| over == pane) {
        root = root.child(drop_hint(&p));
    }
    root
}

/// The whole page takes files and folders: they are pinned, never moved.
fn drop_target(root: El, pane: u32) -> El {
    root.accepts_payload(|_: &AppState, payload: &rune::DragPayload| accepts(payload))
        .on_payload_hover(
            move |s: &mut AppState, over: &rune::PayloadHover, _: &mut Tx| {
                hover(s, pane, None, over.over());
            },
        )
        .on_payload_drop(
            move |s: &mut AppState,
                  payload: &rune::DragPayload,
                  _: rune::PointerEvent,
                  tx: &mut Tx| {
                dropped(s, pane, payload, None);
                tx.animated();
            },
        )
        .accepts_drag(|_: &AppState, paths: &[PathBuf]| !paths.is_empty())
        .on_drop_files(move |s: &mut AppState, files: &[PathBuf], _: &mut Tx| {
            activate_pane(s, pane);
            pin(s, files, None);
        })
}

fn drop_hint(p: &theme::Palette) -> El {
    col()
        .key("home/drop-hint")
        .pin(Some(0.0), None, Some(0.0), Some(14.0))
        .items_center()
        .child(
            row()
                .px(14.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .radius(theme::RADIUS_PILL)
                .fill(p.accent.ink())
                .role("status")
                .child(glyph(&icons::PIN, 14.0, p.text_on_accent.ink()))
                .child(txt(
                    t("home.drop"),
                    TYPE_SMALL_MEDIUM,
                    p.text_on_accent.ink(),
                )),
        )
}

// ---- search --------------------------------------------------------------------------

fn search_field(s: &AppState, pane: u32, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let empty = SearchBox::default();
    let search = s.home_page.boxes.get(&pane).unwrap_or(&empty);
    let failed = search.not_found.as_ref();
    let border = if failed.is_some() { p.danger } else { p.border };
    let input = rune::text_input(&search.text, TYPE_BODY.rune())
        .key(search_key(pane))
        .grow(1.0)
        .min_w(0.0)
        .h(26.0)
        .pt(4.0)
        .single_line()
        .placeholder(t("home.search.placeholder"), p.text_muted.ink())
        .label(t("home.search.placeholder"))
        .color(p.text_primary.ink())
        .focus_ring(0.0, 0.0, p.accent.ink())
        .on_edit_opt(move |s: &mut AppState| {
            Some(&mut s.home_page.boxes.entry(pane).or_default().text)
        })
        .on_input_change(move |s: &mut AppState, _| typed(s, pane))
        .on_key_preview(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            search_keys(s, pane, ev, tx)
        })
        .on_submit(move |s: &mut AppState, tx: &mut Tx| submit(s, pane, tx));
    let mut field = row()
        .key(format!("home/{pane}/search-field"))
        .w_full()
        .h(SEARCH_HEIGHT)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .radius(theme::RADIUS_XL)
        .fill(p.surface.ink())
        .border(1.0, border.ink())
        .focus_within_ring(2.0, 0.0, p.focus_ring.ink())
        .child(glyph(&icons::SEARCH, 16.0, p.text_secondary.ink()).a11y_hidden())
        .child(input);
    if !search.text.text.is_empty() {
        field = field.child(
            crate::views::icon_button(
                appearance,
                &icons::CLOSE,
                Some(t("search.clear")),
                true,
                false,
                move |s, tx| {
                    if let Some(search) = s.home_page.boxes.get_mut(&pane) {
                        set_text(&mut search.text, "");
                    }
                    typed(s, pane);
                    tx.focus(search_key(pane), true);
                },
            )
            .key(format!("home/{pane}/search-clear"))
            .size(26.0, 26.0),
        );
    }
    let mut out = col().w_full().gap(6.0).child(field);
    if let Some(text) = failed {
        out = out.child(
            txt(
                t_args("home.search.not_found", &[("path", text.clone())]),
                TYPE_SMALL,
                p.danger.ink(),
            )
            .key(format!("home/{pane}/search-error"))
            .px(14.0)
            .role("status")
            .live_region(rune::LiveRegion::Polite)
            .wrap_anywhere(),
        );
    }
    out
}

fn results_view(s: &AppState, pane: u32, found: &[Item], appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let selected = s
        .home_page
        .boxes
        .get(&pane)
        .map_or(0, |search| search.selected.min(found.len() - 1));
    col()
        .key(format!("home/{pane}/results"))
        .w_full()
        .gap(2.0)
        .role("listbox")
        .label(t("home.search.results"))
        // The text keeps the keyboard: arrows and Enter act from there.
        .preserve_focus_on_press(true)
        .children(found.iter().enumerate().map(|(index, item)| {
            let on = index == selected;
            let target = item.target.clone();
            let mut line = row()
                .key(item.key.clone())
                .w_full()
                .h(CARD_HEIGHT)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .radius(theme::RADIUS_LG)
                .focusable(false)
                .preserve_focus_on_press(true)
                .role("option")
                .a11y_selected(on)
                .label(spoken(item))
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    let mods = tx.mods();
                    activate(s, pane, &target, mods.ctrl || mods.cmd, tx);
                })
                .child(card_art(s, item, &p))
                .child(lines(item, &p));
            if on {
                line = line.fill(p.selection.ink());
            } else {
                line = line.hover_fill(p.surface_hover.ink());
            }
            line
        }))
}

// ---- blocks --------------------------------------------------------------------------

fn block_view(
    s: &AppState,
    pane: u32,
    block: &Block,
    width: f32,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let kind = block.kind;
    let title = block_title(kind);
    let options = format!("home/{pane}/{}/options", block_id(kind));
    let menu_key = options.clone();
    // The disks of a "Devices" page are always there and first: nothing to move or hide.
    let fixed = kind == HomeBlock::Disks && disks_first(s, pane);
    let mut header = row()
        .w_full()
        .h(28.0)
        .center_y()
        .gap(6.0)
        .child(
            txt(title.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                .role("heading")
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0));
    if !fixed {
        header = header.child(
            crate::views::icon_button(
                appearance,
                &icons::MORE,
                Some(t_args("home.block.options", &[("name", title.clone())])),
                true,
                false,
                move |_, tx| {
                    open_under(menu_key.clone(), tx, move |s| Some(block_menu(s, kind)));
                },
            )
            .key(options)
            .size(28.0, 28.0),
        );
    }
    let mut out = col()
        .key(format!("home/{pane}/{}", block_id(kind)))
        .w_full()
        .gap(6.0)
        .role("group")
        .label(title)
        .child(header);
    if !fixed {
        out = out.on_secondary_press(move |s: &mut AppState, press, tx| {
            activate_pane(s, pane);
            let menu = block_menu(s, kind);
            open_menu(s, menu, Some((press.x, press.y)), search_key(pane), tx);
        });
    }
    for (index, group) in block.groups.iter().enumerate() {
        if let Some(title) = &group.title {
            out = out.child(
                txt(title.clone(), TYPE_SMALL_MEDIUM, p.text_secondary.ink())
                    .pt(if index > 0 { 6.0 } else { 0.0 })
                    .role("heading"),
            );
        }
        let shape = match kind {
            HomeBlock::Pinned => Shape::Tile,
            HomeBlock::Tags if group.title.is_none() => Shape::Chip,
            _ => Shape::Card,
        };
        out = out.child(row().w_full().flex_wrap().gap(GAP).children(
            group.items.iter().enumerate().map(|(place, item)| {
                item_view(s, pane, item, shape, place, group.items.len(), width, &p)
            }),
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn item_view(
    s: &AppState,
    pane: u32,
    item: &Item,
    shape: Shape,
    place: usize,
    count: usize,
    width: f32,
    p: &theme::Palette,
) -> El {
    let palette = *p;
    let mut cell = match shape {
        Shape::Tile => col()
            .w(cell_width(width, TILE_MIN))
            .h(TILE_HEIGHT)
            .px(6.0)
            .py(10.0)
            .gap(8.0)
            .items_center()
            .child(art(s, item, TILE_ICON, p))
            .child(
                txt(item.label.clone(), TYPE_SMALL, p.text_primary.ink())
                    .w(cell_width(width, TILE_MIN) - 12.0)
                    .align(rune::Align::Center)
                    .max_lines(2)
                    .wrap_anywhere(),
            ),
        Shape::Card => row()
            .w(cell_width(width, CARD_MIN))
            .h(CARD_HEIGHT)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .child(card_art(s, item, p))
            .child(lines(item, p)),
        Shape::Chip => row()
            .h(CHIP_HEIGHT)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .child(art(s, item, 16.0, p))
            .child(
                txt(item.label.clone(), TYPE_BODY, p.text_primary.ink())
                    .max_w(180.0)
                    .truncate(),
            ),
    };
    cell = cell
        .key(item.key.clone())
        .radius(if shape == Shape::Chip {
            theme::RADIUS_PILL
        } else {
            theme::RADIUS_LG
        })
        .fill(p.surface.ink())
        .role("button")
        .label(spoken(item))
        .help(help(item));
    if item.missing {
        cell = cell.opacity(theme::OPACITY_MUTED);
    }
    if item.disabled {
        return cell.disabled(true);
    }
    let target = item.target.clone();
    let beside = item.target.clone();
    let menu_item = item.clone();
    cell = cell
        .focusable(true)
        .press_on_return()
        .cursor(rune::Cursor::Pointer)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            let mods = tx.mods();
            activate(s, pane, &target, mods.ctrl || mods.cmd, tx);
        })
        .on_middle_press(move |s: &mut AppState, tx: &mut Tx| {
            activate(s, pane, &beside, true, tx);
        })
        .on_secondary_press(move |s: &mut AppState, press, tx| {
            activate_pane(s, pane);
            if let Some(menu) = item_menu(s, &menu_item) {
                let at = Some((press.x, press.y));
                open_menu(s, menu, at, menu_item.key.clone(), tx);
            }
        });
    let Some(path) = item.target.path().filter(|_| shape == Shape::Tile) else {
        return cell;
    };

    // A pin moves by dragging it, and a dragged item is pinned beside it.
    let keys_path = path.to_path_buf();
    let drag_path = path.to_path_buf();
    let label = item.label.clone();
    // The gap before this tile on its first half, the one after it on the second.
    let gap = move |point: &rune::PointerEvent| place + usize::from(point.x > point.w / 2.0);
    cell = cell
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            pin_keys(s, pane, &keys_path, ev, tx)
        })
        .on_drag_payload(move |_: &AppState| {
            Some(rune::DragPayload::new(PinDrag(drag_path.clone())))
        })
        .drag_preview(move |_: &AppState| {
            row()
                .px(10.0)
                .py(5.0)
                .radius(theme::RADIUS_MD)
                .fill(palette.surface_active.ink())
                .child(txt(label.clone(), TYPE_BODY, palette.text_primary.ink()))
        })
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| accepts(payload))
        .on_payload_hover(
            move |s: &mut AppState, over: &rune::PayloadHover, _: &mut Tx| match over.point() {
                Some(point) if over.over() => hover(s, pane, Some(gap(&point)), true),
                _ => {
                    hover(s, pane, Some(place), false);
                    hover(s, pane, Some(place + 1), false);
                }
            },
        )
        .on_payload_drop(
            move |s: &mut AppState,
                  payload: &rune::DragPayload,
                  point: rune::PointerEvent,
                  tx: &mut Tx| {
                dropped(s, pane, payload, Some(gap(&point)));
                tx.animated();
            },
        );
    let drop = s.home_page.drop.filter(|(over, _)| *over == pane);
    let marker = |left: Option<f32>, right: Option<f32>| {
        el().pin(left, Some(8.0), right, Some(8.0))
            .w(3.0)
            .radius(1.5)
            .fill(palette.accent.ink())
    };
    match drop {
        Some((_, Some(slot))) if slot == place => cell.child(marker(Some(0.0), None)),
        Some((_, Some(slot))) if slot == count && place + 1 == count => {
            cell.child(marker(None, Some(0.0)))
        }
        _ => cell,
    }
}

/// Name and detail, with the bar of a disk between them.
fn lines(item: &Item, p: &theme::Palette) -> El {
    let mut lines = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(1.0)
        .child(txt(item.label.clone(), TYPE_BODY, p.text_primary.ink()).truncate());
    if let Some(used) = item.used {
        let color = if used > 0.9 { p.danger } else { p.accent };
        lines = lines.child(
            row()
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(p.surface_active.ink())
                .child(
                    el().h(4.0)
                        .radius(2.0)
                        .grow(used.max(0.02))
                        .fill(color.ink()),
                )
                .child(el().h(4.0).grow((1.0 - used).max(0.0))),
        );
    }
    if let Some(detail) = detail(item) {
        lines = lines.child(txt(detail, theme::TYPE_CAPTION, p.text_secondary.ink()).truncate());
    }
    lines
}

fn detail(item: &Item) -> Option<String> {
    if item.missing && !item.disabled {
        Some(t("home.unavailable"))
    } else {
        item.detail.clone()
    }
}

/// What a screen reader says: the name and the detail.
fn spoken(item: &Item) -> String {
    match detail(item) {
        Some(detail) => format!("{}, {detail}", item.label),
        None => item.label.clone(),
    }
}

/// The tooltip: the full path, or the address of a bookmark.
fn help(item: &Item) -> String {
    match &item.target {
        Target::Folder(path) | Target::File(path) => path.display().to_string(),
        Target::Bookmark(url) => url.clone(),
        _ => item.label.clone(),
    }
}

/// The icon of a card or a result, in a slot of one width so that names line up.
fn card_art(s: &AppState, item: &Item, p: &theme::Palette) -> El {
    col()
        .w(CARD_ICON)
        .items_center()
        .child(art(s, item, CARD_ICON, p))
}

fn art(s: &AppState, item: &Item, size: f32, p: &theme::Palette) -> El {
    let art = match &item.art {
        Art::Path => {
            let folder = matches!(item.target, Target::Folder(_));
            let path = item.target.path().unwrap_or(Path::new(""));
            let kind = if folder {
                cajonera_core::EntryKind::Dir
            } else {
                cajonera_core::EntryKind::File
            };
            files::entry_icon(s, &crate::drawer::bare_entry(path, kind), size)
        }
        Art::Glyph(icon) => glyph(icon, size.min(20.0), p.text_secondary.ink()),
        Art::Image(RowIcon(pixels)) => el()
            .size(size.min(20.0), size.min(20.0))
            .radius(theme::RADIUS_XS)
            .pixels_fit(pixels, rune::SurfaceFit::Fit),
        Art::Dot(color) => el().size(10.0, 10.0).radius(5.0).fill(color.ink()),
    };
    art.a11y_hidden()
}

// ---- the rest of the page ------------------------------------------------------------

fn welcome(p: &theme::Palette) -> El {
    row()
        .key("home/welcome")
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(14.0)
        .center_y()
        .radius(theme::RADIUS_XL)
        .border(1.0, p.border_subtle.ink())
        .child(glyph(&icons::PIN, 22.0, p.accent.ink()).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    txt(
                        t("home.welcome.title"),
                        TYPE_BODY_MEDIUM,
                        p.text_primary.ink(),
                    )
                    .w_full()
                    .wrap(),
                )
                .child(
                    txt(t("home.welcome.hint"), TYPE_SMALL, p.text_secondary.ink())
                        .w_full()
                        .wrap(),
                ),
        )
}

fn customize_button(pane: u32, p: &theme::Palette) -> El {
    let key = format!("home/{pane}/customize");
    let menu_key = key.clone();
    col().w_full().items_center().child(
        row()
            .key(key)
            .h(30.0)
            .px(12.0)
            .gap(7.0)
            .center_y()
            .radius(theme::RADIUS_LG)
            .focusable(true)
            .press_on_return()
            .role("button")
            .label(t("home.customize"))
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .child(glyph(&icons::LAYERS, 14.0, p.text_secondary.ink()))
            .child(txt(t("home.customize"), TYPE_SMALL, p.text_secondary.ink()))
            .on_press(move |_: &mut AppState, tx: &mut Tx| {
                open_under(menu_key.clone(), tx, |s| Some(page_menu(s)));
            }),
    )
}
