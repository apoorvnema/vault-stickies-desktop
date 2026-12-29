//! Two (or three) devices syncing through one remote, end to end, with real
//! note folders on disk and an in-memory remote.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use tempfile::TempDir;
use vault_stickies_sync::crypto;
use vault_stickies_sync::meta::{RemoteMetadata, METADATA_FILE};
use vault_stickies_sync::remote::memory::MemoryRemote;
use vault_stickies_sync::{remote_changed, sync, FsStore, LocalEntry, LocalStore, Remote, SyncConfig, SyncReport, SyncState};

/// Each edit gets a later file time, so tests never depend on clock resolution.
static CLOCK: AtomicI64 = AtomicI64::new(0);

fn tick() -> SystemTime {
    let base = SystemTime::now() - Duration::from_secs(3600);
    base + Duration::from_millis(CLOCK.fetch_add(1000, Ordering::SeqCst) as u64)
}

struct Device {
    _tmp: TempDir,
    dir: PathBuf,
    state: SyncState,
    cfg: SyncConfig,
}

impl Device {
    fn new(name: &str, password: &str) -> Self {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("Vault").join("Sticky");
        fs::create_dir_all(&dir).unwrap();
        Device { dir, _tmp: tmp, state: SyncState::default(), cfg: SyncConfig::new("Sticky", password, name, "mem") }
    }

    fn sync(&mut self, r: &dyn Remote) -> SyncReport {
        sync(&FsStore::new(&self.dir), r, &self.cfg, &mut self.state).unwrap()
    }

    fn write(&self, name: &str, text: &str) {
        let p = self.dir.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        fs::File::options().write(true).open(&p).unwrap().set_modified(tick()).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        let to = self.dir.join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(self.dir.join(from), to).unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(name)).ok()
    }

    fn delete(&self, name: &str) {
        fs::remove_file(self.dir.join(name)).unwrap();
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v
    }

    fn trash(&self) -> Vec<String> {
        let t = self.dir.join(".trash");
        if !t.exists() {
            return vec![];
        }
        let mut v: Vec<String> =
            fs::read_dir(t).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
}

fn note(color: &str, updated: &str, body: &str) -> String {
    format!("---\ncolor: {color}\ncssclasses: [sticky, sticky-{color}]\ncreated: 2026-12-17 18:02\nupdated: {updated}\ntags: [sticky]\n---\n{body}")
}

fn metadata(r: &MemoryRemote, password: &str) -> RemoteMetadata {
    let key = if password.is_empty() {
        METADATA_FILE.to_string()
    } else {
        r.keys().into_iter().find(|k| crypto::decrypt_name(k, password).ok().as_deref() == Some(METADATA_FILE)).unwrap()
    };
    let raw = r.raw(&key).unwrap();
    let raw = if password.is_empty() { raw } else { crypto::decrypt(&raw, password).unwrap() };
    RemoteMetadata::parse(&raw).unwrap()
}

#[test]
fn new_notes_reach_the_other_device() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("Groceries.md", &note("yellow", "1", "- [ ] milk\n"));
    a.write("Ideas.md", &note("blue", "1", "ship it\n"));

    let rep = a.sync(&r);
    assert_eq!(rep.uploaded, vec!["Groceries.md", "Ideas.md"]);
    assert!(r.keys().contains(&"Sticky/Groceries.md".to_string()), "plugin layout: vault path as key");

    let rep = b.sync(&r);
    assert_eq!(rep.downloaded, vec!["Groceries.md", "Ideas.md"]);
    assert_eq!(b.read("Groceries.md"), a.read("Groceries.md"));

    // Nothing left to do on either side.
    assert_eq!(a.sync(&r), SyncReport::default());
    assert_eq!(b.sync(&r), SyncReport::default());
}

#[test]
fn edits_flow_both_ways() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("N.md", &note("yellow", "1", "one\n"));
    a.sync(&r);
    b.sync(&r);

    b.write("N.md", &note("yellow", "2", "one\ntwo\n"));
    assert_eq!(b.sync(&r).uploaded, vec!["N.md"]);
    assert_eq!(a.sync(&r).downloaded, vec!["N.md"]);
    assert_eq!(a.read("N.md").unwrap(), note("yellow", "2", "one\ntwo\n"));

    a.write("N.md", &note("green", "3", "one\ntwo\n"));
    a.sync(&r);
    b.sync(&r);
    assert_eq!(b.read("N.md").unwrap(), note("green", "3", "one\ntwo\n"));
}

