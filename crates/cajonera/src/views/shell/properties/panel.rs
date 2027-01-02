//! Layout and actions shared by the Windows and Linux properties panels.
use super::super::{BlockingKind, devices, icon_overrides, keys};
use super::*;
use crate::theme::{self, Appearance, TYPE_BODY, TYPE_SMALL};
use crate::views::{Ink, files, glyph, hairline, icon_button, icons, txt};
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use rune_kit::glyphs as kit;

static EDIT: rune::Icon = rune::Icon {
    name: "properties-pencil",
    view: 16.,
    body: r#"<path d="M2 14l.8-3.6L11 2.2a1.5 1.5 0 0 1 2.2 0l.6.6a1.5 1.5 0 0 1 0 2.2l-8.2 8.2L2 14ZM9.7 3.6l2.7 2.7" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
};

fn text_button(
    label: String,
    a: Appearance,
    primary: bool,
    action: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    settings_look(a).button(&label, primary).on_press(action)
}

#[cfg(unix)]
fn inset(a: Appearance) -> rune::Color {
    settings_look(a).background
}

fn card_surface(a: Appearance) -> El {
    let look = settings_look(a);
    rune_settings::card(look.surface, look.border, 1.)
}

fn card(a: Appearance, title: &str) -> El {
    settings_look(a).group(title)
}

fn field(a: Appearance, name: String, value: String) -> El {
    let p = a.palette();
    let icon = if name == label("location") {
        &kit::FOLDER
    } else if name == label("disk") {
        &icons::DRIVE
    } else if name == label("size") {
        &kit::FILE
    } else if name == label("created") {
        &kit::CALENDAR
    } else if name == label("modified") {
        &EDIT
    } else if name == label("dimensions") || name == label("resolution") {
        &kit::FILE_IMAGE
    } else if name == label("ratio") {
        &kit::FIT
    } else if name == label("extension") || name == "MIME" {
        &kit::FILE_CODE
    } else if name == label("inode") {
        &kit::INFO
    } else if name == label("links") {
        &kit::COPY
    } else if name == label("accessed") {
        &kit::CLOCK
    } else {
        &icons::DETAILS
    };
    rune_settings::field()
        .child(glyph(icon, 16., p.text_secondary.ink()))
        .child(
            txt(name.clone(), TYPE_BODY, p.text_primary.ink())
                .min_w(108.)
                .truncate()
                .help(name),
        )
        .child(el().grow(1.))
        .child(
            txt(value.clone(), TYPE_BODY, p.text_secondary.ink())
                .shrink()
                .min_w(0.)
                .truncate()
                .selectable(true)
                .selection_color(p.text_selection().ink())
                .help(value),
        )
}

fn dates(v: &PropertiesView, a: Appearance) -> El {
    let mut group = card(a, &label("dates")).key("properties/dates");
    let mut first = true;
    for key in ["created", "modified", "accessed"] {
        if let Some((name, value)) = v.rows.iter().find(|(k, _)| *k == label(key)) {
            if !first {
                group = group.child(hairline(a.palette().border_subtle.ink()));
            }
            group = group.child(field(a, name.clone(), value.clone()));
            first = false;
        }
    }
    group
}

