// Reminders: `⏰ 2026-12-30 18:00` after a checklist item's text, or
// `reminder:` in a note's frontmatter. Reading, showing and choosing them.

const REMINDER = /[ ]*⏰\uFE0F?[ ]*(\d{4}-\d{2}-\d{2})[ T](\d{2}:\d{2})(?!\d)/;

const two = (n) => String(n).padStart(2, "0");
const dayText = (d) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
const timeText = (d) => `${two(d.getHours())}:${two(d.getMinutes())}`;
/** As it is written in a note: 2026-12-30 18:00. */
const whenText = (d) => `${dayText(d)} ${timeText(d)}`;

/** Reads `2026-12-30 18:00` (or with a T) as local time; null when it isn't a time. */
function parseWhen(s) {
  const m = /^\s*["']?(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})/.exec(s || "");
  if (!m) return null;
  const [y, mo, d, h, mi] = m.slice(1).map(Number);
  const t = new Date(y, mo - 1, d, h, mi);
  return t.getMonth() === mo - 1 && t.getDate() === d && h < 24 && mi < 60 ? t : null;
}

/** "Today, 18:00", "Tomorrow, 08:00", "2 Jan, 09:00". */
function whenLabel(t) {
  const now = new Date();
  const day = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const days = Math.round((day(t) - day(now)) / 86400000);
  const near = { "-1": "Yesterday", 0: "Today", 1: "Tomorrow" }[days];
  const year = t.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const date = near || t.toLocaleDateString(undefined, { day: "numeric", month: "short", year });
  return `${date}, ${t.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}`;
}

/** The reminder in an item's text: { at, raw, before, after }, or null. */
function itemReminder(text) {
  const m = REMINDER.exec(text);
  const at = m && parseWhen(`${m[1]} ${m[2]}`);
  return at ? { at, raw: m[0].trimStart(), before: text.slice(0, m.index), after: text.slice(m.index + m[0].length) } : null;
}

/** An item's text with its reminder set, or removed when `at` is null. */
function withReminder(text, at) {
  const r = itemReminder(text);
  const chip = at ? ` ⏰ ${whenText(at)}` : "";
  return r ? r.before + chip + r.after : text.trimEnd() + chip;
}

/** `raw`: the text the chip stands for in the note. */
function reminderChip(at, raw = "") {
  const label = esc(whenLabel(at));
  const past = at <= new Date() ? " past" : "";
  return `<span class="rem${past}" contenteditable="false" title="Reminder" data-raw="${esc(raw)}" data-txt="${label}">${label}</span>`;
}

/** An item's text as HTML, with its reminder as a chip. `inlineFn` renders the rest. */
function withChip(text, inlineFn) {
  const r = itemReminder(text);
  return r ? `${inlineFn(r.before)} ${reminderChip(r.at, r.raw)}${inlineFn(r.after)}` : inlineFn(text);
}

/** Keep's quick choices, and a date and time. `onPick` gets a Date, or null to remove. */
function reminderForm(title, current, onPick) {
  const box = document.createElement("div");
  box.className = "remform";
  const at = (days, h) => {
    const d = new Date();
    return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, h);
  };
  const toMonday = (8 - new Date().getDay()) % 7 || 7;
  const quick = [["Later today", at(0, 18)], ["Tomorrow", at(1, 8)], ["Next week", at(toMonday, 8)]].filter(([, t]) => t > new Date());
  const start = current && current > new Date() ? current : quick[0][1];
  box.innerHTML = `
    <div class="remtitle">${esc(title)}</div>
    ${quick.map(([l, t], i) => `<button type="button" class="mi" data-q="${i}"><span>${l}</span><small>${esc(whenLabel(t))}</small></button>`).join("")}
    <div class="remrow">
      <input type="date" aria-label="Date" placeholder="YYYY-MM-DD" value="${dayText(start)}" />
      <input type="time" aria-label="Time" placeholder="HH:MM" value="${timeText(start)}" />
      <button type="button" class="remset">Set</button>
    </div>
    <div class="remerr" hidden></div>
    ${current ? '<button type="button" class="mi remdel">Remove reminder</button>' : ""}`;
  const [date, time] = box.querySelectorAll("input");
  const set = () => {
    const t = parseWhen(`${date.value.trim()} ${time.value.trim().padStart(5, "0")}`);
    const err = box.querySelector(".remerr");
    err.textContent = !t ? "Enter a date like 2026-12-30 and a time like 18:00." : "Pick a time that is still to come.";
    err.hidden = !!t && t > new Date();
    if (err.hidden) onPick(t);
  };
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.q) onPick(quick[b.dataset.q][1]);
    else if (b.classList.contains("remset")) set();
    else onPick(null);
  });
  box.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.target.tagName !== "INPUT") return;
    e.preventDefault();
    set();
  });
  return box;
}
