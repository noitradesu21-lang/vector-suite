//! Measured diagnostics: report-interval histogram, median/p99, gap detection.
//!
//! Input is a capture file you produce yourself (USBPcap, Chrome WebHID log, or
//! `hidraw` sniff), one sample per line:
//!
//! ```text
//! <timestamp_us> <device-tag> <hex report>
//! 1000 kb 01000000
//! 2001 kb 01000000
//! ```
//!
//! Nothing here talks to a device, so it runs offline and is reproducible.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at_us: u64,
    pub device: String,
    pub report: Vec<u8>,
}

pub fn parse_capture(text: &str) -> Result<Vec<Sample>, String> {
    let mut samples = Vec::new();
    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let at_us = parts
            .next()
            .ok_or_else(|| format!("line {}: missing timestamp", lineno + 1))?
            .parse::<u64>()
            .map_err(|e| format!("line {}: bad timestamp: {e}", lineno + 1))?;
        let device = parts
            .next()
            .ok_or_else(|| format!("line {}: missing device tag", lineno + 1))?
            .to_string();
        let hex = parts
            .next()
            .ok_or_else(|| format!("line {}: missing report bytes", lineno + 1))?;
        let report = crate::devices::decode_hex(hex)
            .map_err(|e| format!("line {}: {e}", lineno + 1))?;
        samples.push(Sample { at_us, device, report });
    }
    samples.sort_by_key(|s| s.at_us);
    Ok(samples)
}

#[derive(Clone, Debug)]
pub struct Bucket {
    pub from_us: u64,
    pub to_us: u64,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct Stats {
    /// dominant device tag in the capture (`keyboard`, `mouse`, ...)
    pub device: String,
    pub samples: usize,
    pub intervals: usize,
    pub median_us: u64,
    pub p99_us: u64,
    pub min_us: u64,
    pub max_us: u64,
    pub rate_hz: f64,
    pub histogram: Vec<Bucket>,
    pub gaps: usize,
    pub repeated_payloads: usize,
}

const BUCKET_EDGES_US: &[u64] = &[
    0, 130, 250, 500, 1000, 2000, 4000, 8000, 16_000, 33_000, 100_000, u64::MAX,
];

pub fn analyze(samples: &[Sample]) -> Stats {
    let mut intervals: Vec<u64> = Vec::new();
    for pair in samples.windows(2) {
        let delta = pair[1].at_us.saturating_sub(pair[0].at_us);
        if delta > 0 {
            intervals.push(delta);
        }
    }
    intervals.sort_unstable();
    let repeated_payloads = samples
        .windows(2)
        .filter(|pair| pair[0].report == pair[1].report && pair[0].device == pair[1].device)
        .count();

    let median_us = percentile(&intervals, 0.50);
    let p99_us = percentile(&intervals, 0.99);
    let min_us = *intervals.first().unwrap_or(&0);
    let max_us = *intervals.last().unwrap_or(&0);
    let rate_hz = if median_us > 0 {
        1_000_000.0 / median_us as f64
    } else {
        0.0
    };
    let gaps = if median_us > 0 {
        intervals.iter().filter(|d| **d > median_us.saturating_mul(3)).count()
    } else {
        0
    };

    let mut histogram = Vec::new();
    for window in BUCKET_EDGES_US.windows(2) {
        let (from, to) = (window[0], window[1]);
        let count = intervals.iter().filter(|d| **d >= from && **d < to).count();
        histogram.push(Bucket { from_us: from, to_us: to, count });
    }

    let device = dominant_device(samples);

    Stats {
        device,
        samples: samples.len(),
        intervals: intervals.len(),
        median_us,
        p99_us,
        min_us,
        max_us,
        rate_hz,
        histogram,
        gaps,
        repeated_payloads,
    }
}

fn dominant_device(samples: &[Sample]) -> String {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for sample in samples {
        *counts.entry(sample.device.as_str()).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(name, _)| name.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn percentile(sorted: &[u64], q: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((sorted.len() as f64 - 1.0) * q).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// Synthesise a capture at a nominal rate; used by the demo and the tests.
pub fn synth_capture(device: &str, rate_hz: u64, count: usize, jitter_us: u64) -> String {
    let period = 1_000_000u64 / rate_hz.max(1);
    let mut out = String::new();
    let mut at = 1_000u64;
    for i in 0..count {
        let wobble = if jitter_us == 0 { 0 } else { (i as u64 * 7919) % jitter_us };
        out.push_str(&format!("{at} {device} 01{:02x}00\n", i % 256));
        at += period + wobble;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_sorts_samples() {
        let text = "# capture\n2000 kb 0100\n1000 kb 0100\n";
        let samples = parse_capture(text).unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].at_us, 1000);
        assert_eq!(samples[1].report, vec![0x01, 0x00]);
    }

    #[test]
    fn median_and_rate_match_the_synthesised_rate() {
        let text = synth_capture("mouse", 8000, 400, 0);
        let stats = analyze(&parse_capture(&text).unwrap());
        assert_eq!(stats.intervals, 399);
        assert_eq!(stats.median_us, 125);
        assert!((stats.rate_hz - 8000.0).abs() < 1.0);
        assert_eq!(stats.gaps, 0);
    }

    #[test]
    fn a_stall_shows_up_as_a_gap() {
        let mut text = synth_capture("mouse", 1000, 50, 0);
        // last synthetic sample sits at 50_000 us; resume 55 ms later
        text.push_str("105000 mouse 010100\n106000 mouse 010100\n");
        let stats = analyze(&parse_capture(&text).unwrap());
        assert_eq!(stats.gaps, 1);
        assert!(stats.max_us >= 55_000, "max {} us", stats.max_us);
    }

    #[test]
    fn rejected_lines_are_reported_with_a_line_number() {
        let err = parse_capture("1000 kb zz\n").unwrap_err();
        assert!(err.contains("line 1"));
    }
}
