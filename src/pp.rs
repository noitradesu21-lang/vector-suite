//! Press Play keyboard protocol, recovered from `he.pressplayid.com/app.js`.
//!
//! Lower layers are observed facts; the 63-byte packet layout is quoted from the
//! driver's own code:
//!
//! ```text
//! app.js                                    framing here
//! const e = new Uint8Array(63); e[0]=13;    command id in byte 0
//! (s[2] << 8 | s[3]) == 1                   status echo the driver waits for
//! n[4]                                      payload length in the reply
//! n.slice(5, 5 + n[4])                      payload bytes
//! sendReport(0, packet)                     report id 0, 63 bytes of data
//! ```
//!
//! Only the identification commands are implemented, and only they are sent.
//! Configuration commands are not in this file because their semantics are not
//! verified — writing an unknown field is how devices get bricked.

pub const PACKET_SIZE: usize = 63;
pub const PAYLOAD_OFFSET: usize = 5;

/// Command ids quoted from `_readProductInfo` / `_readSerialNumber` / heartbeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Heartbeat = 1,
    IdentifyProduct = 13,
    IdentifySerialNumber = 21,
}

impl Command {
    pub fn id(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Command::Heartbeat => "heartbeat",
            Command::IdentifyProduct => "identifyProduct",
            Command::IdentifySerialNumber => "identifySerialNumber",
        }
    }
}

/// Build the report body for a command: 63 data bytes, id in byte 0.
pub fn packet(command: Command) -> [u8; PACKET_SIZE] {
    let mut out = [0u8; PACKET_SIZE];
    out[0] = command.id();
    out
}

/// Status code the driver checks before reading a payload.
pub fn status(reply: &[u8]) -> u16 {
    if reply.len() < 4 {
        return 0;
    }
    u16::from_be_bytes([reply[2], reply[3]])
}

/// Payload length declared in the reply header.
pub fn payload_len(reply: &[u8]) -> Option<usize> {
    reply.get(4).map(|v| *v as usize)
}

/// Slice the declared payload out of a reply, refusing impossible lengths.
pub fn payload(reply: &[u8]) -> Option<&[u8]> {
    let len = payload_len(reply)?;
    let start = PAYLOAD_OFFSET;
    let end = start.checked_add(len)?;
    reply.get(start..end)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductInfo {
    /// raw comma-separated string the firmware returns
    pub raw: String,
    /// fifth field, the product name the driver shows
    pub product: Option<String>,
}

/// `_readProductInfo`: payload is ASCII, comma separated, product name is field 4.
pub fn parse_product(reply: &[u8]) -> Option<ProductInfo> {
    let bytes = payload(reply)?;
    let text = String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .trim()
        .to_string();
    if text.is_empty() {
        return None;
    }
    let product = text.split(',').nth(4).map(|s| s.trim().to_string());
    Some(ProductInfo { raw: text, product })
}

/// `_readSerialNumber`: payload is the serial, NUL padded.
pub fn parse_serial(reply: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(payload(reply)?)
        .trim_end_matches('\0')
        .trim()
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; PACKET_SIZE];
        let s = status.to_be_bytes();
        out[2] = s[0];
        out[3] = s[1];
        out[4] = payload.len() as u8;
        out[PAYLOAD_OFFSET..PAYLOAD_OFFSET + payload.len()].copy_from_slice(payload);
        out
    }

    #[test]
    fn product_packet_puts_the_command_first() {
        let p = packet(Command::IdentifyProduct);
        assert_eq!(p.len(), PACKET_SIZE);
        assert_eq!(p[0], 13);
        assert!(p[1..].iter().all(|b| *b == 0));
    }

    #[test]
    fn command_ids_match_the_driver() {
        assert_eq!(Command::Heartbeat.id(), 1);
        assert_eq!(Command::IdentifySerialNumber.id(), 21);
    }

    #[test]
    fn product_reply_decodes_fifth_field() {
        let raw = b"vendor,family,layout,hwid,ESSENTIAL75 HE,1.0.3";
        let parsed = parse_product(&reply(1, raw)).unwrap();
        assert_eq!(parsed.product.as_deref(), Some("ESSENTIAL75 HE"));
        assert!(parsed.raw.ends_with("1.0.3"));
    }

    #[test]
    fn serial_reply_strips_nul_padding() {
        let mut raw = b"SN-0001".to_vec();
        raw.extend_from_slice(&[0, 0, 0]);
        assert_eq!(parse_serial(&reply(1, &raw)).as_deref(), Some("SN-0001"));
    }

    #[test]
    fn impossible_length_is_refused() {
        let mut r = reply(1, b"abc");
        r[4] = 200; // claims more payload than the packet holds
        assert!(payload(&r).is_none());
        assert!(parse_product(&r).is_none());
    }

    #[test]
    fn status_is_big_endian() {
        assert_eq!(status(&reply(1, b"")), 1);
    }
}

