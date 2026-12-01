//! Vendor-claim audit (R13): reproduce what we can, and say plainly what we
//! could not. A claim is never restated as fact.

use crate::diag::Stats;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Reproduced { measured: f64 },
    Contradicted { measured: f64, delta_pct: f64 },
    NotMeasured { reason: &'static str },
}

#[derive(Clone, Copy, Debug)]
pub struct Claim {
    pub id: &'static str,
    pub device: &'static str,
    pub statement: &'static str,
    pub claimed: f64,
    pub unit: &'static str,
    /// what counts as a match, in percent
    pub tolerance_pct: f64,
    /// name of the measurement that settles it, if we have one
    pub measurement: Option<&'static str>,
}

pub const CLAIMS: &[Claim] = &[
    Claim {
        id: "kb-polling",
        device: "keyboard",
        statement: "up to 8000 Hz user-selectable polling",
        claimed: 8000.0,
        unit: "Hz",
        tolerance_pct: 10.0,
        measurement: Some("keyboard report rate"),
    },
    Claim {
        id: "kb-scan",
        device: "keyboard",
        statement: "128 kHz per-key scan rate",
        claimed: 128_000.0,
        unit: "Hz",
        tolerance_pct: 10.0,
        measurement: None,
    },
    Claim {
        id: "kb-latency",
        device: "keyboard",
        statement: "0.125 ms latency at 0.02 mm rapid trigger",
        claimed: 0.125,
        unit: "ms",
        tolerance_pct: 20.0,
        measurement: None,
    },
    Claim {
        id: "mouse-polling",
        device: "mouse",
        statement: "8000 Hz polling over the 2.4 GHz dongle",
        claimed: 8000.0,
        unit: "Hz",
        tolerance_pct: 10.0,
        measurement: Some("mouse report rate"),
    },
    Claim {
        id: "mouse-dpi",
        device: "mouse",
        statement: "42,000 DPI maximum",
        claimed: 42_000.0,
        unit: "DPI",
        tolerance_pct: 1.0,
        measurement: Some("config dpi ceiling"),
    },
    Claim {
        id: "mouse-ips",
        device: "mouse",
        statement: "750 IPS tracking speed",
        claimed: 750.0,
        unit: "IPS",
        tolerance_pct: 5.0,
        measurement: None,
    },
];

pub fn evaluate(claim: &Claim, measured: Option<f64>) -> Verdict {
    evaluate_with_context(claim, measured, false)
}

/// `other_device` is true when the only capture available came from the other
/// device, which cannot settle this claim.
pub fn evaluate_with_context(claim: &Claim, measured: Option<f64>, other_device: bool) -> Verdict {
    match (claim.measurement, measured) {
        (Some(_), Some(value)) if value > 0.0 => {
            let delta_pct = (value - claim.claimed).abs() / claim.claimed * 100.0;
            if delta_pct <= claim.tolerance_pct {
                Verdict::Reproduced { measured: value }
            } else {
                Verdict::Contradicted { measured: value, delta_pct }
            }
        }
        _ => Verdict::NotMeasured {
            reason: if claim.measurement.is_none() {
                "no measurement rig for this claim yet"
            } else if other_device {
                "this capture is from the other device"
            } else {
                "not measured in this capture"
            },
        },
    }
}

/// One sentence, no marketing: used by the CLI and the audit panel.
pub fn sentence(claim: &Claim, verdict: &Verdict) -> String {
    match verdict {
        Verdict::Reproduced { measured } => format!(
            "{}: measured {:.1} {} against a claimed {:.1} {} — reproduced within {:.0}%.",
            claim.statement, measured, claim.unit, claim.claimed, claim.unit, claim.tolerance_pct
        ),
        Verdict::Contradicted { measured, delta_pct } => {
            let direction = if *measured < claim.claimed { "below" } else { "above" };
            format!(
                "{}: measured {:.1} {}, {:.1}% {} the claimed {:.1} {} — this does not reproduce.",
                claim.statement, measured, claim.unit, delta_pct, direction, claim.claimed, claim.unit
            )
        }
        Verdict::NotMeasured { reason } => {
            format!("{}: not verified — {reason}.", claim.statement)
        }
    }
}

/// A capture can only settle claims about the device it came from.
pub fn measured_for(claim: &Claim, stats: &Stats) -> Option<f64> {
    if claim.device != stats.device {
        return None;
    }
    match claim.id {
        "kb-polling" | "mouse-polling" => Some(stats.rate_hz),
        _ => None,
    }
}

pub fn report(stats: &Stats) -> Vec<(Claim, Verdict, String)> {
    CLAIMS
        .iter()
        .map(|claim| {
            let measured = measured_for(claim, stats);
            let other_device = measured.is_none() && claim.device != stats.device;
            let verdict = evaluate_with_context(claim, measured, other_device);
            let text = sentence(claim, &verdict);
            (*claim, verdict, text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_measurement_is_reproduced() {
        let claim = CLAIMS.iter().find(|c| c.id == "mouse-polling").unwrap();
        assert!(matches!(evaluate(claim, Some(7900.0)), Verdict::Reproduced { .. }));
    }

    #[test]
    fn shortfall_is_contradicted_not_rounded_away() {
        let claim = CLAIMS.iter().find(|c| c.id == "mouse-polling").unwrap();
        match evaluate(claim, Some(950.0)) {
            Verdict::Contradicted { delta_pct, .. } => assert!(delta_pct > 80.0),
            other => panic!("expected contradiction, got {other:?}"),
        }
    }

    #[test]
    fn unmeasurable_claims_stay_unmeasured() {
        let claim = CLAIMS.iter().find(|c| c.id == "kb-scan").unwrap();
        assert!(matches!(evaluate(claim, Some(128_000.0)), Verdict::NotMeasured { .. }));
    }

    #[test]
    fn sentence_never_asserts_the_claim() {
        let claim = CLAIMS.iter().find(|c| c.id == "kb-scan").unwrap();
        let text = sentence(claim, &evaluate(claim, None));
        assert!(text.contains("not verified"));
    }
}
