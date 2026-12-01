//! Unified profiles: one object spanning both devices, applied atomically.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

use crate::devices::{actuation_offset, rapid_trigger_offset, Device, KeyState, Kind, Snapshot, KEY_COUNT};
use crate::hid::HidError;
use crate::layout::{Blob, Value};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardProfile {
    pub polling_hz: Option<u16>,
    pub socd: Option<String>,
    pub dead_band_mm: Option<f64>,
    /// applied to every key unless `per_key_actuation_mm` overrides it
    pub actuation_mm: Option<f64>,
    pub rapid_trigger_mm: Option<f64>,
    #[serde(default)]
    pub per_key_actuation_mm: BTreeMap<String, f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MouseProfile {
    pub dpi: Option<u16>,
    pub polling_hz: Option<u16>,
    pub lod: Option<String>,
    pub debounce_ms: Option<u8>,
    pub angle_snap: Option<bool>,
    pub profile_index: Option<u8>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub schema: String,
    pub name: String,
    #[serde(default)]
    pub keyboard: Option<KeyboardProfile>,
    #[serde(default)]
    pub mouse: Option<MouseProfile>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            schema: "vector.profile/1".to_string(),
            name: "untitled".to_string(),
            keyboard: None,
            mouse: None,
        }
    }
}

impl Profile {
    pub fn from_snapshots(name: &str, keyboard: Option<&Snapshot>, mouse: Option<&Snapshot>) -> Self {
        let keyboard = keyboard.map(|snap| KeyboardProfile {
            polling_hz: snap.fields.get("polling_hz").and_then(Value::as_u16),
            socd: snap.fields.get("socd").and_then(Value::as_str).map(str::to_string),
            dead_band_mm: snap.fields.get("dead_band_mm").and_then(Value::as_f64),
            actuation_mm: snap.keys.first().map(|k| k.actuation_mm),
            rapid_trigger_mm: snap.keys.first().map(|k| k.rapid_trigger_mm),
            per_key_actuation_mm: per_key_map(&snap.keys),
        });
        let mouse = mouse.map(|snap| MouseProfile {
            dpi: snap.fields.get("dpi").and_then(Value::as_u16),
            polling_hz: snap.fields.get("polling_hz").and_then(Value::as_u16),
            lod: snap.fields.get("lod").and_then(Value::as_str).map(str::to_string),
            debounce_ms: snap.fields.get("debounce_ms").and_then(Value::as_u8),
            angle_snap: snap.fields.get("angle_snap").and_then(|v| v.as_i64()).map(|v| v != 0),
            profile_index: snap.fields.get("profile").and_then(Value::as_u8),
        });
        Self {
            schema: "vector.profile/1".to_string(),
            name: name.to_string(),
            keyboard,
            mouse,
        }
    }

    /// Field-by-field differences, for the pre-apply diff view (R11).
    pub fn diff(&self, other: &Profile) -> Vec<String> {
        let mut out = Vec::new();
        diff_opt(&mut out, "keyboard.polling_hz", self.keyboard.as_ref().and_then(|k| k.polling_hz), other.keyboard.as_ref().and_then(|k| k.polling_hz));
        diff_opt(&mut out, "keyboard.socd", self.keyboard.as_ref().and_then(|k| k.socd.clone()), other.keyboard.as_ref().and_then(|k| k.socd.clone()));
        diff_opt(&mut out, "keyboard.dead_band_mm", self.keyboard.as_ref().and_then(|k| k.dead_band_mm), other.keyboard.as_ref().and_then(|k| k.dead_band_mm));
        diff_opt(&mut out, "keyboard.actuation_mm", self.keyboard.as_ref().and_then(|k| k.actuation_mm), other.keyboard.as_ref().and_then(|k| k.actuation_mm));
        diff_opt(&mut out, "keyboard.rapid_trigger_mm", self.keyboard.as_ref().and_then(|k| k.rapid_trigger_mm), other.keyboard.as_ref().and_then(|k| k.rapid_trigger_mm));
        diff_opt(&mut out, "mouse.dpi", self.mouse.as_ref().and_then(|m| m.dpi), other.mouse.as_ref().and_then(|m| m.dpi));
        diff_opt(&mut out, "mouse.polling_hz", self.mouse.as_ref().and_then(|m| m.polling_hz), other.mouse.as_ref().and_then(|m| m.polling_hz));
        diff_opt(&mut out, "mouse.lod", self.mouse.as_ref().and_then(|m| m.lod.clone()), other.mouse.as_ref().and_then(|m| m.lod.clone()));
        diff_opt(&mut out, "mouse.debounce_ms", self.mouse.as_ref().and_then(|m| m.debounce_ms), other.mouse.as_ref().and_then(|m| m.debounce_ms));
        diff_opt(&mut out, "mouse.angle_snap", self.mouse.as_ref().and_then(|m| m.angle_snap), other.mouse.as_ref().and_then(|m| m.angle_snap));
        out
    }

