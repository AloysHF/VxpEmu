//! `.vxp` / `.axf` package format detection and tag parsing.
//!
//! Three on-disk `.vxp` layouts exist:
//!
//! - **Regular**: ARM ELF image with an unpacked `.vm_res` resource section
//! - **Compressed** (historically produced by the Gameloft toolchain): the
//!   code and resource payloads are a single zlib stream; the icon stays
//!   unpacked. These files start with the zlib header bytes `0x78 0x9C` or
//!   `0x78 0xDA`
//! - **ELF**: raw ELF images used by IoT boards
//!
//! VRE 1.x packages use the `.axf` extension and are plain ARM ELF images.
//! MRE packages carry a trailing TLV tag block terminated by the ASCII
//! marker `VDE10`; the tags describe the application name, package id,
//! target resolution, RAM requirements, and compiler type.

use std::io::Read;

use crate::error::VxpError;

/// ASCII terminator of the MRE tag block.
pub const TAG_BLOCK_MAGIC: &[u8; 5] = b"VDE10";

/// How the package payload is stored on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageKind {
    /// Uncompressed ARM ELF image with unpacked resources.
    RegularVxp,
    /// zlib-compressed code and resources (`0x78` first byte).
    CompressedVxp,
    /// Raw ELF image (IoT boards).
    Elf,
    /// VRE 1.x ARM ELF container (`.axf`).
    LegacyAxf,
}

/// Basic metadata parsed from the package header and tag block.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PackageInfo {
    /// On-disk layout of the package.
    pub kind: PackageKind,
    /// Decompressed or as-is package payload, ready for further parsing.
    pub payload: Vec<u8>,
    /// Application name from the tag block, if present.
    pub app_name: Option<String>,
    /// Target screen width from the tag block, if present.
    pub width: Option<u16>,
    /// Target screen height from the tag block, if present.
    pub height: Option<u16>,
    /// Parsed tag block, when the package carries one.
    pub tags: Option<Box<crate::tags::TagBlock>>,
    /// Image-relative entry point; `Some` for the compressed layout (no
    /// ELF header), `None` for ELF-based layouts where the loader parses
    /// the entry from the image.
    pub entry_offset: Option<u32>,
}

impl PackageInfo {
    /// An info record with no name or resolution metadata.
    pub fn new(kind: PackageKind, payload: Vec<u8>) -> Self {
        Self {
            kind,
            payload,
            app_name: None,
            width: None,
            height: None,
            tags: None,
            entry_offset: None,
        }
    }
}

/// Classify a package by its leading bytes.
///
/// `.axf` files cannot be distinguished from a raw ELF `.vxp` by content
/// alone; callers should pass the file extension when it is known.
pub fn detect_package_kind(data: &[u8], extension: Option<&str>) -> Result<PackageKind, VxpError> {
    if data.len() < 2 {
        return Err(VxpError::TooSmall(data.len()));
    }
    let (b0, b1) = (data[0], data[1]);
    if b0 == 0x7F && b1 == b'E' {
        // ARM ELF magic (\x7fELF). VRE 1.x ships as `.axf`; MRE IoT packages
        // keep `.vxp`. Both are ELF containers.
        return Ok(match extension.map(|e| e.to_ascii_lowercase()) {
            Some(ext) if ext == "axf" => PackageKind::LegacyAxf,
            _ => PackageKind::Elf,
        });
    }
    // zlib streams start with 0x78 (CMF: deflate, 32K window) and a valid
    // FCHECK combination — 0x9C and 0xDA cover every package seen so far.
    if b0 == 0x78 && (b1 == 0x9C || b1 == 0xDA) {
        return Ok(PackageKind::CompressedVxp);
    }
    if b0 == 0x78 && (b1 & 0x20) == 0 {
        // Other valid zlib header variants still mean "compressed package".
        return Ok(PackageKind::CompressedVxp);
    }
    Ok(PackageKind::RegularVxp)
}

