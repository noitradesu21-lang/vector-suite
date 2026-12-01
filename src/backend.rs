//! Cross-platform HID access.
//!
//! One backend for every OS: `hidapi` speaks hidraw on Linux, the Windows HID
//! API on Windows and IOKit on macOS. Nothing here takes a device exclusively,
//! and nothing here needs a vendor protocol — this is what makes the app usable
//! with an arbitrary mouse or keyboard.
//!
//! Reader note: a HID node only emits input reports while the device is being
//! used, so `monitor` asks the user to move the mouse or type.

use crate::atk::{Line, REPORT_SIZE};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidNode {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub product: Option<String>,
    pub manufacturer: Option<String>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
    pub interface: i32,
}

impl HidNode {
    pub fn label(&self) -> String {
        self.product
            .clone()
            .or_else(|| self.manufacturer.clone())
            .unwrap_or_else(|| format!("{:04X}:{:04X}", self.vid, self.pid))
    }
}

/// First node matching an optional vendor/product filter. Used by the CLI so a
/// user never has to paste a Windows device path (which contains `&` and needs
/// quoting).
pub fn pick(nodes: &[HidNode], vid: Option<u16>, pid: Option<u16>) -> Option<&HidNode> {
    nodes
        .iter()
        .find(|n| vid.map(|v| n.vid == v).unwrap_or(true) && pid.map(|p| n.pid == p).unwrap_or(true))
}

pub fn enumerate() -> Result<Vec<HidNode>, String> {
    let api = hidapi::HidApi::new().map_err(|e| format!("HID init failed: {e}"))?;
    let mut nodes: Vec<HidNode> = api
        .device_list()
        .map(|info| HidNode {
            path: info.path().to_string_lossy().to_string(),
            vid: info.vendor_id(),
            pid: info.product_id(),
            product: info.product_string().map(str::to_string),
            manufacturer: info.manufacturer_string().map(str::to_string),
            usage_page: Some(info.usage_page()),
            usage: Some(info.usage()),
            interface: info.interface_number(),
        })
        .collect();
    nodes.sort_by(|a, b| (a.vid, a.pid, &a.path).cmp(&(b.vid, b.pid, &b.path)));
    Ok(nodes)
}

/// An open HID node driven as a request/response line.
pub struct HidLine {
    device: hidapi::HidDevice,
    path: String,
}

impl HidLine {
    pub fn open(path: &str) -> Result<Self, String> {
        let api = hidapi::HidApi::new().map_err(|e| format!("HID init failed: {e}"))?;
        let device = api.open_path(&std::ffi::CString::new(path).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{path}: {e}"))?;
        let _ = device.set_blocking_mode(false);
        Ok(Self {
            device,
            path: path.to_string(),
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

impl Line for HidLine {
    fn send(&mut self, report: &[u8; REPORT_SIZE]) -> std::io::Result<()> {
        // hidapi expects the report id as byte 0; the vendor framing uses id 0.
        let mut buf = vec![0u8; REPORT_SIZE + 1];
        buf[1..].copy_from_slice(report);
        self.device
            .write(&buf)
            .map(|_| ())
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    fn recv(&mut self, timeout_ms: u64) -> std::io::Result<Option<Vec<u8>>> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut buf = [0u8; REPORT_SIZE];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = remaining.min(Duration::from_millis(100)).as_millis() as i32;
            match self.device.read_timeout(&mut buf, wait.max(1)) {
                Ok(0) => {}
                Ok(n) => return Ok(Some(buf[..n.min(REPORT_SIZE)].to_vec())),
                Err(e) => return Err(std::io::Error::other(e.to_string())),
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumeration_is_callable_and_ordered() {
        // No assertions about device presence: CI machines have none, this just
        // proves the backend initialises and returns a sorted list.
        match enumerate() {
            Ok(nodes) => {
                let mut sorted = nodes.clone();
                sorted.sort_by(|a, b| (a.vid, a.pid, &a.path).cmp(&(b.vid, b.pid, &b.path)));
                assert_eq!(nodes, sorted);
            }
            Err(e) => panic!("hidapi failed to initialise: {e}"),
        }
    }

    #[test]
    fn pick_filters_by_vid_and_pid() {
        let nodes = vec![
            HidNode {
                path: "/dev/hidraw0".into(),
                vid: 0x2E3C,
                pid: 0xC366,
                product: Some("kb".into()),
                manufacturer: None,
                usage_page: Some(0xFF1B),
                usage: Some(0x91),
                interface: 0,
            },
            HidNode {
                path: "/dev/hidraw1".into(),
                vid: 0x373B,
                pid: 0x1020,
                product: Some("mouse".into()),
                manufacturer: None,
                usage_page: Some(0xFFA0),
                usage: Some(2),
                interface: 0,
            },
        ];
        assert_eq!(pick(&nodes, Some(0x373B), None).unwrap().path, "/dev/hidraw1");
        assert_eq!(pick(&nodes, None, Some(0xC366)).unwrap().path, "/dev/hidraw0");
        assert_eq!(pick(&nodes, Some(0x2E3C), Some(0xC366)).unwrap().path, "/dev/hidraw0");
        assert!(pick(&nodes, Some(0xDEAD), None).is_none());
    }

    #[test]
    fn label_falls_back_to_vid_pid() {
        let node = HidNode {
            path: "/dev/null".into(),
            vid: 0x2E3C,
            pid: 0xC366,
            product: None,
            manufacturer: None,
            usage_page: Some(0xFF1B),
            usage: Some(0x91),
            interface: 0,
        };
        assert_eq!(node.label(), "2E3C:C366");
    }
}
