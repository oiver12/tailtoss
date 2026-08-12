//! Best-effort parsing of the progress line `tailscale file cp` repaints.
//!
//! The exact format could not be captured while writing this (no peer was online), so
//! several plausible shapes are tried and a miss is not an error: callers drive their
//! progress bar from the byte total they computed themselves and only *refine* it with
//! whatever is parsed here.

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub file: Option<String>,
    pub sent: u64,
    pub total: Option<u64>,
    pub raw: String,
}

fn parse_size(num: &str, unit: &str) -> Option<u64> {
    let n: f64 = num.parse().ok()?;
    let mult = match unit.trim().to_ascii_lowercase().as_str() {
        "b" | "" => 1.0,
        "kb" | "kib" | "k" => 1024.0,
        "mb" | "mib" | "m" => 1024.0 * 1024.0,
        "gb" | "gib" | "g" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// Split a `<number><unit>` token, e.g. `12.4MB` -> ("12.4", "MB").
fn split_num_unit(tok: &str) -> Option<(&str, &str)> {
    let idx = tok.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (n, u) = tok.split_at(idx);
    (!n.is_empty()).then_some((n, u))
}

/// Try to extract transfer progress from one output line.
pub fn parse_progress_line(line: &str) -> Option<Progress> {
    let raw = line.trim();
    if raw.is_empty() {
        return None;
    }

    // Shape 1: "<sent>/<total>" with optional units, e.g. "1.2MB/40MB" or "1234/9999".
    for tok in raw.split_whitespace() {
        if let Some((a, b)) = tok.split_once('/') {
            let sent = split_num_unit(a)
                .and_then(|(n, u)| parse_size(n, u))
                .or_else(|| a.parse().ok());
            let total = split_num_unit(b)
                .and_then(|(n, u)| parse_size(n, u))
                .or_else(|| b.parse().ok());
            if let (Some(sent), Some(total)) = (sent, total)
                && total > 0
                && sent <= total
            {
                return Some(Progress {
                    file: None,
                    sent,
                    total: Some(total),
                    raw: raw.into(),
                });
            }
        }
    }

    // Shape 2: a bare percentage, e.g. "sending report.pdf 42%".
    if let Some(pct_tok) = raw.split_whitespace().find(|t| t.ends_with('%'))
        && let Ok(pct) = pct_tok.trim_end_matches('%').parse::<f64>()
        && (0.0..=100.0).contains(&pct)
    {
        return Some(Progress {
            file: None,
            sent: pct as u64,
            total: Some(100),
            raw: raw.into(),
        });
    }

    // Shape 3: "sent 12345 bytes".
    let toks: Vec<&str> = raw.split_whitespace().collect();
    for w in toks.windows(2) {
        if w[1].starts_with("byte")
            && let Ok(n) = w[0].parse::<u64>()
        {
            return Some(Progress {
                file: None,
                sent: n,
                total: None,
                raw: raw.into(),
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fraction_with_units() {
        let p = parse_progress_line("report.pdf 12.4MB/40MB 1.9MB/s").expect("parsed");
        assert_eq!(p.total, Some(40 * 1024 * 1024));
        assert!(p.sent > 12 * 1024 * 1024);
    }

    #[test]
    fn parses_bare_fraction() {
        let p = parse_progress_line("1234/9999").expect("parsed");
        assert_eq!((p.sent, p.total), (1234, Some(9999)));
    }

    #[test]
    fn parses_percentage() {
        let p = parse_progress_line("sending report.pdf 42%").expect("parsed");
        assert_eq!((p.sent, p.total), (42, Some(100)));
    }

    #[test]
    fn ignores_noise() {
        assert!(parse_progress_line("").is_none());
        assert!(parse_progress_line("some unrelated log line").is_none());
        // A miss must never be mistaken for zero progress.
        assert!(parse_progress_line("error: connection refused").is_none());
    }
}