fn tabs(v: &PropertiesView, a: Appearance, busy: bool) -> El {
    let p = a.palette();
    let look = settings_look(a);
    let mut bar = col().w_full().px(8.).gap(2.);
    let dev = v.volume.is_some() && !v.details.is_empty();
    let sections = [
        (Tab::General, "general", &kit::INFO, true),
        (
            Tab::Style,
            "style",
            &kit::FILE_IMAGE,
            v.paths.len() == 1
                && icon_overrides::favorite_icon_key(&v.paths[0]).is_some()
                && (v.kind == Some(EntryKind::Dir) || (v.kind.is_none() && v.tab == Tab::Style)),
        ),
        (
            Tab::Permissions,
            "permissions",
            &kit::LOCK,
            v.paths.len() > 1 || matches!(v.kind, Some(EntryKind::Dir | EntryKind::File)),
        ),
        (
            Tab::Details,
            if dev { "information" } else { "details" },
            &icons::DETAILS,
            dev || matches!(v.kind, Some(EntryKind::File | EntryKind::Symlink)),
        ),
        (
            Tab::Integrity,
            "integrity",
            &kit::CIRCLE_CHECK,
            v.kind == Some(EntryKind::File),
        ),
    ];
    for (index, &(tab, key, icon, show)) in sections.iter().enumerate() {
        if !show {
            continue;
        }
        let prev = sections[..index].iter().rev().find(|x| x.3).copied();
        let next = sections[index + 1..].iter().find(|x| x.3).copied();
        let active = v.tab == tab;
        let name = if tab == Tab::Style {
            t("sidebar.tab.colors")
        } else {
            label(key)
        };
        let fg = if active { look.accent } else { look.muted };
        let mut item = rune_settings::navigation()
            .key(format!("properties/{key}"))
            .focusable(true)
            .role("button")
            .label(name.clone())
            .a11y_selected(active)
            .press_on_return()
            .cursor(rune::Cursor::Pointer)
            .focus_ring(1.5, 1., look.accent)
            .disabled(busy && !active)
            .on_press(move |s: &mut AppState, _: &mut Tx| choose_tab(s, tab))
            .on_key(move |s: &mut AppState, ev, tx| {
                let target = match ev.key {
                    rune::Key::Up => prev,
                    rune::Key::Down => next,
                    _ => return false,
                };
                if !busy && let Some((tab, key, _, _)) = target {
                    choose_tab(s, tab);
                    tx.focus(format!("properties/{key}"), true);
                }
                true
            })
            .child(glyph(icon, 16., fg))
            .child(
                rune::text(name)
                    .font(rune_settings::BODY.family(look.family))
                    .color(look.text)
                    .truncate(),
            );
        if active {
            item = item.fill(look.accent.alpha(0.16));
        } else {
            item = item.hover_fill(p.surface_hover.ink());
        }
        bar = bar.child(item);
    }
    bar
}

fn general(s: &AppState, v: &PropertiesView, a: Appearance) -> El {
    let p = a.palette();
    let mut body = card(a, &label("general"));
    if let Some(vol) = &v.volume
        && let Some((total, free)) = vol.total_bytes.zip(vol.free_bytes)
        && total > 0
    {
        body = body.child(
            row()
                .w_full()
                .h(10.)
                .radius(4.)
                .fill(p.surface_active.ink())
                .child(
                    el().h_full()
                        .w_frac(total.saturating_sub(free) as f32 / total as f32)
                        .radius(4.)
                        .fill(p.accent.ink()),
                ),
        );
    }
    if v.kind == Some(EntryKind::File) {
        #[cfg(windows)]
        let path = v.paths[0].clone();
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .key("properties/open-with")
                .px(14.)
                .h(42.)
                .child(glyph(&kit::FILE_TEXT, 16., p.text_secondary.ink()))
                .child(txt(label("opens"), TYPE_BODY, p.text_primary.ink()).grow(1.))
                .child(
                    txt(
                        v.association.clone().unwrap_or_else(|| label("system")),
                        TYPE_BODY,
                        p.text_primary.ink(),
                    )
                    .shrink()
                    .min_w(0.)
                    .truncate(),
                )
                .child(
                    text_button(label("change"), a, false, move |s, _| {
                        #[cfg(unix)]
                        if let Some(view) = &mut s.shell.overlays.properties {
                            view.choosing = !view.choosing;
                        }
                        #[cfg(windows)]
                        {
                            let path = path.clone();
                            devices::start_blocking_job(s, BlockingKind::OpenWith, move || {
                                core::windows_open_with(&path, true).map_err(|e| e.to_string())
                            });
                        }
                    })
                    .key("properties/change")
                    .radius(7.),
                ),
        );
        #[cfg(unix)]
        if v.choosing {
            let config = s
                .paths
                .as_ref()
                .and_then(|p| p.config_dir().parent().map(Path::to_owned));
            body = body.child(
                txt(
                    if v.apps.is_empty() {
                        label("no_apps")
                    } else {
                        format!("{} · {}", t("ops.set_default_app"), v.mime)
                    },
                    TYPE_SMALL,
                    p.text_muted.ink(),
                )
                .py(8.),
            );
            for (id, name) in &v.apps {
                let (id, config, mime) = (id.clone(), config.clone(), v.mime.clone());
                body = body.child(
                    text_button(name.clone(), a, false, move |s, _| {
                        let Some(config) = config.clone() else {
                            s.push_toast(ToastLevel::Error, t("settings.unavailable"));
                            return;
                        };
                        let (mime, id) = (mime.clone(), id.clone());
                        close(s);
                        devices::start_blocking_job(s, BlockingKind::SetDefault, move || {
                            cajonera_core::desktop::mimeapps::set_default_application(
                                &mime, &id, &config,
                            )
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                        });
                    })
                    .w_full()
                    .my(2.),
                );
            }
            return body;
        }
    }
    let dates_keys = ["created", "modified", "accessed"].map(label);
    let mut divider = v.kind == Some(EntryKind::File);
    for (key, value) in &v.rows {
        if dates_keys.contains(key) || (key == &label("type") && v.kind.is_some()) {
            continue;
        }
        if divider {
            body = body.child(hairline(p.border_subtle.ink()));
        }
        divider = true;
        body =
            body.child(field(a, key.clone(), value.clone()).key(format!("properties/field/{key}")));
    }
    if let Some(Job::Size(_, progress)) = &s.properties_job {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .child(
                    txt(
                        i18n::plural("dialog.properties.items", progress.shown),
                        TYPE_SMALL,
                        p.text_muted.ink(),
                    )
                    .grow(1.),
                )
                .child(
                    super::super::layout::quiet_button(t("common.cancel"), a, |s, _| {
                        s.properties_job = None;
                        if let Some(v) = &mut s.shell.overlays.properties {
                            stop_scan(v);
                        }
                    })
                    .key("properties/stop"),
                ),
        );
    }
    let mut body = col().w_full().gap(12.).child(body);
    if v.rows.iter().any(|(key, _)| dates_keys.contains(key)) {
        body = body.child(dates(v, a));
    }
    body
}

