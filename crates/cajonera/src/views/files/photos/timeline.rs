//! Dates along the Photos wall: which month (or day) each stretch of the listing belongs to.

use std::time::SystemTime;

use jiff::civil::Date;

use crate::i18n::{self, Locale};

/// Listings covering at most this many days are split by day, longer ones by month.
const DAILY_SPAN: i32 = 31;

/// The local date of a file time.
pub fn local_date(time: SystemTime) -> Option<Date> {
    let time = jiff::Timestamp::try_from(time).ok()?;
    Some(time.to_zoned_datetime(jiff::tz::TimeZone::system()).date())
}

/// Short name of a month (1 to 12).
pub fn month_abbreviation(month: i8, locale: Locale) -> String {
    i18n::t_in(locale, &format!("date.month_short.{month}"))
}

/// Short name of a month with its year: "Dec 2026".
pub fn month_badge(month: i8, year: i16, locale: Locale) -> String {
    i18n::t_args_in(
        locale,
        "photos.date.month_short",
        &[
            ("month", month_abbreviation(month, locale)),
            ("year", year.to_string()),
        ],
    )
}

/// Upper-cases the first letter: many languages write months in lower case, but these
/// names stand alone as titles.
fn capitalized(text: String) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => text,
    }
}

/// Consecutive pictures of one month or day.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stretch {
    /// First picture.
    pub start: usize,
    /// The day, or the first of the month; `None` for pictures without a date.
    pub date: Option<Date>,
}

/// The stretches of a listing sorted by date.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Timeline {
    stretches: Vec<Stretch>,
    daily: bool,
}

impl Timeline {
    /// Splits a listing by its pictures' `dates`. `None` unless the dates only go forwards or
    /// only backwards: sorted by name or size, a timeline would mean nothing.
    pub fn new(dates: &[Option<Date>]) -> Option<Self> {
        let known: Vec<Date> = dates.iter().copied().flatten().collect();
        let (first, last) = (*known.first()?, *known.last()?);
        if !known.is_sorted() && !known.iter().rev().is_sorted() {
            return None;
        }
        let days = first.until(last).map_or(i32::MAX, |span| span.get_days());
        let daily = days.abs() <= DAILY_SPAN;
        let mut stretches: Vec<Stretch> = Vec::new();
        for (start, date) in dates.iter().enumerate() {
            let date = date.map(|d| if daily { d } else { d.first_of_month() });
            if stretches.last().is_none_or(|s| s.date != date) {
                stretches.push(Stretch { start, date });
            }
        }
        Some(Self { stretches, daily })
    }

    /// The stretch picture `index` belongs to.
    pub fn at(&self, index: usize) -> Stretch {
        let after = self.stretches.partition_point(|s| s.start <= index);
        self.stretches[after.max(1) - 1]
    }

    /// Full name of a stretch: "December 2026", "24 December 2026".
    pub fn title(&self, stretch: Stretch, locale: Locale) -> String {
        let Some(date) = stretch.date else {
            return i18n::t_in(locale, "photos.no_date");
        };
        let pattern = if self.daily {
            "photos.date.day"
        } else {
            "photos.date.month"
        };
        capitalized(i18n::t_args_in(
            locale,
            pattern,
            &[
                ("day", date.day().to_string()),
                (
                    "month",
                    i18n::t_in(locale, &format!("date.month.{}", date.month())),
                ),
                ("year", date.year().to_string()),
            ],
        ))
    }

    /// Name of a stretch for tight spaces: "Dec 2026", "24 Dec".
    pub fn badge(&self, stretch: Stretch, locale: Locale) -> String {
        stretch.date.map_or_else(
            || "–".to_owned(),
            |date| {
                if self.daily {
                    i18n::t_args_in(
                        locale,
                        "photos.date.day_short",
                        &[
                            ("day", date.day().to_string()),
                            ("month", month_abbreviation(date.month(), locale)),
                        ],
                    )
                } else {
                    month_badge(date.month(), date.year(), locale)
                }
            },
        )
    }

    /// The months with pictures, by year, each with its first picture.
    pub fn years(&self) -> Vec<(i16, Vec<(i8, usize)>)> {
        let mut years: Vec<(i16, Vec<(i8, usize)>)> = Vec::new();
        for stretch in &self.stretches {
            let Some(date) = stretch.date else { continue };
            // Dates are in order, so a year or month already seen is the last one.
            if years.last().is_none_or(|(year, _)| *year != date.year()) {
                years.push((date.year(), Vec::new()));
            }
            if let Some((_, months)) = years.last_mut()
                && months
                    .last()
                    .is_none_or(|(month, _)| *month != date.month())
            {
                months.push((date.month(), stretch.start));
            }
        }
        years
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn long_listings_split_by_month() {
        let dates = [
            Some(date(2026, 12, 24)),
            Some(date(2026, 12, 2)),
            Some(date(2026, 10, 9)),
            Some(date(2025, 1, 5)),
            None,
        ];
        let timeline = Timeline::new(&dates).unwrap();
        let titles: Vec<String> = (0..5)
            .map(|i| timeline.title(timeline.at(i), Locale::Es))
            .collect();
        assert_eq!(
            titles,
            [
                "Diciembre de 2026",
                "Diciembre de 2026",
                "Octubre de 2026",
                "Enero de 2025",
                "Sin fecha"
            ]
        );
        assert_eq!(timeline.badge(timeline.at(2), Locale::En), "Oct 2026");
        assert_eq!(
            timeline.years(),
            [(2026, vec![(12, 0), (10, 2)]), (2025, vec![(1, 3)])]
        );
    }

    #[test]
    fn short_listings_split_by_day() {
        let dates = [date(2026, 11, 30), date(2026, 12, 1), date(2026, 12, 1)].map(Some);
        let timeline = Timeline::new(&dates).unwrap();
        assert_eq!(timeline.at(0).start, 0);
        assert_eq!(timeline.at(2).start, 1);
        assert_eq!(
            timeline.title(timeline.at(2), Locale::En),
            "1 December 2026"
        );
        assert_eq!(timeline.badge(timeline.at(2), Locale::Es), "1 Dic");
        let titles = i18n::SUPPORTED_LOCALES.map(|l| timeline.title(timeline.at(2), l));
        assert_eq!(
            titles,
            [
                "1 December 2026",
                "1 de diciembre de 2026",
                "1 décembre 2026",
                "1. Dezember 2026",
                "1 dicembre 2026",
                "1 de dezembro de 2026",
                "2026年12月1日",
                "2026年12月1日",
                "2026年12月1日",
                "2026년 12월 1일",
            ]
        );
    }

    #[test]
    fn unsorted_or_undated_listings_have_no_timeline() {
        let dates = [date(2026, 1, 1), date(2024, 1, 1), date(2025, 1, 1)].map(Some);
        assert_eq!(Timeline::new(&dates), None);
        assert_eq!(Timeline::new(&[None, None]), None);
        assert_eq!(Timeline::new(&[]), None);
    }
}