#[test]
fn concurrent_edits_on_different_lines_merge() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("Shop.md", &note("yellow", "1", "- [ ] milk\n- [ ] eggs\n- [ ] bread\n"));
    a.sync(&r);
    b.sync(&r);

    a.write("Shop.md", &note("yellow", "2", "- [x] milk\n- [ ] eggs\n- [ ] bread\n"));
    b.write("Shop.md", &note("pink", "3", "- [ ] milk\n- [ ] eggs\n- [ ] bread\n- [ ] tea\n"));
    a.sync(&r);
    let rep = b.sync(&r);
    assert_eq!(rep.merged, vec!["Shop.md"]);
    a.sync(&r);

    let want = note("pink", "3", "- [x] milk\n- [ ] eggs\n- [ ] bread\n- [ ] tea\n");
    assert_eq!(a.read("Shop.md").unwrap(), want);
    assert_eq!(b.read("Shop.md").unwrap(), want);
}

#[test]
fn ticks_on_two_devices_merge_without_a_copy() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("Shop.md", &note("yellow", "1", "- [ ] milk\n- [ ] eggs\n- [ ] bread\n- [ ] tea\n"));
    a.sync(&r);
    b.sync(&r);

    // Both apps move what they tick to the end.
    a.write("Shop.md", &note("yellow", "2", "- [ ] eggs\n- [ ] bread\n- [ ] tea\n- [x] milk\n"));
    b.write("Shop.md", &note("yellow", "3", "- [ ] milk\n- [ ] eggs\n- [ ] tea\n- [x] bread\n"));
    a.sync(&r);
    let rep = b.sync(&r);
    assert!(rep.conflicts.is_empty(), "{rep:?}");
    a.sync(&r);

    let want = note("yellow", "3", "- [ ] eggs\n- [ ] tea\n- [x] bread\n- [x] milk\n");
    assert_eq!(a.read("Shop.md").unwrap(), want);
    assert_eq!(b.read("Shop.md").unwrap(), want);
}

#[test]
fn a_first_sync_of_the_same_text_makes_no_copy() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("N.md", &note("yellow", "1", "hello\n"));
    b.write("N.md", &note("blue", "2", "hello\n"));
    b.write("Other.md", &note("blue", "2", "from the phone\n"));
    a.write("Other.md", &note("blue", "2", "from the laptop\n"));
    a.sync(&r);
    let rep = b.sync(&r);
    // Different text still keeps both.
    assert_eq!(rep.conflicts.len(), 1, "{rep:?}");
    assert!(rep.conflicts[0].starts_with("Other (conflict "));
    a.sync(&r);
    assert_eq!(a.read("N.md").unwrap(), note("blue", "2", "hello\n"));
    assert_eq!(b.read("N.md").unwrap(), note("blue", "2", "hello\n"));
}

#[test]
fn same_line_conflict_keeps_both_versions() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("N.md", &note("yellow", "1", "hello\n"));
    a.sync(&r);
    b.sync(&r);

    a.write("N.md", &note("yellow", "2", "hello from laptop\n"));
    b.write("N.md", &note("yellow", "3", "hello from phone\n"));
    a.sync(&r);
    let rep = b.sync(&r);
    assert_eq!(rep.conflicts.len(), 1);
    let copy = rep.conflicts[0].clone();
    assert!(copy.starts_with("N (conflict Phone "), "{copy}");
    a.sync(&r);

    for d in [&a, &b] {
        assert_eq!(d.read("N.md").unwrap(), note("yellow", "2", "hello from laptop\n"));
        assert_eq!(d.read(&copy).unwrap(), note("yellow", "3", "hello from phone\n"));
    }
}

#[test]
fn deletes_propagate_to_trash_and_plugin_history() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("Old.md", &note("yellow", "1", "bye\n"));
    a.write("Keep.md", &note("yellow", "1", "stay\n"));
    a.sync(&r);
    b.sync(&r);

    a.delete("Old.md");
    let rep = a.sync(&r);
    assert_eq!(rep.deleted_remote, vec!["Old.md"]);
    assert!(!r.keys().contains(&"Sticky/Old.md".to_string()));
    assert!(metadata(&r, "").deletion_time("Sticky/Old.md").is_some(), "recorded for Remotely Sync");

    let rep = b.sync(&r);
    assert_eq!(rep.trashed_local, vec!["Old.md"]);
    assert_eq!(b.names(), vec!["Keep.md"]);
    assert_eq!(b.trash(), vec!["Old.md"], "recoverable from the app's trash");
}

