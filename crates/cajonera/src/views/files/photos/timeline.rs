//! Dates along the Photos wall: which month (or day) each stretch of the listing belongs to.

use std::time::SystemTime;

use jiff::civil::Date;

use crate::i18n::Locale;

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_ES: [&str; 12] = [
    "Enero",
    "Febrero",
    "Marzo",
    "Abril",
    "Mayo",
    "Junio",
    "Julio",
    "Agosto",
    "Septiembre",
    "Octubre",
    "Noviembre",
    "Diciembre",
];

/// Listings covering at most this many days are split by day, longer ones by month.
const DAILY_SPAN: i32 = 31;

/// The local date of a file time.
pub fn local_date(time: SystemTime) -> Option<Date> {
    let time = jiff::Timestamp::try_from(time).ok()?;
    Some(time.to_zoned_datetime(jiff::tz::TimeZone::system()).date())
}

/// Name of a month (1 to 12).
fn month_name(month: i8, locale: Locale) -> &'static str {
    let names = match locale {
        Locale::En => &MONTHS_EN,
        Locale::Es => &MONTHS_ES,
    };
    names[(month.clamp(1, 12) - 1) as usize]
}

/// First three letters of a month's name.
pub fn month_abbreviation(month: i8, locale: Locale) -> &'static str {
    &month_name(month, locale)[..3]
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
            return match locale {
                Locale::En => "No date".to_owned(),
                Locale::Es => "Sin fecha".to_owned(),
            };
        };
        let (day, year) = (date.day(), date.year());
        let month = month_name(date.month(), locale);
        match (locale, self.daily) {
            (Locale::En, true) => format!("{day} {month} {year}"),
            (Locale::En, false) => format!("{month} {year}"),
            (Locale::Es, true) => format!("{day} de {} de {year}", month.to_lowercase()),
            (Locale::Es, false) => format!("{month} de {year}"),
        }
    }

    /// Name of a stretch for tight spaces: "Dec 2026", "24 Dec".
    pub fn badge(&self, stretch: Stretch, locale: Locale) -> String {
        stretch.date.map_or_else(
            || "–".to_owned(),
            |date| {
                let month = month_abbreviation(date.month(), locale);
                if self.daily {
                    format!("{} {month}", date.day())
                } else {
                    format!("{month} {}", date.year())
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
    }

    #[test]
    fn unsorted_or_undated_listings_have_no_timeline() {
        let dates = [date(2026, 1, 1), date(2024, 1, 1), date(2025, 1, 1)].map(Some);
        assert_eq!(Timeline::new(&dates), None);
        assert_eq!(Timeline::new(&[None, None]), None);
        assert_eq!(Timeline::new(&[]), None);
    }
}
