//! ELF image loading for `.vxp` / `.axf` packages.
//!
//! Packages are 32-bit little-endian ARM ELF images (e_machine 40). The
//! loader validates the header, enumerates the loadable segments, and
//! collects the dynamic relocations that a position-independent (`ET_DYN`)
//! image needs. [`crate::VxpMachine`] maps the segments into guest RAM at
//! boot and applies those relocations with the RAM base as the load bias.

use std::collections::HashMap;

use crate::error::VxpError;

/// e_machine value for ARM.
const EM_ARM: u16 = 40;
/// ELFCLASS32 / little-endian / current version markers.
const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const EV_CURRENT: u8 = 1;
/// Supported ELF file types: fixed-address and position-independent images.
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PF_W: u32 = 2;

pub const SHT_PROGBITS: u32 = 1;
const SHT_NOBITS: u32 = 8;
const SHF_WRITE: u32 = 1;
const SHF_ALLOC: u32 = 2;
const SHF_EXECINSTR: u32 = 4;

const DT_NULL: u32 = 0;
const DT_PLTRELSZ: u32 = 2;
const DT_STRTAB: u32 = 5;
const DT_SYMTAB: u32 = 6;
const DT_RELA: u32 = 7;
const DT_RELASZ: u32 = 8;
const DT_RELAENT: u32 = 9;
const DT_STRSZ: u32 = 10;
const DT_SYMENT: u32 = 11;
const DT_REL: u32 = 17;
const DT_RELSZ: u32 = 18;
const DT_RELENT: u32 = 19;
const DT_PLTREL: u32 = 20;
const DT_JMPREL: u32 = 23;

const R_ARM_ABS32: u32 = 2;
const R_ARM_JUMP_SLOT: u32 = 22;
const R_ARM_RELATIVE: u32 = 23;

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
            .ok_or(VxpError::MalformedDynamicTable("segment overflow"))?;
        image
            .get(start..end)
            .ok_or(VxpError::MalformedDynamicTable("segment outside image"))
    }
}

/// A dynamic symbol referenced by a relocation.
#[derive(Debug, Clone)]
pub struct DynamicSymbol {
    /// Symbol name from `.dynstr`.
    pub name: String,
    /// Link-time value (already relative to the ELF load bias).
    pub value: u32,
    /// Whether the symbol is defined in this image.
    pub defined: bool,
}

/// How an ARM dynamic relocation is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelocationKind {
    /// `B + A`: add the load bias to the stored address.
    Relative,
    /// `B + S + A`: resolve a symbol against the load bias.
    Abs32,
    /// A PLT GOT slot; treated like `Abs32` in the flat guest address space.
    JumpSlot,
}

/// A single dynamic relocation waiting to be applied at boot.
#[derive(Debug, Clone)]
pub struct Relocation {
    /// Virtual address of the word to patch.
    pub target: u32,
    /// Relocation operation.
    pub kind: RelocationKind,
    /// Explicit addend (`RELA`) or implicit addend read from `target` (`REL`).
    pub addend: u32,
    /// Symbol reference for symbol-based relocations.
    pub symbol: Option<DynamicSymbol>,
}

/// A section header entry (`sh_type`/`sh_flags`/address range).
#[derive(Debug, Clone, Copy)]
pub struct Section {
    pub kind: u32,
    pub flags: u32,
    pub addr: u32,
    pub offset: u32,
    pub size: u32,
}

impl Section {
    pub fn is_alloc(&self) -> bool {
        self.flags & SHF_ALLOC != 0
    }

    fn is_exec(&self) -> bool {
        self.flags & SHF_EXECINSTR != 0
    }

    pub fn is_writable(&self) -> bool {
        self.flags & SHF_WRITE != 0
    }

    fn end(&self) -> u32 {
        self.addr.saturating_add(self.size)
    }
}

