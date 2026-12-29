// The rules for lists: ticked items last, automatic numbers, and moving rows.
// Shared by the board and the stickies, and by Android's `ui/Lists.kt`, which
// follows it function by function.
//
// The functions work on line numbers. `info(i)` describes line `i`: null for
// anything but a list line, otherwise { ind } (its indent) with `done` for a
// checklist item, or `num`, `delim` and maybe `start` for a numbered one.

const LIST_LINE = /^(\s*)(?:([-*+]) \[( |x|X)\] ?|([-*+]) |(\d{1,9})([.)]) )(.*)$/;

/** A Markdown list line taken apart (as `info` above, with `marker` and `text`), or null. */
function parseListLine(line) {
  const m = line.match(LIST_LINE);
  if (!m) return null;
  const it = { ind: m[1].length, text: m[7] };
  if (m[2]) return { ...it, marker: m[2], done: m[3] !== " " };
  if (m[4]) return { ...it, marker: m[4] };
  return { ...it, num: +m[5], delim: m[6] };
}

/** The end (exclusive) of line `i` and the lines nested under it. */
function groupEnd(n, info, i) {
  const it = info(i);
  let j = i + 1;
  while (it && j < n && info(j) && info(j).ind > it.ind) j++;
  return j;
}

/**
 * Goes through the lines, and hands each run of checklist items side by side to
 * `arrange(todo, done)`: two lists of items, each an array of line numbers (the
 * item and what is nested under it). Returns all line numbers as arranged.
 */
function arrangeRuns(n, info, arrange) {
  const walk = (from, to) => {
    const out = [];
    let i = from;
    while (i < to) {
      const first = info(i);
      if (!first || first.done === undefined) {
        out.push(i++);
        continue;
      }
      const todo = [];
      const done = [];
      while (i < to) {
        const it = info(i);
        if (!it || it.done === undefined || it.ind !== first.ind) break;
        const end = Math.min(to, groupEnd(n, info, i));
        (it.done ? done : todo).push([i, ...walk(i + 1, end)]);
        i = end;
      }
      out.push(...arrange(todo, done).flat());
    }
    return out;
  };
  return walk(0, n);
}

/**
 * The order to show lines in: within each run of checklist items, ticked ones
 * go after those still to do, like Google Keep. An item keeps the lines nested
 * under it. The file keeps its own order, so an unticked item is back in its place.
 */
function doneLast(n, info) {
  return arrangeRuns(n, info, (todo, done) => [...todo, ...done]);
}

/**
 * The reverse of doneLast: the order the shown lines have in the file.
 * `rank(i)` is where line `i` was in the file, or undefined for a line that is
 * new or was moved: it goes after the item shown above it.
 */
function fileOrder(n, info, rank) {
  const ranked = (items) => {
    let last;
    const out = items.map((lines) => ({ lines, at: (last = rank(lines[0]) ?? last) }));
    const first = out.find((x) => x.at !== undefined);
    for (const x of out) x.at ??= first ? first.at - 0.5 : -1;
    return out;
  };
  return arrangeRuns(n, info, (todo, done) => {
    const a = ranked(todo);
    const b = ranked(done);
    const out = [];
    while (a.length || b.length) out.push((!b.length || (a.length && a[0].at <= b[0].at) ? a : b).shift().lines);
    return out;
  });
}

/**
 * The number each numbered line gets, as { num, start } (null for other lines).
 * A list counts up from its first number; `start` is what it counts from, so
 * that the next item takes over when the first one goes. Lists end at any line
 * that isn't nested in them, also an empty one.
 */
function listNumbers(n, info) {
  let open = []; // the lists we are in, by indent
  const out = [];
  for (let i = 0; i < n; i++) {
    const it = info(i);
    if (!it) open = [];
    else open = open.filter((l) => l.ind < it.ind || (l.ind === it.ind && l.delim === it.delim));
    if (!it || it.num === undefined) {
      out.push(null);
      continue;
    }
    let list = open.find((l) => l.ind === it.ind);
    if (!list) {
      const start = it.start ?? it.num;
      list = { ind: it.ind, delim: it.delim, start, next: start };
      open.push(list);
    }
    out.push({ num: list.next++, start: list.start });
  }
  return out;
}

