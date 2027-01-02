//! Shared Rune settings components. Hosts supply colours, strings, actions and storage.
use rune::{Align, Color, Cursor, El, Icon, Key, Side, TextStyle, col, el, icon, row, text};
pub const WINDOW_SIZE: (f32, f32) = (800., 640.);
pub const SIDEBAR: f32 = 190.;
pub const ROW_HEIGHT: f32 = 34.;
pub const PADDING: f32 = 20.;
pub const TITLE: TextStyle = TextStyle::new(15., 600.);
pub const BODY: TextStyle = TextStyle::new(13., 400.);
pub const LABEL: TextStyle = TextStyle::new(12., 500.);
pub const CAPTION: TextStyle = TextStyle::new(11., 600.);

#[derive(Clone, Copy)]
pub struct Look {
    /// Apps may change the family without changing sizes or weights.
    pub family: rune::Family,
    pub background: Color,
    pub surface: Color,
    pub text: Color,
    pub muted: Color,
    pub border: Color,
    pub accent: Color,
    /// Text and icons over `accent`.
    pub on_accent: Color,
    /// Fill of a button that destroys, dark enough for white text.
    pub danger: Color,
}
/// How much a button matters where it is. Every text button of the app has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// What the surface is for. One at most, last in its row.
    Primary,
    /// Any other useful action.
    Soft,
    /// Leaving without doing anything: Cancel, Close, Later.
    Quiet,
    /// The last step of something that cannot be undone.
    Destroy,
}
pub fn sidebar(background: Color) -> El {
    col().w(SIDEBAR).h_full().fill(background)
}
pub fn navigation() -> El {
    row()
        .w_full()
        .min_h(30.)
        .gap(8.)
        .px(10.)
        .center_y()
        .radius(7.)
}
pub fn content() -> El {
    col().w_full().padding(PADDING).gap(12.)
}
pub fn card(surface: Color, border: Color, line: f32) -> El {
    col()
        .w_full()
        .fill(surface)
        .radius(12.)
        .border(line, border)
}
pub fn header(title: &str, muted: Color, family: rune::Family) -> El {
    row().w_full().px(14.).py(7.).child(
        text(title.to_owned())
            .font(CAPTION.family(family))
            .color(muted),
    )
}
pub fn field() -> El {
    row().w_full().min_h(ROW_HEIGHT).gap(10.).px(14.).center_y()
}
pub fn chip() -> El {
    row().center_y().px(7.).py(2.).radius(5.)
}
pub fn divider(border: Color) -> El {
    el().w_full().h(1.).fill(border)
}
pub fn layout(side: El, body: El, border: Color) -> El {
    row()
        .w_full()
        .h_full()
        .child(side)
        .child(el().w(1.).h_full().fill(border))
        .child(body.min_w(0.).grow(1.))
}
impl Look {
    pub fn group(self, title: &str) -> El {
        card(self.surface, self.border, 1.).child(header(title, self.muted, self.family))
    }
    /// Style an editable Rune control while retaining its host edit binding.
    pub fn input(self, control: El) -> El {
        control
            .single_line()
            .color(self.text)
            .fill(self.background)
            .border(1., self.border)
            .radius(6.)
            .px(10.)
            .py(5.)
            .min_h(28.)
            .min_w(0.)
            .focus_ring(1.5, 1., self.accent)
    }
    pub fn row(self, label: &str, control: El) -> El {
        field()
            .child(
                text(label.to_owned())
                    .font(BODY.family(self.family))
                    .color(self.text)
                    .min_w(0.)
                    .grow(1.)
                    .truncate(),
            )
            .child(control)
    }
    pub fn side(self, title: &str) -> El {
        sidebar(self.background).child(
            row()
                .px(14.)
                .py(14.)
                .gap(8.)
                .center_y()
                .child(icon(&GEAR, 16.).color(self.muted))
                .child(
                    text(title.to_owned())
                        .font(TITLE.family(self.family))
                        .color(self.text),
                ),
        )
    }
    pub fn section(self, kind: Section, title: &str, active: bool) -> El {
        navigation()
            .fill(if active {
                self.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .child(icon(kind.icon(), 16.).color(if active { self.accent } else { self.muted }))
            .child(
                text(title.to_owned())
                    .font(BODY.family(self.family))
                    .color(self.text)
                    .min_w(0.)
                    .truncate(),
            )
    }
    pub fn nav_item(self, kind: Section, title: &str, active: bool) -> El {
        self.section(kind, title, active)
            .role("button")
            .label(title.to_owned())
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .focus_ring(1.5, 1., self.accent)
            .cursor(Cursor::Pointer)
            .hover_fill(if active {
                self.accent.alpha(0.18)
            } else {
                self.text.alpha(0.055)
            })
    }
    pub fn general(self, title: &str, section: &str, footer: El, body: El) -> El {
        self.single(title, Section::General, section, footer, body)
    }
    pub fn single(self, title: &str, kind: Section, section: &str, footer: El, body: El) -> El {
        let side = self
            .side(title)
            .child(
                col()
                    .w_full()
                    .px(8.)
                    .child(self.section(kind, section, true)),
            )
            .child(el().grow(1.).min_h(0.))
            .child(footer);
        layout(
            side,
            content()
                .w(0.)
                .child(
                    text(section.to_owned())
                        .font(TITLE.family(self.family))
                        .color(self.text),
                )
                .child(body),
            self.border,
        )
        .fill(self.background)
    }
    pub fn gear(self, key: &str, label: &str) -> El {
        el().key(key.to_owned())
            .size(32., 32.)
            .radius(7.)
            .center()
            .role("button")
            .label(label.to_owned())
            .help(label.to_owned())
            .focusable(true)
            .press_on_return()
            .focus_ring(2., 1., self.accent)
            .cursor(Cursor::Pointer)
            .hover_fill(self.accent.alpha(0.15))
            .child(icon(&GEAR, 18.).color(self.text))
    }
}

/// One per settings surface. Values live in the consumer until confirmed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    open: Option<&'static str>,
    highlight: usize,
}
impl Choice {
    pub fn open_at(&mut self, id: &'static str, selected: usize) {
        self.open = Some(id);
        self.highlight = selected;
    }
    pub fn close(&mut self) {
        self.open = None;
    }
    pub fn is_open(self) -> bool {
        self.open.is_some()
    }
}
/// Builds rows and the matching anchored list. Attach the list once at the root.
pub struct Form<S> {
    look: Look,
    choice: Choice,
    edit: fn(&mut S) -> &mut Choice,
    overlay: Option<(El, El)>,
}
impl<S: 'static> Form<S> {
    pub fn new(look: Look, choice: Choice, edit: fn(&mut S) -> &mut Choice) -> Self {
        Self {
            look,
            choice,
            edit,
            overlay: None,
        }
    }
    pub fn select(
        &mut self,
        id: &'static str,
        title: &str,
        options: &[&str],
        selected: usize,
        pick: impl Fn(&mut S, usize) + 'static,
    ) -> El {
        self.select_tx(id, title, options, selected, move |s, i, _| pick(s, i))
    }
    pub fn select_tx(
        &mut self,
        id: &'static str,
        title: &str,
        options: &[&str],
        selected: usize,
        pick: impl Fn(&mut S, usize, &mut rune::Tx) + 'static,
    ) -> El {
        let look = self.look;
        let edit = self.edit;
        let open = self.choice.open == Some(id);
        let Some(&value) = options.get(selected) else {
            return chip().disabled(true).child(text("—").color(look.muted));
        };
        let trigger = selector()
            .key(format!("{id}-value"))
            .role("button")
            .label(format!("{title}: {value}"))
            .focusable(true)
            .press_on_return()
            .focus_ring(1.5, 2., look.accent)
            .cursor(Cursor::Pointer)
            .hover_fill(look.text.alpha(0.05))
            .child(
                text(value.to_owned())
                    .font(TextStyle::new(13., 500.).family(look.family))
                    .color(look.text)
                    .max_w(220.)
                    .truncate(),
            )
            .child(icon(&DOWN, 12.).color(if open { look.accent } else { look.muted }))
            .on_press(move |s: &mut S| {
                if open {
                    edit(s).close();
                    return;
                }
                edit(s).open_at(id, selected);
            });
        if open {
            let anchor = format!("{id}-value");
            let backdrop = el()
                .absolute(0., 0.)
                .w_full()
                .h_full()
                .anchored_backdrop(anchor.clone())
                .on_press(move |s: &mut S| edit(s).close());
            let n = options.len();
            let pick = std::rc::Rc::new(pick);
            let confirm = pick.clone();
            let mut list = menu_surface(look.surface, look.text)
                .key(format!("{id}-popup"))
                .role("listbox")
                .label(title.to_owned())
                .w(if options.iter().any(|v| v.chars().count() > 18) {
                    244.
                } else {
                    166.
                })
                .anchored_fit(anchor, Side::Bottom, Align::End, 4.)
                .on_escape(move |s: &mut S, _| edit(s).close())
                .key_layer(move |s: &mut S, e, tx| {
                    let c = edit(s);
                    if c.open != Some(id) {
                        return false;
                    }
                    match e.key {
                        Key::Up => c.highlight = (c.highlight + n - 1) % n,
                        Key::Down => c.highlight = (c.highlight + 1) % n,
                        Key::Enter => {
                            let i = c.highlight.min(n - 1);
                            c.close();
                            confirm(s, i, tx)
                        }
                        Key::Escape => c.close(),
                        Key::Tab => {
                            c.close();
                            return false;
                        }
                        _ => return false,
                    }
                    true
                });
            // Tall enough for the ten languages; it scrolls when the window is shorter.
            if n > 8 {
                list = list.max_h(360.).scroll(rune::ScrollSpec::default())
            }
            for (i, &name) in options.iter().enumerate() {
                let pick = pick.clone();
                let choose = move |s: &mut S, tx: &mut rune::Tx| {
                    edit(s).close();
                    pick(s, i, tx)
                };
                let option = menu_item(look.text, i == self.choice.highlight)
                    .key(format!("{id}-option-{i}"))
                    .role("option")
                    .label(name.to_owned())
                    .a11y_selected(i == selected)
                    .child(
                        text(name.to_owned())
                            .font(
                                TextStyle::new(13., if i == selected { 550. } else { 400. })
                                    .family(look.family),
                            )
                            .color(option_ink(look.text, look.accent, i == selected))
                            .max_lines(1)
                            .truncate()
                            .grow(1.),
                    );
                let mut option = press(option, choose);
                if i == selected {
                    option = option.child(icon(&TICK, 14.).color(look.accent))
                }
                list = list.child(option);
            }
            self.overlay = Some((backdrop, list));
        }
        trigger
    }
    pub fn finish(self, root: El) -> El {
        match self.overlay {
            Some((backdrop, list)) => root.child(backdrop).child(list),
            None => root,
        }
    }
}
macro_rules! glyph {
    ($name:ident,$path:literal) => {
        pub static $name: Icon = Icon {
            name: concat!("rune-settings-", stringify!($name)),
            view:24.,
            body:concat!(r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d=""#, $path, r#""/>"#),
        };
    };
}
glyph!(
    GEAR,
    "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z"
);
glyph!(DOWN, "M6 9l6 6 6-6");
glyph!(TICK, "M4 12L10 18L20 6");
pub const THEMES: [Option<bool>; 3] = [None, Some(true), Some(false)];
pub fn theme_index(dark: Option<bool>) -> usize {
    match dark {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    }
}
pub fn theme_names(es: bool) -> [&'static str; 3] {
    if es {
        ["Sistema", "Oscuro", "Claro"]
    } else {
        ["System", "Dark", "Light"]
    }
}
pub fn version(es: bool, number: &str, color: Color) -> El {
    version_with_family(es, number, color, rune::Family::Sans)
}
pub fn version_with_family(es: bool, number: &str, color: Color, family: rune::Family) -> El {
    let word = if es { "Versión" } else { "Version" };
    version_label(format!("{word} {number}"), color, family)
}
/// The version footer with a label the host already translated.
pub fn version_label(label: String, color: Color, family: rune::Family) -> El {
    col()
        .px(14.)
        .py(12.)
        .gap(2.)
        .child(text(label).font(CAPTION.family(family)).color(color))
}
pub fn shortcut(action: El, chord: El) -> El {
    field().child(action.grow(1.)).child(chord)
}
pub fn selector() -> El {
    row().center_y().gap(7.).min_h(26.).px(4.).radius(5.)
}
pub fn option_ink(ink: Color, accent: Color, selected: bool) -> Color {
    if selected { ink.mix(accent, 0.24) } else { ink }
}
pub fn menu_surface(surface: Color, ink: Color) -> El {
    let surface = surface.alpha(1.);
    let dark = surface.luminance() < 0.35;
    col()
        .padding(4.)
        .gap(1.)
        .radius(9.)
        .fill(if dark {
            surface.mix(ink, 0.014)
        } else {
            surface.mix(Color::WHITE, 0.65)
        })
        .border(1., ink.alpha(0.15))
        .shadow(4., 14., Color::BLACK.alpha(if dark { 0.28 } else { 0.13 }))
}
pub fn menu_item(ink: Color, highlight: bool) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.)
        .px(10.)
        .min_h(30.)
        .radius(5.)
        .fill(if highlight {
            ink.alpha(0.065)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(ink.alpha(0.10))
        .cursor(Cursor::Pointer)
}
impl Look {
    /// A button for the main action of a surface, or for any other one.
    pub fn button(self, label: &str, primary: bool) -> El {
        self.toned(label, if primary { Tone::Primary } else { Tone::Soft })
    }
    /// A button in a footer, a bar or a dialog.
    pub fn toned(self, label: &str, tone: Tone) -> El {
        self.text_button(label, None, tone, 13.)
            .h(32.)
            .px(if matches!(tone, Tone::Quiet) {
                12.
            } else {
                16.
            })
            .radius(8.)
    }
    /// [`Self::toned`] with an icon before the label.
    pub fn toned_icon(self, label: &str, glyph: &'static Icon, tone: Tone) -> El {
        self.text_button(label, Some(glyph), tone, 13.)
            .h(32.)
            .px(14.)
            .radius(8.)
    }
    /// The size for the rows of a card, a panel or a list.
    pub fn small(self, label: &str, tone: Tone) -> El {
        self.text_button(label, None, tone, 12.)
            .h(26.)
            .px(10.)
            .radius(6.)
    }
    /// An action every row of a list repeats: an icon without a box, named on hover.
    pub fn row_action(self, label: &str, glyph: &'static Icon) -> El {
        row()
            .center()
            .size(28., 28.)
            .radius(6.)
            .role("button")
            .label(label.to_owned())
            .help(label.to_owned())
            .focusable(true)
            .press_on_return()
            .focus_ring(2., 1., self.accent)
            .cursor(Cursor::Pointer)
            .hover_fill(self.text.alpha(0.10))
            .press_fill(self.text.alpha(0.16))
            .child(icon(glyph, 15.).color(self.muted))
    }
    /// One value of a short list where only one is chosen. It is a state, so it never
    /// looks like a button that does something.
    pub fn choice(self, label: &str, chosen: bool) -> El {
        let (fill, border, ink) = if chosen {
            (self.accent.alpha(0.20), self.accent, self.text)
        } else {
            (self.background, self.border, self.muted)
        };
        row()
            .center()
            .h(26.)
            .px(10.)
            .radius(6.)
            .fill(fill)
            .border(1., border)
            .role("button")
            .label(label.to_owned())
            .a11y_selected(chosen)
            .focusable(true)
            .press_on_return()
            .focus_ring(2., 1., self.accent)
            .cursor(Cursor::Pointer)
            .hover_fill(if chosen {
                fill
            } else {
                self.background.mix(self.text, 0.08)
            })
            .child(
                text(label.to_owned())
                    .font(LABEL.family(self.family))
                    .color(ink),
            )
    }
    fn text_button(self, label: &str, glyph: Option<&'static Icon>, tone: Tone, size: f32) -> El {
        // Away from the ink of the label, so it reads better while pressed, not worse.
        let deepen = |fill: Color, ink: Color, by: f32| {
            fill.mix(
                if ink.luminance() < 0.5 {
                    Color::WHITE
                } else {
                    Color::BLACK
                },
                by,
            )
        };
        let (fill, hover, press, ink) = match tone {
            Tone::Primary => (
                self.accent,
                deepen(self.accent, self.on_accent, 0.14),
                deepen(self.accent, self.on_accent, 0.24),
                self.on_accent,
            ),
            Tone::Soft => (
                self.text.alpha(0.10),
                self.text.alpha(0.16),
                self.text.alpha(0.21),
                self.text,
            ),
            Tone::Quiet => (
                Color::TRANSPARENT,
                self.text.alpha(0.10),
                self.text.alpha(0.16),
                self.muted,
            ),
            Tone::Destroy => (
                self.danger,
                deepen(self.danger, Color::WHITE, 0.10),
                deepen(self.danger, Color::WHITE, 0.18),
                Color::WHITE,
            ),
        };
        let weight = if matches!(tone, Tone::Primary | Tone::Destroy) {
            600.
        } else {
            500.
        };
        let mut button = row()
            .center()
            .gap(6.)
            .fill(fill)
            .hover_fill(hover)
            .press_fill(press)
            .role("button")
            .label(label.to_owned())
            .focusable(true)
            .press_on_return()
            .focus_ring(2., 2., self.accent)
            .cursor(Cursor::Pointer);
        if let Some(glyph) = glyph {
            button = button.child(icon(glyph, 14.).color(ink));
        }
        button.child(
            text(label.to_owned())
                .font(TextStyle::new(size, weight).family(self.family))
                .color(ink),
        )
    }
    /// Keep the action bar visible while the content scrolls.
    pub fn frame(self, body: El, bar: El) -> El {
        col()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .gap(12.)
            .child(col().w_full().grow(1.).min_h(0.).child(body))
            .child(divider(self.border))
            .child(bar)
    }
    pub fn bar(self, notice: &str) -> El {
        row().w_full().center_y().gap(8.).child(
            text(notice.to_owned())
                .font(CAPTION.family(self.family))
                .color(self.muted)
                .min_w(0.)
                .grow(1.)
                .truncate(),
        )
    }
    pub fn immediate<S: 'static>(self, body: El, es: bool) -> El {
        self.with_close::<S>(
            body,
            es,
            if es {
                "Los cambios se aplican al instante."
            } else {
                "Changes take effect immediately."
            },
        )
    }
    pub fn with_close<S: 'static>(self, body: El, es: bool, notice: &str) -> El {
        let close = press(
            self.button(if es { "Cerrar" } else { "Close" }, true)
                .key("settings-close"),
            |_: &mut S, tx| tx.close_window(),
        );
        self.frame(body, self.bar(notice).child(close))
    }
    pub fn confirm<S: 'static>(
        self,
        body: El,
        es: bool,
        cancel_key: &str,
        accept_key: &str,
        cancel: fn(&mut S, &mut rune::Tx),
        accept: fn(&mut S, &mut rune::Tx),
    ) -> El {
        let labels = if es {
            ["Cancelar", "Aceptar"]
        } else {
            ["Cancel", "OK"]
        };
        self.confirm_labeled(body, labels, cancel_key, accept_key, cancel, accept)
    }
    /// [`Self::confirm`] with cancel and accept labels the host already translated.
    pub fn confirm_labeled<S: 'static>(
        self,
        body: El,
        [cancel_label, accept_label]: [&str; 2],
        cancel_key: &str,
        accept_key: &str,
        cancel: fn(&mut S, &mut rune::Tx),
        accept: fn(&mut S, &mut rune::Tx),
    ) -> El {
        let cancel = press(
            self.toned(cancel_label, Tone::Quiet)
                .key(cancel_key.to_owned()),
            cancel,
        );
        let accept = press(
            self.button(accept_label, true).key(accept_key.to_owned()),
            accept,
        );
        self.frame(body, self.bar("").child(cancel).child(accept))
    }
}
pub fn press<S: 'static>(control: El, handler: impl Fn(&mut S, &mut rune::Tx) + 'static) -> El {
    #[cfg(feature = "legacy-press")]
    return control.on_press(handler);
    #[cfg(not(feature = "legacy-press"))]
    control.on_press_tx(handler)
}
pub fn action(label: &str, look: Look) -> El {
    look.button(label, false)
}
pub fn toggle(label: &str, on: bool, look: Look) -> El {
    let mut rail = row()
        .size(32., 18.)
        .padding(3.)
        .radius(9.)
        .center_y()
        .role("switch")
        .checked(on)
        .label(label.to_owned())
        .focusable(true)
        .press_on_return()
        .focus_ring(2., 1., look.accent)
        .cursor(Cursor::Pointer)
        .fill(if on { look.accent } else { look.muted });
    if on {
        rail = rail.child(el().grow(1.))
    }
    rail.child(el().size(12., 12.).radius(6.).fill(look.background))
}
impl<S: 'static> Form<S> {
    pub fn application(
        &mut self,
        es: bool,
        dark: Option<bool>,
        language: fn(&mut S, bool),
        theme: fn(&mut S, Option<bool>),
    ) -> El {
        let lang = if es { "Idioma" } else { "Language" };
        let mode = if es { "Tema" } else { "Theme" };
        let first = self.select(
            "settings-lang",
            lang,
            &["Español", "English"],
            usize::from(!es),
            move |s, i| language(s, i == 0),
        );
        let second = self.select(
            "settings-theme",
            mode,
            &theme_names(es),
            theme_index(dark),
            move |s, i| theme(s, THEMES[i]),
        );
        let l = self.look;
        l.group(if es { "Aplicación" } else { "Application" })
            .key("settings-group")
            .child(
                field()
                    .key("settings-lang-row")
                    .child(icon(&GLOBE, 16.).color(l.muted))
                    .child(
                        text(lang)
                            .font(BODY.family(l.family))
                            .color(l.text)
                            .grow(1.),
                    )
                    .child(first),
            )
            .child(divider(l.border))
            .child(
                field()
                    .key("settings-theme-row")
                    .child(icon(&MONITOR, 16.).color(l.muted))
                    .child(
                        text(mode)
                            .font(BODY.family(l.family))
                            .color(l.text)
                            .grow(1.),
                    )
                    .child(second),
            )
    }
}
glyph!(
    GLOBE,
    "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M2 12h20 M12 2C6 6 6 18 12 22C18 18 18 6 12 2Z"
);
glyph!(
    MONITOR,
    "M4 4h16q2 0 2 2v9q0 2-2 2H4q-2 0-2-2V6q0-2 2-2Z M12 17v4 M8 21h8"
);
/// Per-app window state. Rune shares the host model across both native windows.
#[derive(Clone, Copy, Default, Debug)]
pub struct Window {
    pub choice: Choice,
    pub visible: bool,
}
impl Window {
    /// Opens the settings window and returns its handle, or focuses it when already open.
    pub fn open<S: 'static>(
        s: &mut S,
        tx: &mut rune::Tx,
        title: &str,
        access: fn(&mut S) -> &mut Window,
        close: fn(&mut S, &mut rune::Tx),
        view: fn(&S, &mut rune::Cx<S>) -> El,
    ) -> Option<rune::WindowHandle> {
        let state = access(s);
        if state.visible {
            tx.focus_window("settings");
            return None;
        }
        state.visible = true;
        state.choice.close();
        Some(tx.open_shared_window(window(title, view).on_close(close)))
    }
}
/// Default height for Rune's own titlebar on secondary settings windows.
pub const TITLEBAR_HEIGHT: f32 = 36.;