/// A validated ELF image ready for segment extraction.
#[derive(Debug)]
pub struct ElfImage {
    /// Entry point virtual address.
    pub entry: u32,
    /// `PT_LOAD` segments in file order.
    pub segments: Vec<Segment>,
    /// Dynamic relocations collected from `DT_REL`, `DT_RELA`, and `DT_JMPREL`.
    pub relocations: Vec<Relocation>,
    /// Section headers, when the image carries a usable table.
    pub sections: Vec<Section>,
    /// VRE 1.x images link their writable data at address 0 and address it
    /// through the static base register (R9/SB). `Some(text_end)` marks such
    /// an image: the platform must place the RW block at `text_end` and set
    /// R9 to that address.
    pub text_end: Option<u32>,
    /// Total size of the relocatable RW block (`text_end`-relative).
    pub rw_size: Option<u32>,
    /// Offset inside the RW block where the platform writes the
    /// `vm_get_sym_entry` address. Discovered from the image's import stubs.
    pub resolver_slot: Option<u32>,
}

impl ElfImage {
    /// Parse and validate the ELF header, program headers, and dynamic table.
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
        if e_type != ET_EXEC && e_type != ET_DYN {
            return Err(VxpError::NotImplemented("unsupported ELF file type"));
        }
        let entry = u32::from_le_bytes([image[24], image[25], image[26], image[27]]);
        let phoff = u32::from_le_bytes([image[28], image[29], image[30], image[31]]) as usize;
        let phentsize = u16::from_le_bytes([image[42], image[43]]) as usize;
        let phnum = u16::from_le_bytes([image[44], image[45]]) as usize;
        if phentsize != 32 {
            return Err(VxpError::NotImplemented("unexpected program header size"));
        }
        let ph_end = phoff
            .checked_add(
                phnum
                    .checked_mul(phentsize)
                    .ok_or(VxpError::MalformedDynamicTable("program header overflow"))?,
            )
            .ok_or(VxpError::MalformedDynamicTable("program header overflow"))?;
        if ph_end > image.len() {
            return Err(VxpError::NotImplemented(
                "program header table outside image",
            ));
        }
        let sections = parse_sections(image);

        let mut segments = Vec::new();
        let mut dynamic = None;
        for i in 0..phnum {
            let base = phoff + i * phentsize;
            let p_type = u32::from_le_bytes(image[base..base + 4].try_into().unwrap());
            let p_offset = u32::from_le_bytes(image[base + 4..base + 8].try_into().unwrap());
            let p_vaddr = u32::from_le_bytes(image[base + 12..base + 16].try_into().unwrap());
            let p_filesz = u32::from_le_bytes(image[base + 16..base + 20].try_into().unwrap());
            let p_memsz = u32::from_le_bytes(image[base + 20..base + 24].try_into().unwrap());
            let p_flags = u32::from_le_bytes(image[base + 24..base + 28].try_into().unwrap());
            match p_type {
                PT_LOAD => {
                    // Some VRE packers move the section and program header
                    // tables to the front of the file and leave `p_offset`
                    // pointing at the old header area. Trust the executable
                    // section when the program header still points inside
                    // the header tables.
                    let file_offset = if (p_offset as usize) < ph_end {
                        sections
                            .iter()
                            .find(|s| s.kind == SHT_PROGBITS && s.is_exec() && s.addr == p_vaddr)
                            .map(|s| s.offset)
                            .unwrap_or(p_offset)
                    } else {
                        p_offset
                    };
                    segments.push(Segment {
                        vaddr: p_vaddr,
                        mem_size: p_memsz,
                        file_size: p_filesz,
                        file_offset,
                        writable: p_flags & PF_W != 0,
                    })
                }
                PT_DYNAMIC => {
                    dynamic = Some((p_offset as usize, p_filesz as usize));
                }
                _ => {}
            }
        }
        if segments.is_empty() {
            return Err(VxpError::NotImplemented(
                "ELF image without loadable segments",
            ));
        }
        let relocations = parse_relocations(image, &segments, dynamic)?;
        let (text_end, rw_size) = vre_layout(&sections, entry);
        let resolver_slot = if text_end.is_some() {
            find_resolver_slot(image, &sections)
        } else {
            None
        };
        if std::env::var_os("VXP_DUMP_LAYOUT").is_some() {
            eprintln!(
                "elf: entry={entry:#x} sections={} vre={:?}/{:?} resolver_slot={:?}",
                sections.len(),
                text_end,
                rw_size,
                resolver_slot
            );
            for s in &sections {
                eprintln!(
                    "  sec kind={} flags={:#x} addr={:#x} off={:#x} size={:#x}",
                    s.kind, s.flags, s.addr, s.offset, s.size
                );
            }
        }
        Ok(Self {
            entry,
            segments,
            relocations,
            sections,
            text_end,
            rw_size,
            resolver_slot,
        })
    }
}