fn folder_appearance(s: &AppState, v: &PropertiesView, a: Appearance) -> El {
    let p = a.palette();
    let mut body = card(a, &t("sidebar.tab.colors"));
    if v.kind == Some(EntryKind::Dir)
        && let Some(key) = icon_overrides::favorite_icon_key(&v.paths[0])
    {
        let custom = icon_overrides::has_override(s, &key);
        let controls = icon_overrides::folder::controls(s, &key, a, custom, &v.folder_hex);
        let reset = key.clone();
        let mut actions = row()
            .w_full()
            .center_y()
            .child(glyph(&kit::FILE_IMAGE, 16., p.text_secondary.ink()))
            .child(txt(label("folder_icon"), TYPE_BODY, p.text_primary.ink()))
            .gap(8.)
            .px(14.)
            .py(7.)
            .child(el().grow(1.))
            .child(
                text_button(label("change"), a, false, move |s, _| {
                    icon_overrides::open_change_icon(s, key.clone());
                })
                .key("properties/icon")
                .radius(7.),
            );
        if custom {
            actions = actions.child(text_button(t("ops.reset_icon"), a, false, move |s, _| {
                icon_overrides::reset_icon(s, &reset);
            }));
        }
        body = body.child(actions).child(controls);
    }
    body
}

fn toggle(a: Appearance, v: &PropertiesView, mask: u32, name: String, disabled: bool) -> El {
    let p = a.palette();
    let active = v.mode & mask != 0;
    #[cfg(target_os = "macos")]
    let disabled = disabled || (mask == 0o400 && active);
    let mut check = row().size(17., 17.).radius(5.).center();
    if active {
        check = check
            .fill(p.accent.ink())
            .child(glyph(&kit::CHECK, 13., p.text_on_accent.ink()));
    } else {
        check = check
            .border(1.3, p.border_strong.ink())
            .fill(settings_look(a).surface);
    }
    row()
        .key(format!("properties/mode-{mask}"))
        .role("checkbox")
        .label(name)
        .h(32.)
        .center()
        .focusable(true)
        .disabled(disabled)
        .radius(6.)
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2., 1., p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            if let Some(v) = &mut s.shell.overlays.properties {
                v.mode ^= mask;
            }
        })
        .child(check)
}

