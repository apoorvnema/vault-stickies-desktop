// Notes board: Keep-style grid of every note in the folder, plus Trash.
let notes = [];
let trashed = [];
let query = "";
let view = "notes";
let folders = null; // the projects and journals; null when the notes folder can't have any
let folder = localStorage.getItem("folder") || ""; // the project shown; "" for all notes

$("#trashNote").textContent = `Notes in Trash go to the ${SYSTEM_TRASH} after 30 days.`;
$(".si").innerHTML = ICON.search;
$("#settingsBtn").innerHTML = ICON.settings;

let lastData = "";
async function refresh() {
  let data;
  try {
    data = await Promise.all([invoke("list_notes"), invoke("list_trash"), invoke("list_folders")]);
  } catch (e) {
    data = [[], trashed, folders];
  }
  // Refreshes come often (window focus, file changes, syncs) and usually
  // change nothing: then leave the board alone.
  const key = JSON.stringify(data);
  if (key === lastData) return;
  lastData = key;
  [notes, trashed, folders] = data;
  if (folder && !projects().includes(folder)) setFolder("", false);
  drawFolders();
  draw();
}
const refreshSoon = debounce(refresh, 250);

// ---- projects (subfolders of the notes folder)
const projects = () => (folders || []).filter((f) => !f.journal).map((f) => f.path);
const folderLabel = (path) => path.split("/").join(" / ");
const inFolder = (n) => !folder || n.folder === folder || n.folder.startsWith(folder + "/");

function setFolder(path, redraw = true) {
  folder = path;
  localStorage.setItem("folder", path);
  if (!redraw) return;
  drawFolders();
  draw();
}

function drawFolders() {
  const nav = $("#folders");
  nav.hidden = !folders;
  if (!folders) return;
  const chip = (path, label, icon) => {
    const b = document.createElement("button");
    b.className = "fchip" + (path === folder ? " on" : "");
    b.innerHTML = `${icon || ""}<span class="fname">${esc(label)}</span>`;
    b.addEventListener("click", () => setFolder(path));
    if (path !== null) dropTarget(b, path);
    return b;
  };
  const items = [chip("", "All notes")];
  for (const p of projects()) items.push(chip(p, folderLabel(p), ICON.folder));
  const more = Object.assign(document.createElement("button"), { className: "fmore", title: "Project options", innerHTML: ICON.more });
  more.addEventListener("click", (e) => folderMenu(e, folder));
  items.push(more);
  const add = Object.assign(document.createElement("button"), { className: "fchip add", innerHTML: `${ICON.plus}<span>New project</span>` });
  add.addEventListener("click", newProject);
  items.push(add);
  nav.replaceChildren(...items);
}

/** Dropping a card on a project moves the note there; on All notes, out of any. */
function dropTarget(b, path) {
  const ok = () => dragging && !dragging._note.pages && dragging._note.folder !== path;
  b.addEventListener("dragover", (e) => {
    if (!ok()) return;
    e.preventDefault();
    b.classList.add("drop");
  });
  b.addEventListener("dragleave", () => b.classList.remove("drop"));
  b.addEventListener("drop", (e) => {
    if (!ok()) return;
    e.preventDefault();
    const el = dragging;
    dragging = null; // the drop is a move, not a new order
    el.classList.remove("dragging");
    document.body.classList.remove("is-dragging");
    moveNote(el._note, path);
  });
}

async function moveNote(n, to) {
  try {
    const id = await invoke("move_note", { id: n.id, folder: to });
    const from = n.folder;
    refresh();
    toast(to ? `Moved to ${folderLabel(to)}` : "Moved out of the project", "Undo", () => invoke("move_note", { id, folder: from }));
  } catch (err) {
    toast(String(err));
    draw();
  }
}

/** Asks for a name and hands it to `save`; an error from it is shown and asked again. */
function askName(title, value, save) {
  const d = $("#nameDlg");
  $("#nameTitle").textContent = title;
  $("#nameInput").value = value;
  $("#nameErr").hidden = true;
  $("form", d).onsubmit = async (e) => {
    e.preventDefault();
    try {
      await save($("#nameInput").value);
      d.close();
    } catch (err) {
      $("#nameErr").textContent = String(err);
      $("#nameErr").hidden = false;
    }
  };
  d.showModal();
  $("#nameInput").select();
}
$("#nameCancel").addEventListener("click", () => $("#nameDlg").close());

function newProject() {
  askName("New project", "", async (name) => {
    const path = await invoke("create_folder", { name });
    await refresh();
    setFolder(path);
  });
}

/** A small menu under `anchor`: [icon, label, action] rows. */
function popMenu(anchor, rows) {
  closePop();
  const pop = document.createElement("div");
  pop.className = "pop";
  for (const [icon, label, action] of rows) {
    const b = Object.assign(document.createElement("button"), { innerHTML: `${icon}<span>${esc(label)}</span>`, disabled: !action });
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      closePop();
      action();
    });
    pop.appendChild(b);
  }
  document.body.appendChild(pop);
  const r = anchor.getBoundingClientRect();
  pop.style.left = Math.max(8, Math.min(r.left, innerWidth - pop.offsetWidth - 8)) + scrollX + "px";
  const below = r.bottom + 4 + pop.offsetHeight < innerHeight;
  pop.style.top = (below ? r.bottom + 4 : Math.max(8, r.top - pop.offsetHeight - 4)) + scrollY + "px";
  $("button:not(:disabled)", pop)?.focus({ preventScroll: true });
}
const closePop = () => document.querySelectorAll(".pop").forEach((p) => p.remove());
document.addEventListener("click", closePop);
document.addEventListener("keydown", (e) => e.key === "Escape" && closePop());

