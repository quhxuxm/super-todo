//! Calendar helpers. Due/risk dates travel as `YYYY-MM-DDTHH:MM` local strings
//! (legacy `YYYY-MM-DD` is normalized on read), so we parse just the calendar
//! part for arithmetic and read "today" from the browser's local clock (which
//! follows the user's system timezone).

use super_todo_core::{date_part, PICKER_DEFAULT_TIME};

use crate::i18n::{is_en, tf, tr};

const WEEKDAYS: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
const WEEKDAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Calendar date such as `12月15日` or `Dec 15`.
fn month_day(month: i64, day: i64) -> String {
    if is_en() {
        format!("{} {day}", MONTHS_EN[(month - 1).clamp(0, 11) as usize])
    } else {
        format!("{month}月{day}日")
    }
}

/// Month heading for the calendar picker, e.g. `2026年12月` or `December 2026`.
pub fn month_title(year: i64, month: i64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    if is_en() {
        format!("{} {year}", MONTHS[(month - 1).clamp(0, 11) as usize])
    } else {
        format!("{year}年{month}月")
    }
}

/// Calendar date with the year, e.g. `2026年12月15日` or `Dec 15, 2026`.
fn full_date(year: i64, month: i64, day: i64) -> String {
    if is_en() {
        format!("{}, {year}", month_day(month, day))
    } else {
        format!("{year}年{month}月{day}日")
    }
}

pub fn local_now_minute() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date(),
        now.get_hours(),
        now.get_minutes()
    )
}

/// Local calendar date for right now, in `YYYY-MM-DD`.
pub fn today_iso() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "{:04}-{:02}-{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date()
    )
}

/// Combine a calendar day with the default due/risk time (10:00).
pub fn day_with_default_time(day: &str) -> String {
    if day.trim().is_empty() {
        String::new()
    } else {
        format!("{}T{}", date_part(day), PICKER_DEFAULT_TIME)
    }
}

/// A friendly sidebar/header date such as `12月15日 · 周二`.
pub fn today_label() -> String {
    let today = today_iso();
    let (_, month, day) = parse_iso(&today).unwrap_or((2026, 1, 1));
    format!("{} · {}", month_day(month, day), weekday_label(&today))
}

