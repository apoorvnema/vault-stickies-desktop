# Vault Stickies

Desktop sticky notes for Windows, macOS and Linux. Each note is a Markdown file in a folder:
`Documents\Stickies` by default, or any folder you choose, such as an Obsidian
vault's `Sticky/` folder. Point it at a vault and every note also shows up in
Obsidian and syncs wherever your vault syncs. Obsidian is optional.

## Download

Get the latest build from [Releases](https://github.com/apoorvnema/vault-stickies-desktop/releases/latest):

- **`Vault.Stickies_<version>_x64-setup.exe`**: installer (recommended). It installs for your user only, without admin rights, and updates itself.
- **`Vault-Stickies_<version>_x64_portable.exe`**: portable. Run it from any folder, including a USB stick. When a new version is out it tells you and opens the download page.

- **`Vault-Stickies_<version>_macOS.dmg`**: Mac (Apple silicon and Intel, macOS 11 or later). See [Install on a Mac](#install-on-a-mac) below. When a new version is out it tells you and opens the download page.

- **`Vault-Stickies_<version>_linux_x64.deb`**, **`.rpm`** or **`.AppImage`**: Linux. See [Install on Linux](#install-on-linux) below. When a new version is out it tells you and opens the download page.

The app checks for updates shortly after it starts. You can also check from **Settings → Check for updates**.

### Install on a Mac

The Mac build isn't notarized by Apple (notarizing needs a paid developer account), so macOS asks you to confirm once:

1. Open the `.dmg` and drag **Vault Stickies** to **Applications**.
2. Open it from Applications. macOS says it can't verify the app. Click **Done** (or **OK**).
3. Open **System Settings › Privacy & Security**. Scroll down to "Vault Stickies was blocked…" and click **Open Anyway**. Confirm with your password.

That's needed only the first time. If macOS says the app "is damaged", run this once in Terminal, then open it again:

```sh
xattr -cr "/Applications/Vault Stickies.app"
```

The Mac build is made separately, so a new release may not have it yet. Look in the release before it, or open the newest green [Mac app run](https://github.com/apoorvnema/vault-stickies-desktop/actions/workflows/mac.yml) and download `Vault-Stickies-macOS` from the bottom of the page.

On a Mac, the default notes folder is `~/Documents/Stickies`. Phone pairing, cloud sync and the Obsidian turn-taking work as on Windows.

### Install on Linux

- **Debian, Ubuntu, Mint** (22.04 or later): `sudo apt install ./Vault-Stickies_<version>_linux_x64.deb`
- **Fedora, openSUSE**: `sudo dnf install ./Vault-Stickies_<version>_linux_x64.rpm` (or `zypper install`)
- **Anything else**: `chmod +x Vault-Stickies_<version>_linux_x64.AppImage`, then run it.

Sync passwords are kept by your desktop's keyring (GNOME Keyring or KWallet). On Wayland the app runs through XWayland, because Wayland doesn't let an app keep its windows on top; set `GDK_BACKEND=wayland` to turn that off. GNOME shows the tray icon only with the AppIndicator extension; without it, start the app again to get the board back.

## Related

- [vault-stickies-obsidian](https://github.com/apoorvnema/vault-stickies-obsidian): an Obsidian plugin (desktop and mobile). It opens the app from Obsidian and marks the folder the app manages.
- [vault-stickies-mobile](https://github.com/apoorvnema/vault-stickies-mobile): an Android app with a Keep-style home screen widget, and an iPhone/iPad app in its `ios/` folder. Both use the same note files.

Built with [Tauri 2](https://tauri.app) (Rust + the system WebView), so the app is small.

## What it does

**Notes board** (like Google Keep)
- Grid of colored cards that reads in rows, like the phone apps, with search (Ctrl+F) and a "Take a note…" box.
- Pin notes to a Pinned section. Drag cards to reorder, or drag one between sections to pin or unpin it.
- A note you edit jumps back to the top, like Keep. The order is the same on every device.
- Link-only lines show as preview cards (title, description, image).
- Images and drawings: the buttons in "Take a note…", or paste or drop image files on the board, make a note with them.
- Share a note from its card or a sticky's **⋯** menu: **Copy as Markdown**, **Save as .md…** or **Show in folder**. Only the note's text is shared, without the frontmatter.
- Trash: deleted notes can be restored. After 30 days they move to the system's own trash (the Recycle Bin on Windows).

**Projects**: group notes by project with the row above the board. Each project is an ordinary folder inside your notes folder, so the notes sync and show up in Obsidian the same way.
- **New project** makes one. Pick a project to see only its notes; new notes then go into it.
- Move a note with the folder button on its card, or drag the card onto a project.
- The project's **⋯** menu renames it, deletes it (its notes go to Trash) or adds a journal.
- Folders you already have inside the notes folder show up as projects too. The exceptions are `attachments`, hidden folders, and a notes folder that is itself a whole Obsidian vault: there, subfolders are left alone.

**Daily journal**: one sticky with a page for every day.
- Add one from a project's **⋯** menu, or for all notes. Turn pages with the arrows or Alt+Left and Alt+Right, or pick a day in the calendar, where days with a page have a dot.
- Each page is a file named after its day, such as `Project A/Journal/2026-12-29.md`. A page is only made once you type something.
- To use Obsidian's Daily notes with it, set that plugin's folder to the same `Journal` folder.

**Desktop stickies** (like Microsoft Sticky Notes)
- Borderless windows that stay on top of other windows. Drag them by the top bar.
- Top bar buttons: **+** new note, pin, **–** roll up to the title bar (double-clicking the bar does the same), **⋯** colors and menu, **×** close.
- Each sticky's position and size are remembered, and open stickies reopen at startup.
- Rich editing:
  - Real checkboxes. Enter continues a list, Enter on an empty item ends it, Backspace removes the checkbox, bullet or number, Tab indents.
  - Ticked items show last. The file keeps their place, so an unticked item goes back to where it was.
  - Drag a row by the grip on its left, sideways to change its level. Items under it come along.
  - `1. ` starts a numbered list, which numbers itself.
  - Live Markdown: `# `, `## `, `- `, `[] `, `---`, `**bold**`, `*italic*`, `~~strike~~`, `==highlight==`, `` `code` ``.
  - `/` at the start of a line opens a menu: text, headings, lists, checklist, divider, Markdown source.
  - Paste a link on its own to get a preview card.
  - Images: paste them, drop files on the sticky, or use the image button. A click opens the image in the system's viewer.
  - Drawings: the pen button opens a board with a pen, a highlighter, an eraser and undo. Click a drawing to change it.
  - A **#** button (or Ctrl+M) switches to raw Markdown and back.
- Shortcuts:

  | Shortcut | Action |
  |---|---|
  | Ctrl+B | Bold |
  | Ctrl+I | Italic |
  | Ctrl+T | Strikethrough |
  | Ctrl+H | Highlight |
  | Ctrl+L | Checklist |
  | Alt+Up, Alt+Down | Move the row |
  | Ctrl+Z, Ctrl+Y | Undo, redo |
  | Ctrl+N | New note |
  | Ctrl+W | Close sticky |
  | Alt+Left, Alt+Right | Previous or next journal day |

**Reminders** (like Google Keep)
- **Set one** on a whole note (the bell on its card, or the sticky's **⋯** menu) or on a single checklist item (put the cursor in it and click the bell in the format bar). Click a reminder to change or remove it.
- **When it's due**, a small window shows on top with one short sound, and stays until you answer: **Stop**, **Snooze**, or **Done** to tick the item. Opening the note stops it too. A ticked item doesn't remind.
- **On every device:** each device alerts on its own, also offline, for the reminders in its copy of the notes. An answer is saved in the note, so the other devices stop alerting once they have synced: a computer with built-in sync within about half a minute, a phone in the background later (Android may take 15 minutes or more).
- **Missed ones** (the computer was off) show at the next start, up to a week late.
- The app has to be running, in the tray at least: turn on **Start when I sign in**.

**Sync** (with or without Obsidian): the Sync button in the top bar shows when the last sync finished ("Synced 2 min ago"). Click it, or the tray's **Sync now**, to sync right away.
- **Built-in sync** (Settings → Sync): WebDAV (Nextcloud, Koofr, Synology…) or S3-compatible storage (AWS, Cloudflare R2, MinIO…). No Obsidian needed.
  - **When it syncs:** about 2 s after you edit a note. It also checks for changes from other devices every 30 s, which costs one small request.
  - **Same layout as Remotely Save and Remotely Sync:** the app writes the server in the same layout and encryption as the [Remotely Save](https://github.com/remotely-save/remotely-save) plugin (including its default RClone encryption) and the [Remotely Sync](https://github.com/sboesen/remotely-sync) fork. Point both at the same server, folder and password, and Obsidian keeps syncing the vault alongside the app. **Import from Remotely Save or Sync…** fills the form from the plugin's export links: Remotely Save exports in parts, so import the "Basic And Advanced" part and your service's part (for example "S3"), one after the other.
  - **Takes turns with Obsidian:** when Obsidian syncs the same vault on this computer, the app and Obsidian never sync at the same moment (with bridge plugin 1.3.0 or later). The app writes `.stickies-app-sync.json` while it syncs and waits while the bridge's `.stickies-sync.json` says Obsidian is syncing; if both start at once, the app gives way. Before Obsidian syncs, the bridge asks the app to sync first, so edits made on two devices are merged by the app; Remotely Sync, which keeps only the newest copy, then finds nothing left to decide.
  - **Edits on two devices:** they are merged, lists item by item. If the same lines changed, both versions are kept, one as `Title (conflict <device> <time>).md`. An open sticky merges in the same way with edits made in Obsidian.
  - **Deletes:** a note deleted on another device goes to Trash here.
  - **Passwords:** stored in the Windows Credential Manager, the Mac's Keychain, or the Linux desktop's keyring.
  - **Notes outside a vault:** they sync to `Vault Stickies/Sticky/` on the server.
- **Phones on the same Wi-Fi** (Settings → Phones): the [Android app](https://github.com/apoorvnema/vault-stickies-mobile) syncs straight with this computer, with no server or account. Turn it on, click **Pair a phone…**, and scan the QR code with the phone's camera. Edits reach the computer about 2 s after you make them, and reach the open phone app within a second or two. This works alongside built-in sync: what a phone changes here goes on to your server too.
  - **Security:** the connection is encrypted (TLS). The phone accepts only this computer's certificate, by its fingerprint from the QR code, and every request carries a key made for that phone. **Unpair** revokes it. A pairing code that no phone uses expires after 15 minutes.
  - **Network:** the app listens on port 47321 (or another free port) and announces itself on the network (mDNS), so the phone finds it again when its address changes. Windows may ask once to allow Vault Stickies on private networks.
- **Through Obsidian** (when built-in sync is off): needs the [bridge plugin](https://github.com/apoorvnema/vault-stickies-obsidian) and Remotely Save or Remotely Sync. The button starts a sync in Obsidian. It stays hidden when neither kind of sync is set up.

**Links**: `vaultstickies://board`, `vaultstickies://new`, `vaultstickies://show` and `vaultstickies://open?note=<file name>` (with the project in front for a note in one: `Project A/Note.md`) open the app from Obsidian or anywhere else.

**Tray icon**: open the board, create a new sticky, show or hide stickies, sync now, quit.
Settings let you choose the notes folder, choose whether stickies stay on top, and start the app when you sign in.

## File format

Each note is `<title>.md` with frontmatter:

```yaml
---
color: yellow        # yellow, green, pink, purple, blue, gray, charcoal
cssclasses: [sticky, sticky-yellow]
created: 2026-12-17 18:02
updated: 2026-12-17 18:05:30
pinned: true         # only when pinned
order: 1797516300000 # only when its card was moved by hand
reminder: 2026-12-30 18:00   # only with a reminder
tags: [sticky]
---
```

The board shows the notes with the latest `updated` first. A card moved by hand gets
an `order` (a time in milliseconds) that puts it between its new neighbors, until its text is edited.

A checklist item's reminder is written after its text: `- [ ] Call mum ⏰ 2026-12-30 18:00`.
Times are local: 18:00 is 18:00 wherever the device is. Stopping a reminder removes it from the note.

Saving preserves any other frontmatter keys. It also keeps a trailing
`%% auto-links:start %% … %% auto-links:end %%` block (used for Obsidian links) untouched.

### Images and drawings

Images are files in `attachments/` in the notes folder. A note shows one with a line
such as `![[Photo 2026-12-29 121530 a1b2.jpg]]`, which Obsidian shows too. Photos added in
the app are shrunk to 2048 pixels and lose hidden data such as where they were taken
(animated GIFs are kept as they are).

A drawing is an SVG file with one `<path>` per stroke on a white sheet, marked with
`data-app="vault-stickies"`. A changed drawing gets a new file, so files never change once
written and need no merging when they sync.

An image that no note uses any more moves to `.trash/attachments/`, and is deleted after
30 days. Only files that the apps named themselves are cleaned up.

## Develop

```powershell
npm install
npm run dev      # run with hot reload of the UI
npm run build    # installer in src-tauri/target/release/bundle/nsis
cd src-tauri; cargo test
```

### Releasing

Push a version tag. GitHub Actions then builds the installer, the portable exe and the Linux packages, signs the update, and publishes a release with `latest.json`. Installed copies read that file to update themselves.

Mac builds only run when started by hand: Actions › **Mac app** › **Run workflow**. Give it the version to add the `.dmg` to that release, or leave it empty to only test and build a branch.

```powershell
git tag v0.2.0
git push origin v0.2.0
```

Update signing needs two repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the content of the key file from `npx tauri signer generate`) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Keep the private key safe. If you lose it, installed copies can't verify new updates.

## License

MIT
