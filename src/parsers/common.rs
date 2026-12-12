//! Small shared helpers for the format-specific parsers.

use serde_json::Value;

/// Parses an RFC3339 timestamp (or a raw epoch number) into epoch milliseconds.
///
/// Hand-rolled so the core has no date-time dependency. Supports
/// `YYYY-MM-DDTHH:MM:SS[.frac][Z|±HH:MM]` and space instead of `T`.
pub fn parse_timestamp(input: &str) -> Option<i64> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<i64>() {
        return Some(normalize_epoch(n));
    }
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(range)?;
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse::<i64>().ok()
        } else {
            None
        }
    };
    let year = num(0..4)?;
    let month = num(5..7)?;
    let day = num(8..10)?;
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !(b[10] == b'T' || b[10] == b' ') {
        return None;
    }
    let hour = num(11..13)?;
    let minute = num(14..16)?;
    let second = num(17..19)?;
    if b[13] != b':' || b[16] != b':' {
        return None;
    }
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let mut idx = 19;
    let mut millis = 0i64;
    if b.get(idx) == Some(&b'.') {
        idx += 1;
        let start = idx;
        while idx < b.len() && b[idx].is_ascii_digit() {
            idx += 1;
        }
        let frac = s.get(start..idx)?;
        if frac.is_empty() {
            return None;
        }
        let mut digits: String = frac.chars().take(3).collect();
        while digits.len() < 3 {
            digits.push('0');
        }
        millis = digits.parse().ok()?;
    }
    let offset_seconds = match b.get(idx) {
        None | Some(b'Z') | Some(b'z') => 0i64,
        Some(sign @ (b'+' | b'-')) => {
            let sign = if *sign == b'-' { -1 } else { 1 };
            let rest = s.get(idx + 1..)?;
            let (oh, om) = rest.split_once(':').unwrap_or((rest, "00"));
            let oh: i64 = oh.parse().ok()?;
            let om: i64 = om.parse().ok()?;
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    Some(seconds * 1000 + millis)
}

fn normalize_epoch(n: i64) -> i64 {
    // Heuristic: seconds (~1.7e9) vs milliseconds (~1.7e12) vs micros.
    if n.abs() < 100_000_000_000 {
        n * 1000
    } else if n.abs() >= 100_000_000_000_000 {
        n / 1000
    } else {
        n
    }
}

/// Howard Hinnant's civil-date algorithm, returning days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// Renders epoch milliseconds as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_timestamp_utc(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Timestamp from a JSON value: RFC3339 string, epoch number, or `{ "created": n }`.
pub fn value_timestamp(value: &Value) -> Option<i64> {
    match value {
        Value::String(s) => parse_timestamp(s),
        Value::Number(n) => n.as_i64().map(normalize_epoch),
        Value::Object(map) => {
            for key in ["timestamp", "created", "started_at", "time", "date"] {
                if let Some(inner) = map.get(key) {
                    if let Some(ts) = value_timestamp(inner) {
                        return Some(ts);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Flattens the many shapes of "message content" into plain text.
pub fn content_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                match item {
                    Value::String(s) => parts.push(s.clone()),
                    Value::Object(map) => {
                        for key in ["text", "thinking", "content", "output"] {
                            if let Some(v) = map.get(key) {
                                let text = content_text(v);
                                if !text.is_empty() {
                                    parts.push(text);
                                    break;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            parts.join("\n")
        }
        Value::Object(map) => {
            for key in ["text", "thinking", "content", "output", "message"] {
                if let Some(inner) = map.get(key) {
                    let text = content_text(inner);
                    if !text.is_empty() {
                        return text;
                    }
                }
            }
            String::new()
        }
        other => other.to_string(),
    }
}

/// Tool output can be a string, a block array, or a structured object.
pub fn tool_output_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(_) => content_text(value),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                return text.to_string();
            }
            if let Some(content) = map.get("content") {
                return content_text(content);
            }
            if let Some(output) = map.get("output") {
                return content_text(output);
            }
            serde_json::to_string_pretty(value).unwrap_or_default()
        }
        _ => content_text(value),
    }
}

/// Human-readable duration, e.g. `850ms`, `12.3s`, `3m 07s`, `1h 02m`.
pub fn format_duration(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else if ms < 3_600_000 {
        let m = ms / 60_000;
        let s = (ms % 60_000) / 1000;
        format!("{m}m {s:02}s")
    } else {
        let h = ms / 3_600_000;
        let m = (ms % 3_600_000) / 60_000;
        format!("{h}h {m:02}m")
    }
}

/// Joins an absolute path with a possibly relative one.
pub fn resolve_path(cwd: Option<&std::path::Path>, path: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(cwd) = cwd {
        cwd.join(p)
    } else {
        p.to_path_buf()
    }
}

/// Recursively collects regular files with `ext` under `root`, sorted by path.
pub fn find_files_with_ext(root: &std::path::Path, ext: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ty) = entry.file_type() else { continue };
            if ty.is_dir() {
                stack.push(path);
            } else if ty.is_file()
                && path.extension().and_then(|e| e.to_str()) == Some(ext)
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Newest file with `ext` under `root` (by mtime, falling back to path order).
pub fn find_newest_with_ext(root: &std::path::Path, ext: &str) -> Option<std::path::PathBuf> {
    find_files_with_ext(root, ext)
        .into_iter()
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_rfc3339() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("1970-01-02T00:00:00Z"), Some(86_400_000));
        assert_eq!(
            parse_timestamp("2025-01-01T00:00:00Z"),
            Some(1_735_689_600_000)
        );
        assert_eq!(
            parse_timestamp("2025-01-01T01:00:00+01:00"),
            Some(1_735_689_600_000)
        );
        assert_eq!(
            parse_timestamp("2025-01-01T00:00:00.250Z"),
            Some(1_735_689_600_250)
        );
    }

    #[test]
    fn parses_epoch_units() {
        assert_eq!(parse_timestamp("1735689600"), Some(1_735_689_600_000));
        assert_eq!(parse_timestamp("1735689600000"), Some(1_735_689_600_000));
        assert_eq!(parse_timestamp("1735689600000000"), Some(1_735_689_600_000));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_timestamp(""), None);
        assert_eq!(parse_timestamp("not a date"), None);
        assert_eq!(parse_timestamp("2025-13-01T00:00:00Z"), None);
        assert_eq!(parse_timestamp("2025-01-32T00:00:00Z"), None);
    }

    #[test]
    fn value_timestamp_handles_shapes() {
        assert_eq!(value_timestamp(&json!("2025-01-01T00:00:00Z")), Some(1_735_689_600_000));
        assert_eq!(value_timestamp(&json!(1735689600)), Some(1_735_689_600_000));
        assert_eq!(value_timestamp(&json!({"created": 1735689600000i64})), Some(1_735_689_600_000));
        assert_eq!(value_timestamp(&json!(null)), None);
    }

    #[test]
    fn content_flattening() {
        assert_eq!(content_text(&json!("hi")), "hi");
        assert_eq!(
            content_text(&json!([{"type":"text","text":"a"},{"type":"text","text":"b"}])),
            "a\nb"
        );
        assert_eq!(content_text(&json!({"text": "nested"})), "nested");
        assert_eq!(content_text(&json!(null)), "");
    }

    #[test]
    fn tool_output_shapes() {
        assert_eq!(tool_output_text(&json!("ok")), "ok");
        assert_eq!(
            tool_output_text(&json!([{"type":"text","text":"line"}])),
            "line"
        );
        assert_eq!(tool_output_text(&json!({"output": "done"})), "done");
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_timestamp_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_timestamp_utc(1_735_689_600_000),
            "2025-01-01 00:00:00 UTC"
        );
        assert_eq!(
            format_timestamp_utc(1_735_689_600_250),
            "2025-01-01 00:00:00 UTC"
        );
        assert_eq!(
            format_timestamp_utc(1_735_693_200_000),
            "2025-01-01 01:00:00 UTC"
        );
        // Round-trips against the parser.
        for ts in [0i64, 1_735_689_600_000, 1_767_225_599_000] {
            let text = format_timestamp_utc(ts).replace(" UTC", "Z").replace(' ', "T");
            assert_eq!(parse_timestamp(&text), Some(ts));
        }
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(850), "850ms");
        assert_eq!(format_duration(12_300), "12.3s");
        assert_eq!(format_duration(187_000), "3m 07s");
        assert_eq!(format_duration(3_720_000), "1h 02m");
    }
}
