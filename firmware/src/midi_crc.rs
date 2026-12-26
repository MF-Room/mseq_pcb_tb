use crc::{CRC_32_ISO_HDLC, Crc, Digest};

static CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

/// The CRC32 of the channel message bytes received, the same filter as `midi-tester receive`:
/// System Real-Time, System Common and SysEx bytes are left out.
pub struct MessageCrc {
    digest: Digest<'static, u32>,
    count: u32,
    sysex: bool,
}

impl MessageCrc {
    pub fn new() -> Self {
        Self {
            digest: CRC32.digest(),
            count: 0,
            sysex: false,
        }
    }

    /// Adds `byte` if it belongs to a channel message. Returns `true` if it was added.
    pub fn update(&mut self, byte: u8) -> bool {
        match byte {
            // System Real-Time
            0xF8.. => false,
            0xF0 => {
                self.sysex = true;
                false
            }
            0xF7 => {
                self.sysex = false;
                false
            }
            // Other System Common
            0xF1.. => false,
            _ if self.sysex => false,
            _ => {
                self.digest.update(&[byte]);
                self.count += 1;
                true
            }
        }
    }

    /// The number of bytes added.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Logs the CRC and the byte count, the line the test scripts read, and ends the test: the
    /// host checks the CRC.
    pub fn finish(self) -> ! {
        log::info!("{:#010X} ({} bytes)", self.digest.finalize(), self.count);
        crate::exit(true)
    }
}
