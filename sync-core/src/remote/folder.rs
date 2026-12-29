//! A notes folder on this machine, seen as a remote. The desktop app serves it
//! to paired phones (see [`crate::peer`]), so a phone syncs straight with the
//! desktop's notes using the same engine it uses with a server.
//!
//! Layout, unencrypted (peers talk over TLS): `<prefix>/<note>.md` is the
//! note in the folder itself and `<prefix>/attachments/<image>` an image in its
//! attachments folder; every other key (the deletion history, the
//! change marker) is kept in a side folder, out of the notes. A note deleted
//! through the remote goes to the folder's `.trash`, as deleting it in the app
//! does.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::{Remote, RemoteEntry};
use crate::error::{Result, SyncError};
use crate::local::{is_attachment_name, is_synced_name, is_vault_root, note_files, split_name, FsStore, LocalStore};
use crate::state::{hash, short, FileState, Gone, SyncState, GONE_KEEP_MS, SEEN_KEEP};

/// In the side folder: the contents the notes had as peers changed them,
/// and the notes they deleted, in the shape of a [`SyncState`]. The folder's
/// own sync with a server passes it to [`crate::sync_with_sibling`], so a
/// stale copy on the server isn't taken for a new edit. Dot-files aren't listed.
const HISTORY: &str = ".history.json";
static HISTORY_LOCK: Mutex<()> = Mutex::new(());

/// The notes' key prefix a peer uses (`Sticky/Note.md`).
pub const PEER_PREFIX: &str = "Sticky";

pub struct FolderRemote {
    notes: PathBuf,
    side: PathBuf,
    prefix: String,
    /// Notes in subfolders are served too (not when `notes` is a vault's root).
    deep: bool,
    /// Content hashes of images by path, with the time and size they had. A
    /// waiting phone has the folder listed several times a second; photos are
    /// too large to read each time.
    hashes: Mutex<HashMap<PathBuf, (i64, u64, String)>>,
}

fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A key as one file name in the side folder.
fn side_name(key: &str) -> String {
    super::encode_segment(key)
}

impl FolderRemote {
    /// `notes` is the notes folder; `side` holds the sync's own files.
    pub fn new(notes: impl Into<PathBuf>, side: impl Into<PathBuf>) -> Self {
        let notes = notes.into();
        let deep = !is_vault_root(&notes);
        let r = FolderRemote { notes, side: side.into(), prefix: format!("{PEER_PREFIX}/"), deep, hashes: Mutex::default() };
        r.adopt_side_files();
        r
    }

    /// Versions without subfolders or images kept a phone's `Folder/Note.md` and
    /// `attachments/Photo.jpg` in the side folder. Puts them where they belong; otherwise the phone would
    /// take them for deleted here.
    fn adopt_side_files(&self) {
        let Ok(rd) = fs::read_dir(&self.side) else { return };
        for d in rd.flatten() {
            let Ok(file) = d.file_name().into_string() else { continue };
            let Ok(key) = percent_encoding::percent_decode_str(&file).decode_utf8() else { continue };
            let Some(name) = self.note(&key) else { continue };
            let Ok(data) = fs::read(d.path()) else { continue };
            let store = FsStore::new(&self.notes);
            let to = match store.read(name) {
                Ok(here) if here == data => None,
                // Images are never edited under the same name; keep the one here.
                Ok(_) if is_attachment_name(name) => None,
                // Another note took the name: keep both.
                Ok(_) => {
                    let (folder, file) = split_name(name);
                    let stem = file.strip_suffix(".md").unwrap_or(file);
                    let free = crate::local::unique_name(&self.notes.join(folder), &format!("{stem} (from phone)"));
                    Some(if folder.is_empty() { free } else { format!("{folder}/{free}") })
                }
                Err(_) => Some(name.to_string()),
            };
            if to.map(|to| store.write(&to, &data).is_ok()).unwrap_or(true) {
                let _ = fs::remove_file(d.path());
            }
        }
    }

    pub fn notes_dir(&self) -> &Path {
        &self.notes
    }

    pub fn history_path(side: &Path) -> PathBuf {
        side.join(HISTORY)
    }