pub fn add_days(iso: &str, delta: i64) -> String {
    let Some((year, month, day)) = parse_iso(iso) else {
        return iso.to_string();
    };
    let (year, month, day) = civil_from_days(days_from_civil(year, month, day) + delta);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Difference `a - b` in whole calendar days.
pub fn diff_days(a: &str, b: &str) -> i64 {
    match (parse_iso(a), parse_iso(b)) {
        (Some(a), Some(b)) => days_from_civil(a.0, a.1, a.2) - days_from_civil(b.0, b.1, b.2),
        _ => 0,
    }
}

/// Label for the group headers in "即将到来".
pub fn upcoming_group_label(due: &str, today: &str) -> String {
    let Some((year, month, day)) = parse_iso(due) else {
        return due.to_string();
    };
    let delta = diff_days(due, today);
    let weekday = weekday_label(due);
    let same_year = parse_iso(today).map(|t| t.0) == Some(year);
    let day_label = month_day(month, day);
    match delta {
        1 => with_time(
            tf(
                format!("明天 · {day_label}"),
                format!("Tomorrow · {day_label}"),
            ),
            due,
        ),
        2 => with_time(
            tf(
                format!("后天 · {day_label}"),
                format!("In 2 days · {day_label}"),
            ),
            due,
        ),
        3..=6 => with_time(format!("{weekday} · {day_label}"), due),
        _ if same_year => with_time(format!("{weekday} · {day_label}"), due),
        _ => with_time(format!("{} · {weekday}", full_date(year, month, day)), due),
    }
}

/// Returns the text and visual state (`normal`, `today`, `overdue`) for a due
/// date pill. Completed tasks always use the neutral style.
pub fn due_pill(due: &str, today: &str, completed: bool) -> (String, &'static str) {
    let Some((year, month, day)) = parse_iso(due) else {
        return (due.to_string(), "normal");
    };
    let same_year = parse_iso(today).map(|t| t.0) == Some(year);

    let day_label = month_day(month, day);
    if completed {
        let text = if same_year {
            day_label
        } else {
            full_date(year, month, day)
        };
        return (with_time(text, due), "normal");
    }

    match diff_days(due, today) {
        0 => (with_time(tr("今天", "Today").to_string(), due), "today"),
        delta if delta < 0 => (with_time(overdue_label(-delta), due), "overdue"),
        1 => (with_time(tr("明天", "Tomorrow").to_string(), due), "normal"),
        2 => (
            with_time(tr("后天", "In 2 days").to_string(), due),
            "normal",
        ),
        delta if (3..=6).contains(&delta) => (
            with_time(format!("{} · {day_label}", weekday_label(due)), due),
            "normal",
        ),
        _ if same_year => (with_time(day_label, due), "normal"),
        _ => (with_time(full_date(year, month, day), due), "normal"),
    }
}

/// "Overdue 3 days" / `逾期 3 天`.
fn overdue_label(days: i64) -> String {
    tf(format!("逾期 {days} 天"), format!("{days}d overdue"))
}

/// Short label for a risk threshold that has already been exceeded.
pub fn risk_pill(risk: &str, today: &str) -> String {
    let days = diff_days(today, risk);
    if days > 0 {
        with_time(
            tf(
                format!("风险 · 超期 {days} 天"),
                format!("At risk · {days}d over"),
            ),
            risk,
        )
    } else {
        with_time(tr("风险", "At risk").to_string(), risk)
    }
}

/// Main label and secondary hint for the prominent date field card.
pub fn date_field_summary(iso: &str, today: &str) -> (String, String) {
    let Some((year, month, day)) = parse_iso(iso) else {
        return (iso.to_string(), String::new());
    };
    let weekday = weekday_label(iso);
    let relative = match diff_days(iso, today) {
        0 => tr("今天", "Today").to_string(),
        1 => tr("明天", "Tomorrow").to_string(),
        2 => tr("后天", "In 2 days").to_string(),
        delta if delta < 0 => tf(
            format!("已逾期 {} 天", -delta),
            format!("{}d overdue", -delta),
        ),
        _ => String::new(),
    };
    let main = with_time(full_date(year, month, day), iso);
    let hint = if relative.is_empty() {
        format!("{weekday} · {}", tr("点击可修改", "Click to change"))
    } else {
        format!("{weekday} · {relative}")
    };
    (main, hint)
}

/// Compact due label for tight spaces such as graph nodes: keeps the urgent
/// words ("今天", "明天", "逾期 N 天") but drops weekday/long-year decoration.
pub fn short_due_pill(due: &str, today: &str, completed: bool) -> (String, &'static str) {
    let Some((year, month, day)) = parse_iso(due) else {
        return (due.to_string(), "normal");
    };
    let same_year = parse_iso(today).map(|t| t.0) == Some(year);
    let day_label = month_day(month, day);
    if completed {
        let text = if same_year {
            day_label
        } else {
            full_date(year, month, day)
        };
        return (with_time(text, due), "normal");
    }
    match diff_days(due, today) {
        0 => (with_time(tr("今天", "Today").to_string(), due), "today"),
        delta if delta < 0 => (with_time(overdue_label(-delta), due), "overdue"),
        1 => (with_time(tr("明天", "Tomorrow").to_string(), due), "normal"),
        2 => (
            with_time(tr("后天", "In 2 days").to_string(), due),
            "normal",
        ),
        _ if same_year => (with_time(day_label, due), "normal"),
        _ => (with_time(full_date(year, month, day), due), "normal"),
    }
}

/// Local timestamp such as `12月15日 09:32`, used for the last sync label.
pub fn format_sync_time(timestamp_ms: i64) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(timestamp_ms as f64));
    tf(
        format!(
            "{}月{}日 {:02}:{:02}",
            date.get_month() + 1,
            date.get_date(),
            date.get_hours(),
            date.get_minutes()
        ),
        format!(
            "{} {} {:02}:{:02}",
            MONTHS_EN[date.get_month().clamp(0, 11) as usize],
            date.get_date(),
            date.get_hours(),
            date.get_minutes()
        ),
    )
}

