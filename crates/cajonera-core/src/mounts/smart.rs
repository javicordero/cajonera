//! Disk SMART health and temperature types, normalization, and threshold logic.
//!
//! Kept platform-independent so normalization and threshold tests run on every OS.
//! On Linux, [`super::udisks2`] populates [`DiskHealth`] asynchronously from
//! `org.freedesktop.UDisks2.Drive`, `org.freedesktop.UDisks2.Drive.Ata`, and
//! `org.freedesktop.UDisks2.NVMe.Controller`.

/// Temperature (in °C) at or above which a drive is flagged as warning (amber).
pub const TEMP_WARNING_C: i32 = 55;

/// Temperature (in °C) at or above which a drive is flagged as failing/critical (red).
pub const TEMP_CRITICAL_C: i32 = 70;

/// Overall SMART health level for a physical disk.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum SmartStatus {
    /// No problems detected and temperature is within normal range.
    #[default]
    Ok,
    /// Elevated temperature, failing attributes, or bad sectors reported.
    Warning,
    /// SMART reports the drive is failing or critical temperature reached.
    Failing,
}

/// Optional SMART health and temperature reading for the disk backing a volume.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DiskHealth {
    /// Hardware model string (e.g. `"Samsung SSD 980 PRO 1TB"`).
    pub model: Option<String>,
    /// Current drive temperature in degrees Celsius (normalized from Kelvin).
    pub temperature_c: Option<i32>,
    /// Cumulative power-on hours, when reported.
    pub power_on_hours: Option<u64>,
    /// Evaluated health status, or `None` when the drive has no SMART reading.
    pub status: Option<SmartStatus>,
}

/// Raw properties read from `org.freedesktop.UDisks2.Drive.Ata`.
#[derive(Clone, Debug, Default)]
pub struct RawAtaSmart {
    pub smart_enabled: bool,
    /// Unix time of the last SMART read (`0` when never read).
    pub smart_updated: u64,
    pub smart_failing: bool,
    /// Temperature in Kelvin (`0.0` when unavailable).
    pub temperature_k: Option<f64>,
    /// Power-on time in seconds (`0` when unavailable).
    pub power_on_seconds: Option<u64>,
    pub num_attributes_failing: i32,
    pub num_bad_sectors: i64,
}

/// Raw properties read from `org.freedesktop.UDisks2.NVMe.Controller`.
#[derive(Clone, Debug, Default)]
pub struct RawNvmeSmart {
    /// Unix time of the last SMART read (`0` when never read).
    pub smart_updated: u64,
    /// Temperature in Kelvin (`0` when unavailable).
    pub temperature_k: Option<u16>,
    /// Cumulative power-on hours (`0` when unavailable).
    pub power_on_hours: Option<u64>,
    /// Active NVMe critical warning flags (non-empty means warning/failing).
    pub critical_warnings: Vec<String>,
}

/// Convert a Kelvin temperature reading from udisks2 to rounded degrees Celsius.
///
/// Returns `None` for zero, negative, non-finite, or physically implausible readings.
pub fn kelvin_to_celsius(kelvin: f64) -> Option<i32> {
    if !kelvin.is_finite() || kelvin <= 0.0 {
        return None;
    }
    let celsius = kelvin - 273.15;
    if !(-40.0..=150.0).contains(&celsius) {
        return None;
    }
    Some(celsius.round() as i32)
}

/// Convert power-on seconds from udisks2 ATA SMART to whole hours.
///
/// Returns `None` when the reported value is `0` (unavailable).
pub fn power_on_seconds_to_hours(seconds: u64) -> Option<u64> {
    (seconds > 0).then_some(seconds / 3600)
}