/// Read the section header table when it is well formed; a broken table is
/// only informational for this loader, so it degrades to an empty list.
fn parse_sections(image: &[u8]) -> Vec<Section> {
    let shoff = u32::from_le_bytes([image[32], image[33], image[34], image[35]]) as usize;
    let shentsize = u16::from_le_bytes([image[46], image[47]]) as usize;
    let shnum = u16::from_le_bytes([image[48], image[49]]) as usize;
    if shnum == 0 || shentsize != 40 {
        return Vec::new();
    }
    let Some(end) = shoff.checked_add(shnum * shentsize) else {
        return Vec::new();
    };
    if end > image.len() {
        return Vec::new();
    }
    (0..shnum)
        .map(|i| {
            let base = shoff + i * shentsize;
            let word = |offset: usize| {
                u32::from_le_bytes(image[base + offset..base + offset + 4].try_into().unwrap())
            };
            Section {
                kind: word(4),
                flags: word(8),
                addr: word(12),
                offset: word(16),
                size: word(20),
            }
        })
        .collect()
}

/// Detect the VRE 1.x layout: writable sections linked at address 0 while
/// the executable section sits at its normal `0x8000`-style base. Returns
/// the end of the executable area (the RW base) and the RW block size.
fn vre_layout(sections: &[Section], entry: u32) -> (Option<u32>, Option<u32>) {
    let exec_base = sections
        .iter()
        .filter(|s| s.is_alloc() && s.is_exec() && s.addr != 0)
        .map(|s| s.addr)
        .min();
    let Some(exec_base) = exec_base else {
        return (None, None);
    };
    let mut text_end = 0u32;
    let mut rw_end = 0u32;
    let mut relocatable = false;
    for section in sections {
        if !section.is_alloc() || section.size == 0 {
            continue;
        }
        if section.is_exec() && section.addr >= exec_base {
            text_end = text_end.max(section.end());
        } else if section.is_writable() && section.kind != SHT_NOBITS && section.addr < exec_base {
            // Writable data linked at a low address is SB-relative.
            rw_end = rw_end.max(section.end());
            relocatable = true;
        } else if section.kind == SHT_NOBITS && section.is_writable() && section.addr < exec_base {
            rw_end = rw_end.max(section.end());
            relocatable = true;
        }
    }
    if !relocatable || text_end <= entry {
        return (None, None);
    }
    // A large SB-relative initialized section can put its BSS above the
    // executable's link base. The adjoining BSS still belongs to RW.
    for section in sections {
        if section.kind == SHT_NOBITS
            && section.is_alloc()
            && section.is_writable()
            && section.addr == rw_end
        {
            rw_end = section.end();
        }
    }
    (Some(text_end), Some(rw_end))
}

#[cfg(test)]
#[test]
fn vre_bss_after_large_static_data_stays_in_the_writable_block() {
    let sections = [
        Section {
            kind: SHT_PROGBITS,
            flags: 6,
            addr: 0x8000,
            offset: 0x34,
            size: 0x5000,
        },
        Section {
            kind: SHT_PROGBITS,
            flags: 3,
            addr: 0,
            offset: 0x5034,
            size: 0x10000,
        },
        Section {
            kind: SHT_NOBITS,
            flags: 3,
            addr: 0x10000,
            offset: 0x15034,
            size: 0x1000,
        },
    ];
    assert_eq!(vre_layout(&sections, 0x8000), (Some(0xd000), Some(0x11000)));
}

/// Find the RW-relative slot where the platform must publish the
/// `vm_get_sym_entry` address. VRE images contain one import stub per API
/// function; both the ARM and Thumb stub shapes load the resolver from a
/// fixed RW slot, so the slot is recovered from the first stub that parses.
fn find_resolver_slot(image: &[u8], sections: &[Section]) -> Option<u32> {
    for section in sections {
        if section.kind != SHT_PROGBITS || !section.is_alloc() || !section.is_exec() {
            continue;
        }
        let start = section.offset as usize;
        let end = start.saturating_add(section.size as usize).min(image.len());
        if start >= end {
            continue;
        }
        let data = &image[start..end];
        if let Some(slot) = scan_arm_stub(data) {
            return Some(slot);
        }
        if let Some(slot) = scan_thumb_stub(data, section.addr) {
            return Some(slot);
        }
        // Last resort: the shape the older scans do not recognise. It is
        // tried after them because a literal scan can match read-only data
        // that happens to look like a stub.
        if let Some(slot) = scan_resolver_literal(data) {
            return Some(slot);
        }
    }
    None
}

