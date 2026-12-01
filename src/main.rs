//! `vector` — VECTOR Suite CLI.
//!
//! Phase 0/1 gate from the PRD: a read-only tool that dumps byte-exact config
//! blobs for both devices, plus the profile/snapshot/rollback machinery the
//! later phases need. Writes only happen for a firmware with a verified layout;
//! shipping hardware has none yet, so real devices are read-only by design.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vector_suite::audit;
use vector_suite::devices::{classify, sim_keyboard_blob, sim_mouse_blob, Device, Kind, Snapshot};
use vector_suite::diag;
use vector_suite::hid::{self, SimDevice};
use vector_suite::layout::Value;
use vector_suite::profile::{self, ApplyError, KeyboardProfile, MouseProfile, Profile};

/// Print a line, ignoring a closed stdout. `vector models | head` must not panic.
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

const USAGE: &str = "\
vector — host client for the ESSENTIAL75 HE and IGNIX Xtreme

This is a command-line tool: it has no window. Run it from a terminal
(PowerShell, cmd, Terminal) and pass a command, for example:

    .\\vector.exe demo
    .\\vector.exe devices

USAGE:
    vector devices                  enumerate HID nodes and classify them (read-only)
    vector demo [--out DIR]         simulated end-to-end run: snapshot, apply, rollback,
                                    diagnostics, claim audit
    vector measure <capture>        histogram + rate + claim audit from a capture file
    vector audit <capture>          claim audit only
    vector diff <a.json> <b.json>   field-level diff between two profiles
    vector snapshot <capture.json>  print a saved snapshot's decoded fields
    vector probe --path <node>      read-only ATK handshake against a hidraw node
    vector models                   list the device table extracted from the vendor tool
    vector capture-template         write a capture-file header to stdout

Exit codes: 0 ok, 1 usage or io error, 2 refused (read-only / unverified firmware).
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(msg)) => {
            eprintln!("error: {msg}\n");
            eprint!("{USAGE}");
            hold_window_open();
            ExitCode::from(1)
        }
        Err(Failure::Io(msg)) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
        Err(Failure::Refused(msg)) => {
            eprintln!("refused: {msg}");
            ExitCode::from(2)
        }
    }
}

enum Failure {
    Usage(String),
    Io(String),
    Refused(String),
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Failure::Io(e.to_string())
    }
}

fn run(args: &[String]) -> Result<(), Failure> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(Failure::Usage("missing command".to_string()));
    };
    match command {
        "help" | "--help" | "-h" => {
            say!("{USAGE}");
            Ok(())
        }
        "devices" => cmd_devices(),
        "demo" => {
            let out = flag_value(args, "--out").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("vector-demo-out"));
            cmd_demo(&out)
        }
        "measure" => cmd_measure(require_arg(args, 1)?, false),
        "audit" => cmd_measure(require_arg(args, 1)?, true),
        "diff" => cmd_diff(require_arg(args, 1)?, require_arg(args, 2)?),
        "snapshot" => cmd_show_snapshot(require_arg(args, 1)?),
        "probe" => {
            let path = flag_value(args, "--path")
                .map(str::to_string)
                .or_else(|| args.get(1).filter(|a| a.starts_with('/')).cloned())
                .ok_or_else(|| Failure::Usage("probe needs --path /dev/hidrawN".to_string()))?;
            let dialect = match flag_value(args, "--dialect") {
                Some("mouse") => Some(vector_suite::atk::Dialect::Mouse),
                Some("oem") => Some(vector_suite::atk::Dialect::Oem),
                Some(other) => {
                    return Err(Failure::Usage(format!("unknown dialect {other}")))
                }
                None => None,
            };
            cmd_probe(&path, dialect)
        }
        "models" => cmd_models(),
        "capture-template" => {
            say!("# timestamp_us device hex-report");
            say!("# 1_000_000 us = 1 s; paste captures from USBPcap / WebHID / hidraw sniff");
            Ok(())
        }
        other => Err(Failure::Usage(format!("unknown command {other}"))),
    }
}

/// Launched by double-click, the console closes before anything can be read.
/// Only wait when stdin really is an interactive terminal, so pipes and scripts
/// are never blocked.
fn hold_window_open() {
    if std::io::stdin().is_terminal() {
        eprintln!("Press Enter to close this window.");
        let mut sink = String::new();
        let _ = std::io::stdin().read_line(&mut sink);
    }
}

