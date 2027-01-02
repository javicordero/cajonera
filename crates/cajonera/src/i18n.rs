//! Internationalization: catalog loading, locale negotiation and translation helpers.
//!
//! The catalogs live at the repository root in `locales/` and are compiled into the
//! binary by `rust-i18n` (see `docs/i18n.md`). English is the source language and the
//! fallback; [`SUPPORTED_LOCALES`] lists every language that ships.
//!
//! - [`init`] picks the initial locale: `CAJONERA_LANG` > the configured setting >
//!   the system locale > English.
//! - [`set_language`] switches the language at runtime, without a restart.
//! - [`t`] translates a key; [`t_args`] also fills `{{placeholders}}`.
//! - [`plural`] resolves the CLDR `one`/`other` variant of a plural message.

use std::fmt::Write as _;

rust_i18n::i18n!("../../locales", fallback = "en");

/// Every shipped locale, in the order of the language menu.
pub const SUPPORTED_LOCALES: [Locale; 10] = [
    Locale::En,
    Locale::Es,
    Locale::Fr,
    Locale::De,
    Locale::It,
    Locale::PtBr,
    Locale::ZhCn,
    Locale::ZhTw,
    Locale::Ja,
    Locale::Ko,
];

/// The source language and the last-resort fallback.
pub const DEFAULT_LOCALE: Locale = Locale::En;

/// Developer override for the active language (wins over the config file).
pub const LANGUAGE_ENV: &str = "CAJONERA_LANG";

/// A shipped language, named after its BCP 47 tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Locale {
    /// English, the source language.
    #[default]
    En,
    /// Spanish.
    Es,
    /// French.
    Fr,
    /// German.
    De,
    /// Italian.
    It,
    /// Brazilian Portuguese.
    PtBr,
    /// Simplified Chinese.
    ZhCn,
    /// Traditional Chinese, with the terms used in Taiwan.
    ZhTw,
    /// Japanese.
    Ja,
    /// Korean.
    Ko,
}

impl Locale {
    /// The BCP 47 tag used by the catalogs and by `general.language`.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::De => "de",
            Self::It => "it",
            Self::PtBr => "pt-BR",
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    /// The language's name in the language itself, never translated.
    pub const fn endonym(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::De => "Deutsch",
            Self::It => "Italiano",
            Self::PtBr => "Português (Brasil)",
            Self::ZhCn => "简体中文",
            Self::ZhTw => "繁體中文",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
        }
    }

    /// Parse a tag (`es`, `es-ES`, `es_ES.UTF-8`) to a shipped locale.
    ///
    /// Other regions share the shipped variant. Chinese is told apart by its script, which
    /// Taiwan, Hong Kong and Macau write in Traditional unless the tag says otherwise.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let tag = tag.trim().to_ascii_lowercase();
        let mut parts = tag.split(['-', '_', '.', '@']);
        match parts.next().unwrap_or_default() {
            "en" => Some(Self::En),
            "es" => Some(Self::Es),
            "fr" => Some(Self::Fr),
            "de" => Some(Self::De),
            "it" => Some(Self::It),
            "pt" => Some(Self::PtBr),
            "zh" => {
                let parts: Vec<&str> = parts.collect();
                let traditional = !parts.contains(&"hans")
                    && parts
                        .iter()
                        .any(|part| matches!(*part, "hant" | "tw" | "hk" | "mo"));
                Some(if traditional { Self::ZhTw } else { Self::ZhCn })
            }
            "ja" => Some(Self::Ja),
            "ko" => Some(Self::Ko),
            _ => None,
        }
    }

    /// The `strftime` pattern for a full local date and time.
    pub const fn date_time_format(self) -> &'static str {
        match self {
            Self::En => "%Y-%m-%d %H:%M",
            Self::Es | Self::Fr | Self::It | Self::PtBr => "%d/%m/%Y %H:%M",
            Self::De => "%d.%m.%Y %H:%M",
            Self::ZhCn | Self::ZhTw | Self::Ja => "%Y/%m/%d %H:%M",
            Self::Ko => "%Y. %-m. %-d. %H:%M",
        }
    }

    /// Whether decimals are written after a comma.
    pub const fn decimal_comma(self) -> bool {
        matches!(self, Self::Es | Self::Fr | Self::De | Self::It | Self::PtBr)
    }

    /// The language Rune picks Han glyphs for. `None` keeps its default detection.
    const fn text_language(self) -> Option<&'static str> {
        match self {
            Self::ZhCn => Some("zh-Hans"),
            Self::ZhTw => Some("zh-Hant"),
            Self::Ja => Some("ja"),
            Self::Ko => Some("ko"),
            _ => None,
        }
    }
}

