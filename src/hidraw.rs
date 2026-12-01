//! Linux hidraw transport for the ATK framing.
//!
//! Opening is `O_RDWR | O_NONBLOCK`: reads never block the event loop and no
//! ioctl takes the device exclusively, so keystrokes and motion keep flowing
//! (R16). Windows/macOS need a hidapi backend behind the same [`Line`] trait.

use crate::atk::{Line, REPORT_SIZE};
use std::io;

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    /// `O_NONBLOCK` on Linux — 0x800, spelled in octal so the constant is stable.
    const O_NONBLOCK: i32 = 0o4000;

    pub struct HidRaw {
        file: File,
        path: String,
    }

    impl HidRaw {
        pub fn open(path: &str) -> io::Result<Self> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(O_NONBLOCK)
                .open(path)?;
            Ok(Self {
                file,
                path: path.to_string(),
            })
        }

        pub fn path(&self) -> &str {
            &self.path
        }
    }

    impl Line for HidRaw {
        fn send(&mut self, report: &[u8; REPORT_SIZE]) -> io::Result<()> {
            self.file.write_all(report)
        }

        fn recv(&mut self, timeout_ms: u64) -> io::Result<Option<Vec<u8>>> {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut buf = [0u8; REPORT_SIZE];
            loop {
                match self.file.read(&mut buf) {
                    Ok(0) => {}
                    Ok(n) => return Ok(Some(buf[..n].to_vec())),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use imp::HidRaw;

#[cfg(not(target_os = "linux"))]
pub struct HidRaw;

#[cfg(not(target_os = "linux"))]
impl HidRaw {
    pub fn open(path: &str) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{path}: hidraw is Linux-only; a hidapi backend is not wired up for this platform yet"),
        ))
    }

    pub fn path(&self) -> &str {
        ""
    }
}

#[cfg(not(target_os = "linux"))]
impl Line for HidRaw {
    fn send(&mut self, _report: &[u8; REPORT_SIZE]) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "hidraw is Linux-only"))
    }

    fn recv(&mut self, _timeout_ms: u64) -> io::Result<Option<Vec<u8>>> {
        Ok(None)
    }
}
