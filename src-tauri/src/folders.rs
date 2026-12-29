//! Project folders and journals.
//!
//! A project is a subfolder of the notes folder; a note's id is its path
//! inside the notes folder (`Project A/Plan.md`). A journal is a folder named
//! `Journal`, in a project or at the top, with one note per day
//! (`Project A/Journal/2026-12-29.md`). The board shows it as one card, whose
//! id is the folder with a slash at the end (`Project A/Journal/`).

use std::fs;
use std::path::Path;

use serde::Serialize;
use vault_stickies_sync::local::{is_vault_root, split_name, MAX_DEPTH};

use crate::{safe_name, unique_name};

pub const JOURNAL: &str = "Journal";
/// Where the apps keep images; never a project.
const ATTACHMENTS: &str = "attachments";

pub fn folder_of(id: &str) -> &str {
    split_name(id.trim_end_matches('/')).0
}

pub fn file_of(id: &str) -> &str {
    split_name(id).1
}

/// `folder/name`, or just `name` at the top.
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") }
}

pub fn is_journal_folder(path: &str) -> bool {
    split_name(path).1.eq_ignore_ascii_case(JOURNAL)
}

fn is_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// For a journal's page: the journal's id and the page's date.
pub fn page_of(id: &str) -> Option<(String, &str)> {
    let (folder, file) = split_name(id);
    let date = file.strip_suffix(".md").filter(|d| is_date(d))?;
    is_journal_folder(folder).then(|| (format!("{folder}/"), date))
}

/// The dates a journal has pages for, oldest first.
pub fn journal_dates(dir: &Path, journal: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir.join(journal))
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".md").filter(|d| is_date(d)).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The page that stands for the journal: its latest one, with its color and pin.
pub fn latest_page(dir: &Path, journal: &str) -> Option<String> {
    journal_dates(dir, journal).last().map(|d| format!("{journal}{d}.md"))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Folder {
    pub path: String,
    pub journal: bool,
}

/// Every folder in the notes folder, empty ones too, by name. None when the
/// notes folder is a vault's own root: its folders are the rest of the vault.
pub fn list(dir: &Path) -> Vec<Folder> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<Folder>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !e.path().is_dir() || (prefix.is_empty() && name.eq_ignore_ascii_case(ATTACHMENTS)) {
                continue;
            }
            let path = format!("{prefix}{name}");
            if path.split('/').count() >= MAX_DEPTH {
                continue;
            }
            walk(&e.path(), &format!("{path}/"), out);
            out.push(Folder { journal: is_journal_folder(&path), path });
        }
    }
    let mut out = Vec::new();
    if !is_vault_root(dir) {
        walk(dir, "", &mut out);
    }
    out.sort_by_cached_key(|f| f.path.to_lowercase());
    out
}

/// `name` as a new folder in `parent`: checked, but not made yet.
fn new_path(dir: &Path, parent: &str, name: &str) -> Result<String, String> {
    if is_vault_root(dir) {
        return Err("Projects need a notes folder inside the vault, such as “Sticky”, not the whole vault.".into());
    }
    let name = safe_name(name);
    if name.is_empty() {
        return Err("Type a name for the project.".into());
    }
    if name.eq_ignore_ascii_case(JOURNAL) || (parent.is_empty() && name.eq_ignore_ascii_case(ATTACHMENTS)) {
        return Err(format!("“{name}” is a name the app uses itself. Choose another one."));
    }
    Ok(join(parent, &name))
}

/// True when `path` is taken, however it is capitalized.
fn taken(dir: &Path, path: &str) -> bool {
    list(dir).iter().any(|f| f.path.to_lowercase() == path.to_lowercase()) || dir.join(path).exists()
}

