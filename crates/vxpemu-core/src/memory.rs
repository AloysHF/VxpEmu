//! Flat guest address space for the ARM interpreter.
//!
//! The platform RAM image lives at a fixed base (`RAM_BASE`): packages
//! load at their ELF virtual addresses plus the base, matching the way the
//! feature-phone firmware placed the application heap above the low vector
//! page. Everything outside the buffer is a fault, which keeps wild
//! pointers from silently corrupting host memory.

/// Guest base address of the RAM image.
pub const RAM_BASE: u32 = 0x0010_0000;

/// Magic API slot region: jumps here are host calls, not real code.
pub const API_BASE: u32 = 0xF000_0000;
/// End of the magic API slot region.
pub const API_END: u32 = 0xF001_0000;
/// Address the firmware uses as an idle loop marker; reaching it means the
/// guest returned to the firmware.
pub const IDLE_ADDR: u32 = 0xFFFF_0000;

/// Fault on a guest memory access outside the RAM image.
#[derive(Debug, thiserror::Error)]
#[error("memory fault: {kind} {size} bytes at {addr:#010x}")]
pub struct MemFault {
    pub addr: u32,
    pub size: usize,
    pub kind: &'static str,
}

impl From<MemFault> for crate::error::VxpError {
    fn from(f: MemFault) -> Self {
        crate::error::VxpError::MemoryFault {
            addr: f.addr,
            size: f.size,
            kind: f.kind,
        }
    }
}

/// Flat little-endian RAM.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Memory {
    buf: Vec<u8>,
    /// Words the platform owns inside guest RAM: readable by the guest, but
    /// writes to them are discarded. VRE images reserve the last bytes of
    /// their writable block for the firmware's symbol-resolver entry, and
    /// their start-up code relocates that block wholesale, so the word has
    /// to survive guest writes.
    #[serde(default)]
    protected: Vec<(u32, u32)>,
    /// Debug aid: `VXP_WATCH=<hex>` logs the writes that touch that word
    /// (and the report budget left), which is how a slot that the guest
    /// wrote and later read back as zero gets traced to its clobberer.
    #[serde(default)]
    watch: Option<(u32, u32)>,
}

impl Memory {
    /// Allocate RAM covering `RAM_BASE + size`.
    pub fn new(size: usize) -> Self {
        let watch = std::env::var("VXP_WATCH").ok().and_then(|text| {
            u32::from_str_radix(text.trim().trim_start_matches("0x"), 16)
                .ok()
                .map(|addr| (addr, 32))
        });
        Self {
            buf: vec![0; RAM_BASE as usize + size],
            protected: Vec::new(),
            watch,
        }
    }

    /// Report a write that overlaps the watched word.
    fn trace_write(&mut self, addr: u32, size: u32, bytes: &[u8]) {
        let Some((target, left)) = self.watch else {
            return;
        };
        if left == 0 || addr > target || addr.saturating_add(size) <= target {
            return;
        }
        // Bulk copies (image loading, canvas flushes) are noise: the watch
        // exists to find the single scalar store that clobbers a slot.
        if size > 4 {
            return;
        }
        let old = u32::from_le_bytes([
            self.buf[target as usize],
            self.buf[target as usize + 1],
            self.buf[target as usize + 2],
            self.buf[target as usize + 3],
        ]);
        log::warn!("watch {target:#010x}: {old:#010x} <- write at {addr:#010x} {bytes:02x?}");
        self.watch = Some((target, left - 1));
    }

    fn range(&self, addr: u32, size: usize) -> Result<usize, MemFault> {
        let start = addr as usize;
        let end = start + size;
        if start < RAM_BASE as usize || end > self.buf.len() {
            return Err(MemFault {
                addr,
                size,
                kind: "read/write outside RAM",
            });
        }
        Ok(start)
    }

    /// Whether the address is inside the RAM image.
    pub fn contains(&self, addr: u32) -> bool {
        (addr as usize) >= RAM_BASE as usize && (addr as usize) < self.buf.len()
    }

    /// Number of bytes readable from `addr` to the end of RAM.
    pub fn bytes_available(&self, addr: u32) -> usize {
        (self.buf.len()).saturating_sub(addr as usize)
    }

    pub fn read8(&self, addr: u32) -> Result<u8, MemFault> {
        Ok(self.buf[self.range(addr, 1)?])
    }

    pub fn read16(&self, addr: u32) -> Result<u16, MemFault> {
        let s = self.range(addr, 2)?;
        Ok(u16::from_le_bytes([self.buf[s], self.buf[s + 1]]))
    }

    pub fn read32(&self, addr: u32) -> Result<u32, MemFault> {
        let s = self.range(addr, 4)?;
        Ok(u32::from_le_bytes([
            self.buf[s],
            self.buf[s + 1],
            self.buf[s + 2],
            self.buf[s + 3],
        ]))
    }

    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), MemFault> {
        let s = self.range(addr, 1)?;
        self.trace_write(addr, 1, &[value]);
        self.buf[s] = value;
        self.restore_protected();
        Ok(())
    }

    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), MemFault> {
        let s = self.range(addr, 2)?;
        self.trace_write(addr, 2, &value.to_le_bytes());
        self.buf[s..s + 2].copy_from_slice(&value.to_le_bytes());
        self.restore_protected();
        Ok(())
    }

    pub fn write32(&mut self, addr: u32, value: u32) -> Result<(), MemFault> {
        let s = self.range(addr, 4)?;
        self.trace_write(addr, 4, &value.to_le_bytes());
        self.buf[s..s + 4].copy_from_slice(&value.to_le_bytes());
        self.restore_protected();
        Ok(())
    }

    /// Read raw bytes out of guest memory, skipping faults (filling zeros).
    pub fn read_bytes(&self, addr: u32, out: &mut [u8]) {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.read8(addr + i as u32).unwrap_or(0);
        }
    }

    /// Copy a byte slice into guest memory.
    pub fn write_bytes(&mut self, addr: u32, data: &[u8]) -> Result<(), MemFault> {
        let s = self.range(addr, data.len())?;
        self.trace_write(addr, data.len() as u32, data);
        self.buf[s..s + data.len()].copy_from_slice(data);
        self.restore_protected();
        Ok(())
    }

    /// Mark a word as platform-owned and seed its value.
    pub fn protect_word(&mut self, addr: u32, value: u32) {
        self.protected.push((addr, value));
        let _ = self.write32(addr, value);
    }

    /// Re-apply every protected word after a guest write.
    fn restore_protected(&mut self) {
        for (addr, value) in &self.protected {
            let start = *addr as usize;
            if let Some(slot) = self.buf.get_mut(start..start + 4) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_word_at_ram_base() {
        let mut mem = Memory::new(0x10000);
        mem.write32(RAM_BASE + 0x8000, 0xDEAD_BEEF).unwrap();
        assert_eq!(mem.read32(RAM_BASE + 0x8000).unwrap(), 0xDEAD_BEEF);
        assert_eq!(mem.read16(RAM_BASE + 0x8000).unwrap(), 0xBEEF);
        assert_eq!(mem.read8(RAM_BASE + 0x8003).unwrap(), 0xDE);
    }

    #[test]
    fn faults_outside_the_image() {
        let mem = Memory::new(0x1000);
        assert!(mem.read32(0x100).is_err());
        assert!(!mem.contains(0x100));
        assert!(mem.contains(RAM_BASE));
        let mut mem = Memory::new(16);
        assert!(mem.write_bytes(RAM_BASE + 12, &[0u8; 8]).is_err());
    }
}
