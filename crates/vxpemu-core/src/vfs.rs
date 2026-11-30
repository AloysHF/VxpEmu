//! In-memory guest file system.
//!
//! The platform exposes a drive-letter style file API over the phone's
//! internal storage and T-Flash card. Packages live under `/vre/` (VRE) or
//! `/MRE/` (MRE) and read their resources from the package or adjacent
//! files.

use std::collections::BTreeMap;

use crate::error::VxpError;

/// Virtual file system: guest paths to file contents.
///
/// With a persistence root set, files load from the host directory tree at
/// boot and every write lands on disk immediately, so guest save data
/// survives across runs.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Vfs {
    files: BTreeMap<String, Vec<u8>>,
    persist_root: Option<std::path::PathBuf>,
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Map a normalized guest path to a host path under the persistence
    /// root (directory per path segment).
    fn host_path(&self, guest_key: &str) -> Option<std::path::PathBuf> {
        let root = self.persist_root.as_ref()?;
        let mut path = root.clone();
        for segment in guest_key.split('/') {
            if segment.is_empty() {
                continue;
            }
            path.push(segment);
        }
        Some(path)
    }

    /// Load every file under `root` into the VFS, keyed by its relative
    /// path (directories become path segments).
    pub fn load_persisted(&mut self, root: &std::path::Path) {
        self.persist_root = Some(root.to_path_buf());
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if let Ok(data) = std::fs::read(&path) {
                    if let Ok(rel) = path.strip_prefix(root) {
                        let segments: Vec<String> = rel
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect();
                        if !segments.is_empty() {
                            self.files
                                .entry(segments.join("/").to_ascii_lowercase())
                                .or_insert_with(|| data);
                        }
                    }
                }
            }
        }
    }

    /// Write a guest file through to the persistence root, creating parent
    /// directories as needed. No-op without a persistence root.
    fn persist_file(&self, guest_key: &str, data: &[u8]) {
        let Some(host) = self.host_path(guest_key) else {
            return;
        };
        if let Some(parent) = host.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(host, data);
    }

    /// Normalize a guest path to a canonical internal key.
    ///
    /// Guest paths use forward slashes and the phone file systems are
    /// case-insensitive; keys fold to lower case.
    /// Normalize a guest path to a canonical internal key.
    ///
    /// Guest paths use forward slashes, the phone file systems are
    /// case-insensitive, and the drive-letter prefix ("A:/") folds into a
    /// plain "a" directory segment so persistence roots line up.
    fn normalize(path: &str) -> String {
        path.trim_start_matches('/')
            .replace('\\', "/")
            .to_ascii_lowercase()
            .replacen(":/", "/", 1)
    }

    /// Write or overwrite a file.
    pub fn write(&mut self, path: &str, data: Vec<u8>) {
        let key = Self::normalize(path);
        self.persist_file(&key, &data);
        self.files.insert(key, data);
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

    /// Number of files currently in the VFS (diagnostics).
    pub fn debug_count(&self) -> usize {
        self.files.len()
    }

    /// The normalized key a guest path maps to (diagnostics).
    pub fn debug_key(&self, path: &str) -> String {
        Self::normalize(path)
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
        {
            let file = self.files.entry(key.clone()).or_default();
            if file.len() < end {
                file.resize(end, 0);
            }
            file[offset as usize..end].copy_from_slice(data);
        }
        if let Some(file) = self.files.get(&key) {
            self.persist_file(&key, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_writes_to_disk_and_reloads() {
        let root = std::env::temp_dir().join(format!("vxpemu-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let mut vfs = Vfs::new();
        vfs.load_persisted(&root);
        vfs.write("/MRE/Save/score.db", b"1234".to_vec());
        vfs.write_range("/MRE/Save/score.db", 2, b"00");

        // On-disk file exists with the final content.
        let on_disk = std::fs::read(root.join("mre").join("save").join("score.db")).unwrap();
        assert_eq!(on_disk, b"1200");

        // A fresh VFS loads it back through the same root.
        let mut reloaded = Vfs::new();
        reloaded.load_persisted(&root);
        assert!(reloaded.exists("/MRE/Save/score.db"));
        assert_eq!(reloaded.read("/MRE/Save/score.db").unwrap(), b"1200");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_without_a_root_stay_in_memory() {
        let mut vfs = Vfs::new();
        vfs.write("/x.bin", b"mem".to_vec());
        assert_eq!(vfs.read("/x.bin").unwrap(), b"mem");
    }

    #[test]
    fn normalizes_leading_and_back_slashes() {
        let mut vfs = Vfs::new();
        vfs.write("/MRE/app/data.bin", b"hello".to_vec());
        assert!(vfs.exists("MRE\\app\\data.bin"));
        assert_eq!(vfs.read("/mre/app/data.bin").unwrap(), b"hello");
    }
}
