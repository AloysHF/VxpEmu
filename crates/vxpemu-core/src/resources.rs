//! Packaged `.vm_res` resource directory.
//!
//! MRE packages carry their assets — icons, image atlases, MIDI files, string
//! tables — in a resource section rather than as loose files. The section is a
//! flat directory of `[name\0][offset:u32][size:u32]` records terminated by a
//! zero-length name:
//!
//! ```text
//! _VREAppLogo30.img \0 <offset> <size>   xfgd.res \0 <offset> <size>  \0
//! ```
//!
//! Two offset conventions exist. Packages produced by the MTK toolchain store
//! file-absolute offsets; Gameloft's compressed layout stores offsets relative
//! to the section head. A section-relative offset is always smaller than the
//! section start, so the first record that violates the absolute reading
//! settles the convention for the whole table — which is exactly how the
//! firmware's reference implementation decides, and why a table cannot be
//! parsed record by record in isolation.

/// Guard against corrupt tables with absurd record counts.
const MAX_ENTRIES: usize = 1024;

/// Longest plausible asset name, in bytes.
const MAX_NAME: usize = 96;

/// One file in the packaged resource directory.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Resource {
    /// Asset name as the app passes it to `vm_load_resource`, e.g. `a.png`.
    pub name: String,
    /// Offset of the data inside the package image, made absolute.
    pub offset: u32,
    /// Data length in bytes.
    pub size: u32,
}

/// The resource directory of one package.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Resources {
    /// Offset the directory starts at inside the package image.
    base: u32,
    /// Directory length, used for the bounds checks during the walk.
    size: u32,
    /// Parsed records, sorted in table order.
    entries: Vec<Resource>,
}

impl Resources {
    /// An empty directory, for packages that ship no resources.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse the directory that starts at `base` and spans `size` bytes.
    ///
    /// The walk stops at the terminating zero name, at a record that does not
    /// fit inside the region, or at [`MAX_ENTRIES`]; whatever was valid up to
    /// that point is kept, because a truncated tail is far more common in this
    /// corpus than a wholly bogus table.
    pub fn parse(image: &[u8], base: u32, size: u32) -> Self {
        let mut resources = Self {
            base,
            size,
            entries: Vec::new(),
        };
        let end = base.saturating_add(size);
        if size == 0 || end as usize > image.len() {
            return resources;
        }
        let mut pos = base as usize;
        let end = end as usize;
        // Section-relative tables under-report every offset, so the first
        // record decides whether the whole table needs the base added.
        let mut relative = false;
        while pos < end && resources.entries.len() < MAX_ENTRIES {
            let Some(name_len) = image[pos..end].iter().position(|&b| b == 0) else {
                break;
            };
            if name_len == 0 {
                // Terminator: an empty name ends the directory.
                break;
            }
            if name_len > MAX_NAME || !image[pos..pos + name_len].iter().all(|&b| is_name_byte(b)) {
                break;
            }
            let name = String::from_utf8_lossy(&image[pos..pos + name_len]).into_owned();
            pos += name_len + 1;
            if pos + 8 > end {
                break;
            }
            let mut offset = u32::from_le_bytes(image[pos..pos + 4].try_into().unwrap());
            let length = u32::from_le_bytes(image[pos + 4..pos + 8].try_into().unwrap());
            pos += 8;

            if offset < base || relative {
                offset = offset.saturating_add(base);
                relative = true;
            }
            // Absolute offsets can point at assets appended to the package
            // without increasing the original ELF section size.
            let data_end = if relative { end } else { image.len() };
            if offset < base || offset as u64 + length as u64 > data_end as u64 {
                break;
            }
            resources.entries.push(Resource {
                name,
                offset,
                size: length,
            });
        }
        resources
    }

    /// Locate a directory in a package that has no section header to point at
    /// it, by trying every plausible name start.
    ///
    /// Candidate tables must contain at least one name that looks like an
    /// asset (`mre-2.0`, or a known image/audio suffix) — plain code bytes
    /// occasionally parse as a record or two otherwise.
    pub fn locate(image: &[u8]) -> Option<Self> {
        for base in 0..image.len() {
            if !is_name_byte(image[base]) {
                continue;
            }
            let Some(size) = probe_table(image, base) else {
                continue;
            };
            let resources = Self::parse(image, base as u32, size);
            // A start position inside a preceding ASCII run yields a name
            // with the preceding text glued on (`code!applogo.img`), so every
            // name has to be a plausible file name rather than merely
            // ending in a known suffix.
            if resources
                .entries
                .iter()
                .all(|entry| is_asset_name(&entry.name))
                && resources
                    .entries
                    .iter()
                    .any(|entry| looks_like_asset(&entry.name))
            {
                return Some(resources);
            }
        }
        None
    }