/// The locale reported by the operating system, if it is one we ship.
pub fn system_locale() -> Option<Locale> {
    sys_locale::get_locale()
        .as_deref()
        .and_then(Locale::from_tag)
}

/// The locale forced through `CAJONERA_LANG`, if any.
pub fn env_locale() -> Option<Locale> {
    std::env::var(LANGUAGE_ENV)
        .ok()
        .and_then(|value| Locale::from_tag(&value))
}

/// Resolve the startup locale from the setting (`"system"`, a [`Locale::tag`] or unset).
pub fn negotiate(setting: Option<&str>) -> Locale {
    env_locale()
        .or_else(|| setting.and_then(Locale::from_tag))
        .or_else(system_locale)
        .unwrap_or(DEFAULT_LOCALE)
}

/// Negotiate and apply the startup locale; returns the one that was chosen.
pub fn init(setting: Option<&str>) -> Locale {
    let locale = negotiate(setting);
    set_language(locale);
    locale
}

/// Switch the active language. Open windows re-render with the new catalog.
pub fn set_language(locale: Locale) {
    rust_i18n::set_locale(locale.tag());
    // The same Han code points are drawn differently in Chinese, Japanese and Korean.
    rune::text::set_language(locale.text_language());
    rune::set_labels(|label| rune_label_key(label).map(t));
}

/// The message for a word Rune writes itself, in the menus of text fields and selectable text.
const fn rune_label_key(label: rune::Label<'_>) -> Option<&'static str> {
    match label {
        rune::Label::Cut => Some("ops.cut"),
        rune::Label::Copy => Some("ops.copy"),
        rune::Label::Paste => Some("ops.paste"),
        rune::Label::SelectAll => Some("ops.select_all"),
        rune::Label::Undo => Some("ops.undo"),
        rune::Label::Redo => Some("ops.redo"),
        _ => None,
    }
}

/// The language of a headless scene: English whatever the system speaks, so snapshots are
/// deterministic, unless `CAJONERA_LANG` asks for a translation to review.
pub fn set_scene_language() {
    set_language(env_locale().unwrap_or(DEFAULT_LOCALE));
}

/// The active language.
pub fn current() -> Locale {
    Locale::from_tag(&rust_i18n::locale()).unwrap_or(DEFAULT_LOCALE)
}

/// Translate a key in the active locale (English fallback, then the key itself).
pub fn t(key: &str) -> String {
    _rust_i18n_translate(&rust_i18n::locale(), key).into_owned()
}

/// Translate a key in `locale` instead of the active one.
pub fn t_in(locale: Locale, key: &str) -> String {
    _rust_i18n_translate(locale.tag(), key).into_owned()
}

/// Translate a key and replace `{{name}}` placeholders with the given values.
///
/// Values are inserted verbatim; paths are quoted by the message itself.
pub fn t_args(key: &str, args: &[(&str, String)]) -> String {
    fill(t(key), args)
}

/// [`t_args`] in `locale` instead of the active one.
pub fn t_args_in(locale: Locale, key: &str, args: &[(&str, String)]) -> String {
    fill(t_in(locale, key), args)
}

fn fill(mut text: String, args: &[(&str, String)]) -> String {
    for (name, value) in args {
        let mut placeholder = String::new();
        let _ = write!(placeholder, "{{{{{name}}}}}");
        text = text.replace(&placeholder, value);
    }
    text
}

/// The variant of a plural message `locale` reads for `count`: `one` or `other`.
///
/// French and Brazilian Portuguese count zero as singular. Chinese, Japanese and Korean
/// have no plural, but their catalogs still hold both variants because some singular
/// messages name the item instead of counting it (`undo.step.*`).
pub const fn plural_category(locale: Locale, count: u64) -> &'static str {
    match (locale, count) {
        (_, 1) | (Locale::Fr | Locale::PtBr, 0) => "one",
        _ => "other",
    }
}

