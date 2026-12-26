//! Local dates and times for display.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

/// 100-nanosecond steps from 1601 to 1970.
const EPOCH_OFFSET: i64 = 116_444_736_000_000_000;

const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local(SYSTEMTIME);

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

pub fn local(unix: i64) -> Local {
    let ticks = unix.saturating_mul(10_000_000).saturating_add(EPOCH_OFFSET).max(0) as u64;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            local = utc;
        }
    }
    Local(local)
}

/// The moment `days` after today's date at this minute of the day, by the
/// clock on the wall even where the hour changes in between.
pub fn at(now: i64, days: i64, minute: i64) -> i64 {
    // Noon is on the right date whatever the hour does.
    let Local(today) = local(now);
    let noon = now + (12 - i64::from(today.wHour)) * 3_600 + days * 86_400;
    let Local(mut wanted) = local(noon);
    (wanted.wHour, wanted.wMinute, wanted.wSecond, wanted.wMilliseconds) = ((minute / 60) as u16, (minute % 60) as u16, 0, 0);
    let (mut utc, mut file) = (SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        if TzSpecificLocalTimeToSystemTime(None, &wanted, &mut utc).is_err() || SystemTimeToFileTime(&utc, &mut file).is_err() {
            return now;
        }
    }
    let ticks = (i64::from(file.dwHighDateTime) << 32) | i64::from(file.dwLowDateTime);
    let time = (ticks - EPOCH_OFFSET) / 10_000_000;
    // Where the clock is put forward that hour does not exist, and Windows
    // answers with the one before; the next one is what was meant.
    if local(time).minute_of_day() < minute || !local(time).same_day(Local(wanted)) { time + 3_600 } else { time }
}

/// Days since 1970 of a date.
fn day_number(year: i32, month: u32, day: u32) -> i64 {
    // The year is taken to start in March, so the leap day comes last.
    let year = i64::from(year) - i64::from(month <= 2);
    let (era, month) = (year.div_euclid(400), (i64::from(month) + 9) % 12);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * month + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

pub fn days_in(year: i32, month: u32) -> u32 {
    let next = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    (day_number(next.0, next.1, 1) - day_number(year, month, 1)) as u32
}

/// 0 for Sunday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    (day_number(year, month, day) + 4).rem_euclid(7) as u32
}

/// The month of a moment, as years times twelve and months.
pub fn month_of(unix: i64) -> i32 {
    let (year, month, _) = local(unix).date();
    year * 12 + month as i32 - 1
}

pub fn month_name(month: u32) -> &'static str {
    MONTHS[(month.max(1) as usize - 1) % 12]
}

/// The moment a day starts here.
pub fn start_of(now: i64, year: i32, month: u32, day: u32) -> i64 {
    let (this_year, this_month, today) = local(now).date();
    at(now, day_number(year, month, day) - day_number(this_year, this_month, today), 0)
}

impl Local {
    pub fn date(self) -> (i32, u32, u32) {
        (self.0.wYear.into(), self.0.wMonth.into(), self.0.wDay.into())
    }

    pub fn minute_of_day(self) -> i64 {
        i64::from(self.0.wHour) * 60 + i64::from(self.0.wMinute)
    }

    /// The hour alone, as "3 PM".
    pub fn hour_text(self) -> String {
        let hour = self.0.wHour;
        format!("{} {}", (hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" })
    }

    pub fn same_day(self, other: Local) -> bool {
        (self.0.wYear, self.0.wMonth, self.0.wDay) == (other.0.wYear, other.0.wMonth, other.0.wDay)
    }

    pub fn time(self) -> String {
        let hour = self.0.wHour;
        let half = if hour < 12 { "AM" } else { "PM" };
        format!("{}:{:02} {half}", (hour + 11) % 12 + 1, self.0.wMinute)
    }

    pub fn day(self, today: Local) -> String {
        if self.same_day(today) {
            return "Today".into();
        }
        let weekday = DAYS[self.0.wDayOfWeek as usize % 7];
        let month = MONTHS[(self.0.wMonth.max(1) as usize - 1) % 12];
        let year = if self.0.wYear == today.0.wYear { String::new() } else { format!(" {}", self.0.wYear) };
        format!("{weekday}, {} {month}{year}", self.0.wDay)
    }

    /// Short form for the chat list.
    pub fn brief(self, today: Local) -> String {
        if self.same_day(today) {
            self.time()
        } else {
            let month = MONTHS[(self.0.wMonth.max(1) as usize - 1) % 12];
            format!("{} {}", self.0.wDay, &month[..3])
        }
    }
}

/// A length in minutes and seconds.
pub fn length(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_counted_right() {
        assert_eq!((day_number(1970, 1, 1), day_number(2000, 3, 1)), (0, 11_017));
        assert_eq!((days_in(2024, 2), days_in(2026, 2), days_in(2026, 12), days_in(1900, 2)), (29, 28, 31, 28));
        assert_eq!((weekday(2026, 12, 26), weekday(1970, 1, 1)), (6, 4));
    }

    #[test]
    fn a_chosen_time_is_read_back_the_same() {
        // A year of days, so every change of the hour is met.
        for day in 0..366 {
            for minute in [0, 9 * 60 + 5, 12 * 60, 23 * 60 + 55] {
                let now = 1_766_700_000;
                let found = local(at(now, day, minute));
                // One hour later only where that hour does not exist.
                let moved = found.minute_of_day() - minute;
                assert!(moved == 0 || moved == 60, "day {day} minute {minute}: {moved}");
                assert!(found.same_day(local(at(now, day, 12 * 60))), "day {day} minute {minute}");
            }
        }
    }
}