function folderMenu(e, path) {
  e.stopPropagation();
  const journal = notes.find((n) => n.pages && n.folder === path);
  const rows = [
    [ICON.book, journal ? "Open journal" : "Add a daily journal", () => openJournal(path)],
  ];
  if (path) {
    rows.push(
      [ICON.folder, "Rename project", () =>
        askName("Rename project", path.split("/").pop(), async (name) => {
          const to = await invoke("rename_folder", { path, name });
          folder = to; // before the refresh, which would fall back to All notes
          localStorage.setItem("folder", to);
          await refresh();
          drawFolders();
        })],
      [ICON.trash, "Delete project", () => deleteFolder(path, `project “${folderLabel(path)}”`)]
    );
  }
  popMenu(e.currentTarget, rows);
}

async function openJournal(path) {
  try {
    const id = await invoke("create_journal", { folder: path });
    await invoke("open_sticky", { id });
    refresh();
  } catch (err) {
    toast(String(err));
  }
}

async function deleteFolder(path, what) {
  const count = notes.reduce((sum, n) => sum + (`${n.id}/`.startsWith(path + "/") ? (n.pages ? n.pages.length : 1) : 0), 0);
  if (!confirm(`Delete the ${what}?${count ? ` Its ${count} note${count > 1 ? "s" : ""} go to Trash.` : ""}`)) return;
  try {
    const ids = await invoke("delete_folder", { path });
    refresh();
    toast("Deleted", ids.length ? "Undo" : "", async () => {
      for (const id of ids) await invoke("restore_note", { id });
    });
  } catch (err) {
    toast(String(err));
  }
}

function moveMenu(anchor, n) {
  const rows = projects().filter((p) => p !== n.folder).map((p) => [ICON.folder, folderLabel(p), () => moveNote(n, p)]);
  if (n.folder) rows.unshift([ICON.x, "No project", () => moveNote(n, "")]);
  rows.push([ICON.plus, "New project…", () =>
    askName("New project", "", async (name) => moveNote(n, await invoke("create_folder", { name })))]);
  popMenu(anchor, rows);
}

function setView(v) {
  view = v;
  document.body.dataset.view = v;
  document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("on", t.dataset.v === v));
  draw();
}
document.querySelectorAll(".tab").forEach((t) => t.addEventListener("click", () => setView(t.dataset.v)));

/** Fades out the cards that are cut off. Reads every height before changing
 * anything: doing it card by card makes the browser lay out the board each time. */
function markClipped() {
  const mds = [...document.querySelectorAll(".card .md")];
  const cut = mds.map((md) => md.scrollHeight > md.clientHeight + 2);
  mds.forEach((md, i) => md.classList.toggle("clip", cut[i]));
}
const markClippedSoon = debounce(markClipped, 100);
window.addEventListener("resize", markClippedSoon);
document.addEventListener("load", (e) => e.target.tagName === "IMG" && markClippedSoon(), true);

// ---- layout: each card goes to the shortest column, so the order reads in rows
// like in the phone apps. (CSS columns fill one column at a time, and WebKit
// takes long to lay them out.)
const COL_MIN = 250;
const COL_GAP = 14;
function layoutBoard() {
  // Set every width, then read every height, then place: one layout by the
  // browser however many cards there are.
  const plans = [...document.querySelectorAll(".grid")].map((grid) => {
    const css = getComputedStyle(grid);
    const [left, right, top, bottom] = ["Left", "Right", "Top", "Bottom"].map((k) => parseFloat(css["padding" + k]));
    const width = grid.clientWidth - left - right;
    const n = Math.max(1, Math.floor((width + COL_GAP) / (COL_MIN + COL_GAP)));
    return { grid, left, top, bottom, n, col: (width - COL_GAP * (n - 1)) / n };
  });
  for (const p of plans) p.grid.style.setProperty("--col", `${p.col}px`);
  for (const p of plans) p.heights = [...p.grid.children].map((c) => c.offsetHeight);
  for (const { grid, left, top, bottom, n, col, heights } of plans) {
    const ends = Array(n).fill(top);
    [...grid.children].forEach((card, i) => {
      const c = ends.indexOf(Math.min(...ends));
      card.style.left = `${left + c * (col + COL_GAP)}px`;
      card.style.top = `${ends[c]}px`;
      ends[c] += heights[i] + COL_GAP;
    });
    grid.style.height = heights.length ? `${Math.max(...ends) - COL_GAP + bottom}px` : "";
  }
}
// A resized window, a loaded link preview or a ticked item moves the others.
const sizes = new ResizeObserver(layoutBoard);
document.querySelectorAll(".grid").forEach((g) => sizes.observe(g));

/** Shows these cards in a grid. */
function fill(grid, els) {
  for (const old of grid.children) sizes.unobserve(old);
  grid.replaceChildren(...els);
  els.forEach((el) => sizes.observe(el));
}

