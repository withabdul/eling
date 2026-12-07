use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc, Weekday};

use crate::core::domain::parse_iso8601;

#[derive(Debug, Clone)]
pub struct TemporalWindow {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub half_width_days: f64,
    pub month_hint: Option<u32>,
    pub is_range_filter: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TemporalIntent {
    pub windows: Vec<TemporalWindow>,
    pub target_weekdays: Vec<Weekday>,
    pub prefer_recent: bool,
    pub prefer_earliest: bool,
}

impl TemporalIntent {
    pub fn has_signal(&self) -> bool {
        !self.windows.is_empty()
            || !self.target_weekdays.is_empty()
            || self.prefer_recent
            || self.prefer_earliest
    }

    pub fn has_explicit_window(&self) -> bool {
        !self.windows.is_empty()
    }

    pub fn has_range_filter(&self) -> bool {
        self.windows.iter().any(|w| w.is_range_filter)
    }
}

pub fn parse_temporal_intent(query: &str, as_of: Option<&str>) -> TemporalIntent {
    let lower = query.to_lowercase();
    let ref_dt = as_of.and_then(parse_iso8601);
    let mut intent = TemporalIntent::default();

    let words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();

    extract_iso_dates(&lower, &mut intent);
    extract_month_windows(&words, ref_dt, &mut intent);
    extract_relative_windows(&lower, &words, ref_dt, &mut intent);
    extract_weekdays(&words, &mut intent);

    let is_ordering = lower.contains("before or after")
        || lower.contains("came first")
        || lower.contains("happened first")
        || lower.contains("which first")
        || lower.contains("how many days between")
        || lower.contains("how long between")
        || lower.contains("chronological")
        || lower.contains("in what order");

    if !is_ordering
        && (lower.contains("currently")
            || lower.contains("right now")
            || lower.contains("latest")
            || lower.contains("most recent")
            || lower.contains("newest")
            || lower.contains("these days")
            || lower.contains("nowadays")
            || lower.contains("at the moment")
            || lower.contains("now?")
            || lower.contains("sekarang")
            || lower.contains("terbaru"))
    {
        intent.prefer_recent = true;
    }

    if lower.contains("first time")
        || lower.contains("originally")
        || lower.contains("initially")
        || lower.contains("earliest")
        || lower.contains("pertama kali")
    {
        intent.prefer_earliest = true;
    }

    intent
}

pub fn temporal_alignment_score(
    intent: &TemporalIntent,
    occurred_at: &str,
    as_of: Option<&str>,
    content: &str,
) -> f64 {
    if !intent.has_signal() {
        return 0.0;
    }
    let Some(evt_dt) = parse_iso8601(occurred_at) else {
        return 0.0;
    };

    let mut score = 0.0_f64;

    if !intent.windows.is_empty() {
        let mut best_window = 0.0_f64;
        for w in &intent.windows {
            let ws = if evt_dt >= w.start && evt_dt <= w.end {
                1.0
            } else {
                let dist_secs = if evt_dt < w.start {
                    (w.start - evt_dt).num_seconds()
                } else {
                    (evt_dt - w.end).num_seconds()
                };
                let dist_days = (dist_secs as f64) / 86_400.0;
                (-dist_days / w.half_width_days.max(2.0)).exp()
            };
            if ws > best_window {
                best_window = ws;
            }
            if ws < 0.5 {
                if let Some(month_num) = w.month_hint {
                    if let Some(mname) = month_full_name(month_num) {
                        if content.to_lowercase().contains(mname) {
                            best_window = best_window.max(0.45);
                        }
                    }
                }
            }
        }
        score = score.max(best_window);
    }

    if !intent.target_weekdays.is_empty() && intent.target_weekdays.contains(&evt_dt.weekday()) {
        score = if intent.windows.is_empty() {
            score.max(0.45)
        } else {
            (score + 0.15).min(1.0)
        };
    }

    if let Some(ref_dt) = as_of.and_then(parse_iso8601) {
        let age_days = (ref_dt - evt_dt).num_hours().max(0) as f64 / 24.0;
        if intent.prefer_recent {
            let recency = 1.0 / (1.0 + age_days / 30.0);
            score = score.max(recency * 0.35);
        } else if intent.prefer_earliest {
            let earliness = age_days / (age_days + 30.0);
            score = score.max(earliness * 0.30);
        }
    }

    score.clamp(0.0, 1.0)
}

fn extract_iso_dates(lower: &str, intent: &mut TemporalIntent) {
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

fn extract_month_windows(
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

fn extract_relative_windows(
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

fn extract_weekdays(words: &[String], intent: &mut TemporalIntent) {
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

fn parse_weekday_word(word: &str) -> Option<Weekday> {
    match word {
        "monday" | "senin" => Some(Weekday::Mon),
        "tuesday" | "selasa" => Some(Weekday::Tue),
        "wednesday" | "rabu" => Some(Weekday::Wed),
        "thursday" | "kamis" => Some(Weekday::Thu),
        "friday" | "jumat" => Some(Weekday::Fri),
        "saturday" | "sabtu" => Some(Weekday::Sat),
        "sunday" => Some(Weekday::Sun),
        _ => None,
    }
}

fn is_month_preposition(word: &str) -> bool {
    matches!(
        word,
        "in" | "during"
            | "of"
            | "from"
            | "since"
            | "before"
            | "after"
            | "on"
            | "last"
            | "this"
            | "next"
            | "until"
            | "by"
            | "early"
            | "mid"
            | "late"
    )
}

fn parse_month_word(word: &str) -> Option<u32> {
    match word {
        "january" | "jan" | "januari" => Some(1),
        "february" | "feb" | "februari" => Some(2),
        "march" | "mar" | "maret" => Some(3),
        "april" | "apr" => Some(4),
        "may" | "mei" => Some(5),
        "june" | "jun" | "juni" => Some(6),
        "july" | "jul" | "juli" => Some(7),
        "august" | "aug" | "agustus" | "agu" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" | "oktober" | "okt" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" | "desember" | "des" => Some(12),
        _ => None,
    }
}

fn month_full_name(month: u32) -> Option<&'static str> {
    match month {
        1 => Some("january"),
        2 => Some("february"),
        3 => Some("march"),
        4 => Some("april"),
        5 => Some("may"),
        6 => Some("june"),
        7 => Some("july"),
        8 => Some("august"),
        9 => Some("september"),
        10 => Some("october"),
        11 => Some("november"),
        12 => Some("december"),
        _ => None,
    }
}

fn parse_day_number(word: &str) -> Option<u32> {
    let digits = word
        .trim_end_matches("st")
        .trim_end_matches("nd")
        .trim_end_matches("rd")
        .trim_end_matches("th");
    let num: u32 = digits.parse().ok()?;
    if (1..=31).contains(&num) {
        Some(num)
    } else {
        None
    }
}

fn parse_year(word: &str) -> Option<i32> {
    if word.len() != 4 {
        return None;
    }
    let y: i32 = word.parse().ok()?;
    if (2015..=2035).contains(&y) {
        Some(y)
    } else {
        None
    }
}

fn parse_small_quantity(word: &str) -> Option<i64> {
    if let Ok(n) = word.parse::<i64>() {
        if (1..=365).contains(&n) {
            return Some(n);
        }
    }
    match word {
        "a" | "an" | "one" | "satu" => Some(1),
        "two" | "couple" | "dua" => Some(2),
        "three" | "few" | "tiga" | "beberapa" => Some(3),
        "four" | "several" | "empat" => Some(4),
        "five" | "lima" => Some(5),
        "six" | "enam" => Some(6),
        "seven" | "tujuh" => Some(7),
        "eight" | "delapan" => Some(8),
        "nine" | "sembilan" => Some(9),
        "ten" | "sepuluh" => Some(10),
        "eleven" | "sebelas" => Some(11),
        "twelve" | "duabelas" => Some(12),
        _ => None,
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next_first = NaiveDate::from_ymd_opt(next_y, next_m, 1);
    let this_first = NaiveDate::from_ymd_opt(year, month, 1);
    match (this_first, next_first) {
        (Some(a), Some(b)) => (b - a).num_days().clamp(28, 31) as u32,
        _ => 30,
    }
}

fn naive_to_utc(nd: NaiveDate) -> Option<DateTime<Utc>> {
    let dt = nd.and_hms_opt(0, 0, 0)?;
    Some(Utc.from_utc_datetime(&dt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_weeks_ago_against_as_of() {
        let intent = parse_temporal_intent(
            "What restaurant did I visit two weeks ago?",
            Some("2023-05-20T12:00:00Z"),
        );
        assert!(!intent.windows.is_empty());

        let exact = temporal_alignment_score(
            &intent,
            "2023-05-06T18:00:00Z",
            Some("2023-05-20T12:00:00Z"),
            "Visited an Italian restaurant",
        );
        let distant = temporal_alignment_score(
            &intent,
            "2023-02-01T18:00:00Z",
            Some("2023-05-20T12:00:00Z"),
            "Visited another place",
        );
        assert!(exact > 0.9);
        assert!(distant < 0.05);
    }

    #[test]
    fn ignores_modal_may_and_matches_in_may() {
        let modal = parse_temporal_intent("I may visit Paris soon", Some("2023-05-20T12:00:00Z"));
        assert!(modal.windows.is_empty());

        let month = parse_temporal_intent(
            "What book did I finish in May?",
            Some("2023-06-10T12:00:00Z"),
        );
        assert!(!month.windows.is_empty());
        let in_may = temporal_alignment_score(
            &month,
            "2023-05-15T10:00:00Z",
            Some("2023-06-10T12:00:00Z"),
            "Finished Dune",
        );
        assert!((in_may - 1.0).abs() < 1e-6);
    }

    #[test]
    fn resolves_indonesian_relative_dates_and_weekdays() {
        let two_weeks = parse_temporal_intent(
            "Apa yang aku kerjakan 2 minggu yang lalu?",
            Some("2026-12-07T09:00:00Z"),
        );
        assert_eq!(two_weeks.windows.len(), 1);
        assert!(two_weeks.target_weekdays.is_empty());

        let match_2w = temporal_alignment_score(
            &two_weeks,
            "2026-11-23T10:00:00Z",
            Some("2026-12-07T09:00:00Z"),
            "Refactor retrieval pipeline",
        );
        let match_1w = temporal_alignment_score(
            &two_weeks,
            "2026-11-30T10:00:00Z",
            Some("2026-12-07T09:00:00Z"),
            "Other task",
        );
        assert!(match_2w > 0.9);
        assert!(match_2w > match_1w);

        let sunday = parse_temporal_intent(
            "Catatan hari minggu di bulan Mei",
            Some("2026-06-10T12:00:00Z"),
        );
        assert!(sunday.target_weekdays.contains(&Weekday::Sun));
        assert!(!sunday.windows.is_empty());
    }
}
