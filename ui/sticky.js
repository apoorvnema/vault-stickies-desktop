// One sticky window = one note file, edited in place like Keep / Sticky Notes.
// The editor is a contenteditable div with one <div class="ln"> per Markdown
// line: plain, heading, bullet, checklist item, divider or link card.
const win = T.window.getCurrentWindow();
const ed = $("#editor");
const src = $("#src");
let id = null;
let note = null;
let base = null; // the text and color this editor started from, sent with each save
let dirty = false;
let collapsed = false;
let source = false; // raw Markdown mode
let saving = Promise.resolve();
let pending = 0; // saves not finished yet
let saves = 0; // saves started
let journal = null; // for a journal's sticky: its id, the folder with a slash at the end
let day = ""; // the journal's day shown
let dates = new Set(); // the days with a page

$("#add").innerHTML = ICON.plus;
$("#pin").innerHTML = ICON.pin;
$("#min").innerHTML = ICON.min;
$("#more").innerHTML = ICON.more;
$("#close").innerHTML = ICON.x;
document.querySelectorAll(".ic[data-i]").forEach((el) => (el.innerHTML = ICON[el.dataset.i]));

// ------------------------------------------------------------ Markdown <-> editor

const HR_LINE = /^\s*(---|\*\*\*|___)\s*$/;

function editInline(s) {
  const keep = (raw, html) => `<span class="wl" data-raw="${raw}" data-txt="${html}">${html}</span>`;
  return esc(s)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+?)\*\*/g, "<b>$1</b>")
    .replace(/~~([^~]+?)~~/g, "<s>$1</s>")
    .replace(/==([^=]+?)==/g, "<mark>$1</mark>")
    .replace(/(^|[^*\w/])\*([^*\s](?:[^*]*?[^*\s])?)\*(?![*\w])/g, "$1<i>$2</i>")
    .replace(/!\[\[([^\]|]+)[^\]]*\]\]/g, (m, a) => keep(m, "🖼 " + a))
    .replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, (m, _a, b) => keep(m, b))
    .replace(/\[\[([^\]]+)\]\]/g, (m, a) => keep(m, a))
    .replace(/\[([^\]]+)\]\((https?:[^)\s]+)\)/g, '<a href="$2">$1</a>')
    .replace(/(^|[\s(])(https?:\/\/[^\s<)]+)/g, '$1<a href="$2">$2</a>');
}

function lineHTML(cls, ind, inner, marker, attrs = "") {
  let style = ind ? ` style="margin-left:${ind * 8}px" data-ind="${ind}"` : "";
  if (marker && marker !== "-") style += ` data-m="${marker}"`;
  const cb = cls.startsWith("task") ? '<span class="cb" contenteditable="false"></span>' : "";
  return `<div class="ln${cls ? " " + cls : ""}"${style}${attrs}>${cb}${inner || "<br>"}</div>`;
}

function linkLineHTML(raw, url, title) {
  return `<div class="ln link" contenteditable="false" data-raw="${esc(raw)}">${linkCardHTML(url, title)}<button class="lx" title="Remove link">${ICON.x}</button></div>`;
}

function imageLineHTML(raw) {
  return `<div class="ln img" contenteditable="false" data-raw="${esc(raw)}">${imageHTML(imageOnly(raw))}<button class="lx" title="Remove image">${ICON.x}</button></div>`;
}

function hrLineHTML(raw) {
  return `<div class="ln hr" contenteditable="false" data-raw="${esc(raw || "---")}"><hr></div>`;
}

/** Shows a note's text: ticked items last, each line knowing its place in the file. */
function fill(body) {
  const lines = body.split("\n");
  const order = doneLastLines(lines);
  ed.innerHTML = toEditor(lines, order);
  order.forEach((line, i) => (ed.children[i].rank = line));
  normalize();
  renumber();
  fillPreviews(ed, onPreview);
}

