pub(super) fn sample_even_slices(slices: Vec<String>, max_count: usize) -> Vec<String> {
    if slices.len() <= max_count || max_count == 0 {
        return slices;
    }
    if max_count == 1 {
        return vec![slices[0].clone()];
    }
    let last = slices.len() - 1;
    let mut out = Vec::with_capacity(max_count);
    for i in 0..max_count {
        let idx = (i * last) / (max_count - 1);
        out.push(slices[idx].clone());
    }
    out
}

pub(super) fn split_long_text(text: &str, max_chars: usize, overlap_chars: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let char_offsets: Vec<usize> = trimmed.char_indices().map(|(b, _)| b).collect();
    let total_chars = char_offsets.len();
    if total_chars <= max_chars {
        return vec![trimmed.to_string()];
    }

    let safe_max = max_chars.max(200);
    let safe_overlap = overlap_chars.min(safe_max / 3);
    let mut chunks = Vec::new();
    let mut start_char = 0usize;

    while start_char < total_chars {
        let end_limit = (start_char + safe_max).min(total_chars);
        let mut chosen_end = end_limit;

        if end_limit < total_chars {
            let start_byte = char_offsets[start_char];
            let end_byte = char_offsets[end_limit];
            let window = &trimmed[start_byte..end_byte];
            if let Some(rel_break) = find_natural_break(window) {
                let break_byte = start_byte + rel_break;
                if let Ok(pos) = char_offsets.binary_search(&break_byte) {
                    if pos > start_char + safe_max / 2 {
                        chosen_end = pos;
                    }
                }
            }
        }

        let slice_start = char_offsets[start_char];
        let slice_end = if chosen_end < total_chars {
            char_offsets[chosen_end]
        } else {
            trimmed.len()
        };
        let piece = trimmed[slice_start..slice_end].trim();
        if !piece.is_empty() {
            chunks.push(piece.to_string());
        }

        if chosen_end >= total_chars {
            break;
        }
        let next_start = chosen_end.saturating_sub(safe_overlap);
        start_char = if next_start <= start_char {
            chosen_end
        } else {
            next_start
        };
    }

    chunks
}

fn find_natural_break(window: &str) -> Option<usize> {
    let min_pos = window.len() / 2;
    if let Some(idx) = window.rfind("\n\n") {
        if idx >= min_pos {
            return Some(idx + 2);
        }
    }
    if let Some(idx) = window.rfind('\n') {
        if idx >= min_pos {
            return Some(idx + 1);
        }
    }
    for delim in [". ", "? ", "! "] {
        if let Some(idx) = window.rfind(delim) {
            if idx >= min_pos {
                return Some(idx + delim.len());
            }
        }
    }
    if let Some(idx) = window.rfind(' ') {
        if idx >= min_pos {
            return Some(idx + 1);
        }
    }
    None
}

pub(super) fn truncate_on_word(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let byte_end = trimmed
        .char_indices()
        .nth(max_chars)
        .map(|(b, _)| b)
        .unwrap_or(trimmed.len());
    let head = &trimmed[..byte_end];
    match head.rfind(' ') {
        Some(pos) if pos > byte_end / 2 => format!("{}...", head[..pos].trim_end()),
        _ => format!("{}...", head.trim_end()),
    }
}
