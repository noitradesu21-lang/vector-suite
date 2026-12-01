//! Config blob handling: fixed-offset field maps over an opaque byte region.
//!
//! R20 ("preserve unknown fields verbatim") is structural here: a write patches
//! a *copy* of the bytes read from the device, so every offset that is not in
//! the layout table is emitted unchanged by construction.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    U8,
    U16Le,
    /// stored as hundredths of a millimetre
    CentiMm,
    /// stored in 0.02 mm units (rapid trigger resolution)
    FiftiethMm,
    Enum(&'static [&'static str]),
    Ascii(u8),
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub offset: usize,
    pub kind: FieldKind,
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub id: &'static str,
    pub size: usize,
    pub fields: &'static [Field],
    /// CRC16-CCITT over `bytes[..offset]`, stored little-endian at `offset`
    pub crc_offset: Option<usize>,
}

impl Layout {
    pub fn field(&self, name: &str) -> Option<&'static Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn crc_range(&self) -> Option<(usize, usize)> {
        self.crc_offset.map(|o| (0, o))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Int(i64),
    Float(f64),
    Text(String),
    Flag(bool),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(v) => Some(*v as f64),
            Value::Float(v) => Some(*v),
            Value::Text(t) => t.parse::<f64>().ok(),
            Value::Flag(b) => Some(if *b { 1.0 } else { 0.0 }),
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64().map(|v| v.round() as i64)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t.as_str()),
            _ => None,
        }
    }
}