/// Evaluate overall [`SmartStatus`] from normalized SMART signals and temperature.
pub fn evaluate_status(
    smart_failing: bool,
    num_attributes_failing: i32,
    num_bad_sectors: i64,
    nvme_critical_warning: bool,
    temperature_c: Option<i32>,
) -> SmartStatus {
    if smart_failing || nvme_critical_warning || temperature_c.is_some_and(|t| t >= TEMP_CRITICAL_C)
    {
        return SmartStatus::Failing;
    }
    if num_attributes_failing > 0
        || num_bad_sectors > 0
        || temperature_c.is_some_and(|t| t >= TEMP_WARNING_C)
    {
        return SmartStatus::Warning;
    }
    SmartStatus::Ok
}

/// Assemble a [`DiskHealth`] summary from raw udisks2 Drive/ATA/NVMe properties.
///
/// A drive whose SMART data is disabled or was never read keeps its model but gets
/// no status: its default property values must not be shown as a healthy disk.
///
/// Returns `None` when the drive exposes neither a model name nor any SMART metrics
/// (for example simple USB flash drives or virtual block devices).
pub fn build_health(
    model: Option<&str>,
    ata: Option<&RawAtaSmart>,
    nvme: Option<&RawNvmeSmart>,
) -> Option<DiskHealth> {
    let model = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let (temperature_c, power_on_hours, status) =
        if let Some(ata) = ata.filter(|ata| ata.smart_enabled && ata.smart_updated > 0) {
            let temp = ata.temperature_k.and_then(kelvin_to_celsius);
            let hours = ata.power_on_seconds.and_then(power_on_seconds_to_hours);
            let status = evaluate_status(
                ata.smart_failing,
                ata.num_attributes_failing,
                ata.num_bad_sectors,
                false,
                temp,
            );
            (temp, hours, Some(status))
        } else if let Some(nvme) = nvme.filter(|nvme| nvme.smart_updated > 0) {
            let temp = nvme
                .temperature_k
                .filter(|&k| k > 0)
                .and_then(|k| kelvin_to_celsius(f64::from(k)));
            let hours = nvme.power_on_hours.filter(|&h| h > 0);
            let has_warning = nvme.critical_warnings.iter().any(|w| !w.trim().is_empty());
            let status = evaluate_status(false, 0, 0, has_warning, temp);
            (temp, hours, Some(status))
        } else {
            (None, None, None)
        };

    if model.is_none() && status.is_none() {
        return None;
    }

    Some(DiskHealth {
        model,
        temperature_c,
        power_on_hours,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_conversion_normalizes_and_rejects_invalid_values() {
        assert_eq!(kelvin_to_celsius(0.0), None);
        assert_eq!(kelvin_to_celsius(-10.0), None);
        assert_eq!(kelvin_to_celsius(f64::NAN), None);
        assert_eq!(kelvin_to_celsius(f64::INFINITY), None);
        assert_eq!(kelvin_to_celsius(273.15), Some(0));
        assert_eq!(kelvin_to_celsius(315.15), Some(42));
        assert_eq!(kelvin_to_celsius(315.7), Some(43));
        // Implausible temperatures are dropped.
        assert_eq!(kelvin_to_celsius(100.0), None);
        assert_eq!(kelvin_to_celsius(500.0), None);
    }

    #[test]
    fn power_on_seconds_conversion() {
        assert_eq!(power_on_seconds_to_hours(0), None);
        assert_eq!(power_on_seconds_to_hours(3599), Some(0));
        assert_eq!(power_on_seconds_to_hours(3600), Some(1));
        assert_eq!(power_on_seconds_to_hours(3_600_000), Some(1000));
    }

    #[test]
    fn status_thresholds_follow_temperature_and_smart_flags() {
        assert_eq!(evaluate_status(false, 0, 0, false, None), SmartStatus::Ok);
        assert_eq!(
            evaluate_status(false, 0, 0, false, Some(TEMP_WARNING_C - 1)),
            SmartStatus::Ok
        );
        assert_eq!(
            evaluate_status(false, 0, 0, false, Some(TEMP_WARNING_C)),
            SmartStatus::Warning
        );
        assert_eq!(
            evaluate_status(false, 0, 0, false, Some(TEMP_CRITICAL_C - 1)),
            SmartStatus::Warning
        );
        assert_eq!(
            evaluate_status(false, 0, 0, false, Some(TEMP_CRITICAL_C)),
            SmartStatus::Failing
        );
        assert_eq!(
            evaluate_status(false, 1, 0, false, Some(35)),
            SmartStatus::Warning
        );
        assert_eq!(
            evaluate_status(false, 0, 4, false, Some(35)),
            SmartStatus::Warning
        );
        assert_eq!(
            evaluate_status(true, 0, 0, false, Some(35)),
            SmartStatus::Failing
        );
        assert_eq!(
            evaluate_status(false, 0, 0, true, Some(35)),
            SmartStatus::Failing
        );
    }

    #[test]
    fn build_health_ata_and_nvme_and_empty_drive() {
        // Simple USB or virtual disk without model or SMART yields None.
        assert_eq!(build_health(None, None, None), None);
        assert_eq!(build_health(Some("   "), None, None), None);

        // Drive with model only (no SMART) keeps the model without claiming a status.
        let model_only = build_health(Some("  Kingston DataTraveler  "), None, None).unwrap();
        assert_eq!(model_only.model.as_deref(), Some("Kingston DataTraveler"));
        assert_eq!(model_only.temperature_c, None);
        assert_eq!(model_only.power_on_hours, None);
        assert_eq!(model_only.status, None);

        // SMART disabled or never read: the default values say nothing.
        for (smart_enabled, smart_updated) in [(false, 1), (true, 0)] {
            let unread = RawAtaSmart {
                smart_enabled,
                smart_updated,
                ..RawAtaSmart::default()
            };
            let h = build_health(Some("USB bridge"), Some(&unread), None).unwrap();
            assert_eq!(h.status, None);
            assert_eq!(build_health(None, Some(&unread), None), None);
        }
        let unread = RawNvmeSmart::default();
        let h = build_health(Some("NVMe"), None, Some(&unread)).unwrap();
        assert_eq!(h.status, None);

        // Healthy ATA drive.
        let ata = RawAtaSmart {
            smart_enabled: true,
            smart_updated: 1,
            smart_failing: false,
            temperature_k: Some(313.15), // 40 C
            power_on_seconds: Some(7200 * 100),
            num_attributes_failing: 0,
            num_bad_sectors: 0,
        };
        let h = build_health(Some("WDC WD20EZAZ"), Some(&ata), None).unwrap();
        assert_eq!(h.temperature_c, Some(40));
        assert_eq!(h.power_on_hours, Some(200));
        assert_eq!(h.status, Some(SmartStatus::Ok));

        // Hot NVMe drive with critical warning.
        let nvme = RawNvmeSmart {
            smart_updated: 1,
            temperature_k: Some(333), // ~60 C
            power_on_hours: Some(1500),
            critical_warnings: vec!["temperature".to_owned()],
        };
        let h = build_health(Some("Samsung SSD 980 PRO"), None, Some(&nvme)).unwrap();
        assert_eq!(h.temperature_c, Some(60));
        assert_eq!(h.power_on_hours, Some(1500));
        assert_eq!(h.status, Some(SmartStatus::Failing));

        // Warm NVMe without critical warning -> Warning.
        let warm_nvme = RawNvmeSmart {
            smart_updated: 1,
            temperature_k: Some(330), // ~57 C
            power_on_hours: Some(0),
            critical_warnings: Vec::new(),
        };
        let h = build_health(Some("Crucial P5"), None, Some(&warm_nvme)).unwrap();
        assert_eq!(h.temperature_c, Some(57));
        assert_eq!(h.power_on_hours, None);
        assert_eq!(h.status, Some(SmartStatus::Warning));
    }
}
