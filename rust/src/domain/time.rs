use chrono::{DateTime, Duration, Utc};
use chrono_tz::America::Sao_Paulo;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Product-facing labels for the three São Paulo calendar-day buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DayBucket {
    Today,
    Yesterday,
    #[serde(rename = "2 Days Ago")]
    TwoDaysAgo,
}

impl DayBucket {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::TwoDaysAgo => "2 Days Ago",
        }
    }
}

impl fmt::Display for DayBucket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Return the immutable São Paulo calendar day used for persistence.
///
/// The stored value is deliberately independent of when an article is read:
/// re-bucketing an old article can change its rolling-window membership, but
/// must never change the day on which it was originally published.
#[must_use]
pub fn published_day_sp(utc: DateTime<Utc>) -> String {
    utc.with_timezone(&Sao_Paulo)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

/// Return up to `days` São Paulo calendar days, newest first.
#[must_use]
pub fn window_days_sp(now_utc: DateTime<Utc>, days: u8) -> Vec<String> {
    let today = now_utc.with_timezone(&Sao_Paulo).date_naive();
    (0..days)
        .map(|offset| {
            (today - Duration::days(i64::from(offset)))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect()
}

/// Resolve an article into the rolling three-calendar-day São Paulo window.
///
/// Future-dated articles are treated as `Today`, matching the existing
/// ingestion behaviour and avoiding silent loss of clock-skewed feed entries.
#[must_use]
pub fn resolve_day_bucket(utc: DateTime<Utc>, now_utc: DateTime<Utc>) -> Option<DayBucket> {
    let published_day = utc.with_timezone(&Sao_Paulo).date_naive();
    let current_day = now_utc.with_timezone(&Sao_Paulo).date_naive();
    match current_day.signed_duration_since(published_day).num_days() {
        i64::MIN..=0 => Some(DayBucket::Today),
        1 => Some(DayBucket::Yesterday),
        2 => Some(DayBucket::TwoDaysAgo),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn utc(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .expect("test timestamp must be valid RFC 3339")
            .with_timezone(&Utc)
    }

    #[test]
    fn published_day_uses_sao_paulo_not_utc_date() {
        // 2026-12-13 23:59 in São Paulo is already 2026-12-14 in UTC.
        let before_sp_midnight = utc("2026-12-14T02:59:00Z");
        let after_sp_midnight = utc("2026-12-14T03:01:00Z");

        assert_eq!(published_day_sp(before_sp_midnight), "2026-12-13");
        assert_eq!(published_day_sp(after_sp_midnight), "2026-12-14");
    }

    #[test]
    fn bucket_changes_at_sao_paulo_midnight() {
        let before_sp_midnight = utc("2026-12-14T02:59:00Z"); // Dec 13, 23:59 -03
        let after_sp_midnight = utc("2026-12-14T03:01:00Z"); // Dec 14, 00:01 -03
        let now = after_sp_midnight;

        assert_eq!(
            resolve_day_bucket(before_sp_midnight, now),
            Some(DayBucket::Yesterday)
        );
        assert_eq!(
            resolve_day_bucket(after_sp_midnight, now),
            Some(DayBucket::Today)
        );
    }

    #[test]
    fn naive_timestamp_is_explicitly_interpreted_as_utc() {
        let naive = NaiveDate::from_ymd_opt(2026, 12, 14)
            .expect("valid test date")
            .and_hms_opt(2, 59, 0)
            .expect("valid test time");
        let utc = naive.and_utc();

        assert_eq!(published_day_sp(utc), "2026-12-13");
        assert_eq!(
            resolve_day_bucket(utc, self::utc("2026-12-14T03:01:00Z")),
            Some(DayBucket::Yesterday)
        );
    }

    #[test]
    fn window_is_newest_first_and_contains_calendar_days() {
        let now = utc("2026-12-14T03:01:00Z"); // Dec 14, 00:01 -03

        assert_eq!(
            window_days_sp(now, 3),
            vec!["2026-12-14", "2026-12-13", "2026-12-12"]
        );
        assert_eq!(window_days_sp(now, 1), vec!["2026-12-14"]);
        assert!(window_days_sp(now, 0).is_empty());
    }

    #[test]
    fn two_day_cutoff_uses_sao_paulo_calendar_boundaries() {
        let now = utc("2026-12-14T03:01:00Z"); // Dec 14, 00:01 -03
        let start_of_two_days_ago = utc("2026-12-12T03:00:00Z"); // Dec 12, 00:00 -03
        let just_before_window = utc("2026-12-12T02:59:59Z"); // Dec 11, 23:59:59 -03

        assert_eq!(
            resolve_day_bucket(start_of_two_days_ago, now),
            Some(DayBucket::TwoDaysAgo)
        );
        assert_eq!(resolve_day_bucket(just_before_window, now), None);
    }

    #[test]
    fn future_feed_timestamps_remain_in_today() {
        let now = utc("2026-12-14T12:00:00Z");
        let future = utc("2026-12-15T12:00:00Z");

        assert_eq!(resolve_day_bucket(future, now), Some(DayBucket::Today));
    }
}
