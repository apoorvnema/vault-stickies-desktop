// Run with `node --test tests/`. The Android app has the same cases in ListsTest.kt.
const test = require("node:test");
const assert = require("node:assert/strict");
const L = require("../ui/lists.js");

const of = (body) => {
  const lines = body.split("\n");
  const its = lines.map(L.parseListLine);
  return { lines, n: lines.length, info: (i) => its[i] };
};
const pick = (lines, order) => order.map((i) => lines[i]).join("\n");
const shown = (body) => {
  const { lines, n, info } = of(body);
  return pick(lines, L.doneLast(n, info));
};
const numbers = (body) => {
  const { n, info } = of(body);
  return L.listNumbers(n, info).map((x) => (x ? x.num : null));
};
/** Drops line `from` above line `slot` and writes the result, as the editors do. */
const drop = (body, from, slot, want) => {
  const { lines, n, info } = of(body);
  const place = L.dropPlace(n, info, from, slot, want ?? info(from)?.ind ?? 0);
  if (!place) return body;
  const by = info(from) ? place.ind - info(from).ind : 0;
  const end = L.groupEnd(n, info, from);
  return L.movedOrder(n, info, from, place.at)
    .map((i) => (i >= from && i < end ? " ".repeat(info(i) ? info(i).ind + by : 0) + lines[i].trimStart() : lines[i]))
    .join("\n");
};

test("ticked items show last and keep what is nested under them", () => {
  assert.equal(shown("- [x] a\n  - [ ] sub\n- [ ] b\n- [x] c\n- [ ] d\n\nAfter"), "- [ ] b\n- [ ] d\n- [x] a\n  - [ ] sub\n- [x] c\n\nAfter");
  assert.equal(shown("- [x] a\n  1. one\n- [ ] b"), "- [ ] b\n- [x] a\n  1. one");
});

test("the shown order leads back to the file's, for any note", () => {
  let seed = 7;
  const below = (n) => (seed = (seed * 48271) % 2147483647) % n;
  const kinds = ["- [ ] ", "- [x] ", "- [ ] ", "- [x] ", "- ", "1. ", "text "];
  for (let round = 0; round < 20000; round++) {
    const body = Array.from({ length: 1 + below(9) }, (_, i) => " ".repeat(2 * below(3)) + kinds[below(kinds.length)] + i).join("\n");
    const { n, info } = of(body);
    const order = L.doneLast(n, info);
    const back = L.fileOrder(n, (i) => info(order[i]), (i) => order[i]).map((i) => order[i]);
    assert.deepEqual(back, order.map((_, i) => i), body);
  }
});

test("a new line goes after the one above it, also with ticked items in between", () => {
  // File: a, [x] b, c. Shown: a, c, b. A line is added after a, then after c.
  const infos = (l) => (i) => L.parseListLine(l[i]);
  const file = (l, ranks) => L.fileOrder(l.length, infos(l), (i) => ranks[i]).map((i) => l[i]);
  assert.deepEqual(file(["- [ ] a", "- [ ] new", "- [ ] c", "- [x] b"], [0, undefined, 2, 1]), ["- [ ] a", "- [ ] new", "- [x] b", "- [ ] c"]);
  assert.deepEqual(file(["- [ ] a", "- [ ] c", "- [ ] new", "- [x] b"], [0, 2, undefined, 1]), ["- [ ] a", "- [x] b", "- [ ] c", "- [ ] new"]);
  assert.deepEqual(file(["- [ ] a", "- [ ] c", "- [x] b", "text"], [0, 2, 1, undefined]), ["- [ ] a", "- [x] b", "- [ ] c", "text"]);
});

test("numbers count up from the first, per list and level", () => {
  assert.deepEqual(numbers("1. a\n1. b\n5. c"), [1, 2, 3]);
  assert.deepEqual(numbers("5. a\n9. b"), [5, 6]);
  assert.deepEqual(numbers("1. a\n    1. x\n    7. y\n8. b\n    3. z"), [1, 1, 2, 2, 3]);
  assert.deepEqual(numbers("1. a\n    - note\n3. b"), [1, null, 2]);
  assert.deepEqual(numbers("1. a\n\n1. b\ntext\n4. c"), [1, null, 1, null, 4]);
  assert.deepEqual(numbers("1. a\n- x\n3. b"), [1, null, 3]);
  assert.deepEqual(numbers("1. a\n1) b\n2) c"), [1, 1, 2]);
});

