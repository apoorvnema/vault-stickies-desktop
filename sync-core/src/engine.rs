//! The sync itself: one pass that compares the notes folder, the remote and
//! what both looked like at the last sync, then uploads, downloads, merges or
//! deletes so the two match.
//!
//! Rules, per note:
//! - Changed on one side only: that side wins.
//! - Changed on both: a three-way merge against the last synced text, item by
//!   item for checklists; if the same lines changed, the remote version keeps the name and this device's
//!   version is kept as `<title> (conflict <device> <time>).md`.
//! - Deleted on one side and unchanged on the other: deleted on both (here it
//!   goes to the folder's `.trash`). Deleted on one side but edited on the
//!   other: the edit wins and the note comes back.
//! - Moved to another folder on one side (same file name and content under a
//!   new path): moved on the other too, taking an edit made there along.
//! - An image in the attachments folder is never merged: if both sides changed
//!   it, both files are kept. The apps give every photo and every version of a
//!   drawing a new name, so this only happens to files edited elsewhere.
//! - Deletions done here are added to the plugin's deletion history so other
//!   devices running Remotely Sync delete the file instead of re-uploading it.

use std::collections::{BTreeMap, BTreeSet};

use rand::RngCore;

use crate::crypto;
use crate::error::{Result, SyncError};
use crate::local::{is_attachment_name, split_name, LocalEntry, LocalStore, MAX_ATTACHMENT};
use crate::merge::{merge_note, merge_without_base};
use crate::meta::{RemoteMetadata, METADATA_FILE};
use crate::remote::{Remote, RemoteEntry};
use crate::state::{base_text, hash, short, FileState, Gone, SyncState, GONE_KEEP_MS, SEEN_KEEP};

/// A small file the apps rewrite after every change they push, so another
/// device can tell with one request whether anything changed. Remotely Sync
/// ignores dot-files, so it never syncs or deletes it.
pub const REV_FILE: &str = ".stickies-rev";

#[derive(Debug, Clone)]
pub struct SyncConfig {
    /// The notes folder's path inside the vault, e.g. `Sticky`. Empty when the
    /// notes are at the vault root.
    pub folder: String,
    /// The plugin's encryption password; empty for none.
    pub password: String,
    /// The plugin's encryption method: `openssl-base64` (Remotely Sync, and
    /// the default when empty) or `rclone-base64` (Remotely Save's default).
    pub method: String,
    /// Names conflict copies, e.g. `Phone`.
    pub device: String,
    /// Identifies the remote (backend, address, vault, password on or off).
    /// When it changes, the saved state is dropped and the next sync starts over.
    pub remote_id: String,
}

impl SyncConfig {
    pub fn new(folder: &str, password: &str, device: &str, remote_id: &str) -> Self {
        SyncConfig {
            folder: folder.trim_matches('/').to_string(),
            password: password.to_string(),
            method: String::new(),
            device: device.to_string(),
            remote_id: remote_id.to_string(),
        }
    }

    /// Sets the encryption method (see [`SyncConfig::method`]).
    pub fn with_method(mut self, method: &str) -> Self {
        self.method = method.to_string();
        self
    }

    pub fn cipher(&self) -> crypto::Cipher {
        crypto::Cipher::new(&self.password, &self.method)
    }

    /// Remotely Save keeps no deletion history on the remote (it remembers
    /// the last sync on each device instead), so with its rclone format the
    /// apps neither read nor write Remotely Sync's history file.
    fn remote_history(&self) -> bool {
        !(self.encrypted() && self.method == crypto::METHOD_RCLONE)
    }

    fn prefix(&self) -> String {
        if self.folder.is_empty() {
            String::new()
        } else {
            format!("{}/", self.folder)
        }
    }

    fn encrypted(&self) -> bool {
        !self.password.is_empty()
    }