/// The resolver slot of a header-less (compressed) image.
///
/// Flat images have no section table, so the scan runs over the whole payload;
/// the code and the read-only data both live there and only the import stubs
/// match the shape being looked for.
pub fn find_flat_resolver_slot(image: &[u8]) -> Option<u32> {
    scan_resolver_literal(image).or_else(|| scan_arm_stub(image))
}

/// ARM lazy-resolver shape used by the toolchain's later output:
///
/// ```text
/// ldr  r1, [pc, #n]      ; resolver slot offset
/// add  r0, pc, #k        ; symbol name
/// add  r1, r1, sb        ; r1 = &slot
/// ldr  r1, [r1]          ; r1 = vm_get_sym_entry
/// blx  r1
/// ```
///
/// Unlike the older stub this one has no `ldr r0,[r4,#0xc]` fast path, so the
/// slot offset only exists as a literal — which makes it far easier to read:
/// the literal is the value itself.
fn scan_resolver_literal(data: &[u8]) -> Option<u32> {
    let mut offset = 12usize;
    while offset + 12 <= data.len() {
        // add rX, rX, sb
        let add = word_at(data, offset)?;
        let reg = (add >> 12) & 0xF;
        let is_add_sb =
            add & 0x0FEF_0000 == 0x0080_0000 && add & 0xFF == 0x09 && (add >> 16) & 0xF == reg;
        if !is_add_sb {
            offset += 4;
            continue;
        }
        // ldr rX, [rX] ; blx rX
        let load = word_at(data, offset + 4)?;
        let call = word_at(data, offset + 8)?;
        if load & 0xFFFF_0000 != 0xE590_0000
            || (load >> 16) & 0xF != reg
            || (load >> 12) & 0xF != reg
            || call & 0x0FFF_FFF0 != 0x012F_FF30
            || (call & 0xF) != reg
        {
            offset += 4;
            continue;
        }
        // `add r0, pc, #k` supplies the name a couple of instructions above.
        let name_loaded = (2..=3).any(|back| {
            offset
                .checked_sub(back * 4)
                .and_then(|at| word_at(data, at))
                .is_some_and(|insn| insn & 0xFFFF_F000 == 0xE28F_0000)
        });
        if !name_loaded {
            offset += 4;
            continue;
        }
        // The matching `ldr rX, [pc, #n]` a few words earlier holds the slot.
        for back in (8..32).step_by(4) {
            if offset < back {
                break;
            }
            let at = offset - back;
            let insn = word_at(data, at)?;
            if insn & 0xFFFF_F000 != 0xE59F_0000 || (insn >> 12) & 0xF != reg {
                continue;
            }
            let literal = at + 8 + (insn & 0xFFF) as usize;
            let slot = word_at(data, literal)?;
            // A slot offset addresses the writable block, so it is small;
            // anything else means the literal was code, not an offset.
            if slot < 0x1000 {
                return Some(slot);
            }
            break;
        }
        offset += 4;
    }
    None
}

fn word_at(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn half_at(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..offset + 2)
        .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
}

/// ARM stub shape:
/// `ldr r4,[pc,#n]; add r4,r4,r9; ldr r0,[r4,#c]; cmp r0,#0; bne; ldr r1,[r4,#0x220]`
fn scan_arm_stub(data: &[u8]) -> Option<u32> {
    let mut offset = 20usize;
    while offset + 4 <= data.len() {
        if word_at(data, offset)? != 0xE594_1220 {
            offset += 4;
            continue;
        }
        let bne = word_at(data, offset - 4)?;
        let cmp = word_at(data, offset - 8)?;
        let load = word_at(data, offset - 12)?;
        if bne & 0xFF00_0000 != 0x1A00_0000
            || cmp != 0xE350_0000
            || load & 0xFFFF_F000 != 0xE594_0000
        {
            offset += 4;
            continue;
        }
        // Locate `add r4, r4, r9` a few instructions earlier.
        let mut add_pos = None;
        for back in (16..48).step_by(4) {
            if offset < back {
                break;
            }
            if word_at(data, offset - back)? == 0xE084_4009 {
                add_pos = Some(offset - back);
                break;
            }
        }
        let Some(add_pos) = add_pos else {
            offset += 4;
            continue;
        };
        let mut found = None;
        for back in (4..64).step_by(4) {
            if add_pos < back {
                break;
            }
            let k = add_pos - back;
            let insn = word_at(data, k)?;
            if insn & 0x0FFF_0000 == 0x059F_0000 && (insn >> 12) & 0xF == 4 {
                let literal = k + 8 + (insn & 0xFFF) as usize;
                if let Some(table) = word_at(data, literal) {
                    found = Some(table.wrapping_add(0x220));
                }
                break;
            }
        }
        if found.is_some() {
            return found;
        }
        offset += 4;
    }
    None
}

