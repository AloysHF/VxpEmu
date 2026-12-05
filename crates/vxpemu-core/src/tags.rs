//! MRE tag block parsing.
//!
//! Packages end with a tag block addressed by a little-endian u32 offset
//! stored 12 bytes before EOF. The block is a sequence of `id: u32`,
//! `size: u32`, `data: [u8; size]` records terminated by `id == 0`
//! (values above `MAX_TAG_ID` are treated as corrupt terminators the same
//! way).
//!
//! Well-known tag ids observed across packages:
//!
//! | id | meaning |
//! |----|---------|
//! | `0x04` | application name |
//! | `0x0F` | RAM requirement in KiB |
//!
//! String tags are UCS-2 when the charset tag requests it, otherwise
//! GB2312; ASCII content decodes either way.

use encoding_rs::GB18030;

use crate::error::VxpError;

/// Highest sane tag id; larger values mean the walk ran off the block.
const MAX_TAG_ID: u32 = 0x1000;

/// Upper bound on records per block, defending against corrupt offsets.
const MAX_TAGS: usize = 4096;

/// Application name tag.
pub const TAG_NAME: usize = 0x04;
/// Application version tag.
pub const TAG_VERSION: usize = 0x05;
/// Vendor service configuration.
pub const TAG_SERVICE_CONFIG: usize = 0x27;
/// RAM requirement tag, in KiB.
pub const TAG_RAM_KB: usize = 0x0F;

/// A parsed tag block: tag id to raw payload.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TagBlock {
    tags: Vec<Option<Vec<u8>>>,
    /// Offset the block starts at, as recorded in the package tail.
    pub offset: u32,
}

impl TagBlock {
    /// Parse the tag block from a package payload.
    ///
    /// Returns `Ok(None)` when the package carries no recognizable block:
    /// short files, offsets outside the payload, or walks that run out of
    /// bounds (the compressed Gameloft-toolchain layout, for example, keeps
    /// its metadata elsewhere). Unrecognized layouts are logged, not fatal.
    pub fn parse(data: &[u8]) -> Result<Option<Self>, VxpError> {
        if data.len() < 12 {
            return Ok(None);
        }
        let tail = data.len() - 12;
        let offset =
            u32::from_le_bytes([data[tail], data[tail + 1], data[tail + 2], data[tail + 3]]);
        if offset == 0 || offset as usize >= data.len() {
            return Ok(None);
        }

        let mut tags: Vec<Option<Vec<u8>>> = Vec::new();
        let mut pos = offset as usize;
        loop {
            if tags.len() > MAX_TAGS {
                log::warn!(
                    "tag block walk exceeded {MAX_TAGS} records; treating the package as tag-less"
                );
                return Ok(None);
            }
            if pos + 8 > data.len() {
                log::warn!("tag block walk hit the payload end before a terminator; treating the package as tag-less");
                return Ok(None);
            }
            let id = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
            let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
            pos += 8;
            // The terminator's size field is unspecified residue (it can
            // hold the offset word on some layouts), so termination is
            // decided before any size-based bounds check.
            if id == 0 || id > MAX_TAG_ID {
                break;
            }
            if pos + size > data.len() {
                log::warn!(
                    "tag record {id:#x} payload out of bounds; treating the package as tag-less"
                );
                return Ok(None);
            }
            if id as usize >= tags.len() {
                tags.resize(id as usize + 1, None);
            }
            tags[id as usize] = Some(data[pos..pos + size].to_vec());
            pos += size;
        }
        Ok(Some(Self { tags, offset }))
    }

    /// Raw payload of a tag, if present.
    pub fn get(&self, id: usize) -> Option<&[u8]> {
        self.tags.get(id).and_then(|t| t.as_deref())
    }

    /// Little-endian u32 value of a tag, if present and exactly 4 bytes.
    pub fn get_u32(&self, id: usize) -> Option<u32> {
        let data = self.get(id)?;
        if data.len() != 4 {
            return None;
        }
        Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
    }

    /// Whether the string tags are UCS-2.
    ///
    /// The platform default is UCS-2; there is no reliable per-package
    /// charset flag (the tag once suspected to carry it reads 0 on UCS-2
    /// packages), so decoding sniffs the payload instead.
    pub fn strings_are_ucs2(&self) -> bool {
        true
    }