    /// The record for `name`, matched case-insensitively because the phone
    /// file systems are.
    pub fn get(&self, name: &str) -> Option<&Resource> {
        self.entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    }

    /// The bytes of `name` inside `image`, where `image` is the package buffer
    /// the offsets were parsed against.
    pub fn data<'a>(&self, image: &'a [u8], name: &str) -> Option<&'a [u8]> {
        let entry = self.get(name)?;
        let start = entry.offset as usize;
        let end = start.checked_add(entry.size as usize)?;
        image.get(start..end)
    }

    /// Convert offsets exposed by the guest resource APIs to file offsets.
    pub(crate) fn offset_bias(&self, image: &[u8]) -> u32 {
        let Some(first) = self.entries.first() else {
            return 0;
        };
        let stored = image.get(self.base as usize..).and_then(|directory| {
            let end = directory.iter().take(MAX_NAME + 1).position(|&b| b == 0)?;
            Some(u32::from_le_bytes(
                *directory.get(end + 1..)?.first_chunk()?,
            ))
        });
        match stored {
            Some(offset) if offset.checked_add(self.base) == Some(first.offset) => self.base,
            _ => 0,
        }
    }

    /// Expose the embedded directory as a separate file starting at offset zero.
    pub(crate) fn standalone_archive(&self, image: &[u8]) -> Option<Vec<u8>> {
        let data_end = self
            .entries
            .iter()
            .map(|entry| entry.offset as usize + entry.size as usize)
            .max()?;
        let base = self.base as usize;
        let end = data_end.max(base + self.size as usize);
        let mut archive = image.get(base..end)?.to_vec();
        let mut pos = 0;
        for entry in &self.entries {
            let name_len = archive.get(pos..)?.iter().position(|&byte| byte == 0)?;
            pos += name_len + 1;
            let offset = entry.offset.checked_sub(self.base)?;
            archive
                .get_mut(pos..pos + 4)?
                .copy_from_slice(&offset.to_le_bytes());
            pos += 8;
        }
        // End the directory where the validated entries stopped.
        if self
            .entries
            .iter()
            .any(|entry| entry.offset as usize <= base + pos)
        {
            return None;
        }
        *archive.get_mut(pos)? = 0;
        Some(archive)
    }

    /// Parsed records in table order.
    pub fn entries(&self) -> &[Resource] {
        &self.entries
    }

    /// Region the directory was parsed from, as `(offset, length)`.
    pub fn region(&self) -> (u32, u32) {
        (self.base, self.size)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Bytes allowed in an asset name: printable ASCII plus the high half, since
/// a few packages store GB2312 names.
fn is_name_byte(byte: u8) -> bool {
    byte >= 0x20 && byte != 0x7F
}

/// Whether `name` is shaped like a file name rather than a slice of code or
/// image data that happens to sit next to a directory.
fn is_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'.' | b'_' | b'-' | b' ' | b'(' | b')' | b'[' | b']' | b'+'
                )
                || byte >= 0x80
        })
}