/// Thumb stub shape:
/// `ldr r1,[pc,#n]; add r1,sb; ldr r1,[r1]; blx r1` with the name pointer
/// materialised by `adr r0, #k` in between. The literal is the RW slot.
fn scan_thumb_stub(data: &[u8], section_addr: u32) -> Option<u32> {
    // add r1, sb / ldr r1, [r1] / blx r1
    let tail = [0x4449u16, 0x6809, 0x4788];
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        if half_at(data, offset)? != tail[0]
            || half_at(data, offset + 2)? != tail[1]
            || half_at(data, offset + 4)? != tail[2]
        {
            offset += 2;
            continue;
        }
        for back in (2..24).step_by(2) {
            if offset < back {
                break;
            }
            let k = offset - back;
            let insn = half_at(data, k)?;
            if insn & 0xFF00 == 0x4900 {
                let va = section_addr as usize + k;
                let literal_va = ((va + 4) & !3) + (insn & 0xFF) as usize * 4;
                let literal = literal_va.wrapping_sub(section_addr as usize);
                if let Some(slot) = word_at(data, literal) {
                    return Some(slot);
                }
                break;
            }
        }
        offset += 2;
    }
    None
}

fn slice<'a>(
    image: &'a [u8],
    offset: usize,
    len: usize,
    what: &'static str,
) -> Result<&'a [u8], VxpError> {
    let end = offset
        .checked_add(len)
        .ok_or(VxpError::MalformedDynamicTable("offset overflow"))?;
    image
        .get(offset..end)
        .ok_or(VxpError::MalformedDynamicTable(what))
}

