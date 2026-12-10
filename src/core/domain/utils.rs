use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

pub fn now_iso8601() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn parse_iso8601(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn estimate_tokens(text: &str) -> i64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    trimmed.len().div_ceil(4) as i64
}

pub fn sha256_hex(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn normalize_vector(raw: &[f32], target_dims: Option<usize>) -> Vec<f32> {
    let slice = match target_dims {
        Some(dims) if dims > 0 && dims < raw.len() => &raw[..dims],
        _ => raw,
    };
    let sanitized: Vec<f32> = slice
        .iter()
        .map(|&v| if v.is_finite() { v } else { 0.0 })
        .collect();
    let norm_sq: f64 = sanitized
        .iter()
        .map(|&v| {
            let vf = f64::from(v);
            vf * vf
        })
        .sum();
    if !norm_sq.is_finite() || norm_sq <= f64::from(f32::EPSILON) {
        return sanitized;
    }
    let inv_norm = norm_sq.sqrt().recip();
    sanitized
        .into_iter()
        .map(|v| (f64::from(v) * inv_norm) as f32)
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for (&a_val, &b_val) in a.iter().zip(b.iter()) {
        let av = if a_val.is_finite() {
            f64::from(a_val)
        } else {
            0.0
        };
        let bv = if b_val.is_finite() {
            f64::from(b_val)
        } else {
            0.0
        };
        dot += av * bv;
        norm_a += av * av;
        norm_b += bv * bv;
    }
    let denom = (norm_a * norm_b).sqrt();
    if !denom.is_finite() || denom <= f64::EPSILON {
        0.0
    } else {
        let sim = dot / denom;
        if sim.is_finite() {
            sim
        } else {
            0.0
        }
    }
}