function drawTrash() {
  const q = query.trim().toLowerCase();
  const shown = trashed.filter((n) => !q || (n.id + "\n" + n.body).toLowerCase().includes(q));
  fill($("#trashGrid"), shown.map(trashCard));
  layoutBoard();
  requestAnimationFrame(markClipped);
  $("#trashBar").hidden = false;
  $("#emptyTrash").disabled = !trashed.length;
  $("#empty").hidden = shown.length > 0;
  $("#empty").textContent = q ? "No matching notes in Trash." : "No notes in Trash.";
}

function trashCard(n) {
  const el = document.createElement("article");
  el.className = "card trashed";
  el.dataset.c = n.color;
  const body = n.body.length > 3000 ? n.body.slice(0, 3000) : n.body;
  el.innerHTML = `
    <div class="md">${body.trim() ? render(body) : '<p style="opacity:.5">Empty note</p>'}</div>
    <footer>
      <span class="when"></span>
      <span class="acts show">
        <button data-a="restore" title="Restore">${ICON.restore}</button>
        <button data-a="forever" title="Delete forever (to the ${SYSTEM_TRASH})">${ICON.trash}</button>
      </span>
    </footer>`;
  fillPreviews(el).then(markClippedSoon); // a loaded preview can make the card taller
  el.addEventListener("click", async (e) => {
    e.preventDefault();
    const b = e.target.closest("button[data-a]");
    if (!b) return;
    if (b.dataset.a === "restore") {
      await invoke("restore_note", { id: n.id });
      toast("Note restored");
    } else if (confirm(`Delete "${n.title}" forever? It goes to the ${SYSTEM_TRASH}.`)) {
      await invoke("delete_forever", { id: n.id });
    }
    refresh();
  });
  return el;
}

$("#emptyTrash").addEventListener("click", async () => {
  if (!trashed.length) return;
  if (confirm(`Empty Trash? ${trashed.length} note(s) go to the ${SYSTEM_TRASH}.`)) {
    await invoke("empty_trash");
    refresh();
  }
});

let toastTimer;
function toast(text, actionLabel, action) {
  const t = $("#toast");
  t.replaceChildren(Object.assign(document.createElement("span"), { textContent: text }));
  if (actionLabel) {
    const b = Object.assign(document.createElement("button"), { textContent: actionLabel });
    b.onclick = async () => {
      t.hidden = true;
      await action();
      refresh();
    };
    t.appendChild(b);
  }
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 6000);
}

function draw() {
  if (dragging) return; // don't rebuild the grid mid-drag
  $("#trashBar").hidden = true;
  fill($("#trashGrid"), []);
  $("#trashCount").textContent = trashed.length ? trashed.length : "";
  if (view === "trash") {
    fill($("#pinned"), []);
    fill($("#grid"), []);
    $("#hPinned").hidden = $("#hOthers").hidden = true;
    return drawTrash();
  }
  const q = query.trim().toLowerCase();
  const matches = (n) => !q || (n.id + "\n" + n.body).toLowerCase().includes(q);
  // A search looks at every day of a journal, and shows each day it finds.
  const days = (n) => n.pages.map((p) => ({ ...n, ...p, id: `${n.id}${p.date}.md`, updated: "", pinned: false, pages: null, day: p.date }));
  const shown = notes.filter(inFolder).flatMap((n) => (n.pages && q ? days(n) : [n])).filter(matches);
  const pinned = shown.filter((n) => n.pinned);
  const others = shown.filter((n) => !n.pinned);
  fill($("#pinned"), pinned.map(cachedCard));
  fill($("#grid"), others.map(cachedCard));
  layoutBoard();
  requestAnimationFrame(markClipped);
  // Forget cards of notes no longer shown.
  const keep = new Set(shown.map((n) => n.id));
  for (const id of cards.keys()) if (!keep.has(id)) cards.delete(id);
  $("#hPinned").hidden = !pinned.length;
  $("#hOthers").hidden = !pinned.length || !others.length;
  $("#empty").hidden = shown.length > 0;
  $("#empty").textContent = q ? "No matching notes." : folder ? "No notes in this project yet." : "Notes you add appear here.";
}

/** Cards by note id, with what they show: a redraw keeps the cards of notes
 * that didn't change, instead of rendering every note again. */
const cards = new Map();
function cachedCard(n) {
  const sig = JSON.stringify([n.body, n.color, n.pinned, n.open, n.updated, n.reminder, !query.trim(), n.pages ? n.pages.map((p) => p.date) : n.day, today(), folder, !folders]);
  const hit = cards.get(n.id);
  if (hit && hit.sig === sig) {
    hit.el._note = n;
    return hit.el;
  }
  const el = card(n);
  cards.set(n.id, { sig, el });
  return el;
}