#[test]
fn edit_beats_delete() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("N.md", &note("yellow", "1", "v1\n"));
    a.sync(&r);
    b.sync(&r);

    // A deletes while B edits.
    a.delete("N.md");
    a.sync(&r);
    b.write("N.md", &note("yellow", "2", "v2\n"));
    let rep = b.sync(&r);
    assert_eq!(rep.uploaded, vec!["N.md"]);
    assert_eq!(a.sync(&r).downloaded, vec!["N.md"]);
    assert_eq!(a.read("N.md").unwrap(), note("yellow", "2", "v2\n"));

    // B deletes while A edits.
    b.delete("N.md");
    a.write("N.md", &note("yellow", "3", "v3\n"));
    a.sync(&r);
    let rep = b.sync(&r);
    assert_eq!(rep.downloaded, vec!["N.md"]);
    assert_eq!(b.read("N.md").unwrap(), note("yellow", "3", "v3\n"));
}

#[test]
fn honours_deletions_recorded_by_the_plugin() {
    let r = MemoryRemote::new();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let mut meta = RemoteMetadata::default();
    meta.record_deletion("Sticky/Stale.md", now); // deleted in Obsidian after the copy below
    meta.record_deletion("Sticky/Recreated.md", now - 7_200_000); // deleted before the copy below
    meta.record_deletion("Notes/Unrelated.md", 1);
    r.put(METADATA_FILE, &meta.serialize(now), now).unwrap();

    let mut d = Device::new("Phone", "");
    d.write("Stale.md", "old copy\n"); // file time ~1h ago
    d.write("Recreated.md", "made again\n");
    let rep = d.sync(&r);
    assert_eq!(rep.trashed_local, vec!["Stale.md"]);
    assert_eq!(rep.uploaded, vec!["Recreated.md"]);

    // Deleting here keeps everything the plugin had recorded.
    d.delete("Recreated.md");
    d.sync(&r);
    let m = metadata(&r, "");
    for k in ["Sticky/Stale.md", "Notes/Unrelated.md", "Sticky/Recreated.md"] {
        assert!(m.deletion_time(k).is_some(), "{k} kept");
    }
    assert!(m.deletion_time("Sticky/Recreated.md").unwrap() > now - 7_200_000);
}

#[test]
fn leaves_the_rest_of_the_vault_alone() {
    let r = MemoryRemote::new();
    r.put("Notes/Diary.md", b"private", 1).unwrap();
    r.put("Sticky/.trash/Old.md", b"trashed elsewhere", 1).unwrap();
    r.put("Sticky/picture.png", b"\x89PNG", 1).unwrap();
    r.put("Sticky/Sub/Deep.md", b"nested", 1).unwrap();
    let mut d = Device::new("Phone", "");
    fs::write(d.dir.join("todo.txt"), "not a note").unwrap();
    fs::write(d.dir.join(".stickies.json"), "{}").unwrap();
    d.write("N.md", "note\n");

    let rep = d.sync(&r);
    assert_eq!(rep.uploaded, vec!["N.md"]);
    // Notes in subfolders of the notes folder belong to projects.
    assert_eq!(rep.downloaded, vec!["Sub/Deep.md"]);
    let keys = r.keys();
    for k in ["Notes/Diary.md", "Sticky/.trash/Old.md", "Sticky/picture.png", "Sticky/Sub/Deep.md"] {
        assert!(keys.contains(&k.to_string()), "{k} untouched");
    }
    assert!(!keys.iter().any(|k| k.ends_with("todo.txt") || k.ends_with(".stickies.json")));
}

#[test]
fn encrypted_remote_round_trip() {
    let pw = "s3cret";
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", pw);
    let mut b = Device::new("Phone", pw);
    a.write("Secret plan.md", &note("charcoal", "1", "top secret\n"));
    a.sync(&r);

    // No plain names or text on the remote.
    for k in r.keys() {
        assert!(!k.contains("Secret") && !k.contains("Sticky"), "{k}");
        assert!(!String::from_utf8_lossy(&r.raw(&k).unwrap()).contains("top secret"));
        crypto::decrypt_name(&k, pw).expect("every key decrypts, as the plugin requires");
    }

    b.sync(&r);
    assert_eq!(b.read("Secret plan.md"), a.read("Secret plan.md"));

    b.delete("Secret plan.md");
    b.sync(&r);
    assert!(metadata(&r, pw).deletion_time("Sticky/Secret plan.md").is_some());
    assert_eq!(a.sync(&r).trashed_local, vec!["Secret plan.md"]);

    let mut wrong = Device::new("Tablet", "nope");
    let err = sync(&FsStore::new(&wrong.dir), &r, &wrong.cfg, &mut wrong.state).unwrap_err();
    assert!(matches!(err, vault_stickies_sync::SyncError::WrongPassword), "{err}");
}