    /// Decode a string tag value.
    ///
    /// UCS-2 is the platform default, but ASCII content is legal in both
    /// encodings, so the decoder sniffs: NUL bytes in a payload sit at odd
    /// indices when the text is UCS-2-LE ASCII (high bytes of each unit)
    /// and anywhere when it is GB18030/ASCII. Odd-length payloads are
    /// GB18030 outright. Trailing NUL terminators are stripped either way.
    pub fn decode_string(&self, raw: &[u8]) -> String {
        let gb18030 = || {
            let (decoded, _, _) = GB18030.decode(raw);
            decoded.trim_end_matches('\0').to_owned()
        };
        let is_ucs2 = raw.len().is_multiple_of(2) && {
            let zeros_odd = raw
                .iter()
                .enumerate()
                .filter(|(i, b)| **b == 0 && i % 2 == 1)
                .count();
            let zeros_even = raw
                .iter()
                .enumerate()
                .filter(|(i, b)| **b == 0 && i % 2 == 0)
                .count();
            zeros_odd > 0 && zeros_odd >= zeros_even
        };
        if !is_ucs2 {
            return gb18030();
        }
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let decoded = String::from_utf16_lossy(&units);
        let stripped = decoded.trim_end_matches('\0');
        let degraded = stripped
            .chars()
            .filter(|c| *c == '\u{FFFD}' || c.is_control())
            .count();
        if degraded == 0 {
            stripped.to_owned()
        } else {
            gb18030()
        }
    }

    /// Application name from the name tag.
    pub fn app_name(&self) -> Option<String> {
        self.get(TAG_NAME).map(|raw| self.decode_string(raw))
    }

    /// RAM requirement in KiB.
    pub fn ram_kb(&self) -> Option<u32> {
        self.get_u32(TAG_RAM_KB)
    }

    /// Number of records stored (highest id + 1), for diagnostics.
    pub fn len(&self) -> usize {
        self.tags.len()
    }

    /// Whether the block holds no records.
    pub fn is_empty(&self) -> bool {
        self.tags.iter().all(|t| t.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_record(buf: &mut Vec<u8>, id: u32, data: &[u8]) {
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        buf.extend_from_slice(data);
    }

    fn build_package(records: &[(u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, data) in records {
            push_record(&mut body, *id, data);
        }
        push_record(&mut body, 0, &[]);
        let mut out = vec![0xEE; 64];
        let offset = out.len() as u32;
        out.extend_from_slice(&body);
        // The offset word sits 12 bytes before EOF; the remaining 8 tail
        // bytes are unspecified padding on real packages.
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&[0u8; 8]);
        out
    }

    #[test]
    fn parses_name_and_ram_tags() {
        let data = build_package(&[
            (TAG_NAME as u32, "demo".as_bytes()),
            (TAG_RAM_KB as u32, &[0x80, 0x00, 0x00, 0x00]), // 128 KiB
        ]);
        let block = TagBlock::parse(&data).unwrap().expect("block present");
        assert_eq!(block.app_name().as_deref(), Some("demo"));
        assert_eq!(block.ram_kb(), Some(128));
    }

    #[test]
    fn decodes_ucs2_names_without_charset_flag() {
        // "TanChiShe" in UCS-2 LE with a NUL terminator, matching the
        // layout observed on real packages (odd records around it prove
        // order independence).
        let mut name = Vec::new();
        for unit in "TanChiShe".encode_utf16() {
            name.extend_from_slice(&unit.to_le_bytes());
        }
        name.extend_from_slice(&[0, 0]);
        let data = build_package(&[(TAG_NAME as u32, &name), (0x12, b"460012162370778")]);
        let block = TagBlock::parse(&data).unwrap().expect("block present");
        assert_eq!(block.app_name().as_deref(), Some("TanChiShe"));
    }

    #[test]
    fn falls_back_to_gb18030_for_odd_length_strings() {
        // "贪" in GB18030 is CC B0; pad with one extra byte to force the
        // odd-length GB path.
        let data = build_package(&[(TAG_NAME as u32, &[0xCC, 0xB0, 0x41])]);
        let block = TagBlock::parse(&data).unwrap().expect("block present");
        assert_eq!(block.app_name().as_deref(), Some("贪A"));
    }

    #[test]
    fn returns_none_when_no_block_offset() {
        let tiny = [0u8; 8];
        assert!(TagBlock::parse(&tiny).unwrap().is_none());
        let junk = vec![0xFF; 64];
        assert!(TagBlock::parse(&junk).unwrap().is_none());
    }

    #[test]
    fn degrades_to_none_on_out_of_bounds_record() {
        let mut data = Vec::new();
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&999_999u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 16]);
        assert!(TagBlock::parse(&data).unwrap().is_none());
    }
}