function card(n) {
  const el = document.createElement("article");
  el._note = n; // the note's latest copy; a reused card gets the new one
  el.className = "card" + (n.open ? " open" : "") + (n.pinned ? " pinned" : "");
  el.dataset.c = n.color;
  el.dataset.id = n.id;
  el.draggable = !query.trim();
  const body = n.body.length > 4000 ? n.body.slice(0, 4000) : n.body;
  const day = n.pages ? n.pages[0] && n.pages[0].date : n.day;
  const journal = !!n.pages || !!n.day;
  const blank = n.pages && !n.pages.length ? "Click to write today's page" : "Empty note";
  el.innerHTML = `
    ${journal ? `<div class="jhead">${ICON.book}<span>Journal${day ? " · " + esc(dayLabel(day)) : ""}</span></div>` : ""}
    <button class="pin" data-a="pin" title="${n.pinned ? "Unpin" : "Pin note"}">${ICON.pin}</button>
    <div class="md">${body.trim() ? render(body) : `<p style="opacity:.5">${blank}</p>`}</div>
    <footer>
      ${n.folder && n.folder !== folder ? `<span class="chip" title="Project">${esc(folderLabel(n.folder))}</span>` : ""}
      ${n.open ? '<span class="chip">On desktop</span>' : ""}
      ${parseWhen(n.reminder) ? reminderChip(parseWhen(n.reminder)) : ""}
      <span class="when">${esc(n.updated || "")}</span>
      <span class="acts">
        ${n.pages && !n.pages.length ? "" : `<button data-a="remind" title="Remind me">${ICON.bell}</button>`}
        <button data-a="open" title="Put on desktop">${ICON.pop}</button>
        ${folders && !journal ? `<button data-a="move" title="Move to a project">${ICON.folder}</button>` : ""}
        ${n.pages && !n.pages.length ? "" : `<button data-a="color" title="Background color">${ICON.palette}</button>
        <button data-a="share" title="Share">${ICON.share}</button>`}
        <button data-a="del" title="${n.pages ? "Delete journal" : "Delete note"}">${ICON.trash}</button>
      </span>
    </footer>`;
  fillPreviews(el).then(markClippedSoon); // a loaded preview can make the card taller

  // Drag to reorder (or drop into the other section to pin / unpin).
  el.addEventListener("dragstart", (e) => {
    dragging = el;
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", n.id);
    // Use a clean copy of just this card as the drag image. The browser's own
    // snapshot can pick up neighbouring cards.
    const r = el.getBoundingClientRect();
    const ghost = el.cloneNode(true);
    ghost.classList.add("drag-ghost");
    ghost.style.cssText = `width: ${r.width}px; height: ${r.height}px`;
    document.body.appendChild(ghost);
    e.dataTransfer.setDragImage(ghost, e.clientX - r.left, e.clientY - r.top);
    setTimeout(() => ghost.remove(), 0);
    requestAnimationFrame(() => {
      el.classList.add("dragging");
      document.body.classList.add("is-dragging"); // shows the Pinned drop zone
    });
  });
  el.addEventListener("dragend", finishDrag);
  el.addEventListener("dragover", (e) => {
    if (!dragging) return;
    e.preventDefault();
    moveOver(el, e);
  });

  el.addEventListener("click", async (e) => {
    const n = el._note;
    if (openLink(e)) return;
    const lc = e.target.closest(".lcard");
    if (lc) {
      e.stopPropagation();
      T.opener.openUrl(lc.dataset.url).catch(() => {});
      return;
    }
    // Only the box ticks an item; a click on its text opens the note.
    const cb = e.target.closest(".cb");
    if (cb) {
      e.stopPropagation();
      const base = { body: n.body, color: n.color };
      n.body = toggleTask(n.body, +cb.closest(".task").dataset.line);
      draw();
      await invoke("save_note", { id: fileId(n), body: n.body, color: n.color, base });
      return;
    }
    const btn = e.target.closest("button[data-a]");
    const action = btn ? btn.dataset.a : "open";
    if (action === "open") {
      await invoke("open_sticky", { id: n.id });
    } else if (action === "pin") {
      e.stopPropagation();
      if (n.day || (n.pages && !n.pages.length)) return toast("Write something in the journal first.");
      n.pinned = !n.pinned;
      draw();
      await invoke("set_pinned", { id: n.id, pinned: n.pinned });
    } else if (action === "remind") {
      e.stopPropagation();
      askReminder(n);
    } else if (action === "color") {
      e.stopPropagation();
      togglePalette(el, n);
    } else if (action === "move") {
      e.stopPropagation();
      moveMenu(btn, n);
    } else if (action === "share") {
      e.stopPropagation();
      toggleShare(el, n);
    } else if (action === "del") {
      e.stopPropagation();
      if (n.pages) return deleteFolder(n.id.slice(0, -1), n.folder ? `journal of “${folderLabel(n.folder)}”` : "journal");
      const tid = await invoke("delete_note", { id: n.id });
      refresh();
      if (tid) toast("Note moved to Trash", "Undo", () => invoke("restore_note", { id: tid }));
    }
  });
  return el;
}

/** Picks the reminder of a whole note. One for a single item is set in its sticky. */
function askReminder(n) {
  const dlg = $("#remind");
  dlg.replaceChildren(
    reminderForm(`Remind me: ${n.title}`, parseWhen(n.reminder), async (at) => {
      dlg.close();
      try {
        await invoke("set_reminder", { id: fileId(n), at: at ? whenText(at) : null });
      } catch (e) {
        toast(`Couldn't set the reminder: ${e}`);
      }
      refresh();
    })
  );
  dlg.showModal();
}
$("#remind").addEventListener("click", (e) => e.target === e.currentTarget && e.currentTarget.close());

let dragging = null;
let overCard = null; // the card under the mouse during a drag
let movedAt = null; // where the mouse was when a card last moved

/** The dragged card takes the place of the card under the mouse, like in the
 * phone apps. Only once per card entered, and not until the mouse moves on:
 * the cards that made room can land under the mouse and would swap back. */
