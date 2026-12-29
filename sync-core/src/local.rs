//! The notes folder on this device. Names are paths inside it with `/`
//! between folders (`Groceries.md`, `Project A/Plan.md`); only `.md` files
//! outside hidden folders take part in sync.
//! Android's Storage Access Framework will implement this trait too.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::Result;

#[derive(Debug, Clone, PartialEq)]
pub struct LocalEntry {
    pub name: String,
    pub size: u64,
    /// Milliseconds since the epoch.
    pub mtime: i64,
}

pub trait LocalStore {
    fn list(&self) -> Result<Vec<LocalEntry>>;
    fn read(&self, name: &str) -> Result<Vec<u8>>;
    /// Writes a file in one step (no half-written file is ever visible).
    fn write(&self, name: &str, data: &[u8]) -> Result<LocalEntry>;
    /// Moves a file into the folder's `.trash`, as deleting a note in the apps does.
    fn trash(&self, name: &str) -> Result<()>;
    fn exists(&self, name: &str) -> bool;
    fn stat(&self, name: &str) -> Option<LocalEntry>;
    /// True when the store lists and writes notes in subfolders. A store that
    /// says no syncs its top level only, and subfolders on the remote are left alone.
    fn subfolders(&self) -> bool {
        false
    }
    /// Removes a note that now lives under another name (it was moved), so it
    /// doesn't need a copy in the trash.
    fn remove(&self, name: &str) -> Result<()> {
        self.trash(name)
    }
}

/// How deep notes may be: seven folders and the file.
pub const MAX_DEPTH: usize = 8;

/// True for names the sync looks at: `Note.md` or `Folder/Note.md`, with no
/// hidden file or folder on the way.
pub fn is_synced_name(name: &str) -> bool {
    name.ends_with(".md")
        && !name.contains('\\')
        // `C:` in a path would leave the notes folder on Windows.
        && !(cfg!(windows) && name.contains(':'))
        && name.split('/').count() <= MAX_DEPTH
        && name.split('/').all(|s| !s.is_empty() && !s.starts_with('.'))
}

/// A note's folder (empty at the top) and its file name.
pub fn split_name(name: &str) -> (&str, &str) {
    name.rsplit_once('/').unwrap_or(("", name))
}

/// True when `dir` is itself an Obsidian vault. Its subfolders are the rest of
/// the vault, not projects, so only its top level is used.
pub fn is_vault_root(dir: &Path) -> bool {
    dir.join(".obsidian").is_dir()
}

/// Every note in `dir`, subfolders included unless it is a vault's root.
/// A folder that can't be read is an error: leaving it out would look like
/// its notes had been deleted.
pub fn note_files(dir: &Path) -> std::io::Result<Vec<(String, fs::Metadata)>> {
    fn walk(dir: &Path, prefix: &str, deep: bool, out: &mut Vec<(String, fs::Metadata)>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let file = e.file_name().to_string_lossy().into_owned();
            if file.starts_with('.') {
                continue;
            }
            let name = format!("{prefix}{file}");
            // Gone since it was listed, or a dangling link.
            let Ok(md) = fs::metadata(e.path()) else { continue };
            if md.is_dir() {
                if deep && name.split('/').count() < MAX_DEPTH {
                    walk(&e.path(), &format!("{name}/"), deep, out)?;
                }
            } else if is_synced_name(&name) {
                out.push((name, md));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    match walk(dir, "", !is_vault_root(dir), &mut out) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !dir.exists() => Ok(Vec::new()),
        Err(e) => Err(e),
        Ok(()) => Ok(out),
    }
}

/// Removes the folders `name` was in while they are empty, so a project moved
/// or deleted on another device doesn't stay behind as an empty folder.
fn remove_empty_parents(dir: &Path, name: &str) {
    let mut folder = split_name(name).0;
    while !folder.is_empty() {
        // Only removes empty folders.
        if fs::remove_dir(dir.join(folder)).is_err() {
            return;
        }
        folder = split_name(folder).0;
    }
}

pub struct FsStore {
    pub dir: PathBuf,
}

impl FsStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FsStore { dir: dir.into() }
    }
}

fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// `name.md`, or `name 2.md`, `name 3.md`... whichever is free in `dir`
/// (the same scheme the desktop app uses).
pub fn unique_name(dir: &Path, stem: &str) -> String {
    let first = format!("{stem}.md");
    if !dir.join(&first).exists() {
        return first;
    }
    (2..).map(|i| format!("{stem} {i}.md")).find(|n| !dir.join(n).exists()).unwrap()
}

impl LocalStore for FsStore {
    fn list(&self) -> Result<Vec<LocalEntry>> {
        Ok(note_files(&self.dir)?
            .into_iter()
            .map(|(name, md)| LocalEntry { name, size: md.len(), mtime: md.modified().map(ms).unwrap_or(0) })
            .collect())
    }

    fn read(&self, name: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.dir.join(name))?)
    }

    fn write(&self, name: &str, data: &[u8]) -> Result<LocalEntry> {
        let (folder, file) = split_name(name);
        let dir = self.dir.join(folder);
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".{file}.sync-tmp"));
        fs::write(&tmp, data)?;
        let dest = dir.join(file);
        fs::rename(&tmp, &dest)?;
        let md = fs::metadata(&dest)?;
        Ok(LocalEntry { name: name.to_string(), size: md.len(), mtime: md.modified().map(ms).unwrap_or(0) })
    }

    fn trash(&self, name: &str) -> Result<()> {
        let src = self.dir.join(name);
        if !src.exists() {
            return Ok(());
        }
        // The trash keeps the note's folder, so it can go back there.
        let (folder, file) = split_name(name);
        let tdir = self.dir.join(".trash").join(folder);
        fs::create_dir_all(&tdir)?;
        let stem = file.strip_suffix(".md").unwrap_or(file);
        let dest = tdir.join(unique_name(&tdir, stem));
        fs::rename(&src, &dest)?;
        // The file time records when it was trashed, as in the apps.
        if let Ok(f) = fs::File::options().write(true).open(&dest) {
            let _ = f.set_modified(SystemTime::now());
        }
        remove_empty_parents(&self.dir, name);
        Ok(())
    }

    fn subfolders(&self) -> bool {
        !is_vault_root(&self.dir)
    }

    fn remove(&self, name: &str) -> Result<()> {
        fs::remove_file(self.dir.join(name))?;
        remove_empty_parents(&self.dir, name);
        Ok(())
    }

    fn exists(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    fn stat(&self, name: &str) -> Option<LocalEntry> {
        let md = fs::metadata(self.dir.join(name)).ok()?;
        md.is_file().then(|| LocalEntry { name: name.to_string(), size: md.len(), mtime: md.modified().map(ms).unwrap_or(0) })
    }
}
