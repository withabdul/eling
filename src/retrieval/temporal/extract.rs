use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};

use super::vocab::{
    days_in_month, is_month_preposition, naive_to_utc, parse_day_number, parse_month_word,
    parse_small_quantity, parse_weekday_word, parse_year,
};
use super::{TemporalIntent, TemporalWindow};

pub(super) fn extract_iso_dates(lower: &str, intent: &mut TemporalIntent) {
    for tok in lower.split(|c: char| !c.is_ascii_digit() && c != '-') {
        if tok.len() == 10 && tok.as_bytes()[4] == b'-' && tok.as_bytes()[7] == b'-' {
            if let Ok(nd) = NaiveDate::parse_from_str(tok, "%Y-%m-%d") {
                if let Some(dt) = naive_to_utc(nd) {
                    intent.windows.push(TemporalWindow {
                        start: dt - Duration::days(1),
                        end: dt + Duration::days(2),
                        half_width_days: 4.0,
                        month_hint: Some(nd.month()),
                        is_range_filter: false,
                    });
                }
            }
        }
    }
}

pub(super) fn extract_month_windows(
    words: &[String],
    ref_dt: Option<DateTime<Utc>>,
    intent: &mut TemporalIntent,
) {
    let anchor = ref_dt.unwrap_or_else(Utc::now);
    let ref_year = anchor.year();
    let ref_month = anchor.month();

    for (idx, word) in words.iter().enumerate() {
        let Some(month) = parse_month_word(word) else {
            continue;
        };
        if word == "may" {
            let prev_is_temporal = idx > 0 && is_month_preposition(&words[idx - 1]);
            let next_is_day_or_year = words
                .get(idx + 1)
                .is_some_and(|w| parse_day_number(w).is_some() || parse_year(w).is_some());
            if !prev_is_temporal && !next_is_day_or_year {
                continue;
            }
        }

        let explicit_day = words.get(idx + 1).and_then(|w| parse_day_number(w));
        let explicit_year = words
            .get(idx + 1)
            .and_then(|w| parse_year(w))
            .or_else(|| words.get(idx + 2).and_then(|w| parse_year(w)));

        let year = match explicit_year {
            Some(y) => y,
            None => {
                if month > ref_month {
                    ref_year - 1
                } else {
                    ref_year
                }
            }
        };

        if let Some(day) = explicit_day {
            if let Some(nd) = NaiveDate::from_ymd_opt(year, month, day) {
                if let Some(dt) = naive_to_utc(nd) {
                    intent.windows.push(TemporalWindow {
                        start: dt - Duration::days(1),
                        end: dt + Duration::days(2),
                        half_width_days: 4.0,
                        month_hint: Some(month),
                        is_range_filter: false,
                    });
                    continue;
                }
            }
        }

        if let (Some(start_nd), Some(end_nd)) = (
            NaiveDate::from_ymd_opt(year, month, 1),
            NaiveDate::from_ymd_opt(year, month, days_in_month(year, month)),
        ) {
            if let (Some(start_dt), Some(end_dt)) = (naive_to_utc(start_nd), naive_to_utc(end_nd)) {
                intent.windows.push(TemporalWindow {
                    start: start_dt,
                    end: end_dt + Duration::hours(23) + Duration::minutes(59),
                    half_width_days: 12.0,
                    month_hint: Some(month),
                    is_range_filter: true,
                });
            }
        }
    }
}

