use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use eling::core::error::{ElingError, Result};

use crate::dataset::truncate_utf8;

use super::HttpChatClient;

impl HttpChatClient {
    pub(super) fn post_with_retry<B: Serialize>(
        &self,
        url: &str,
        auth_header: Option<(&str, String)>,
        body: &B,
    ) -> Result<String> {
        let mut last_err = String::new();
        for attempt in 0..=self.config.max_retries {
            let mut req = self.agent.post(url);
            if let Some((name, ref val)) = auth_header {
                req = req.header(name, val);
            }
            let (status_opt, retry_after_opt) = match req.send_json(body) {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| parse_retry_after_ms(Some(s)));
                    let text = resp.body_mut().read_to_string().map_err(|e| {
                        ElingError::Http(format!("failed reading response body: {e}"))
                    })?;
                    if (200..300).contains(&status) {
                        return Ok(text);
                    }
                    let snippet = truncate_utf8(text.trim(), 300);
                    let msg = format!(
                        "{} HTTP {} from {}: {}",
                        self.config.provider.as_str(),
                        status,
                        url,
                        snippet
                    );
                    if !is_retryable_status(status) {
                        return Err(ElingError::Http(msg));
                    }
                    last_err = msg;
                    (Some(status), retry_after)
                }
                Err(err) => {
                    last_err = format!("{} transport error: {err}", self.config.provider.as_str());
                    (None, None)
                }
            };
            if attempt < self.config.max_retries {
                let sleep_ms = backoff_ms_for_status(
                    status_opt,
                    attempt,
                    retry_after_opt,
                    clock_jitter_ms(attempt),
                );
                eprintln!(
                    "[llm retry {}/{}] {} (sleeping {}ms)",
                    attempt + 1,
                    self.config.max_retries,
                    last_err,
                    sleep_ms
                );
                std::thread::sleep(Duration::from_millis(sleep_ms));
            }
        }
        Err(ElingError::Http(last_err))
    }
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

pub(crate) fn parse_retry_after_ms(header: Option<&str>) -> Option<u64> {
    let trimmed = header.map(str::trim).filter(|s| !s.is_empty())?;
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.saturating_mul(1_000).clamp(500, 120_000));
    }
    let secs_f = trimmed.parse::<f64>().ok()?;
    if !secs_f.is_finite() || secs_f < 0.0 {
        return None;
    }
    let ms = (secs_f * 1_000.0).ceil() as u64;
    Some(ms.clamp(500, 120_000))
}

pub(crate) fn backoff_ms_for_status(
    status: Option<u16>,
    attempt: usize,
    retry_after_ms: Option<u64>,
    jitter_ms: u64,
) -> u64 {
    if status == Some(429) {
        let base = retry_after_ms.unwrap_or_else(|| {
            let factor = 1u64.checked_shl(attempt.min(6) as u32).unwrap_or(64);
            2_000u64.saturating_mul(factor).min(60_000)
        });
        return base.saturating_add(jitter_ms.min(1_500)).min(120_000);
    }
    backoff_ms(attempt).saturating_add(jitter_ms.min(500))
}

fn clock_jitter_ms(attempt: usize) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let mix = nanos ^ (attempt as u64).saturating_add(1).saturating_mul(313);
    mix % 1_000
}

fn backoff_ms(attempt: usize) -> u64 {
    let factor = 1u64.checked_shl(attempt.min(10) as u32).unwrap_or(u64::MAX);
    1_000u64.saturating_mul(factor).min(30_000)
}
