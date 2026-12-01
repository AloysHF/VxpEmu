//! `.vxp` / `.axf` package format detection and tag parsing.
//!
//! Three on-disk `.vxp` layouts exist:
//!
//! - **Regular**: ARM ELF image with an unpacked `.vm_res` resource section
//! - **Compressed**: separate zlib or raw LZMA streams for code and writable
//!   data, with resources retained at their original file offsets
//! - **ELF**: raw ELF images used by IoT boards
//!
//! VRE 1.x packages use the `.axf` extension and are plain ARM ELF images.
//! MRE packages carry a trailing TLV tag block terminated by the ASCII
//! marker `VDE10`; the tags describe the application name, package id,
//! target resolution, RAM requirements, and compiler type.

use std::io::{self, Read};

use crate::error::VxpError;

/// ASCII terminator of the MRE tag block.
pub const TAG_BLOCK_MAGIC: &[u8; 5] = b"VDE10";

const MAX_FLAT_IMAGE_SIZE: u32 = 32 * 1024 * 1024;

/// How the package payload is stored on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageKind {
    /// Uncompressed ARM ELF image with unpacked resources.
    RegularVxp,
    /// Code and writable data compressed with zlib or raw LZMA.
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
    /// Packaged resource directory (`.vm_res`).
    pub resources: crate::resources::Resources,
    /// Bytes the resource offsets index into.
    ///
    /// The offsets are file offsets, so a compressed package needs the raw
    /// on-disk bytes: its `payload` is the reconstructed code image, which
    /// does not contain the resource section. For every other layout the
    /// payload *is* the file, so this stays empty and [`Self::resource_bytes`]
    /// falls back to it, avoiding a second copy of the package.
    pub resource_image: Vec<u8>,
    /// Section sizes of a compressed (flat, header-less) image.
    pub flat: Option<FlatLayout>,
}