fn permissions(s: &AppState, v: &PropertiesView, a: Appearance) -> El {
    let p = a.palette();
    let mut body = col().w_full().gap(12.);
    if v.paths.len() > 1 {
        for (k, val) in &v.permissions {
            body = body.child(field(a, k.clone(), val.clone()));
        }
        if v.permissions.is_empty() {
            body = body.child(txt(
                if v.size_row.is_some() {
                    t("common.loading")
                } else {
                    label("unavailable")
                },
                TYPE_BODY,
                p.text_muted.ink(),
            ));
        }
        return body;
    }
    let busy = s.property_task.is_some();
    let disabled = busy || v.access.is_none();
    #[cfg(unix)]
    {
        let cols = [
            ("read", 4),
            ("write", 2),
            (
                if v.kind == Some(EntryKind::Dir) {
                    "traverse"
                } else {
                    "execute"
                },
                1,
            ),
        ];
        let mut head = row().w_full().h(32.).center_y().child(el().w(176.));
        for (key, _) in cols {
            head = head.child(row().grow(1.).center().child(txt(
                label(key),
                theme::TYPE_SMALL_MEDIUM,
                p.text_muted.ink(),
            )));
        }
        let mut grid = card_surface(a).px(14.).py(6.).child(head);
        for (i, (name, shift)) in [("owner", 6), ("group", 3), ("others", 0)]
            .into_iter()
            .enumerate()
        {
            let mut who = row().w(176.).center_y().gap(8.).child(txt(
                label(name),
                theme::TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            ));
            if let Some((_, value)) = v.permissions.get(i) {
                who = who.child(
                    txt(value.clone(), TYPE_SMALL, p.text_muted.ink())
                        .truncate()
                        .help(value.clone()),
                );
            }
            let mut line = row().w_full().h(42.).center_y().child(who);
            for (key, bit) in cols {
                line = line.child(
                    toggle(
                        a,
                        v,
                        bit << shift,
                        format!("{} · {}", label(name), label(key)),
                        disabled,
                    )
                    .grow(1.),
                );
            }
            grid = grid.child(hairline(p.border_subtle.ink())).child(line);
        }
        body = body.child(grid).child(
            row()
                .w_full()
                .center_y()
                .gap(10.)
                .px(4.)
                .child(txt(label("permissions"), TYPE_SMALL, p.text_muted.ink()))
                .child(
                    crate::views::mono(
                        mode_label(v.mode),
                        theme::TYPE_MONO,
                        p.text_secondary.ink(),
                    )
                    .selectable(true)
                    .selection_color(p.text_selection().ink())
                    .px(10.)
                    .py(5.)
                    .radius(6.)
                    .fill(inset(a)),
                ),
        );
    }
    #[cfg(windows)]
    {
        if v.kind == Some(EntryKind::File) {
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.)
                    .child(toggle(a, v, 1, label("readonly"), disabled).w(32.))
                    .child(txt(label("readonly"), TYPE_BODY, p.text_primary.ink())),
            );
        }
        body = body.child(txt(label("windows_acl"), TYPE_BODY, p.text_secondary.ink()).wrap());
    }
    if let Some(access) = &v.access {
        let mode = access.mode;
        if v.mode == mode {
            return body;
        }
        let disabled = busy;
        body = body.child(
            row()
                .w_full()
                .justify_end()
                .gap(8.)
                .child(
                    text_button(label("reset"), a, false, move |s, _| {
                        if let Some(v) = &mut s.shell.overlays.properties {
                            v.mode = mode;
                        }
                    })
                    .disabled(disabled),
                )
                .child(
                    text_button(label("apply"), a, !disabled, |s, _| save_mode(s))
                        .key("properties/apply")
                        .disabled(disabled),
                ),
        );
    }
    body
}

fn verify(expected: &str, hash: &str) -> &'static str {
    let expected = expected.trim();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        "invalid"
    } else if expected.eq_ignore_ascii_case(hash) {
        "match"
    } else {
        "mismatch"
    }
}