/// Read-only configuration requests, quoted from the driver's own methods:
/// `readPollRate` (`i[0]=33,i[4]=1,i[5]=9`), `getSleepTimer` (`e[0]=20,e[1]=2`),
/// `getTriggerConfig` (`d[0]=33,d[4]=24,d[5]=4`) and `readDeadBand` (`n[0]=38,n[1]=0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    PollRate,
    SleepTimer,
    TriggerConfig,
    DeadBand,
    /// One key's trigger record. The driver addresses keys as row = index / 22,
    /// col = index % 22 (`readTriggerData`).
    TriggerKey { index: u16 },
}

impl Read {
    pub fn name(self) -> &'static str {
        match self {
            Read::PollRate => "pollRate",
            Read::SleepTimer => "sleepTimer",
            Read::TriggerConfig => "triggerConfig",
            Read::DeadBand => "deadBand",
            Read::TriggerKey { .. } => "triggerKey",
        }
    }

    pub fn request(self) -> [u8; PACKET_SIZE] {
        let mut out = [0u8; PACKET_SIZE];
        match self {
            Read::PollRate => {
                out[0] = 33;
                out[4] = 1;
                out[5] = 9;
            }
            Read::SleepTimer => {
                out[0] = 20;
                out[1] = 2;
            }
            Read::TriggerConfig => {
                out[0] = 33;
                out[4] = 24;
                out[5] = 4;
            }
            Read::DeadBand => {
                out[0] = 38;
                out[1] = 0;
            }
            Read::TriggerKey { index } => {
                out[0] = 33;
                out[4] = 24;
                out[5] = 5;
                out[6] = (index / 22) as u8;
                out[7] = (index % 22) as u8;
            }
        }
        out
    }

    /// Reply filter copied from each method's `matcher`.
    pub fn matches(self, reply: &[u8]) -> bool {
        match self {
            Read::PollRate => reply.len() > 5 && reply[0] == 33 && reply[5] == 9,
            Read::SleepTimer => reply.len() > 1 && reply[0] == 20 && reply[1] == 2,
            Read::TriggerConfig => reply.len() > 5 && reply[0] == 33 && reply[5] == 4,
            Read::DeadBand => {
                reply.len() > 3 && reply[0] == 38 && reply[1] == 0
                    && (u16::from_be_bytes([reply[2], reply[3]]) == 4)
            }
            Read::TriggerKey { .. } => reply.len() > 5 && reply[0] == 33 && reply[5] == 5,
        }
    }
}

/// The reads `vector trace` walks, in the order the vendor driver performs them.
pub const TRACE_READS: [Read; 5] = [
    Read::PollRate,
    Read::SleepTimer,
    Read::TriggerConfig,
    Read::DeadBand,
    Read::TriggerKey { index: 0 },
];

/// `frequencyMap` in the driver: 1->1000, 2->2000, 4->4000, 8->8000 Hz.
pub fn poll_rate_hz(reply: &[u8]) -> Option<u32> {
    match *reply.get(6)? {
        1 => Some(1_000),
        2 => Some(2_000),
        4 => Some(4_000),
        8 => Some(8_000),
        _ => None,
    }
}