    /// What peers did to the notes (see [`HISTORY`]); empty when nothing yet.
    pub fn load_history(side: &Path) -> SyncState {
        let _g = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        SyncState::load(&Self::history_path(side)).unwrap_or_default()
    }

    /// Notes that a peer replaced `old` with `new` (`None`: deleted).
    fn remember(&self, name: &str, old: Option<&[u8]>, new: Option<&[u8]>) {
        let _g = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = Self::history_path(&self.side);
        let mut h = SyncState::load(&path).unwrap_or_default();
        let now = crate::engine::now_ms();
        let entry = h.files.entry(name.to_string()).or_default();
        let mut seen = std::mem::take(&mut entry.seen);
        let mut add = |x: &str| {
            seen.retain(|s| s != short(x));
            seen.push(short(x).to_string());
        };
        if !entry.hash.is_empty() {
            add(&entry.hash.clone());
        }
        if let Some(o) = old {
            add(&hash(o));
        }
        match new {
            Some(n) => {
                let nh = hash(n);
                seen.retain(|s| s != short(&nh));
                if seen.len() > SEEN_KEEP {
                    seen.drain(..seen.len() - SEEN_KEEP);
                }
                *entry = FileState { hash: nh, seen, ..Default::default() };
                h.gone.remove(name);
            }
            None => {
                h.files.remove(name);
                if let Some(o) = old {
                    h.gone.insert(name.to_string(), Gone { hash: hash(o), at: now });
                }
            }
        }
        h.gone.retain(|_, g| g.at >= now - GONE_KEEP_MS);
        if fs::create_dir_all(&self.side).is_ok() {
            let _ = h.save(&path);
        }
    }

