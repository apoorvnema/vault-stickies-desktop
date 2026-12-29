//! Reminders on the desktop: watches the notes for reminders that are due and
//! shows them in one small window, on top in a corner, until they are answered
//! here or on another device. How reminders are written in the notes, and how
//! edits to them merge, is in the sync engine (`vault_stickies_sync::remind`).

use std::{
    collections::HashSet,
    fs,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use vault_stickies_sync::remind::{change_item, format_time, items, parse_time, NaiveDateTime, KEY};

use crate::{all_notes, compose, fm_remove, fm_set, parse, AppState, Note};

pub const WINDOW: &str = "reminders";
const WIDTH: f64 = 340.0;
/// A reminder nobody answered is shown when the app starts, but not one this old.
const MISSED_DAYS: i64 = 7;
/// At the start, how long to wait for a first sync, which may say that a
/// reminder was already stopped on another device.
const FIRST_SYNC: Duration = Duration::from_secs(20);

/// One reminder in the notes.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Reminder {
    key: String,
    /// The note's file.
    id: String,
    title: String,
    color: String,
    /// The checklist item it is on; `None` for the whole note.
    item: Option<String>,
    /// `2026-12-30 18:00`
    at: String,
    #[serde(skip)]
    time: NaiveDateTime,
    #[serde(skip)]
    done: bool,
}

#[derive(Default)]
struct Inner {
    /// The notes changed since they were last read.
    dirty: bool,
    due: Vec<Reminder>,
    /// Closed without an answer, or ticked when they were due: quiet until the app restarts.
    quiet: HashSet<String>,
}

#[derive(Default)]
pub struct Reminders {
    inner: Mutex<Inner>,
    wake: Condvar,
}

impl Reminders {
    /// Notes may have changed: look at their reminders again.
    pub fn notes_changed(&self) {
        self.inner.lock().unwrap().dirty = true;
        self.wake.notify_all();
    }

    /// The alert window was closed by the system, not through one of its buttons.
    pub fn closed(&self) {
        let mut s = self.inner.lock().unwrap();
        let keys: Vec<String> = s.due.drain(..).map(|r| r.key).collect();
        s.quiet.extend(keys);
    }
}

fn collect(notes: &[Note]) -> Vec<Reminder> {
    let mut out = Vec::new();
    for n in notes {
        let mut add = |item: Option<String>, time: NaiveDateTime, done: bool| {
            let at = format_time(time);
            let key = format!("{}\n{}\n{at}", n.id, item.as_deref().unwrap_or_default());
            out.push(Reminder { key, id: n.id.clone(), title: n.title.clone(), color: n.color.clone(), item, at, time, done });
        };
        if let Some(t) = n.reminder.as_deref().and_then(parse_time) {
            add(None, t, false);
        }
        for i in items(&n.body) {
            add(Some(i.text), i.at, i.done);
        }
    }
    out.sort_by_key(|r| r.time);
    out
}

/// The reminders to show at `now`. One whose item was already ticked when it
/// came due counts as answered, also if the item is unticked later.
fn due(all: &[Reminder], now: NaiveDateTime, quiet: &mut HashSet<String>) -> Vec<Reminder> {
    let past: Vec<&Reminder> = all.iter().filter(|r| r.time <= now && r.time > now - chrono::Duration::days(MISSED_DAYS)).collect();
    quiet.extend(past.iter().filter(|r| r.done).map(|r| r.key.clone()));
    past.into_iter().filter(|r| !quiet.contains(&r.key)).cloned().collect()
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("reminders".into())
        .spawn(move || {
            let started = (Instant::now(), chrono::Utc::now().timestamp_millis());
            let st = app.state::<AppState>();
            let mut all = collect(&all_notes(&st.folder(), &[]));
            loop {
                let first_sync_done = started.0.elapsed() > FIRST_SYNC || !st.cloud_enabled() || {
                    let status = st.cloud.lock().unwrap().as_ref().map(|c| c.status()).unwrap_or_default();
                    status.last_ok.max(status.last_error).is_some_and(|t| t >= started.1)
                };
                let now = chrono::Local::now().naive_local();
                if first_sync_done {
                    let mut s = st.reminders.inner.lock().unwrap();
                    let next = due(&all, now, &mut s.quiet);
                    if next != s.due {
                        let new = next.iter().any(|r| !s.due.iter().any(|o| o.key == r.key));
                        s.due = next.clone();
                        drop(s);
                        show(&app, &next, new);
                    }
                }
                // Until the next one is due, but never long: the computer may
                // sleep, or its clock may be set.
                let next = all.iter().map(|r| r.time).filter(|t| *t > now).min();
                let wait = next.and_then(|t| (t - now).to_std().ok()).unwrap_or(Duration::MAX);
                let wait = wait.min(Duration::from_secs(if first_sync_done { 20 } else { 1 })) + Duration::from_millis(20);
                let dirty = {
                    let s = st.reminders.inner.lock().unwrap();
                    let (s, _) = st.reminders.wake.wait_timeout_while(s, wait, |s| !s.dirty).unwrap();
                    s.dirty
                };
                if dirty {
                    // Obsidian empties a file before it fills it again: let writes settle.
                    std::thread::sleep(Duration::from_millis(300));
                    st.reminders.inner.lock().unwrap().dirty = false;
                    all = collect(&all_notes(&st.folder(), &[]));
                }
            }
        })
        .expect("start reminders thread");
}