/// The catalog key for a plural message, e.g. `view.status.items` + 2 -> `...items.other`.
pub fn plural_key(key: &str, count: u64) -> String {
    format!("{key}.{}", plural_category(current(), count))
}

/// Translate a plural message and fill `{{count}}`.
pub fn plural(key: &str, count: u64) -> String {
    t_args(&plural_key(key, count), &[("count", count.to_string())])
}

/// Display a size given in bytes (IEC units, one decimal for non-integer values).
///
/// Unit symbols are not translated; the decimal separator comes from the catalog
/// string when it is embedded, `human_bytes` keeps it locale-neutral in v1.
pub fn size(bytes: u64) -> String {
    human_bytes::human_bytes(bytes as f64)
}

/// Display a speed with about two significant digits: more would only flicker.
pub fn speed(bytes_per_second: u64) -> String {
    let speed = bytes_per_second as f64;
    let mut unit = 1.0;
    while speed / unit >= 1000.0 {
        unit *= 1024.0;
    }
    let step = match speed / unit {
        n if n >= 100.0 => 10.0,
        n if n >= 10.0 => 1.0,
        _ if unit > 1.0 => 0.1,
        _ => 1.0,
    } * unit;
    let rounded = (speed / step).round() * step;
    format!("{}/s", human_bytes::human_bytes(rounded))
}