#[test]
fn reads_a_remote_written_by_the_plugin() {
    // Objects exactly as the plugin uploaded them (fixture made by its own code).
    let f: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remotely-sync.json")).unwrap(),
    )
    .unwrap();
    let pw = f["password"].as_str().unwrap();
    let b64 = |s: &serde_json::Value| base64::engine::general_purpose::STANDARD.decode(s.as_str().unwrap()).unwrap();
    let r = MemoryRemote::new();
    // names[0] = "Sticky/" folder marker, names[1] = "Sticky/Groceries.md", names[3] = metadata file
    r.put(f["names"][0]["enc"].as_str().unwrap(), &crypto::encrypt(b"", pw), 1).unwrap();
    r.put(f["names"][1]["enc"].as_str().unwrap(), &b64(&f["files"][1]["enc"]), 2).unwrap();
    r.put(f["names"][3]["enc"].as_str().unwrap(), &b64(&f["metadata"]["enc"]), 3).unwrap();

    let mut d = Device::new("Phone", pw);
    let rep = d.sync(&r);
    assert_eq!(rep.downloaded, vec!["Groceries.md"]);
    assert_eq!(d.read("Groceries.md").unwrap().as_bytes(), b64(&f["files"][1]["plain"]));

    // Editing it updates the plugin's object in place (same encrypted name).
    d.write("Groceries.md", "changed\n");
    d.sync(&r);
    let key = f["names"][1]["enc"].as_str().unwrap();
    assert_eq!(crypto::decrypt(&r.raw(key).unwrap(), pw).unwrap(), b"changed\n");
}

#[test]
fn cheap_change_check() {
    for pw in ["", "pw"] {
        let r = MemoryRemote::new();
        let mut a = Device::new("Laptop", pw);
        let mut b = Device::new("Phone", pw);
        assert!(remote_changed(&r, &a.cfg, &a.state).unwrap(), "never synced");
        a.write("N.md", "1\n");
        a.sync(&r);
        b.sync(&r);
        assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());
        assert!(!remote_changed(&r, &b.cfg, &b.state).unwrap());

        b.write("N.md", "2\n");
        b.sync(&r);
        assert!(remote_changed(&r, &a.cfg, &a.state).unwrap(), "pw={pw:?}");
        assert!(!remote_changed(&r, &b.cfg, &b.state).unwrap());
        a.sync(&r);
        assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());
    }
}

#[test]
fn plain_change_check_sees_plugin_uploads() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    a.write("N.md", "1\n");
    a.sync(&r);
    // Obsidian (not the app) uploads a change: no rev bump.
    r.put("Sticky/N.md", b"from obsidian\n", 5).unwrap();
    assert!(remote_changed(&r, &a.cfg, &a.state).unwrap());
    r.put("Sticky/New.md", b"new\n", 6).unwrap();
    a.sync(&r);
    assert_eq!(a.read("New.md").as_deref(), Some("new\n"));
    assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());
}

#[test]
fn works_without_etags() {
    let r = MemoryRemote::without_etags();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("N.md", "1\n");
    a.sync(&r);
    b.sync(&r);
    b.write("N.md", "22\n");
    b.sync(&r);
    assert_eq!(a.sync(&r).downloaded, vec!["N.md"]);
    assert_eq!(a.read("N.md").as_deref(), Some("22\n"));
    assert_eq!(a.sync(&r), SyncReport::default());
}

#[test]
fn switching_remote_starts_over() {
    let r1 = MemoryRemote::new();
    let r2 = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    a.write("N.md", "1\n");
    a.sync(&r1);
    a.cfg.remote_id = "other".into();
    // With the old state the note would look deleted on r2 and be trashed.
    let rep = a.sync(&r2);
    assert_eq!(rep.uploaded, vec!["N.md"]);
    assert!(rep.trashed_local.is_empty());
}

#[test]
fn same_note_created_on_both_devices() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write("Todo.md", "laptop list\n");
    b.write("Todo.md", "phone list\n");
    a.sync(&r);
    let rep = b.sync(&r);
    assert_eq!(rep.conflicts.len(), 1);
    a.sync(&r);
    assert_eq!(a.names(), b.names());
    assert_eq!(a.names().len(), 2);
    // Identical copies on both sides just link up.
    let mut c = Device::new("Tablet", "");
    c.write("Todo.md", "laptop list\n");
    let rep = c.sync(&r);
    assert!(rep.conflicts.is_empty() && rep.uploaded.is_empty());
}