/** What a numbered line at `i` would count from if it were the first: the start of the list it is put on top of, or 1. */
function startFor(n, info, i) {
  const it = info(i);
  const j = groupEnd(n, info, i);
  const next = j < n ? info(j) : null;
  return next && next.ind === it.ind && next.num !== undefined && next.delim === it.delim ? next.start ?? next.num : 1;
}

/** How far lines nested under `it` are indented. Under a number, Markdown needs more room. */
function childIndent(it) {
  return it.ind + (it.num === undefined ? 2 : 4);
}

/** The new indent of list line `i` after Tab (`dir` 1) or Shift+Tab (-1). */
function indentTo(n, info, i, dir) {
  const { ind } = info(i);
  let p = i - 1;
  while (p >= 0 && info(p) && info(p).ind > ind) p--;
  const above = p >= 0 ? info(p) : null;
  if (dir > 0) return !above ? ind + 2 : above.ind === ind ? childIndent(above) : ind;
  while (p >= 0 && info(p) && info(p).ind >= ind) p--;
  return p >= 0 && info(p) ? info(p).ind : 0;
}

/**
 * Where line `from` (with what is nested under it) lands when dropped above line
 * `slot`, wanted at indent `want`: { at, ind }, or null when that is where it is.
 * `at` counts the lines without the moved ones. An item stays above the ticked
 * ones, and nothing is dropped between an item and its sub-items without
 * becoming one of them.
 */
function dropPlace(n, info, from, slot, want) {
  const to = groupEnd(n, info, from);
  const size = to - from;
  const me = info(from);
  const it = (k) => (k < 0 || k >= n - size ? null : info(k < from ? k : k + size));
  let at = slot <= from ? slot : slot >= to ? slot - size : from;
  let ind = 0;
  if (!me) {
    while (it(at) && it(at).ind > 0 && it(at - 1)) at++;
  } else {
    for (;;) {
      // The levels that fit here: next to the line above or one of its parents, or under it.
      const low = it(at) ? it(at).ind : 0;
      const levels = [];
      for (let k = at - 1, top = Infinity; it(k); k--) {
        if (it(k).ind >= top) continue;
        if (top === Infinity && !it(k).done) levels.push(low > it(k).ind ? low : childIndent(it(k)));
        levels.push((top = it(k).ind));
      }
      const fit = levels.filter((l) => l >= low);
      ind = (fit.length ? fit : [low]).reduce((a, b) => (Math.abs(b - want) < Math.abs(a - want) ? b : a));
      if (me.done !== false) break;
      let ticked = -1;
      for (let k = at - 1, top = ind + 1; it(k); k--) {
        if (it(k).ind >= top) continue;
        top = it(k).ind;
        if (it(k).done) ticked = k;
      }
      if (ticked < 0) break;
      at = ticked;
    }
  }
  return at === from && (!me || ind === me.ind) ? null : { at, ind };
}

/** The place for Alt+Up (`dir` -1) and Alt+Down (1): past the item next to it, or into or out of a sub-list. */
function stepPlace(n, info, i, dir) {
  const me = info(i);
  const end = groupEnd(n, info, i);
  let slot;
  if (dir < 0) {
    if (i === 0) return null;
    slot = i - 1;
    while (me && slot > 0 && info(slot) && info(slot).ind > me.ind) slot--;
  } else {
    if (end >= n) return null;
    slot = me && info(end) && info(end).ind === me.ind ? groupEnd(n, info, end) : end + 1;
  }
  return dropPlace(n, info, i, slot, me ? me.ind : 0);
}

/** All line numbers after moving line `from` and its sub-items to `at` (see dropPlace). */
function movedOrder(n, info, from, at) {
  const all = Array.from({ length: n }, (_, i) => i);
  const group = all.splice(from, groupEnd(n, info, from) - from);
  all.splice(at, 0, ...group);
  return all;
}

if (typeof module !== "undefined") {
  module.exports = { parseListLine, groupEnd, doneLast, fileOrder, listNumbers, startFor, indentTo, dropPlace, stepPlace, movedOrder };
}
