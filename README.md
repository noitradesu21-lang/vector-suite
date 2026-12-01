# VECTOR Suite (Rust)

Host-side client for the **Press Play ESSENTIAL75 HE** keyboard and the
**VortexSeries IGNIX Xtreme** mouse — the two-device, two-driver problem from the
PRD, solved in one offline binary.

```
# Linux build prerequisite: sudo apt-get install libudev-dev
cargo build --release
cargo test
./target/release/vector demo            # simulated pair, full workflow
./target/release/vector devices         # real HID enumeration (Linux, sysfs)
./target/release/vector devices                        # any HID device, any OS
./target/release/vector monitor --path /dev/hidraw3    # measure real report rate
./target/release/vector reports --path /dev/hidraw3    # dump raw input reports
./target/release/vector trace --vid 2E3C --pid C366    # record every keyboard read to a file
./target/release/vector measure capture.txt
sudo ./target/release/vector probe --path /dev/hidraw3   # read-only ATK handshake
```

## Using it with a device nobody has documented

`vector devices`, `vector monitor` and `vector reports` need no vendor protocol —
they work on any HID node on any OS. That is enough to:

- see what a mouse or keyboard actually presents (VID/PID, usage page, usage, product)
- measure its real report interval distribution instead of trusting "8000 Hz"
- dump raw input reports as hex, which is the raw material for a protocol write-up

Configuration read/write still requires per-device protocol knowledge, which is
what `protocol/` exists to record.

## Running on Windows

The release asset is a **console** tool — it has no window of its own, so a
double-click appears to do nothing. Open PowerShell (or cmd) in the download
folder and run it with a command:

```powershell
.\vector-0.1.1-windows-x64.exe demo
.\vector-0.1.1-windows-x64.exe devices
```

- Started with no arguments it prints the usage and waits for Enter, so the
  window stays readable.
- The binary links the C runtime **statically** (`-C target-feature=+crt-static`),
  so no Visual C++ redistributable is needed. Builds before 0.1.1 imported
  `VCRUNTIME140.dll` and refused to start on machines without it.
- Windows SmartScreen may warn about an unsigned executable: *More info* →
  *Run anyway*.
- If your shell blocks local executables, `Unblock-File .\vector-*.exe` first.

## What is real today

| Area | State |
|---|---|
| HID enumeration | real and cross-platform via hidapi: Windows HID API, macOS IOKit, Linux hidraw |
| Live measurement | real on any HID device, no vendor protocol needed: `vector monitor` |
| Config blob model | real: fixed-offset layout, CRC16-CCITT, unknown bytes preserved |
| Snapshot / restore | real, JSON, byte-exact |
| Unified profile + diff | real |
| All-or-nothing apply with rollback | real, verified by re-read, tested with injected failures |
| ATK framing | real: 64-byte reports, request-code matching, notice handling — recovered from the vendor bundle, `vector probe` implements it |
| Command tables | real: mouse and OEM id spaces quoted from the vendor tool, held as data |
| Config blob decode | real: DPI stages, current/max DPI, report rate, LOD from the vendor's own offsets |
| Diagnostics | real: interval histogram, median/p99, gap detection from captures |
| Claim audit | real: measured vs claimed, "not verified" when we cannot measure |
| Writing to shipping hardware | **refused by design** — no verified firmware layout yet |
| Windows/macOS HID backend | wired through hidapi; verified by CI on windows-latest and macos-latest |

## Why writes are refused

PRD §7 and R15: no protocol capture exists for either device, so nothing may be
written. `firmware_writable()` returns true only for the simulated firmware
(`sim-*`), which means the shipping keyboard PID `0x2E3C:0xC366` opens read-only
with an explicit reason in the UI/CLI.

## Layout of the code

```
src/layout.rs     blob + field map, CRC16, "never touch undecoded bytes"
src/hid.rs        Transport trait, simulator, sysfs enumeration
src/devices.rs    PID table as data, firmware gate, Device, snapshots
src/profile.rs    unified profile, diff, atomic apply + rollback
src/diag.rs       capture parser, histogram, rate/gap stats
src/audit.rs      vendor-claim verdicts
src/main.rs       CLI
protocol/*.md     phase-0 capture checklists (what must be measured first)
```
