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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone)]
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
/// Regular and ELF packages are returned as-is; only the compressed layout
/// decompresses.
pub fn package_payload(data: &[u8], kind: PackageKind) -> Result<Vec<u8>, VxpError> {
    match kind {
        PackageKind::CompressedVxp => {
            let mut decoder = flate2::read::ZlibDecoder::new(data);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        PackageKind::RegularVxp | PackageKind::Elf | PackageKind::LegacyAxf => Ok(data.to_vec()),
    }
}

/// Read the basic package info: layout classification, the inflated
/// payload, and tag-block metadata when the package carries one.
pub fn read_package_info(data: &[u8], extension: Option<&str>) -> Result<PackageInfo, VxpError> {
    let kind = detect_package_kind(data, extension)?;
    let payload = package_payload(data, kind)?;
    let tags = crate::tags::TagBlock::parse(&payload)?;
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
    fn inflates_compressed_payload() {
        use std::io::Write;

        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(b"vxpemu").unwrap();
        let compressed = encoder.finish().unwrap();
        let info = read_package_info(&compressed, Some("vxp")).unwrap();
        assert_eq!(info.kind, PackageKind::CompressedVxp);
        assert_eq!(info.payload, b"vxpemu");
    }
}