fn integrity(s: &AppState, v: &PropertiesView, a: Appearance) -> El {
    let p = a.palette();
    let mut body = col().w_full().gap(12.);
    let mut line = row()
        .w_full()
        .center_y()
        .child(txt("SHA-256", theme::TYPE_BODY_MEDIUM, p.text_primary.ink()).grow(1.));
    if let Some(Task::Hash(_, progress)) = &s.property_task {
        let percent = progress.shown as f64 * 100. / v.bytes.max(1) as f64;
        line = line
            .gap(12.)
            .child(txt(
                format!("{:.0} %", percent.min(100.)),
                TYPE_BODY,
                p.text_secondary.ink(),
            ))
            .child(
                super::super::layout::quiet_button(t("common.cancel"), a, |s, _| {
                    s.property_task = None
                })
                .key("properties/cancel-hash"),
            );
    } else {
        line = line.child(
            text_button(label("calculate"), a, false, |s, tx| {
                start_hash(s);
                tx.request_poll();
            })
            .key("properties/hash"),
        );
    }
    let mut result = card_surface(a)
        .key("properties/digest")
        .padding(14.)
        .gap(12.)
        .child(line);
    if let Some(hash) = &v.digest {
        let copy = hash.clone();
        result = result
            .child(
                crate::views::mono(hash.clone(), theme::TYPE_MONO, p.text_primary.ink())
                    .w_full()
                    .wrap_anywhere()
                    .selectable(true)
                    .selection_color(p.text_selection().ink()),
            )
            .child(
                row().child(
                    text_button(label("copy_hash"), a, false, move |_, tx| {
                        tx.copy(copy.clone())
                    })
                    .radius(7.),
                ),
            );
    } else {
        result = result.child(txt(label("hash_hint"), TYPE_BODY, p.text_secondary.ink()).wrap());
    }
    body = body
        .child(result)
        .child(txt(label("compare"), TYPE_BODY, p.text_secondary.ink()))
        .child(
            rune::text_input(&v.expected, TYPE_BODY.rune())
                .key("properties/expected")
                .single_line()
                .h(34.)
                .w_full()
                .px(8.)
                .radius(theme::RADIUS_SM)
                .fill(p.surface_inset.ink())
                .color(p.text_primary.ink())
                .border(1., p.border.ink())
                .label(label("compare"))
                .focus_ring(2., 0., p.focus_ring.ink())
                .on_edit_opt(|s: &mut AppState| {
                    Some(&mut s.shell.overlays.properties.as_mut()?.expected)
                }),
        );
    if !v.expected.text.trim().is_empty()
        && let Some(hash) = &v.digest
    {
        let result = verify(&v.expected.text, hash);
        body = body.child(txt(
            label(result),
            TYPE_BODY,
            if result == "match" {
                p.success
            } else {
                p.danger
            }
            .ink(),
        ));
    }
    body
}

