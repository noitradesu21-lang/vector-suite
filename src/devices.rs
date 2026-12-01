//! Device identity, capability gating and snapshot/restore primitives.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::hid::{self, HidError, Transport};
use crate::models;
use crate::layout::{Blob, Field, FieldKind, Layout, Value};

pub const KEY_COUNT: usize = 81;
pub const KEY_TABLE_OFFSET: usize = 16;
pub const KEY_STRIDE: usize = 4; // actuation u16 (0.01 mm) + rapid trigger u16 (0.02 mm)

pub const KEYBOARD_LAYOUT: Layout = Layout {
    id: "pp-ess75he-v0",
    // 16-byte header + 81 keys x 4 bytes + 2-byte CRC
    size: 342,
    crc_offset: Some(340),
    fields: &[
        Field { name: "firmware", offset: 0, kind: FieldKind::Ascii(8) },
        Field { name: "polling_hz", offset: 8, kind: FieldKind::U16Le },
        Field { name: "socd", offset: 10, kind: FieldKind::Enum(&["off", "last", "neutral", "first"]) },
        Field { name: "dead_band_mm", offset: 11, kind: FieldKind::CentiMm },
        Field { name: "key_count", offset: 13, kind: FieldKind::U8 },
    ],
};

pub const MOUSE_LAYOUT: Layout = Layout {
    id: "ignix-x-v0",
    size: 32,
    crc_offset: Some(30),
    fields: &[
        Field { name: "firmware", offset: 0, kind: FieldKind::Ascii(8) },
        Field { name: "dpi", offset: 8, kind: FieldKind::U16Le },
        Field { name: "polling_hz", offset: 10, kind: FieldKind::U16Le },
        Field { name: "lod", offset: 12, kind: FieldKind::Enum(&["0.7", "1.0", "2.0"]) },
        Field { name: "debounce_ms", offset: 13, kind: FieldKind::U8 },
        Field { name: "profile", offset: 14, kind: FieldKind::U8 },
        Field { name: "angle_snap", offset: 15, kind: FieldKind::U8 },
    ],
};

pub fn actuation_offset(key: usize) -> usize {
    KEY_TABLE_OFFSET + key * KEY_STRIDE
}

pub fn rapid_trigger_offset(key: usize) -> usize {
    actuation_offset(key) + 2
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Keyboard,
    Mouse,
    Unknown,
}

impl Kind {
    pub fn layout(self) -> Option<&'static Layout> {
        match self {
            Kind::Keyboard => Some(&KEYBOARD_LAYOUT),
            Kind::Mouse => Some(&MOUSE_LAYOUT),
            Kind::Unknown => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Keyboard => "keyboard",
            Kind::Mouse => "mouse",
            Kind::Unknown => "unknown",
        }
    }
}

pub struct PidEntry {
    pub vid: u16,
    pub pid: u16,
    pub kind: Kind,
    pub product: &'static str,
    pub note: &'static str,
    pub simulated: bool,
}

/// PID table as data (R-8): the keyboard shell is shared across brands, so an
/// entry only means "this is a keyboard in that family", never "we know its
/// layout". Unknown PIDs fall through to [`Kind::Unknown`] and stay read-only.
pub const PID_MAP: &[PidEntry] = &[
    PidEntry {
        vid: 0x2E3C,
        pid: 0xC366,
        kind: Kind::Keyboard,
        product: "ET75PADHEARGB",
        note: "Press Play ESSENTIAL75 HE, confirmed in he.pressplayid.com app.js",
        simulated: false,
    },
    PidEntry {
        vid: 0x1209,
        pid: 0x0001,
        kind: Kind::Keyboard,
        product: "VECTOR SIM keyboard",
        note: "simulated device, pid.codes test VID",
        simulated: true,
    },
    PidEntry {
        vid: 0x1209,
        pid: 0x0002,
        kind: Kind::Mouse,
        product: "VECTOR SIM IGNIX",
        note: "simulated device, pid.codes test VID",
        simulated: true,
    },
];

pub fn classify(vid: u16, pid: u16) -> Option<&'static PidEntry> {
    PID_MAP.iter().find(|e| e.vid == vid && e.pid == pid)
}

