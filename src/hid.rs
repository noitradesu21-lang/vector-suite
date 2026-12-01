//! HID transport layer.
//!
//! Two implementations:
//!   * [`SimDevice`] — scripted device used by the demo and the test suite.
//!   * [`enumerate`] — real node discovery, read-only, libudev-free: it parses
//!     `/sys/class/hidraw/*/device/uevent` on Linux. Nothing here opens a node
//!     exclusively, so keystrokes and motion are never blocked (R16).
//!
//! `hidapi`-style backends for Windows/macOS plug in behind [`Transport`]; the
//! trait only needs a request/response exchange, so a native backend is a
//! drop-in later without touching device logic.

use std::cell::RefCell;
use std::rc::Rc;
use thiserror::Error;

pub const OP_READ_CONFIG: u8 = 0x01;
pub const OP_WRITE_CONFIG: u8 = 0x02;
pub const OP_READ_FIRMWARE: u8 = 0x03;

/// Report framing is still unverified (PRD §7 phase 0), so the opcode sits in
/// byte 0 and the payload follows, with no sequence/ack bytes invented.
pub const REPORT_PREFIX: usize = 1;

#[derive(Debug, Error, Clone, PartialEq)]
pub enum HidError {
    #[error("no such device: {0}")]
    NotFound(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("device rejected opcode 0x{opcode:02x}: {reason}")]
    Rejected { opcode: u8, reason: String },
    #[error("device timeout for opcode 0x{0:02x}")]
    Timeout(u8),
    #[error("device is read-only: {0}")]
    ReadOnly(String),
    #[error("write verification failed: expected {expected}, device has {actual}")]
    VerifyMismatch { expected: String, actual: String },
}

pub trait Transport {
    fn call(&mut self, opcode: u8, payload: &[u8]) -> Result<Vec<u8>, HidError>;
    fn describe(&self) -> String;
    fn write_count(&self) -> usize {
        0
    }
    /// Test hook: make the next read return different bytes than were written.
    fn arm_faulty_read(&mut self) {}
}

#[derive(Clone, Debug, Default)]
pub struct SimLog {
    pub writes: Vec<Vec<u8>>,
    pub reads: usize,
}

#[derive(Clone, Debug)]
pub struct SimDevice {
    pub vid: u16,
    pub pid: u16,
    pub product: String,
    blob: Vec<u8>,
    firmware: String,
    fail_write_after: Option<usize>,
    corrupt_next_read: bool,
    log: Rc<RefCell<SimLog>>,
}

impl SimDevice {
    pub fn new(
        vid: u16,
        pid: u16,
        product: &str,
        firmware: &str,
        blob: Vec<u8>,
    ) -> (Self, Rc<RefCell<SimLog>>) {
        let log = Rc::new(RefCell::new(SimLog::default()));
        (
            Self {
                vid,
                pid,
                product: product.to_string(),
                blob,
                firmware: firmware.to_string(),
                fail_write_after: None,
                corrupt_next_read: false,
                log: log.clone(),
            },
            log,
        )
    }

    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// Simulate a device that stops accepting writes after `n` accepted ones —
    /// the fault injection the rollback tests rely on.
    pub fn fail_write_after(&mut self, n: usize) {
        self.fail_write_after = Some(n);
    }

    /// Simulate a device that reports different bytes than were written.
    pub fn corrupt_next_read(&mut self) {
        self.corrupt_next_read = true;
    }
}

impl Transport for SimDevice {
    fn call(&mut self, opcode: u8, payload: &[u8]) -> Result<Vec<u8>, HidError> {
        match opcode {
            OP_READ_FIRMWARE => Ok(self.firmware.clone().into_bytes()),
            OP_READ_CONFIG => {
                self.log.borrow_mut().reads += 1;
                let mut out = self.blob.clone();
                if self.corrupt_next_read {
                    self.corrupt_next_read = false;
                    if let Some(byte) = out.last_mut() {
                        *byte ^= 0x01;
                    }
                }
                Ok(out)
            }
            OP_WRITE_CONFIG => {
                let accepted = {
                    let mut log = self.log.borrow_mut();
                    log.writes.push(payload.to_vec());
                    log.writes.len()
                };
                if let Some(limit) = self.fail_write_after {
                    if accepted > limit {
                        return Err(HidError::Rejected {
                            opcode,
                            reason: "simulated write failure".to_string(),
                        });
                    }
                }
                self.blob = payload.to_vec();
                Ok(vec![0x01])
            }
            other => Err(HidError::Rejected {
                opcode: other,
                reason: "unsupported opcode".to_string(),
            }),
        }
    }

    fn describe(&self) -> String {
        format!(
            "sim:{:04x}:{:04x} {} fw={}",
            self.vid, self.pid, self.product, self.firmware
        )
    }

    fn write_count(&self) -> usize {
        self.log.borrow().writes.len()
    }

    fn arm_faulty_read(&mut self) {
        self.corrupt_next_read = true;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidNode {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub name: Option<String>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

/// Read-only enumeration of HID nodes. Linux only for now; other platforms
/// return an empty list and say so, rather than pretending to support them.
pub fn enumerate() -> Vec<HidNode> {
    #[cfg(target_os = "linux")]
    {
        enumerate_linux()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
fn enumerate_linux() -> Vec<HidNode> {
    use std::fs;
    let mut nodes = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/hidraw") else {
        return nodes;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let uevent = entry.path().join("device/uevent");
        let Ok(text) = fs::read_to_string(&uevent) else {
            continue;
        };
        let mut vid = 0u16;
        let mut pid = 0u16;
        let mut product = None;
        let mut usage_page = None;
        let mut usage = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("HID_ID=") {
                // BUS:VID:PID in hex, e.g. 0003:00002E3C:0000C366
                let parts: Vec<&str> = rest.split(':').collect();
                if parts.len() == 3 {
                    vid = u16::from_str_radix(parts[1], 16).unwrap_or(0);
                    pid = u16::from_str_radix(parts[2], 16).unwrap_or(0);
                }
            } else if let Some(rest) = line.strip_prefix("HID_NAME=") {
                product = Some(rest.to_string());
            } else if let Some(rest) = line.strip_prefix("HID_USAGE_PAGE=") {
                usage_page = u16::from_str_radix(rest, 16).ok();
            } else if let Some(rest) = line.strip_prefix("HID_USAGE=") {
                usage = Some(
                    rest.parse::<u16>()
                        .ok()
                        .or_else(|| u16::from_str_radix(rest, 16).ok())
                        .unwrap_or(0),
                );
            }
        }
        nodes.push(HidNode {
            path: format!("/dev/{name}"),
            vid,
            pid,
            name: product,
            usage_page,
            usage,
        });
    }
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sim_rejects_writes_after_the_injected_limit() {
        let (mut dev, log) = SimDevice::new(0x1209, 0x0001, "kb", "sim-1.0", vec![0u8; 8]);
        dev.fail_write_after(1);
        assert!(dev.call(OP_WRITE_CONFIG, &[1, 2, 3]).is_ok());
        assert!(dev.call(OP_WRITE_CONFIG, &[4, 5, 6]).is_err());
        assert_eq!(log.borrow().writes.len(), 2);
    }

    #[test]
    fn sim_reports_the_firmware_string() {
        let (mut dev, _) = SimDevice::new(0x1209, 0x0001, "kb", "sim-9.9", vec![]);
        assert_eq!(dev.call(OP_READ_FIRMWARE, &[]).unwrap(), b"sim-9.9");
    }
}
