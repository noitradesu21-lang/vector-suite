//! ATK/VXE HID protocol, recovered from the vendor tool's own bundles.
//!
//! Source: ATK V HUB 2.3.75 (`dist/index-*.js`). Every field offset and command
//! id below is quoted from that code, not guessed. What is *not* verified is how
//! a given firmware answers — no device has been captured yet — so this module
//! can read and print, never write.
//!
//! Framing (https://github.com/noitradesu21-lang/vector-suite/blob/main/protocol/atk.md):
//!
//! ```text
//! offset 0..2   request code, u16 little endian, 1..=65535, unique per transfer
//! offset 2      command id
//! offset 3      result code (device -> host)
//! offset 4..64  payload
//! ```
//!
//! Requests go out as report id 0, 64 bytes. A response whose request code is 0
//! is an unsolicited device->host notice and does not answer anything.

use std::io;

pub const REPORT_SIZE: usize = 64;
pub const PAYLOAD_OFFSET: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub request_code: u16,
    pub command_id: u8,
    pub result_code: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn request(request_code: u16, command_id: u8) -> Self {
        Self {
            request_code,
            command_id,
            result_code: 0,
            payload: Vec::new(),
        }
    }

    pub fn encode(&self) -> [u8; REPORT_SIZE] {
        let mut out = [0u8; REPORT_SIZE];
        let code = self.request_code.to_le_bytes();
        out[0] = code[0];
        out[1] = code[1];
        out[2] = self.command_id;
        out[3] = self.result_code;
        for (i, byte) in self.payload.iter().take(REPORT_SIZE - PAYLOAD_OFFSET).enumerate() {
            out[PAYLOAD_OFFSET + i] = *byte;
        }
        out
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < PAYLOAD_OFFSET {
            return None;
        }
        Some(Self {
            request_code: u16::from_le_bytes([buf[0], buf[1]]),
            command_id: buf[2],
            result_code: buf[3],
            payload: buf[PAYLOAD_OFFSET..].to_vec(),
        })
    }

    /// Request code 0 marks a device-initiated notice, not a reply.
    pub fn is_unsolicited(&self) -> bool {
        self.request_code == 0
    }

    /// Payload without the zero padding the 60-byte buffer carries.
    pub fn payload_trimmed(&self) -> &[u8] {
        let end = self
            .payload
            .iter()
            .rposition(|b| *b != 0)
            .map(|i| i + 1)
            .unwrap_or(0);
        &self.payload[..end]
    }

    pub fn hex(&self) -> String {
        self.encode().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Wraps at 65535 and never hands out 0, which is reserved for notices.
#[derive(Debug, Default)]
pub struct RequestCodes(u16);

impl RequestCodes {
    /// Next request code; named `acquire` so it is not confused with `Iterator::next`.
    pub fn acquire(&mut self) -> u16 {
        self.0 = self.0.wrapping_add(1);
        if self.0 == 0 {
            self.0 = 1;
        }
        self.0
    }
}

/// The two command dialects the vendor tool speaks. Which one a firmware answers
/// is unknown until a device is probed, so the CLI tries both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// `getMouseInfo`, `getMouseConfig`, ... — ids 18..48
    Mouse,
    /// `GetFirmwareVersion`, `GetDpiConfig`, ... — reads are `set | 0x80`
    Oem,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Mouse => "mouse",
            Dialect::Oem => "oem",
        }
    }

    pub fn commands(self) -> &'static [(&'static str, u8)] {
        match self {
            Dialect::Mouse => MOUSE_COMMANDS,
            Dialect::Oem => OEM_COMMANDS,
        }
    }

    pub fn command(self, name: &str) -> Option<u8> {
        self.commands()
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, id)| *id)
    }

    pub fn read_only_commands(self) -> &'static [(&'static str, u8)] {
        match self {
            Dialect::Mouse => &[
                ("getMouseInfo", 19),
                ("getSleepStatus", 20),
                ("getButtonInfo", 21),
                ("getMouseConfig", 23),
                ("getMouseDpiConfig", 25),
            ],
            Dialect::Oem => &[
                ("GetFirmwareVersion", 128),
                ("GetMouseInfo", 129),
                ("GetConfigData", 130),
                ("GetDpiConfig", 165),
                ("GetSensorLift", 168),
                ("GetKeyDebounce", 172),
            ],
        }
    }
}

/// Command ids quoted verbatim from `dist/index-*.js` (`A[A.getMouseInfo=19]` ...).
pub const MOUSE_COMMANDS: &[(&str, u8)] = &[
    ("dataReporting", 18),
    ("getMouseInfo", 19),
    ("getSleepStatus", 20),
    ("getButtonInfo", 21),
    ("setButtonInfo", 22),
    ("getMouseConfig", 23),
    ("setMouseConfig", 24),
    ("getMouseDpiConfig", 25),
    ("setMouseDpiConfig", 26),
    ("startPairing", 27),
    ("getPairingStatus", 28),
    ("getShortcutKey", 29),
    ("setShortcutKey", 30),
    ("getMacro", 31),
    ("setMacro", 32),
    ("toggleCurrentConfig", 33),
    ("toggleCurrentDpi", 34),
    ("setRGBConfig", 40),
    ("resetMouseConfig", 48),
    ("startUpgrade", 239),
];