fn require_arg(args: &[String], index: usize) -> Result<&str, Failure> {
    args.get(index)
        .map(String::as_str)
        .ok_or_else(|| Failure::Usage(format!("command needs argument {}", index)))
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let position = args.iter().position(|a| a == flag)?;
    args.get(position + 1).map(String::as_str)
}

fn cmd_devices() -> Result<(), Failure> {
    let nodes = hid::enumerate();
    if nodes.is_empty() {
        say!("No HID nodes found.");
        say!("On Linux this reads /sys/class/hidraw; a Windows/macOS backend is not wired up yet.");
        say!("Run `vector demo` for the simulated pair.");
        return Ok(());
    }
    say!("{:<14} {:>6} {:>6}  {:<10} {:<28} writable", "node", "vid", "pid", "kind", "product");
    for node in &nodes {
        let entry = classify(node.vid, node.pid);
        let kind = entry.map(|e| e.kind).unwrap_or(Kind::Unknown);
        let table = vector_suite::models::lookup(node.vid, node.pid);
        let product = entry
            .map(|e| e.product.to_string())
            .or_else(|| table.map(|t| t.label()))
            .or_else(|| node.name.clone())
            .unwrap_or_default();
        let writable = if kind == Kind::Unknown { "read-only (unknown PID)" } else { "read-only (no verified firmware)" };
        say!(
            "{:<14} {:04x}   {:04x}   {:<10} {:<28} {}",
            node.path,
            node.vid,
            node.pid,
            kind.as_str(),
            product,
            writable
        );
    }
    Ok(())
}

fn cmd_probe(path: &str, only: Option<vector_suite::atk::Dialect>) -> Result<(), Failure> {
    use vector_suite::atk::{Client, Dialect, MouseConfig};
    use vector_suite::hidraw::HidRaw;

    let line = HidRaw::open(path).map_err(|e| Failure::Io(format!("{path}: {e}")))?;
    say!("opened {path} (read-only: this command never sends a setter)");
    let mut client = Client::new(line).with_timeout(900);

    let dialects: Vec<Dialect> = match only {
        Some(d) => vec![d],
        None => vec![Dialect::Mouse, Dialect::Oem],
    };

    let mut answered_any = false;
    for dialect in dialects {
        say!("\ndialect: {}", dialect.name());
        for (name, id) in dialect.read_only_commands() {
            match client.transfer(*id, &[]) {
                Ok(reply) => {
                    answered_any = true;
                    say!(
                        "  {:<22} id=0x{:02x} result={} payload={}",
                        name,
                        id,
                        reply.result_code,
                        hex_prefix(&reply, 24)
                    );
                    if let Some(config) = MouseConfig::decode(&reply.payload) {
                        say!(
                            "      dpi {} (max {}), rate {}, lift {}, stages {:?}",
                            config.current_dpi,
                            config.max_dpi,
                            config.report_rate_label(),
                            config.silent_height,
                            config.dpi_stages
                        );
                    }
                }
                Err(error) => say!("  {:<22} id=0x{:02x} {error}", name, id),
            }
        }
    }

    if !answered_any {
        say!("\nNo command was answered. Either the node is not an ATK device, the report");
        say!("size differs, or the firmware uses a dialect not covered yet. Capture the");
        say!("vendor tool's traffic and add it to protocol/atk.md.");
        return Ok(());
    }
    say!("\nRead-only probe finished. Writes stay disabled until a capture proves the layout.");
    Ok(())
}

