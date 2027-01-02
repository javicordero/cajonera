//! Logical sizes shared by quick controls and the Appearance panel.
use super::files::FilesHost;
use super::{
    Ink,
    files::Density,
    shell::preferences::{Panel, SettingsTab},
    toolbar::ViewMode,
};
use crate::{i18n::t, state::AppState, theme};
use cajonera_core::config::Appearance;
use rune::{El, col, row};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Size {
    Details,
    List,
    Grid,
    Photos,
    Side,
    SideIcon,
    Sections,
    Tools,
    ToolIcon,
    Buttons,
    Tabs,
    TabGap,
    Status,
    Menu,
    Zoom,
    General,
}
pub(crate) use Size::*;
const ALL: [Size; 16] = [
    Details, List, Grid, Photos, Side, SideIcon, Sections, Tools, ToolIcon, Buttons, Tabs, TabGap,
    Status, Menu, Zoom, General,
];
/// Matches the horizontal padding of rune_settings headers and fields.
const ROW_PADDING: f32 = 14.;
const SIDEBAR_FIELDS: &[Size] = &[Side, SideIcon, Sections];
const GROUPS: &[(Size, &[Size])] = &[
    (Side, SIDEBAR_FIELDS),
    (Tools, &[Tools, ToolIcon, Buttons]),
    (Tabs, &[Tabs, TabGap]),
    (Status, &[Status]),
    (Menu, &[Menu]),
    (Grid, &[Zoom, Grid]),
    (Details, &[Details]),
    (List, &[List]),
    (Photos, &[Photos]),
];
impl Size {
    fn spec(self) -> (&'static str, u16, u16, u16) {
        match self {
            Details => ("details", 6, 34, 70),
            List => ("list", 6, 26, 64),
            Grid => ("grid", 0, 6, 64),
            Photos => ("photos", 0, 8, 64),
            Side => ("sidebar", 6, 32, 64),
            SideIcon => ("sidebar_icons", 8, 16, 40),
            Sections => ("sections", 0, 15, 64),
            Tools => ("toolbar", 32, 46, 76),
            ToolIcon => ("toolbar_icons", 12, 17, 26),
            Buttons => ("buttons", 0, 4, 16),
            Tabs => ("tabs", 32, 36, 64),
            TabGap => ("tab_gap", 0, 2, 20),
            Status => ("status", 20, 30, 64),
            Menu => ("menu", 18, 26, 48),
            Zoom => (
                "zoom",
                cajonera_core::config::ICON_SIZE_MIN,
                48,
                cajonera_core::config::ICON_SIZE_MAX,
            ),
            General => ("general", 0, 50, 100),
        }
    }
    fn clamp(self, x: u16) -> u16 {
        let (_, lo, _, hi) = self.spec();
        x.clamp(lo, hi)
    }
    fn title(self) -> String {
        t(match self {
            Side => "sizes.sidebar",
            Tools => "sizes.toolbar",
            Tabs => "shortcuts.group.tabs",
            Status => "sizes.status",
            Menu => "sizes.menu",
            Grid => "view.mode.icons",
            Photos => "view.mode.photos",
            Details => "view.mode.details",
            List => "view.mode.list",
            _ => "sizes.title",
        })
    }
    fn label(self) -> String {
        t(match self {
            Zoom | SideIcon | ToolIcon => "settings.icon_size",
            General => "sizes.general",
            Sections => "sizes.sections",
            Grid | Photos | Buttons | TabGap => "sizes.gap",
            _ => "sizes.height",
        })
    }
    fn scaled(self, percent: u16) -> u16 {
        let (_, lo, mid, hi) = self.spec();
        if percent <= 50 {
            lo + ((mid - lo) * percent + 25) / 50
        } else {
            mid + ((hi - mid) * (percent - 50) + 25) / 50
        }
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Values([Option<u16>; 16]);
impl Values {
    fn get(self, k: Size) -> u16 {
        self.0[k as usize].unwrap_or(k.spec().2)
    }
    fn put(&mut self, k: Size, v: u16) {
        self.0[k as usize] = Some(k.clamp(v));
    }
    fn change(&mut self, k: Size, v: u16) {
        self.put(k, v);
        if k == General {
            for key in ALL {
                if !matches!(key, General | Zoom | SideIcon | ToolIcon) {
                    self.put(key, key.scaled(k.clamp(v)));
                }
            }
        }
    }
    fn density(self) -> Density {
        Density::custom(std::array::from_fn(|i| self.get(ALL[i]) as u8))
    }
    fn save(self, a: &mut Appearance) {
        for k in ALL {
            if k != Zoom {
                if let Some(v) = self.0[k as usize] {
                    a.sizes.insert(k.spec().0.into(), v);
                } else {
                    a.sizes.remove(k.spec().0);
                }
            }
        }
    }
}
#[derive(Default)]
pub(crate) struct State {
    values: Values,
    preview: Option<(Values, u16)>,
    expanded: Option<Size>,
    edit: Option<(Size, rune::TextEdit)>,
}
pub(crate) fn load(s: &mut AppState, a: &Appearance) {
    let mut v = Values::default();
    for (key, n) in ALL.into_iter().zip(Density::from(a.file_density).values()) {
        v.put(key, n.into());
    }
    match a.file_density {
        cajonera_core::config::FileDensity::Compact => v.put(Menu, 22),
        cajonera_core::config::FileDensity::Spacious => v.put(Menu, 30),
        cajonera_core::config::FileDensity::Normal => {}
    }
    for k in ALL {
        if let Some(&n) = a.sizes.get(k.spec().0) {
            v.put(k, n);
        }
    }
    s.sizing.values = v;
    apply_density(s);
    update_normal_spacing(s, None);
}
fn apply_density(s: &mut AppState) {
    let d = s.sizing.values.density();
    s.file_density = d;
    let ids: Vec<_> = s
        .files
        .keys()
        .copied()
        .filter(|&id| {
            !s.pane(id).is_some_and(|p| {
                p.folder_view
                    .applied
                    .is_some_and(|look| look.spacing.is_some())
            })
        })
        .collect();
    for id in ids {
        if let Some(pane) = s.files.get_mut(&id) {
            pane.files_mut().density = d;
        }
    }
}
// Keep the entry snapshot in the editing pane until the user either
// leaves the folder or turns the current look into a folder preference.
fn update_normal_spacing(s: &mut AppState, keep: Option<cajonera_core::PaneId>) {
    let values = s.file_density.values();
    for id in s.workspace.all_pane_ids() {
        if Some(id) != keep
            && let Some(normal) = s.pane_mut(id).and_then(|p| p.folder_view.normal.as_mut())
        {
            normal.spacing = Some(values);
        }
    }
}
pub(crate) fn restore_defaults(s: &mut AppState, spacing: Option<[u8; 4]>, zoom: Option<u16>) {
    if let Some(px) = zoom {
        s.set_icon_size(px);
    }
    if let Some(v) = spacing {
        for (k, n) in ALL.into_iter().zip(v) {
            s.sizing.values.put(k, n.into());
        }
        apply_density(s);
        update_normal_spacing(s, None);
    }
    if let Some(file) = &mut s.config {
        let a = &mut file.config_mut().appearance;
        if let Some(px) = zoom {
            a.icon_size = px;
        }
        if spacing.is_some() {
            s.sizing.values.save(a);
        }
        s.save_config();
    }
}
pub(crate) fn commit_preview(s: &mut AppState) {
    s.sizing.preview = None;
    s.sizing.edit = None;
}
pub(crate) fn finish_preview(s: &mut AppState) {
    if s.shell.overlays.preferences.is_none()
        && let Some((old, zoom)) = s.sizing.preview.take()
    {
        s.sizing.edit = None;
        s.sizing.values = old;
        apply_density(s);
        update_normal_spacing(s, None);
        s.set_icon_size(zoom);
    }
}
// Render-only scope. Event handlers always read the owning window's state.
thread_local! {static CURRENT:Cell<Values>=Cell::default();}
pub(crate) fn snapshot(s: &State) -> Values {
    s.values
}
pub(crate) fn with_values<T>(v: Values, f: impl FnOnce() -> T) -> T {
    let old = CURRENT.replace(v);
    let result = f();
    CURRENT.set(old);
    result
}
pub(crate) fn with_sizes<T>(s: &State, f: impl FnOnce() -> T) -> T {
    with_values(s.values, f)
}
pub(crate) fn px(k: Size, fallback: f32) -> f32 {
    CURRENT.get().0[k as usize].map_or(fallback, f32::from)
}
pub(crate) fn toolbar_bottom() -> f32 {
    px(Tabs, super::metrics::TAB_HEIGHT) + 6. + px(Tools, super::metrics::TOOLBAR)
}
pub(crate) fn tab_height(s: &AppState) -> f32 {
    f32::from(s.sizing.values.get(Tabs)) + 6.
}
pub(crate) fn open(s: &mut AppState, tx: &mut rune::Tx, group: Size) {
    s.sizing.expanded = Some(group);
    super::shell::preferences::launch_tab(s, tx, SettingsTab::Colors);
}
fn value(s: &AppState, k: Size, mode: Option<ViewMode>) -> u16 {
    if k == Zoom {
        return k.clamp(if mode.is_some() {
            crate::folder_views::icon_size(s)
        } else {
            s.icon_size
        });
    }
    if mode.is_some()
        && (k as usize) < 4
        && let Some(f) = s.files_pane()
    {
        return f.files().density.values()[k as usize].into();
    }
    if s.sizing.values.0[k as usize].is_none()
        && s.shell.sidebar.density != cajonera_core::config::sidebar::SidebarDensity::Normal
    {
        if k == Side
            && s.shell.sidebar.density == cajonera_core::config::sidebar::SidebarDensity::Compact
        {
            return 22;
        }
        if k == Sections {
            return 4;
        }
    }
    s.sizing.values.get(k)
}
pub(crate) fn change(s: &mut AppState, k: Size, n: u16, done: bool, mode: Option<ViewMode>) {
    let n = k.clamp(n);
    s.sizing.edit = None;
    let draft = matches!(s.shell.overlays.preferences, Some(Panel::Settings { .. }));
    if draft {
        s.sizing
            .preview
            .get_or_insert((s.sizing.values, s.icon_size));
    }
    if let Some(mode) = mode {
        if s.workspace
            .active_pane()
            .is_some_and(|p| p.view != mode.model())
        {
            s.set_view_mode(mode);
            if s.workspace
                .active_pane()
                .is_none_or(|p| p.view != mode.model())
            {
                return;
            }
        }
        if s.active_pane_id()
            .is_some_and(|id| crate::folder_views::applied(s, id))
        {
            if k == Zoom {
                crate::folder_views::pick_icon_size(s, n);
            } else {
                let files = s.files_pane_mut().files_mut();
                let mut v = files.density.values();
                v[k as usize] = n as u8;
                files.density = Density::custom(v);
            }
            if done {
                crate::folder_views::update_saved_sizes(s, k == Zoom);
            }
            return;
        }
    }
    if k == Zoom {
        if mode.is_some() {
            crate::folder_views::pick_icon_size(s, n);
        } else {
            s.set_icon_size(n);
        }
    } else {
        s.sizing.values.change(k, n);
        if k == General || (k as usize) < 4 {
            apply_density(s);
            let keep = mode.and_then(|_| s.active_pane_id());
            update_normal_spacing(s, keep);
        }
    }
    let update = |a: &mut Appearance| {
        if k == Zoom {
            a.icon_size = n;
        } else {
            s.sizing.values.save(a);
        }
    };
    if let Some(Panel::Settings { config, .. }) = &mut s.shell.overlays.preferences {
        update(&mut config.appearance);
    } else if done && let Some(file) = &mut s.config {
        update(&mut file.config_mut().appearance);
        s.save_config();
    }
}
/// [`change`] from a slider. The photos on screen stay in place when their size changes.
fn slide(s: &mut AppState, k: Size, n: u16, done: bool, mode: Option<ViewMode>, tx: &mut rune::Tx) {
    let pane = s.workspace.active_pane().map(|p| (p.id, p.view));
    match pane {
        Some((id, view)) if k == Zoom && mode.is_some_and(|m| m.model() == view) => {
            s.resize_icons(id, tx, |s| change(s, k, n, done, mode));
        }
        _ => change(s, k, n, done, mode),
    }
    tx.request_poll();
}
fn slider(s: &AppState, k: Size, mode: Option<ViewMode>) -> El {
    let p = s.appearance().palette();
    let (key, min, default, max) = k.spec();
    let label = match (k, mode) {
        (Zoom, Some(ViewMode::Photos)) => t("sizes.photo"),
        _ => k.label(),
    };
    let n = value(s, k, mode);
    let kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed {
        bg: p.surface_overlay.with_alpha(255).to_rune(),
        fg: p.text_primary.to_rune(),
        accent: p.accent.to_rune(),
    });
    let units = if k == General { "%" } else { "px" };
    let display = format!("{n} {units}");
    let input = if let Some((_, edit)) = s.sizing.edit.as_ref().filter(|(key, _)| *key == k) {
        rune::text_input(edit, theme::TYPE_SMALL.rune())
            .key(format!("size-input/{key}"))
            .w(54.)
            .h(22.)
            .single_line()
            .label(label.clone())
            .color(p.text_primary.ink())
            .on_edit_opt(|s: &mut AppState| s.sizing.edit.as_mut().map(|(_, e)| e))
            .on_submit(move |s: &mut AppState, tx| {
                if let Some((_, edit)) = s.sizing.edit.take()
                    && let Ok(v) = edit.text.trim().parse()
                {
                    slide(s, k, v, true, mode, tx);
                }
                tx.request_poll();
            })
    } else {
        row()
            .key(format!("size-value/{key}"))
            .focusable(true)
            .role("button")
            .child(super::txt(
                display.clone(),
                theme::TYPE_SMALL,
                p.accent.ink(),
            ))
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.sizing.edit = Some((k, rune::TextEdit::new(n.to_string())));
                tx.focus(format!("size-input/{key}"), true);
            })
    };
    let control = col()
        .w_full()
        .px(ROW_PADDING)
        .py(3.)
        .child(
            row()
                .w_full()
                .center_y()
                .child(super::txt(label.clone(), theme::TYPE_SMALL, p.text_primary.ink()).grow(1.))
                .child(input),
        )
        .child(
            rune_kit::Slider::new(format!("size/{key}"), n.into())
                .range(min.into()..=max.into())
                .step(1.)
                .keyboard_step(1.)
                .fill()
                .label(label)
                .hide_label()
                .value_text(display)
                .on_change_tx(move |s: &mut AppState, v, done, tx| {
                    slide(s, k, v.round() as u16, done, mode, tx);
                })
                .build(&kit)
                .on_wheel(move |s: &mut AppState, event, tx| {
                    if event.momentum || event.dy == 0. {
                        return false;
                    }
                    let current = value(s, k, mode);
                    let n = if event.dy < 0. {
                        current.saturating_sub(1)
                    } else {
                        current.saturating_add(1)
                    };
                    slide(s, k, n, true, mode, tx);
                    true
                })
                .on_double_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    slide(s, k, default, true, mode, tx);
                }),
        );
    // Reference ticks for the previous presets. Keep the full track continuous.
    let ticks: &[u16] = match k {
        Details => &[28, 34, 38],
        List => &[22, 26, 30],
        Grid => &[0, 6, 20],
        Photos => &[4, 8, 14],
        Zoom => &[48, 64, 80, 96, 128, 192],
        Side => &[22, 32],
        Menu => &[22, 26, 30],
        General => &[50],
        _ => &[],
    };
    if ticks.is_empty() {
        return control;
    }
    let mut marks = row().w_full().px(7.).h(3.).a11y_hidden();
    let mut last = min;
    for &v in ticks {
        marks = marks
            .child(rune::el().grow(f32::from(v - last)))
            .child(rune::el().size(1., 3.).fill(p.text_muted.ink()));
        last = v;
    }
    control.child(marks.child(rune::el().grow(f32::from(max - last))))
}
pub(crate) fn picker(s: &AppState, mode: ViewMode) -> El {
    let keys: &[Size] = match mode {
        ViewMode::Icons => &[Zoom, Grid],
        ViewMode::Details => &[Details],
        ViewMode::List | ViewMode::Columns => &[List],
        ViewMode::Photos => &[Zoom, Photos],
    };
    col()
        .w_full()
        .children(keys.iter().map(|&k| slider(s, k, Some(mode))))
}
pub(crate) fn sidebar(s: &AppState) -> El {
    col()
        .w_full()
        .children(SIDEBAR_FIELDS.iter().map(|&k| slider(s, k, None)))
}
pub(crate) fn settings(s: &AppState) -> El {
    let p = s.appearance().palette();
    let look = super::shell::settings_look(s.appearance());
    let mut body = look
        .group(&t("sizes.title"))
        .child(slider(s, General, None));
    for &(group, keys) in GROUPS {
        let expanded = s.sizing.expanded == Some(group);
        body = body.child(
            row()
                .w_full()
                .h(32.)
                .center_y()
                .px(ROW_PADDING)
                .key(format!("sizes/{}", group.spec().0))
                .focusable(true)
                .role("button")
                .hover_fill(p.surface_hover.ink())
                .child(super::txt(
                    format!("{}  {}", if expanded { "−" } else { "+" }, group.title()),
                    theme::TYPE_BODY,
                    p.text_primary.ink(),
                ))
                .on_press(move |s: &mut AppState| {
                    s.sizing.expanded = (!expanded).then_some(group);
                    s.sizing.edit = None;
                }),
        );
        if expanded {
            body = body.children(keys.iter().map(|&k| slider(s, k, None)));
        }
    }
    body.child(
        row()
            .px(ROW_PADDING)
            .h(32.)
            .center_y()
            .focusable(true)
            .role("button")
            .child(super::txt(
                t("sizes.reset"),
                theme::TYPE_BODY,
                p.accent.ink(),
            ))
            .on_press(|s: &mut AppState| {
                for k in [General, SideIcon, ToolIcon, Zoom] {
                    change(s, k, k.spec().2, true, None);
                }
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn general_preserves_icon_sizes_and_resets_individual_spacing() {
        let mut v = Values::default();
        v.put(SideIcon, 24);
        v.put(ToolIcon, 22);
        v.put(Zoom, 21);
        v.change(General, 0);
        assert_eq!(v.density().values(), [6, 6, 0, 0]);
        assert_eq!(v.get(Side), 6);
        v.change(Details, 47);
        assert_eq!(v.get(List), 6);
        v.change(General, 100);
        assert_eq!(v.density().values(), [70, 64, 64, 64]);
        assert_eq!(
            (v.get(SideIcon), v.get(ToolIcon), v.get(Zoom)),
            (24, 22, 21)
        );
        v.change(General, 50);
        assert_eq!(v.density(), Density::Default);
    }
    #[test]
    fn invalid_folder_spacing_is_bounded() {
        assert_eq!(
            Density::custom([0, 255, 255, 255]).values(),
            [6, 64, 64, 64]
        );
    }
    #[test]
    fn individual_sizes_survive_reload_and_cancel() {
        let mut s = AppState::default();
        let mut a = Appearance {
            file_density: cajonera_core::config::FileDensity::Compact,
            ..Default::default()
        };
        a.sizes.insert("details".into(), 48);
        load(&mut s, &a);
        assert_eq!(s.file_density.values(), [48, 22, 0, 4]);
        s.shell.overlays.preferences = Some(Panel::Settings {
            config: Box::default(),
            tab: SettingsTab::Colors,
        });
        change(&mut s, General, 100, true, None);
        assert_eq!(s.file_density.values(), [70, 64, 64, 64]);
        s.shell.overlays.preferences = None;
        finish_preview(&mut s);
        assert_eq!(s.file_density.values(), [48, 22, 0, 4]);
    }
}
