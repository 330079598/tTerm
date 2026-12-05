//! The SFTP bandwidth limit field's unit handling, from
//! `src/components/SettingsDialog/BandwidthLimitInput.tsx`.
//!
//! The stored value is always KiB/s; the unit only changes how the field
//! reads and how its text parses back.

use super::limits::MAX_BANDWIDTH_LIMIT_KIB;
use crate::js::trim_js;

/// The unit a bandwidth limit is typed and shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandwidthUnit {
    /// Kibibytes per second, the unit the config file stores.
    Kb,
    /// Mebibytes per second, 1024 KiB/s.
    Mb,
}

/// The unit a stored limit reads best in: whole MB/s when it is one.
pub fn preferred_unit(kib: u32) -> BandwidthUnit {
    if kib > 0 && kib.is_multiple_of(1024) {
        BandwidthUnit::Mb
    } else {
        BandwidthUnit::Kb
    }
}

/// Formats the stored `kib` in `unit` for the field's text box.
///
/// A megabyte value keeps two decimals of the rounded rate, so 100 KiB/s
/// reads as `0.1` and a whole megabyte reads as `1`, without a trailing `.00`.
pub fn format_limit(kib: u32, unit: BandwidthUnit) -> String {
    match unit {
        BandwidthUnit::Kb => kib.to_string(),
        BandwidthUnit::Mb => {
            let megabytes = ((f64::from(kib) / 1024.0) * 100.0).round() / 100.0;
            megabytes.to_string()
        }
    }
}

/// Parses the typed `text` in `unit` to KiB/s, or `None` when it is not a
/// finite number.
///
/// A negative rate becomes 0 and one above the supported maximum becomes
/// [`MAX_BANDWIDTH_LIMIT_KIB`]; 0 itself is unlimited.
pub fn parse_limit(text: &str, unit: BandwidthUnit) -> Option<u32> {
    let trimmed = trim_js(text);
    if trimmed.is_empty() {
        return None;
    }
    let value: f64 = trimmed.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let kib = match unit {
        BandwidthUnit::Kb => value,
        BandwidthUnit::Mb => value * 1024.0,
    };
    let rounded = kib.round();
    if rounded <= 0.0 {
        return Some(0);
    }
    if rounded >= f64::from(MAX_BANDWIDTH_LIMIT_KIB) {
        return Some(MAX_BANDWIDTH_LIMIT_KIB);
    }
    Some(rounded as u32)
}

#[cfg(test)]
mod tests {
    use super::{BandwidthUnit, format_limit, parse_limit, preferred_unit};
    use crate::config::limits::MAX_BANDWIDTH_LIMIT_KIB;

    #[test]
    fn a_whole_megabyte_limit_reads_in_megabytes() {
        assert_eq!(preferred_unit(0), BandwidthUnit::Kb);
        assert_eq!(preferred_unit(512), BandwidthUnit::Kb);
        assert_eq!(preferred_unit(1023), BandwidthUnit::Kb);
        assert_eq!(preferred_unit(1536), BandwidthUnit::Kb);
        assert_eq!(preferred_unit(1024), BandwidthUnit::Mb);
        assert_eq!(preferred_unit(2048), BandwidthUnit::Mb);
    }

    #[test]
    fn kilobytes_format_as_the_stored_number() {
        assert_eq!(format_limit(0, BandwidthUnit::Kb), "0");
        assert_eq!(format_limit(512, BandwidthUnit::Kb), "512");
        assert_eq!(
            format_limit(MAX_BANDWIDTH_LIMIT_KIB, BandwidthUnit::Kb),
            "10485760"
        );
    }

    #[test]
    fn megabytes_format_with_at_most_two_decimals() {
        assert_eq!(format_limit(0, BandwidthUnit::Mb), "0");
        assert_eq!(format_limit(1024, BandwidthUnit::Mb), "1");
        assert_eq!(format_limit(2048, BandwidthUnit::Mb), "2");
        assert_eq!(format_limit(1536, BandwidthUnit::Mb), "1.5");
        assert_eq!(format_limit(100, BandwidthUnit::Mb), "0.1");
        assert_eq!(format_limit(3174, BandwidthUnit::Mb), "3.1");
        assert_eq!(format_limit(1_048_576, BandwidthUnit::Mb), "1024");
        assert_eq!(
            format_limit(MAX_BANDWIDTH_LIMIT_KIB, BandwidthUnit::Mb),
            "10240"
        );
    }

    #[test]
    fn kilobytes_parse_back_to_the_stored_number() {
        assert_eq!(parse_limit("0", BandwidthUnit::Kb), Some(0));
        assert_eq!(parse_limit("512", BandwidthUnit::Kb), Some(512));
        assert_eq!(parse_limit(" 1024 ", BandwidthUnit::Kb), Some(1024));
        assert_eq!(parse_limit("16.4", BandwidthUnit::Kb), Some(16));
        assert_eq!(parse_limit("16.5", BandwidthUnit::Kb), Some(17));
        assert_eq!(
            parse_limit(&MAX_BANDWIDTH_LIMIT_KIB.to_string(), BandwidthUnit::Kb),
            Some(MAX_BANDWIDTH_LIMIT_KIB)
        );
    }

    #[test]
    fn megabytes_parse_back_to_kibibytes() {
        assert_eq!(parse_limit("0", BandwidthUnit::Mb), Some(0));
        assert_eq!(parse_limit("1", BandwidthUnit::Mb), Some(1024));
        assert_eq!(parse_limit("1.5", BandwidthUnit::Mb), Some(1536));
        assert_eq!(parse_limit("0.1", BandwidthUnit::Mb), Some(102));
        assert_eq!(
            parse_limit(&format_limit(2048, BandwidthUnit::Mb), BandwidthUnit::Mb),
            Some(2048)
        );
    }

    #[test]
    fn a_negative_or_overlarge_rate_is_clamped() {
        assert_eq!(parse_limit("-5", BandwidthUnit::Kb), Some(0));
        assert_eq!(parse_limit("-0.001", BandwidthUnit::Mb), Some(0));
        assert_eq!(
            parse_limit("999999999999", BandwidthUnit::Kb),
            Some(MAX_BANDWIDTH_LIMIT_KIB)
        );
        assert_eq!(
            parse_limit("99999999", BandwidthUnit::Mb),
            Some(MAX_BANDWIDTH_LIMIT_KIB)
        );
        assert_eq!(
            parse_limit("1e30", BandwidthUnit::Mb),
            Some(MAX_BANDWIDTH_LIMIT_KIB)
        );
    }

    #[test]
    fn text_that_is_not_a_finite_number_does_not_parse() {
        for text in ["", "   ", "abc", "12abc", "NaN", "Infinity", "-Infinity"] {
            assert_eq!(parse_limit(text, BandwidthUnit::Kb), None, "{text:?}");
            assert_eq!(parse_limit(text, BandwidthUnit::Mb), None, "{text:?}");
        }
    }
}
