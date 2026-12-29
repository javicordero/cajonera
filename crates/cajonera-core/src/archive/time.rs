//! ZIP timestamps: DOS dates carry the local time of whoever wrote them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::{Timestamp, civil, tz::TimeZone};
use zip::extra_fields::ExtraField;

/// When a ZIP entry was modified, from its UTC field or else its local DOS date.
pub(super) fn zip_modified<R: std::io::Read>(
    entry: &zip::read::ZipFile<'_, R>,
) -> Option<SystemTime> {
    let utc = entry.extra_data_fields().find_map(|field| match field {
        ExtraField::ExtendedTimestamp(times) => times.mod_time(),
        _ => None,
    });
    if let Some(secs) = utc {
        return UNIX_EPOCH.checked_add(Duration::from_secs(u64::from(secs)));
    }
    from_dos(entry.last_modified()?)
}

fn from_dos(dt: zip::DateTime) -> Option<SystemTime> {
    let local = civil::DateTime::new(
        i16::try_from(dt.year()).ok()?,
        i8::try_from(dt.month()).ok()?,
        i8::try_from(dt.day()).ok()?,
        i8::try_from(dt.hour()).ok()?,
        i8::try_from(dt.minute()).ok()?,
        i8::try_from(dt.second()).ok()?.min(59),
        0,
    )
    .ok()?;
    let zoned = local.to_zoned_datetime(TimeZone::system()).ok()?;
    SystemTime::try_from(zoned.timestamp()).ok()
}

/// The DOS date of `time`; `None` outside the years ZIP can store.
pub(super) fn to_dos(time: SystemTime) -> Option<zip::DateTime> {
    let local = Timestamp::try_from(time)
        .ok()?
        .to_zoned_datetime(TimeZone::system())
        .datetime();
    zip::DateTime::from_date_and_time(
        u16::try_from(local.year()).ok()?,
        u8::try_from(local.month()).ok()?,
        u8::try_from(local.day()).ok()?,
        u8::try_from(local.hour()).ok()?,
        u8::try_from(local.minute()).ok()?,
        u8::try_from(local.second()).ok()?,
    )
    .ok()
}
