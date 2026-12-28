//! Internationalization: catalog loading, locale negotiation and translation helpers.
//!
//! The catalogs live at the repository root in `locales/` and are compiled into the
//! binary by `rust-i18n` (see `docs/i18n.md`). English is the source language and the
//! fallback; Spanish ships in v1.
//!
//! - [`init`] picks the initial locale: `CAJONERA_LANG` > the configured setting >
//!   the system locale > English.
//! - [`set_language`] switches the language at runtime, without a restart.
//! - [`t`] translates a key; [`t_args`] also fills `{{placeholders}}`.
//! - [`plural`] resolves the CLDR `one`/`other` variant of a plural message.

use std::fmt::Write as _;

rust_i18n::i18n!("../../locales", fallback = "en");

/// Every locale shipped in v1, in menu order (the catalog tests iterate it; a
/// language menu will consume it once one exists).
#[cfg(test)]
pub const SUPPORTED_LOCALES: [Locale; 2] = [Locale::En, Locale::Es];

/// The source language and the last-resort fallback.
pub const DEFAULT_LOCALE: Locale = Locale::En;

/// Developer override for the active language (wins over the config file).
pub const LANGUAGE_ENV: &str = "CAJONERA_LANG";

/// A language shipped in v1. Tags are BCP 47; region variants are out of scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Locale {
    /// English, the source language.
    #[default]
    En,
    /// Spanish.
    Es,
}

impl Locale {
    /// The BCP 47 tag used by the catalogs (`en`, `es`).
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }

    /// Parse a tag (`es`, `es-ES`, `es_ES`) to a shipped locale.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let language = tag
            .split(['-', '_'])
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match language.as_str() {
            "en" => Some(Self::En),
            "es" => Some(Self::Es),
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

/// Resolve the startup locale from the setting (`"system"`, `"en"`, `"es"` or unset).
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
}

/// The active language.
pub fn current() -> Locale {
    Locale::from_tag(&rust_i18n::locale()).unwrap_or(DEFAULT_LOCALE)
}

/// Translate a key in the active locale (English fallback, then the key itself).
pub fn t(key: &str) -> String {
    _rust_i18n_translate(&rust_i18n::locale(), key).into_owned()
}

/// Translate a key and replace `{{name}}` placeholders with the given values.
///
/// Values are inserted verbatim; paths are quoted by the message itself.
pub fn t_args(key: &str, args: &[(&str, String)]) -> String {
    let mut text = t(key);
    for (name, value) in args {
        let mut placeholder = String::new();
        let _ = write!(placeholder, "{{{{{name}}}}}");
        text = text.replace(&placeholder, value);
    }
    text
}

/// The CLDR plural category for English and Spanish: `one` for exactly 1, else `other`.
pub const fn plural_category(count: u64) -> &'static str {
    if count == 1 { "one" } else { "other" }
}

/// The catalog key for a plural message, e.g. `view.status.items` + 2 -> `...items.other`.
pub fn plural_key(key: &str, count: u64) -> String {
    format!("{key}.{}", plural_category(count))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    const EN_CATALOG: &str = include_str!("../../../locales/en.json");
    const ES_CATALOG: &str = include_str!("../../../locales/es.json");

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
    fn catalogs_have_key_and_placeholder_parity() {
        let en = catalog(EN_CATALOG);
        let es = catalog(ES_CATALOG);
        let en_keys: BTreeSet<&String> = en.keys().collect();
        let es_keys: BTreeSet<&String> = es.keys().collect();
        assert_eq!(
            en_keys, es_keys,
            "en.json and es.json must contain the same keys"
        );
        assert_eq!(
            en.len(),
            842,
            "the catalogs include KDE Connect, throw, folder size, drag count, group-by-kind, search category, clean, duplicates, bookmark, custom sidebar, sidebar customization, tags, recents, conflict option, multi-pane layout, command bar, photos and columns views, color theme, window opacity, drawer, updates, undo history and journal recovery keys"
        );

        for (key, english) in &en {
            let spanish = &es[key];
            assert_eq!(
                placeholders(english),
                placeholders(spanish),
                "placeholder mismatch for {key}"
            );
            for (catalog, message) in [("en", english), ("es", spanish)] {
                assert!(
                    !message.trim().is_empty(),
                    "empty value for {key} in {catalog}.json"
                );
                assert_eq!(
                    message.as_str(),
                    message.trim(),
                    "value for {key} in {catalog}.json has surrounding whitespace"
                );
            }
            if let Some(base) = key.strip_suffix(".one") {
                assert!(
                    en.contains_key(&format!("{base}.other")),
                    "missing .other for {key}"
                );
            }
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
    fn every_chrome_key_exists_in_both_catalogs() {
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
    }

    #[test]
    fn locale_tags_round_trip() {
        for locale in SUPPORTED_LOCALES {
            assert_eq!(Locale::from_tag(locale.tag()), Some(locale));
        }
        assert_eq!(Locale::from_tag("es-ES"), Some(Locale::Es));
        assert_eq!(Locale::from_tag("en_US"), Some(Locale::En));
        assert_eq!(Locale::from_tag("fr"), None);
        assert_eq!(Locale::default(), DEFAULT_LOCALE);
    }

    #[test]
    fn plural_categories_follow_cldr_en_es() {
        assert_eq!(plural_category(1), "one");
        assert_eq!(plural_category(0), "other");
        assert_eq!(plural_category(2), "other");
        assert_eq!(plural_key("view.status.items", 1), "view.status.items.one");
        assert_eq!(
            plural_key("view.status.items", 5),
            "view.status.items.other"
        );
    }
}