#[test]
fn state_survives_save_and_load() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "pw");
    a.write("N.md", "1\n");
    a.sync(&r);
    let p = a.dir.parent().unwrap().join("state.json");
    a.state.save(&p).unwrap();
    a.state = SyncState::load(&p).unwrap();
    assert_eq!(a.sync(&r), SyncReport::default());
}

#[test]
fn an_emptied_remote_does_not_trash_everything() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    a.write("A.md", "a\n");
    a.write("B.md", "b\n");
    a.sync(&r);
    for k in r.keys() {
        r.delete(&k).unwrap();
    }
    let err = sync(&FsStore::new(&a.dir), &r, &a.cfg, &mut a.state).unwrap_err();
    assert!(matches!(err, vault_stickies_sync::SyncError::RemoteLooksEmpty(2)), "{err}");
    assert_eq!(a.names(), vec!["A.md", "B.md"]);

    // Deleting every note on another device is still honoured (history and marker remain).
    let mut b = Device::new("Phone", "");
    b.sync(&r); // empty remote, empty folder: fine
    a.state = SyncState::default();
    a.sync(&r); // re-upload
    b.sync(&r);
    b.delete("A.md");
    b.delete("B.md");
    b.sync(&r);
    assert_eq!(a.sync(&r).trashed_local, vec!["A.md", "B.md"]);
}

// ---------------------------------------------------------------- Remotely Save, rclone-base64

fn rclone_device(name: &str) -> Device {
    let mut d = Device::new(name, "rs pw");
    d.cfg = d.cfg.clone().with_method(crypto::METHOD_RCLONE);
    d
}

#[test]
fn rclone_remote_round_trip_in_remotely_saves_layout() {
    let r = MemoryRemote::new();
    let keys = vault_stickies_sync::rclone::RcloneKeys::derive("rs pw");
    let mut a = rclone_device("Laptop");
    let mut b = rclone_device("Phone");
    a.write("Groceries.md", &note("yellow", "2026-12-17 18:02", "milk"));
    a.sync(&r);

    // Every object is named the rclone way, inside the notes folder's encrypted name.
    let folder = keys.encrypt_name("Sticky");
    for k in r.keys() {
        assert!(k.starts_with(&format!("{folder}/")), "{k}");
        let plain = keys.decrypt_name(&k).unwrap();
        assert!(plain == "Sticky/Groceries.md" || plain == "Sticky/.stickies-rev", "{plain}");
    }
    let note_key = keys.encrypt_name("Sticky/Groceries.md");
    assert!(keys.decrypt(&r.raw(&note_key).unwrap()).unwrap().ends_with(b"milk"));

    b.sync(&r);
    assert!(b.read("Groceries.md").unwrap().ends_with("milk"));

    // Deleting leaves no Remotely Sync history file behind.
    b.delete("Groceries.md");
    let rep = b.sync(&r);
    assert_eq!(rep.deleted_remote, vec!["Groceries.md"]);
    assert!(r.keys().iter().all(|k| keys.decrypt_name(k).unwrap() != METADATA_FILE));
    a.sync(&r);
    assert_eq!(a.names(), Vec::<String>::new());
    assert_eq!(a.trash(), vec!["Groceries.md"]);
}

#[test]
fn rclone_reads_and_notices_files_from_remotely_save() {
    let r = MemoryRemote::new();
    let keys = vault_stickies_sync::rclone::RcloneKeys::derive("rs pw");
    // What Remotely Save leaves: folder objects, notes, files elsewhere in the vault.
    r.put(&format!("{}/", keys.encrypt_name("Sticky")), b"", 1).unwrap();
    r.put(&keys.encrypt_name("Sticky/From Obsidian.md"), &keys.encrypt(note("blue", "x", "hi").as_bytes()), 1000).unwrap();
    r.put(&keys.encrypt_name("Daily/2026-12-19.md"), &keys.encrypt(b"journal"), 1000).unwrap();
    let mut a = rclone_device("Laptop");
    a.sync(&r);
    assert_eq!(a.names(), vec!["From Obsidian.md"]);
    assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());

    // An upload by Remotely Save (no change marker) is still noticed.
    r.put(&keys.encrypt_name("Sticky/Another.md"), &keys.encrypt(b"new"), 2000).unwrap();
    assert!(remote_changed(&r, &a.cfg, &a.state).unwrap());
    a.sync(&r);
    assert_eq!(a.read("Another.md").as_deref(), Some("new"));
    // The rest of the vault is untouched.
    assert_eq!(keys.decrypt(&r.raw(&keys.encrypt_name("Daily/2026-12-19.md")).unwrap()).unwrap(), b"journal");

    // The wrong password finds nothing it can read.
    // The wrong password stops before writing anything, even with notes to upload.
    let mut wrong = rclone_device("Tablet");
    wrong.cfg.password = "nope".into();
    wrong.write("Local.md", "mine");
    let before = r.keys();
    let res = sync(&FsStore::new(&wrong.dir), &r, &wrong.cfg, &mut wrong.state);
    assert!(matches!(res, Err(vault_stickies_sync::SyncError::WrongPassword)), "{res:?}");
    assert_eq!(r.keys(), before);
    // An empty bucket is fine: the first device sets it up.
    let empty = MemoryRemote::new();
    let mut first = rclone_device("First");
    first.write("Local.md", "mine");
    first.sync(&empty);
    assert_eq!(keys.decrypt_name(&empty.keys()[0]).unwrap().split('/').next(), Some("Sticky"));
}

