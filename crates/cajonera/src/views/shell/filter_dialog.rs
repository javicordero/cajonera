use super::*;
use crate::views::files::filter::{DateFilter, FilterAction, FilterSpec, SizeFilter};
use std::collections::BTreeMap;

type Presets = BTreeMap<String, FilterSpec>;

pub(super) fn title(mode: &str) -> String {
    match mode {
        "date" => t("filter_menu.date"),
        "size" => t("filter_menu.size"),
        "save" => t("filter_menu.save"),
        _ => t("filter_menu.load"),
    }
}

fn presets(s: &AppState) -> Option<(PathBuf, Presets)> {
    let path = s.paths.as_ref()?.config_dir().join("filters.json");
    let values = match std::fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Presets::new(),
        Err(_) => return None,
    };
    Some((path, values))
}

impl AppState {
    pub(crate) fn open_filter_dialog(&mut self, mode: &str, tx: &mut Tx) {
        let mode = match mode {
            "date" => "date",
            "size" => "size",
            "save" => "save",
            _ => "load",
        };
        let mut names = Vec::new();
        if matches!(mode, "save" | "load") {
            let Some((_, saved)) = presets(self) else {
                self.set_status(t("range.error"));
                return;
            };
            names = saved.into_keys().collect();
            if mode == "load" && names.is_empty() {
                self.set_status(t("range.none"));
                return;
            }
        }
        keys::open_name_dialog(self, NameKind::Filter(mode, names, false), tx);
    }
}

fn bounds<T: Ord>(
    input: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<(Option<T>, Option<T>)> {
    let (a, b) = input.split_once("..").unwrap_or((input, input));
    let end = |x: &str| {
        if x.trim().is_empty() {
            Some(None)
        } else {
            parse(x.trim()).map(Some)
        }
    };
    let pair = (end(a)?, end(b)?);
    if matches!(&pair, (None, None)) || matches!(&pair,(Some(lo),Some(hi)) if lo>hi) {
        return None;
    }
    Some(pair)
}

fn bytes(x: &str) -> Option<u64> {
    let x = x.to_ascii_lowercase();
    for (unit, factor) in [
        ("gib", 1 << 30),
        ("mib", 1 << 20),
        ("kib", 1 << 10),
        ("b", 1),
        ("", 1),
    ] {
        if let Some(n) = x.strip_suffix(unit) {
            return n.trim().parse::<u64>().ok()?.checked_mul(factor);
        }
    }
    None
}

fn custom(mode: &str, input: &str) -> Option<FilterAction> {
    if mode == "size" {
        let (min, max) = bounds(input, bytes)?;
        return Some(FilterAction::SetSize(Some(SizeFilter::Custom { min, max })));
    }
    let (start, end) = bounds(input, |s| s.parse::<jiff::civil::Date>().ok())?;
    let midnight = |d: jiff::civil::Date| {
        d.at(0, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .ok()
            .map(|z| z.timestamp().as_second())
    };
    let from = match start {
        Some(d) => Some(midnight(d)?),
        None => None,
    };
    let to = match end {
        Some(d) => Some(midnight(d.tomorrow().ok()?)? - 1),
        None => None,
    };
    Some(FilterAction::SetDate(Some(DateFilter::Custom { from, to })))
}

fn apply(s: &mut AppState, mode: &str, name: &str) -> Option<()> {
    match mode {
        "date" | "size" => s.change_filter(custom(mode, name)?),
        "load" => s.change_filter(FilterAction::Replace(presets(s)?.1.remove(name)?)),
        "save" | "delete" => {
            let (path, mut values) = presets(s)?;
            if mode == "delete" {
                values.remove(name)?;
            } else {
                let spec = s.files.get(&s.active_pane_id()?)?.filters();
                if name.is_empty() || name.chars().count() > 64 || spec.is_empty() {
                    return None;
                }
                values.insert(name.to_owned(), spec.clone());
            }
            cajonera_core::config::atomic_write(&path, &serde_json::to_vec_pretty(&values).ok()?)
                .ok()?;
        }
        _ => return None,
    }
    Some(())
}

pub(super) fn commit(s: &mut AppState, mode: &str, name: &str, tx: &mut Tx) {
    if apply(s, mode, name).is_none() {
        if let Some(NameDialog {
            kind: NameKind::Filter(_, _, error),
            ..
        }) = &mut s.shell.overlays.name_dialog
        {
            *error = true;
        }
        return;
    }
    s.shell.overlays.name_dialog = None;
    focus_file_view(s, tx);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inclusive_ranges() {
        assert_eq!(
            bounds("1 MiB .. 2 GiB", bytes),
            Some((Some(1 << 20), Some(2 << 30)))
        );
        assert_eq!(bounds("..0", bytes), Some((None, Some(0))));
        for invalid in ["..", "3..2", "18446744073709551615 GiB", "-4"] {
            assert!(custom("size", invalid).is_none())
        }
        assert!(custom("date", "2024-02-29").is_some());
        assert!(custom("date", "2025-02-29").is_none());
        assert!(custom("date", "2026-01-02..2026-01-01").is_none());
    }
}