fn show(app: &AppHandle, due: &[Reminder], new: bool) {
    let open = app.get_webview_window(WINDOW);
    if due.is_empty() {
        if let Some(w) = open {
            let _ = w.destroy();
        }
        return;
    }
    if open.is_some() {
        let _ = app.emit_to(WINDOW, "reminders-due", ());
    } else {
        // It must not take the keyboard from what the user is typing in. The
        // page asks for its size and place once it knows its height.
        let theme = app.state::<AppState>().settings.lock().unwrap().theme();
        let built = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("reminders.html".into()))
            .title("Reminders")
            .theme(theme)
            .decorations(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            .resizable(cfg!(target_os = "linux")) // GTK doesn't let us size a fixed window either
            .focused(false)
            .visible(false)
            .shadow(true)
            .inner_size(WIDTH, 130.0)
            .build();
        match built {
            Ok(_w) => {
                #[cfg(target_os = "macos")]
                crate::mac_panel::apply(&_w, true);
            }
            Err(e) => eprintln!("Couldn't show reminders: {e}"),
        }
    }
    if new {
        chime(app);
    }
}

/// One short system sound.
fn chime(_app: &AppHandle) {
    #[cfg(windows)]
    {
        use windows::Win32::{System::Diagnostics::Debug::MessageBeep, UI::WindowsAndMessaging::MB_ICONASTERISK};
        // SAFETY: a plain call without pointers.
        let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
    }
    #[cfg(target_os = "macos")]
    run_quietly("afplay", &["/System/Library/Sounds/Glass.aiff"]);
    #[cfg(target_os = "linux")]
    if !run_quietly("canberra-gtk-play", &["-i", "message-new-instant"]) {
        let _ = _app.run_on_main_thread(|| {
            if let Some(d) = gtk::gdk::Display::default() {
                d.beep();
            }
        });
    }
}