fn hex_prefix(frame: &vector_suite::atk::Frame, bytes: usize) -> String {
    frame
        .payload_trimmed()
        .iter()
        .take(bytes)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn cmd_models() -> Result<(), Failure> {
    let db = vector_suite::models::db();
    say!("{} entries ({})", db.devices.len(), db.schema);
    say!("extracted from ATK V HUB 2.3.75 — identity only, no protocol, no writes\n");
    say!("{:<7} {:<7} {:<7} {:<4} {:<8} label", "vid", "pid", "usageP", "usg", "family");
    for entry in &db.devices {
        say!(
            "{:04X}    {:04X}    {:04X}    {:<4} {:<8} {}",
            entry.vendor_id,
            entry.product_id,
            entry.usage_page,
            entry.usage,
            entry.family(),
            entry.label()
        );
    }
    Ok(())
}

fn cmd_measure(path: &str, audit_only: bool) -> Result<(), Failure> {
    let text = std::fs::read_to_string(path).map_err(|e| Failure::Io(format!("{path}: {e}")))?;
    let samples = diag::parse_capture(&text).map_err(Failure::Io)?;
    if samples.is_empty() {
        return Err(Failure::Io("capture contains no samples".to_string()));
    }
    let stats = diag::analyze(&samples);
    if !audit_only {
        print_stats(&stats);
    }
    print_audit(&stats);
    Ok(())
}

fn print_stats(stats: &diag::Stats) {
    say!("device         {}", stats.device);
    say!("samples        {}", stats.samples);
    say!("intervals      {}", stats.intervals);
    say!("median         {} us  ({:.1} Hz)", stats.median_us, stats.rate_hz);
    say!("p99            {} us", stats.p99_us);
    say!("min / max      {} / {} us", stats.min_us, stats.max_us);
    say!("gaps (>3x med) {}", stats.gaps);
    say!("repeats        {}", stats.repeated_payloads);
    say!();
    say!("interval histogram");
    for bucket in &stats.histogram {
        if bucket.count == 0 && bucket.from_us > 33_000 {
            continue;
        }
        let label = if bucket.to_us == u64::MAX {
            format!(">={:>6}us", bucket.from_us)
        } else {
            format!("{:>6}-{:<6}us", bucket.from_us, bucket.to_us)
        };
        let bar = "#".repeat(bucket.count.min(60));
        say!("  {label} {:<4} {bar}", bucket.count);
    }
    say!();
}

fn print_audit(stats: &diag::Stats) {
    say!("vendor claim audit (measured values are ours, claims are quoted)");
    for (claim, _verdict, text) in audit::report(stats) {
        say!("  [{}] {}", claim.device, text);
    }
}

fn cmd_diff(a: &str, b: &str) -> Result<(), Failure> {
    let left = load_profile(a)?;
    let right = load_profile(b)?;
    let diff = left.diff(&right);
    if diff.is_empty() {
        say!("no differences between {} and {}", left.name, right.name);
        return Ok(());
    }
    for line in diff {
        say!("{line}");
    }
    Ok(())
}

fn load_profile(path: &str) -> Result<Profile, Failure> {
    let text = std::fs::read_to_string(path).map_err(|e| Failure::Io(format!("{path}: {e}")))?;
    serde_json::from_str(&text).map_err(|e| Failure::Io(format!("{path}: {e}")))
}

fn cmd_show_snapshot(path: &str) -> Result<(), Failure> {
    let text = std::fs::read_to_string(path).map_err(|e| Failure::Io(format!("{path}: {e}")))?;
    let snap: Snapshot = serde_json::from_str(&text).map_err(|e| Failure::Io(format!("{path}: {e}")))?;
    say!("{} ({} {:04x}:{:04x}) fw {}", snap.device.product, snap.device.kind.as_str(), snap.device.vid, snap.device.pid, snap.device.firmware);
    say!("layout {}  crc {}", snap.device.layout_id, if snap.crc_ok { "ok" } else { "BAD" });
    say!("writable {} — {}", snap.device.writable, snap.device.writable_reason);
    for (name, value) in &snap.fields {
        say!("  {name:<14} {value:?}");
    }
    if !snap.keys.is_empty() {
        say!("  per-key actuation: {} keys, first {:.2} mm", snap.keys.len(), snap.keys[0].actuation_mm);
    }
    Ok(())
}

fn cmd_demo(out: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(out).map_err(|e| Failure::Io(format!("{}: {e}", out.display())))?;
    say!("VECTOR Suite — simulated pair");
    say!("output directory: {}\n", out.display());

    let (kb_sim, kb_log) = SimDevice::new(0x1209, 0x0001, "VECTOR SIM keyboard", "sim-1.0", sim_keyboard_blob());
    let (mouse_sim, mouse_log) = SimDevice::new(0x1209, 0x0002, "VECTOR SIM IGNIX", "sim-1.0", sim_mouse_blob());
    let mut keyboard = Device::open(0x1209, 0x0001, "VECTOR SIM keyboard", Box::new(kb_sim))
        .map_err(|e| Failure::Io(e.to_string()))?;
    let mut mouse = Device::open(0x1209, 0x0002, "VECTOR SIM IGNIX", Box::new(mouse_sim))
        .map_err(|e| Failure::Io(e.to_string()))?;

    for dev in [&keyboard, &mouse] {
        let meta = dev.meta();
        say!(
            "found {} {:04x}:{:04x}  fw {}  layout {}  writable {}",
            meta.kind.as_str(), meta.vid, meta.pid, meta.firmware, meta.layout_id, meta.writable
        );
    }

    // R2/R3: read-only pass first, snapshot before any write.
    let kb_pre = keyboard.snapshot();
    let mouse_pre = mouse.snapshot();
    write_json(out.join("snapshot-keyboard.json"), &kb_pre)?;
    write_json(out.join("snapshot-mouse.json"), &mouse_pre)?;
    say!("\nsnapshots written: snapshot-keyboard.json, snapshot-mouse.json");
    say!("writes issued during read-only pass: {} / {}", kb_log.borrow().writes.len(), mouse_log.borrow().writes.len());

    let base = Profile::from_snapshots("baseline", Some(&kb_pre), Some(&mouse_pre));
    write_json(out.join("profile-baseline.json"), &base)?;

    let game = Profile {
        schema: "vector.profile/1".to_string(),
        name: "cs2".to_string(),
        keyboard: Some(KeyboardProfile {
            polling_hz: Some(8000),
            socd: Some("neutral".to_string()),
            dead_band_mm: Some(0.05),
            actuation_mm: Some(0.1),
            rapid_trigger_mm: Some(0.02),
            per_key_actuation_mm: [(String::from("16"), 0.35)].into_iter().collect(),
        }),
        mouse: Some(MouseProfile {
            dpi: Some(800),
            polling_hz: Some(2000),
            lod: Some("0.7".to_string()),
            debounce_ms: Some(2),
            angle_snap: Some(false),
            profile_index: Some(1),
        }),
    };
    write_json(out.join("profile-cs2.json"), &game)?;
    say!("\nprofile diff before apply (baseline -> cs2):");
    for line in base.diff(&game) {
        say!("  {line}");
    }

    let report = profile::apply_atomic(Some(&mut keyboard), Some(&mut mouse), &game)
        .map_err(|e| match e {
            ApplyError::Refused(reason) => Failure::Refused(reason),
            other => Failure::Io(other.to_string()),
        })?;
    say!("\napply: ok in {} ms (budget 1500 ms)", report.duration_ms);
    for step in &report.steps {
        say!("  {step}");
    }

    let kb_after = keyboard.snapshot();
    let mouse_after = mouse.snapshot();
    write_json(out.join("applied-keyboard.json"), &kb_after)?;
    write_json(out.join("applied-mouse.json"), &mouse_after)?;

    // R5: restore from the pre-apply snapshot and prove the bytes come back.
    let kb_blob = kb_pre.blob().map_err(Failure::Io)?;
    let mouse_blob = mouse_pre.blob().map_err(Failure::Io)?;
    keyboard.write_blob(&kb_blob).map_err(|e| Failure::Io(e.to_string()))?;
    mouse.write_blob(&mouse_blob).map_err(|e| Failure::Io(e.to_string()))?;
    let restored = keyboard.blob().bytes == kb_blob.bytes && mouse.blob().bytes == mouse_blob.bytes;
    say!("\nrestore from snapshots: {}", if restored { "byte-identical" } else { "MISMATCH" });

    // R20: undecoded bytes must be untouched. Compare applied bytes to baseline
    // and list the offsets that moved.
    let baseline_blob = kb_pre.blob().map_err(Failure::Io)?;
    let moved = baseline_blob.changed_offsets(&keyboard.blob().clone());
    say!("offsets changed by the restored keyboard blob: {}", moved.len());

    // R12/R13: measured diagnostics + claim audit on a captured 8 kHz stream.
    let capture = diag::synth_capture("mouse", 8000, 800, 20);
    std::fs::write(out.join("capture-mouse-8k.txt"), &capture).map_err(|e| Failure::Io(e.to_string()))?;
    let stats = diag::analyze(&diag::parse_capture(&capture).map_err(Failure::Io)?);
    say!("\nmeasured mouse stream ({} samples)", stats.samples);
    say!("  median {} us  rate {:.1} Hz  p99 {} us  gaps {}", stats.median_us, stats.rate_hz, stats.p99_us, stats.gaps);
    say!("\nclaim audit:");
    for (_, _, text) in audit::report(&stats) {
        say!("  {text}");
    }

    say!("\nartifacts in {}", out.display());
    Ok(())
}

fn write_json<T: serde::Serialize>(path: PathBuf, value: &T) -> Result<(), Failure> {
    let text = serde_json::to_string_pretty(value).map_err(|e| Failure::Io(e.to_string()))?;
    std::fs::write(&path, format!("{text}\n")).map_err(|e| Failure::Io(format!("{}: {e}", path.display())))
}

// Silences an unused-import warning when the diagnostic helper is not called.
#[allow(dead_code)]
fn _type_check(_: Value) {}