pub(super) fn extract_relative_windows(
    lower: &str,
    words: &[String],
    ref_dt: Option<DateTime<Utc>>,
    intent: &mut TemporalIntent,
) {
    let Some(now_dt) = ref_dt else {
        return;
    };

    let (matched_id_weeks_ago, matched_id_months_ago) =
        extract_indonesian_ago_windows(words, now_dt, intent);

    if lower.contains("day before yesterday") || lower.contains("kemarin lusa") {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(3),
            end: now_dt - Duration::days(1),
            half_width_days: 2.5,
            month_hint: None,
            is_range_filter: false,
        });
    } else if lower.contains("yesterday") || lower.contains("kemarin") {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(2),
            end: now_dt,
            half_width_days: 2.5,
            month_hint: None,
            is_range_filter: false,
        });
    }

    if lower.contains("last weekend") || lower.contains("past weekend") {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(9),
            end: now_dt - Duration::days(1),
            half_width_days: 4.0,
            month_hint: None,
            is_range_filter: false,
        });
    }

    if lower.contains("last week")
        || lower.contains("past week")
        || lower.contains("a week ago")
        || lower.contains("one week ago")
        || (!matched_id_weeks_ago && lower.contains("minggu lalu"))
    {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(11),
            end: now_dt - Duration::days(3),
            half_width_days: 5.0,
            month_hint: None,
            is_range_filter: false,
        });
    } else if lower.contains("this week") || lower.contains("minggu ini") {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(7),
            end: now_dt,
            half_width_days: 4.0,
            month_hint: None,
            is_range_filter: true,
        });
    }

    if lower.contains("during the past month")
        || lower.contains("in the past month")
        || lower.contains("over the past month")
        || lower.contains("in the last month")
        || lower.contains("over the last month")
    {
        intent.windows.push(TemporalWindow {
            start: now_dt - Duration::days(35),
            end: now_dt + Duration::days(1),
            half_width_days: 12.0,
            month_hint: None,
            is_range_filter: true,
        });
    } else if lower.contains("last month")
        || lower.contains("past month")
        || lower.contains("a month ago")
        || lower.contains("one month ago")
        || (!matched_id_months_ago && lower.contains("bulan lalu"))
    {
        let (prev_y, prev_m) = if now_dt.month() == 1 {
            (now_dt.year() - 1, 12)
        } else {
            (now_dt.year(), now_dt.month() - 1)
        };
        if let (Some(s), Some(e)) = (
            NaiveDate::from_ymd_opt(prev_y, prev_m, 1).and_then(naive_to_utc),
            NaiveDate::from_ymd_opt(prev_y, prev_m, days_in_month(prev_y, prev_m))
                .and_then(naive_to_utc),
        ) {
            intent.windows.push(TemporalWindow {
                start: s,
                end: e + Duration::hours(23),
                half_width_days: 12.0,
                month_hint: Some(prev_m),
                is_range_filter: false,
            });
        }
    } else if lower.contains("this month") || lower.contains("bulan ini") {
        if let Some(s) =
            NaiveDate::from_ymd_opt(now_dt.year(), now_dt.month(), 1).and_then(naive_to_utc)
        {
            intent.windows.push(TemporalWindow {
                start: s,
                end: now_dt,
                half_width_days: 10.0,
                month_hint: Some(now_dt.month()),
                is_range_filter: true,
            });
        }
    }

    for idx in 0..words.len() {
        if (words[idx] == "past" || words[idx] == "last") && idx + 2 < words.len() {
            if let Some(n) = parse_small_quantity(&words[idx + 1]) {
                let unit = words[idx + 2].as_str();
                let span_days = match unit {
                    "day" | "days" => Some(n + 2),
                    "week" | "weeks" => Some(n * 7 + 4),
                    "month" | "months" => Some(n * 31 + 7),
                    "year" | "years" => Some(n * 366 + 14),
                    _ => None,
                };
                if let Some(days) = span_days {
                    intent.windows.push(TemporalWindow {
                        start: now_dt - Duration::days(days),
                        end: now_dt + Duration::days(1),
                        half_width_days: ((days as f64) * 0.25).clamp(4.0, 20.0),
                        month_hint: None,
                        is_range_filter: true,
                    });
                }
            }
        }
        if words[idx] == "last" && idx + 1 < words.len() {
            if let Some(target_wd) = parse_weekday_word(&words[idx + 1]) {
                let mut delta = (now_dt.weekday().num_days_from_monday() as i64)
                    - (target_wd.num_days_from_monday() as i64);
                if delta <= 0 {
                    delta += 7;
                }
                let center = now_dt - Duration::days(delta);
                intent.windows.push(TemporalWindow {
                    start: center - Duration::days(2),
                    end: center + Duration::days(2),
                    half_width_days: 3.5,
                    month_hint: None,
                    is_range_filter: false,
                });
            }
        }
    }

    for idx in 0..words.len() {
        if words[idx] != "ago" || idx < 2 {
            continue;
        }
        let unit = words[idx - 1].as_str();
        let qty = parse_small_quantity(&words[idx - 2]).or_else(|| {
            if idx >= 3 && words[idx - 2] == "of" {
                parse_small_quantity(&words[idx - 3])
            } else {
                None
            }
        });
        let Some(n) = qty else {
            continue;
        };
        let (center_days, pad_days, half_w) = match unit {
            "day" | "days" => (n, (n / 3).max(2), 3.5),
            "week" | "weeks" => (n * 7, 5, 6.0),
            "month" | "months" => (n * 30, 12, 14.0),
            "year" | "years" => (n * 365, 45, 45.0),
            _ => continue,
        };
        let center = now_dt - Duration::days(center_days);
        intent.windows.push(TemporalWindow {
            start: center - Duration::days(pad_days),
            end: center + Duration::days(pad_days),
            half_width_days: half_w,
            month_hint: None,
            is_range_filter: false,
        });
    }
}

fn extract_indonesian_ago_windows(
    words: &[String],
    now_dt: DateTime<Utc>,
    intent: &mut TemporalIntent,
) -> (bool, bool) {
    let mut matched_weeks = false;
    let mut matched_months = false;
    for idx in 0..words.len() {
        if words[idx] != "lalu" {
            continue;
        }
        let unit_idx = if idx >= 1 && words[idx - 1] == "yang" {
            if idx < 3 {
                continue;
            }
            idx - 2
        } else if idx >= 2 {
            idx - 1
        } else {
            continue;
        };
        let qty_idx = unit_idx - 1;
        let Some(n) = parse_small_quantity(&words[qty_idx]) else {
            continue;
        };
        let (center_days, pad_days, half_w) = match words[unit_idx].as_str() {
            "hari" => (n, (n / 3).max(2), 3.5),
            "minggu" => {
                matched_weeks = true;
                (n * 7, 5, 6.0)
            }
            "bulan" => {
                matched_months = true;
                (n * 30, 12, 14.0)
            }
            "tahun" => (n * 365, 45, 45.0),
            _ => continue,
        };
        let center = now_dt - Duration::days(center_days);
        intent.windows.push(TemporalWindow {
            start: center - Duration::days(pad_days),
            end: center + Duration::days(pad_days),
            half_width_days: half_w,
            month_hint: None,
            is_range_filter: false,
        });
    }
    (matched_weeks, matched_months)
}

pub(super) fn extract_weekdays(words: &[String], intent: &mut TemporalIntent) {
    for (idx, word) in words.iter().enumerate() {
        let wd = parse_weekday_word(word).or_else(|| {
            if word == "minggu" && idx > 0 && words[idx - 1] == "hari" {
                Some(Weekday::Sun)
            } else {
                None
            }
        });
        if let Some(wd) = wd {
            if !intent.target_weekdays.contains(&wd) {
                intent.target_weekdays.push(wd);
            }
        }
    }
}
