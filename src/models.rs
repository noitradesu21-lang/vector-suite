//! Device identification from a vendor driver's own filter table.
//!
//! `data/atk-device-db.json` was extracted from ATK V HUB 2.3.75 (the vendor
//! tool supplied for this hardware family). It carries identity only — VID, PID,
//! usage page, usage, model slug — and no vendor code. It answers one question
//! the app previously could not: "what is this PID?". It says nothing about the
//! protocol, so the write gate stays shut.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct DbEntry {
    #[serde(rename = "vendorId")]
    pub vendor_id: u16,
    #[serde(rename = "productId")]
    pub product_id: u16,
    #[serde(rename = "usagePage")]
    pub usage_page: u16,
    pub usage: u16,
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default, rename = "deviceName")]
    pub device_name: Option<String>,
    #[serde(default, rename = "vendorIdHex")]
    pub vendor_id_hex: Option<String>,
    #[serde(default, rename = "productIdHex")]
    pub product_id_hex: Option<String>,
}

impl DbEntry {
    /// `keyboard`, `mouse`, or `unknown` for usage pages we do not recognise.
    pub fn family(&self) -> &'static str {
        match self.usage_page {
            0xFF01 | 0xFF1B => "keyboard",
            0xFFA0 | 0xFF02 => "mouse",
            _ => "unknown",
        }
    }

    pub fn label(&self) -> String {
        if let Some(name) = &self.device_name {
            return name.clone();
        }
        if let Some(kind) = &self.r#type {
            return kind.clone();
        }
        format!("{:04X}:{:04X}", self.vendor_id, self.product_id)
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct DeviceDb {
    pub schema: String,
    pub devices: Vec<DbEntry>,
}

static RAW_ATK: &str = include_str!("../data/atk-device-db.json");
static RAW_KEYBOARDS: &str = include_str!("../data/pressplay-device-db.json");
static PARSED_ATK: OnceLock<DeviceDb> = OnceLock::new();
static PARSED_KEYBOARDS: OnceLock<DeviceDb> = OnceLock::new();

/// Device table extracted from ATK V HUB (mice, gaming keyboards).
pub fn db() -> &'static DeviceDb {
    PARSED_ATK.get_or_init(|| {
        serde_json::from_str(RAW_ATK).expect("data/atk-device-db.json is embedded and must stay valid")
    })
}

/// Device table extracted from the Press Play online keyboard driver, which is a
/// multi-brand shell: 36 WebHID filters across five vendor ids, usage page
/// 0xFF1B, usage 1 or 0x91.
pub fn keyboard_db() -> &'static DeviceDb {
    PARSED_KEYBOARDS.get_or_init(|| {
        serde_json::from_str(RAW_KEYBOARDS)
            .expect("data/pressplay-device-db.json is embedded and must stay valid")
    })
}

/// Every embedded table, for the `models` listing.
pub fn all() -> Vec<(&'static str, &'static DeviceDb)> {
    vec![("atk-v-hub", db()), ("pressplay-keyboards", keyboard_db())]
}

/// Exact match on VID+PID. Several entries may differ only by usage page, so the
/// caller gets the first match; `entries_for` keeps all of them.
pub fn lookup(vendor_id: u16, product_id: u16) -> Option<&'static DbEntry> {
    db()
        .devices
        .iter()
        .find(|e| e.vendor_id == vendor_id && e.product_id == product_id)
        .or_else(|| {
            keyboard_db()
                .devices
                .iter()
                .find(|e| e.vendor_id == vendor_id && e.product_id == product_id)
        })
}

pub fn entries_for(vendor_id: u16, product_id: u16) -> Vec<&'static DbEntry> {
    db()
        .devices
        .iter()
        .filter(|e| e.vendor_id == vendor_id && e.product_id == product_id)
        .collect()
}

pub fn vendor_label(vendor_id: u16) -> &'static str {
    match vendor_id {
        0x373B => "ATK / VXE",
        0x1A81 => "Holtek (OEM bridge)",
        0x3554 => "OEM bridge",
        0x5249 => "OEM bridge",
        0xF055 => "OEM bridge",
        _ => "unknown vendor",
    }
}

pub fn count() -> usize {
    db().devices.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_db_parses_and_is_not_empty() {
        assert_eq!(db().schema, "vector.device-db/1");
        assert!(count() > 50, "expected the extracted table, got {}", count());
    }

    #[test]
    fn known_mouse_pid_resolves() {
        let entry = lookup(0x373B, 0x1020).expect("ATK r1 entry");
        assert_eq!(entry.family(), "mouse");
        assert_eq!(entry.label(), "r1");
    }

    #[test]
    fn known_keyboard_pid_resolves() {
        let entry = lookup(0x1A81, 0x2075).expect("ATK75 entry");
        assert_eq!(entry.family(), "keyboard");
        assert_eq!(entry.label(), "ATK75");
    }

    #[test]
    fn the_target_keyboard_is_in_the_pressplay_table() {
        let entry = keyboard_db()
            .devices
            .iter()
            .find(|e| e.vendor_id == 0x2E3C && e.product_id == 0xC366)
            .expect("ESSENTIAL75 HE filter");
        assert_eq!(entry.usage_page, 0xFF1B);
        assert_eq!(entry.usage, 0x91);
        assert_eq!(entry.family(), "keyboard");
    }

    #[test]
    fn every_pressplay_filter_is_on_usage_page_ff1b() {
        assert!(keyboard_db()
            .devices
            .iter()
            .all(|e| e.usage_page == 0xFF1B));
        assert!(keyboard_db().devices.len() > 20);
    }

    #[test]
    fn lookup_spans_both_tables() {
        assert!(lookup(0x373B, 0x1020).is_some()); // ATK mouse
        assert!(lookup(0x2E3C, 0xC366).is_some()); // Press Play keyboard
    }

    #[test]
    fn unknown_pid_does_not_invent_a_model() {
        assert!(lookup(0xDEAD, 0xBEEF).is_none());
        assert_eq!(vendor_label(0xDEAD), "unknown vendor");
    }

    #[test]
    fn the_prd_device_names_are_absent_from_this_table() {
        // Honesty guard: the ATK/VXE table does not contain the IGNIX branding, so
        // nothing in the app may claim that match.
        let hits: Vec<_> = db()
            .devices
            .iter()
            .filter(|e| e.label().to_lowercase().contains("ignix"))
            .collect();
        assert!(hits.is_empty());
    }
}
