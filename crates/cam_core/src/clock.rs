//! The wall clock the app shows times against: the current time, the time zone and the 12/24-hour preference. The dev
//! harness freezes it (feature `test-support`), so screenshots don't change with the date, the machine's time zone or
//! its region settings.
use chrono::{DateTime, FixedOffset, Local, Utc};

#[cfg(feature = "test-support")]
static FROZEN: std::sync::OnceLock<DateTime<Utc>> = std::sync::OnceLock::new();

/// Stops the clock at `now` for the rest of the process and shows every time in UTC on a 24-hour clock. Calling it
/// again with the same time does nothing. Only the dev harness calls this (feature `test-support`).
#[cfg(feature = "test-support")]
pub fn freeze(now: DateTime<Utc>) {
    assert_eq!(*FROZEN.get_or_init(|| now), now, "the clock is already frozen at another time");
}

#[cfg(feature = "test-support")]
fn frozen_at() -> Option<DateTime<Utc>> {
    FROZEN.get().copied()
}

#[cfg(not(feature = "test-support"))]
fn frozen_at() -> Option<DateTime<Utc>> {
    None
}

/// True once [`freeze`] stopped the clock: times are shown in UTC on a 24-hour clock then.
pub fn is_frozen() -> bool {
    frozen_at().is_some()
}

/// The current time.
pub fn now() -> DateTime<Utc> {
    frozen_at().unwrap_or_else(Utc::now)
}

/// `date` in the user's time zone, or in UTC while the clock is frozen.
pub fn local(date: &DateTime<Utc>) -> DateTime<FixedOffset> {
    if is_frozen() { date.fixed_offset() } else { date.with_timezone(&Local).fixed_offset() }
}