    fn state_id(&self) -> String {
        let enc = match (self.encrypted(), self.method.as_str()) {
            (false, _) => "plain",
            (true, crypto::METHOD_RCLONE) => "rclone",
            (true, _) => "enc",
        };
        format!("{}|{}|{}", self.remote_id, self.folder, enc)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncReport {
    pub uploaded: Vec<String>,
    pub downloaded: Vec<String>,
    /// Notes deleted on the remote by another device and moved to `.trash` here.
    pub trashed_local: Vec<String>,
    pub deleted_remote: Vec<String>,
    pub merged: Vec<String>,
    /// Conflict copies created.
    pub conflicts: Vec<String>,
    /// Notes left for the next sync because they changed while this one ran.
    pub skipped: Vec<String>,
}

impl SyncReport {
    pub fn changed_local(&self) -> bool {
        !(self.downloaded.is_empty() && self.trashed_local.is_empty() && self.merged.is_empty() && self.conflicts.is_empty())
    }

    /// The notes among [`SyncReport::trashed_local`], without their images: what to tell the user.
    pub fn trashed_notes(&self) -> Vec<&str> {
        self.trashed_local.iter().map(String::as_str).filter(|n| !is_attachment_name(n)).collect()
    }

    pub fn changed_remote(&self) -> bool {
        !(self.uploaded.is_empty() && self.deleted_remote.is_empty())
    }
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The remote side of the notes folder after listing and decrypting names.
struct RemoteView {
    notes: BTreeMap<String, RemoteEntry>,
    metadata: Option<RemoteEntry>,
    rev: Option<RemoteEntry>,
}

struct Ctx<'a> {
    local: &'a dyn LocalStore,
    remote: &'a dyn Remote,
    cfg: &'a SyncConfig,
    state: &'a mut SyncState,
    /// The state of another route syncing the same folder, if any.
    sibling: Option<&'a SyncState>,
    report: SyncReport,
    prefix: String,
    cipher: crypto::Cipher,
    /// The names listed here, in lower case (see [`Ctx::hidden_here`]).
    listed: BTreeSet<String>,
}

impl<'a> Ctx<'a> {
    fn plain_key(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name)
    }

    /// Lists the remote and maps it to note names.
    fn view(&mut self) -> Result<RemoteView> {
        let enc = self.cfg.encrypted();
        let entries = if self.cipher.is_rclone() && !self.prefix.is_empty() {
            // Folder-aware names: list just the notes folder.
            self.remote.list(&self.cipher.encrypt_name(&self.prefix))?
        } else if enc {
            self.remote.list("")?
        } else {
            self.remote.list(&self.prefix)?
        };

        let mut plain_entries: Vec<(String, RemoteEntry)> = Vec::new();
        if enc {
            let mut names = BTreeMap::new();
            let mut ok = 0usize;
            let mut failed = 0usize;
            for e in entries {
                let plain = match self.state.names.get(&e.key) {
                    Some(p) => p.clone(),
                    None => match self.cipher.decrypt_name(&e.key) {
                        Ok(p) => p,
                        Err(_) => {
                            failed += 1;
                            continue;
                        }
                    },
                };
                ok += 1;
                names.insert(e.key.clone(), plain.clone());
                plain_entries.push((plain, e));
            }
            if ok == 0 && failed > 0 {
                return Err(SyncError::WrongPassword);
            }
            if ok == 0 && self.cipher.is_rclone() && !self.prefix.is_empty() {
                // Nothing under the notes folder's encrypted name. With another
                // password it would be under another name, and uploading would
                // put files Remotely Save can't read next to the vault: check
                // the password against the rest of the remote first.
                let sample = self.remote.list("")?;
                let total = sample.len();
                let readable = sample.iter().take(50).filter(|e| self.cipher.decrypt_name(&e.key).is_ok()).count();
                if total > 0 && readable == 0 {
                    return Err(SyncError::WrongPassword);
                }
            }
            self.state.names = names;
        } else {
            plain_entries = entries.into_iter().map(|e| (e.key.clone(), e)).collect();
        }

        let mut notes: BTreeMap<String, RemoteEntry> = BTreeMap::new();
        let mut metadata: Option<RemoteEntry> = None;
        let mut rev: Option<RemoteEntry> = None;
        let rev_key = self.plain_key(REV_FILE);
        for (plain, e) in plain_entries {
            if e.is_folder() || plain.ends_with('/') {
                continue;
            }
            if plain == METADATA_FILE {
                if metadata.as_ref().map(|m| e.mtime > m.mtime).unwrap_or(true) {
                    metadata = Some(e);
                }
                continue;
            }
            if plain == rev_key {
                rev = Some(e);
                continue;
            }
            let Some(name) = plain.strip_prefix(&self.prefix) else { continue };
            if !self.state.covers(name) {
                continue;
            }
            // With encryption the same path can exist under two names; keep the newest.
            let newer = notes.get(name).map(|old| e.mtime > old.mtime).unwrap_or(true);
            if newer {
                notes.insert(name.to_string(), e);
            }
        }
        if !enc {
            metadata = self.remote.stat(METADATA_FILE)?;
        }
        Ok(RemoteView { notes, metadata, rev })
    }

    fn read_metadata(&self, entry: &Option<RemoteEntry>) -> Result<RemoteMetadata> {
        let Some(e) = entry else { return Ok(RemoteMetadata::default()) };
        let raw = self.remote.get(&e.key)?;
        let raw = self.cipher.decrypt(&raw)?;
        RemoteMetadata::parse(&raw)
    }

    fn download(&self, entry: &RemoteEntry) -> Result<Vec<u8>> {
        let raw = self.remote.get(&entry.key)?;
        self.cipher.decrypt(&raw)
    }

    /// Uploads `data` as note `name`, to `existing_key` if the remote already
    /// has an object for it.
    fn upload_raw(&mut self, name: &str, data: &[u8], mtime: i64, existing_key: Option<&str>) -> Result<RemoteEntry> {
        let plain = self.plain_key(name);
        let (key, body) = if self.cfg.encrypted() {
            let key = existing_key
                .map(str::to_string)
                .unwrap_or_else(|| self.cipher.encrypt_name(&plain));
            self.state.names.insert(key.clone(), plain);
            (key, self.cipher.encrypt(data))
        } else {
            (plain, data.to_vec())
        };
        self.remote.put(&key, &body, mtime)
    }

    /// Remembers that `name` went away with its last agreed content.
    fn forget(&mut self, name: &str) {
        if let Some(f) = self.state.files.remove(name) {
            self.state.gone.insert(name.to_string(), Gone { hash: f.hash, at: now_ms() });
        }
    }

    fn record(&mut self, name: &str, data: &[u8], local: &LocalEntry, remote: &RemoteEntry) {
        self.state.gone.remove(name);
        let h = hash(data);
        let mut seen = Vec::new();
        if let Some(prev) = self.state.files.get(name) {
            seen = prev.seen.clone();
            if prev.hash != h {
                seen.retain(|s| s != short(&prev.hash));
                seen.push(short(&prev.hash).to_string());
            }
            if seen.len() > SEEN_KEEP {
                seen.drain(..seen.len() - SEEN_KEEP);
            }
        }
        self.state.files.insert(
            name.to_string(),
            FileState {
                hash: h,
                base: if is_attachment_name(name) { None } else { base_text(data) },
                local_mtime: local.mtime,
                local_size: local.size,
                remote_key: remote.key.clone(),
                remote_fp: remote.fingerprint(),
                seen,
            },
        );
    }

    fn upload(&mut self, name: &str, data: &[u8], local: &LocalEntry, existing_key: Option<&str>) -> Result<()> {
        let r = self.upload_raw(name, data, local.mtime, existing_key)?;
        self.record(name, data, local, &r);
        self.report.uploaded.push(name.to_string());
        Ok(())
    }

    /// True when the local file still looks as it did when listed.
    fn local_unchanged_since(&self, name: &str, seen: Option<&LocalEntry>) -> bool {
        let now = self.local.stat(name);
        match (seen, now) {
            (None, None) => true,
            (Some(a), Some(b)) => a.mtime == b.mtime && a.size == b.size,
            _ => false,
        }
    }

    fn write_local(&mut self, name: &str, data: &[u8], seen: Option<&LocalEntry>) -> Result<Option<LocalEntry>> {
        if !self.local_unchanged_since(name, seen) {
            self.report.skipped.push(name.to_string());
            return Ok(None);
        }
        Ok(Some(self.local.write(name, data)?))
    }

    fn conflict_name(&self, name: &str) -> String {
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "md"));
        let device: String = self
            .cfg
            .device
            .chars()
            .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '-' })
            .collect();
        let when = chrono::Local::now().format("%Y-%m-%d %H-%M");
        let base = format!("{stem} (conflict {} {when})", device.trim());
        let first = format!("{base}.{ext}");
        if !self.local.exists(&first) {
            return first;
        }
        (2..).map(|i| format!("{base} {i}.{ext}")).find(|n| !self.local.exists(n)).unwrap()
    }

    /// Both sides changed `name` differently.
    fn resolve(
        &mut self,
        name: &str,
        l: &LocalEntry,
        local_data: Vec<u8>,
        r: &RemoteEntry,
        remote_data: Vec<u8>,
        base: Option<String>,
    ) -> Result<()> {
        let texts = (std::str::from_utf8(&local_data), std::str::from_utf8(&remote_data));
        if let (false, (Ok(ours), Ok(theirs))) = (is_attachment_name(name), texts) {
            let merged = match &base {
                Some(base) => merge_note(base, ours, theirs),
                None => merge_without_base(ours, theirs),
            };
            if let Some(merged) = merged {
                let Some(le) = self.write_local(name, merged.as_bytes(), Some(l))? else { return Ok(()) };
                let re = self.upload_raw(name, merged.as_bytes(), le.mtime, Some(&r.key))?;
                self.record(name, merged.as_bytes(), &le, &re);
                self.report.merged.push(name.to_string());
                return Ok(());
            }
        }
        // Keep both: this device's text goes to a conflict copy, the remote's keeps the name.
        let copy = self.conflict_name(name);
        let Some(le) = self.write_local(name, &remote_data, Some(l))? else { return Ok(()) };
        self.record(name, &remote_data, &le, r);
        let ce = self.local.write(&copy, &local_data)?;
        self.upload(&copy, &local_data, &ce, None)?;
        self.report.downloaded.push(name.to_string());
        self.report.conflicts.push(copy);
        Ok(())
    }

    /// True when a note missing from the listing is there after all, e.g.
    /// under a folder name Windows spells differently. That is no deletion.
    /// (A note whose name only changed in upper or lower case is one.)
    fn hidden_here(&self, name: &str) -> bool {
        self.local.exists(name) && !self.listed.contains(&name.to_lowercase())
    }

    /// Notes that only changed folder, on one side. Handled before the rest,
    /// where a move would be a deletion and a new note: that would fill the
    /// trash, and bring the old one back if it was edited on the other side.
    /// Names dealt with are taken out of `locals` and `remotes`, and out of the state.
    fn follow_moves(
        &mut self,
        locals: &mut BTreeMap<String, LocalEntry>,
        remotes: &mut BTreeMap<String, RemoteEntry>,
        deletions: &mut Vec<String>,
        done: &mut BTreeSet<String>,
    ) -> Result<()> {
        let file = |n: &str| split_name(n).1.to_string();
        // New names on one side only, by file name.
        let mut new_there: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut new_here: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for n in remotes.keys().filter(|n| !locals.contains_key(*n) && !self.state.files.contains_key(*n)) {
            new_there.entry(file(n)).or_default().push(n.clone());
        }
        for n in locals.keys().filter(|n| !remotes.contains_key(*n) && !self.state.files.contains_key(*n)) {
            new_here.entry(file(n)).or_default().push(n.clone());
        }
        if new_there.is_empty() && new_here.is_empty() {
            return Ok(());
        }
        let known: Vec<(String, FileState)> = self.state.files.iter().map(|(n, s)| (n.clone(), s.clone())).collect();
        for (old, st) in known {
            match (locals.get(&old).cloned(), remotes.get(&old).cloned()) {
                // Moved on the other side.
                (Some(l), None) => {
                    let Some(names) = new_there.get_mut(&file(&old)) else { continue };
                    let mut found = None;
                    for (i, n) in names.iter().enumerate() {
                        if hash(&self.download(&remotes[n])?) == st.hash {
                            found = Some(i);
                            break;
                        }
                    }
                    let Some(i) = found else { continue };
                    let data = self.local.read(&old)?;
                    if !self.local_unchanged_since(&old, Some(&l)) {
                        continue;
                    }
                    let new = names.remove(i);
                    let r = remotes[&new].clone();
                    let Some(le) = self.write_local(&new, &data, None)? else { continue };
                    if hash(&data) == st.hash {
                        self.record(&new, &data, &le, &r);
                    } else {
                        self.upload(&new, &data, &le, Some(&r.key))?;
                    }
                    self.local.remove(&old)?;
                    self.forget(&old);
                    self.report.downloaded.push(new.clone());
                    done.extend([old, new]);
                }
                // Moved here, and edited on the other side meanwhile.
                (None, Some(r)) if st.remote_fp != r.fingerprint() => {
                    let Some(names) = new_here.get_mut(&file(&old)) else { continue };
                    let mut found = None;
                    for (i, n) in names.iter().enumerate() {
                        if hash(&self.local.read(n)?) == st.hash {
                            found = Some(i);
                            break;
                        }
                    }
                    let Some(i) = found else { continue };
                    let new = names.remove(i);
                    let data = self.download(&r)?;
                    let Some(le) = self.write_local(&new, &data, locals.get(&new))? else { continue };
                    self.upload(&new, &data, &le, None)?;
                    self.remote.delete(&r.key)?;
                    self.state.names.remove(&r.key);
                    self.forget(&old);
                    deletions.push(old.clone());
                    self.report.deleted_remote.push(old.clone());
                    self.report.downloaded.push(new.clone());
                    done.extend([old, new]);
                }
                _ => {}
            }
        }
        for n in done.iter() {
            locals.remove(n);
            remotes.remove(n);
        }
        Ok(())
    }

    fn sync_one(
        &mut self,
        name: &str,
        l: Option<&LocalEntry>,
        r: Option<&RemoteEntry>,
        meta: &RemoteMetadata,
        deletions: &mut Vec<String>,
    ) -> Result<()> {
        let st = self.state.files.get(name).cloned();
        match (l, r) {
            (Some(l), Some(r)) => {
                let quick_same = st.as_ref().map(|s| s.local_mtime == l.mtime && s.local_size == l.size).unwrap_or(false);
                let local_data = if quick_same { None } else { Some(self.local.read(name)?) };
                let local_changed = match (&st, &local_data) {
                    (None, _) => true,
                    (Some(_), None) => false,
                    (Some(s), Some(d)) => hash(d) != s.hash,
                };
                let remote_changed =
                    st.as_ref().map(|s| s.remote_fp != r.fingerprint() || s.remote_key != r.key).unwrap_or(true);

                match (local_changed, remote_changed) {
                    (false, false) => {
                        // Only the file time moved (or nothing): remember the new time.
                        if let (Some(s), Some(_)) = (self.state.files.get_mut(name), &local_data) {
                            s.local_mtime = l.mtime;
                            s.local_size = l.size;
                        }
                    }
                    (true, false) => {
                        let data = local_data.unwrap();
                        self.upload(name, &data, l, Some(&r.key))?;
                    }
                    (false, true) => {
                        let remote_data = self.download(r)?;
                        let same_as_base = st.as_ref().map(|s| s.hash == hash(&remote_data)).unwrap_or(false);
                        if same_as_base {
                            // Re-uploaded by someone without a content change.
                            let s = self.state.files.get_mut(name).unwrap();
                            s.remote_fp = r.fingerprint();
                            s.remote_key = r.key.clone();
                        } else if let Some(le) = self.write_local(name, &remote_data, Some(l))? {
                            self.record(name, &remote_data, &le, r);
                            self.report.downloaded.push(name.to_string());
                        }
                    }
                    (true, true) => {
                        let local_data = match local_data {
                            Some(d) => d,
                            None => self.local.read(name)?,
                        };
                        let remote_data = self.download(r)?;
                        let rh = hash(&remote_data);
                        if rh == hash(&local_data) {
                            self.record(name, &local_data, l, r);
                        } else if st.as_ref().map(|s| s.hash == rh).unwrap_or(false) {
                            // The remote only got a new ETag; the change is ours.
                            self.upload(name, &local_data, l, Some(&r.key))?;
                        } else {
                            // If this folder had the remote's content before (by the other
                            // route's history), the remote is just behind and this copy is newer.
                            let behind = rh != hash(&local_data)
                                && self.sibling.and_then(|s| s.files.get(name)).map(|k| k.had(&rh)).unwrap_or(false);
                            if behind {
                                self.upload(name, &local_data, l, Some(&r.key))?;
                            } else {
                                let base = st.and_then(|s| s.base);
                                self.resolve(name, l, local_data, r, remote_data, base)?;
                            }
                        }
                    }
                }
            }
            (Some(l), None) => {
                let data = self.local.read(name)?;
                match &st {
                    Some(s) => {
                        if hash(&data) != s.hash {
                            // Deleted elsewhere but edited here: the edit wins.
                            self.upload(name, &data, l, None)?;
                        } else if self.local_unchanged_since(name, Some(l)) {
                            self.local.trash(name)?;
                            self.forget(name);
                            self.report.trashed_local.push(name.to_string());
                        } else {
                            self.report.skipped.push(name.to_string());
                        }
                    }
                    None => {
                        let deleted_at = meta.deletion_time(&self.plain_key(name));
                        if deleted_at.map(|t| t >= l.mtime).unwrap_or(false) {
                            // Another device deleted it after this copy was last edited.
                            self.local.trash(name)?;
                            self.report.trashed_local.push(name.to_string());
                        } else {
                            self.upload(name, &data, l, None)?;
                        }
                    }
                }
            }
            (None, Some(r)) => {
                let remote_changed =
                    st.as_ref().map(|s| s.remote_fp != r.fingerprint() || s.remote_key != r.key).unwrap_or(true);
                if st.is_some() && !remote_changed && self.hidden_here(name) {
                    self.report.skipped.push(name.to_string());
                } else if st.is_some() && !remote_changed {
                    // Deleted here: delete it on the remote too.
                    self.remote.delete(&r.key)?;
                    self.forget(name);
                    self.state.names.remove(&r.key);
                    deletions.push(name.to_string());
                    self.report.deleted_remote.push(name.to_string());
                } else {
                    let data = self.download(r)?;
                    let h = hash(&data);
                    // Deleted here while syncing the other way: delete it on this remote too.
                    let gone_elsewhere = st.is_none() && self.sibling.and_then(|s| s.gone.get(name)).map(|g| g.hash == h).unwrap_or(false);
                    if gone_elsewhere {
                        self.remote.delete(&r.key)?;
                        self.state.names.remove(&r.key);
                        self.state.gone.insert(name.to_string(), Gone { hash: h, at: now_ms() });
                        deletions.push(name.to_string());
                        self.report.deleted_remote.push(name.to_string());
                    } else if let Some(le) = self.write_local(name, &data, None)? {
                        self.record(name, &data, &le, r);
                        self.report.downloaded.push(name.to_string());
                    }
                }
            }
            (None, None) => {
                self.forget(name);
            }
        }
        Ok(())
    }

    fn write_metadata(&mut self, deleted: &[String]) -> Result<()> {
        // Read it again just before writing, to lose as little as possible of
        // what a device running the plugin wrote in the meantime.
        let fresh = if self.cfg.encrypted() {
            self.view()?.metadata
        } else {
            self.remote.stat(METADATA_FILE)?
        };
        let mut meta = self.read_metadata(&fresh)?;
        let now = now_ms();
        for name in deleted {
            meta.record_deletion(&self.plain_key(name), now);
        }
        let body = meta.serialize(now);
        if self.cfg.encrypted() {
            let key = fresh
                .map(|e| e.key)
                .unwrap_or_else(|| self.cipher.encrypt_name(METADATA_FILE));
            self.state.names.insert(key.clone(), METADATA_FILE.to_string());
            self.remote.put(&key, &self.cipher.encrypt(&body), now)?;
        } else {
            self.remote.put(METADATA_FILE, &body, now)?;
        }
        Ok(())
    }

    fn bump_rev(&mut self, existing: Option<&RemoteEntry>) -> Result<()> {
        let mut token = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut token);
        let body = format!(
            "{{\"rev\":\"{}\",\"device\":{},\"at\":{}}}",
            token.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            serde_json::Value::from(self.cfg.device.clone()),
            now_ms()
        );
        let plain = self.plain_key(REV_FILE);
        let e = if self.cfg.encrypted() {
            let key = existing
                .map(|e| e.key.clone())
                .unwrap_or_else(|| self.cipher.encrypt_name(&plain));
            self.state.names.insert(key.clone(), plain);
            self.remote.put(&key, &self.cipher.encrypt(body.as_bytes()), now_ms())?
        } else {
            self.remote.put(&plain, body.as_bytes(), now_ms())?
        };
        self.state.rev_fp = Some(e.fingerprint());
        self.state.rev_key = Some(e.key);
        Ok(())
    }
}

