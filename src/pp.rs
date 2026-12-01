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