/// Render an embedded application icon, decoding it once per UI thread.
pub fn titlebar_icon(bytes: &'static [u8]) -> El {
    thread_local! {
        static ICON: std::cell::RefCell<Option<rune::Image>> = const { std::cell::RefCell::new(None) };
    }
    ICON.with(|slot| {
        let mut slot = slot.borrow_mut();
        let image = slot.get_or_insert_with(|| {
            let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
            let image = cache.load(bytes);
            let _ = image.wait();
            image
        });
        el().size(16., 16.)
            .shrink()
            .pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
    })
}

/// Keep Windows caption hit testing and Snap Layouts. Linux uses flat controls.
pub fn integrated_titlebar(height: f32) -> rune::Titlebar {
    rune::Titlebar::new(height)
        .own_frame(true)
        .controls(!cfg!(target_os = "linux"))
}

pub fn show_controls(chrome: rune::ChromeInsets, fullscreen: bool) -> bool {
    cfg!(target_os = "linux") && chrome.height > 0. && !fullscreen
}

pub const CONTROLS_WIDTH: f32 = 106.;

/// The close action runs the window's on_close hook.
pub fn window_controls<S: 'static>(ink: Color, maximized: bool) -> El {
    macro_rules! glyph {
 ($name:ident,$path:literal)=>{static $name:rune::Icon=rune::Icon{name:concat!("window-",stringify!($name)),view:16.,body:concat!(r#"<path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" d=""#,$path,r#""/>"#)};};
 }
    glyph!(MIN, "M3 8H13");
    glyph!(
        MAX,
        "M4 3H12Q13 3 13 4V12Q13 13 12 13H4Q3 13 3 12V4Q3 3 4 3Z"
    );
    glyph!(RESTORE, "M3 5H11V13H3Z M5 3H13V11");
    glyph!(CLOSE, "M3.5 3.5L12.5 12.5M12.5 3.5L3.5 12.5");
    let button = |glyph: &'static rune::Icon,
                  label: &'static str,
                  action: fn(&mut rune::Tx),
                  close: bool| {
        let wash = if close {
            rune::color::hex("#EF4444").unwrap()
        } else {
            ink
        };
        rune::el()
            .key(glyph.name)
            .role("button")
            .label(label)
            .focusable(false)
            .size(34., 28.)
            .radius(6.)
            .center()
            .hover_fill(wash.alpha(if close { 0.32 } else { 0.10 }))
            .press_fill(wash.alpha(if close { 0.48 } else { 0.18 }))
            .child(rune::icon(glyph, 16.).color(ink))
            .on_press(move |_: &mut S, tx: &mut rune::Tx| action(tx))
    };
    row()
        .gap(2.)
        .w(CONTROLS_WIDTH)
        .center_y()
        .child(button(&MIN, "Minimizar", rune::Tx::minimize, false))
        .child(button(
            if maximized { &RESTORE } else { &MAX },
            if maximized { "Restaurar" } else { "Maximizar" },
            rune::Tx::toggle_maximized,
            false,
        ))
        .child(button(&CLOSE, "Cerrar", rune::Tx::request_user_close, true))
}

/// Wraps a settings view with a draggable titlebar strip when Rune draws its own frame.
/// When the native frame stays active (`chrome.height <= 0.`), returns `body` untouched.
pub fn wrap_titlebar<S: 'static>(
    look: Look,
    chrome: rune::ChromeInsets,
    controls: Option<bool>,
    title: &str,
    icon: &'static [u8],
    body: El,
) -> El {
    if chrome.height <= 0. {
        return body;
    }
    let bar = row()
        .w_full()
        .h(chrome.height)
        .shrink()
        .fill(look.background)
        .border_sides([0., 0., 1., 0.], look.border)
        .pl(chrome.leading + 12.)
        .pr(chrome.trailing + 8.)
        .center_y()
        .gap(8.)
        .window_drag()
        .child(titlebar_icon(icon))
        .child(
            text(title.to_owned())
                .font(CAPTION.family(look.family))
                .color(look.muted)
                .min_w(0.)
                .truncate(),
        );
    let bar = if let Some(maximized) = controls {
        bar.child(rune::el().grow(1.))
            .child(window_controls::<S>(look.text, maximized))
    } else {
        bar
    };
    col()
        .w_full()
        .h_full()
        .child(bar)
        .child(body.min_h(0.).grow(1.))
}

pub fn window<S: 'static>(
    title: &str,
    view: fn(&S, &mut rune::Cx<S>) -> El,
) -> rune::SharedWindowSpec<S> {
    rune::SharedWindowSpec::new("settings", title, WINDOW_SIZE, view)
        .min_size((580., 420.))
        .titlebar(integrated_titlebar(TITLEBAR_HEIGHT))
}
/// Stable visual identity for the same section across products and locales.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Shortcuts,
    Files,
    Tags,
    Actions,
    Connection,
    Terminal,
    Notifications,
    Updates,
    ConfigFile,
    Security,
}
impl Section {
    pub fn icon(self) -> &'static Icon {
        match self {
            Self::General => &SLIDERS,
            Self::Appearance => &PALETTE,
            Self::Shortcuts => &KEYBOARD,
            Self::Files => &FOLDER,
            Self::Tags => &TAG,
            Self::Actions => &BOLT,
            Self::Connection => &NETWORK,
            Self::Terminal => &TERMINAL,
            Self::Notifications => &BELL,
            Self::Updates => &REFRESH,
            Self::ConfigFile => &DOCUMENT,
            Self::Security => &LOCK,
        }
    }
}
glyph!(
    SLIDERS,
    "M3 7h3m5 0h10 M3 17h10m5 0h3 M11 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0 M18 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0"
);
glyph!(
    PALETTE,
    "M12 3a9 9 0 1 0 0 18c1.5 0 2-1 1.6-2.2c-.5-1.4 .3-2.8 2-2.8H18a3 3 0 0 0 3-3C21 7 17 3 12 3Z M7.5 12.5h.1M9 8h.1M13.5 6.8h.1M17 10h.1"
);
glyph!(
    TAG,
    "M12 2H2v10l9.29 9.29a2.41 2.41 0 0 0 3.41 0l6.59-6.59a2.41 2.41 0 0 0 0-3.41L12 2Z M7 7h.01"
);
glyph!(
    KEYBOARD,
    "M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2Z M6 9h.1M10 9h.1M14 9h.1M18 9h.1M6 12h.1M10 12h.1M14 12h.1M18 12h.1M8 15h8"
);
glyph!(
    FOLDER,
    "M3 7V5q0-1 1-1h5l3 3h8q1 0 1 1v10q0 2-2 2H5q-2 0-2-2Z M3 10h18"
);
glyph!(
    NETWORK,
    "M9 3h6v5H9ZM12 8v4M5 16v-4h14v4M2 16h6v5H2ZM16 16h6v5h-6Z"
);
glyph!(TERMINAL, "M4 6l6 6-6 6M12 18h8");
glyph!(
    BELL,
    "M5 10a7 7 0 0 1 14 0v4l2 3H3l2-3ZM10 20a2.5 2.5 0 0 0 4 0"
);
glyph!(
    REFRESH,
    "M3 4v5h5M21 20v-5h-5M3 9a9.5 9.5 0 0 1 17-2M21 15A9.5 9.5 0 0 1 4 17"
);
glyph!(DOCUMENT, "M6 2h8l5 5v14H5V2ZM14 2v6h5M9 12h6M9 16h4");
glyph!(BOLT, "M13 2L4 14h7l-1 8 9-12h-7l1-8Z");
glyph!(
    LOCK,
    "M6 11V8a6 6 0 0 1 12 0v3 M5 11h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1Z M12 15v4"
);