pub(crate) fn view(s: &AppState, v: &PropertiesView, a: Appearance) -> El {
    let p = a.palette();
    let busy = matches!(s.property_task, Some(Task::Save(_)));
    let paths = v.paths.clone();
    let title = label("title");
    let icon = if v.volume.is_some() {
        glyph(&icons::DRIVE, 32., p.accent.ink())
    } else if v.kind == Some(EntryKind::Dir) {
        let style = icon_overrides::folder::style(s, &paths[0]);
        let art = if let Some(pixels) = s.folder_icons.get(&paths[0]) {
            el().size(32., 32.)
                .pixels_fit(pixels, rune::SurfaceFit::Fit)
        } else {
            glyph(
                &icons::FOLDER_SOLID,
                32.,
                style.color.unwrap_or(p.accent).ink(),
            )
        };
        style.decorate(art, 32., &p)
    } else if let Some(entry) = s
        .selected_entry()
        .filter(|e| e.path() == paths[0] && paths.len() == 1)
    {
        files::entry_icon(s, entry, 32.)
    } else {
        glyph(&icons::DETAILS, 32., p.accent.ink())
    };
    let subtitle = if v.paths.len() > 1 {
        label("selection")
    } else if v.volume.is_some() {
        label("device")
    } else {
        v.rows
            .iter()
            .find(|(k, _)| *k == label("type"))
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| title.clone())
    };
    let mut name = row().w_full().center_y().gap(6.).child(
        txt(
            v.title.clone(),
            theme::TypeToken {
                size: 16.,
                line_height: 25.,
                weight: 600,
            },
            p.text_primary.ink(),
        )
        .shrink()
        .min_w(0.)
        .truncate()
        .help(v.title.clone()),
    );
    if v.kind.is_some()
        && paths[0].file_name().is_some()
        && s.selected_entry().is_some_and(|e| e.path() == paths[0])
    {
        let path = paths[0].clone();
        let dir = v.kind == Some(EntryKind::Dir);
        name = name.child(
            icon_button(
                a,
                &EDIT,
                Some(t("ops.rename")),
                !busy,
                false,
                move |s, tx| {
                    close(s);
                    keys::rename_path(s, path.clone(), dir, tx);
                },
            )
            .key("properties/rename"),
        );
    }
    let mut header = row()
        .w_full()
        .gap(14.)
        .center_y()
        .child(
            row()
                .size(42., 42.)
                .center()
                .radius(10.)
                .fill(p.accent.ink().alpha(0.10))
                .child(icon),
        )
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(name)
                .child(txt(subtitle, TYPE_BODY, p.text_muted.ink()).truncate()),
        );
    header = header.child(
        icon_button(
            a,
            &icons::CLOSE,
            Some(t("common.close")),
            !busy,
            false,
            |s, _| close(s),
        )
        .key("properties/dismiss"),
    );
    let mut body = match v.tab {
        Tab::General => general(s, v, a),
        Tab::Style => folder_appearance(s, v, a),
        Tab::Permissions => permissions(s, v, a),
        Tab::Integrity => integrity(s, v, a),
        Tab::Details => {
            let mut list = card(
                a,
                &label(if v.volume.is_some() {
                    "information"
                } else {
                    "details"
                }),
            );
            for (i, (k, val)) in v.details.iter().enumerate() {
                if i > 0 {
                    list = list.child(hairline(p.border_subtle.ink()));
                }
                list = list.child(field(a, k.clone(), val.clone()).key(format!("detail-{i}")));
            }
            if matches!(s.property_task, Some(Task::Details(..))) {
                list = list.child(txt(t("common.loading"), TYPE_BODY, p.text_muted.ink()));
            }
            list
        }
    };
    if let Some(error) = &v.error {
        body = body.child(txt(error.clone(), TYPE_BODY, p.danger.ink()).wrap());
        if v.permission_denied
            && v.tab == Tab::Permissions
            && cajonera_core::fsops::admin::pkexec_available()
        {
            body = body.child(
                row().w_full().justify_end().child(
                    text_button(t("ops.admin.retry_as_admin"), a, true, |s, _| {
                        save_mode_as_admin(s)
                    })
                    .key("properties/apply-admin")
                    .disabled(busy),
                ),
            );
        }
    }
    let copy_label = if paths.len() > 1 {
        label("copy_paths")
    } else {
        label("copy_path")
    };
    let look = settings_look(a);
    let copy_button = look
        .button(&copy_label, false)
        .key("properties/copy")
        .on_press(move |_: &mut AppState, tx: &mut Tx| {
            tx.copy(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        });
    let close_button = look
        .button(&t("common.close"), false)
        .on_press(|s: &mut AppState, _: &mut Tx| close(s))
        .key("properties/close")
        .disabled(busy);
    let side = look.side(&title).key("properties/sidebar").child(tabs(
        v,
        a,
        busy || matches!(s.property_task, Some(Task::Hash(..))),
    ));
    let scroll = col()
        .key("properties/rows")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .child(body.key(format!("properties/body-{:?}", v.tab)))
        .scroll_bar_styled(p.scroll_bar_style());
    let footer = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(copy_button)
        .child(el().grow(1.))
        .child(close_button);
    let content = rune_settings::content()
        .w(0.)
        .child(header)
        .child(look.frame(scroll, footer));
    el().key("overlay/properties")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .center()
        .child(
            el().key("properties/scrim")
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::layout(side, content, look.border)
                .key("properties-dialog")
                .w_frac(0.96)
                .max_w(760.)
                .h_frac(0.84)
                .max_h(if v.paths.len() > 1 {
                    372.
                } else if v.volume.is_some() {
                    410.
                } else {
                    514.
                })
                .radius(12.)
                .clip_soft(12.)
                .fill(look.background)
                .border(1., look.border)
                .role("dialog")
                .label(format!("{title}: {}", v.title))
                .modal(true, close),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn compare_hex() {
        let digest = "ab".repeat(32);
        assert_eq!(super::verify(&digest.to_uppercase(), &digest), "match");
        assert_eq!(super::verify(&"cd".repeat(32), &digest), "mismatch");
        assert_eq!(super::verify("abc", &digest), "invalid");
    }
}