    /// Patch this profile onto a device's current bytes, leaving every byte we
    /// did not name untouched (R20).
    pub fn desired_blob(&self, device: &Device) -> Result<Blob, String> {
        let mut blob = device.blob().clone();
        match device.meta().kind {
            Kind::Keyboard => {
                let Some(kb) = &self.keyboard else {
                    return Ok(blob);
                };
                if let Some(rate) = kb.polling_hz {
                    blob.set(device.layout().field("polling_hz").unwrap(), &Value::Int(rate as i64))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(socd) = &kb.socd {
                    blob.set(device.layout().field("socd").unwrap(), &Value::Text(socd.clone()))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(dead) = kb.dead_band_mm {
                    blob.set(device.layout().field("dead_band_mm").unwrap(), &Value::Float(dead))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(act) = kb.actuation_mm {
                    for key in 0..KEY_COUNT {
                        put_centi(&mut blob, actuation_offset(key), act);
                    }
                }
                if let Some(rt) = kb.rapid_trigger_mm {
                    for key in 0..KEY_COUNT {
                        put_fiftieth(&mut blob, rapid_trigger_offset(key), rt);
                    }
                }
                for (index, mm) in &kb.per_key_actuation_mm {
                    let key: usize = index
                        .parse()
                        .map_err(|_| format!("per-key actuation key {index} is not an index"))?;
                    if key >= KEY_COUNT {
                        return Err(format!("per-key actuation index {key} is out of range"));
                    }
                    put_centi(&mut blob, actuation_offset(key), *mm);
                }
                blob.refresh_crc(device.layout());
                Ok(blob)
            }
            Kind::Mouse => {
                let Some(m) = &self.mouse else {
                    return Ok(blob);
                };
                if let Some(dpi) = m.dpi {
                    blob.set(device.layout().field("dpi").unwrap(), &Value::Int(dpi as i64))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(rate) = m.polling_hz {
                    blob.set(device.layout().field("polling_hz").unwrap(), &Value::Int(rate as i64))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(lod) = &m.lod {
                    blob.set(device.layout().field("lod").unwrap(), &Value::Text(lod.clone()))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(debounce) = m.debounce_ms {
                    blob.set(device.layout().field("debounce_ms").unwrap(), &Value::Int(debounce as i64))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(snap) = m.angle_snap {
                    blob.set(device.layout().field("angle_snap").unwrap(), &Value::Int(snap as i64))
                        .map_err(|e| e.to_string())?;
                }
                if let Some(index) = m.profile_index {
                    blob.set(device.layout().field("profile").unwrap(), &Value::Int(index as i64))
                        .map_err(|e| e.to_string())?;
                }
                blob.refresh_crc(device.layout());
                Ok(blob)
            }
            Kind::Unknown => Err("unknown device: refusing to build a write payload (R15)".to_string()),
        }
    }
}

fn put_centi(blob: &mut Blob, offset: usize, mm: f64) {
    let bytes = ((mm * 100.0).round() as u16).to_le_bytes();
    blob.bytes[offset] = bytes[0];
    blob.bytes[offset + 1] = bytes[1];
}

fn put_fiftieth(blob: &mut Blob, offset: usize, mm: f64) {
    let bytes = ((mm * 50.0).round() as u16).to_le_bytes();
    blob.bytes[offset] = bytes[0];
    blob.bytes[offset + 1] = bytes[1];
}

fn per_key_map(keys: &[KeyState]) -> BTreeMap<String, f64> {
    let mut map = BTreeMap::new();
    if keys.is_empty() {
        return map;
    }
    let baseline = keys[0].actuation_mm;
    for key in keys {
        if (key.actuation_mm - baseline).abs() > 1e-9 {
            map.insert(key.index.to_string(), key.actuation_mm);
        }
    }
    map
}

fn diff_opt<T: PartialEq + std::fmt::Debug>(out: &mut Vec<String>, label: &str, a: Option<T>, b: Option<T>) {
    if a != b {
        out.push(format!("{label}: {a:?} -> {b:?}"));
    }
}

#[derive(Debug)]
pub enum ApplyError {
    Hid(HidError),
    Refused(String),
    /// A write failed. `restored` says whether every device was pushed back to
    /// its pre-apply bytes; `false` means the user must restore from a snapshot.
    WriteFailed { device: String, error: HidError, restored: bool },
    /// A device rejected the write and the pre-apply state could not be pushed back.
    RollbackFailed { device: String, error: String },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::Hid(e) => write!(f, "{e}"),
            ApplyError::Refused(reason) => write!(f, "{reason}"),
            ApplyError::WriteFailed { device, error, restored } => write!(
                f,
                "{device} write failed: {error} ({} )",
                if *restored { "both devices restored from the pre-apply snapshot" } else { "restore incomplete — use the snapshot" }
            ),
            ApplyError::RollbackFailed { device, error } => {
                write!(f, "rollback failed on {device}: {error}")
            }
        }
    }
}

/// Push a device back to `pre`. Returns whether anything was written back.
fn restore(
    device: Option<&mut Device>,
    pre: Option<&Blob>,
    label: &str,
    steps: &mut Vec<String>,
) -> Result<bool, String> {
    match (device, pre) {
        (Some(dev), Some(bytes)) => {
            dev.write_blob(bytes).map_err(|e| e.to_string())?;
            steps.push(format!("{label} restored from pre-apply snapshot"));
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[derive(Debug)]
pub struct ApplyReport {
    pub ok: bool,
    pub duration_ms: u128,
    pub steps: Vec<String>,
    pub rolled_back: bool,
}

/// R10: all-or-nothing. Either both devices end up holding the profile, or both
/// are pushed back to the bytes they had before the first write.
pub fn apply_atomic(
    keyboard: Option<&mut Device>,
    mouse: Option<&mut Device>,
    profile: &Profile,
) -> Result<ApplyReport, ApplyError> {
    let started = Instant::now();
    let mut steps = Vec::new();

    let mut keyboard = keyboard;
    let mut mouse = mouse;

    if let Some(dev) = keyboard.as_deref() {
        if dev.read_only() {
            return Err(ApplyError::Refused(format!(
                "{} is read-only: {}",
                dev.meta().product,
                dev.meta().writable_reason
            )));
        }
    }
    if let Some(dev) = mouse.as_deref() {
        if dev.read_only() {
            return Err(ApplyError::Refused(format!(
                "{} is read-only: {}",
                dev.meta().product,
                dev.meta().writable_reason
            )));
        }
    }

    let keyboard_pre = keyboard.as_deref().map(|d| d.blob().clone());
    let mouse_pre = mouse.as_deref().map(|d| d.blob().clone());
    let keyboard_desired = match keyboard.as_deref() {
        Some(dev) => Some(profile.desired_blob(dev).map_err(ApplyError::Refused)?),
        None => None,
    };
    let mouse_desired = match mouse.as_deref() {
        Some(dev) => Some(profile.desired_blob(dev).map_err(ApplyError::Refused)?),
        None => None,
    };

    // keyboard first, then mouse: a mouse failure must undo the keyboard write
    if let Some(desired) = keyboard_desired.as_ref() {
        let outcome = match keyboard.as_deref_mut() {
            Some(dev) => dev.write_blob(desired),
            None => Ok(()),
        };
        if let Err(error) = outcome {
            steps.push(format!("keyboard write failed: {error}"));
            let restored = match restore(keyboard, keyboard_pre.as_ref(), "keyboard", &mut steps) {
                Ok(restored) => restored,
                Err(failure) => {
                    return Err(ApplyError::RollbackFailed {
                        device: "keyboard".to_string(),
                        error: failure,
                    })
                }
            };
            return Err(ApplyError::WriteFailed {
                device: "keyboard".to_string(),
                error,
                restored,
            });
        }
        steps.push("keyboard written and verified".to_string());
    }

    if let Some(desired) = mouse_desired.as_ref() {
        let outcome = match mouse.as_deref_mut() {
            Some(dev) => dev.write_blob(desired),
            None => Ok(()),
        };
        if let Err(error) = outcome {
            steps.push(format!("mouse write failed: {error}"));
            let mut failures = Vec::new();
            match restore(mouse, mouse_pre.as_ref(), "mouse", &mut steps) {
                Ok(_) => {}
                Err(failure) => failures.push(failure),
            }
            match restore(keyboard, keyboard_pre.as_ref(), "keyboard", &mut steps) {
                Ok(_) => {}
                Err(failure) => failures.push(failure),
            }
            if let Some(first) = failures.first() {
                return Err(ApplyError::RollbackFailed {
                    device: first.clone(),
                    error: error.to_string(),
                });
            }
            return Err(ApplyError::WriteFailed {
                device: "mouse".to_string(),
                error,
                restored: true,
            });
        }
        steps.push("mouse written and verified".to_string());
    }

    Ok(ApplyReport {
        ok: true,
        duration_ms: started.elapsed().as_millis(),
        steps,
        rolled_back: false,
    })
}

impl Value {
    pub fn as_u16(&self) -> Option<u16> {
        self.as_i64().and_then(|v| u16::try_from(v).ok())
    }

    pub fn as_u8(&self) -> Option<u8> {
        self.as_i64().and_then(|v| u8::try_from(v).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{sim_keyboard_blob, sim_mouse_blob, Snapshot};
    use crate::hid::SimDevice;

    fn sim_pair() -> (Device, Device) {
        let (kb, _) = SimDevice::new(0x1209, 0x0001, "SIM kb", "sim-1.0", sim_keyboard_blob());
        let (mouse, _) = SimDevice::new(0x1209, 0x0002, "SIM mouse", "sim-1.0", sim_mouse_blob());
        (
            Device::open(0x1209, 0x0001, "SIM kb", Box::new(kb)).unwrap(),
            Device::open(0x1209, 0x0002, "SIM mouse", Box::new(mouse)).unwrap(),
        )
    }

    fn game_profile() -> Profile {
        Profile {
            schema: "vector.profile/1".to_string(),
            name: "cs2".to_string(),
            keyboard: Some(KeyboardProfile {
                polling_hz: Some(8000),
                socd: Some("neutral".to_string()),
                dead_band_mm: Some(0.05),
                actuation_mm: Some(0.1),
                rapid_trigger_mm: Some(0.02),
                per_key_actuation_mm: BTreeMap::new(),
            }),
            mouse: Some(MouseProfile {
                dpi: Some(800),
                polling_hz: Some(2000),
                lod: Some("0.7".to_string()),
                debounce_ms: Some(2),
                angle_snap: Some(false),
                profile_index: Some(1),
            }),
        }
    }

    #[test]
    fn apply_writes_both_devices_and_verifies() {
        let (mut kb, mut mouse) = sim_pair();
        let report = apply_atomic(Some(&mut kb), Some(&mut mouse), &game_profile()).unwrap();
        assert!(report.ok);
        assert!(!report.rolled_back);
        assert_eq!(kb.snapshot().fields.get("polling_hz"), Some(&Value::Int(8000)));
        assert!((kb.snapshot().keys[0].actuation_mm - 0.1).abs() < 1e-9);
        assert_eq!(mouse.snapshot().fields.get("dpi"), Some(&Value::Int(800)));
        assert_eq!(mouse.snapshot().fields.get("lod").and_then(Value::as_str), Some("0.7"));
    }

    #[test]
    fn mouse_verify_failure_rolls_the_keyboard_back() {
        let (mut kb, mut mouse) = sim_pair();
        let kb_before = kb.blob().clone();
        // Accept the write, then report different bytes on read-back: the verify
        // step must catch it and undo the keyboard write that already landed.
        mouse.arm_faulty_read();
        let error = apply_atomic(Some(&mut kb), Some(&mut mouse), &game_profile()).unwrap_err();
        match error {
            ApplyError::WriteFailed { error: HidError::VerifyMismatch { .. }, restored, .. } => {
                assert!(restored, "rollback must be reported as restored")
            }
            other => panic!("expected a verified-write failure, got {other}"),
        }
        assert_eq!(kb.blob().bytes, kb_before.bytes);
    }

    #[test]
    fn read_only_device_refuses_before_any_write() {
        let (sim, _) = SimDevice::new(0x2E3C, 0xC366, "ET75PADHEARGB", "v1.0.7", sim_keyboard_blob());
        let mut kb = Device::open(0x2E3C, 0xC366, "ET75PADHEARGB", Box::new(sim)).unwrap();
        let error = apply_atomic(Some(&mut kb), None, &game_profile()).unwrap_err();
        assert!(matches!(error, ApplyError::Refused(_)));
        assert_eq!(kb.writes(), 0);
    }

    #[test]
    fn diff_reports_changed_fields_only() {
        let (kb, mouse) = sim_pair();
        let base = Profile::from_snapshots("base", Some(&kb.snapshot()), Some(&mouse.snapshot()));
        let mut other = base.clone();
        other.mouse.as_mut().unwrap().dpi = Some(3200);
        let diff = base.diff(&other);
        assert_eq!(diff.len(), 1);
        assert!(diff[0].contains("mouse.dpi"));
    }

    #[test]
    fn snapshot_to_profile_preserves_per_key_outliers() {
        let (mut kb, _) = sim_pair();
        kb.set_actuation(16, 0.35);
        let snap: Snapshot = kb.snapshot();
        let profile = Profile::from_snapshots("tuned", Some(&snap), None);
        let kbp = profile.keyboard.unwrap();
        assert_eq!(kbp.per_key_actuation_mm.get("16").copied(), Some(0.35));
    }
}
