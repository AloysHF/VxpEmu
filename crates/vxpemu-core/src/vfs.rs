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
    /// Alternative names that resolve to an existing entry.
    ///
    /// The firmware ships the package as a single file that the application
    /// addresses both as its executable and as its resource archive
    /// (`<name>.res`), so the same bytes answer to several names. Aliases are
    /// deliberately invisible to [`Vfs::find`]: the guest asked for a file,
    /// not for an extra directory entry.
    aliases: BTreeMap<String, String>,
    persist_root: Option<std::path::PathBuf>,
}

/// Case-insensitive wildcard match supporting `*` (any run) and `?` (one
/// character), which is what the firmware's `find` family uses.
fn glob_match(mask: &str, name: &str) -> bool {
    let mask: Vec<char> = mask.chars().flat_map(|c| c.to_lowercase()).collect();
    let name: Vec<char> = name.chars().flat_map(|c| c.to_lowercase()).collect();
    let (mut m, mut n) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while n < name.len() {
        if m < mask.len() && (mask[m] == '?' || mask[m] == name[n]) {
            m += 1;
            n += 1;
        } else if m < mask.len() && mask[m] == '*' {
            star = m;
            mark = n;
            m += 1;
        } else if star != usize::MAX {
            m = star + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while m < mask.len() && mask[m] == '*' {
        m += 1;
    }
    m == mask.len()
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
    /// Guest paths use forward slashes and the phone file systems are
    /// case-insensitive. A drive-letter prefix names the same internal
    /// storage whatever letter the guest picked, so `A:\MRE\x.dat` and
    /// `/MRE/x.dat` must fold onto one key — otherwise a file the guest
    /// wrote as `A:\...` is invisible to the path it later reads without a
    /// drive.
    fn normalize(path: &str) -> String {
        let path = path
            .trim_start_matches('/')
            .replace('\\', "/")
            .to_ascii_lowercase();
        let bytes = path.as_bytes();
        let without_drive = if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && (bytes[1] == b':' || (bytes[1] == b'/' && bytes.len() == 2))
        {
            &path[2..]
        } else {
            path.as_str()
        };
        without_drive.trim_start_matches('/').to_string()
    }

    /// Write or overwrite a file.
    pub fn write(&mut self, path: &str, data: Vec<u8>) {
        let key = Self::normalize(path);
        self.persist_file(&key, &data);
        self.files.insert(key, data);
    }

    /// Publish generated firmware data without writing to the host save folder.
    pub(crate) fn insert_virtual(&mut self, path: &str, data: Vec<u8>) {
        self.files.insert(Self::normalize(path), data);
    }

    /// Publish `data` under `path` and under every extra name in `names`.
    ///
    /// The aliases follow the primary entry, so a later write to `path` is
    /// visible through them without duplicating the bytes.
    pub fn write_with_aliases(&mut self, path: &str, names: &[String], data: Vec<u8>) {
        self.write(path, data);
        let target = Self::normalize(path);
        for name in names {
            let alias = Self::normalize(name);
            if alias != target {
                self.aliases.insert(alias, target.clone());
            }
        }
    }

    /// Resolve a guest path to the key that holds its bytes.
    pub(crate) fn resolve(&self, path: &str) -> Option<&String> {
        let key = Self::normalize(path);
        if let Some(found) = self.files.get_key_value(&key) {
            return Some(found.0);
        }
        let target = self.aliases.get(&key)?;
        self.files.contains_key(target).then_some(target)
    }

    /// Read a file.
    pub fn read(&self, path: &str) -> Result<&[u8], VxpError> {
        self.resolve(path)
            .and_then(|key| self.files.get(key))
            .map(Vec::as_slice)
            .ok_or(VxpError::NotImplemented("vfs file-not-found mapping"))
    }

    /// Whether the file exists.
    pub fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_some()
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
        self.resolve(path)
            .and_then(|key| self.files.get(key))
            .map(|d| d.len() as u32)
    }

    /// Directory enumeration for `vm_find_first`.
    ///
    /// `pattern` is a guest path whose final segment may contain `*` and `?`
    /// wildcards; every file directly inside the pattern's directory that
    /// matches is returned as `(path, size)` sorted by path.
    pub fn find(&self, pattern: &str) -> Vec<(String, u32)> {
        let key = Self::normalize(pattern);
        let (dir, mask) = match key.rfind('/') {
            Some(index) => (&key[..index + 1], &key[index + 1..]),
            None => ("", key.as_str()),
        };
        self.files
            .iter()
            .filter(|(path, _)| path.starts_with(dir))
            .filter(|(path, _)| !path[dir.len()..].contains('/'))
            .filter(|(path, _)| glob_match(mask, &path[dir.len()..]))
            .map(|(path, data)| (path.clone(), data.len() as u32))
            .collect()
    }

    /// Read up to `size` bytes from `offset`, truncating at EOF.
    pub fn read_range(&self, path: &str, offset: u32, size: usize) -> Option<Vec<u8>> {
        let key = self.resolve(path)?;
        let data = self.files.get(key)?;
        let start = offset as usize;
        if start > data.len() {
            return Some(Vec::new());
        }
        Some(data[start..(start + size).min(data.len())].to_vec())
    }

    /// Write bytes at `offset`, extending with zeros as needed.
    pub fn write_range(&mut self, path: &str, offset: u32, data: &[u8]) {
        let key = match self.resolve(path) {
            Some(found) => found.clone(),
            None => Self::normalize(path),
        };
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

    #[test]
    fn find_filters_by_wildcard() {
        let mut vfs = Vfs::new();
        vfs.write("/MRE/save/a.dat", b"1234".to_vec());
        vfs.write("/MRE/save/b.dat", b"12".to_vec());
        vfs.write("/MRE/save/nested/c.dat", b"1".to_vec());
        let found = vfs.find("A:\\MRE\\save\\*.dat");
        let keys: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(keys, vec!["mre/save/a.dat", "mre/save/b.dat"]);
        assert_eq!(found[0].1, 4);
    }

    #[test]
    fn glob_matches_question_and_star() {
        assert!(glob_match("*.*", "a.dat"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "abbc"));
        assert!(glob_match("*", "anything"));
    }
}
