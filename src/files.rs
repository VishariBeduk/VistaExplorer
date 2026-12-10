//! File list of the selected folder (port of `FolderItem.Files` + `RefreshSortedFiles`).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortMode {
    Alpha,
    Date,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    /// Extension without the dot (the `FileExtensionCleaner` converter).
    pub ext: String,
    pub path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

pub fn list_files(dir: &Path) -> Vec<FileEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<FileEntry> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            // fs::metadata follows symlinks, so links to files are listed too.
            let md = std::fs::metadata(&path).ok()?;
            if !md.is_file() {
                return None;
            }
            Some(FileEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                ext: path
                    .extension()
                    .map(|x| x.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                len: md.len(),
                modified: md.modified().ok(),
                path,
            })
        })
        .collect();
    sort(&mut files, SortMode::Alpha);
    files
}

pub fn sort(files: &mut [FileEntry], mode: SortMode) {
    match mode {
        SortMode::Alpha => files.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        }),
        // Newest first, like OrderByDescending(LastWriteTime).
        SortMode::Date => files.sort_by_key(|f| std::cmp::Reverse(f.modified)),
    }
}

pub fn format_time(t: Option<SystemTime>, fmt: &str) -> String {
    match t {
        Some(t) => chrono::DateTime::<chrono::Local>::from(t).format(fmt).to_string(),
        None => String::new(),
    }
}

/// `N0`-style thousands grouping: 1234567 -> "1,234,567".
pub fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn entry(name: &str, secs: u64) -> FileEntry {
        FileEntry {
            name: name.into(),
            ext: String::new(),
            path: PathBuf::from(name),
            len: 0,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
        }
    }

    #[test]
    fn sorting() {
        let mut v = vec![entry("b.txt", 1), entry("A.txt", 3), entry("c.txt", 2)];
        sort(&mut v, SortMode::Alpha);
        assert_eq!(v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["A.txt", "b.txt", "c.txt"]);
        sort(&mut v, SortMode::Date);
        assert_eq!(v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["A.txt", "c.txt", "b.txt"]);
    }

    #[test]
    fn digits() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1000), "1,000");
        assert_eq!(group_digits(1234567), "1,234,567");
    }
}
