//! ELF image loading for `.vxp` / `.axf` packages.
//!
//! Packages are 32-bit little-endian ARM ELF images (e_machine 40). The
//! loader validates the header and enumerates the loadable segments;
//! [`crate::VxpMachine`] maps them into the guest address space at boot.

use crate::error::VxpError;

/// e_machine value for ARM.
const EM_ARM: u16 = 40;
/// ELFCLASS32 / little-endian / current version markers.
const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const EV_CURRENT: u8 = 1;

/// Loadable segment description from a `PT_LOAD` program header.
#[derive(Debug, Clone)]
pub struct Segment {
    /// Virtual address the segment loads at.
    pub vaddr: u32,
    /// Segment size in memory (may exceed the file data).
    pub mem_size: u32,
    /// Segment size in the file.
    pub file_size: u32,
    /// File offset of the segment data.
    pub file_offset: u32,
    /// Whether the segment is writable (PF_W).
    pub writable: bool,
}

impl Segment {
    /// The bytes backing this segment in the image, truncated to
    /// `file_size` (the remainder of `mem_size` is BSS-style zero fill).
    pub fn data<'a>(&self, image: &'a [u8]) -> Result<&'a [u8], VxpError> {
        let start = self.file_offset as usize;
        let end = start
            .checked_add(self.file_size as usize)
            .ok_or(VxpError::NotImplemented("segment overflow"))?;
        image
            .get(start..end)
            .ok_or(VxpError::NotImplemented("segment outside image"))
    }
}

/// A validated ELF image ready for segment extraction.
#[derive(Debug)]
pub struct ElfImage {
    /// Entry point virtual address.
    pub entry: u32,
    /// `PT_LOAD` segments in file order.
    pub segments: Vec<Segment>,
}

impl ElfImage {
    /// Parse and validate the ELF header plus program headers.
    pub fn parse(image: &[u8]) -> Result<Self, VxpError> {
        if image.len() < 52 {
            return Err(VxpError::NotImplemented("elf shorter than the header"));
        }
        if image[0..4] != [0x7F, b'E', b'L', b'F'] {
            return Err(VxpError::NotImplemented("missing ELF magic"));
        }
        if image[4] != ELFCLASS32 || image[5] != ELFDATA2LSB || image[6] != EV_CURRENT {
            return Err(VxpError::NotImplemented(
                "only ELF32 little-endian v1 is supported",
            ));
        }
        let e_type = u16::from_le_bytes([image[16], image[17]]);
        let e_machine = u16::from_le_bytes([image[18], image[19]]);
        if e_machine != EM_ARM {
            return Err(VxpError::NotImplemented("non-ARM ELF image"));
        }
        if e_type != 2 {
            // ET_EXEC is expected: packages are position-independent but
            // link as fixed-address executables.
            return Err(VxpError::NotImplemented("ELF type other than ET_EXEC"));
        }
        let entry = u32::from_le_bytes([image[24], image[25], image[26], image[27]]);
        let phoff = u32::from_le_bytes([image[28], image[29], image[30], image[31]]) as usize;
        let phentsize = u16::from_le_bytes([image[42], image[43]]) as usize;
        let phnum = u16::from_le_bytes([image[44], image[45]]) as usize;
        if phentsize != 32 {
            return Err(VxpError::NotImplemented("unexpected program header size"));
        }
        if phoff + phnum * phentsize > image.len() {
            return Err(VxpError::NotImplemented(
                "program header table outside image",
            ));
        }

        const PT_LOAD: u32 = 1;
        const PF_W: u32 = 2;
        let mut segments = Vec::new();
        for i in 0..phnum {
            let base = phoff + i * phentsize;
            let p_type = u32::from_le_bytes(image[base..base + 4].try_into().unwrap());
            if p_type != PT_LOAD {
                continue;
            }
            let p_offset = u32::from_le_bytes(image[base + 4..base + 8].try_into().unwrap());
            let p_vaddr = u32::from_le_bytes(image[base + 12..base + 16].try_into().unwrap());
            let p_filesz = u32::from_le_bytes(image[base + 16..base + 20].try_into().unwrap());
            let p_memsz = u32::from_le_bytes(image[base + 20..base + 24].try_into().unwrap());
            let p_flags = u32::from_le_bytes(image[base + 24..base + 28].try_into().unwrap());
            segments.push(Segment {
                vaddr: p_vaddr,
                mem_size: p_memsz,
                file_size: p_filesz,
                file_offset: p_offset,
                writable: p_flags & PF_W != 0,
            });
        }
        if segments.is_empty() {
            return Err(VxpError::NotImplemented(
                "ELF image without loadable segments",
            ));
        }
        Ok(Self { entry, segments })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal ELF32 LE ARM image with one PT_LOAD segment.
    fn minimal_elf(entry: u32, vaddr: u32, data: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; 52 + 32 + data.len()];
        image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        image[4] = 1; // ELFCLASS32
        image[5] = 1; // little-endian
        image[6] = 1; // EV_CURRENT
        image[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        image[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        image[24..28].copy_from_slice(&entry.to_le_bytes());
        image[28..32].copy_from_slice(&52u32.to_le_bytes()); // e_phoff
        image[42..44].copy_from_slice(&32u16.to_le_bytes()); // e_phentsize
        image[44..46].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
                                                            // Program header 0: PT_LOAD at 52.
        let ph = 52;
        image[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        image[ph + 4..ph + 8].copy_from_slice(&(52 + 32u32).to_le_bytes()); // p_offset
        image[ph + 12..ph + 16].copy_from_slice(&vaddr.to_le_bytes());
        image[ph + 16..ph + 20].copy_from_slice(&(data.len() as u32).to_le_bytes());
        image[ph + 20..ph + 24].copy_from_slice(&(data.len() as u32).to_le_bytes());
        image[ph + 24..ph + 28].copy_from_slice(&6u32.to_le_bytes()); // PF_R | PF_W
        let start = 52 + 32;
        image[start..start + data.len()].copy_from_slice(data);
        image
    }

    #[test]
    fn parses_segments_and_entry() {
        let image = minimal_elf(0x1000C, 0x10000, b"code");
        let elf = ElfImage::parse(&image).unwrap();
        assert_eq!(elf.entry, 0x1000C);
        assert_eq!(elf.segments.len(), 1);
        let seg = &elf.segments[0];
        assert_eq!(seg.vaddr, 0x10000);
        assert!(seg.writable);
        assert_eq!(seg.data(&image).unwrap(), b"code");
    }

    #[test]
    fn rejects_non_elf_and_wrong_machine() {
        assert!(ElfImage::parse(&[0u8; 60]).is_err());
        let mut image = minimal_elf(0, 0, b"x");
        image[18..20].copy_from_slice(&3u16.to_le_bytes()); // x86
        assert!(ElfImage::parse(&image).is_err());
    }
}