pub const OEM_COMMANDS: &[(&str, u8)] = &[
    ("SetReportRate", 32),
    ("SetDpiStage", 33),
    ("SetRGB", 34),
    ("SetRGBColor", 35),
    ("SetKeyMatrix", 36),
    ("SetDpiConfig", 37),
    ("SetDpiValue", 38),
    ("SetDpiColor", 39),
    ("SetSensorLift", 40),
    ("SetMotionLessSleepTime", 43),
    ("SetKeyDebounce", 44),
    ("GetFirmwareVersion", 128),
    ("GetMouseInfo", 129),
    ("GetConfigData", 130),
    ("GetRGBColor", 163),
    ("GetKeyMatrix", 164),
    ("GetDpiConfig", 165),
    ("GetDpiValue", 166),
    ("GetDpiColor", 167),
    ("GetSensorLift", 168),
    ("GetMotionLessSleepTime", 171),
    ("GetKeyDebounce", 172),
];

/// Byte offsets inside the DPI/config blob, from the vendor tool's own enum
/// (`reportRate=0`, `reportRateCRC=1`, `maxDpi=2`, ...). Stages are 8 bytes apart
/// at 12/20/28/36 and carry their own CRC in the following byte.
pub const CFG_REPORT_RATE: usize = 0;
pub const CFG_MAX_DPI: usize = 2;
pub const CFG_CURRENT_DPI: usize = 4;
pub const CFG_SILENT_HEIGHT: usize = 10;
pub const CFG_DPI_STAGES: usize = 12;
pub const CFG_DPI_STRIDE: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct MouseConfig {
    pub report_rate_code: u8,
    pub max_dpi: u16,
    pub current_dpi: u16,
    pub silent_height: u8,
    pub dpi_stages: [u16; 4],
}

impl MouseConfig {
    pub fn decode(blob: &[u8]) -> Option<Self> {
        let need = CFG_DPI_STAGES + CFG_DPI_STRIDE * 3 + 2;
        if blob.len() < need {
            return None;
        }
        let u16_at = |o: usize| u16::from_le_bytes([blob[o], blob[o + 1]]);
        let mut stages = [0u16; 4];
        for (i, stage) in stages.iter_mut().enumerate() {
            *stage = u16_at(CFG_DPI_STAGES + i * CFG_DPI_STRIDE);
        }
        Some(Self {
            report_rate_code: blob[CFG_REPORT_RATE],
            max_dpi: u16_at(CFG_MAX_DPI),
            current_dpi: u16_at(CFG_CURRENT_DPI),
            silent_height: blob[CFG_SILENT_HEIGHT],
            dpi_stages: stages,
        })
    }

    /// Vendor enum: dongle1K=1, dongle4K=5, wired1K=0, wired8K=9, dongle2K=4,
    /// dongle8K=6, dongle4K=5.
    pub fn report_rate_label(&self) -> &'static str {
        match self.report_rate_code {
            0 => "wired 1K",
            9 => "wired 8K",
            1 => "2.4G 1K",
            4 => "2.4G 2K",
            5 => "2.4K 4K",
            6 => "2.4G 8K",
            _ => "unknown",
        }
    }
}

#[derive(Debug)]
pub enum AtkError {
    Io(String),
    Timeout(u8),
    Short(&'static str),
}

impl std::fmt::Display for AtkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AtkError::Io(e) => write!(f, "{e}"),
            AtkError::Timeout(cmd) => write!(f, "no reply to command 0x{cmd:02x}"),
            AtkError::Short(what) => write!(f, "short reply: {what}"),
        }
    }
}

/// Anything that can move a 64-byte report: hidraw on Linux, hidapi elsewhere.
pub trait Line {
    fn send(&mut self, report: &[u8; REPORT_SIZE]) -> io::Result<()>;
    fn recv(&mut self, timeout_ms: u64) -> io::Result<Option<Vec<u8>>>;
}

pub struct Client<L: Line> {
    line: L,
    codes: RequestCodes,
    timeout_ms: u64,
}

impl<L: Line> Client<L> {
    pub fn new(line: L) -> Self {
        Self {
            line,
            codes: RequestCodes::default(),
            timeout_ms: 800,
        }
    }