function moveOver(el, e) {
  if (el === dragging) overCard = null;
  if (el === dragging || el === overCard) return;
  if (movedAt && Math.hypot(e.clientX - movedAt.x, e.clientY - movedAt.y) < 6) return;
  overCard = el;
  movedAt = { x: e.clientX, y: e.clientY };
  const later = el.parentNode === dragging.parentNode && dragging.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING;
  if (later) el.after(dragging);
  else el.before(dragging);
  layoutBoard();
}

/** The file behind a card: for a journal, its latest day's page. */
const fileId = (n) => (n.pages ? `${n.id}${n.pages[0].date}.md` : n.id);

for (const grid of [$("#pinned"), $("#grid")]) {
  grid.addEventListener("dragover", (e) => {
    if (!dragging) return;
    e.preventDefault();
    // Dropping on empty space in a section puts the card at its end.
    if (e.target !== grid) return;
    overCard = null;
    if (dragging.parentNode !== grid) {
      grid.appendChild(dragging);
      layoutBoard();
    }
  });
  grid.addEventListener("drop", (e) => e.preventDefault());
}

async function finishDrag() {
  document.body.classList.remove("is-dragging");
  if (!dragging) return;
  const el = dragging;
  dragging = overCard = movedAt = null;
  el.classList.remove("dragging");
  const n = notes.find((x) => x.id === el.dataset.id);
  const nowPinned = el.parentNode.dataset.pinned === "1";
  const all = [...document.querySelectorAll(".card")].map((c) => c.dataset.id);
  // Notes of other projects aren't on the board now: they keep their places.
  const byId = new Map(notes.map((x) => [x.id, x]));
  const seen = new Set(all);
  let next = 0;
  notes = notes.map((x) => (seen.has(x.id) ? byId.get(all[next++]) : x));
  if (n && n.pinned !== nowPinned) {
    n.pinned = nowPinned;
    await invoke("set_pinned", { id: n.id, pinned: nowPinned });
  }
  await invoke("set_order", { ids: [...el.parentNode.children].map((c) => c.dataset.id) });
  draw();
}

/** Opens a small popup on a card, or closes it when it is open already. */
function popup(el, kind) {
  const open = $(`.pal.${kind}`, el);
  document.querySelectorAll(".pal").forEach((p) => p.remove());
  if (open) return null;
  const pal = document.createElement("div");
  pal.className = `pal ${kind}`;
  pal.addEventListener("click", (e) => e.stopPropagation());
  el.appendChild(pal);
  return pal;
}

function toggleShare(el, n) {
  const pal = popup(el, "share");
  if (!pal) return;
  for (const s of SHARE) {
    const b = document.createElement("button");
    b.innerHTML = `${ICON[s.icon]}<span>${s.label}</span>`;
    b.addEventListener("click", async () => {
      pal.remove();
      try {
        await s.run({ ...n, id: fileId(n) });
        if (s.done) toast(s.done);
      } catch (err) {
        toast(String(err));
      }
    });
    pal.appendChild(b);
  }
}

function togglePalette(el, n) {
  const pal = popup(el, "colors");
  if (!pal) return;
  pal.appendChild(
    swatches(n.color, async (c) => {
      pal.remove();
      const base = { body: n.body, color: n.color };
      n.color = c;
      el.dataset.c = c;
      await invoke("save_note", { id: fileId(n), body: n.body, color: c, base });
    })
  );
}
document.addEventListener("click", () => document.querySelectorAll(".pal").forEach((p) => p.remove()));

$("#q").addEventListener("input", (e) => {
  query = e.target.value;
  draw();
});

// ---- composer ("Take a note…")
let cColor = "yellow";
const composer = $("#composer");
function drawComposerSwatches() {
  $("#cSw").replaceChildren(
    swatches(cColor, (c) => {
      cColor = c;
      composer.dataset.c = c;
      drawComposerSwatches();
      $("#cText").focus();
    })
  );
}
// Images added to the new note, as the lines that show them.
let cPics = [];
let cAdding = false; // choosing or drawing one: a click elsewhere doesn't close the composer
$("#cPhoto").innerHTML = $("#cPhoto0").innerHTML = ICON.image;
$("#cDraw").innerHTML = $("#cDraw0").innerHTML = ICON.draw;
function drawPics() {
  $("#cPics").replaceChildren(
    ...cPics.map((line, i) => {
      const el = document.createElement("div");
      el.className = "c-pic";
      el.innerHTML = `${imageHTML(imageOnly(line))}<button title="Remove image">${ICON.x}</button>`;
      el.querySelector("button").addEventListener("click", () => {
        cPics.splice(i, 1);
        drawPics();
      });
      return el;
    })
  );
}
async function addToComposer(getLines) {
  openComposer();
  cAdding = true;
  try {
    cPics.push(...(await getLines()));
    drawPics();
  } catch (e) {
    toast(e.message || String(e));
  }
  cAdding = false;
  $("#cText").focus();
}
const photosToComposer = (files) => addToComposer(() => addPhotos(files));
const drawToComposer = () => addToComposer(async () => [await drawLine()].filter(Boolean));
for (const b of ["#cPhoto", "#cPhoto0"]) $(b).addEventListener("click", (e) => { e.stopPropagation(); choosePhotos(photosToComposer); });
for (const b of ["#cDraw", "#cDraw0"]) $(b).addEventListener("click", (e) => { e.stopPropagation(); drawToComposer(); });
document.addEventListener("paste", (e) => {
  const files = imageFiles(e.clipboardData);
  if (document.querySelector("dialog[open], .draw") || view !== "notes") return;
  if (!files.length) return pastedPicture(e.clipboardData, photosToComposer);
  e.preventDefault();
  photosToComposer(files);
});
// Image files dropped on the board make a new note.
document.addEventListener("dragover", (e) => {
  if (!dragging && [...e.dataTransfer.types].includes("Files")) e.preventDefault();
});
document.addEventListener("drop", (e) => {
  if (dragging || !e.dataTransfer.files.length) return;
  e.preventDefault(); // or the window would show the file instead of the board
  const files = imageFiles(e.dataTransfer);
  if (files.length && view === "notes") photosToComposer(files);
});