/// Runs one sync pass. `state` is updated in place; save it afterwards. If
/// the pass fails halfway, saving the state is still safe: the next pass
/// compares contents and picks up where this one stopped.
pub fn sync(local: &dyn LocalStore, remote: &dyn Remote, cfg: &SyncConfig, state: &mut SyncState) -> Result<SyncReport> {
    sync_with_sibling(local, remote, cfg, state, None)
}

/// Like [`sync`], for a folder that also syncs over another route (a phone
/// that syncs with the computer at home and with a server when away), each
/// with its own state. `sibling` is the other route's state: when this route
/// meets a note for the first time with both sides edited, the version the
/// other route last agreed on is the merge base, instead of making a
/// conflict copy.
pub fn sync_with_sibling(
    local: &dyn LocalStore,
    remote: &dyn Remote,
    cfg: &SyncConfig,
    state: &mut SyncState,
    sibling: Option<&SyncState>,
) -> Result<SyncReport> {
    if state.remote_id != cfg.state_id() {
        *state = SyncState { remote_id: cfg.state_id(), ..Default::default() };
    }
    let mut ctx = Ctx { local, remote, cfg, state, sibling, report: SyncReport::default(), prefix: cfg.prefix(), cipher: cfg.cipher(), listed: BTreeSet::new() };
    // With the vault's own root as the notes folder, subfolders are the rest
    // of the vault: only the top level takes part. Notes in subfolders synced
    // before are left alone on both sides, not taken for deleted.
    ctx.state.flat = cfg.folder.is_empty() || !local.subfolders();
    ctx.state.images = local.images();
    let mut files = std::mem::take(&mut ctx.state.files);
    files.retain(|n, _| ctx.state.covers(n));
    ctx.state.files = files;

    let mut view = ctx.view()?;
    // A remote with nothing at all on it (no notes, no change marker, no
    // deletion history) while this device synced notes before is far more
    // likely a wrong address, base folder or bucket than every note deleted
    // elsewhere. Stop instead of moving every note here to the trash.
    let synced_before = ctx.state.files.len();
    if synced_before > 0 && view.notes.is_empty() && view.rev.is_none() && view.metadata.is_none() {
        return Err(SyncError::RemoteLooksEmpty(synced_before));
    }
    let meta = if cfg.remote_history() { ctx.read_metadata(&view.metadata)? } else { RemoteMetadata::default() };
    let mut locals: BTreeMap<String, LocalEntry> =
        local.list()?.into_iter().filter(|e| ctx.state.covers(&e.name)).map(|e| (e.name.clone(), e)).collect();
    ctx.listed = locals.keys().map(|n| n.to_lowercase()).collect();

    let mut deletions = Vec::new();
    let mut first_error = None;
    let mut moved = BTreeSet::new();
    if let Err(e) = ctx.follow_moves(&mut locals, &mut view.notes, &mut deletions, &mut moved) {
        first_error = Some(e);
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    names.extend(locals.keys().cloned());
    names.extend(view.notes.keys().cloned());
    names.extend(ctx.state.files.keys().filter(|n| !moved.contains(*n)).cloned());

    // Images first, so another device doesn't get a note before its photos.
    let (images, notes): (Vec<_>, Vec<_>) = names.into_iter().partition(|n| is_attachment_name(n));

    for name in images.iter().chain(&notes) {
        // An image too large to sync is left alone on both sides, also when it
        // was synced before it grew: skipping only one side would look like a deletion.
        let size = locals.get(name).map(|l| l.size).max(view.notes.get(name).map(|r| r.size));
        if is_attachment_name(name) && size.is_some_and(|s| s > MAX_ATTACHMENT) {
            continue;
        }
        if let Err(e) = ctx.sync_one(name, locals.get(name), view.notes.get(name), &meta, &mut deletions) {
            // One bad note must not stop the others; report the first error at the end.
            if first_error.is_none() {
                first_error = Some(e);
            }
        }
    }

    if !deletions.is_empty() && cfg.remote_history() {
        ctx.write_metadata(&deletions)?;
    }
    if ctx.report.changed_remote() {
        ctx.bump_rev(view.rev.as_ref())?;
    } else if let Some(r) = &view.rev {
        ctx.state.rev_fp = Some(r.fingerprint());
        ctx.state.rev_key = Some(r.key.clone());
    }
    let cutoff = now_ms() - GONE_KEEP_MS;
    ctx.state.gone.retain(|_, g| g.at >= cutoff);
    ctx.state.last_sync = Some(now_ms());

    if let Some(e) = first_error {
        return Err(e);
    }
    Ok(ctx.report)
}

/// A cheap check for "is there anything to download?", for frequent polling.
///
/// Unencrypted, it lists the notes folder (one request) and compares it with
/// the last sync, so it also sees changes made by the Obsidian plugin.
/// Encrypted, names can't be listed by folder, so it reads only the
/// [`REV_FILE`] marker the apps bump; changes made only by the plugin show up
/// at the next full sync.
pub fn remote_changed(remote: &dyn Remote, cfg: &SyncConfig, state: &SyncState) -> Result<bool> {
    if state.remote_id != cfg.state_id() || state.last_sync.is_none() {
        return Ok(true);
    }
    let cipher = cfg.cipher();
    if cipher.is_rclone() {
        // rclone names can be listed by folder, so this also sees changes
        // made by Remotely Save, which never touches the change marker.
        let prefix = cfg.prefix();
        let mut seen = 0usize;
        for e in remote.list(&cipher.encrypt_name(&prefix))? {
            let plain = match state.names.get(&e.key) {
                Some(p) => p.clone(),
                None => match cipher.decrypt_name(&e.key) {
                    Ok(p) => p,
                    Err(_) => continue,
                },
            };
            let Some(name) = plain.strip_prefix(&prefix) else { continue };
            if !state.covers(name) {
                continue;
            }
            let known = state.files.get(name);
            if e.size > MAX_ATTACHMENT && is_attachment_name(name) {
                seen += usize::from(known.is_some()); // never synced, so never news
                continue;
            }
            seen += 1;
            match known {
                Some(s) if s.remote_fp == e.fingerprint() => {}
                _ => return Ok(true),
            }
        }
        return Ok(seen != state.files.len());
    }
    if cfg.encrypted() {
        let Some(key) = &state.rev_key else { return Ok(true) };
        let now = remote.stat(key)?.map(|e| e.fingerprint());
        return Ok(now != state.rev_fp);
    }
    let prefix = cfg.prefix();
    let mut seen = 0usize;
    for e in remote.list(&prefix)? {
        let Some(name) = e.key.strip_prefix(&prefix) else { continue };
        if !state.covers(name) {
            continue;
        }
        let known = state.files.get(name);
        if e.size > MAX_ATTACHMENT && is_attachment_name(name) {
            seen += usize::from(known.is_some()); // never synced, so never news
            continue;
        }
        seen += 1;
        match known {
            Some(s) if s.remote_fp == e.fingerprint() => {}
            _ => return Ok(true),
        }
    }
    Ok(seen != state.files.len())
}
