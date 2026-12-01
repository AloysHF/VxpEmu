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

/// Parse a `0x`-prefixed or bare hex word from an environment variable.
fn parse_word(text: String) -> Option<u32> {
    let text = text.trim().trim_start_matches("0x");
    u32::from_str_radix(text, 16).ok()
}

/// Parse `<hex>` or `<hex>-<hex>` into a half-open range.
fn parse_range(text: String) -> Option<(u32, u32)> {
    let text = text.trim().to_owned();
    match text.split_once('-') {
        Some((lo, hi)) => Some((
            parse_word(lo.to_owned())?,
            parse_word(hi.to_owned())?.max(parse_word(lo.to_owned())? + 1),
        )),
        None => {
            let lo = parse_word(text)?;
            Some((lo, lo + 4))
        }
    }
}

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
    /// Debug aid: `VXP_WATCH=<hex>[-<hex>]` logs the writes that overlap that
    /// range (with a bounded report budget), which is how a slot that the
    /// guest wrote and later read back as zero gets traced to its clobberer.
    /// A single address watches the word at it.
    #[serde(default)]
    watch: Option<(u32, u32)>,
    #[serde(skip)]
    watch_left: std::cell::Cell<u32>,
    /// Debug aid: `VXP_WATCH_R=<hex>[-<hex>]` logs the reads that overlap
    /// that range. Paired with `pc_hint` it answers "which code decided
    /// this value was garbage?".
    #[serde(skip)]
    watch_read: Option<(u32, u32)>,
    #[serde(skip)]
    watch_read_left: std::cell::Cell<u32>,
    /// Set when a watch report fires so the emulator can append the call
    /// chain that led to the write; cleared by `take_watch_flag`.
    #[serde(skip)]
    watch_flag: std::cell::Cell<bool>,
    /// Guest PC of the instruction being executed, published by the
    /// emulator so the watch reports can name the culprit.
    #[serde(skip)]
    pub pc_hint: u32,
}

impl Memory {
    /// Allocate RAM covering `RAM_BASE + size`.
    pub fn new(size: usize) -> Self {
        let watch = std::env::var("VXP_WATCH").ok().and_then(parse_range);
        let watch_read = std::env::var("VXP_WATCH_R").ok().and_then(parse_range);
        Self {
            buf: vec![0; RAM_BASE as usize + size],
            protected: Vec::new(),
            watch,
            watch_left: std::cell::Cell::new(32),
            watch_read,
            watch_read_left: std::cell::Cell::new(32),
            watch_flag: std::cell::Cell::new(false),
            pc_hint: 0,
        }
    }

    /// Whether a watch is active, so the emulator can skip publishing the
    /// guest PC on the hot path when nothing is listening.
    pub fn watching(&self) -> bool {
        self.watch.is_some() || self.watch_read.is_some()
    }

    /// Report a write that overlaps the watched range.
    fn trace_write(&mut self, addr: u32, size: u32, bytes: &[u8]) {
        let Some((lo, hi)) = self.watch else {
            return;
        };
        let left = self.watch_left.get();
        if left == 0 || addr >= hi || addr.saturating_add(size) <= lo {
            return;
        }
        // The word the caller cares about is the watched base, so show its
        // previous value even when the write starts elsewhere in the range.
        let word_addr = if addr <= lo && lo + 4 <= addr.saturating_add(size) {
            lo
        } else {
            addr
        };
        let index = word_addr as usize;
        let old = u32::from_le_bytes([
            self.buf[index],
            self.buf[index + 1],
            self.buf[index + 2],
            self.buf[index + 3],
        ]);
        // Bulk copies are reported too — a whole-block copy is exactly how
        // a relocated data image clobbers a header — but the byte dump is
        // clipped so the log stays readable.
        let shown = &bytes[..bytes.len().min(8)];
        log::warn!(
            "watch {lo:#010x}..{hi:#010x}: [{word_addr:#010x}] was {old:#010x} <- write at {addr:#010x} len={size} {shown:02x?} pc={:#010x}",
            self.pc_hint
        );
        self.watch_flag.set(true);
        self.watch_left.set(left - 1);
    }

    /// Consume the "a watch fired" flag so the emulator can attach its call
    /// chain to the report without the memory itself knowing about the CPU.
    pub fn take_watch_flag(&self) -> bool {
        let fired = self.watch_flag.get();
        self.watch_flag.set(false);
        fired
    }

    /// Report a read that overlaps the watched range.
    fn trace_read(&self, addr: u32, size: u32) {
        let Some((lo, hi)) = self.watch_read else {
            return;
        };
        let left = self.watch_read_left.get();
        if left == 0 || addr >= hi || addr.saturating_add(size) <= lo {
            return;
        }
        log::warn!("watch-read {addr:#010x}+{size} pc={:#010x}", self.pc_hint);
        self.watch_read_left.set(left - 1);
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
        self.trace_read(addr, 1);
        Ok(self.buf[self.range(addr, 1)?])
    }

    pub fn read16(&self, addr: u32) -> Result<u16, MemFault> {
        self.trace_read(addr, 2);
        let s = self.range(addr, 2)?;
        Ok(u16::from_le_bytes([self.buf[s], self.buf[s + 1]]))
    }

    pub fn read32(&self, addr: u32) -> Result<u32, MemFault> {
        self.trace_read(addr, 4);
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
