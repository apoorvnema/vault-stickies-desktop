// The drawing board: pen, highlighter and eraser on a white sheet. A drawing is
// an SVG file with one <path> per stroke, so it can be edited again and any app
// can show it. The phone apps read and write the same format.

const INKS = ["#202124", "#5f6368", "#d93025", "#f29900", "#188038", "#1a73e8", "#9334e6", "#a0522d"];
const PENS = {
  pen: { widths: [2, 4, 8], opacity: 1 },
  marker: { widths: [14, 20, 28], opacity: 0.4 },
};
const DRAW_ICON = {
  pen: '<svg viewBox="0 0 24 24"><path d="m4 20 1-4L16 5l3 3L8 19l-4 1zM14 7l3 3"/></svg>',
  marker: '<svg viewBox="0 0 24 24"><path d="m9 15-3-3 9-9 5 5-9 9zM6 12l-1 4 2 2 4-1M3 21h8"/></svg>',
  eraser: '<svg viewBox="0 0 24 24"><path d="m7 20-4-4a1.5 1.5 0 0 1 0-2L13 4a1.5 1.5 0 0 1 2 0l5 5a1.5 1.5 0 0 1 0 2l-9 9zM8 9l7 7M7 20h13"/></svg>',
  undo: '<svg viewBox="0 0 24 24"><path d="M9 14 4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3"/></svg>',
  redo: '<svg viewBox="0 0 24 24"><path d="m15 14 5-5-5-5M20 9H10a6 6 0 0 0 0 12h3"/></svg>',
};

const num = (n) => String(Math.round(n * 10) / 10);

/** Reads the strokes of a drawing: { strokes, box } with box as [x, y, w, h]. */
function parseDrawing(svg) {
  const root = new DOMParser().parseFromString(svg, "image/svg+xml").documentElement;
  const strokes = [...root.querySelectorAll("path")].map((p) => {
    const n = (p.getAttribute("d").match(/-?\d+(?:\.\d+)?/g) || []).map(Number);
    const points = [];
    for (let i = 0; i + 1 < n.length; i += 2) points.push([n[i], n[i + 1]]);
    return {
      color: p.getAttribute("stroke") || INKS[0],
      width: +p.getAttribute("stroke-width") || 4,
      opacity: +(p.getAttribute("stroke-opacity") || 1),
      points,
    };
  });
  return { strokes: strokes.filter((s) => s.points.length), box: (root.getAttribute("viewBox") || "0 0 400 300").split(/[\s,]+/).map(Number) };
}

