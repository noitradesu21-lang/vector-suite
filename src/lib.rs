//! VECTOR Suite — host-side client for two closed-firmware HID devices.
//!
//! Scope guard rails from the PRD, enforced in code rather than in prose:
//!   * read-only until a firmware version has a verified layout (`FirmwareGate`)
//!   * snapshots before every write, byte-preserving for undecoded regions
//!   * all-or-nothing apply across both devices with rollback
//!   * measured diagnostics, never restated vendor claims

pub mod atk;
pub mod audit;
pub mod backend;
pub mod devices;
pub mod diag;
pub mod hid;
pub mod layout;
pub mod models;
pub mod pp;
pub mod profile;
