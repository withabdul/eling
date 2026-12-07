use chrono::{DateTime, NaiveDate, TimeZone, Utc, Weekday};

pub(super) fn parse_weekday_word(word: &str) -> Option<Weekday> {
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

pub(super) fn is_month_preposition(word: &str) -> bool {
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

pub(super) fn parse_month_word(word: &str) -> Option<u32> {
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

pub(super) fn month_full_name(month: u32) -> Option<&'static str> {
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

pub(super) fn parse_day_number(word: &str) -> Option<u32> {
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

pub(super) fn parse_year(word: &str) -> Option<i32> {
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

pub(super) fn parse_small_quantity(word: &str) -> Option<i64> {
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

pub(super) fn days_in_month(year: i32, month: u32) -> u32 {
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

pub(super) fn naive_to_utc(nd: NaiveDate) -> Option<DateTime<Utc>> {
    let dt = nd.and_hms_opt(0, 0, 0)?;
    Some(Utc.from_utc_datetime(&dt))
}
