//! Photos and drawings in notes. Each is a file in the notes folder's
//! `attachments/` folder, named by a line in the note such as
//! `![[Photo 2026-12-29 121530 a1b2.jpg]]`, which Obsidian shows too. The name
//! alone is enough, so a note can move between folders. A file is never
//! changed after it is written: an edited drawing gets a new name.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use regex::Regex;
use tauri::http::{header, Request, Response};
use tauri_plugin_opener::OpenerExt;
use vault_stickies_sync::local::{is_image_name, ATTACHMENTS, MAX_ATTACHMENT};
use vault_stickies_sync::{FsStore, LocalStore};

use crate::AppState;

/// The web pages load images from `stickyimg://localhost/<file name>`.
pub const SCHEME: &str = "stickyimg";

static EMBED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[\[([^\]|#]+)[^\]]*\]\]|!\[[^\]]*\]\((?:<([^>]+)>|([^)\s]+))[^)]*\)").unwrap());
/// The names the apps give. Only these files are ever cleaned up: others were
/// put there by the user and may be used elsewhere in the vault.
static OURS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(Photo|Drawing) \d{4}-\d\d-\d\d \d{6} [0-9a-f]{4}\.\w+$").unwrap());

/// The file names of the images a note shows.
pub fn embeds(body: &str) -> BTreeSet<String> {
    EMBED
        .captures_iter(body)
        .filter_map(|c| {
            let path = match c.get(1) {
                Some(m) => m.as_str().to_string(),
                None => {
                    let url = c.get(2).or(c.get(3))?.as_str();
                    if url.contains("://") {
                        return None;
                    }
                    percent_encoding::percent_decode_str(url).decode_utf8_lossy().into_owned()
                }
            };
            let file = path.trim().rsplit('/').next()?.to_string();
            is_image_name(&file).then_some(file)
        })
        .collect()
}

/// A line without the images in it.
pub fn without_embeds(line: &str) -> String {
    EMBED.replace_all(line, "").into_owned()
}

fn trashed(dir: &Path) -> PathBuf {
    dir.join(".trash").join(ATTACHMENTS)
}

/// Where an image is: in the attachments folder, next to the notes (where
/// Obsidian may put it), or in the trash.
fn find(dir: &Path, file: &str) -> Option<PathBuf> {
    if !is_image_name(file) {
        return None;
    }
    [dir.join(ATTACHMENTS), dir.to_path_buf(), trashed(dir)].iter().map(|d| d.join(file)).find(|p| p.is_file())
}

fn mime(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "heic" => "image/heic",
        _ => "image/jpeg",
    }
}

/// Answers the pages' requests for an image.
pub fn serve(dir: &Path, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let file = percent_encoding::percent_decode_str(req.uri().path().trim_start_matches('/')).decode_utf8_lossy().into_owned();
    let found = find(dir, &file).and_then(|p| fs::read(p).ok());
    let (status, body) = match found {
        Some(b) => (200, b),
        None => (404, Vec::new()),
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime(&file))
        // An image that is missing now may arrive with the next sync.
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body)
        .unwrap_or_default()
}

/// `Photo 2026-12-29 121530 a1b2.jpg`: unique across devices, so Obsidian finds
/// it by name alone.
fn new_name(kind: &str, ext: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    // A randomly seeded hasher: enough to tell apart images added in the same second.
    let r = std::collections::hash_map::RandomState::new().build_hasher().finish() as u16;
    format!("{kind} {} {r:04x}.{ext}", chrono::Local::now().format("%Y-%m-%d %H%M%S"))
}

pub fn add(dir: &Path, kind: &str, ext: &str, data: &[u8]) -> Result<String, String> {
    let kind = if kind == "Drawing" { "Drawing" } else { "Photo" };
    if !["jpg", "png", "gif", "svg"].contains(&ext) {
        return Err("That kind of image can't be added.".into());
    }
    if data.is_empty() || data.len() as u64 > MAX_ATTACHMENT {
        return Err("That image is too large (25 MB at most).".into());
    }
    let name = new_name(kind, ext);
    FsStore::new(dir).write(&format!("{ATTACHMENTS}/{name}"), data).map_err(|e| e.to_string())?;
    Ok(name)
}

/// The images named by any note, in folders and the trash too. `None` when a
/// note couldn't be read: then nothing is known to be unused.
fn in_use(dir: &Path) -> Option<BTreeSet<String>> {
    fn walk(dir: &Path, depth: usize, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let p = e?.path();
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if p.is_dir() {
                if depth < 9 && (!name.starts_with('.') || name == ".trash") {
                    walk(&p, depth + 1, out)?;
                }
            } else if name.ends_with(".md") {
                out.extend(embeds(&String::from_utf8_lossy(&fs::read(&p)?)));
            }
        }
        Ok(())
    }
    let mut out = BTreeSet::new();
    walk(dir, 0, &mut out).ok()?;
    Some(out)
}

/// Moves those of `files` that no note shows any more to the trash. Call it
/// after the note that showed them was changed or removed.
pub fn drop_unused(dir: &Path, files: &BTreeSet<String>) {
    let ours: Vec<&String> = files.iter().filter(|f| OURS.is_match(f)).collect();
    if ours.is_empty() {
        return;
    }
    let Some(used) = in_use(dir) else { return };
    for f in ours.into_iter().filter(|f| !used.contains(*f)) {
        let _ = FsStore::new(dir).trash(&format!("{ATTACHMENTS}/{f}"));
    }
}