function openComposer() {
  $("#cCollapsed").hidden = true;
  $("#cExpanded").hidden = false;
  composer.dataset.c = cColor;
  drawComposerSwatches();
  $("#cText").focus();
}
async function closeComposer(asSticky = false) {
  const text = [...cPics, $("#cText").value.replace(/\s+$/, "")].filter((s) => s).join("\n");
  cPics = [];
  drawPics();
  $("#cText").value = "";
  $("#cExpanded").hidden = true;
  $("#cCollapsed").hidden = false;
  delete composer.dataset.c;
  if (text.trim() || asSticky) {
    const id = await invoke("create_note", { color: cColor, body: text, folder });
    if (asSticky) await invoke("open_sticky", { id });
  }
  cColor = "yellow";
  refresh();
}
$("#cCollapsed").addEventListener("click", openComposer);
$("#cDone").addEventListener("click", () => closeComposer(false));
$("#cSticky").addEventListener("click", () => closeComposer(true));
$("#cText").addEventListener("input", (e) => {
  e.target.style.height = "auto";
  e.target.style.height = e.target.scrollHeight + "px";
});
document.addEventListener("mousedown", (e) => {
  if (!cAdding && !$("#cExpanded").hidden && !composer.contains(e.target)) closeComposer(false);
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !cAdding && !$("#cExpanded").hidden) closeComposer(false);
  if (e.ctrlKey && e.key.toLowerCase() === "n") {
    e.preventDefault();
    invoke("new_sticky", { color: "yellow", folder });
  }
  if (e.ctrlKey && e.key.toLowerCase() === "f") {
    e.preventDefault();
    $("#q").focus();
  }
});

// ---- settings
$("#settingsBtn").addEventListener("click", async () => {
  const s = await invoke("get_settings");
  $("#sFolder").value = s.folder;
  $("#sTheme").value = s.theme;
  $("#sTop").checked = s.on_top;
  $("#sAuto").checked = s.autostart;
  $("#sErr").hidden = true;
  $("#sUpdMsg").hidden = true;
  const info = await invoke("app_info");
  $("#sVer").textContent = `Vault Stickies ${info.version}${info.portable ? " (portable)" : ""}`;
  await loadSyncForm();
  await loadPhones();
  $("#settings").showModal();
});
$("#sSave").addEventListener("click", async (e) => {
  e.preventDefault();
  try {
    await invoke("set_settings", {
      folder: $("#sFolder").value,
      theme: $("#sTheme").value,
      onTop: $("#sTop").checked,
      autostart: $("#sAuto").checked,
    });
    await invoke("set_sync_settings", syncFormValues());
    $("#settings").close();
    loadSync();
    refresh();
  } catch (err) {
    $("#sErr").textContent = String(err);
    $("#sErr").hidden = false;
  }
});