// ---------------------------------------------------------------- folders

/// Two devices that both have `notes`, for each kind of remote.
fn pair(password: &str, notes: &[(&str, &str)]) -> (MemoryRemote, Device, Device) {
    let r = MemoryRemote::new();
    let (mut a, mut b) = (Device::new("Laptop", password), Device::new("Phone", password));
    for (n, t) in notes {
        a.write(n, t);
    }
    a.sync(&r);
    b.sync(&r);
    a.sync(&r);
    (r, a, b)
}

fn settled(r: &MemoryRemote, a: &mut Device, b: &mut Device) {
    a.sync(r);
    b.sync(r);
    a.sync(r);
    for d in [a, b] {
        assert!(!remote_changed(r, &d.cfg, &d.state).unwrap());
        assert_eq!(d.sync(r), SyncReport::default());
    }
}

#[test]
fn notes_in_folders_sync_and_same_names_stay_apart() {
    for pw in ["", "s3cret"] {
        let (r, mut a, mut b) = pair(pw, &[("A/Todo.md", "a\n"), ("B/Todo.md", "b\n"), ("Todo.md", "top\n"), ("A/Journal/2026-12-29.md", "day\n")]);
        assert_eq!(b.read("A/Todo.md").as_deref(), Some("a\n"));
        assert_eq!(b.read("B/Todo.md").as_deref(), Some("b\n"));
        assert_eq!(b.read("Todo.md").as_deref(), Some("top\n"));
        assert_eq!(b.read("A/Journal/2026-12-29.md").as_deref(), Some("day\n"));

        b.write("A/Todo.md", "a2\n");
        b.delete("B/Todo.md");
        b.sync(&r);
        assert!(remote_changed(&r, &a.cfg, &a.state).unwrap());
        a.sync(&r);
        assert_eq!(a.read("A/Todo.md").as_deref(), Some("a2\n"));
        assert_eq!(a.read("Todo.md").as_deref(), Some("top\n"));
        // The trash keeps the folder, and the emptied folder goes.
        assert_eq!(a.read(".trash/B/Todo.md").as_deref(), Some("b\n"));
        assert!(!a.dir.join("B").exists());
        settled(&r, &mut a, &mut b);
    }
}

#[test]
fn a_moved_note_moves_on_the_other_device_too() {
    for pw in ["", "s3cret"] {
        let (r, mut a, mut b) = pair(pw, &[("Plan.md", "one\ntwo\n"), ("Keep.md", "k\n")]);
        a.rename("Plan.md", "Work/Plan.md");
        a.sync(&r);
        let rep = b.sync(&r);
        assert_eq!(b.read("Work/Plan.md").as_deref(), Some("one\ntwo\n"));
        assert_eq!(b.names(), vec!["Keep.md", "Work"]);
        assert!(rep.trashed_local.is_empty() && b.trash().is_empty(), "a move is no deletion");
        assert!(rep.changed_local());
        settled(&r, &mut a, &mut b);
    }
}

#[test]
fn a_renamed_folder_takes_its_notes_along() {
    let (r, mut a, mut b) =
        pair("", &[("A/Journal/2026-12-28.md", "x\n"), ("A/Journal/2026-12-29.md", "y\n"), ("B/Journal/2026-12-29.md", "z\n"), ("A/N.md", "n\n")]);
    a.rename("A", "C");
    a.sync(&r);
    b.sync(&r);
    assert_eq!(b.read("C/Journal/2026-12-28.md").as_deref(), Some("x\n"));
    assert_eq!(b.read("C/Journal/2026-12-29.md").as_deref(), Some("y\n"));
    assert_eq!(b.read("B/Journal/2026-12-29.md").as_deref(), Some("z\n"));
    assert_eq!(b.names(), vec!["B", "C"]);
    assert!(b.trash().is_empty());
    settled(&r, &mut a, &mut b);
}