/// `getSleepTimer`: two big-endian u16s at bytes 8 and 10.
pub fn sleep_timer(reply: &[u8]) -> Option<(u16, u16)> {
    if reply.len() < 12 {
        return None;
    }
    Some((
        u16::from_be_bytes([reply[8], reply[9]]),
        u16::from_be_bytes([reply[10], reply[11]]),
    ))
}

/// `readTriggerData` decode. Compact firmware (`appConfig.type == 1`) uses one
/// byte per field, the extended branch widens travel/intervals with a high byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyTrigger {
    pub index: u16,
    pub mode: u8,
    pub travel: u16,
    pub interval1: u16,
    pub interval2: u16,
}

pub fn key_trigger(reply: &[u8], compact: bool, index: u16) -> Option<KeyTrigger> {
    if reply.len() < 15 {
        return None;
    }
    let (travel, interval1, interval2) = if compact {
        (reply[7] as u16, reply[9] as u16, reply[10] as u16)
    } else {
        (
            u16::from_be_bytes([reply[11], reply[7]]),
            u16::from_be_bytes([reply[13], reply[9]]),
            u16::from_be_bytes([reply[14], reply[10]]),
        )
    };
    Some(KeyTrigger {
        index,
        mode: reply[6],
        travel,
        interval1,
        interval2,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct TriggerValues {
    /// smallest representable step in mm (g[7] / divisor)
    pub quantum_mm: f64,
    /// full travel in mm
    pub travel_mm: f64,
    /// current actuation point in mm
    pub actuation_mm: f64,
}

/// `getTriggerConfig`, continuous-precision branch: quantum = g[7] / divisor,
/// travel = (g[9] << 8 | g[6]) * quantum, actuation = g[10] * quantum.
pub fn trigger_values(reply: &[u8], high_precision: bool) -> Option<TriggerValues> {
    if reply.len() < 11 {
        return None;
    }
    let step = if reply[7] == 0 { 10.0 } else { reply[7] as f64 };
    let divisor = if high_precision { 1000.0 } else { 100.0 };
    let quantum_mm = step / divisor;
    let travel_raw = ((reply[9] as u32) << 8 | reply[6] as u32) as f64;
    Some(TriggerValues {
        quantum_mm,
        travel_mm: travel_raw * quantum_mm,
        actuation_mm: reply[10] as f64 * quantum_mm,
    })
}

/// `readDeadBand`: 29 keys per page, two bytes each, page id at bytes 2..3.
pub fn dead_band_page(reply: &[u8]) -> Option<(u16, Vec<(u8, u8)>)> {
    if reply.len() < 5 {
        return None;
    }
    let page = u16::from_be_bytes([reply[2], reply[3]]);
    let len = reply[4] as usize;
    let data = reply.get(5..5 + len)?;
    let mut keys = Vec::new();
    for chunk in data.chunks(2).take(29) {
        if chunk.len() < 2 {
            break;
        }
        keys.push((chunk[0], chunk[1]));
    }
    Some((page, keys))
}

/// One line of a trace file: direction, label, hex payload.
pub fn trace_line(direction: &str, label: &str, bytes: &[u8]) -> String {
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{direction} {label:<18} {}", hex.join(" "))
}

#[cfg(test)]
mod read_tests {
    use super::*;

    #[test]
    fn trace_lines_are_greppable() {
        let line = trace_line("TX", "pollRate", &[33, 0, 0, 0, 1, 9]);
        assert!(line.starts_with("TX pollRate "));
        assert!(line.ends_with("21 00 00 00 01 09"));
    }

    #[test]
    fn trace_walks_only_reads() {
        for read in TRACE_READS {
            let packet = read.request();
            assert!(matches!(packet[0], 20 | 33 | 38), "{} sent id {}", read.name(), packet[0]);
        }
    }

    fn reply_with(bytes: &[(usize, u8)]) -> Vec<u8> {
        let mut out = vec![0u8; PACKET_SIZE];
        for (index, value) in bytes {
            out[*index] = *value;
        }
        out
    }

    #[test]
    fn poll_rate_request_matches_the_driver_bytes() {
        let p = Read::PollRate.request();
        assert_eq!((p[0], p[4], p[5]), (33, 1, 9));
        assert!(Read::PollRate.matches(&reply_with(&[(0, 33), (5, 9)])));
        assert!(!Read::PollRate.matches(&reply_with(&[(0, 33), (5, 4)])));
    }

    #[test]
    fn poll_rate_codes_map_to_hz() {
        for (code, hz) in [(1u8, 1_000u32), (2, 2_000), (4, 4_000), (8, 8_000)] {
            let reply = reply_with(&[(0, 33), (5, 9), (6, code)]);
            assert_eq!(poll_rate_hz(&reply), Some(hz));
        }
        assert_eq!(poll_rate_hz(&reply_with(&[(6, 3)])), None);
    }

    #[test]
    fn sleep_timer_reads_two_big_endian_words() {
        let reply = reply_with(&[(0, 20), (1, 2), (8, 0x00), (9, 0x3C), (10, 0x01), (11, 0x2C)]);
        assert_eq!(sleep_timer(&reply), Some((60, 300)));
    }

    #[test]
    fn trigger_values_follow_the_vendor_formula() {
        // step 10 / 100 = 0.1 mm, travel (0x04<<8 | 0x00)=1024 -> 102.4 raw,
        // actuation raw 17 -> 1.7 mm
        let reply = reply_with(&[
            (0, 33),
            (4, 24),
            (5, 4),
            (6, 0x00),
            (7, 10),
            (9, 0x04),
            (10, 17),
        ]);
        let values = trigger_values(&reply, false).unwrap();
        assert!((values.quantum_mm - 0.1).abs() < 1e-9);
        assert!((values.travel_mm - 102.4).abs() < 1e-6);
        assert!((values.actuation_mm - 1.7).abs() < 1e-9);
    }

    #[test]
    fn dead_band_pages_decode_29_pairs() {
        let mut reply = reply_with(&[(0, 38), (1, 0), (2, 0), (3, 4), (4, 6)]);
        reply[5] = 3;
        reply[6] = 7;
        reply[7] = 5;
        reply[8] = 9;
        reply[9] = 1;
        reply[10] = 2;
        let (page, keys) = dead_band_page(&reply).unwrap();
        assert_eq!(page, 4);
        assert_eq!(keys, vec![(3, 7), (5, 9), (1, 2)]);
    }

    #[test]
    fn trigger_key_request_encodes_row_and_column() {
        let p = Read::TriggerKey { index: 45 }.request();
        assert_eq!((p[0], p[4], p[5], p[6], p[7]), (33, 24, 5, 2, 1));
        assert!(Read::TriggerKey { index: 0 }.matches(&reply_with(&[(0, 33), (5, 5)])));
    }

    #[test]
    fn key_trigger_decodes_both_firmware_branches() {
        let mut reply = reply_with(&[(0, 33), (5, 5), (6, 2), (7, 0x34), (9, 0x10), (10, 0x20), (11, 0x01), (13, 0x00), (14, 0x00)]);
        let extended = key_trigger(&reply, false, 7).unwrap();
        assert_eq!(extended.mode, 2);
        assert_eq!(extended.travel, u16::from_be_bytes([0x01, 0x34]));
        assert_eq!(extended.interval1, u16::from_be_bytes([0x00, 0x10]));

        reply[11] = 0;
        reply[13] = 0;
        reply[14] = 0;
        let compact = key_trigger(&reply, true, 7).unwrap();
        assert_eq!(compact.travel, 0x34);
        assert_eq!(compact.interval2, 0x20);
        assert_eq!(compact.index, 7);
    }

    #[test]
    fn every_request_is_read_only() {
        for read in [
            Read::PollRate,
            Read::SleepTimer,
            Read::TriggerConfig,
            Read::DeadBand,
            Read::TriggerKey { index: 3 },
        ] {
            let p = read.request();
            let id = p[0];
            assert!(
                matches!(id, 20 | 33 | 38),
                "{} uses unexpected command id {id}",
                read.name()
            );
        }
    }
}