test("rows move with their sub-items", () => {
  const l = "- a\n  - a1\n- b\n- c";
  assert.equal(drop(l, 0, 3), "- b\n- a\n  - a1\n- c");
  assert.equal(drop(l, 0, 4), "- b\n- c\n- a\n  - a1");
  assert.equal(drop(l, 3, 0), "- c\n- a\n  - a1\n- b");
  assert.equal(drop(l, 0, 1), l); // onto itself
});

test("a row fits in where it is dropped", () => {
  // Between an item and its sub-item it becomes a sub-item.
  assert.equal(drop("- a\n  - a1\n- b", 2, 1), "- a\n  - b\n  - a1");
  // Below the sub-items, how far right it is held decides.
  assert.equal(drop("- a\n  - a1\n- b\n- c", 3, 2, 0), "- a\n  - a1\n- c\n- b");
  assert.equal(drop("- a\n  - a1\n- b\n- c", 3, 2, 2), "- a\n  - a1\n  - c\n- b");
  assert.equal(drop("- a\n- b", 1, 1, 2), "- a\n  - b");
  assert.equal(drop("- a\n  - b", 1, 1, 0), "- a\n- b");
  assert.equal(drop("1. a\n2. b", 1, 1, 3), "1. a\n    2. b");
  // Text doesn't cut a list off from its sub-items.
  assert.equal(drop("text\n- a\n  - a1\n- b", 0, 2), "- a\n  - a1\ntext\n- b");
});

test("open items stay above the ticked ones", () => {
  assert.equal(drop("- [ ] a\n- [ ] b\n- [x] c\n- [x] d", 0, 4), "- [ ] b\n- [ ] a\n- [x] c\n- [x] d");
  assert.equal(drop("- [ ] a\n- [ ] b\n- [x] c\n  - [ ] c1", 0, 3), "- [ ] b\n- [ ] a\n- [x] c\n  - [ ] c1");
  // A ticked sub-item doesn't stop a row from landing below its parent.
  assert.equal(drop("- [ ] a\n  - [x] a1\n- [ ] b\n- [ ] c", 3, 2, 0), "- [ ] a\n  - [x] a1\n- [ ] c\n- [ ] b");
});

test("every drop keeps every line once", () => {
  let seed = 11;
  const below = (n) => (seed = (seed * 48271) % 2147483647) % n;
  const kinds = ["- [ ] ", "- [x] ", "- ", "1. ", "text "];
  for (let round = 0; round < 20000; round++) {
    const body = Array.from({ length: 1 + below(8) }, (_, i) => " ".repeat(2 * below(3)) + kinds[below(kinds.length)] + i).join("\n");
    const n = body.split("\n").length;
    const got = drop(body, below(n), below(n + 1), below(7));
    const bare = (b) => b.split("\n").map((l) => l.trim()).sort();
    assert.deepEqual(bare(got), bare(body));
  }
});

test("stepping up and down", () => {
  const step = (body, i, dir) => {
    const { n, info } = of(body);
    return L.stepPlace(n, info, i, dir);
  };
  const l = "- a\n  - a1\n- b\n- c";
  assert.deepEqual(step(l, 0, 1), { at: 1, ind: 0 }); // below b
  assert.deepEqual(step(l, 2, -1), { at: 0, ind: 0 }); // above a and its sub-item
  assert.deepEqual(step(l, 1, -1), { at: 0, ind: 0 }); // out of the sub-list
  assert.equal(step(l, 0, -1), null);
  assert.equal(step(l, 3, 1), null);
  assert.equal(step("- [ ] a\n- [x] b", 0, 1), null);
});

test("indenting goes level by level", () => {
  const to = (body, i, dir) => {
    const { n, info } = of(body);
    return L.indentTo(n, info, i, dir);
  };
  assert.equal(to("- a\n- b", 1, 1), 2);
  assert.equal(to("1. a\n2. b", 1, 1), 4);
  assert.equal(to("- a\n  - b", 1, 1), 2); // already under a
  assert.equal(to("1. a\n    - b", 1, -1), 0);
  assert.equal(to("- a\n  - b\n    - c", 2, -1), 2);
});

test("an item put on top of a list takes over its start", () => {
  const { n, info } = of("9. new\n5. a\n6. b");
  assert.equal(L.startFor(n, info, 0), 5);
  assert.equal(L.startFor(n, info, 2), 1);
});
