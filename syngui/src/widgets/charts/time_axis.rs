const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const STEPS: [i64; 22] = [
    1,
    2,
    5,
    10,
    15,
    30,
    MINUTE,
    2 * MINUTE,
    5 * MINUTE,
    10 * MINUTE,
    15 * MINUTE,
    30 * MINUTE,
    HOUR,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
    12 * HOUR,
    DAY,
    2 * DAY,
    7 * DAY,
    14 * DAY,
    30 * DAY,
];

/// Шаг делений оси времени, при котором их не больше `count`.
pub fn time_step(min: f64, max: f64, count: usize) -> i64 {
    let wanted = (max - min) / count.max(1) as f64;
    STEPS
        .into_iter()
        .find(|step| *step as f64 >= wanted)
        .unwrap_or_else(|| ((wanted / DAY as f64).ceil() as i64).max(1) * DAY)
}

/// Деления оси времени (секунды Unix), выровненные по местным часам.
pub fn time_ticks(min: f64, max: f64, count: usize, utc_offset: i32) -> Vec<f64> {
    if !(max > min) {
        return vec![min];
    }
    let step = time_step(min, max, count) as f64;
    let offset = f64::from(utc_offset);
    let first = ((min + offset) / step).ceil();
    let last = ((max + offset) / step).floor();
    (first as i64..=last as i64)
        .map(|n| n as f64 * step - offset)
        .collect()
}

struct Civil {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
}

fn civil(unix: f64, utc_offset: i32) -> Civil {
    let local = unix.round() as i64 + i64::from(utc_offset);
    let days = local.div_euclid(DAY);
    let time = local.rem_euclid(DAY);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    Civil {
        year: year_of_era + era * 400 + i64::from(month <= 2),
        month,
        day: day_of_year - (153 * shifted_month + 2) / 5 + 1,
        hour: time / HOUR,
        minute: time % HOUR / MINUTE,
        second: time % MINUTE,
    }
}

/// Подпись деления: время, а в полночь и на длинных шкалах — дата.
pub fn time_tick_label(unix: f64, step: i64, utc_offset: i32) -> String {
    let c = civil(unix, utc_offset);
    if step >= DAY || (c.hour, c.minute, c.second) == (0, 0, 0) {
        format!("{:02}.{:02}", c.day, c.month)
    } else if step >= MINUTE {
        format!("{:02}:{:02}", c.hour, c.minute)
    } else {
        format!("{:02}:{:02}:{:02}", c.hour, c.minute, c.second)
    }
}

/// Полная подпись момента для подсказки.
pub fn time_full_label(unix: f64, utc_offset: i32) -> String {
    let c = civil(unix, utc_offset);
    format!(
        "{:02}.{:02}.{} {:02}:{:02}:{:02}",
        c.day, c.month, c.year, c.hour, c.minute, c.second
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIVE_HOURS: i32 = 5 * 3600;

    #[test]
    fn ticks_follow_the_local_clock() {
        let start = 1_766_000_000.0;
        let ticks = time_ticks(start, start + 86_400.0, 8, FIVE_HOURS);
        assert_eq!(ticks.len(), 8);
        for tick in &ticks {
            assert_eq!((*tick as i64 + i64::from(FIVE_HOURS)) % (3 * HOUR), 0);
        }
    }

    #[test]
    fn labels_show_date_at_midnight() {
        assert_eq!(time_full_label(0.0, 0), "01.01.1970 00:00:00");
        assert_eq!(time_full_label(951_782_399.0, 0), "28.02.2000 23:59:59");
        assert_eq!(time_full_label(951_782_400.0, 0), "29.02.2000 00:00:00");
        let midnight = 1_766_016_000.0 - f64::from(FIVE_HOURS);
        assert_eq!(time_tick_label(midnight, HOUR, FIVE_HOURS), "18.12");
        assert_eq!(
            time_tick_label(midnight + 5400.0, 1800, FIVE_HOURS),
            "01:30"
        );
        assert_eq!(time_tick_label(midnight + 5.0, 5, FIVE_HOURS), "00:00:05");
    }
}