/** The file for some strokes, cut to what is drawn. "" for none. */
function drawingSVG(strokes) {
  if (!strokes.length) return "";
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const s of strokes) {
    const r = s.width / 2 + 16;
    for (const [x, y] of s.points) {
      x0 = Math.min(x0, x - r); y0 = Math.min(y0, y - r);
      x1 = Math.max(x1, x + r); y1 = Math.max(y1, y + r);
    }
  }
  // A dot shouldn't fill the note.
  const padX = Math.max(0, 200 - (x1 - x0)) / 2;
  const padY = Math.max(0, 120 - (y1 - y0)) / 2;
  const box = [x0 - padX, y0 - padY, x1 - x0 + 2 * padX, y1 - y0 + 2 * padY].map(num);
  const paths = strokes.map((s) => {
    const p = s.points.length > 1 ? s.points : [s.points[0], s.points[0]]; // a dot
    const d = p.map(([x, y], i) => `${i ? "L" : "M"}${num(x)} ${num(y)}`).join("");
    const o = s.opacity < 1 ? ` stroke-opacity="${s.opacity}"` : "";
    return `<path d="${d}" fill="none" stroke="${esc(s.color)}" stroke-width="${num(s.width)}"${o} stroke-linecap="round" stroke-linejoin="round"/>`;
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" data-app="vault-stickies" viewBox="${box.join(" ")}" width="${box[2]}" height="${box[3]}">
<rect x="${box[0]}" y="${box[1]}" width="${box[2]}" height="${box[3]}" fill="#ffffff"/>
${paths.join("\n")}
</svg>
`;
}

/** How far a point is from a stroke's line. */
function strokeDistance(s, x, y) {
  let best = Infinity;
  s.points.forEach(([bx, by], i) => {
    const [ax, ay] = s.points[Math.max(0, i - 1)];
    const len = (bx - ax) ** 2 + (by - ay) ** 2;
    const t = len ? Math.max(0, Math.min(1, ((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / len)) : 0;
    best = Math.min(best, Math.hypot(x - ax - t * (bx - ax), y - ay - t * (by - ay)));
  });
  return best;
}

/** Shows the board over the window. Resolves to the SVG, "" for an empty sheet, or null when cancelled. */
function openDrawing(svg) {
  return new Promise((resolve) => {
    const start = svg ? parseDrawing(svg) : { strokes: [], box: null };
    let strokes = start.strokes;
    const past = [];
    const future = [];
    let tool = "pen";
    let color = INKS[0];
    let size = 1;
    let current = null;
    let erasing = null;

    const el = document.createElement("div");
    el.className = "draw";
    el.innerHTML = `<div class="draw-top">
        <button data-d="cancel" class="text-btn">Cancel</button><span></span>
        <button data-d="undo" title="Undo (Ctrl+Z)">${DRAW_ICON.undo}</button>
        <button data-d="redo" title="Redo (Ctrl+Y)">${DRAW_ICON.redo}</button>
        <button data-d="done" class="text-btn draw-done">Done</button>
      </div>
      <canvas></canvas>
      <div class="draw-tools">
        <button data-t="pen" title="Pen">${DRAW_ICON.pen}</button>
        <button data-t="marker" title="Highlighter">${DRAW_ICON.marker}</button>
        <button data-t="eraser" title="Eraser">${DRAW_ICON.eraser}</button>
        <i></i>${[0, 1, 2].map((i) => `<button data-s="${i}" title="${["Thin", "Medium", "Thick"][i]}"><b style="width:${5 + i * 4}px;height:${5 + i * 4}px"></b></button>`).join("")}
        <i></i>${INKS.map((c) => `<button data-ink="${c}" title="Color"><b style="background:${c}"></b></button>`).join("")}
      </div>`;
    document.body.appendChild(el);
    const canvas = el.querySelector("canvas");
    const g = canvas.getContext("2d");
    const view = { x: 0, y: 0, k: 1 };

    function paint(s) {
      g.globalAlpha = s.opacity;
      g.strokeStyle = s.color;
      g.lineWidth = s.width;
      g.beginPath();
      s.points.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
      if (s.points.length === 1) g.lineTo(...s.points[0]);
      g.stroke();
    }
    function redraw() {
      const dpr = devicePixelRatio || 1;
      g.setTransform(1, 0, 0, 1, 0, 0);
      g.globalAlpha = 1;
      g.fillStyle = "#fff";
      g.fillRect(0, 0, canvas.width, canvas.height);
      g.setTransform(dpr * view.k, 0, 0, dpr * view.k, dpr * view.x, dpr * view.y);
      g.lineCap = g.lineJoin = "round";
      strokes.forEach(paint);
      if (current) paint(current);
    }
    function fit() {
      const dpr = devicePixelRatio || 1;
      const { clientWidth: w, clientHeight: h } = canvas;
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      if (start.box) {
        const [bx, by, bw, bh] = start.box;
        view.k = Math.min(1, w / bw, h / bh);
        view.x = (w - bw * view.k) / 2 - bx * view.k;
        view.y = (h - bh * view.k) / 2 - by * view.k;
      }
      redraw();
    }
    function buttons() {
      const on = (b, v) => b.classList.toggle("on", v);
      el.querySelectorAll("[data-t]").forEach((b) => on(b, b.dataset.t === tool));
      el.querySelectorAll("[data-s]").forEach((b) => on(b, +b.dataset.s === size));
      el.querySelectorAll("[data-ink]").forEach((b) => on(b, b.dataset.ink === color));
      el.querySelector('[data-d="undo"]').disabled = !past.length;
      el.querySelector('[data-d="redo"]').disabled = !future.length;
    }
    function change(next) {
      past.push(strokes);
      future.length = 0;
      strokes = next;
      buttons();
      redraw();
    }
    function step(from, to) {
      if (!from.length || current) return;
      to.push(strokes);
      strokes = from.pop();
      buttons();
      redraw();
    }
    function finish(result) {
      window.removeEventListener("keydown", keys, true);
      window.removeEventListener("resize", fit);
      el.remove();
      resolve(result);
    }
    const done = () => finish(past.length ? drawingSVG(strokes) : null);
    const cancel = () => {
      if (!past.length || confirm("Discard your changes to this drawing?")) finish(null);
    };
    function keys(e) {
      // The note's own shortcuts wait until the board is closed.
      e.stopPropagation();
      const k = e.key.toLowerCase();
      const ctrl = e.ctrlKey || e.metaKey;
      if (ctrl) e.preventDefault();
      if (ctrl && (k === "y" || (k === "z" && e.shiftKey))) step(future, past);
      else if (ctrl && k === "z") step(past, future);
      else if (k === "escape") cancel();
    }

    const at = (e) => {
      const r = canvas.getBoundingClientRect();
      return [(e.clientX - r.left - view.x) / view.k, (e.clientY - r.top - view.y) / view.k];
    };
    function erase(e) {
      const [x, y] = at(e);
      const left = strokes.filter((s) => strokeDistance(s, x, y) > s.width / 2 + 6 / view.k);
      if (left.length === strokes.length) return;
      // One drag of the eraser is one step to undo.
      if (erasing.changed) {
        strokes = left;
        redraw();
      } else change(left);
      erasing.changed = true;
    }
    canvas.addEventListener("pointerdown", (e) => {
      if (e.button > 0 && e.button !== 5) return;
      if (current || erasing) return; // a second finger
      try {
        canvas.setPointerCapture(e.pointerId);
      } catch {}
      if (tool === "eraser" || e.button === 5) {
        erasing = { id: e.pointerId };
        return erase(e);
      }
      const p = PENS[tool];
      current = { id: e.pointerId, color, width: p.widths[size], opacity: p.opacity, points: [at(e)] };
      redraw();
    });
    canvas.addEventListener("pointermove", (e) => {
      if (erasing && erasing.id === e.pointerId) return erase(e);
      if (!current || current.id !== e.pointerId) return;
      const events = e.getCoalescedEvents ? e.getCoalescedEvents() : [];
      for (const ev of events.length ? events : [e]) {
        const [x, y] = at(ev);
        const [px, py] = current.points[current.points.length - 1];
        if (Math.hypot(x - px, y - py) * view.k >= 1.5) current.points.push([x, y]);
      }
      redraw();
    });
    const up = (e) => {
      if (erasing && erasing.id === e.pointerId) erasing = null;
      if (!current || current.id !== e.pointerId) return;
      const { id, ...stroke } = current;
      current = null;
      change([...strokes, stroke]);
    };
    canvas.addEventListener("pointerup", up);
    canvas.addEventListener("pointercancel", up);

    el.addEventListener("click", (e) => {
      const b = e.target.closest("button");
      if (!b) return;
      const d = b.dataset;
      if (d.t) tool = d.t;
      if (d.s) size = +d.s;
      if (d.ink) {
        color = d.ink;
        if (tool === "eraser") tool = "pen";
      }
      if (d.d === "undo") step(past, future);
      if (d.d === "redo") step(future, past);
      if (d.d === "cancel") return cancel();
      if (d.d === "done") return done();
      buttons();
    });
    window.addEventListener("keydown", keys, true);
    window.addEventListener("resize", fit);
    if (document.activeElement) document.activeElement.blur();
    buttons();
    fit();
  });
}