/// Whether `name` is an asset this platform ever ships, which is what makes a
/// scanned table believable.
fn looks_like_asset(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower == "mre-2.0" || lower == "applogo.img" || lower.ends_with(".img") {
        return true;
    }
    [
        ".png", ".gif", ".bmp", ".jpg", ".jpeg", ".mid", ".midi", ".wav", ".res", ".dat", ".txt",
        ".amr", ".mp3", ".spm", ".bin",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
}

/// Measure the table starting at `base`, returning its span, or `None` when
/// the records there are not a valid directory.
fn probe_table(image: &[u8], base: usize) -> Option<u32> {
    let mut pos = base;
    let mut span = 0usize;
    let mut records = 0usize;
    while records < MAX_ENTRIES {
        let end = image[pos..].iter().position(|&b| b == 0)? + pos;
        let name_len = end - pos;
        if name_len == 0 {
            break;
        }
        if name_len > MAX_NAME || !image[pos..end].iter().all(|&b| is_name_byte(b)) {
            return None;
        }
        pos = end + 1;
        if pos + 8 > image.len() {
            return None;
        }
        let offset = u32::from_le_bytes(image[pos..pos + 4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(image[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        // Accept either convention here; `parse` settles it.
        let absolute = if offset >= base && offset + size <= image.len() {
            offset
        } else if base + offset + size <= image.len() {
            base + offset
        } else {
            return None;
        };
        span = span.max(absolute + size - base);
        records += 1;
    }
    if records == 0 {
        return None;
    }
    Some(span as u32)
}

/// File offset and length of the named ELF section, if the image has one.
///
/// This reads the section header table directly instead of going through
/// [`crate::loader::ElfImage`]: the resource directory is needed while the
/// package header is parsed, before the machine builds a full image from it.
pub fn section_range(image: &[u8], name: &str) -> Option<(u32, u32)> {
    if image.len() < 0x34 || &image[0..4] != b"\x7fELF" {
        return None;
    }
    let word = |offset: usize| -> Option<u32> {
        image
            .get(offset..offset + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let half = |offset: usize| -> Option<u16> {
        image
            .get(offset..offset + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let shoff = word(0x20)? as usize;
    let shentsize = half(0x2E)? as usize;
    let shnum = half(0x30)? as usize;
    let shstrndx = half(0x32)? as usize;
    if shentsize != 40 || shnum == 0 || shstrndx >= shnum {
        return None;
    }
    if shoff.checked_add(shnum.checked_mul(shentsize)?)? > image.len() {
        return None;
    }
    let strtab_header = shoff + shstrndx * shentsize;
    let strtab_off = word(strtab_header + 0x10)? as usize;
    for index in 0..shnum {
        let header = shoff + index * shentsize;
        let name_off = word(header)? as usize;
        let start = strtab_off.checked_add(name_off)?;
        let tail = image.get(start..)?;
        let len = tail.iter().position(|&b| b == 0)?;
        if tail[..len] != *name.as_bytes() {
            continue;
        }
        let offset = word(header + 0x10)?;
        let size = word(header + 0x14)?;
        return Some((offset, size));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a package image whose resource directory starts after `prefix`.
    fn package(prefix: &[u8], relative: bool, assets: &[(&str, &[u8])]) -> Vec<u8> {
        let base = prefix.len();
        // The directory length decides where the data begins.
        let data_start: usize = assets
            .iter()
            .map(|(name, _)| name.len() + 1 + 8)
            .sum::<usize>()
            + 1;
        let mut records = Vec::new();
        let mut body = Vec::new();
        for (name, bytes) in assets {
            let offset = body.len();
            records.extend_from_slice(name.as_bytes());
            records.push(0);
            let stored = if relative {
                data_start + offset
            } else {
                base + data_start + offset
            };
            records.extend_from_slice(&(stored as u32).to_le_bytes());
            records.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            body.extend_from_slice(bytes);
        }
        records.push(0);
        debug_assert_eq!(records.len(), data_start);
        let mut image = prefix.to_vec();
        image.extend_from_slice(&records);
        image.extend_from_slice(&body);
        image
    }

    #[test]
    fn reads_absolute_offsets() {
        let image = package(
            &[0u8; 64],
            false,
            &[("logo.png", b"PNGDATA"), ("bg.mid", b"MIDI")],
        );
        let resources = Resources::parse(&image, 64, (image.len() - 64) as u32);
        assert_eq!(resources.len(), 2);
        assert_eq!(resources.data(&image, "logo.png"), Some(&b"PNGDATA"[..]));
        assert_eq!(resources.data(&image, "bg.mid"), Some(&b"MIDI"[..]));
    }

    #[test]
    fn reads_file_absolute_assets_appended_beyond_the_resource_section() {
        let assets = [("logo.png", &b"PNG"[..]), ("append.gif", &b"GIF89a"[..])];
        let image = package(&[0; 64], false, &assets);
        let section_size = image.len() - 64 - assets[1].1.len();
        let resources = Resources::parse(&image, 64, section_size as u32);
        assert_eq!(resources.data(&image, "logo.png"), Some(&b"PNG"[..]));
        assert_eq!(resources.data(&image, "append.gif"), Some(&b"GIF89a"[..]));
    }

    #[test]
    fn rebases_section_relative_offsets() {
        let image = package(&[0u8; 128], true, &[("a.png", b"AAA"), ("b.wav", b"BBBB")]);
        let resources = Resources::parse(&image, 128, (image.len() - 128) as u32);
        assert_eq!(resources.data(&image, "a.png"), Some(&b"AAA"[..]));
        assert_eq!(resources.data(&image, "b.wav"), Some(&b"BBBB"[..]));
    }

    #[test]
    fn locate_finds_a_directory_without_a_section_header() {
        let prefix = b"\x7fELF padded code!";
        let image = package(prefix, false, &[("applogo.img", b"ICON")]);
        let resources = Resources::locate(&image).expect("directory found");
        assert_eq!(resources.data(&image, "applogo.img"), Some(&b"ICON"[..]));
    }

    #[test]
    fn stops_at_a_record_pointing_outside_the_image() {
        let mut image = package(&[], false, &[("a.png", b"AAA")]);
        // Corrupt the length so the record exceeds the package.
        let name_len = "a.png".len() + 1;
        image[name_len + 4..name_len + 8].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
        let resources = Resources::parse(&image, 0, image.len() as u32);
        assert!(resources.is_empty());
    }

    #[test]
    fn ignores_a_package_without_a_directory() {
        let image = vec![0xA5u8; 512];
        assert!(Resources::locate(&image).is_none());
    }
}