/// Compact local calendar date from a millisecond timestamp, e.g. `2026-12-15`.
pub fn format_date(timestamp_ms: i64) -> String {
    if timestamp_ms <= 0 {
        return "—".to_string();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(timestamp_ms as f64));
    format!(
        "{:04}-{:02}-{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date()
    )
}

/// Formats a completion timestamp (milliseconds since epoch) in local time.
pub fn format_completed(timestamp_ms: i64) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(timestamp_ms as f64));
    tf(
        format!(
            "完成于 {}月{}日 {:02}:{:02}",
            date.get_month() + 1,
            date.get_date(),
            date.get_hours(),
            date.get_minutes()
        ),
        format!(
            "Completed {} {} {:02}:{:02}",
            MONTHS_EN[date.get_month().clamp(0, 11) as usize],
            date.get_date(),
            date.get_hours(),
            date.get_minutes()
        ),
    )
}

pub fn parse_iso_date(iso: &str) -> Option<(i64, i64, i64)> {
    parse_iso(iso)
}

pub fn iso_from_parts(year: i64, month: i64, day: i64) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// Shifts a (year, month) pair by `delta` months, normalizing across years.
pub fn shift_month(year: i64, month: i64, delta: i64) -> (i64, i64) {
    let total = year * 12 + (month - 1) + delta;
    (total.div_euclid(12), total.rem_euclid(12) + 1)
}

/// All day cells for a month view, Monday first. Includes adjacent-month days
/// so the grid is complete, with only the weeks needed for that month.
pub fn month_calendar_days(year: i64, month: i64) -> Vec<(i64, i64, i64)> {
    let Some((y, m, _)) = parse_iso(&iso_from_parts(year, month, 1)) else {
        return Vec::new();
    };
    let first_days = days_from_civil(y, m, 1);
    let leading = (first_days + 3).rem_euclid(7); // Monday = 0 .. Sunday = 6
    let (next_year, next_month) = shift_month(y, m, 1);
    let days_in_month = days_from_civil(next_year, next_month, 1) - first_days;
    let needed = leading + days_in_month;
    let rows = (needed + 6) / 7;
    let start = first_days - leading;
    (0..rows * 7)
        .map(|offset| civil_from_days(start + offset))
        .collect()
}

/// Weekday short name in the current interface language.
pub fn weekday_label(iso: &str) -> &'static str {
    let Some((year, month, day)) = parse_iso(iso) else {
        return "";
    };
    let days = days_from_civil(year, month, day);
    let index = (days + 4).rem_euclid(7) as usize;
    if is_en() {
        WEEKDAYS_EN[index]
    } else {
        WEEKDAYS[index]
    }
}

/// The `HH:MM` part of a datetime value, omitted for midnight (the default
/// used when a legacy date-only value is migrated). Keeps compact labels quiet
/// for whole-day deadlines while still showing an explicit time when set.
pub fn time_of(value: &str) -> Option<&str> {
    let bytes = value.as_bytes();
    if bytes.len() < 16 || !matches!(bytes.get(10), Some(b'T' | b' ')) || bytes[13] != b':' {
        return None;
    }
    let time = value.get(11..16)?;
    if time == "00:00" {
        None
    } else {
        Some(time)
    }
}

/// Appends a non-midnight time to an already formatted date label.
pub fn with_time(label: String, value: &str) -> String {
    match time_of(value) {
        Some(time) => format!("{label} {time}"),
        None => label,
    }
}

fn parse_iso(iso: &str) -> Option<(i64, i64, i64)> {
    // Accept both `YYYY-MM-DD` and `YYYY-MM-DDTHH:MM` (or a space separator).
    let day_part = date_part(iso);
    let mut parts = day_part.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some((year, month, day))
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
/// Algorithm by Howard Hinnant, public domain.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month_prime = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * month_prime + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month_prime = (5 * doy + 2) / 153;
    let day = doy - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}