    /// The note or image a key names, if it names one.
    fn note<'a>(&self, key: &'a str) -> Option<&'a str> {
        key.strip_prefix(&self.prefix).filter(|n| is_attachment_name(n) || is_synced_name(n) && (self.deep || !n.contains('/')))
    }

    fn check_key(key: &str) -> Result<()> {
        if key.is_empty() || key.split('/').any(|s| s == ".." || s == ".") || key.contains('\\') || key.starts_with('/') {
            return Err(SyncError::Other(format!("bad key {key:?}")));
        }
        Ok(())
    }

    fn entry(&self, key: String, path: &Path) -> Option<RemoteEntry> {
        let md = fs::metadata(path).ok().filter(|m| m.is_file())?;
        let (mtime, size) = (md.modified().map(ms).unwrap_or(0), md.len());
        let image = self.note(&key).is_some_and(is_attachment_name);
        if image {
            let known = self.hashes.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, _, etag)) = known.get(path).filter(|(t, s, _)| (*t, *s) == (mtime, size)) {
                return Some(RemoteEntry { key, size, mtime, etag: Some(etag.clone()) });
            }
        }
        let data = fs::read(path).ok()?;
        // A content hash: tells versions apart even within the same second.
        let etag = Sha256::digest(&data).iter().take(16).map(|b| format!("{b:02x}")).collect::<String>();
        // One changed a moment ago may still be being written: read it again next time.
        if image && data.len() as u64 == size && mtime < crate::engine::now_ms() - 2_000 {
            self.hashes.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_path_buf(), (mtime, size, etag.clone()));
        }
        Some(RemoteEntry { key, size, mtime, etag: Some(etag) })
    }

    fn path(&self, key: &str) -> PathBuf {
        match self.note(key) {
            Some(n) => self.notes.join(n),
            None => self.side.join(side_name(key)),
        }
    }

    /// Everything, for listing and for change tokens.
    fn all(&self) -> Result<Vec<RemoteEntry>> {
        let mut out = Vec::new();
        for (name, _) in note_files(&self.notes)? {
            if let Some(e) = self.entry(format!("{}{name}", self.prefix), &self.notes.join(&name)) {
                out.push(e);
            }
        }
        match fs::read_dir(&self.side) {
            Ok(rd) => {
                for d in rd.flatten() {
                    let Ok(name) = d.file_name().into_string() else { continue };
                    let Ok(key) = percent_encoding::percent_decode_str(&name).decode_utf8() else { continue };
                    if name.starts_with('.') {
                        continue;
                    }
                    if let Some(e) = self.entry(key.into_owned(), &d.path()) {
                        out.push(e);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        for a in FsStore::new(&self.notes).attachments()? {
            out.extend(self.entry(format!("{}{}", self.prefix, a.name), &self.notes.join(&a.name)));
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    /// Changes whenever a note or a sync file changes: what a waiting peer watches.
    pub fn change_token(&self) -> Result<String> {
        let mut h = Sha256::new();
        for e in self.all()? {
            h.update(e.key.as_bytes());
            h.update([0]);
            h.update(e.etag.unwrap_or_default().as_bytes());
            h.update([0]);
        }
        Ok(h.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect())
    }

    /// Waits up to `timeout` for the change token to differ from `since`;
    /// returns the token then.
    pub fn wait_change(&self, since: &str, timeout: Duration) -> Result<String> {
        let end = std::time::Instant::now() + timeout;
        loop {
            let t = self.change_token()?;
            if t != since || std::time::Instant::now() >= end {
                return Ok(t);
            }
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

impl Remote for FolderRemote {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>> {
        Ok(self.all()?.into_iter().filter(|e| e.key.starts_with(prefix)).collect())
    }

    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>> {
        Self::check_key(key)?;
        Ok(self.entry(key.to_string(), &self.path(key)))
    }

    fn get(&self, key: &str) -> Result<Vec<u8>> {
        Self::check_key(key)?;
        fs::read(self.path(key)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SyncError::Http { status: 404, what: key.to_string() }
            } else {
                e.into()
            }
        })
    }

    fn put(&self, key: &str, data: &[u8], mtime: i64) -> Result<RemoteEntry> {
        Self::check_key(key)?;
        let path = match self.note(key) {
            Some(n) => {
                let old = fs::read(self.notes.join(n)).ok();
                // The same one-step write the local store uses.
                FsStore::new(&self.notes).write(n, data)?;
                self.remember(n, old.as_deref(), Some(data));
                self.notes.join(n)
            }
            None => {
                if key.starts_with(&self.prefix) && key.ends_with('/') {
                    // Folders exist implicitly.
                    return Ok(RemoteEntry { key: key.to_string(), size: 0, mtime, etag: None });
                }
                fs::create_dir_all(&self.side)?;
                let p = self.side.join(side_name(key));
                let tmp = self.side.join(format!(".{}.tmp", side_name(key)));
                fs::write(&tmp, data)?;
                fs::rename(&tmp, &p)?;
                p
            }
        };
        if mtime > 0 {
            if let Ok(f) = fs::File::options().write(true).open(&path) {
                let _ = f.set_modified(UNIX_EPOCH + Duration::from_millis(mtime as u64));
            }
        }
        self.entry(key.to_string(), &path).ok_or_else(|| SyncError::Other(format!("could not write {key}")))
    }

    fn delete(&self, key: &str) -> Result<()> {
        Self::check_key(key)?;
        match self.note(key) {
            Some(n) => {
                let old = fs::read(self.notes.join(n)).ok();
                FsStore::new(&self.notes).trash(n)?;
                self.remember(n, old.as_deref(), None);
                Ok(())
            }
            None => match fs::remove_file(self.side.join(side_name(key))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sync, SyncConfig, SyncState};

    #[test]
    fn a_phone_syncs_with_the_desktop_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let desk = tmp.path().join("Sticky");
        let phone = tmp.path().join("phone");
        fs::create_dir_all(&desk).unwrap();
        fs::create_dir_all(&phone).unwrap();
        let remote = FolderRemote::new(&desk, tmp.path().join("side"));
        let local = FsStore::new(&phone);
        let cfg = SyncConfig::new(PEER_PREFIX, "", "Phone", "peer:test");
        let mut st = SyncState::default();

        fs::write(desk.join("Desk.md"), "from the desk").unwrap();
        fs::write(desk.join(".stickies.json"), "{}").unwrap();
        fs::write(phone.join("Phone.md"), "from the phone").unwrap();
        let t0 = remote.change_token().unwrap();
        let r = sync(&local, &remote, &cfg, &mut st).unwrap();
        assert_eq!(r.downloaded, vec!["Desk.md"]);
        assert_eq!(r.uploaded, vec!["Phone.md"]);
        assert_eq!(fs::read_to_string(desk.join("Phone.md")).unwrap(), "from the phone");
        assert_eq!(fs::read_to_string(phone.join("Desk.md")).unwrap(), "from the desk");
        // The sync's own files stay out of the notes folder.
        let mut in_desk: Vec<_> = fs::read_dir(&desk).unwrap().map(|d| d.unwrap().file_name().into_string().unwrap()).collect();
        in_desk.sort();
        assert_eq!(in_desk, vec![".stickies.json", "Desk.md", "Phone.md"]);
        assert_ne!(remote.change_token().unwrap(), t0);

        // An edit on the desktop is seen by the cheap check and synced.
        assert!(!crate::remote_changed(&remote, &cfg, &st).unwrap());
        std::thread::sleep(Duration::from_millis(20));
        fs::write(desk.join("Desk.md"), "edited on the desk").unwrap();
        assert!(crate::remote_changed(&remote, &cfg, &st).unwrap());
        assert_eq!(sync(&local, &remote, &cfg, &mut st).unwrap().downloaded, vec!["Desk.md"]);

        // A note deleted on the phone goes to the desktop's trash.
        fs::remove_file(phone.join("Phone.md")).unwrap();
        let r = sync(&local, &remote, &cfg, &mut st).unwrap();
        assert_eq!(r.deleted_remote, vec!["Phone.md"]);
        assert!(!desk.join("Phone.md").exists());
        assert_eq!(fs::read_to_string(desk.join(".trash/Phone.md")).unwrap(), "from the phone");

        // Deleted on the desktop: moved to the phone's trash.
        FsStore::new(&desk).trash("Desk.md").unwrap();
        let r = sync(&local, &remote, &cfg, &mut st).unwrap();
        assert_eq!(r.trashed_local, vec!["Desk.md"]);
    }

    #[test]
    fn images_go_to_the_attachments_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (desk, side, phone) = (tmp.path().join("Sticky"), tmp.path().join("side"), tmp.path().join("phone"));
        // An older desktop kept a phone's photo in the side folder.
        fs::create_dir_all(&side).unwrap();
        fs::write(side.join("Sticky%2Fattachments%2FOld.jpg"), b"old").unwrap();
        let remote = FolderRemote::new(&desk, &side);
        assert_eq!(fs::read(desk.join("attachments/Old.jpg")).unwrap(), b"old");
        assert!(!side.join("Sticky%2Fattachments%2FOld.jpg").exists());

        let local = FsStore::new(&phone);
        local.write("attachments/P.jpg", b"photo").unwrap();
        let cfg = SyncConfig::new(PEER_PREFIX, "", "Phone", "peer:test");
        let mut st = SyncState::default();
        let r = sync(&local, &remote, &cfg, &mut st).unwrap();
        assert_eq!((r.uploaded, r.downloaded), (vec!["attachments/P.jpg".to_string()], vec!["attachments/Old.jpg".to_string()]));
        assert_eq!(fs::read(desk.join("attachments/P.jpg")).unwrap(), b"photo");
        assert!(!crate::remote_changed(&remote, &cfg, &st).unwrap());

        // A changed image is noticed, although hashes of images are remembered.
        let old = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let set = |data: &[u8], t| {
            fs::write(desk.join("attachments/P.jpg"), data).unwrap();
            fs::File::options().write(true).open(desk.join("attachments/P.jpg")).unwrap().set_modified(t).unwrap();
        };
        set(b"one", old);
        let t = remote.change_token().unwrap();
        assert_eq!(remote.hashes.lock().unwrap().len(), 1);
        assert_eq!(remote.change_token().unwrap(), t);
        set(b"two", old + Duration::from_secs(5));
        assert_ne!(remote.change_token().unwrap(), t);

        remote.delete("Sticky/attachments/P.jpg").unwrap();
        assert!(desk.join(".trash/attachments/P.jpg").exists());
    }

    #[test]
    fn keys_cannot_leave_the_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = FolderRemote::new(tmp.path().join("n"), tmp.path().join("s"));
        for k in ["../x", "Sticky/../../x", "/etc/passwd", "a\\b", ""] {
            assert!(remote.get(k).is_err(), "{k}");
            assert!(remote.put(k, b"x", 0).is_err(), "{k}");
        }
        // Odd but harmless keys land in the side folder, encoded.
        remote.put("Sticky/.sub/x.md", b"x", 0).unwrap();
        assert!(tmp.path().join("s").join("Sticky%2F.sub%2Fx.md").exists());
        assert_eq!(remote.get("Sticky/.sub/x.md").unwrap(), b"x");
    }

    #[test]
    fn serves_notes_in_subfolders() {
        let tmp = tempfile::tempdir().unwrap();
        let (notes, side) = (tmp.path().join("n"), tmp.path().join("s"));
        // Left in the side folder by a version without subfolders.
        fs::create_dir_all(&side).unwrap();
        fs::create_dir_all(notes.join("P")).unwrap();
        fs::write(side.join("Sticky%2FP%2Fold.md"), "old").unwrap();
        fs::write(side.join("Sticky%2FP%2Ftaken.md"), "phone's").unwrap();
        fs::write(notes.join("P/taken.md"), "desk's").unwrap();
        let r = FolderRemote::new(&notes, &side);
        assert_eq!(fs::read_to_string(notes.join("P/old.md")).unwrap(), "old");
        assert_eq!(fs::read_to_string(notes.join("P/taken.md")).unwrap(), "desk's");
        assert_eq!(fs::read_to_string(notes.join("P/taken (from phone).md")).unwrap(), "phone's");

        r.put("Sticky/Q/x.md", b"x", 0).unwrap();
        assert_eq!(fs::read_to_string(notes.join("Q/x.md")).unwrap(), "x");
        let keys: Vec<_> = r.list("").unwrap().into_iter().map(|e| e.key).collect();
        assert_eq!(keys, vec!["Sticky/P/old.md", "Sticky/P/taken (from phone).md", "Sticky/P/taken.md", "Sticky/Q/x.md"]);
        r.delete("Sticky/Q/x.md").unwrap();
        assert!(notes.join(".trash/Q/x.md").exists());
        assert!(!notes.join("Q").exists());

        // A vault's own root: the rest of the vault stays out of it.
        fs::create_dir_all(notes.join(".obsidian")).unwrap();
        let r = FolderRemote::new(&notes, &side);
        assert!(r.list("").unwrap().is_empty());
    }

    #[test]
    fn waiting_returns_on_a_change() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("n");
        fs::create_dir_all(&notes).unwrap();
        let remote = std::sync::Arc::new(FolderRemote::new(&notes, tmp.path().join("s")));
        let t = remote.change_token().unwrap();
        assert_eq!(remote.wait_change(&t, Duration::from_millis(500)).unwrap(), t);
        let n2 = notes.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            fs::write(n2.join("A.md"), "a").unwrap();
        });
        let start = std::time::Instant::now();
        assert_ne!(remote.wait_change(&t, Duration::from_secs(10)).unwrap(), t);
        assert!(start.elapsed() < Duration::from_secs(3));
        h.join().unwrap();
    }

    #[test]
    fn remembers_what_peers_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("Sticky");
        let side = tmp.path().join("side");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("A.md"), "desk version").unwrap();
        let r = FolderRemote::new(&notes, &side);
        r.put("Sticky/A.md", b"phone version", 0).unwrap();
        r.put("Sticky/A.md", b"phone again", 0).unwrap();
        r.put("Sticky/B.md", b"bee", 0).unwrap();
        r.delete("Sticky/B.md").unwrap();
        // Sync files don't count.
        r.put("_meta.json", b"{}", 0).unwrap();

        let h = FolderRemote::load_history(&side);
        let a = &h.files["A.md"];
        assert!(a.had(&crate::state::hash(b"desk version")));
        assert!(a.had(&crate::state::hash(b"phone version")));
        assert!(a.had(&crate::state::hash(b"phone again")));
        assert!(!a.had(&crate::state::hash(b"never")));
        assert!(!h.files.contains_key("B.md"));
        assert_eq!(h.gone["B.md"].hash, crate::state::hash(b"bee"));
        assert_eq!(h.files.len(), 1);
        // The history file isn't listed as a remote file.
        assert!(r.list("").unwrap().iter().all(|e| !e.key.contains("history")));
    }
}