/// Inflate a compressed package payload.
///
/// Regular and ELF packages are returned as-is; the compressed layout is
/// reconstructed into a flat memory image by [`parse_compressed_image`]
/// before it reaches this helper, so the passthrough covers the rest.
pub fn package_payload(data: &[u8], kind: PackageKind) -> Result<Vec<u8>, VxpError> {
    match kind {
        PackageKind::RegularVxp | PackageKind::Elf | PackageKind::LegacyAxf => Ok(data.to_vec()),
        PackageKind::CompressedVxp => {
            let mut decoder = flate2::read::ZlibDecoder::new(data);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
    }
}

/// The compressed-package memory image, laid out as the firmware loads it:
/// decompressed RO at image offset 0, decompressed RW right after, and the
/// zero-initialized BSS tail (already zero in the vector). The entry point
/// is image offset 0.
#[derive(Debug, Clone)]
pub struct CompressedImage {
    pub payload: Vec<u8>,
    pub org_ro_size: u32,
    pub zi_size: u32,
}

/// Parse the compressed (Gameloft-toolchain) layout.
///
/// The file keeps the tag block and a `compress_ads_elf_info` descriptor at
/// its tail; the RO and RW sections are separate zlib streams referenced by
/// the descriptor rather than one big deflate stream over the whole file.
fn parse_compressed_image(data: &[u8], tags_offset: u32) -> Result<CompressedImage, VxpError> {
    if tags_offset < 4 {
        return Err(VxpError::NotImplemented(
            "compressed package without a tag offset",
        ));
    }
    let info_size_pos = tags_offset as usize - 4;
    if info_size_pos + 4 > data.len() {
        return Err(VxpError::NotImplemented(
            "compressed info size out of bounds",
        ));
    }
    let info_size = u32::from_le_bytes([
        data[info_size_pos],
        data[info_size_pos + 1],
        data[info_size_pos + 2],
        data[info_size_pos + 3],
    ]);
    if info_size != 36 {
        return Err(VxpError::NotImplemented(
            "compressed info block is not the 36-byte compress_ads_elf_info layout",
        ));
    }
    let info_start = info_size_pos - 36;
    let f = |i: usize| {
        u32::from_le_bytes([
            data[info_start + i * 4],
            data[info_start + i * 4 + 1],
            data[info_start + i * 4 + 2],
            data[info_start + i * 4 + 3],
        ])
    };
    let (ro_offset, ro_size, org_ro_size, rw_offset, rw_size, org_rw_size, zi_size) =
        (f(0), f(1), f(2), f(3), f(4), f(5), f(6));

    let inflate =
        |offset: u32, size: u32, expected: u32, what: &'static str| -> Result<Vec<u8>, VxpError> {
            let start = offset as usize;
            let end = start + size as usize;
            let stream = data
                .get(start..end)
                .ok_or(VxpError::NotImplemented("compressed section outside file"))?;
            let mut decoder = flate2::read::ZlibDecoder::new(stream);
            let mut out = Vec::with_capacity(expected as usize);
            decoder
                .read_to_end(&mut out)
                .map_err(|e| VxpError::InflateSection(what, e))?;
            if out.len() != expected as usize {
                return Err(VxpError::InflateSection(
                    what,
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("size mismatch: got {} want {}", out.len(), expected),
                    ),
                ));
            }
            Ok(out)
        };

    let ro = inflate(ro_offset, ro_size, org_ro_size, "RO")?;
    let rw = inflate(rw_offset, rw_size, org_rw_size, "RW")?;
    let mut payload = ro;
    payload.extend_from_slice(&rw);
    payload.resize(payload.len() + zi_size as usize, 0);

    Ok(CompressedImage {
        payload,
        org_ro_size,
        zi_size,
    })
}