fn read_u16(image: &[u8], offset: usize) -> Result<u16, VxpError> {
    let bytes = slice(image, offset, 2, "truncated u16")?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(image: &[u8], offset: usize) -> Result<u32, VxpError> {
    let bytes = slice(image, offset, 4, "truncated u32")?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Translate an ELF virtual address into a file offset inside a file-backed
/// `PT_LOAD` segment. Dynamic table entries store virtual addresses; the
/// on-disk data may live at a different offset when `p_vaddr != p_offset`.
fn vaddr_to_offset(segments: &[Segment], addr: u32, len: usize) -> Result<usize, VxpError> {
    for segment in segments {
        let Some(delta) = addr.checked_sub(segment.vaddr) else {
            continue;
        };
        let delta = delta as usize;
        if delta <= segment.file_size as usize && len <= segment.file_size as usize - delta {
            return (segment.file_offset as usize)
                .checked_add(delta)
                .ok_or(VxpError::MalformedDynamicTable("file offset overflow"));
        }
    }
    Err(VxpError::MalformedDynamicTable(
        "dynamic address outside a file-backed segment",
    ))
}

#[derive(Debug, Clone, Copy)]
struct RawRelocation {
    target: u32,
    info: u32,
    addend: Option<u32>,
}

fn parse_relocations(
    image: &[u8],
    segments: &[Segment],
    dynamic: Option<(usize, usize)>,
) -> Result<Vec<Relocation>, VxpError> {
    let Some((dyn_offset, dyn_size)) = dynamic else {
        return Ok(Vec::new());
    };

    let mut entries = HashMap::new();
    let mut cursor = dyn_offset;
    let dyn_end = dyn_offset
        .checked_add(dyn_size)
        .ok_or(VxpError::MalformedDynamicTable("dynamic table overflow"))?;
    while cursor + 8 <= dyn_end {
        let tag = read_u32(image, cursor)?;
        let value = read_u32(image, cursor + 4)?;
        cursor += 8;
        if tag == DT_NULL {
            break;
        }
        entries.insert(tag, value);
    }

    let mut raw = Vec::new();
    let mut max_symbol = 0u32;

    if let Some(&rel_addr) = entries.get(&DT_REL) {
        let rel_size = entries.get(&DT_RELSZ).copied().unwrap_or(0) as usize;
        let rel_ent = entries.get(&DT_RELENT).copied().unwrap_or(8) as usize;
        if rel_ent != 8 {
            return Err(VxpError::MalformedDynamicTable("unexpected DT_RELENT"));
        }
        let start = vaddr_to_offset(segments, rel_addr, rel_size)?;
        for i in 0..rel_size / 8 {
            let base = start + i * 8;
            let target = read_u32(image, base)?;
            let info = read_u32(image, base + 4)?;
            max_symbol = max_symbol.max(info >> 8);
            raw.push(RawRelocation {
                target,
                info,
                addend: None,
            });
        }
    }

    if let Some(&rela_addr) = entries.get(&DT_RELA) {
        let rela_size = entries.get(&DT_RELASZ).copied().unwrap_or(0) as usize;
        let rela_ent = entries.get(&DT_RELAENT).copied().unwrap_or(12) as usize;
        if rela_ent != 12 {
            return Err(VxpError::MalformedDynamicTable("unexpected DT_RELAENT"));
        }
        let start = vaddr_to_offset(segments, rela_addr, rela_size)?;
        for i in 0..rela_size / 12 {
            let base = start + i * 12;
            let target = read_u32(image, base)?;
            let info = read_u32(image, base + 4)?;
            let addend = read_u32(image, base + 8)?;
            max_symbol = max_symbol.max(info >> 8);
            raw.push(RawRelocation {
                target,
                info,
                addend: Some(addend),
            });
        }
    }

    if let Some(&jmp_addr) = entries.get(&DT_JMPREL) {
        let plt_size = entries.get(&DT_PLTRELSZ).copied().unwrap_or(0) as usize;
        let plt_rel = entries.get(&DT_PLTREL).copied().unwrap_or(DT_REL);
        match plt_rel {
            DT_REL => {
                let start = vaddr_to_offset(segments, jmp_addr, plt_size)?;
                for i in 0..plt_size / 8 {
                    let base = start + i * 8;
                    let target = read_u32(image, base)?;
                    let info = read_u32(image, base + 4)?;
                    max_symbol = max_symbol.max(info >> 8);
                    raw.push(RawRelocation {
                        target,
                        info,
                        addend: None,
                    });
                }
            }
            DT_RELA => {
                let start = vaddr_to_offset(segments, jmp_addr, plt_size)?;
                for i in 0..plt_size / 12 {
                    let base = start + i * 12;
                    let target = read_u32(image, base)?;
                    let info = read_u32(image, base + 4)?;
                    let addend = read_u32(image, base + 8)?;
                    max_symbol = max_symbol.max(info >> 8);
                    raw.push(RawRelocation {
                        target,
                        info,
                        addend: Some(addend),
                    });
                }
            }
            _ => {
                return Err(VxpError::MalformedDynamicTable(
                    "unsupported DT_PLTREL encoding",
                ))
            }
        }
    }

    if raw.is_empty() {
        return Ok(Vec::new());
    }

    let mut symbols = Vec::new();
    if max_symbol > 0 {
        let symtab_addr = *entries
            .get(&DT_SYMTAB)
            .ok_or(VxpError::MalformedDynamicTable("missing DT_SYMTAB"))?;
        let sym_ent = entries.get(&DT_SYMENT).copied().unwrap_or(16) as usize;
        if sym_ent != 16 {
            return Err(VxpError::MalformedDynamicTable("unexpected DT_SYMENT"));
        }
        let strtab_addr = *entries
            .get(&DT_STRTAB)
            .ok_or(VxpError::MalformedDynamicTable("missing DT_STRTAB"))?;
        let strtab_size = entries.get(&DT_STRSZ).copied().unwrap_or(0) as usize;
        let strtab_offset = vaddr_to_offset(segments, strtab_addr, strtab_size)?;
        let strtab = slice(
            image,
            strtab_offset,
            strtab_size,
            "dynamic string table outside image",
        )?;
        let symbol_count = max_symbol as usize + 1;
        let symtab_offset = vaddr_to_offset(
            segments,
            symtab_addr,
            symbol_count
                .checked_mul(16)
                .ok_or(VxpError::MalformedDynamicTable("symbol table overflow"))?,
        )?;
        for i in 0..symbol_count {
            let base = symtab_offset + i * 16;
            let name_offset = read_u32(image, base)? as usize;
            let value = read_u32(image, base + 4)?;
            let section = read_u16(image, base + 14)?;
            let name_bytes = if name_offset < strtab_size {
                let end = strtab[name_offset..]
                    .iter()
                    .position(|b| *b == 0)
                    .map(|n| name_offset + n)
                    .unwrap_or(strtab_size);
                &strtab[name_offset..end]
            } else {
                return Err(VxpError::MalformedDynamicTable(
                    "symbol name outside dynamic string table",
                ));
            };
            symbols.push(DynamicSymbol {
                name: String::from_utf8_lossy(name_bytes).into_owned(),
                value,
                defined: section != 0,
            });
        }
    }

    let mut relocations = Vec::with_capacity(raw.len());
    for entry in raw {
        let kind = match entry.info & 0xff {
            R_ARM_RELATIVE => RelocationKind::Relative,
            R_ARM_ABS32 => RelocationKind::Abs32,
            R_ARM_JUMP_SLOT => RelocationKind::JumpSlot,
            other => return Err(VxpError::UnsupportedRelocation(other, entry.target)),
        };
        let addend = match entry.addend {
            Some(addend) => addend,
            None => {
                let target_offset = vaddr_to_offset(segments, entry.target, 4)?;
                read_u32(image, target_offset)?
            }
        };
        let symbol = if kind == RelocationKind::Relative {
            None
        } else {
            let index = (entry.info >> 8) as usize;
            Some(
                symbols
                    .get(index)
                    .cloned()
                    .ok_or(VxpError::MalformedDynamicTable(
                        "relocation symbol out of range",
                    ))?,
            )
        };
        relocations.push(Relocation {
            target: entry.target,
            kind,
            addend,
            symbol,
        });
    }
    Ok(relocations)
}

/// Build a tiny `ET_DYN` ELF32 image with one loadable segment and one
/// dynamic relocation. Used by loader and machine regression tests.
#[cfg(test)]
pub fn test_et_dyn_image(reloc_type: u32, symbol_index: u32) -> (Vec<u8>, u32) {
    let phoff = 52usize;
    let phnum = 2usize;
    let target_offset = phoff + phnum * 32;
    let rel_offset = target_offset + 4;
    let dyn_offset = rel_offset + 8;
    let str_offset = dyn_offset + 8 * 8;
    let strtab: &[u8] = b"\0unresolved\0";
    let sym_offset = str_offset + strtab.len();
    let symbol_count = if symbol_index > 0 { 2 } else { 1 };
    let total = sym_offset + symbol_count * 16;

    let mut image = vec![0u8; total];
    image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
    image[4] = ELFCLASS32;
    image[5] = ELFDATA2LSB;
    image[6] = EV_CURRENT;
    image[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
    image[18..20].copy_from_slice(&EM_ARM.to_le_bytes());
    image[24..28].copy_from_slice(&(target_offset as u32 + 4).to_le_bytes());
    image[28..32].copy_from_slice(&(phoff as u32).to_le_bytes());
    image[42..44].copy_from_slice(&32u16.to_le_bytes());
    image[44..46].copy_from_slice(&(phnum as u16).to_le_bytes());

    let load_ph = phoff;
    image[load_ph..load_ph + 4].copy_from_slice(&PT_LOAD.to_le_bytes());
    image[load_ph + 4..load_ph + 8].copy_from_slice(&0u32.to_le_bytes());
    image[load_ph + 16..load_ph + 20].copy_from_slice(&(total as u32).to_le_bytes());
    image[load_ph + 20..load_ph + 24].copy_from_slice(&(total as u32).to_le_bytes());
    image[load_ph + 24..load_ph + 28].copy_from_slice(&7u32.to_le_bytes());

    let dyn_ph = phoff + 32;
    image[dyn_ph..dyn_ph + 4].copy_from_slice(&PT_DYNAMIC.to_le_bytes());
    image[dyn_ph + 4..dyn_ph + 8].copy_from_slice(&(dyn_offset as u32).to_le_bytes());
    image[dyn_ph + 12..dyn_ph + 16].copy_from_slice(&(dyn_offset as u32).to_le_bytes());
    image[dyn_ph + 16..dyn_ph + 20].copy_from_slice(&(8u32 * 8).to_le_bytes());
    image[dyn_ph + 20..dyn_ph + 24].copy_from_slice(&(8u32 * 8).to_le_bytes());
    image[dyn_ph + 24..dyn_ph + 28].copy_from_slice(&6u32.to_le_bytes());

    image[target_offset..target_offset + 4].copy_from_slice(&0x1234u32.to_le_bytes());
    image[rel_offset..rel_offset + 4].copy_from_slice(&(target_offset as u32).to_le_bytes());
    image[rel_offset + 4..rel_offset + 8]
        .copy_from_slice(&((symbol_index << 8) | reloc_type).to_le_bytes());

    let mut dyn_cursor = dyn_offset;
    for (tag, value) in [
        (DT_STRTAB, str_offset as u32),
        (DT_STRSZ, strtab.len() as u32),
        (DT_SYMTAB, sym_offset as u32),
        (DT_SYMENT, 16),
        (DT_REL, rel_offset as u32),
        (DT_RELSZ, 8),
        (DT_RELENT, 8),
        (DT_NULL, 0),
    ] {
        image[dyn_cursor..dyn_cursor + 4].copy_from_slice(&tag.to_le_bytes());
        image[dyn_cursor + 4..dyn_cursor + 8].copy_from_slice(&value.to_le_bytes());
        dyn_cursor += 8;
    }

    image[str_offset..str_offset + strtab.len()].copy_from_slice(strtab);
    if symbol_index > 0 {
        let sym = sym_offset + 16;
        image[sym..sym + 4].copy_from_slice(&1u32.to_le_bytes()); // st_name
        image[sym + 4..sym + 8].copy_from_slice(&0u32.to_le_bytes()); // st_value
        image[sym + 12..sym + 13].copy_from_slice(&0x10u8.to_le_bytes()); // STB_GLOBAL
        image[sym + 14..sym + 16].copy_from_slice(&0u16.to_le_bytes()); // SHN_UNDEF
    }

    (image, target_offset as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal ELF32 LE ARM image with one PT_LOAD segment.
    fn minimal_elf(entry: u32, vaddr: u32, data: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; 52 + 32 + data.len()];
        image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        image[4] = ELFCLASS32;
        image[5] = ELFDATA2LSB;
        image[6] = EV_CURRENT;
        image[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
        image[18..20].copy_from_slice(&EM_ARM.to_le_bytes());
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
        assert!(elf.relocations.is_empty());
    }

    #[test]
    fn rejects_non_elf_and_wrong_machine() {
        assert!(ElfImage::parse(&[0u8; 60]).is_err());
        let mut image = minimal_elf(0, 0, b"x");
        image[18..20].copy_from_slice(&3u16.to_le_bytes()); // x86
        assert!(ElfImage::parse(&image).is_err());
    }

    #[test]
    fn parses_et_dyn_relative_relocation() {
        let (image, target) = test_et_dyn_image(R_ARM_RELATIVE, 0);
        let elf = ElfImage::parse(&image).unwrap();
        assert_eq!(elf.relocations.len(), 1);
        let reloc = &elf.relocations[0];
        assert_eq!(reloc.target, target);
        assert_eq!(reloc.kind, RelocationKind::Relative);
        assert_eq!(reloc.addend, 0x1234);
        assert!(reloc.symbol.is_none());
    }

    #[test]
    fn rejects_unsupported_relocation_type() {
        let (image, _) = test_et_dyn_image(0x7f, 0);
        assert!(matches!(
            ElfImage::parse(&image),
            Err(VxpError::UnsupportedRelocation(0x7f, _))
        ));
    }

    #[test]
    fn parses_undefined_dynamic_symbol() {
        let (image, _) = test_et_dyn_image(R_ARM_ABS32, 1);
        let elf = ElfImage::parse(&image).unwrap();
        let symbol = elf.relocations[0].symbol.as_ref().unwrap();
        assert_eq!(symbol.name, "unresolved");
        assert!(!symbol.defined);
    }
}
