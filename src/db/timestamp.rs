use super::DbError;
use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};

/// Format exactly like Python's UTCDateTime: fixed-width UTC ISO-8601
/// with an explicit `+00:00` offset and microsecond precision.
pub(crate) fn format_utc(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Micros, false)
}

/// Parse Python/SQLite timestamps without ever applying the host timezone.
pub(crate) fn parse_utc(value: &str) -> Result<DateTime<Utc>, DbError> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Ok(parsed.with_timezone(&Utc));
    }

    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(value, format) {
            return Ok(parsed.and_utc());
        }
    }

    Err(DbError::InvalidTimestamp {
        value: value.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_iso_and_naive_values_are_normalized_as_utc() {
        let aware =
            parse_utc("2026-12-14T02:59:00.123456+00:00").expect("Python ISO timestamp must parse");
        let naive = parse_utc("2026-12-14 02:59:00.123456")
            .expect("naive SQLite timestamp must parse as UTC");

        assert_eq!(aware, naive);
        assert_eq!(format_utc(aware), "2026-12-14T02:59:00.123456+00:00");
    }

    #[test]
    fn offset_values_are_converted_to_utc() {
        let value = parse_utc("2026-12-13T23:59:00-03:00").expect("offset timestamp");
        assert_eq!(format_utc(value), "2026-12-14T02:59:00.000000+00:00");
    }
}
