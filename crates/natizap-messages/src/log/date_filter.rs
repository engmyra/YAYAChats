//! A chat's date filter: only messages sent in a chosen span of
//! days are read and shown, so a long chat opens on the part the
//! user asked for instead of its whole newest window.
//!
//! The quick filters are kept as a rule, never as the dates they
//! meant when chosen: "Today" chosen on Monday still means today
//! on Tuesday, computed again every time the chat is read. Only a
//! custom from/to span is fixed dates. The rule is kept per chat
//! in the chat settings file until the user resets it.

use chrono::{Datelike as _, Local, NaiveDate, TimeZone as _};

/// Which days of a chat show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateFilter {
    /// The current local day, rolling: tomorrow it means tomorrow.
    Today,
    /// The local day before today, rolling with it.
    Yesterday,
    /// Today and the six days before it.
    Last7,
    /// Today and the twenty-nine days before it.
    Last30,
    /// The current local month, rolling into the next one.
    ThisMonth,
    /// Fixed days, both ends included.
    Custom { from: NaiveDate, to: NaiveDate },
}

impl DateFilter {
    /// The quick filters, in the order their buttons stand.
    pub(crate) const QUICK: [Self; 5] = [
        Self::Today,
        Self::Yesterday,
        Self::Last7,
        Self::Last30,
        Self::ThisMonth,
    ];

    /// How the filter chip and its button name it.
    pub(crate) fn label(self) -> String {
        match self {
            Self::Today => "Today".to_owned(),
            Self::Yesterday => "Yesterday".to_owned(),
            Self::Last7 => "Last 7 days".to_owned(),
            Self::Last30 => "Last 30 days".to_owned(),
            Self::ThisMonth => "This month".to_owned(),
            Self::Custom { from, to } => {
                format!("{} to {}", from.format("%d %b %Y"), to.format("%d %b %Y"))
            }
        }
    }

    /// The days it covers on `today`, both ends included.
    fn days(self, today: NaiveDate) -> (NaiveDate, NaiveDate) {
        let back = |days: i64| today - chrono::Duration::days(days);
        match self {
            Self::Today => (today, today),
            Self::Yesterday => (back(1), back(1)),
            Self::Last7 => (back(6), today),
            Self::Last30 => (back(29), today),
            Self::ThisMonth => (
                NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today),
                today,
            ),
            Self::Custom { from, to } => {
                if from <= to {
                    (from, to)
                } else {
                    (to, from)
                }
            }
        }
    }

    /// The Unix-second span `[from, until)` it covers right now,
    /// in local days. Computed at every read, which is what makes
    /// the quick filters roll over midnight instead of sticking
    /// to the day they were chosen on.
    pub(crate) fn range(self) -> Option<(i64, i64)> {
        let today = Local::now().date_naive();
        let (from, to) = self.days(today);
        Some((midnight(from)?, midnight(to + chrono::Duration::days(1))?))
    }

    /// Whether a message sent at `sent_at` stands inside it now.
    pub(crate) fn holds(self, sent_at: i64) -> bool {
        self.range()
            .is_some_and(|(from, until)| sent_at >= from && sent_at < until)
    }

    /// How it is kept in the settings file.
    pub(crate) fn key(self) -> String {
        match self {
            Self::Today => "today".to_owned(),
            Self::Yesterday => "yesterday".to_owned(),
            Self::Last7 => "last7".to_owned(),
            Self::Last30 => "last30".to_owned(),
            Self::ThisMonth => "month".to_owned(),
            Self::Custom { from, to } => format!("custom:{from}:{to}"),
        }
    }

    /// The filter a kept `key` names, if it still reads as one.
    pub(crate) fn parse(key: &str) -> Option<Self> {
        Some(match key.trim() {
            "today" => Self::Today,
            "yesterday" => Self::Yesterday,
            "last7" => Self::Last7,
            "last30" => Self::Last30,
            "month" => Self::ThisMonth,
            custom => {
                let (from, to) = custom.strip_prefix("custom:")?.split_once(':')?;
                Self::Custom {
                    from: from.parse().ok()?,
                    to: to.parse().ok()?,
                }
            }
        })
    }
}

/// Local midnight at the start of `date`, as a Unix timestamp.
fn midnight(date: NaiveDate) -> Option<i64> {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|at| at.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn quick_filters_roll_with_today() {
        // Chosen Monday, read Tuesday: Today means Tuesday, and
        // Yesterday the Monday it was chosen on, never stuck.
        let monday = date(2026, 12, 14);
        let tuesday = date(2026, 12, 15);
        assert_eq!(DateFilter::Today.days(monday), (monday, monday));
        assert_eq!(DateFilter::Today.days(tuesday), (tuesday, tuesday));
        assert_eq!(DateFilter::Yesterday.days(tuesday), (monday, monday));
        assert_eq!(
            DateFilter::Last7.days(tuesday),
            (date(2026, 12, 9), tuesday)
        );
        assert_eq!(
            DateFilter::ThisMonth.days(date(2027, 1, 3)),
            (date(2027, 1, 1), date(2027, 1, 3))
        );
    }

    #[test]
    fn custom_span_is_fixed_and_reads_back() {
        let custom = DateFilter::Custom {
            from: date(2026, 11, 2),
            to: date(2026, 11, 20),
        };
        assert_eq!(
            custom.days(date(2026, 12, 19)),
            (date(2026, 11, 2), date(2026, 11, 20))
        );
        for filter in DateFilter::QUICK.into_iter().chain([custom]) {
            assert_eq!(DateFilter::parse(&filter.key()), Some(filter));
        }
        assert_eq!(DateFilter::parse("whenever"), None);
    }
}
