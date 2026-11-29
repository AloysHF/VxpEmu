//! In-memory guest file system.
//!
//! The platform exposes a drive-letter style file API over the phone's
//! internal storage and T-Flash card. Packages live under `/vre/` (VRE) or
//! `/MRE/` (MRE) and read their resources from the package or adjacent
//! files.

use std::collections::BTreeMap;

use crate::error::VxpError;

/// Virtual file system: guest paths to file contents.
#[derive(Debug, Default)]
pub struct Vfs {
    files: BTreeMap<String, Vec<u8>>,
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalize a guest path to a canonical internal key.
    ///
    /// Guest paths use forward slashes and the phone file systems are
    /// case-insensitive; keys fold to lower case.
    fn normalize(path: &str) -> String {
        path.trim_start_matches('/')
            .replace('\\', "/")
            .to_ascii_lowercase()
    }

    /// Write or overwrite a file.
    pub fn write(&mut self, path: &str, data: Vec<u8>) {
        self.files.insert(Self::normalize(path), data);
    }

    /// Read a file.
    pub fn read(&self, path: &str) -> Result<&[u8], VxpError> {
        self.files
            .get(&Self::normalize(path))
            .map(Vec::as_slice)
            .ok_or(VxpError::NotImplemented("vfs file-not-found mapping"))
    }

    /// Whether the file exists.
    pub fn exists(&self, path: &str) -> bool {
        self.files.contains_key(&Self::normalize(path))
    }

    /// Delete a file, ignoring missing entries.
    pub fn remove(&mut self, path: &str) {
        self.files.remove(&Self::normalize(path));
    }

    /// Size of a stored file, if present.
    pub fn size_of(&self, path: &str) -> Option<u32> {
        self.files
            .get(&Self::normalize(path))
            .map(|d| d.len() as u32)
    }

    /// Read up to `size` bytes from `offset`, truncating at EOF.
    pub fn read_range(&self, path: &str, offset: u32, size: usize) -> Option<Vec<u8>> {
        let data = self.files.get(&Self::normalize(path))?;
        let start = offset as usize;
        if start > data.len() {
            return Some(Vec::new());
        }
        Some(data[start..(start + size).min(data.len())].to_vec())
    }

    /// Write bytes at `offset`, extending with zeros as needed.
    pub fn write_range(&mut self, path: &str, offset: u32, data: &[u8]) {
        let key = Self::normalize(path);
        let end = offset as usize + data.len();
        let file = self.files.entry(key).or_default();
        if file.len() < end {
            file.resize(end, 0);
        }
        file[offset as usize..end].copy_from_slice(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_leading_and_back_slashes() {
        let mut vfs = Vfs::new();
        vfs.write("/MRE/app/data.bin", b"hello".to_vec());
        assert!(vfs.exists("MRE\\app\\data.bin"));
        assert_eq!(vfs.read("/mre/app/data.bin").unwrap(), b"hello");
    }
}
