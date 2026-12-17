//! 无外部依赖的 UTC 日期与毫秒级时间戳格式化辅助模块。

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UtcTimestamp {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millis: u16,
}

impl UtcTimestamp {
    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub fn from_system_time(time: SystemTime) -> Self {
        let dur = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        let total_secs = dur.as_secs() as i64;
        let millis = dur.subsec_millis() as u16;

        let days = total_secs.div_euclid(86_400);
        let secs_of_day = total_secs.rem_euclid(86_400);
        let hour = (secs_of_day / 3_600) as u8;
        let minute = ((secs_of_day % 3_600) / 60) as u8;
        let second = (secs_of_day % 60) as u8;

        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            millis,
        }
    }

    pub fn date_string(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn iso_string(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }
}

/// Howard Hinnant's civil-from-days algorithm (`1970-01-01` = day 0).
fn civil_from_days(days_since_epoch: i64) -> (i32, u8, u8) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn formats_epoch_and_known_date() {
        let epoch = UtcTimestamp::from_system_time(UNIX_EPOCH);
        assert_eq!(epoch.date_string(), "1970-01-01");
        assert_eq!(epoch.iso_string(), "1970-01-01T00:00:00.000Z");

        // 2026-12-15T09:20:05.123Z = 20802 days * 86400 + 33605s + 123ms
        // Verify exact civil conversion on 2024-02-29 (leap day: 19782 days)
        let leap =
            UtcTimestamp::from_system_time(UNIX_EPOCH + Duration::from_secs(19_782 * 86_400));
        assert_eq!(leap.date_string(), "2024-02-29");
    }
}