#[test]
fn an_edit_follows_a_note_moved_elsewhere() {
    for pw in ["", "s3cret"] {
        // Edited here, moved there.
        let (r, mut a, mut b) = pair(pw, &[("Plan.md", "one\n")]);
        a.rename("Plan.md", "Work/Plan.md");
        a.sync(&r);
        b.write("Plan.md", "one\nedited\n");
        b.sync(&r);
        settled(&r, &mut a, &mut b);
        for d in [&a, &b] {
            assert_eq!(d.names(), vec!["Work"]);
            assert_eq!(d.read("Work/Plan.md").as_deref(), Some("one\nedited\n"));
        }

        // Moved here, edited there.
        let (r, mut a, mut b) = pair(pw, &[("Plan.md", "one\n")]);
        a.write("Plan.md", "one\nedited\n");
        a.sync(&r);
        b.rename("Plan.md", "Work/Plan.md");
        b.sync(&r);
        settled(&r, &mut a, &mut b);
        for d in [&a, &b] {
            assert_eq!(d.names(), vec!["Work"]);
            assert_eq!(d.read("Work/Plan.md").as_deref(), Some("one\nedited\n"));
        }
    }
}

#[test]
fn a_different_note_with_the_same_name_is_not_a_move() {
    let (r, mut a, mut b) = pair("", &[("A/Todo.md", "old\n")]);
    a.delete("A/Todo.md");
    a.write("B/Todo.md", "unrelated\n");
    a.sync(&r);
    b.sync(&r);
    assert_eq!(b.read("B/Todo.md").as_deref(), Some("unrelated\n"));
    assert_eq!(b.read(".trash/A/Todo.md").as_deref(), Some("old\n"));
    settled(&r, &mut a, &mut b);
}

#[test]
fn a_vaults_own_root_syncs_its_top_level_only() {
    let r = MemoryRemote::new();
    r.put("Top.md", b"top", 1).unwrap();
    r.put("Private/Diary.md", b"private", 1).unwrap();
    let mut d = Device::new("Laptop", "");
    d.cfg = SyncConfig::new("", "", "Laptop", "mem");
    d.write("Mine/Local.md", "stays here\n");
    d.write("N.md", "note\n");
    let rep = d.sync(&r);
    assert_eq!((rep.uploaded, rep.downloaded), (vec!["N.md".to_string()], vec!["Top.md".to_string()]));
    assert!(!r.keys().iter().any(|k| k.contains("Local")));
    assert!(!remote_changed(&r, &d.cfg, &d.state).unwrap());

    // A phone whose folder turns into a vault's root keeps the computer's projects.
    let (r, _a, mut b) = pair("", &[("P/N.md", "n\n"), ("T.md", "t\n")]);
    fs::create_dir_all(b.dir.join(".obsidian")).unwrap();
    assert_eq!(b.sync(&r), SyncReport::default());
    assert!(r.keys().contains(&"Sticky/P/N.md".to_string()));
    assert_eq!(b.read("P/N.md").as_deref(), Some("n\n"));
}

#[test]
fn a_state_from_before_folders_adopts_them_without_copies() {
    // Obsidian had synced the subfolder already; the app now sees it on both sides.
    let (r, mut a, _b) = pair("", &[("N.md", "n\n")]);
    a.write("Old/Deep.md", "deep\n");
    r.put("Sticky/Old/Deep.md", b"deep\n", 1).unwrap();
    let rep = a.sync(&r);
    assert_eq!(rep, SyncReport::default());
    assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());
}

// ---------------------------------------------------------------- images

/// Not UTF-8, like a real photo.
const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0, 1, 2, 0xfe];

impl Device {
    fn write_image(&self, name: &str, data: &[u8]) {
        fs::create_dir_all(self.dir.join("attachments")).unwrap();
        let p = self.dir.join("attachments").join(name);
        fs::write(&p, data).unwrap();
        fs::File::options().write(true).open(&p).unwrap().set_modified(tick()).unwrap();
    }

    fn image(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.dir.join("attachments").join(name)).ok()
    }
}

