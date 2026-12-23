import assert from "node:assert/strict";
import test from "node:test";
import { HistoryWindow, overlapsOpeningPage, refreshExtensions, TimelineRequests } from "../src/timeline.ts";

test("a reconnect snapshot invalidates older edits, deletions and pagination", () => {
  const requests = new TimelineRequests();
  const edit = requests.begin(10);
  const deletion = requests.begin(11);
  const page = requests.begin();
  const snapshot = requests.begin();
  assert.equal(requests.reconcile(snapshot), true);
  assert.equal(requests.current(edit, 10), false);
  assert.equal(requests.current(deletion, 11), false);
  assert.equal(requests.current(page), false);
  assert.equal(requests.current(snapshot, 10), true);
});

test("late snapshots preserve subsequent message changes and cannot roll back a reconnect", () => {
  const requests = new TimelineRequests();
  const old = requests.begin();
  const snapshot = requests.begin();
  const edit = requests.begin(10);
  const deletion = requests.begin(10);
  assert.equal(requests.reconcile(snapshot), true);
  assert.equal(requests.reconcile(old), false);
  assert.equal(requests.current(snapshot, 10), false);
  assert.equal(requests.current(snapshot, 11), true);
  assert.equal(requests.current(edit, 10), false);
  assert.equal(requests.current(deletion, 10), true);
});

test("pagination skips only messages changed during the request", () => {
  const requests = new TimelineRequests();
  const page = requests.begin();
  requests.begin(12);
  assert.deepEqual([11, 12, 13].filter(id => requests.current(page, id)), [11, 13]);
});

test("late sends and edits cannot win over a pending deletion or a reconnect", () => {
  const requests = new TimelineRequests();
  const send = requests.beginMutation();
  const edit = requests.beginMutation();
  const deletion = requests.begin(10);
  assert.equal(send(10), false);
  assert.equal(edit(10), false);
  assert.equal(requests.current(deletion, 10), true);
  const boost = requests.beginMutation();
  requests.reconcile(requests.begin());
  assert.equal(boost(11), false);
});

test("successful mutations invalidate older reads only for their own message", () => {
  const requests = new TimelineRequests();
  const page = requests.begin();
  const edit = requests.beginMutation();
  assert.equal(edit(12), true);
  assert.equal(requests.current(page, 12), false);
  assert.equal(requests.current(page, 11), true);
});

test("pagination is preserved only when the refreshed window still covers the opening page or anchor", () => {
  const opening = new Set([42, 43]);
  const shifted = [{ id: 43 }, { id: 44 }];
  assert.equal(overlapsOpeningPage(opening, shifted), true);
  assert.equal(overlapsOpeningPage(opening, shifted, 43), true);
  assert.equal(overlapsOpeningPage(opening, shifted, 42), false);
  assert.equal(overlapsOpeningPage(opening, shifted, 10), true);
  assert.equal(overlapsOpeningPage(opening, [{ id: 90 }]), false);
});

test("the first confirmation invalidates pending pagination even with the same cursor", () => {
  const requests = new TimelineRequests();
  const opening = requests.begin();
  const valid = requests.beginPagination();
  requests.reconcile(opening);
  assert.equal(valid(), false);
  assert.equal(requests.beginPagination()(), true);
});

const row = id => ({ id, created_at: "2026-01-01" });
const rows = (first, count) => Array.from({ length: count }, (_, i) => row(first + i));

test("a shifted snapshot rechecks the displaced boundary and earlier deletions", async () => {
  const page = { messages: rows(42, 40), before: 42, after: null };
  const earlier = rows(1, 40).filter(row => row.id !== 15);
  const refreshed = await refreshExtensions(page, () => row(1), () => undefined, async (direction, cursor) => {
    assert.equal(direction, "before");
    assert.equal(cursor, 42);
    return { messages: earlier, before: null, after: 40 };
  });
  assert.deepEqual(refreshed, { messages: [...earlier, ...page.messages], before: null, after: null });
});

test("failed boundary reads restore the snapshot cursor while successful reads keep their cursor", async () => {
  const page = { messages: [row(42)], before: 42, after: 42 };
  const refreshed = await refreshExtensions(page, () => row(1), () => row(44), async direction => {
    if (direction === "before") throw new Error("offline");
    return { messages: [row(44)], before: 44, after: 44 };
  });
  assert.deepEqual(refreshed, { messages: [row(42), row(44)], before: 42, after: 44 });
});

test("two earlier pages survive a one-message shift including the oldest row", async () => {
  const page = { messages: rows(82, 40), before: 82, after: null };
  const cursors = [];
  const refreshed = await refreshExtensions(page, () => row(1), () => undefined, async (_, cursor) => {
    cursors.push(cursor);
    const start = Math.max(1, cursor - 40);
    return { messages: rows(start, cursor - start), before: start === 1 ? null : start, after: cursor - 1 };
  });
  assert.deepEqual(cursors, [82, 42, 2]);
  assert.deepEqual(refreshed, { messages: rows(1, 121), before: null, after: null });
});

test("a repeated cursor stops pagination", async () => {
  let calls = 0;
  const page = { messages: [row(3)], before: 3, after: null };
  await refreshExtensions(page, () => row(1), () => undefined, async () => {
    calls++;
    return { messages: [row(2)], before: 3, after: 2 };
  });
  assert.equal(calls, 1);
});

test("deletions repair both cursors even across a stale snapshot and ignore isolated live rows", () => {
  const history = new HistoryWindow();
  const page = { messages: rows(42, 4), before: 42, after: 45 };
  history.apply(page);
  history.remove(42);
  history.remove(45);
  assert.equal(history.before, 43);
  assert.equal(history.after, 44);
  assert.deepEqual(history.apply(page), rows(43, 2));
  assert.equal(history.before, 43);
  assert.equal(history.after, 44);
  history.remove(43);
  history.remove(44);
  assert.equal(history.needsReload, true);
});

test("an extension retries a deleted cursor at the nearest remaining row", async () => {
  const page = { messages: rows(42, 3), before: 42, after: 44 };
  const refreshed = await refreshExtensions(page, () => row(41), () => row(45), async (_, cursor) => {
    if (cursor !== 43) throw { status: 404 };
    return { messages: [row(_ === "before" ? 41 : 45)], before: null, after: null };
  });
  assert.deepEqual(refreshed.messages, [row(41), row(43), row(45)]);
  assert.equal(refreshed.before, null);
  assert.equal(refreshed.after, null);
});

test("foreground pagination can extend the finished side while the other side is waiting", async () => {
  let oldest;
  const page = { messages: rows(42, 2), before: 42, after: 43 };
  const refreshed = await refreshExtensions(page, () => oldest, () => row(44), async direction => {
    if (direction === "after") {
      await Promise.resolve();
      oldest = row(41);
      return { messages: [row(44)], before: 44, after: null };
    }
    return { messages: [row(41)], before: null, after: 41 };
  });
  assert.deepEqual(refreshed, { messages: rows(41, 4), before: null, after: null });
});