/// Read the basic package info: layout classification, the memory image
/// (inflated/reconstructed where needed), and tag-block metadata.
///
/// The tag block always lives at the tail of the on-disk package, so it is
/// parsed from the raw bytes for every layout. `entry_offset` carries the
/// image-relative entry point (`Some` for the compressed layout, which has
/// no ELF header; ELF-based layouts resolve it through the loader).
pub fn read_package_info(data: &[u8], extension: Option<&str>) -> Result<PackageInfo, VxpError> {
    let kind = detect_package_kind(data, extension)?;
    let tags = match crate::tags::TagBlock::parse(data) {
        Ok(Some(t)) => Some(t),
        Ok(None) => panic!(
            "internal: parse None; len={} tail={:?}",
            data.len(),
            &data[data.len().saturating_sub(12)..]
        ),
        Err(e) => return Err(e),
    };

    let (payload, entry_offset) = if kind == PackageKind::CompressedVxp {
        let tags_offset = tags
            .as_ref()
            .map(|t| t.offset)
            .ok_or(VxpError::NotImplemented(
                "compressed package without a tag block",
            ));
        if let Err(e) = tags_offset {
            log::warn!("compressed: tags none; tail={:?}", &data[data.len() - 12..]);
            return Err(e);
        }
        let tags_offset = tags_offset.unwrap();
        let image = parse_compressed_image(data, tags_offset)?;
        (image.payload, Some(0))
    } else {
        (data.to_vec(), None)
    };

    let app_name = tags.as_ref().and_then(|t| t.app_name());
    Ok(PackageInfo {
        kind,
        payload,
        app_name,
        // Resolution tags are not decoded yet; the machine falls back to
        // the 240x320 default until the tag ids are calibrated on samples.
        width: None,
        height: None,
        tags: tags.map(Box::new),
        entry_offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_compressed_vxp_by_zlib_header() {
        let data = [0x78, 0xDA, 0xEC, 0x7D];
        assert_eq!(
            detect_package_kind(&data, Some("vxp")).unwrap(),
            PackageKind::CompressedVxp
        );
    }

    #[test]
    fn detects_elf_and_honors_axf_extension() {
        let mut data = vec![0x7Fu8, b'E'];
        data.extend_from_slice(b"LF");
        assert_eq!(
            detect_package_kind(&data, Some("vxp")).unwrap(),
            PackageKind::Elf
        );
        assert_eq!(
            detect_package_kind(&data, Some("axf")).unwrap(),
            PackageKind::LegacyAxf
        );
    }

    #[test]
    fn rejects_undersized_packages() {
        assert!(matches!(
            detect_package_kind(&[0x01], Some("vxp")),
            Err(VxpError::TooSmall(1))
        ));
    }

    #[test]
    fn reconstructs_the_compressed_layout() {
        use std::io::Write;

        // Build a synthetic compressed package: zlib(RO) + zlib(RW), the
        // 36-byte compress_ads_elf_info descriptor, a tag block, and the
        // offset tail.
        let z = |data: &[u8]| {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        };
        let ro = z(b"codedata");
        let rw = z(b"rwdata");

        let mut body = Vec::new();
        body.extend_from_slice(&ro);
        body.extend_from_slice(&rw);

        let info_size: u32 = 36;
        let info: [u32; 9] = [
            0,               // ro_offset: the RO zlib stream IS the file head
            ro.len() as u32, // ro_size (compressed)
            8,               // org_ro_size
            ro.len() as u32, // rw_offset
            rw.len() as u32, // rw_size
            6,               // org_rw_size
            4,               // zi_size (BSS)
            0,               // res_offset
            0,               // res_size
        ];
        // Tail: info + descriptor size + tag block + the offset word 12
        // bytes before EOF with two padding words.
        let mut info_part = Vec::new();
        for v in info {
            info_part.extend_from_slice(&v.to_le_bytes());
        }
        // The descriptor size sits immediately before the tag block.
        info_part.extend_from_slice(&info_size.to_le_bytes());
        let mut tag_part = Vec::new();
        tag_part.extend_from_slice(&(0x04u32).to_le_bytes());
        tag_part.extend_from_slice(&(4u32).to_le_bytes());
        tag_part.extend_from_slice(b"game");
        tag_part.extend_from_slice(&0u32.to_le_bytes()); // terminator
        let tags_offset = body.len() as u32 + info_part.len() as u32;
        let mut tail = info_part;
        tail.extend_from_slice(&tag_part);
        tail.extend_from_slice(&tags_offset.to_le_bytes());
        tail.extend_from_slice(&0u32.to_le_bytes()); // padding word
        tail.extend_from_slice(&0u32.to_le_bytes()); // padding word
                                                     // The RO stream starts at file offset 0; its own zlib CMF byte is
                                                     // what makes detect_package_kind classify the package as compressed.
        let mut data = Vec::new();
        data.extend_from_slice(&body);
        data.extend_from_slice(&tail);

        let info = read_package_info(&data, Some("vxp")).unwrap();
        assert_eq!(info.kind, PackageKind::CompressedVxp);
        assert_eq!(info.entry_offset, Some(0));
        assert_eq!(info.app_name.as_deref(), Some("game"));
        // Image = RO(8) + RW(6) + BSS(4), in firmware load order.
        assert_eq!(&info.payload[0..8], b"codedata");
        assert_eq!(&info.payload[8..14], b"rwdata");
        assert_eq!(info.payload.len(), 18);
    }
}