pub fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for byte in data {
        crc ^= (*byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[derive(Clone, Debug)]
pub struct Blob {
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum BlobError {
    OutOfRange { field: &'static str, need: usize, size: usize },
    BadValue { field: &'static str, reason: String },
}

impl std::fmt::Display for BlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlobError::OutOfRange { field, need, size } => {
                write!(f, "field {field} needs {need} bytes, blob is {size}")
            }
            BlobError::BadValue { field, reason } => write!(f, "field {field}: {reason}"),
        }
    }
}

impl Blob {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn hex(&self) -> String {
        self.bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn u16_at(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.bytes[offset], self.bytes[offset + 1]])
    }

    fn put_u16(&mut self, offset: usize, value: u16) {
        let bytes = value.to_le_bytes();
        self.bytes[offset] = bytes[0];
        self.bytes[offset + 1] = bytes[1];
    }

    fn width(kind: FieldKind) -> usize {
        match kind {
            FieldKind::U8 | FieldKind::Enum(_) => 1,
            FieldKind::U16Le | FieldKind::CentiMm | FieldKind::FiftiethMm => 2,
            FieldKind::Ascii(len) => len as usize,
        }
    }

    pub fn get(&self, field: &Field) -> Result<Value, BlobError> {
        let width = Self::width(field.kind);
        if field.offset + width > self.bytes.len() {
            return Err(BlobError::OutOfRange {
                field: field.name,
                need: field.offset + width,
                size: self.bytes.len(),
            });
        }
        Ok(match field.kind {
            FieldKind::U8 => Value::Int(self.bytes[field.offset] as i64),
            FieldKind::U16Le => Value::Int(self.u16_at(field.offset) as i64),
            FieldKind::CentiMm => Value::Float(self.u16_at(field.offset) as f64 / 100.0),
            FieldKind::FiftiethMm => Value::Float(self.u16_at(field.offset) as f64 / 50.0),
            FieldKind::Enum(names) => {
                let index = self.bytes[field.offset] as usize;
                Value::Text(names.get(index).copied().unwrap_or("unknown").to_string())
            }
            FieldKind::Ascii(len) => {
                let raw = &self.bytes[field.offset..field.offset + len as usize];
                Value::Text(
                    String::from_utf8_lossy(raw)
                        .trim_end_matches('\0')
                        .trim()
                        .to_string(),
                )
            }
        })
    }

    pub fn set(&mut self, field: &Field, value: &Value) -> Result<(), BlobError> {
        let width = Self::width(field.kind);
        if field.offset + width > self.bytes.len() {
            return Err(BlobError::OutOfRange {
                field: field.name,
                need: field.offset + width,
                size: self.bytes.len(),
            });
        }
        match field.kind {
            FieldKind::U8 => {
                let v = value.as_i64().ok_or_else(|| BlobError::BadValue {
                    field: field.name,
                    reason: format!("{value:?} is not an integer"),
                })?;
                if !(0..=255).contains(&v) {
                    return Err(BlobError::BadValue {
                        field: field.name,
                        reason: format!("{v} does not fit in one byte"),
                    });
                }
                self.bytes[field.offset] = v as u8;
            }
            FieldKind::U16Le => {
                let v = value.as_i64().ok_or_else(|| BlobError::BadValue {
                    field: field.name,
                    reason: format!("{value:?} is not an integer"),
                })?;
                if !(0..=65535).contains(&v) {
                    return Err(BlobError::BadValue {
                        field: field.name,
                        reason: format!("{v} does not fit in two bytes"),
                    });
                }
                self.put_u16(field.offset, v as u16);
            }
            FieldKind::CentiMm => {
                let mm = value.as_f64().ok_or_else(|| BlobError::BadValue {
                    field: field.name,
                    reason: format!("{value:?} is not a number"),
                })?;
                self.put_u16(field.offset, (mm * 100.0).round() as u16);
            }
            FieldKind::FiftiethMm => {
                let mm = value.as_f64().ok_or_else(|| BlobError::BadValue {
                    field: field.name,
                    reason: format!("{value:?} is not a number"),
                })?;
                self.put_u16(field.offset, (mm * 50.0).round() as u16);
            }
            FieldKind::Enum(names) => {
                let wanted = value.as_str().or_else(|| value.as_i64().map(|_| "")).unwrap_or("");
                let index = names.iter().position(|n| *n == wanted).ok_or_else(|| {
                    BlobError::BadValue {
                        field: field.name,
                        reason: format!("{wanted} is not one of {:?}", names),
                    }
                })?;
                self.bytes[field.offset] = index as u8;
            }
            FieldKind::Ascii(len) => {
                let text = value.as_str().ok_or_else(|| BlobError::BadValue {
                    field: field.name,
                    reason: format!("{value:?} is not text"),
                })?;
                let raw = text.as_bytes();
                for i in 0..len as usize {
                    self.bytes[field.offset + i] = *raw.get(i).unwrap_or(&0);
                }
            }
        }
        Ok(())
    }

    pub fn refresh_crc(&mut self, layout: &Layout) {
        if let Some((start, end)) = layout.crc_range() {
            let crc = crc16_ccitt(&self.bytes[start..end]);
            self.put_u16(end, crc);
        }
    }

    pub fn crc_ok(&self, layout: &Layout) -> bool {
        match layout.crc_range() {
            Some((start, end)) if end + 2 <= self.bytes.len() => {
                self.u16_at(end) == crc16_ccitt(&self.bytes[start..end])
            }
            Some(_) => false,
            None => true,
        }
    }

    /// Offsets whose bytes differ from `other`.
    pub fn changed_offsets(&self, other: &Blob) -> Vec<usize> {
        self.bytes
            .iter()
            .zip(other.bytes.iter())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_FIELDS: &[Field] = &[
        Field { name: "fw", offset: 0, kind: FieldKind::Ascii(8) },
        Field { name: "rate", offset: 8, kind: FieldKind::U16Le },
        Field { name: "actuation", offset: 10, kind: FieldKind::CentiMm },
    ];

    static TEST_LAYOUT: Layout = Layout {
        id: "test-1",
        size: 32,
        fields: TEST_FIELDS,
        crc_offset: Some(30),
    };

    fn pattern_blob() -> Blob {
        let mut bytes = vec![0u8; TEST_LAYOUT.size];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i as u8).wrapping_mul(7).wrapping_add(3);
        }
        let mut blob = Blob::new(bytes);
        blob.set(TEST_LAYOUT.field("fw").unwrap(), &Value::Text("sim-1.0".into())).unwrap();
        blob.refresh_crc(&TEST_LAYOUT);
        blob
    }

    #[test]
    fn roundtrip_preserves_every_undecoded_byte() {
        // R20: writing a known field may not touch a single byte outside it.
        let original = pattern_blob();
        let mut edited = original.clone();
        edited
            .set(TEST_LAYOUT.field("actuation").unwrap(), &Value::Float(0.1))
            .unwrap();
        edited.refresh_crc(&TEST_LAYOUT);

        let changed = original.changed_offsets(&edited);
        // two bytes of actuation plus the two byte CRC, nothing else
        assert_eq!(changed, vec![10, 11, 30, 31]);
        assert!(edited.crc_ok(&TEST_LAYOUT));
    }

    #[test]
    fn crc_detects_corruption() {
        let mut blob = pattern_blob();
        assert!(blob.crc_ok(&TEST_LAYOUT));
        blob.bytes[20] ^= 0xFF;
        assert!(!blob.crc_ok(&TEST_LAYOUT));
    }

    #[test]
    fn actuation_round_trips_at_hundredth_mm() {
        let mut blob = pattern_blob();
        let field = TEST_LAYOUT.field("actuation").unwrap();
        blob.set(field, &Value::Float(0.1)).unwrap();
        blob.refresh_crc(&TEST_LAYOUT);
        match blob.get(field).unwrap() {
            Value::Float(v) => assert!((v - 0.1).abs() < 1e-9),
            other => panic!("expected float, got {other:?}"),
        }
    }

    #[test]
    fn rapid_trigger_round_trips_at_fifty_per_mm() {
        let field = Field { name: "rt", offset: 12, kind: FieldKind::FiftiethMm };
        let mut blob = pattern_blob();
        blob.set(&field, &Value::Float(0.02)).unwrap();
        match blob.get(&field).unwrap() {
            Value::Float(v) => assert!((v - 0.02).abs() < 1e-9),
            other => panic!("expected float, got {other:?}"),
        }
    }
}