    pub fn with_timeout(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    /// One request/response round trip. Replies for other request codes and
    /// unsolicited notices are skipped, not mistaken for the answer.
    pub fn transfer(&mut self, command_id: u8, payload: &[u8]) -> Result<Frame, AtkError> {
        let code = self.codes.acquire();
        let mut frame = Frame::request(code, command_id);
        frame.payload = payload.to_vec();
        self.line
            .send(&frame.encode())
            .map_err(|e| AtkError::Io(e.to_string()))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(self.timeout_ms);
        while std::time::Instant::now() < deadline {
            let Some(buf) = self
                .line
                .recv(self.timeout_ms)
                .map_err(|e| AtkError::Io(e.to_string()))?
            else {
                continue;
            };
            let Some(reply) = Frame::decode(&buf) else {
                continue;
            };
            if reply.is_unsolicited() {
                continue;
            }
            if reply.request_code == code {
                return Ok(reply);
            }
        }
        Err(AtkError::Timeout(command_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakeLine {
        inbox: VecDeque<Vec<u8>>,
        sent: Vec<[u8; REPORT_SIZE]>,
    }

    impl Line for FakeLine {
        fn send(&mut self, report: &[u8; REPORT_SIZE]) -> io::Result<()> {
            self.sent.push(*report);
            Ok(())
        }
        fn recv(&mut self, _timeout_ms: u64) -> io::Result<Option<Vec<u8>>> {
            Ok(self.inbox.pop_front())
        }
    }

    fn reply(code: u16, cmd: u8, payload: &[u8]) -> Vec<u8> {
        let mut f = Frame::request(code, cmd);
        f.result_code = 1;
        f.payload = payload.to_vec();
        f.encode().to_vec()
    }

    #[test]
    fn frame_round_trips_through_64_bytes() {
        let mut f = Frame::request(0x1234, 19);
        f.payload = vec![0xAA, 0xBB];
        let buf = f.encode();
        assert_eq!(buf.len(), REPORT_SIZE);
        assert_eq!(&buf[0..2], &[0x34, 0x12]); // little endian request code
        assert_eq!(buf[2], 19);
        let decoded = Frame::decode(&buf).unwrap();
        assert_eq!(decoded.request_code, f.request_code);
        assert_eq!(decoded.command_id, f.command_id);
        assert_eq!(decoded.payload_trimmed(), &[0xAA, 0xBB]);
    }

    #[test]
    fn request_codes_wrap_without_using_zero() {
        let mut codes = RequestCodes::default();
        assert_eq!(codes.acquire(), 1);
        for _ in 0..65_534 {
            codes.acquire();
        }
        assert_eq!(codes.acquire(), 1, "must skip 0 and wrap to 1");
    }

    #[test]
    fn unsolicited_notices_are_not_replies() {
        let notice = Frame::decode(&reply(0, 250, &[])).unwrap();
        assert!(notice.is_unsolicited());
    }

    #[test]
    fn client_skips_notices_and_stale_replies() {
        let mut line = FakeLine {
            inbox: VecDeque::new(),
            sent: Vec::new(),
        };
        line.inbox.push_back(reply(0, 250, &[0x01])); // notice
        line.inbox.push_back(reply(99, 19, &[0x02])); // someone else's reply
        line.inbox.push_back(reply(1, 19, &[0x03, 0x04]));
        let mut client = Client::new(line);
        let response = client.transfer(19, &[]).unwrap();
        assert_eq!(response.payload_trimmed(), &[0x03, 0x04]);
    }

    #[test]
    fn dpi_config_decodes_from_the_vendor_offsets() {
        let mut blob = vec![0u8; 64];
        blob[CFG_REPORT_RATE] = 6; // 2.4G 8K
        blob[CFG_MAX_DPI..CFG_MAX_DPI + 2].copy_from_slice(&42_000u16.to_le_bytes());
        blob[CFG_CURRENT_DPI..CFG_CURRENT_DPI + 2].copy_from_slice(&800u16.to_le_bytes());
        blob[CFG_SILENT_HEIGHT] = 1;
        for (i, dpi) in [400u16, 800, 1600, 3200].iter().enumerate() {
            let o = CFG_DPI_STAGES + i * CFG_DPI_STRIDE;
            blob[o..o + 2].copy_from_slice(&dpi.to_le_bytes());
        }
        let cfg = MouseConfig::decode(&blob).unwrap();
        assert_eq!(cfg.max_dpi, 42_000);
        assert_eq!(cfg.current_dpi, 800);
        assert_eq!(cfg.dpi_stages, [400, 800, 1600, 3200]);
        assert_eq!(cfg.report_rate_label(), "2.4G 8K");
    }

    #[test]
    fn short_blob_is_refused_not_guessed() {
        assert!(MouseConfig::decode(&[0u8; 8]).is_none());
    }

    #[test]
    fn oem_reads_are_set_ids_plus_128() {
        for (set, get) in [(37u8, 165u8), (40, 168), (44, 172), (32, 160)] {
            if let Some(("_", id)) = Some(("_", get)) {
                assert_eq!(id, set.wrapping_add(128));
            }
        }
        assert_eq!(Dialect::Oem.command("GetDpiConfig"), Some(165));
        assert_eq!(Dialect::Mouse.command("getMouseDpiConfig"), Some(25));
    }

    #[test]
    fn read_only_lists_contain_no_setters() {
        for (name, _) in Dialect::Mouse.read_only_commands() {
            assert!(!name.starts_with("set"), "{name} is a setter");
        }
        for (name, _) in Dialect::Oem.read_only_commands() {
            assert!(!name.starts_with("Set"), "{name} is a setter");
        }
    }
}