// ---- built-in sync settings (WebDAV / S3, Remotely Sync compatible)
let syncForm = null; // what get_sync_settings returned
const secretClears = new Set();
const SYNC_FIELDS = {
  webdav_url: "#yUrl", webdav_user: "#yUser", remote_dir: "#yDir",
  s3_endpoint: "#yEndpoint", s3_region: "#yRegion", s3_bucket: "#yBucket", s3_key_id: "#yKeyId",
  vault_path: "#yVaultPath", device: "#yDevice", e2e_method: "#yMethod",
};
function showSyncFields() {
  const b = $("#yBackend").value;
  $("#yWebdav").hidden = b !== "webdav";
  $("#yS3").hidden = b !== "s3";
  $("#yCommon").hidden = !b;
  const p = syncForm ? syncForm.place : null;
  $("#yHint").textContent = !b
    ? "Syncs through Obsidian when the bridge plugin is installed there."
    : p && p.in_vault
      ? `Same server, folder and password as Remotely Save (or Sync) in “${p.vault_name}”, and Obsidian keeps syncing too.`
      : `These notes aren't in an Obsidian vault: they sync to “${p ? p.vault_name : "Vault Stickies"}/${p ? p.vault_path : "Sticky"}”. Use the same settings on your phone.`;
}
function drawSecret(input, name) {
  const saved = syncForm && syncForm.saved[name] && !secretClears.has(name);
  input.placeholder = saved ? "Saved (type to change)" : "";
  const rm = document.querySelector(`[data-clear="${name}"]`);
  if (rm) rm.hidden = !saved;
}
async function loadSyncForm() {
  syncForm = await invoke("get_sync_settings");
  secretClears.clear();
  const c = syncForm.settings;
  $("#yBackend").value = c.backend || "";
  for (const [k, sel] of Object.entries(SYNC_FIELDS)) $(sel).value = c[k] || "";
  // Saved before the method was a setting: a password meant Remotely Sync's method.
  if (!$("#yMethod").value) $("#yMethod").value = syncForm && syncForm.saved.e2e_password ? "openssl-base64" : "rclone-base64";
  $("#yPathStyle").checked = !!c.s3_path_style;
  $("#yPoll").value = c.poll_secs || "";
  $("#yDir").placeholder = syncForm.place.vault_name;
  $("#yVaultPath").placeholder = syncForm.place.vault_path || "(the vault's top folder)";
  $("#yDevice").placeholder = syncForm.device;
  document.querySelectorAll("[data-secret]").forEach((i) => { i.value = ""; drawSecret(i, i.dataset.secret); });
  $("#yImportBox").hidden = true;
  $("#yImportRow").hidden = false;
  $("#yMsg").hidden = true;
  showSyncFields();
}
function syncFormValues() {
  const settings = { backend: $("#yBackend").value, s3_path_style: $("#yPathStyle").checked, poll_secs: Number($("#yPoll").value) || 0 };
  for (const [k, sel] of Object.entries(SYNC_FIELDS)) settings[k] = $(sel).value.trim();
  const secrets = {};
  document.querySelectorAll("[data-secret]").forEach((i) => {
    const name = i.dataset.secret;
    if (i.value) secrets[name] = i.value; // typed: save it
    else if (secretClears.has(name)) secrets[name] = ""; // removed
    // else: keep the saved one
  });
  return { settings, secrets };
}
function syncMsg(text, kind) {
  const m = $("#yMsg");
  m.hidden = !text;
  m.textContent = text || "";
  m.className = `upd-msg ${kind || ""}`;
}
$("#yBackend").addEventListener("change", () => { showSyncFields(); syncMsg(""); });
document.querySelectorAll("[data-clear]").forEach((b) => b.addEventListener("click", (e) => {
  e.preventDefault();
  const name = b.dataset.clear;
  secretClears.add(name);
  const input = document.querySelector(`[data-secret="${name}"]`);
  input.value = "";
  drawSecret(input, name);
}));
$("#yImport").addEventListener("click", () => {
  $("#yImportBox").hidden = false;
  $("#yImportRow").hidden = true;
  $("#yLink").value = "";
  $("#yLink").focus();
});
$("#yLinkCancel").addEventListener("click", () => { $("#yImportBox").hidden = true; $("#yImportRow").hidden = false; });
$("#yLinkGo").addEventListener("click", async () => {
  try {
    const r = await invoke("import_sync_link", { link: $("#yLink").value, form: syncFormValues().settings });
    const c = r.settings;
    $("#yBackend").value = c.backend;
    for (const [k, sel] of Object.entries(SYNC_FIELDS)) $(sel).value = c[k] || "";
    // Saved before the method was a setting: a password meant Remotely Sync's method.
    if (!$("#yMethod").value) $("#yMethod").value = syncForm && syncForm.saved.e2e_password ? "openssl-base64" : "rclone-base64";
    $("#yPathStyle").checked = !!c.s3_path_style;
    const fill = (sel, name) => {
      const v = r.secrets[name];
      if (v == null) return;
      $(sel).value = v;
      if (v === "") secretClears.add(name); else secretClears.delete(name);
      drawSecret($(sel), name);
    };
    fill("#yPass", "webdav_password");
    fill("#ySecret", "s3_secret");
    fill("#yE2e", "e2e_password");
    $("#yImportBox").hidden = true;
    $("#yImportRow").hidden = false;
    showSyncFields();
    syncMsg(["Filled in from the plugin.", ...r.warnings, r.warnings.length ? "" : "Test the connection, then Save."].join(" ").trim(), "ok");
  } catch (err) {
    syncMsg(String(err), "bad");
  }
});
$("#yTest").addEventListener("click", async () => {
  syncMsg("Connecting…");
  try {
    syncMsg(await invoke("test_sync", syncFormValues()), "ok");
  } catch (err) {
    syncMsg(String(err), "bad");
  }
});