#[test]
fn photos_travel_with_their_note() {
    for method in ["", "openssl-base64", "rclone-base64"] {
        let password = if method.is_empty() { "" } else { "pw" };
        let r = MemoryRemote::new();
        let mut a = Device::new("Laptop", password);
        let mut b = Device::new("Phone", password);
        a.cfg = a.cfg.clone().with_method(method);
        b.cfg = b.cfg.clone().with_method(method);
        a.write("A trip.md", "![[P.jpg]]\n");
        a.write_image("P.jpg", JPEG);
        a.write_image("notes.txt", b"not an image");
        // The photo goes first, though its name sorts last.
        assert_eq!(a.sync(&r).uploaded, ["attachments/P.jpg", "A trip.md"], "{method}");
        assert_eq!(b.sync(&r).downloaded, ["attachments/P.jpg", "A trip.md"]);
        assert_eq!(b.image("P.jpg").as_deref(), Some(JPEG));
        assert_eq!(b.image("notes.txt"), None);
        assert_eq!(a.sync(&r), SyncReport::default());
        assert_eq!(b.sync(&r), SyncReport::default());
        assert!(!remote_changed(&r, &b.cfg, &b.state).unwrap());

        // Deleted on one device: in the other's trash, under its own name.
        fs::remove_file(b.dir.join("attachments/P.jpg")).unwrap();
        assert_eq!(b.sync(&r).deleted_remote, ["attachments/P.jpg"]);
        let rep = a.sync(&r);
        assert_eq!(rep.trashed_local, ["attachments/P.jpg"]);
        assert!(rep.trashed_notes().is_empty());
        assert_eq!(fs::read(a.dir.join(".trash/attachments/P.jpg")).unwrap(), JPEG);
    }
}

#[test]
fn an_image_changed_on_both_sides_is_not_merged() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write_image("D.svg", b"<svg>\n1\n2\n3\n</svg>\n");
    a.sync(&r);
    b.sync(&r);
    assert!(a.state.files["attachments/D.svg"].base.is_none());
    // As text these two edits would merge.
    a.write_image("D.svg", b"<svg>\nA\n2\n3\n</svg>\n");
    b.write_image("D.svg", b"<svg>\n1\n2\nB\n</svg>\n");
    a.sync(&r);
    let rep = b.sync(&r);
    assert_eq!(rep.conflicts.len(), 1);
    let copy = &rep.conflicts[0];
    assert!(copy.starts_with("attachments/D (conflict Phone ") && copy.ends_with(".svg"), "{copy}");
    assert_eq!(b.image("D.svg").unwrap(), a.image("D.svg").unwrap());
    assert_eq!(fs::read(b.dir.join(copy)).unwrap(), b"<svg>\n1\n2\nB\n</svg>\n");
}

#[test]
fn an_image_that_grew_too_large_is_left_alone() {
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    let mut b = Device::new("Phone", "");
    a.write_image("P.jpg", JPEG);
    a.sync(&r);
    b.sync(&r);
    a.write_image("P.jpg", &vec![7; (vault_stickies_sync::local::MAX_ATTACHMENT + 1) as usize]);
    a.write_image("Big.jpg", &vec![7; (vault_stickies_sync::local::MAX_ATTACHMENT + 1) as usize]);
    assert_eq!(a.sync(&r), SyncReport::default());
    assert_eq!(r.keys().iter().filter(|k| k.contains("attachments")).count(), 1);
    assert_eq!(b.sync(&r), SyncReport::default());
    assert_eq!(b.image("P.jpg").as_deref(), Some(JPEG));
}

#[test]
fn a_store_without_images_leaves_them_alone() {
    /// Like an app version from before images synced.
    struct Old(FsStore);
    impl LocalStore for Old {
        fn list(&self) -> vault_stickies_sync::Result<Vec<LocalEntry>> {
            Ok(self.0.list()?.into_iter().filter(|e| !e.name.contains('/')).collect())
        }
        fn read(&self, n: &str) -> vault_stickies_sync::Result<Vec<u8>> { self.0.read(n) }
        fn write(&self, n: &str, d: &[u8]) -> vault_stickies_sync::Result<LocalEntry> { self.0.write(n, d) }
        fn trash(&self, n: &str) -> vault_stickies_sync::Result<()> { self.0.trash(n) }
        fn exists(&self, n: &str) -> bool { self.0.exists(n) }
        fn stat(&self, n: &str) -> Option<LocalEntry> { self.0.stat(n) }
    }
    let r = MemoryRemote::new();
    let mut a = Device::new("Laptop", "");
    a.write_image("P.jpg", JPEG);
    a.write("N.md", "![[P.jpg]]\n");
    a.sync(&r);
    assert_eq!(sync(&Old(FsStore::new(&a.dir)), &r, &a.cfg, &mut a.state).unwrap(), SyncReport::default());
    assert!(!remote_changed(&r, &a.cfg, &a.state).unwrap());
    assert_eq!(a.sync(&r), SyncReport::default());
    assert_eq!(a.image("P.jpg").as_deref(), Some(JPEG));
}