/// Say how long something has left. The core already rounded it: five seconds stands for
/// "a few".
pub fn time_left(left: std::time::Duration) -> String {
    let seconds = left.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
    match (hours, minutes) {
        (0, 0) if seconds <= 5 => t("ops.progress.left.moment"),
        (0, 0) => t_args(
            "ops.progress.left.seconds",
            &[("count", seconds.to_string())],
        ),
        (0, _) => plural("ops.progress.left.minutes", minutes),
        (25.., _) => t("ops.progress.left.day"),
        (_, 0) => plural("ops.progress.left.hours", hours),
        _ => t_args(
            "ops.progress.left.hours_minutes",
            &[
                ("hours", hours.to_string()),
                ("minutes", minutes.to_string()),
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    const EN_CATALOG: &str = include_str!("../../../locales/en.json");
    const ES_CATALOG: &str = include_str!("../../../locales/es.json");

    fn source(locale: Locale) -> &'static str {
        match locale {
            Locale::En => EN_CATALOG,
            Locale::Es => ES_CATALOG,
            Locale::Fr => include_str!("../../../locales/fr.json"),
            Locale::De => include_str!("../../../locales/de.json"),
            Locale::It => include_str!("../../../locales/it.json"),
            Locale::PtBr => include_str!("../../../locales/pt-BR.json"),
            Locale::ZhCn => include_str!("../../../locales/zh-CN.json"),
            Locale::ZhTw => include_str!("../../../locales/zh-TW.json"),
            Locale::Ja => include_str!("../../../locales/ja.json"),
            Locale::Ko => include_str!("../../../locales/ko.json"),
        }
    }

    fn catalog(source: &str) -> BTreeMap<String, String> {
        let value: serde_json::Value =
            serde_json::from_str(source).expect("the catalog is valid JSON");
        let object = value
            .as_object()
            .expect("the catalog is a flat JSON object");
        object
            .iter()
            .map(|(key, value)| {
                let text = value.as_str().expect("every catalog value is a string");
                (key.clone(), text.to_owned())
            })
            .collect()
    }

    fn placeholders(message: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut rest = message;
        while let Some(start) = rest.find("{{") {
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else { break };
            found.insert(after[..end].to_owned());
            rest = &after[end + 2..];
        }
        found
    }

    #[test]
    fn the_words_rune_writes_are_translated() {
        use rune::Label;
        let en = catalog(EN_CATALOG);
        let spanish = |label| rune_label_key(label).map(|key| t_in(Locale::Es, key));
        for label in [
            Label::Cut,
            Label::Copy,
            Label::Paste,
            Label::SelectAll,
            Label::Undo,
            Label::Redo,
        ] {
            assert!(en.contains_key(rune_label_key(label).unwrap()), "{label:?}");
        }
        assert_eq!(spanish(Label::Copy).as_deref(), Some("Copiar"));
        assert_eq!(rune_label_key(Label::Maximize), None);
    }

    #[test]
    fn catalogs_have_key_and_placeholder_parity() {
        let en = catalog(EN_CATALOG);
        let en_keys: BTreeSet<&String> = en.keys().collect();
        assert_eq!(
            en.len(),
            1532,
            "the catalogs include KDE Connect, KDE Service Menus, throw, folder size, drag count, group-by-kind, search category, clean, duplicates, disk usage map, bookmark, custom sidebar, sidebar customization, tags, recents, conflict option, multi-pane layout, command bar, toolbar editor, photos and columns views, color theme, window opacity, renderer, drawer, updates, undo history, journal recovery, folder view, home page, startup page, shortcut editor, context menu search, click mode, click area, background double-click, trash confirmation, tag management, quick-open, structured filter, disk SMART health, batch rename, rich preview, code, table and JSON preview, media preview, file picker, administrator retry, custom action, command palette, conflict pre-scan, time-left, file rate, newer-only/rename-existing, verify-after-copy, archive, tag panel, path format, sizing, SMB browsing, SFTP connection, show in folder, Win+E, program-in-use, device-wait, disconnected-folder, secret folder, customize-folder, section/folder-editor and sort option keys"
        );
        for key in en.keys() {
            if let Some(base) = key.strip_suffix(".one") {
                assert!(
                    en.contains_key(&format!("{base}.other")),
                    "missing .other for {key}"
                );
            }
        }

        for locale in SUPPORTED_LOCALES {
            let tag = locale.tag();
            let translated = catalog(source(locale));
            let keys: BTreeSet<&String> = translated.keys().collect();
            assert_eq!(
                en_keys, keys,
                "en.json and {tag}.json must contain the same keys"
            );
            for (key, english) in &en {
                let message = &translated[key];
                assert_eq!(
                    placeholders(english),
                    placeholders(message),
                    "placeholder mismatch for {key} in {tag}.json"
                );
                assert!(
                    !message.trim().is_empty(),
                    "empty value for {key} in {tag}.json"
                );
                assert_eq!(
                    message.as_str(),
                    message.trim(),
                    "value for {key} in {tag}.json has surrounding whitespace"
                );
            }
        }
    }

    #[test]
    fn speeds_keep_the_digits_that_matter() {
        const MIB: u64 = 1024 * 1024;
        for (speed_in, said) in [
            (0, "0 B/s"),
            (740, "740 B/s"),
            (118 * MIB + 300_000, "120 MiB/s"),
            (12 * MIB + 300_000, "12 MiB/s"),
            (3 * MIB + 460_000, "3.4 MiB/s"),
            (1010 * MIB, "1 GiB/s"),
        ] {
            assert_eq!(speed(speed_in), said);
        }
    }

    #[test]
    fn throw_action_and_exit_hint_are_localized() {
        let en = catalog(EN_CATALOG);
        let es = catalog(ES_CATALOG);
        assert_eq!(en["ops.throw_to_trash"], "Throw to Trash");
        assert_eq!(es["ops.throw_to_trash"], "Lanzar a la papelera");
        assert_eq!(en["throw.title"], "Throw to Trash");
        assert_eq!(es["throw.title"], "Lanzar a la papelera");
        assert_eq!(en["throw.exit"], "Exit");
        assert_eq!(es["throw.exit"], "Salir");
        assert_eq!(en["throw.exit_hint"], "Press Esc to exit");
        assert_eq!(es["throw.exit_hint"], "Pulsa Esc para salir");
    }

    #[test]
    fn every_chrome_key_exists_in_every_catalog() {
        // The shell, sidebar, toolbar, breadcrumbs, tabs and status bar must never
        // render a raw key: this is the list they ask for.
        const CHROME_KEYS: &[&str] = &[
            "a11y.progress_running",
            "app.name",
            "app.settings",
            "app.shortcuts",
            "common.cancel",
            "common.close",
            "common.retry",
            "nav.back",
            "nav.forward",
            "nav.path.edit",
            "nav.reload",
            "nav.sidebar.devices",
            "nav.sidebar.favorites",
            "nav.sidebar.home",
            "nav.sidebar.network",
            "nav.network.inactive",
            "nav.sidebar.title",
            "nav.sidebar.toggle",
            "nav.sidebar.trash",
            "nav.up",
            "ops.copy",
            "ops.progress.cancel",
            "ops.progress.waiting",
            "panes.split",
            "preview.close",
            "preview.title",
            "search.clear",
            "search.open",
            "search.placeholder",
            "tabs.close",
            "tabs.copied",
            "tabs.detach",
            "tabs.window_failed",
            "tabs.dock_down",
            "tabs.dock_right",
            "tabs.docked",
            "tabs.drag.copy_hint",
            "tabs.drag.move_hint",
            "tabs.move_left",
            "tabs.move_right",
            "tabs.moved",
            "tabs.new",
            "tabs.next",
            "tabs.previous",
            "tasks.empty",
            "tasks.open",
            "tasks.title",
            "view.column.modified",
            "view.column.name",
            "view.column.size",
            "view.empty",
            "view.mode.details",
            "view.mode.icons",
            "view.mode.list",
            "view.mode.menu",
        ];
        for locale in SUPPORTED_LOCALES {
            for key in CHROME_KEYS {
                let text = _rust_i18n_translate(locale.tag(), key);
                assert_ne!(text, *key, "{key} is missing from {}.json", locale.tag());
                assert!(
                    !text.trim().is_empty(),
                    "{key} is blank in {}",
                    locale.tag()
                );
            }
        }
    }

    #[test]
    fn catalogs_are_compiled_into_the_binary() {
        assert_eq!(_rust_i18n_translate("en", "app.name"), "Cajonera");
        assert_eq!(_rust_i18n_translate("en", "common.cancel"), "Cancel");
        assert_eq!(_rust_i18n_translate("es", "common.cancel"), "Cancelar");
        assert_eq!(_rust_i18n_translate("pt-BR", "common.cancel"), "Cancelar");
        assert_eq!(_rust_i18n_translate("it", "common.cancel"), "Annulla");
        assert_eq!(_rust_i18n_translate("zh-CN", "app.settings"), "设置");
        assert_eq!(_rust_i18n_translate("zh-TW", "app.settings"), "設定");
    }

    #[test]
    fn locale_tags_round_trip() {
        for locale in SUPPORTED_LOCALES {
            assert_eq!(Locale::from_tag(locale.tag()), Some(locale));
        }
        assert_eq!(Locale::from_tag("es-ES"), Some(Locale::Es));
        assert_eq!(Locale::from_tag("en_US"), Some(Locale::En));
        assert_eq!(Locale::from_tag("fr_CA.UTF-8"), Some(Locale::Fr));
        assert_eq!(Locale::from_tag("pt-PT"), Some(Locale::PtBr));
        assert_eq!(Locale::from_tag("zh"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("zh-Hans-HK"), Some(Locale::ZhCn));
        assert_eq!(Locale::from_tag("zh_TW.UTF-8"), Some(Locale::ZhTw));
        assert_eq!(Locale::from_tag("zh-HK"), Some(Locale::ZhTw));
        assert_eq!(Locale::from_tag("zh-Hant"), Some(Locale::ZhTw));
        assert_eq!(Locale::from_tag("it_CH"), Some(Locale::It));
        assert_eq!(Locale::from_tag("nl"), None);
        assert_eq!(Locale::default(), DEFAULT_LOCALE);
    }

    #[test]
    fn every_locale_can_be_saved_in_the_configuration() {
        use cajonera_core::config::Language;
        let tags: Vec<&str> = Language::ALL.iter().map(|l| l.name()).collect();
        assert_eq!(tags, SUPPORTED_LOCALES.map(Locale::tag));
    }

    #[test]
    fn plural_categories_follow_each_language() {
        for locale in SUPPORTED_LOCALES {
            assert_eq!(plural_category(locale, 1), "one");
            assert_eq!(plural_category(locale, 2), "other");
        }
        assert_eq!(plural_category(Locale::En, 0), "other");
        assert_eq!(plural_category(Locale::Es, 0), "other");
        assert_eq!(plural_category(Locale::It, 0), "other");
        assert_eq!(plural_category(Locale::Fr, 0), "one");
        assert_eq!(plural_category(Locale::PtBr, 0), "one");
        assert_eq!(plural_key("view.status.items", 1), "view.status.items.one");
        assert_eq!(
            plural_key("view.status.items", 5),
            "view.status.items.other"
        );
    }
}