pub fn create(dir: &Path, name: &str) -> Result<String, String> {
    let path = new_path(dir, "", name)?;
    if taken(dir, &path) {
        return Err(format!("There is already a project “{path}”."));
    }
    fs::create_dir_all(dir.join(&path)).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn rename(dir: &Path, path: &str, name: &str) -> Result<String, String> {
    check(dir, path)?;
    let to = new_path(dir, folder_of(path), name)?;
    if to == path {
        return Ok(to);
    }
    if to.to_lowercase() != path.to_lowercase() && taken(dir, &to) {
        return Err(format!("There is already a project “{to}”."));
    }
    fs::rename(dir.join(path), dir.join(&to)).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Makes the project's journal, or finds the one it has. Returns its id.
pub fn create_journal(dir: &Path, folder: &str) -> Result<String, String> {
    if is_vault_root(dir) {
        return Err("A journal needs a notes folder inside the vault, such as “Sticky”, not the whole vault.".into());
    }
    if !folder.is_empty() {
        check(dir, folder)?;
    }
    if let Some(f) = list(dir).into_iter().find(|f| f.journal && folder_of(&f.path) == folder) {
        return Ok(f.path + "/");
    }
    let path = join(folder, JOURNAL);
    fs::create_dir_all(dir.join(&path)).map_err(|e| e.to_string())?;
    Ok(path + "/")
}

/// `path` must be one of the folders the app shows.
pub fn check(dir: &Path, path: &str) -> Result<(), String> {
    if list(dir).iter().any(|f| f.path == path) { Ok(()) } else { Err(format!("There is no project “{path}”.")) }
}

/// Moves a note into `folder` (empty: the top) and returns its new id.
pub fn move_note(dir: &Path, id: &str, folder: &str) -> Result<String, String> {
    if folder_of(id) == folder {
        return Ok(id.to_string());
    }
    if !folder.is_empty() {
        check(dir, folder)?;
    }
    let to_dir = dir.join(folder);
    let file = file_of(id);
    let to = join(folder, &unique_name(&to_dir, file.strip_suffix(".md").unwrap_or(file)));
    fs::rename(dir.join(id), dir.join(&to)).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Removes `path` and the folders in it that are empty; true when it is gone.
pub fn remove_empty(dir: &Path, path: &str) -> bool {
    if let Ok(rd) = fs::read_dir(dir.join(path)) {
        for e in rd.flatten().filter(|e| e.path().is_dir()) {
            remove_empty(dir, &join(path, &e.file_name().to_string_lossy()));
        }
    }
    fs::remove_dir(dir.join(path)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_pages_are_dates_in_a_journal_folder() {
        assert_eq!(page_of("P/Journal/2026-12-29.md"), Some(("P/Journal/".into(), "2026-12-29")));
        assert_eq!(page_of("Journal/2026-12-29.md"), Some(("Journal/".into(), "2026-12-29")));
        for id in ["2026-12-29.md", "P/2026-12-29.md", "Journal/2026-13-29.md", "Journal/2026-12-29 2.md", "Journal/Ideas.md"] {
            assert_eq!(page_of(id), None, "{id}");
        }
        assert_eq!(folder_of("P/Journal/"), "P");
        assert_eq!(folder_of("N.md"), "");
    }

    #[test]
    fn folders_can_be_made_renamed_and_filled() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for d in [".trash/Old", "Attachments", "b/Sub"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        assert_eq!(create(dir, " Work: 1 ").unwrap(), "Work 1");
        assert!(create(dir, "work 1").is_err(), "same name in other capitals");
        assert!(create(dir, "../up").is_ok_and(|p| p == "up"));
        for bad in ["", "...", "journal", "attachments"] {
            assert!(create(dir, bad).is_err(), "{bad}");
        }
        let j = create_journal(dir, "Work 1").unwrap();
        assert_eq!(j, "Work 1/Journal/");
        assert_eq!(create_journal(dir, "Work 1").unwrap(), j);
        let names: Vec<_> = list(dir).into_iter().map(|f| (f.path, f.journal)).collect();
        let want = [("b", false), ("b/Sub", false), ("up", false), ("Work 1", false), ("Work 1/Journal", true)];
        assert_eq!(names, want.map(|(p, j)| (p.to_string(), j)));

        fs::write(dir.join("N.md"), "top").unwrap();
        fs::write(dir.join("b/N.md"), "b").unwrap();
        assert_eq!(move_note(dir, "N.md", "b").unwrap(), "b/N 2.md");
        assert_eq!(move_note(dir, "b/N 2.md", "").unwrap(), "N 2.md");
        assert!(move_note(dir, "N 2.md", "nowhere").is_err());
        assert!(move_note(dir, "N 2.md", "../x").is_err());
        assert_eq!(rename(dir, "b/Sub", "Deep").unwrap(), "b/Deep");
        assert_eq!(rename(dir, "b", "B").unwrap(), "B");
        assert!(rename(dir, "B", "up").is_err());
        assert!(!remove_empty(dir, "B"), "it still has a note");
        assert!(!dir.join("B/Deep").exists());
        assert!(remove_empty(dir, "up"));
    }

    #[test]
    fn a_whole_vault_has_no_projects() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".obsidian")).unwrap();
        fs::create_dir_all(tmp.path().join("Private")).unwrap();
        assert!(list(tmp.path()).is_empty());
        assert!(create(tmp.path(), "X").is_err());
        assert!(create_journal(tmp.path(), "").is_err());
    }

    #[test]
    fn the_latest_page_stands_for_the_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let j = create_journal(tmp.path(), "").unwrap();
        assert_eq!(latest_page(tmp.path(), &j), None);
        for f in ["2026-12-29.md", "2026-12-03.md", "Ideas.md"] {
            fs::write(tmp.path().join(&j).join(f), "x").unwrap();
        }
        assert_eq!(journal_dates(tmp.path(), &j), ["2026-12-03", "2026-12-29"]);
        assert_eq!(latest_page(tmp.path(), &j).unwrap(), "Journal/2026-12-29.md");
    }
}