/// Only firmware we have a verified layout for may be written. Real hardware
/// has none yet (PRD §7: the capture corpus does not exist), so every shipping
/// PID is read-only until someone does the phase-0 work.
pub fn firmware_writable(entry: &PidEntry, firmware: &str) -> bool {
    if !entry.simulated {
        return false;
    }
    firmware.starts_with("sim-")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMeta {
    pub kind: Kind,
    pub vid: u16,
    pub pid: u16,
    pub product: String,
    pub firmware: String,
    pub layout_id: String,
    pub transport: String,
    pub writable: bool,
    pub writable_reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct KeyState {
    pub index: usize,
    pub actuation_mm: f64,
    pub rapid_trigger_mm: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub schema: String,
    pub captured_at_unix_ms: u64,
    pub device: DeviceMeta,
    pub fields: BTreeMap<String, Value>,
    #[serde(default)]
    pub keys: Vec<KeyState>,
    pub crc_ok: bool,
    pub raw_hex: String,
}

impl Snapshot {
    pub fn blob(&self) -> Result<Blob, String> {
        let bytes = decode_hex(&self.raw_hex)?;
        Ok(Blob::new(bytes))
    }
}

pub fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() % 2 != 0 {
        return Err("hex string has an odd number of digits".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bytes = clean.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let pair = std::str::from_utf8(&bytes[i..i + 2]).map_err(|e| e.to_string())?;
        out.push(u8::from_str_radix(pair, 16).map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct Device {
    meta: DeviceMeta,
    layout: &'static Layout,
    transport: Box<dyn Transport>,
    blob: Blob,
}

impl Device {
    pub fn open(
        vid: u16,
        pid: u16,
        product: impl Into<String>,
        transport: Box<dyn Transport>,
    ) -> Result<Self, HidError> {
        let mut product: String = product.into();
        let entry = classify(vid, pid);
        let table_model = models::lookup(vid, pid);
        let kind = match (entry.map(|e| e.kind), table_model) {
            (Some(kind), _) => kind,
            (None, Some(model)) if model.family() == "keyboard" => Kind::Keyboard,
            (None, Some(model)) if model.family() == "mouse" => Kind::Mouse,
            _ => Kind::Unknown,
        };
        if let Some(model) = table_model {
            if product.trim().is_empty() {
                product = model.label();
            }
        }
        let mut transport = transport;
        let firmware = String::from_utf8_lossy(&transport.call(hid::OP_READ_FIRMWARE, &[])?)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        let layout: &'static Layout = kind.layout().unwrap_or(&KEYBOARD_LAYOUT);
        let bytes = transport.call(hid::OP_READ_CONFIG, &[])?;
        if bytes.len() != layout.size {
            return Err(HidError::Rejected {
                opcode: hid::OP_READ_CONFIG,
                reason: format!(
                    "expected {} bytes for layout {}, got {}",
                    layout.size,
                    layout.id,
                    bytes.len()
                ),
            });
        }
        let writable = match entry {
            Some(e) => firmware_writable(e, &firmware),
            None => false,
        };
        let writable_reason = match entry {
            None if table_model.is_some() => format!(
                "identified from the ATK V HUB device table ({}), but its protocol has not been captured, so writes stay closed (R15)",
                table_model.map(|m| m.label()).unwrap_or_default()
            ),
            None => "unknown PID: no layout, read-only by policy (R15)".to_string(),
            Some(e) if !e.simulated => format!(
                "firmware {firmware} has no verified layout; writes are refused until the phase-0 capture exists (R15)"
            ),
            Some(_) if !firmware.starts_with("sim-") => {
                format!("firmware {firmware} is not in the supported matrix")
            }
            Some(_) => "simulated device with a verified layout".to_string(),
        };
        Ok(Self {
            meta: DeviceMeta {
                kind,
                vid,
                pid,
                product,
                firmware,
                layout_id: layout.id.to_string(),
                transport: transport.describe(),
                writable,
                writable_reason,
            },
            layout,
            transport,
            blob: Blob::new(bytes),
        })
    }

    pub fn meta(&self) -> &DeviceMeta {
        &self.meta
    }

    pub fn layout(&self) -> &'static Layout {
        self.layout
    }

    pub fn blob(&self) -> &Blob {
        &self.blob
    }

    pub fn read_only(&self) -> bool {
        !self.meta.writable
    }

    pub fn writes(&self) -> usize {
        self.transport.write_count()
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut fields = BTreeMap::new();
        for field in self.layout.fields {
            if let Ok(value) = self.blob.get(field) {
                fields.insert(field.name.to_string(), value);
            }
        }
        let keys = if self.meta.kind == Kind::Keyboard {
            (0..KEY_COUNT)
                .map(|index| KeyState {
                    index,
                    actuation_mm: self.key_actuation(index),
                    rapid_trigger_mm: self.key_rapid_trigger(index),
                })
                .collect()
        } else {
            Vec::new()
        };
        Snapshot {
            schema: "vector.snapshot/1".to_string(),
            captured_at_unix_ms: now_unix_ms(),
            device: self.meta.clone(),
            fields,
            keys,
            crc_ok: self.blob.crc_ok(self.layout),
            raw_hex: self.blob.hex(),
        }
    }

    fn key_actuation(&self, key: usize) -> f64 {
        let offset = actuation_offset(key);
        u16::from_le_bytes([self.blob.bytes[offset], self.blob.bytes[offset + 1]]) as f64 / 100.0
    }

    fn key_rapid_trigger(&self, key: usize) -> f64 {
        let offset = rapid_trigger_offset(key);
        u16::from_le_bytes([self.blob.bytes[offset], self.blob.bytes[offset + 1]]) as f64 / 50.0
    }

    pub fn set_field(&mut self, name: &str, value: Value) -> Result<(), String> {
        let field = self
            .layout
            .field(name)
            .ok_or_else(|| format!("layout {} has no field {name}", self.layout.id))?;
        self.blob.set(field, &value).map_err(|e| e.to_string())
    }

    pub fn set_actuation(&mut self, key: usize, mm: f64) {
        let offset = actuation_offset(key);
        let raw = (mm * 100.0).round() as u16;
        let bytes = raw.to_le_bytes();
        self.blob.bytes[offset] = bytes[0];
        self.blob.bytes[offset + 1] = bytes[1];
    }

    pub fn set_rapid_trigger(&mut self, key: usize, mm: f64) {
        let offset = rapid_trigger_offset(key);
        let raw = (mm * 50.0).round() as u16;
        let bytes = raw.to_le_bytes();
        self.blob.bytes[offset] = bytes[0];
        self.blob.bytes[offset + 1] = bytes[1];
    }

    /// R4: write a full blob, then prove the device holds it by re-reading.
    pub fn write_blob(&mut self, blob: &Blob) -> Result<(), HidError> {
        if self.read_only() {
            return Err(HidError::ReadOnly(self.meta.writable_reason.clone()));
        }
        if blob.len() != self.layout.size {
            return Err(HidError::Rejected {
                opcode: hid::OP_WRITE_CONFIG,
                reason: format!("blob is {} bytes, layout needs {}", blob.len(), self.layout.size),
            });
        }
        let mut out = blob.clone();
        out.refresh_crc(self.layout);
        self.transport.call(hid::OP_WRITE_CONFIG, &out.bytes)?;
        let readback = self.transport.call(hid::OP_READ_CONFIG, &[])?;
        if readback != out.bytes {
            return Err(HidError::VerifyMismatch {
                expected: out.hex(),
                actual: Blob::new(readback).hex(),
            });
        }
        self.blob = out;
        Ok(())
    }

    /// Test/diagnostic hook: arm a device that reports back bytes other than the
    /// ones written, so the verification step can be exercised.
    pub fn arm_faulty_read(&mut self) {
        self.transport.arm_faulty_read();
    }

    pub fn reread(&mut self) -> Result<Blob, HidError> {
        let bytes = self.transport.call(hid::OP_READ_CONFIG, &[])?;
        self.blob = Blob::new(bytes.clone());
        Ok(Blob::new(bytes))
    }
}

/// Build the demo/test blobs: known fields set, everything else a fixed
/// non-zero pattern so any accidental "rewrite the whole struct" bug shows up
/// as a byte diff.
pub fn sim_keyboard_blob() -> Vec<u8> {
    let mut blob = Blob::new(pattern(KEYBOARD_LAYOUT.size));
    blob.set(KEYBOARD_LAYOUT.field("firmware").unwrap(), &Value::Text("sim-1.0".to_string())).unwrap();
    blob.set(KEYBOARD_LAYOUT.field("polling_hz").unwrap(), &Value::Int(1000)).unwrap();
    blob.set(KEYBOARD_LAYOUT.field("socd").unwrap(), &Value::Text("last".to_string())).unwrap();
    blob.set(KEYBOARD_LAYOUT.field("dead_band_mm").unwrap(), &Value::Float(0.1)).unwrap();
    blob.set(KEYBOARD_LAYOUT.field("key_count").unwrap(), &Value::Int(KEY_COUNT as i64)).unwrap();
    for key in 0..KEY_COUNT {
        let aa = actuation_offset(key);
        let rt = rapid_trigger_offset(key);
        let act = (1.70f64 * 100.0).round() as u16;
        let rtv = (0.10f64 * 50.0).round() as u16;
        blob.bytes[aa..aa + 2].copy_from_slice(&act.to_le_bytes());
        blob.bytes[rt..rt + 2].copy_from_slice(&rtv.to_le_bytes());
    }
    blob.refresh_crc(&KEYBOARD_LAYOUT);
    blob.bytes
}

pub fn sim_mouse_blob() -> Vec<u8> {
    let mut blob = Blob::new(pattern(MOUSE_LAYOUT.size));
    blob.set(MOUSE_LAYOUT.field("firmware").unwrap(), &Value::Text("sim-1.0".to_string())).unwrap();
    blob.set(MOUSE_LAYOUT.field("dpi").unwrap(), &Value::Int(800)).unwrap();
    blob.set(MOUSE_LAYOUT.field("polling_hz").unwrap(), &Value::Int(1000)).unwrap();
    blob.set(MOUSE_LAYOUT.field("lod").unwrap(), &Value::Text("1.0".to_string())).unwrap();
    blob.set(MOUSE_LAYOUT.field("debounce_ms").unwrap(), &Value::Int(4)).unwrap();
    blob.set(MOUSE_LAYOUT.field("profile").unwrap(), &Value::Int(1)).unwrap();
    blob.set(MOUSE_LAYOUT.field("angle_snap").unwrap(), &Value::Int(0)).unwrap();
    blob.refresh_crc(&MOUSE_LAYOUT);
    blob.bytes
}

fn pattern(size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| (i as u8).wrapping_mul(7).wrapping_add(3))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hid::SimDevice;

    fn sim_keyboard() -> (Device, std::rc::Rc<std::cell::RefCell<hid::SimLog>>) {
        let (sim, log) = SimDevice::new(0x1209, 0x0001, "SIM kb", "sim-1.0", sim_keyboard_blob());
        let dev = Device::open(0x1209, 0x0001, "SIM kb", Box::new(sim)).unwrap();
        (dev, log)
    }

    #[test]
    fn unknown_pid_is_read_only() {
        let (sim, _) = SimDevice::new(0xBEEF, 0x0001, "mystery", "1.0", sim_keyboard_blob());
        let mut dev = Device::open(0xBEEF, 0x0001, "mystery", Box::new(sim)).unwrap();
        assert_eq!(dev.meta().kind, Kind::Unknown);
        assert!(dev.read_only());
        let blob = dev.blob().clone();
        let err = dev.write_blob(&blob).unwrap_err();
        assert!(matches!(err, HidError::ReadOnly(_)));
    }

    #[test]
    fn real_hardware_firmware_is_read_only() {
        // The shipping keyboard PID has no verified layout, so it must never write.
        let (sim, _) = SimDevice::new(0x2E3C, 0xC366, "ET75PADHEARGB", "v1.0.7", sim_keyboard_blob());
        let dev = Device::open(0x2E3C, 0xC366, "ET75PADHEARGB", Box::new(sim)).unwrap();
        assert!(dev.read_only());
        assert!(dev.meta().writable_reason.contains("verified layout"));
    }

    #[test]
    fn snapshot_round_trips_through_hex() {
        let (dev, _) = sim_keyboard();
        let snap = dev.snapshot();
        let blob = snap.blob().unwrap();
        assert_eq!(blob.bytes, dev.blob().bytes);
        assert!(snap.crc_ok);
        assert_eq!(snap.keys.len(), KEY_COUNT);
        assert!((snap.keys[0].actuation_mm - 1.7).abs() < 1e-9);
    }

    #[test]
    fn write_verifies_readback() {
        let (mut dev, _) = sim_keyboard();
        dev.set_field("polling_hz", Value::Int(8000)).unwrap();
        let blob = dev.blob().clone();
        dev.write_blob(&blob).unwrap();
        assert_eq!(dev.writes(), 1);
        assert_eq!(
            dev.snapshot().fields.get("polling_hz"),
            Some(&Value::Int(8000))
        );
    }
}