function toEditor(lines, order) {
  return order
    .map((i) => {
      const ln = lines[i];
      let m;
      const link = linkOnly(ln);
      if (link) return linkLineHTML(ln, link.url, link.title);
      if (imageOnly(ln)) return imageLineHTML(ln);
      if (HR_LINE.test(ln)) return hrLineHTML(ln);
      if ((m = ln.match(/^(\s*)([-*+]) \[( |x|X)\] ?(.*)$/)))
        return lineHTML(m[3] === " " ? "task" : "task done", m[1].length, withChip(m[4], editInline), m[2]);
      if ((m = ln.match(/^(\s*)([-*+]) (.*)$/))) return lineHTML("bul", m[1].length, editInline(m[3]), m[2]);
      if ((m = parseListLine(ln))) return lineHTML("num", m.ind, editInline(m.text), "", ` data-n="${m.num}" data-d="${m.delim}"`);
      if ((m = ln.match(/^(#{1,3}) (.*)$/))) return lineHTML("h" + m[1].length, 0, editInline(m[2]));
      return lineHTML("", 0, editInline(ln));
    })
    .join("");
}

function wrapMark(mark, inner) {
  const m = inner.match(/^(\s*)([\s\S]*?)(\s*)$/);
  return m[2] ? `${m[1]}${mark}${m[2]}${mark}${m[3]}` : inner;
}

function serInline(node) {
  let s = "";
  for (const n of node.childNodes) {
    if (n.nodeType === 3) {
      s += n.nodeValue.replace(/ /g, " ").replace(/​/g, "");
      continue;
    }
    if (n.nodeType !== 1 || n.classList.contains("cb") || n.tagName === "BR") continue;
    if (n.dataset.raw && n.textContent === n.dataset.txt) {
      s += n.dataset.raw;
      continue;
    }
    const inner = serInline(n);
    const w = n.style && n.style.fontWeight;
    switch (n.tagName) {
      case "B": case "STRONG": s += wrapMark("**", inner); break;
      case "I": case "EM": s += wrapMark("*", inner); break;
      case "S": case "STRIKE": case "DEL": s += wrapMark("~~", inner); break;
      case "MARK": s += wrapMark("==", inner); break;
      case "CODE": s += inner ? "`" + inner + "`" : ""; break;
      case "A": {
        const href = n.getAttribute("href") || "";
        s += inner === href || !href ? inner : `[${inner}](${href})`;
        break;
      }
      case "DIV": case "P": s += (s ? " " : "") + inner; break;
      default: s += w === "bold" || +w >= 600 ? wrapMark("**", inner) : inner;
    }
  }
  return s;
}

function kindOf(div) {
  for (const k of ["link", "hr", "img", "task", "bul", "num", "h1", "h2", "h3"]) if (div.classList.contains(k)) return k;
  return "p";
}

/** Lines that are one piece: link cards, dividers and images. */
function isBlock(div) {
  return ["link", "hr", "img"].includes(kindOf(div));
}

function serializeEditor() {
  normalize();
  return inFileOrder()
    .map((div) => {
      const ind = " ".repeat(+div.dataset.ind || 0);
      const mk = div.dataset.m || "-";
      switch (kindOf(div)) {
        case "link":
        case "img": return div.dataset.raw;
        case "hr": return div.dataset.raw || "---";
      }
      const t = serInline(div);
      switch (kindOf(div)) {
        case "task": return `${ind}${mk} [${div.classList.contains("done") ? "x" : " "}] ${t}`;
        case "bul": return `${ind}${mk} ${t}`;
        case "num": return `${ind}${div.dataset.n}${div.dataset.d} ${t}`;
        case "h1": return "# " + t;
        case "h2": return "## " + t;
        case "h3": return "### " + t;
        default: return t;
      }
    })
    .join("\n")
    .replace(/\s+$/, "");
}

function serialize() {
  return source ? src.value.replace(/\s+$/, "") : serializeEditor();
}

/** Keeps the editor as a flat list of line divs, each task line led by its checkbox. */
function normalize() {
  let wrap = null;
  for (const n of [...ed.childNodes]) {
    if (n.nodeType === 1 && (n.tagName === "DIV" || n.tagName === "P")) {
      wrap = null;
      n.classList.add("ln");
      continue;
    }
    if (n.nodeType === 3 && !n.nodeValue.trim() && !wrap) {
      n.remove();
      continue;
    }
    if (!wrap) {
      wrap = document.createElement("div");
      wrap.className = "ln";
      ed.insertBefore(wrap, n);
    }
    wrap.appendChild(n);
  }
  for (const div of ed.children) {
    const kind = kindOf(div);
    if (isBlock(div)) continue;
    const isTask = kind === "task";
    div.querySelectorAll(".cb").forEach((c) => {
      if (!isTask || c !== div.firstChild) c.remove();
    });
    if (isTask && !(div.firstChild && div.firstChild.classList && div.firstChild.classList.contains("cb"))) {
      const c = document.createElement("span");
      c.className = "cb";
      c.contentEditable = "false";
      div.insertBefore(c, div.firstChild);
    }
    if (!div.textContent && !div.querySelector("br")) div.appendChild(document.createElement("br"));
  }
  // Always leave a text line at the end so you can type after a card or divider.
  const last = ed.lastElementChild;
  if (!last || isBlock(last)) {
    ed.insertAdjacentHTML("beforeend", '<div class="ln"><br></div>');
  }
  ed.classList.toggle(
    "empty",
    ed.children.length === 1 && kindOf(ed.firstElementChild) === "p" && !ed.textContent.trim()
  );
}

// ------------------------------------------------------------ list order and numbers (rules in lists.js)

const isList = (kind) => kind === "task" || kind === "bul" || kind === "num";

/** What lists.js wants to know about lines. */
function infoOf(divs) {
  const infos = divs.map((div) => {
    const ind = +div.dataset.ind || 0;
    switch (kindOf(div)) {
      case "task": return { ind, done: div.classList.contains("done") };
      case "bul": return { ind };
      case "num": return { ind, num: +div.dataset.n, delim: div.dataset.d, start: div.dataset.s ? +div.dataset.s : undefined };
      default: return null;
    }
  });
  return (i) => infos[i];
}

/** The lines in the order of the file, where ticked items keep their place. Each line's `rank` is that place. */
function inFileOrder() {
  const divs = [...ed.children];
  const lines = fileOrder(divs.length, infoOf(divs), (i) => divs[i].rank).map((i) => divs[i]);
  lines.forEach((div, i) => (div.rank = i));
  return lines;
}

/** Shows `lines`, given in file order, with the ticked items last. */
function showInOrder(lines) {
  arrange(doneLast(lines.length, infoOf(lines)).map((i) => lines[i]));
}

/** Puts the lines in this order, keeping the selection. */
function arrange(lines) {
  if (lines.every((div, i) => div === ed.children[i])) return;
  const s = getSelection();
  const r = s.rangeCount && ed.contains(s.anchorNode) ? s.getRangeAt(0).cloneRange() : null;
  const at = r && [r.startContainer, r.startOffset, r.endContainer, r.endOffset];
  ed.append(...lines);
  if (at) s.setBaseAndExtent(...at);
}

/** Ticks or unticks an item. It moves to the ticked ones, or back to its place. */
function tick(line) {
  const lines = inFileOrder();
  line.classList.toggle("done");
  showInOrder(lines);
}

function renumber() {
  const divs = [...ed.children];
  listNumbers(divs.length, infoOf(divs)).forEach((x, i) => {
    if (!x) return;
    divs[i].dataset.n = x.num;
    divs[i].dataset.s = x.start;
  });
}

/** Makes a line number `n` of a list (default: the first, or whatever the list below starts at). */
function setNumber(line, n) {
  if (n === undefined) {
    line.dataset.d ||= ".";
    line.dataset.n = 1;
    const divs = [...ed.children];
    n = startFor(divs.length, infoOf(divs), divs.indexOf(line));
  }
  line.dataset.n = line.dataset.s = n;
}

function setIndent(line, ind) {
  line.dataset.ind = ind;
  line.style.marginLeft = ind * 8 + "px";
}

/** Moves a line and what is nested under it to a place from dropPlace or stepPlace. */
function moveRows(from, place) {
  if (!place) return;
  const divs = [...ed.children];
  const info = infoOf(divs);
  const head = divs[from];
  if (info(from)) {
    const by = place.ind - info(from).ind;
    for (let i = from; i < groupEnd(divs.length, info, from); i++) setIndent(divs[i], info(i).ind + by);
  }
  arrange(movedOrder(divs.length, info, from, place.at).map((i) => divs[i]));
  head.rank = undefined; // its place in the file follows from where it is now
  if (kindOf(head) === "num") setNumber(head);
  showInOrder(inFileOrder());
  changed();
}

// ------------------------------------------------------------ undo

// The editor changes lines itself, which the browser's own undo can't follow,
// so it keeps the note's text after each change. Typing on a line counts as one.
let past = [];
let future = [];
let now = null; // { body, rank, offset }: the text, and the caret's line and place in it
let typed = 0; // when something was typed, 0 if the last change was another kind

function snapshot() {
  const body = serializeEditor();
  const line = document.activeElement === ed ? currentLine() : null;
  return { body, rank: line ? line.rank : -1, offset: line ? textBeforeCaret(line).length : 0 };
}

function forget() {
  past = [];
  future = [];
  typed = 0;
  now = snapshot();
}

function remember(typing) {
  const next = snapshot();
  if (now && next.body !== now.body) {
    const same = typing && next.rank === now.rank && Date.now() - typed < 1000;
    if (!same) past.push(now);
    if (past.length > 200) past.shift();
    future = [];
    typed = typing ? Date.now() : 0;
  }
  now = next;
}

function undo(from, to) {
  if (!from.length) return;
  closeSlash();
  to.push(now);
  now = from.pop();
  typed = 0;
  fill(now.body);
  const line = [...ed.children].find((l) => l.rank === now.rank) || ed.lastElementChild;
  caretToOffset(line, now.offset);
  line.scrollIntoView({ block: "nearest" });
  dirty = true;
  saveSoon();
}

ed.addEventListener("beforeinput", (e) => {
  if (e.inputType !== "historyUndo" && e.inputType !== "historyRedo") return;
  e.preventDefault();
  e.inputType === "historyUndo" ? undo(past, future) : undo(future, past);
});

// ------------------------------------------------------------ caret helpers

function currentLine(node) {
  let n = node || (getSelection().rangeCount ? getSelection().anchorNode : null);
  if (n === ed) return ed.children[Math.min(getSelection().anchorOffset, ed.children.length - 1)] || null;
  while (n && n.parentNode !== ed) n = n.parentNode;
  return n && n.nodeType === 1 ? n : null;
}

function selectedLines() {
  const s = getSelection();
  if (!s.rangeCount) return [];
  const r = s.getRangeAt(0);
  const a = currentLine(r.startContainer);
  const b = currentLine(r.endContainer);
  const all = [...ed.children];
  const i = all.indexOf(a);
  const j = all.indexOf(b);
  if (i < 0) return [];
  return all.slice(i, (j < 0 ? i : j) + 1);
}

function placeCaret(node, offset) {
  const r = document.createRange();
  r.setStart(node, offset);
  r.collapse(true);
  const s = getSelection();
  s.removeAllRanges();
  s.addRange(r);
}

function caretToLineStart(line) {
  const idx = line.firstChild && line.firstChild.classList && line.firstChild.classList.contains("cb") ? 1 : 0;
  placeCaret(line, Math.min(idx, line.childNodes.length));
}

function textBeforeCaret(line) {
  const s = getSelection();
  if (!s.rangeCount || !line) return "";
  const r = document.createRange();
  r.setStart(line, 0);
  r.setEnd(s.anchorNode, s.anchorOffset);
  return r.toString().replace(/​/g, "").replace(/ /g, " ");
}

function atLineStart(line) {
  return getSelection().isCollapsed && textBeforeCaret(line) === "";
}

function setKind(line, kind) {
  line.classList.remove("task", "done", "bul", "num", "h1", "h2", "h3");
  if (kind !== "p") line.classList.add(kind);
  if (kind === "num") setNumber(line);
  normalize();
}

/** Deletes the first `n` characters of a line's text (used to remove typed shortcuts). */
function deleteLeading(line, n) {
  const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
  let left = n;
  let t;
  while (left > 0 && (t = walker.nextNode())) {
    const take = Math.min(left, t.nodeValue.length);
    t.nodeValue = t.nodeValue.slice(take);
    left -= take;
  }
}

function newLineAfter(line, kind = "p") {
  const next = document.createElement("div");
  next.className = "ln" + (kind === "p" ? "" : " " + kind);
  next.innerHTML = "<br>";
  line.after(next);
  normalize();
  caretToLineStart(next);
  return next;
}

function changed(typing = false) {
  normalize();
  renumber();
  remember(typing);
  dirty = true;
  saveSoon();
}

// ------------------------------------------------------------ load and save

async function load() {
  id = await invoke("my_note");
  if (!id) return;
  if (id.endsWith("/")) {
    journal = id;
    $("#days").hidden = false;
    $("#mDelTxt").textContent = "Delete this day";
    const info = await invoke("journal_info", { id: journal });
    await showDay(info.start || today(), info);
    if (!note.body.trim()) ed.focus();
    return;
  }
  note = await fetchNote();
  if (!note) return win.close();
  base = { body: note.body, color: note.color };
  show(true);
  if (!note.body.trim()) ed.focus();
}

function show(content) {
  document.body.dataset.c = note.color;
  document.body.classList.toggle("pinned", !!note.pinned);
  const title = journal ? `Journal · ${dayLabel(day)}` : note.title;
  document.title = title;
  $("#ttl").textContent = title;
  const at = parseWhen(note.reminder);
  $("#noteRem").innerHTML = at ? reminderChip(at) : "";
  $("#noteRem").hidden = !at;
  $("#pin").title = note.pinned ? "Unpin" : "Pin: keep on top and first on the board";
  if (content) {
    if (source) src.value = note.body;
    else {
      fill(note.body);
      forget();
    }
  }
}

// A freshly pasted bare link is saved as [Page title](url) once its title is known.
function onPreview(card, p) {
  const line = card.closest(".ln.link");
  if (!line || !line.dataset.fresh || !p.title) return;
  delete line.dataset.fresh;
  line.dataset.raw = `[${p.title.replace(/[[\]]/g, "")}](${card.dataset.url})`;
  changed();
}

function save(finalize = false) {
  dirty = false;
  const body = serialize();
  if (note.missing && !body.trim()) return saving; // a day without text leaves no file
  if (note.missing) {
    note.missing = false;
    dates.add(day);
  }
  const color = note.color;
  note.body = body;
  pending++;
  saves++;
  saving = saving.then(async () => {
    let r = null;
    try {
      r = await invoke("save_note", { id, body, color, base, finalize });
      id = r.id;
      // What this editor holds is now in the file, perhaps merged with an edit
      // made elsewhere. The next save compares with what was sent here, until
      // the merged text is shown.
      base = { body, color };
    } catch (e) {
      dirty = true; // not saved: keep it, and try again with the next edit
      console.error(e);
    }
    pending--;
    if (r && (!sameText(r.body, body) || r.color !== color)) adopt(r);
  });
  return saving;
}

/** Empty lines around a note's text aren't kept in its file. */
function sameText(a, b) {
  const tidy = (s) => s.replace(/^\n+/, "").trimEnd();
  return tidy(a) === tidy(b);
}

/** Shows a version of the note changed elsewhere, unless there is newer typing here (its save merges the two). */
function adopt(n) {
  if (dirty || pending || composing || slash || drag) return;
  const bodyChanged = !sameText(n.body, base.body);
  note = { ...note, ...n };
  base = { body: n.body, color: n.color };
  if (bodyChanged) keepCaret(() => show(true));
  else show(false);
}

/** Runs `redraw`, then puts the caret back on the same line of text. */
function keepCaret(redraw) {
  if (document.activeElement === src) {
    const at = src.selectionStart;
    redraw();
    src.setSelectionRange(at, at);
    return;
  }
  const line = document.activeElement === ed ? currentLine() : null;
  if (!line) return redraw();
  const top = ed.scrollTop;
  const lines = () => [...ed.children];
  const text = line.textContent;
  const nth = lines().slice(0, lines().indexOf(line)).filter((l) => l.textContent === text).length;
  const index = lines().indexOf(line);
  const offset = textBeforeCaret(line).length;
  redraw();
  const same = lines().filter((l) => l.textContent === text);
  const next = same[Math.min(nth, same.length - 1)] || lines()[Math.min(index, lines().length - 1)];
  caretToOffset(next, offset);
  ed.scrollTop = top;
}

function caretToOffset(line, offset) {
  const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
  let left = offset;
  let t;
  let last = null;
  while ((t = walker.nextNode())) {
    last = t;
    if (left <= t.nodeValue.length) break;
    left -= t.nodeValue.length;
  }
  if (last) placeCaret(last, Math.min(left, last.nodeValue.length));
  else caretToLineStart(line);
}
const saveSoon = debounce(() => dirty && save(false), 600);

// ------------------------------------------------------------ a journal's days

/** The day's page, or an empty one that isn't in a file yet. */
async function pageOf(key, info) {
  const n = await invoke("get_note", { id: `${journal}${key}.md` });
  return n || { title: "", body: "", color: info.color, pinned: info.pinned, missing: true };
}

/** Saves the day shown; one left empty isn't kept. */
async function leaveDay() {
  if (dirty) await save(false);
  await saving;
  if (note && !note.missing && !serialize().trim()) {
    await invoke("delete_note", { id, discard: true });
    dates.delete(day);
  }
}

async function showDay(key, info) {
  info = info || (await invoke("journal_info", { id: journal }));
  dates = new Set(info.dates);
  const n = await pageOf(key, info);
  day = key;
  id = `${journal}${key}.md`;
  note = n;
  base = { body: n.body, color: n.color };
  dirty = false;
  $("#dPick").textContent = dayLabel(key);
  $("#dToday").hidden = key === today();
  show(true);
}

let turning = false; // one page turn at a time
async function goToDay(key) {
  if (!journal || turning || key === day) return;
  turning = true;
  ed.contentEditable = "false"; // nothing typed now may land on the other page
  src.readOnly = true;
  closeCal();
  closeSlash();
  try {
    await leaveDay();
    if (!dirty) await showDay(key); // dirty: the save failed, so the text stays here
  } finally {
    ed.contentEditable = "true";
    src.readOnly = false;
    turning = false;
  }
  if (source) return src.focus();
  ed.focus();
  // At the end of the text: focus alone leaves the caret outside any line here.
  const last = ed.lastElementChild;
  if (last.textContent) placeCaret(last, last.childNodes.length);
  else caretToLineStart(last);
}

$("#dPrev").innerHTML = ICON.prev;
$("#dNext").innerHTML = ICON.next;
$("#dPrev").addEventListener("click", () => goToDay(addDays(day, -1)));
$("#dNext").addEventListener("click", () => goToDay(addDays(day, 1)));
$("#dToday").addEventListener("click", () => goToDay(today()));
$("#dPick").addEventListener("click", (e) => {
  e.stopPropagation();
  if ($("#cal").hidden) drawCal(day.slice(0, 7));
  else closeCal();
});
$("#cal").addEventListener("click", (e) => e.stopPropagation());
document.addEventListener("click", closeCal);
document.addEventListener("keydown", (e) => {
  if (!journal) return;
  if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
    e.preventDefault();
    goToDay(addDays(day, e.key === "ArrowLeft" ? -1 : 1));
  } else if (e.key === "Escape") closeCal();
});

function closeCal() {
  $("#cal").hidden = true;
}

/** A month (`2026-12`), with a dot on the days that have a page. */
function drawCal(month) {
  const cal = $("#cal");
  const first = dayDate(`${month}-01`);
  const start = (first.getDay() + 6) % 7; // weeks start on Monday
  const count = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate();
  const turn = (n) => {
    const d = new Date(first.getFullYear(), first.getMonth() + n, 1, 12);
    return () => drawCal(dayKey(d).slice(0, 7));
  };
  const button = (cls, html, title, onclick) =>
    Object.assign(document.createElement("button"), { className: cls, innerHTML: html, title, onclick });
  const head = document.createElement("div");
  head.className = "chead";
  const name = document.createElement("span");
  name.textContent = first.toLocaleDateString(undefined, { month: "long", year: "numeric" });
  head.append(button("db", ICON.prev, "Previous month", turn(-1)), name, button("db", ICON.next, "Next month", turn(1)));
  const grid = document.createElement("div");
  grid.className = "cgrid";
  for (let i = 0; i < 7; i++) {
    const s = document.createElement("span");
    s.textContent = new Date(2024, 0, 1 + i, 12).toLocaleDateString(undefined, { weekday: "narrow" }); // 1 Jan 2024 was a Monday
    grid.append(s);
  }
  for (let d = 1; d <= count; d++) {
    const key = `${month}-${String(d).padStart(2, "0")}`;
    const cls = [dates.has(key) && "has", key === today() && "now", key === day && "on"].filter(Boolean).join(" ");
    const b = button(cls, String(d), dayLabel(key), () => goToDay(key));
    if (d === 1) b.style.gridColumnStart = start + 1;
    grid.append(b);
  }
  cal.replaceChildren(head, grid);
  cal.hidden = false;
}

listen("show-day", (e) => goToDay(e.payload));

// Left open on today, the journal turns to the new day after midnight.
let lastToday = today();
function newDay() {
  const now = today();
  if (now === lastToday) return;
  const wasToday = day === lastToday;
  lastToday = now;
  if (!journal) return;
  if (wasToday && !dirty) goToDay(now);
  else {
    $("#dPick").textContent = dayLabel(day);
    $("#dToday").hidden = day === now;
    show(false);
  }
}
setInterval(newDay, 30000);
window.addEventListener("focus", newDay);

// ------------------------------------------------------------ editing

let composing = false; // an input method is in the middle of a word
for (const el of [ed, src]) {
  el.addEventListener("compositionstart", () => (composing = true));
  el.addEventListener("compositionend", () => (composing = false));
  el.addEventListener("focus", () => document.body.classList.add("editing"));
  el.addEventListener("blur", () => {
    setTimeout(() => {
      if (document.activeElement === ed || document.activeElement === src) return;
      document.body.classList.remove("editing");
      closeSlash();
      const needsName = id && id.split("/").pop().startsWith("Sticky 20") && serialize().trim();
      if (dirty || needsName) save(true);
    }, 150);
  });
}
src.addEventListener("input", () => {
  dirty = true;
  saveSoon();
});

ed.addEventListener("input", (e) => {
  if (e.inputType === "insertText" && e.data) liveMarkdown(e.data);
  changed(true);
  updateSlash();
});

// Checkboxes toggle on click; link cards open; their × removes them.
ed.addEventListener("mousedown", (e) => {
  const cb = e.target.closest(".cb");
  if (cb) {
    e.preventDefault();
    tick(cb.parentElement);
    changed();
    return;
  }
  const lx = e.target.closest(".lx");
  if (lx) {
    e.preventDefault();
    lx.closest(".ln").remove();
    changed();
    return;
  }
  const rem = e.target.closest(".rem");
  if (rem) {
    e.preventDefault();
    e.stopPropagation(); // or the picker closes again
    askReminder(currentLine(rem));
    return;
  }
  const pic = e.target.closest(".ln.img .pic");
  if (pic) {
    e.preventDefault();
    if (e.button === 0 && !pic.classList.contains("missing")) openPic(pic);
    return;
  }
  const card = e.target.closest(".lcard");
  if (card) {
    e.preventDefault();
    T.opener.openUrl(card.dataset.url).catch(() => {});
  }
});

// Inline links open with Ctrl+click (a plain click places the caret).
ed.addEventListener("click", (e) => {
  if (e.ctrlKey) openLink(e);
});
ed.addEventListener("mouseover", (e) => {
  const a = e.target.closest("a");
  if (a) a.title = "Ctrl+click to open";
});

ed.addEventListener("keydown", (e) => {
  if (slashKey(e)) return;
  const line = currentLine();
  if (e.key === "Enter") {
    e.preventDefault();
    splitLine();
    return;
  }
  if (e.key === "Backspace" && line && ["task", "bul", "num", "h1", "h2", "h3"].includes(kindOf(line)) && atLineStart(line)) {
    e.preventDefault(); // first Backspace drops the checkbox/bullet/heading, like Keep
    setKind(line, "p");
    caretToLineStart(line);
    changed();
    return;
  }
  if (e.key === "Backspace" && line && atLineStart(line)) {
    const prev = line.previousElementSibling;
    if (prev && (isBlock(prev))) {
      e.preventDefault(); // remove the card/divider above in one go
      prev.remove();
      changed();
      return;
    }
  }
  if (e.key === "Tab" && line && isList(kindOf(line))) {
    e.preventDefault();
    const divs = [...ed.children];
    const info = infoOf(divs);
    const i = divs.indexOf(line);
    const by = indentTo(divs.length, info, i, e.shiftKey ? -1 : 1) - info(i).ind;
    if (!by) return;
    for (let j = i; j < groupEnd(divs.length, info, i); j++) setIndent(divs[j], info(j).ind + by);
    if (kindOf(line) === "num") setNumber(line);
    changed();
    return;
  }
  if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && line) {
    e.preventDefault();
    const divs = [...ed.children];
    const i = divs.indexOf(line);
    if (movable(line)) moveRows(i, stepPlace(divs.length, infoOf(divs), i, e.key === "ArrowUp" ? -1 : 1));
    line.scrollIntoView({ block: "nearest" });
    return;
  }
  const k = e.key.toLowerCase();
  if ((e.ctrlKey || e.metaKey) && !e.altKey && (k === "z" || k === "y")) {
    e.preventDefault();
    k === "z" && !e.shiftKey ? undo(past, future) : undo(future, past);
  }
});

function splitLine() {
  const s = getSelection();
  if (!s.rangeCount) return;
  const r = s.getRangeAt(0);
  if (!r.collapsed) r.deleteContents();
  const line = currentLine(r.startContainer);
  if (!line) return;
  const kind = kindOf(line);
  if (isBlock(line)) {
    newLineAfter(line);
    changed();
    return;
  }
  if (isList(kind) && !serInline(line).trim()) {
    setKind(line, "p"); // Enter on an empty item ends the list
    caretToLineStart(line);
    changed();
    return;
  }
  const tail = document.createRange();
  tail.setStart(r.startContainer, r.startOffset);
  tail.setEnd(line, line.childNodes.length);
  const frag = tail.extractContents();
  const next = document.createElement("div");
  next.className = "ln" + (isList(kind) ? " " + kind : "");
  // The rest of a ticked item stays ticked; a new item is still to do.
  const wasDone = line.classList.contains("done");
  for (const k of ["m", "n", "d", "s"]) if (line.dataset[k]) next.dataset[k] = line.dataset[k];
  if (line.rank !== undefined) next.rank = line.rank + 0.5;
  if (line.dataset.ind) {
    next.dataset.ind = line.dataset.ind;
    next.style.marginLeft = line.style.marginLeft;
  }
  next.appendChild(frag);
  next.querySelectorAll(".cb").forEach((c) => c.remove());
  // The reminder after an item's text stays with that item, not with the new one.
  const rem = next.querySelector(".rem");
  if (rem && serInline(line).trim()) {
    line.append(/\s$/.test(line.textContent) ? "" : " ", rem);
    if (!next.textContent.trim()) next.innerHTML = "<br>";
  }
  if (wasDone && next.textContent.trim()) next.classList.add("done");
  line.after(next);
  normalize();
  caretToLineStart(next);
  if (wasDone) showInOrder(inFileOrder());
  next.scrollIntoView({ block: "nearest" });
  changed();
}

// ------------------------------------------------------------ photos and drawings

/** Puts image lines after the line `at`, taking its place when it is empty. */
function insertImages(lines, at) {
  if (!lines.length) return;
  if (source) {
    src.setRangeText(lines.join("\n") + "\n", src.selectionStart, src.selectionEnd, "end");
    dirty = true;
    return saveSoon();
  }
  let line = at && at.parentNode === ed ? at : ed.lastElementChild;
  const empty = kindOf(line) === "p" && !serInline(line).trim() ? line : null;
  for (const raw of lines) {
    line.insertAdjacentHTML("afterend", imageLineHTML(raw));
    line = line.nextElementSibling;
  }
  if (empty) empty.remove();
  const next = line.nextElementSibling;
  caretToLineStart(next && kindOf(next) === "p" ? next : newLineAfter(line));
  changed();
}

function say(e) {
  console.error(e);
  alert(e.message || String(e));
}

async function insertPhotos(files) {
  const at = source ? null : currentLine();
  try {
    insertImages(await addPhotos(files), at);
  } catch (e) {
    say(e);
  }
}

/** Opens the drawing board, in a window large enough to draw in. */
async function draw(oldFile) {
  const small = innerWidth < 560 || innerHeight < 520;
  const was = [innerWidth, innerHeight];
  const size = (w, h) => win.setSize(new T.window.LogicalSize(w, h)).catch(() => {});
  if (small) await size(Math.max(was[0], 560), Math.max(was[1], 520));
  try {
    return await drawLine(oldFile);
  } finally {
    if (small) await size(...was);
  }
}

async function insertDrawing() {
  const at = source ? null : currentLine();
  try {
    const raw = await draw();
    if (raw) insertImages([raw], at);
  } catch (e) {
    say(e);
  }
}

/** A click on an image: a drawing opens to be edited, a photo in the system's viewer. */
async function openPic(pic) {
  const line = pic.closest(".ln");
  const file = pic.dataset.file;
  if (!file) return;
  try {
    if (!/\.svg$/i.test(file) || !(await invoke("read_drawing", { name: file }))) {
      return await invoke("open_image", { name: file });
    }
    const was = line.dataset.raw;
    const raw = await draw(file);
    if (raw === null) return;
    // The editor may have been redrawn meanwhile, by a change made elsewhere.
    const now = [...ed.children].find((l) => l === line) || [...ed.children].find((l) => l.dataset.raw === was);
    if (raw && now) now.outerHTML = imageLineHTML(raw);
    else if (raw) return insertImages([raw]);
    else if (now) now.remove();
    changed();
  } catch (e) {
    say(e);
  }
}
$("#photoBtn").addEventListener("click", () => choosePhotos(insertPhotos));
$("#drawBtn").addEventListener("click", insertDrawing);

document.addEventListener("dragover", (e) => {
  if ([...e.dataTransfer.types].includes("Files")) e.preventDefault();
});
document.addEventListener("drop", (e) => {
  if (!e.dataTransfer.files.length) return; // text, moved within the editor
  e.preventDefault(); // or the sticky would show the file instead of the note
  const files = imageFiles(e.dataTransfer);
  const line = e.target.closest && e.target.closest(".ln");
  if (line && !source) caretToLineStart(line);
  if (files.length) insertPhotos(files);
});
src.addEventListener("paste", (e) => {
  const files = imageFiles(e.clipboardData);
  if (!files.length) return pastedPicture(e.clipboardData, insertPhotos);
  e.preventDefault();
  insertPhotos(files);
});

function insertLinkCard(url) {
  const line = currentLine() || ed.lastElementChild;
  const html = linkLineHTML(url, url, "");
  let card;
  if (line && kindOf(line) === "p" && !serInline(line).trim()) {
    line.insertAdjacentHTML("afterend", html);
    card = line.nextElementSibling;
    line.remove();
  } else if (line) {
    line.insertAdjacentHTML("afterend", html);
    card = line.nextElementSibling;
  } else {
    ed.insertAdjacentHTML("beforeend", html);
    card = ed.lastElementChild;
  }
  card.dataset.fresh = "1";
  const after = card.nextElementSibling && kindOf(card.nextElementSibling) === "p" ? card.nextElementSibling : newLineAfter(card);
  normalize();
  caretToLineStart(after);
  fillPreviews(ed, onPreview);
  changed();
}

ed.addEventListener("paste", (e) => {
  e.preventDefault();
  // Text copied from a web page or document can come with a picture of itself.
  const files = imageFiles(e.clipboardData);
  if (files.length && !e.clipboardData.getData("text/plain").trim()) return insertPhotos(files);
  pastedPicture(e.clipboardData, insertPhotos);
  const text = (e.clipboardData.getData("text/plain") || "").replace(/\r\n/g, "\n");
  const single = text.trim();
  if (/^https?:\/\/\S+$/.test(single)) {
    insertLinkCard(single);
    return;
  }
  text.split("\n").forEach((part, i) => {
    if (i) splitLine();
    if (part) document.execCommand("insertText", false, part);
  });
  changed();
});

// ------------------------------------------------------------ dragging rows

const grip = $("#grip");
const dropAt = $("#dropAt");
let gripLine = null; // the row the grip is beside
let drag = null; // { from, group, x, y, dx, dy, place, timer }

/** Ticked items stay below the others, so they are not moved by hand; an empty line has nothing to hold. */
function movable(line) {
  const kind = kindOf(line);
  return kind === "p" ? !!line.textContent.trim() : !line.classList.contains("done");
}

function showGrip(line) {
  gripLine = line && movable(line) ? line : null;
  grip.hidden = !gripLine;
  if (!gripLine) return;
  const r = line.getBoundingClientRect();
  grip.style.left = r.left - 17 + "px";
  grip.style.top = r.top + (kindOf(line) === "hr" ? -5 : kindOf(line) === "link" ? 8 : 0) + "px";
}

document.addEventListener("mousemove", (e) => {
  if (drag || e.buttons) return;
  const box = ed.getBoundingClientRect();
  const inside = !source && e.clientX >= box.left && e.clientX <= box.right && e.clientY >= box.top && e.clientY < box.bottom;
  showGrip(inside && $("#menu").hidden ? lineAt(e.clientY) : null);
});
document.documentElement.addEventListener("mouseleave", () => drag || showGrip(null));
ed.addEventListener("scroll", () => drag || showGrip(null));
ed.addEventListener("input", () => showGrip(null));

function lineAt(y) {
  return [...ed.children].find((l) => {
    const r = l.getBoundingClientRect();
    return y >= r.top && y < r.bottom;
  });
}

grip.addEventListener("pointerdown", (e) => {
  if (e.button !== 0 || !gripLine) return;
  e.preventDefault(); // the caret stays where it is
  grip.setPointerCapture(e.pointerId);
  const divs = [...ed.children];
  const from = divs.indexOf(gripLine);
  if (from < 0) return;
  const group = divs.slice(from, groupEnd(divs.length, infoOf(divs), from));
  drag = { from, group, x: e.clientX, y: e.clientY, scroll: ed.scrollTop, dx: 0, dy: 0, place: null };
  group.forEach((l) => l.classList.add("held"));
  document.body.classList.add("dragging");
  // Near the top or bottom edge the note scrolls along.
  drag.timer = setInterval(() => {
    const box = ed.getBoundingClientRect();
    const y = drag.y + drag.dy;
    const by = y < box.top + 24 ? -8 : y > box.bottom - 24 ? 8 : 0;
    const was = ed.scrollTop;
    ed.scrollTop += by;
    if (ed.scrollTop !== was) dragTo();
  }, 16);
});

grip.addEventListener("pointermove", (e) => {
  if (!drag) return;
  drag.dx = e.clientX - drag.x;
  drag.dy = e.clientY - drag.y;
  dragTo();
});

/** Moves the held rows with the mouse and shows where they would land. */
function dragTo() {
  const { from, group, dx, dy } = drag;
  const box = ed.getBoundingClientRect();
  const shift = dy + ed.scrollTop - drag.scroll;
  group.forEach((l) => (l.style.transform = `translate(${dx}px, ${shift}px)`));
  grip.style.top = drag.y + dy - 11 + "px";
  const divs = [...ed.children];
  const info = infoOf(divs);
  // offsetTop leaves out the transform, so the held rows count where they came from.
  const y = drag.y + dy - box.top + ed.scrollTop;
  let slot = divs.findIndex((l) => y < l.offsetTop + l.offsetHeight / 2);
  if (slot < 0) slot = divs.length;
  // The empty line kept at the end is not a place to drop below.
  while (slot > 0 && slot === divs.length && kindOf(divs[slot - 1]) === "p" && !divs[slot - 1].textContent.trim()) slot--;
  const ind = info(from) ? info(from).ind : 0;
  drag.place = dropPlace(divs.length, info, from, slot, ind + dx / 8);
  dropAt.hidden = !drag.place;
  if (!drag.place) return;
  const rest = divs.filter((l) => !group.includes(l));
  const next = rest[drag.place.at];
  const prev = rest[drag.place.at - 1];
  const top = next ? next.offsetTop : prev.offsetTop + prev.offsetHeight;
  const left = box.left + 18 + drag.place.ind * 8;
  dropAt.style.left = left + "px";
  dropAt.style.width = Math.max(20, box.right - 14 - left) + "px";
  dropAt.style.top = Math.min(box.bottom - 2, Math.max(box.top, box.top + top - ed.scrollTop - 1)) + "px";
}

function endDrag(drop) {
  if (!drag) return;
  const { from, group, place, timer } = drag;
  clearInterval(timer);
  drag = null;
  group.forEach((l) => {
    l.classList.remove("held");
    l.style.transform = "";
  });
  document.body.classList.remove("dragging");
  dropAt.hidden = true;
  showGrip(null);
  if (drop) moveRows(from, place);
  reload(); // a change made elsewhere meanwhile waited for this
}
grip.addEventListener("pointerup", () => endDrag(true));
grip.addEventListener("pointercancel", () => endDrag(false));
document.addEventListener("keydown", (e) => {
  if (drag && e.key === "Escape") endDrag(false);
});

// ------------------------------------------------------------ live Markdown

const INLINE_RULES = [
  [/(\*\*|__)([^*_\s](?:[^*_]*?[^*_\s])?)\1$/, "B"],
  [/~~([^~\s](?:[^~]*?[^~\s])?)~~$/, "S"],
  [/==([^=\s](?:[^=]*?[^=\s])?)==$/, "MARK"],
  [/`([^`]+)`$/, "CODE"],
  [/(?:^|[^*\w])\*([^*\s](?:[^*]*?[^*\s])?)\*$/, "I"],
];

function liveMarkdown(typed) {
  const s = getSelection();
  if (!s.rangeCount || !s.isCollapsed) return;
  const line = currentLine();
  if (!line) return;
  const kind = kindOf(line);
  const before = textBeforeCaret(line);

  // Block shortcuts, typed at the start of a line.
  if (typed === " ") {
    let m;
    if ((kind === "p" || kind === "bul") && (m = before.match(/^(?:[-*+] )?\[( |x|X)?\] $/))) {
      deleteLeading(line, before.length);
      setKind(line, "task");
      if (m[1] && m[1] !== " ") line.classList.add("done");
      return caretToLineStart(line);
    }
    if (kind !== "p") return;
    if ((m = before.match(/^(#{1,3}) $/))) {
      deleteLeading(line, before.length);
      setKind(line, "h" + m[1].length);
      return caretToLineStart(line);
    }
    if ((m = before.match(/^([-*+]) $/))) {
      deleteLeading(line, before.length);
      setKind(line, "bul");
      if (m[1] !== "-") line.dataset.m = m[1];
      return caretToLineStart(line);
    }
    if ((m = before.match(/^(\d{1,9})([.)]) $/))) {
      deleteLeading(line, before.length);
      line.dataset.d = m[2];
      setKind(line, "num");
      setNumber(line, +m[1]);
      return caretToLineStart(line);
    }
    return;
  }
  if (typed === "-" && kind === "p" && serInline(line) === "---") {
    line.insertAdjacentHTML("afterend", hrLineHTML("---"));
    const hr = line.nextElementSibling;
    line.remove();
    newLineAfter(hr);
    return;
  }

  // Inline marks: **bold**, *italic*, ~~strike~~, ==highlight==, `code`.
  if (!"*_~=`".includes(typed)) return;
  const node = s.anchorNode;
  if (!node || node.nodeType !== 3) return;
  const upto = node.nodeValue.slice(0, s.anchorOffset);
  for (const [re, tag] of INLINE_RULES) {
    const m = upto.match(re);
    if (!m) continue;
    const full = m[0].replace(/^[^*`~=_]/, ""); // drop the guard char of the italic rule
    const inner = m[m.length - 1];
    const start = s.anchorOffset - full.length;
    const r = document.createRange();
    r.setStart(node, start);
    r.setEnd(node, s.anchorOffset);
    r.deleteContents();
    const el = document.createElement(tag);
    el.textContent = inner;
    r.insertNode(el);
    const after = document.createTextNode("​"); // step out of the mark
    el.after(after);
    placeCaret(after, 1);
    return;
  }
}

// ------------------------------------------------------------ slash menu

const SLASH_ITEMS = [
  { k: "p", label: "Text", hint: "Plain text" },
  { k: "h1", label: "Heading 1", hint: "#" },
  { k: "h2", label: "Heading 2", hint: "##" },
  { k: "h3", label: "Heading 3", hint: "###" },
  { k: "bul", label: "Bulleted list", hint: "-" },
  { k: "num", label: "Numbered list", hint: "1." },
  { k: "task", label: "Checklist", hint: "[ ]" },
  { k: "hr", label: "Divider", hint: "---" },
  { k: "photo", label: "Image", hint: "From a file" },
  { k: "draw", label: "Drawing", hint: "Pen" },
  { k: "source", label: "Markdown source", hint: "Edit raw Markdown" },
];
let slash = null; // { line, items, index }

function updateSlash() {
  const line = currentLine();
  const before = line ? textBeforeCaret(line) : "";
  const m = line && kindOf(line) === "p" && before.match(/^\/([\w ]{0,20})$/);
  if (!m || serInline(line).replace(/​/g, "") !== before) return closeSlash();
  const q = m[1].trim().toLowerCase();
  const items = SLASH_ITEMS.filter((it) => it.label.toLowerCase().includes(q));
  if (!items.length) return closeSlash();
  slash = { line, items, index: slash && slash.line === line ? Math.min(slash.index, items.length - 1) : 0 };
  drawSlash();
}

function drawSlash() {
  const box = $("#slash");
  box.replaceChildren(
    ...slash.items.map((it, i) => {
      const b = document.createElement("button");
      b.className = "si-item" + (i === slash.index ? " on" : "");
      b.innerHTML = `<span>${esc(it.label)}</span><small>${esc(it.hint)}</small>`;
      b.addEventListener("mousedown", (e) => {
        e.preventDefault();
        applySlash(it);
      });
      return b;
    })
  );
  box.hidden = false;
  const s = getSelection();
  const rect = s.rangeCount ? s.getRangeAt(0).getBoundingClientRect() : slash.line.getBoundingClientRect();
  const lr = slash.line.getBoundingClientRect();
  const top = (rect.bottom || lr.bottom) + 4;
  box.style.left = Math.min(Math.max(8, rect.left || lr.left), innerWidth - box.offsetWidth - 8) + "px";
  box.style.top = (top + box.offsetHeight > innerHeight ? Math.max(40, lr.top - box.offsetHeight - 4) : top) + "px";
  box.querySelector(".on")?.scrollIntoView({ block: "nearest" });
}

function closeSlash() {
  slash = null;
  $("#slash").hidden = true;
}

function slashKey(e) {
  if (!slash) return false;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const n = slash.items.length;
    slash.index = (slash.index + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    drawSlash();
    return true;
  }
  if (e.key === "Enter" || e.key === "Tab") {
    e.preventDefault();
    applySlash(slash.items[slash.index]);
    return true;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    closeSlash();
    return true;
  }
  return false;
}

function applySlash(item) {
  const line = slash.line;
  closeSlash();
  line.innerHTML = "<br>";
  if (item.k === "hr") {
    line.insertAdjacentHTML("afterend", hrLineHTML("---"));
    const hr = line.nextElementSibling;
    line.remove();
    newLineAfter(hr);
  } else if (item.k === "photo" || item.k === "draw") {
    normalize();
    caretToLineStart(line);
    if (item.k === "photo") choosePhotos(insertPhotos);
    else insertDrawing();
    return;
  } else if (item.k === "source") {
    normalize();
    toggleSource(true);
    return;
  } else {
    setKind(line, item.k);
    caretToLineStart(line);
  }
  changed();
}

// ------------------------------------------------------------ format bar

function toggleMark() {
  if (source) return;
  const s = getSelection();
  if (!s.rangeCount) return;
  const r = s.getRangeAt(0);
  const host = (r.startContainer.nodeType === 1 ? r.startContainer : r.startContainer.parentElement).closest("mark");
  // Every highlight the selection touches (or sits inside) is removed;
  // only when there is none is a new one added. This makes the button a toggle.
  const hit = [...ed.querySelectorAll("mark")].filter((m) => r.intersectsNode(m));
  if (host && ed.contains(host) && !hit.includes(host)) hit.push(host);
  if (hit.length) {
    // Unwrap, then select exactly the text that was highlighted so the
    // next press toggles it back on.
    const line = currentLine(hit[0]);
    const off = (node, o) => {
      const pre = document.createRange();
      pre.setStart(line, 0);
      pre.setEnd(node, o);
      return pre.toString().length;
    };
    const a = off(hit[0], 0);
    const last = hit[hit.length - 1];
    const b = off(last, last.childNodes.length);
    hit.forEach((m) => m.replaceWith(...m.childNodes));
    line.normalize(); // merge the text nodes the highlight split
    // Re-select the same characters inside text nodes, so the next press highlights them again.
    const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    const sel = document.createRange();
    let pos = 0, t, started = false;
    while ((t = walker.nextNode())) {
      const len = t.nodeValue.length;
      if (!started && a <= pos + len) { sel.setStart(t, a - pos); started = true; }
      if (started && b <= pos + len) { sel.setEnd(t, b - pos); break; }
      pos += len;
    }
    if (started) {
      s.removeAllRanges();
      s.addRange(sel);
    }
    return changed();
  } else if (!r.collapsed && currentLine(r.startContainer) === currentLine(r.endContainer)) {
    const m = document.createElement("mark");
    m.appendChild(r.extractContents());
    m.querySelectorAll("mark").forEach((x) => x.replaceWith(...x.childNodes));
    r.insertNode(m);
    const sel = document.createRange();
    sel.selectNodeContents(m);
    s.removeAllRanges();
    s.addRange(sel);
  }
  changed();
}

function toggleKind(kind) {
  if (source) return;
  const lines = selectedLines().filter((l) => !isBlock(l));
  if (!lines.length) return;
  const all = lines.every((l) => kindOf(l) === kind);
  // From the bottom up, so that numbers can follow the list below.
  lines.reverse().forEach((l) => setKind(l, all ? "p" : kind));
  changed();
}

function toggleSource(force) {
  const next = force === undefined ? !source : force;
  if (next === source) return;
  if (next) {
    src.value = serializeEditor();
    source = true;
    ed.hidden = true;
    src.hidden = false;
    src.focus();
  } else {
    const body = src.value.replace(/\s+$/, "");
    source = false;
    fill(body);
    remember();
    src.hidden = true;
    ed.hidden = false;
    ed.focus();
  }
  document.body.classList.toggle("source", source);
  $("#srcBtn").classList.toggle("on", source);
}

$("#fmt").addEventListener("mousedown", (e) => e.preventDefault());
$("#fmt").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  if (b.id === "srcBtn") return toggleSource();
  if (b.id === "photoBtn" || b.id === "drawBtn") return;
  if (source) return;
  if ("remind" in b.dataset) askReminder(currentLine());
  else if (b.dataset.cmd === "mark") toggleMark();
  else if (b.dataset.cmd) {
    document.execCommand(b.dataset.cmd);
    changed();
  } else if (b.dataset.kind) toggleKind(b.dataset.kind);
});

// ------------------------------------------------------------ reminders

/** Picks the reminder of the checklist item on `line`, or else of the whole note. */
function askReminder(line) {
  if (note.missing && !serialize().trim()) return toggleMenu(false); // an empty day has no file to put it in
  const text = line && kindOf(line) === "task" ? serInline(line) : "";
  const r = itemReminder(text);
  const item = (r ? r.before + r.after : text).trim();
  const box = $("#remind");
  const form = reminderForm(
    item ? `Remind me: ${item}` : "Remind me of this note",
    item ? r && r.at : parseWhen(note.reminder),
    async (at) => {
      box.hidden = true;
      if (item) return setItemReminder(line, text, at);
      if (dirty) await save(false);
      await saving;
      await invoke("set_reminder", { id, at: at ? whenText(at) : null });
      note.reminder = at && whenText(at);
      show(false);
    }
  );
  toggleMenu(false);
  box.replaceChildren(form);
  box.hidden = false;
}

function setItemReminder(line, text, at) {
  // The editor may have been redrawn meanwhile, with a change made elsewhere.
  if (!line.isConnected) line = [...ed.children].find((l) => kindOf(l) === "task" && serInline(l) === text);
  if (!line) return;
  line.innerHTML = withChip(withReminder(serInline(line), at), editInline);
  changed();
}

$("#mRemind").addEventListener("click", () => askReminder(null));
$("#noteRem").addEventListener("click", (e) => {
  e.stopPropagation();
  askReminder(null);
});
document.addEventListener("mousedown", (e) => {
  if (!$("#remind").hidden && !$("#remind").contains(e.target)) $("#remind").hidden = true;
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") $("#remind").hidden = true;
});

// ------------------------------------------------------------ title bar

// Drag the window from anywhere on the bar except its buttons; double-click rolls it up.
$("#bar").addEventListener("mousedown", (e) => {
  if (e.button !== 0 || e.target.closest("button")) return;
  if (e.detail === 2) {
    toggleCollapse();
    return;
  }
  invoke("start_drag").catch(() => {}); // not win.startDragging(): see start_drag
});

async function toggleCollapse(force) {
  collapsed = force === undefined ? !collapsed : force;
  document.body.classList.toggle("collapsed", collapsed);
  $("#min").innerHTML = collapsed ? ICON.expand : ICON.min;
  $("#min").title = collapsed ? "Expand" : "Minimize to title bar";
  if (collapsed) {
    toggleMenu(false);
    closeSlash();
  }
  await invoke("set_collapsed", { collapsed });
  if (!collapsed) (source ? src : ed).focus();
}
$("#min").addEventListener("click", () => toggleCollapse());

$("#pin").addEventListener("click", async () => {
  if (dirty) await save(false);
  await saving;
  if (journal && !dates.size) return; // nothing to pin yet
  note.pinned = !note.pinned;
  show(false);
  // A journal is pinned as a whole, whatever day is shown.
  await invoke("set_pinned", { id: journal || id, pinned: note.pinned });
});

$("#add").addEventListener("click", () => invoke("new_sticky", { color: note ? note.color : "yellow", folder: projectOf(journal || id) }));

/** The project a note or journal is in; empty when in none. */
const projectOf = (x) => (x || "").replace(/\/$/, "").split("/").slice(0, -1).join("/");

async function closeSticky() {
  if (journal) {
    await leaveDay();
    if (!dirty) win.close();
    return;
  }
  if (dirty) await save(true);
  await saving;
  if (note && !serialize().trim()) {
    await invoke("delete_note", { id, discard: true }); // empty notes aren't kept
    return;
  }
  win.close();
}
$("#close").addEventListener("click", closeSticky);

function toggleMenu(force) {
  const m = $("#menu");
  m.hidden = force === undefined ? !m.hidden : !force;
  document.body.classList.toggle("menu-open", !m.hidden);
  if (!m.hidden) {
    $("#sw").replaceChildren(
      swatches(note.color, (c) => {
        note.color = c;
        show(false);
        toggleMenu(false);
        save(false);
      })
    );
  }
}
$("#more").addEventListener("click", (e) => {
  e.stopPropagation();
  toggleMenu();
});
$("#menu").addEventListener("mousedown", (e) => e.preventDefault());
document.addEventListener("click", (e) => {
  if (!$("#menu").hidden && !$("#menu").contains(e.target) && !e.target.closest("#more")) toggleMenu(false);
});
$("#mList").addEventListener("click", () => {
  toggleMenu(false);
  invoke("show_notes_list");
});
for (const s of SHARE) {
  const b = document.createElement("button");
  b.className = "mi";
  b.innerHTML = `<span class="ic">${ICON[s.icon]}</span><span>${s.label}</span>`;
  b.addEventListener("click", async () => {
    const label = b.lastChild;
    try {
      const body = serialize(); // also what isn't saved yet
      if (s.icon === "folder" && dirty) await save(false);
      await s.run({ id, body });
      if (s.done) {
        label.textContent = s.done;
        await new Promise((r) => setTimeout(r, 700));
      }
      toggleMenu(false);
      label.textContent = s.label;
    } catch (err) {
      label.textContent = String(err);
    }
  });
  $("#mShare").appendChild(b);
}
$("#mDel").addEventListener("click", async () => {
  toggleMenu(false);
  if (dirty) await save(false);
  await saving;
  if (journal) {
    if (!note.missing) await invoke("delete_note", { id }); // this day only
    return showDay(day);
  }
  await invoke("delete_note", { id }); // goes to Trash; restore it from the notes list
});

document.addEventListener("keydown", (e) => {
  if (!e.ctrlKey) return;
  const k = e.key.toLowerCase();
  const map = {
    n: () => $("#add").click(),
    w: closeSticky,
    t: () => { if (!source) { document.execCommand("strikeThrough"); changed(); } },
    h: toggleMark,
    l: () => toggleKind("task"),
    m: () => toggleSource(),
    u: () => {},
  };
  if (map[k]) {
    e.preventDefault();
    map[k]();
  }
});

// ------------------------------------------------------------ outside changes

/** Reads the note, also when it was renamed or moved since. */
async function fetchNote() {
  const n = await invoke("get_note", { id });
  if (n) return n;
  const nid = await invoke("my_note");
  if (!nid || nid === id) return n;
  id = nid;
  return invoke("get_note", { id });
}

const reload = debounce(async () => {
  if (!id || dirty) return;
  await saving;
  const before = saves;
  if (journal) return reloadDay(before);
  const n = await fetchNote();
  if (dirty || saves !== before) return; // edited meanwhile: the save merges
  if (!n) return document.activeElement === ed || document.activeElement === src ? undefined : win.close();
  adopt(n);
}, 300);
async function reloadDay(before) {
  if (turning) return;
  journal = (await invoke("my_note")) || journal; // its project may have been renamed
  const at = day;
  const info = await invoke("journal_info", { id: journal });
  const n = await pageOf(at, info);
  if (dirty || saves !== before || turning || day !== at) return;
  id = `${journal}${day}.md`;
  dates = new Set(info.dates);
  if (n.missing && note.missing) return;
  adopt({ missing: false, ...n });
}
listen("notes-changed", reload);
window.addEventListener("focus", reload);

load();