/// Takes images a note shows back out of the trash.
pub fn bring_back(dir: &Path, files: &BTreeSet<String>) {
    for f in files {
        let (from, to) = (trashed(dir).join(f), dir.join(ATTACHMENTS).join(f));
        if !from.is_file() || to.exists() || fs::create_dir_all(dir.join(ATTACHMENTS)).is_err() {
            continue;
        }
        if fs::rename(&from, &to).is_ok() {
            touch(&to);
        }
    }
}

/// Gives a restored file the current time, so the sync doesn't take it for a
/// copy from before it was deleted and delete it again.
pub fn touch(path: &Path) {
    if let Ok(f) = fs::File::options().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Deletes images that have been in the trash for `days`, for good.
pub fn purge(dir: &Path, days: u64) {
    let Ok(rd) = fs::read_dir(trashed(dir)) else { return };
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_secs(days * 86_400));
        if old {
            let _ = trash::delete(e.path());
        }
    }
}

// ---------------------------------------------------------------- commands

/// Saves the image in the request's body; returns its new file name.
#[tauri::command(async)]
pub fn add_image(st: tauri::State<AppState>, request: tauri::ipc::Request) -> Result<String, String> {
    let text = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    // Where the web view can't send bytes, they arrive as a list of numbers.
    let from_json;
    let data: &[u8] = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b,
        tauri::ipc::InvokeBody::Json(v) => {
            from_json = serde_json::from_value::<Vec<u8>>(v.clone()).map_err(|e| e.to_string())?;
            &from_json
        }
    };
    add(&st.folder(), &text("x-kind"), &text("x-ext"), data)
}

/// The picture on the clipboard as a PNG file, or nothing. The web view on
/// Linux leaves pictures out of paste events.
#[tauri::command(async)]
pub fn clipboard_image(app: tauri::AppHandle) -> tauri::ipc::Response {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let ask = move || {
            gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).request_image(move |_, image| {
                let _ = tx.send(image.and_then(|i| i.save_to_bufferv("png", &[]).ok()));
            });
        };
        if app.run_on_main_thread(ask).is_ok() {
            if let Ok(Some(png)) = rx.recv_timeout(std::time::Duration::from_secs(5)) {
                return tauri::ipc::Response::new(png);
            }
        }
    }
    let _ = app;
    tauri::ipc::Response::new(Vec::new())
}

/// A drawing's SVG, to edit it again. `None` for one the apps didn't draw.
#[tauri::command(async)]
pub fn read_drawing(st: tauri::State<AppState>, name: String) -> Option<String> {
    let text = fs::read_to_string(find(&st.folder(), &name)?).ok()?;
    (name.to_ascii_lowercase().ends_with(".svg") && text.contains("data-app=\"vault-stickies\"")).then_some(text)
}

/// Opens an image in the system's own viewer.
#[tauri::command(async)]
pub fn open_image(app: tauri::AppHandle, st: tauri::State<AppState>, name: String) -> Result<(), String> {
    let path = find(&st.folder(), &name).ok_or("That image isn't on this computer yet.")?;
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(|_| "No app on this computer opened that image.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_the_images_in_a_note() {
        let body = "![[A b.jpg]]\ntext ![[x/C.png|300]] [[Note]] ![[Other note]]\n![d](attachments/D%20e.svg) ![f](<attachments/F g.png>)\n![w](https://x.org/w.png)";
        assert_eq!(embeds(body), set(&["A b.jpg", "C.png", "D e.svg", "F g.png"]));
        assert_eq!(without_embeds("![[A b.jpg]] hi"), " hi");
    }

    #[test]
    fn serves_only_images() {
        let tmp = tempfile::tempdir().unwrap();
        let name = add(tmp.path(), "Photo", "png", b"png").unwrap();
        assert!(OURS.is_match(&name), "{name}");
        fs::write(tmp.path().join("Secret.md"), "s").unwrap();
        let get = |p: &str| {
            let uri = format!("stickyimg://localhost/{}", p.replace(' ', "%20"));
            let r = serve(tmp.path(), &Request::builder().uri(uri).body(vec![]).unwrap());
            (r.status().as_u16(), r.into_body())
        };
        assert_eq!(get(&name), (200, b"png".to_vec()));
        assert_eq!(get("Secret.md").0, 404);
        assert_eq!(get("..%2Fattachments%2Fx.png").0, 404);
        assert!(add(tmp.path(), "Photo", "exe", b"x").is_err());
    }

    #[test]
    fn unused_images_go_to_the_trash_and_come_back() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (a, b) = (add(dir, "Photo", "jpg", b"a").unwrap(), add(dir, "Drawing", "svg", b"b").unwrap());
        fs::write(dir.join(ATTACHMENTS).join("mine.jpg"), "m").unwrap();
        fs::create_dir_all(dir.join(".trash/Project")).unwrap();
        fs::write(dir.join(".trash/Project/N.md"), format!("![[{b}]]")).unwrap();
        // One is still in a trashed note, and the user's own file isn't ours to remove.
        drop_unused(dir, &set(&[&a, &b, "mine.jpg"]));
        assert!(!dir.join(ATTACHMENTS).join(&a).exists() && trashed(dir).join(&a).exists());
        assert!(dir.join(ATTACHMENTS).join(&b).exists() && dir.join(ATTACHMENTS).join("mine.jpg").exists());
        assert!(find(dir, &a).is_some(), "still shown from the trash");
        bring_back(dir, &set(&[&a]));
        assert!(dir.join(ATTACHMENTS).join(&a).exists());
        purge(dir, 30);
    }
}