/// Starts a program without waiting for it; false when it isn't there.
#[cfg(unix)]
fn run_quietly(program: &str, args: &[&str]) -> bool {
    use std::process::{Command, Stdio};
    match Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------- commands

#[tauri::command]
pub fn due_reminders(st: tauri::State<AppState>) -> Vec<Reminder> {
    st.reminders.inner.lock().unwrap().due.clone()
}

/// Sizes the alert window to its content, in the corner where the system
/// shows notifications, and shows it.
#[tauri::command]
pub fn fit_reminders(window: WebviewWindow, height: f64) -> Result<(), String> {
    let err = |e: tauri::Error| e.to_string();
    let size = LogicalSize::new(WIDTH, height.clamp(60.0, 480.0));
    window.set_size(size).map_err(err)?;
    if let Some(m) = window.primary_monitor().map_err(err)? {
        let (scale, area) = (m.scale_factor(), m.work_area());
        let (size, gap) = (size.to_physical::<i32>(scale), (12.0 * scale) as i32);
        let x = area.position.x + area.size.width as i32 - size.width - gap;
        // Top right on a Mac and most Linux desktops, bottom right on Windows.
        let y = if cfg!(windows) { area.position.y + area.size.height as i32 - size.height - gap } else { area.position.y + gap };
        window.set_position(PhysicalPosition::new(x, y)).map_err(err)?;
    }
    if !window.is_visible().unwrap_or(false) {
        window.show().map_err(err)?;
    }
    Ok(())
}

/// Answers a reminder that is showing: stops it or, with `at`, lets it ring
/// again then. `done` also ticks its item. The note is changed, so other
/// devices stop too once they sync.
#[tauri::command(async)]
pub fn answer_reminder(st: tauri::State<AppState>, key: String, done: bool, at: Option<String>) -> Result<(), String> {
    let at = at.map(|a| parse_time(&a).ok_or("That isn't a time.")).transpose()?;
    let Some(r) = st.reminders.inner.lock().unwrap().due.iter().find(|r| r.key == key).cloned() else { return Ok(()) };
    change(&st, &r, at, done)?;
    st.reminders.notes_changed();
    Ok(())
}

fn change(st: &AppState, r: &Reminder, to: Option<NaiveDateTime>, done: bool) -> Result<(), String> {
    let path = st.folder().join(&r.id);
    let mut p = parse(&fs::read_to_string(&path).map_err(|e| e.to_string())?);
    match &r.item {
        Some(item) => match change_item(&p.body, item, Some(r.time), to, done) {
            Some(body) => p.body = body,
            None => return Ok(()), // answered or edited elsewhere just now
        },
        None => set_note_reminder(&mut p.fm, to),
    }
    fs::write(&path, compose(&p)).map_err(|e| e.to_string())
}

fn set_note_reminder(fm: &mut Vec<String>, at: Option<NaiveDateTime>) {
    match at {
        Some(at) => fm_set(fm, KEY, &format_time(at)),
        None => fm_remove(fm, KEY),
    }
}

/// Sets or (without `at`) removes the reminder of a whole note.
#[tauri::command(async)]
pub fn set_reminder(app: AppHandle, window: WebviewWindow, st: tauri::State<AppState>, id: String, at: Option<String>) -> Result<(), String> {
    let at = at.map(|a| parse_time(&a).ok_or("That isn't a time.")).transpose()?;
    // The note's project may have been renamed since the sticky read it.
    let path = st.folder().join(st.current_id(window.label(), id));
    let mut p = parse(&fs::read_to_string(&path).map_err(|e| e.to_string())?);
    set_note_reminder(&mut p.fm, at);
    fs::write(&path, compose(&p)).map_err(|e| e.to_string())?;
    let _ = app.emit("notes-changed", ());
    st.reminders.notes_changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, reminder: Option<&str>, body: &str) -> Note {
        Note {
            id: id.into(),
            folder: String::new(),
            pages: None,
            title: id.into(),
            body: body.into(),
            color: "yellow".into(),
            updated: String::new(),
            modified: 0,
            open: false,
            pinned: false,
            key: 0,
            reminder: reminder.map(String::from),
        }
    }

    #[test]
    fn shows_what_is_due_and_not_answered() {
        let body = "- [ ] now ⏰ 2026-12-30 18:00\n- [ ] later ⏰ 2026-12-30 18:01\n- [x] ticked ⏰ 2026-12-30 17:00\n- [ ] ages ago ⏰ 2026-12-01 09:00";
        let notes = [note("A.md", Some("2026-12-30T09:00:00"), "text"), note("B.md", None, body)];
        let now = parse_time("2026-12-30 18:00").unwrap();
        let mut quiet = HashSet::new();
        let shown = |notes: &[Note], quiet: &mut HashSet<String>| {
            due(&collect(notes), now, quiet).into_iter().map(|r| r.item.unwrap_or(r.id)).collect::<Vec<_>>()
        };
        assert_eq!(shown(&notes, &mut quiet), ["A.md", "now"]);
        // Unticking an item doesn't bring back a reminder that passed while it was done.
        let unticked = [note("B.md", None, &body.replace("[x]", "[ ]"))];
        assert_eq!(shown(&unticked, &mut quiet), ["now"]);
        // Stopped or snoozed on another device.
        assert!(shown(&[note("B.md", None, &body.replace("18:00", "18:10"))], &mut quiet).is_empty());
    }

    #[test]
    fn a_notes_reminder_is_a_property() {
        let mut p = parse("---\ncolor: blue\n---\n\nHi\n");
        set_note_reminder(&mut p.fm, parse_time("2026-12-30T18:00"));
        assert_eq!(compose(&p), "---\ncolor: blue\nreminder: 2026-12-30 18:00\n---\n\nHi\n");
        set_note_reminder(&mut p.fm, None);
        assert_eq!(compose(&p), "---\ncolor: blue\n---\n\nHi\n");
    }
}
