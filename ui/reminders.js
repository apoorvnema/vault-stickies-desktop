// The reminders that are due. Each stays until it is answered here, or on
// another device and synced.
const SNOOZE = [
  ["10 minutes", () => new Date(Date.now() + 10 * 60000)],
  ["1 hour", () => new Date(Date.now() + 60 * 60000)],
  ["Tomorrow morning", () => { const d = new Date(); return new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1, 8); }],
];

function alertCard(r) {
  const el = document.createElement("section");
  el.className = "alert";
  el.dataset.c = r.color;
  const when = whenLabel(parseWhen(r.at));
  el.innerHTML = `
    <button class="what" title="Open the note"><b>${inline(r.item || r.title)}</b><small>${esc(r.item && r.item !== r.title ? `${when} · ${r.title}` : when)}</small></button>
    <div class="answers">
      ${r.item ? '<button data-a="done">Done</button>' : ""}
      <select aria-label="Snooze"><option value="">Snooze…</option>${SNOOZE.map(([l], i) => `<option value="${i}">${l}</option>`).join("")}</select>
      <button data-a="stop">Stop</button>
    </div>
    <div class="fail" hidden></div>`;
  const answer = async (done, at) => {
    try {
      await invoke("answer_reminder", { key: r.key, done, at: at ? whenText(at) : null });
    } catch (e) {
      const f = $(".fail", el);
      f.textContent = `Couldn't change the note: ${e}`;
      f.hidden = false;
      fit();
    }
  };
  el.querySelector("select").addEventListener("change", (e) => e.target.value && answer(false, SNOOZE[e.target.value][1]()));
  el.addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    // Opening the note answers the reminder too.
    if (b.className === "what") await invoke("open_sticky", { id: r.id }).catch(() => {});
    answer(b.dataset.a === "done", null);
  });
  return el;
}

const fit = () => invoke("fit_reminders", { height: $("#list").offsetHeight });

let shown = "";
async function draw() {
  const due = await invoke("due_reminders");
  const key = JSON.stringify(due);
  if (!due.length || key === shown) return; // the app closes the window when none are left
  shown = key;
  $("#list").replaceChildren(...due.map(alertCard));
  fit();
}
listen("reminders-due", draw);
draw();