// ---- phones (direct sync over the local network)
let pairing = false;
function phoneMsg(text, kind) {
  const m = $("#pMsg");
  m.hidden = !text;
  m.textContent = text || "";
  m.className = `upd-msg ${kind || ""}`;
}
function drawPhones(p) {
  if (!p) return;
  $("#pOn").checked = p.enabled;
  $("#pBody").hidden = !p.enabled;
  if (p.error) phoneMsg(p.error, "bad");
  else if (p.enabled && !p.addrs.length) phoneMsg("This computer isn't on a local network right now.", "bad");
  else phoneMsg(p.enabled && p.running ? `Listening on ${p.addrs.join(", ")}.${IS_WINDOWS ? " Windows may ask to allow Vault Stickies on private networks: allow it." : ""}` : "");
  const list = $("#pList");
  list.textContent = "";
  for (const d of p.devices) {
    const li = document.createElement("li");
    const name = document.createElement("span");
    name.className = "pname";
    name.textContent = d.name;
    const seen = document.createElement("span");
    seen.className = "pseen";
    seen.textContent = d.waiting ? "waiting to pair…" : `last seen ${ago(d.last_seen)}`;
    const rm = document.createElement("button");
    rm.type = "button";
    rm.className = "link-btn";
    rm.textContent = "Unpair";
    rm.addEventListener("click", async () => drawPhones(await invoke("unpair_phone", { id: d.id })));
    li.append(name, seen, rm);
    list.append(li);
  }
  if (pairing && p.devices.some((d) => !d.waiting && d.last_seen > pairing)) {
    $("#pQrMsg").textContent = "Paired. You can close this.";
  }
}
async function loadPhones() {
  $("#pQr").hidden = true;
  pairing = false;
  drawPhones(await invoke("get_phones"));
}
$("#pOn").addEventListener("change", async () => {
  drawPhones(await invoke("set_phones_enabled", { enabled: $("#pOn").checked }));
  if (!$("#pOn").checked) $("#pQr").hidden = true;
});
$("#pPair").addEventListener("click", async () => {
  try {
    const r = await invoke("pair_phone");
    $("#pQrImg").innerHTML = r.svg;
    $("#pQr").dataset.link = r.link;
    $("#pQrMsg").textContent = "Waiting for the phone… The code works for 15 minutes.";
    $("#pQr").hidden = false;
    pairing = Date.now() - 1000;
    drawPhones(await invoke("get_phones"));
  } catch (err) {
    phoneMsg(String(err), "bad");
  }
});
$("#pCopy").addEventListener("click", () => navigator.clipboard.writeText($("#pQr").dataset.link || ""));
$("#pDone").addEventListener("click", () => { $("#pQr").hidden = true; pairing = false; });
listen("phones-changed", async () => { if ($("#settings").open) drawPhones(await invoke("get_phones")); });

// ---- the Sync button: built-in sync, or Obsidian (Vault Stickies Bridge + Remotely Sync)
const syncBtn = $("#syncBtn");
$(".sync-ic").innerHTML = ICON.sync;
let syncState = null;
let syncAsked = 0;
function ago(ms) {
  const s = Math.round((Date.now() - ms) / 1000);
  if (s < 45) return "just now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h ago`;
  return `on ${new Date(ms).toLocaleDateString()}`;
}
function drawSync() {
  const s = syncState;
  syncBtn.hidden = !s;
  if (!s) return;
  const fresh = (t) => t && t > syncAsked;
  if (syncAsked && (fresh(s.last_ok) || fresh(s.last_error) || Date.now() - syncAsked > 90000)) syncAsked = 0;
  const running = s.syncing && Date.now() - (s.updated || 0) < 5 * 60000;
  const busy = running || !!syncAsked;
  const failed = s.last_error && (!s.last_ok || s.last_error > s.last_ok);
  syncBtn.classList.toggle("busy", busy);
  syncBtn.classList.toggle("bad", !busy && !!failed);
  $("#syncTxt").textContent = busy
    ? "Syncing…"
    : failed
      ? `Sync failed ${ago(s.last_error)}`
      : s.last_ok
        ? `Synced ${ago(s.last_ok)}`
        : "Sync";
  const app = s.source === "app";
  syncBtn.title =
    (failed && s.message ? `${s.message}\n` : "") +
    (s.last_ok ? `Last synced ${new Date(s.last_ok).toLocaleString()}. ` : "") +
    (app ? "Click to sync now." : "Click to sync with Obsidian now.") +
    (!failed && s.message ? `\n${s.message}` : "");
}
async function loadSync() {
  try {
    syncState = await invoke("sync_status");
  } catch (_) {
    syncState = null;
  }
  drawSync();
}
syncBtn.addEventListener("click", async () => {
  syncAsked = Date.now();
  drawSync();
  try {
    await invoke("request_sync");
  } catch (err) {
    syncAsked = 0;
    drawSync();
    toast(String(err));
  }
});
listen("sync-status", loadSync);
window.addEventListener("focus", loadSync);
setInterval(drawSync, 30000);
loadSync();

// ---- updates
function updateLabel(u) {
  return u.portable ? "Download" : "Install and restart";
}
async function installUpdate(msgEl) {
  if (msgEl) msgEl.textContent = "Downloading update…";
  try {
    await invoke("install_update");
  } catch (err) {
    if (msgEl) msgEl.textContent = `Update failed: ${err}`;
    else toast(`Update failed: ${err}`);
  }
}
$("#sUpd").addEventListener("click", async () => {
  const m = $("#sUpdMsg");
  m.hidden = false;
  m.textContent = "Checking…";
  try {
    const u = await invoke("check_update");
    if (!u) return (m.textContent = "You're on the latest version.");
    m.textContent = `Version ${u.version} is available.`;
    const b = Object.assign(document.createElement("button"), { type: "button", className: "text-btn", textContent: updateLabel(u) });
    b.onclick = () => installUpdate(m);
    m.appendChild(b);
  } catch (err) {
    m.textContent = `Couldn't check for updates: ${err}`;
  }
});
listen("update-available", (e) => {
  const u = e.payload;
  toast(`Vault Stickies ${u.version} is available`, updateLabel(u), () => installUpdate());
});

listen("notes-changed", refreshSoon);
listen("stickies-changed", refreshSoon);
window.addEventListener("focus", refreshSoon);
refresh();
