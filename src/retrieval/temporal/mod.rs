mod extract;
mod vocab;

#[cfg(test)]
mod tests;

use chrono::{DateTime, Datelike, Utc, Weekday};

use crate::core::domain::parse_iso8601;

use extract::{
    extract_iso_dates, extract_month_windows, extract_relative_windows, extract_weekdays,
};
use vocab::month_full_name;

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