/// Section sizes of the compressed Gameloft layout, which has no ELF header to
/// describe them.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct FlatLayout {
    /// Read-only (code and read-only data) size, mapped at image offset 0.
    pub ro_size: u32,
    /// Initialised writable data size, stored right after the read-only part.
    pub rw_size: u32,
    /// Zero-initialised writable data size, stored after the initialised part.
    pub bss_size: u32,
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
            resources: crate::resources::Resources::new(),
            resource_image: Vec::new(),
            flat: None,
        }
    }

    /// The buffer the resource directory's offsets point into.
    pub fn resource_bytes(&self) -> &[u8] {
        if self.resource_image.is_empty() {
            &self.payload
        } else {
            &self.resource_image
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
    if (b0 == 0x78 && (b1 & 0x20) == 0)
        || is_zlib_stream(data)
        || lzma_package_descriptor(data).is_some()
    {
        return Ok(PackageKind::CompressedVxp);
    }
    Ok(PackageKind::RegularVxp)
}

/// Return the first decoded stream of a compressed package, or the original
/// bytes of an ELF package. Use [`read_package_info`] to load the full image.
pub fn package_payload(data: &[u8], kind: PackageKind) -> Result<Vec<u8>, VxpError> {
    match kind {
        PackageKind::RegularVxp | PackageKind::Elf | PackageKind::LegacyAxf => Ok(data.to_vec()),
        PackageKind::CompressedVxp => {
            if !is_zlib_stream(data) {
                if let Some(descriptor) = lzma_package_descriptor(data) {
                    return inflate_section(
                        data,
                        descriptor_word(descriptor, 0),
                        descriptor_word(descriptor, 1),
                        descriptor_word(descriptor, 2),
                        "RO",
                    );
                }
            }
            let mut decoder = flate2::read::ZlibDecoder::new(data);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
    }
}

fn is_zlib_stream(data: &[u8]) -> bool {
    data.first_chunk::<2>().is_some_and(|&[cmf, flags]| {
        cmf & 0x0f == 8
            && cmf >> 4 <= 7
            && flags & 0x20 == 0
            && u16::from_be_bytes([cmf, flags]).is_multiple_of(31)
    })
}

fn lzma_header(data: &[u8]) -> Option<(u8, u32, &[u8])> {
    let (&[props, d0, d1, d2, d3], stream) = data.split_first_chunk::<5>()?;
    // A raw LZMA range coder starts with a zero byte.
    if props > 224 || stream.first() != Some(&0) {
        return None;
    }
    Some((props, u32::from_le_bytes([d0, d1, d2, d3]), stream))
}

fn descriptor_word(descriptor: &[u8; 40], index: usize) -> u32 {
    let start = index * 4;
    u32::from_le_bytes(descriptor[start..start + 4].try_into().unwrap())
}

fn compressed_descriptor(data: &[u8], tag_offset: usize) -> Option<&[u8; 40]> {
    let descriptor = data.get(..tag_offset)?.last_chunk::<40>()?;
    (descriptor_word(descriptor, 9) == 36).then_some(descriptor)
}

fn lzma_package_descriptor(data: &[u8]) -> Option<&[u8; 40]> {
    // The properties prefix alone is not a package magic. Require a
    // descriptor whose RO stream at offset zero has the prefix.
    let &[b0, b1, b2, b3, ..] = data.last_chunk::<12>()?;
    let tags = u32::from_le_bytes([b0, b1, b2, b3]) as usize;
    let descriptor = compressed_descriptor(data, tags)?;
    if descriptor_word(descriptor, 0) != 0 {
        return None;
    }
    let ro_size = descriptor_word(descriptor, 1) as usize;
    lzma_header(data.get(..tags - 40)?.get(..ro_size)?)?;
    Some(descriptor)
}

fn inflate_section(
    data: &[u8],
    offset: u32,
    size: u32,
    expected: u32,
    name: &'static str,
) -> Result<Vec<u8>, VxpError> {
    let fail = |error| VxpError::InflateSection(name, error);
    let invalid = |message| fail(io::Error::new(io::ErrorKind::InvalidData, message));
    if expected > MAX_FLAT_IMAGE_SIZE {
        return Err(invalid(
            "decompressed section exceeds the 32 MiB image limit",
        ));
    }
    let stream = data
        .get(offset as usize..)
        .and_then(|remaining| remaining.get(..size as usize))
        .ok_or_else(|| invalid("compressed section outside file"))?;
    let mut out = Vec::new();
    if is_zlib_stream(stream) {
        flate2::read::ZlibDecoder::new(stream)
            .take(u64::from(expected) + 1)
            .read_to_end(&mut out)
            .map_err(fail)?;
    } else if let Some((props, dictionary, payload)) = lzma_header(stream) {
        let mut decoder = lzma_rust2::LzmaReader::new_with_props(
            payload,
            u64::from(expected),
            props,
            dictionary,
            None,
        )
        .map_err(fail)?;
        decoder.set_relaxed_end_condition(false);
        decoder.read_to_end(&mut out).map_err(fail)?;
    } else {
        return Err(invalid("unknown compressed stream header"));
    }
    if out.len() != expected as usize {
        return Err(fail(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("size mismatch: got {} want {expected}", out.len()),
        )));
    }
    Ok(out)
}

/// The compressed-package memory image, laid out as the firmware loads it:
/// decompressed RO at image offset 0, decompressed RW right after, and the
/// zero-initialized BSS tail (already zero in the vector). The entry point
/// is image offset 0.
#[derive(Debug, Clone)]
pub struct CompressedImage {
    pub payload: Vec<u8>,
    pub org_ro_size: u32,
    pub org_rw_size: u32,
    pub zi_size: u32,
    /// On-disk resource section described by the same descriptor.
    pub resources: Option<(u32, u32)>,
}

/// Inflate the RO and RW streams named by the `compress_ads_elf_info`
/// descriptor and append the zero-filled BSS.
fn parse_compressed_image(data: &[u8], tags_offset: u32) -> Result<CompressedImage, VxpError> {
    let descriptor =
        compressed_descriptor(data, tags_offset as usize).ok_or(VxpError::NotImplemented(
            "compressed info block is not the 36-byte compress_ads_elf_info layout",
        ))?;
    let [ro_offset, ro_size, org_ro_size, rw_offset, rw_size, org_rw_size, zi_size, res_offset, res_size] =
        std::array::from_fn(|i| descriptor_word(descriptor, i));
    let image_size = org_ro_size
        .checked_add(org_rw_size)
        .and_then(|size| size.checked_add(zi_size))
        .filter(|&size| size <= MAX_FLAT_IMAGE_SIZE)
        .ok_or(VxpError::NotImplemented(
            "compressed image exceeds the 32 MiB limit",
        ))?;
    let resource_section = (res_size != 0
        && res_offset
            .checked_add(res_size)
            .is_some_and(|end| end as usize <= data.len()))
    .then_some((res_offset, res_size));

    let mut payload = inflate_section(data, ro_offset, ro_size, org_ro_size, "RO")?;
    let rw = inflate_section(data, rw_offset, rw_size, org_rw_size, "RW")?;
    payload.extend_from_slice(&rw);
    payload.resize(image_size as usize, 0);

    Ok(CompressedImage {
        payload,
        org_ro_size,
        org_rw_size,
        zi_size,
        resources: resource_section,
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
    // A tag-less package is legitimate: VRE 1.x `.axf` images are plain ELF
    // and carry no MRE tag block at all. Metadata then falls back to the
    // defaults the machine derives from the ELF itself.
    let tags = crate::tags::TagBlock::parse(data)?;

    let (payload, entry_offset, compressed_resource_section, flat) =
        if kind == PackageKind::CompressedVxp {
            let tags_offset = tags
                .as_ref()
                .map(|t| t.offset)
                .ok_or(VxpError::NotImplemented(
                    "compressed package without a tag block",
                ))?;
            let image = parse_compressed_image(data, tags_offset)?;
            let flat = FlatLayout {
                ro_size: image.org_ro_size,
                rw_size: image.org_rw_size,
                bss_size: image.zi_size,
            };
            // Resources stay in the on-disk file, so their directory is
            // parsed against `data` rather than the reconstructed code image.
            (image.payload, Some(0), image.resources, Some(flat))
        } else {
            (data.to_vec(), None, None, None)
        };

    // The resource directory is addressed three ways depending on the layout:
    // the compressed descriptor names it outright, an ELF image has a
    // `.vm_res` section for it, and anything else has to be searched for.
    let (resources, resource_image) = if kind == PackageKind::CompressedVxp {
        let resources = match compressed_resource_section {
            Some((offset, size)) => crate::resources::Resources::parse(data, offset, size),
            None => crate::resources::Resources::locate(data).unwrap_or_default(),
        };
        (resources, data.to_vec())
    } else {
        let section = crate::resources::section_range(data, ".vm_res")
            .map(|(offset, size)| crate::resources::Resources::parse(data, offset, size))
            .filter(|resources| !resources.is_empty());
        let resources = match section {
            Some(resources) => resources,
            None => crate::resources::Resources::locate(data).unwrap_or_default(),
        };
        // The payload is a copy of the file here, so the offsets can index it
        // directly.
        (resources, Vec::new())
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
        resources,
        resource_image,
        flat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Raw LZMA1 with the five-byte VXP properties prefix, encoding
    // the same synthetic strings as the zlib fixture.
    const LZMA_RO: &[u8] = &[
        0x5D, 0, 0, 1, 0, 0, 0x31, 0x9B, 0xC8, 0xB0, 0x56, 0x92, 0x0A, 0x6B, 0x0B, 0xD6, 0x98,
        0x28, 0xFF, 0xFD, 0x9C, 0xB0, 0,
    ];
    const LZMA_RW: &[u8] = &[
        0x5D, 0, 0, 1, 0, 0, 0x39, 0x1D, 0xC8, 0xAB, 0x88, 0x67, 0x96, 0xA8, 0x0C, 0xFF, 0xFF,
        0xFD, 0x51, 0, 0,
    ];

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
        let data = test_compressed_package(&ro, &rw);
        assert_compressed_image(&data);
    }

    #[test]
    fn reconstructs_the_lzma_compressed_layout() {
        let data = test_compressed_package(LZMA_RO, LZMA_RW);
        assert_compressed_image(&data);
        let ro = package_payload(&data, PackageKind::CompressedVxp).unwrap();
        assert_eq!(ro, b"codedata");
    }

    #[test]
    fn rejects_a_truncated_lzma_section() {
        let data = test_compressed_package(LZMA_RO, &LZMA_RW[..10]);
        assert!(matches!(
            read_package_info(&data, Some("vxp")),
            Err(VxpError::InflateSection("RW", _))
        ));
    }

    fn test_compressed_package(ro: &[u8], rw: &[u8]) -> Vec<u8> {
        let mut data = ro.to_vec();
        data.extend_from_slice(rw);
        let resource_offset = data.len() as u32;
        data.extend_from_slice(b"icon.gif\0");
        data.extend_from_slice(&18u32.to_le_bytes()); // Relative offset after directory.
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(b"\0gif");
        let resource_size = data.len() as u32 - resource_offset;

        for word in [
            0,
            ro.len() as u32,
            8,
            ro.len() as u32,
            rw.len() as u32,
            6,
            4,
            resource_offset,
            resource_size,
            36,
        ] {
            data.extend_from_slice(&word.to_le_bytes());
        }
        let tags_offset = data.len() as u32;
        data.extend_from_slice(&4u32.to_le_bytes()); // App name tag.
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(b"game");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&tags_offset.to_le_bytes());
        data.extend_from_slice(&[0; 8]);
        data
    }

    fn assert_compressed_image(data: &[u8]) {
        let info = read_package_info(data, Some("vxp")).unwrap();
        assert_eq!(info.kind, PackageKind::CompressedVxp);
        assert_eq!(info.entry_offset, Some(0));
        assert_eq!(info.app_name.as_deref(), Some("game"));
        assert_eq!(info.payload, b"codedatarwdata\0\0\0\0");
        assert_eq!(info.resource_bytes(), data);
        assert_eq!(
            info.resources.data(info.resource_bytes(), "icon.gif"),
            Some(b"gif".as_slice())
        );
    }
}
