import assert from "node:assert/strict";
import { test } from "node:test";
import { createFrontendTestServer } from "./frontend-test-server.mjs";

const vite = await createFrontendTestServer();

const { getTranscriptWindow } = await vite.ssrLoadModule("/src/lib/transcript-window.ts");
const { createSegmentLookup } = await vite.ssrLoadModule("/src/lib/transcript-time-index.ts");

test("keeps the tail visible after a virtual transcript shrinks", () => {
  const original = getTranscriptWindow(1000, 113_300, 640);
  const shorter = getTranscriptWindow(100, original.offset, 640);
  assert.equal(shorter.offset, 10_760);
  assert.ok(shorter.startIndex < shorter.endIndex);
  assert.equal(shorter.endIndex, 100);
  assert.equal(shorter.bottomSpacerPx, 0);
  assert.ok(shorter.topSpacerPx < original.topSpacerPx);
});

test("shows all short and empty transcripts without spacers", () => {
  assert.deepEqual(getTranscriptWindow(0, 113_300, 640), {
    startIndex: 0, endIndex: 0, topSpacerPx: 0, bottomSpacerPx: 0, offset: 0,
  });
  assert.deepEqual(getTranscriptWindow(20, 113_300, 640), {
    startIndex: 0, endIndex: 20, topSpacerPx: 0, bottomSpacerPx: 0, offset: 1640,
  });
});

test("keeps offset, rows and spacers finite at the top or with invalid geometry", () => {
  for (const [offset, height] of [[-1, 200], [NaN, Infinity], [888, 0]]) {
    const window = getTranscriptWindow(100, offset, height);
    assert.ok(Object.values(window).every((value) => Number.isFinite(value) && value >= 0));
    assert.ok(window.startIndex < window.endIndex && window.endIndex <= 100);
  }
  assert.deepEqual(getTranscriptWindow(100, 5_700, 570), {
    startIndex: 42, endIndex: 63, topSpacerPx: 4788, bottomSpacerPx: 4218, offset: 5700,
  });
});

const oracle = (rows, time, grace) =>
  rows.findIndex(({ startMs, endMs }) => time >= startMs && time <= endMs + grace);

test("timeline and transcript match the first eligible row across gaps, seeks and overlapping speakers", () => {
  const fixtures = [
    [],
    [[1_000, 1_000], [1_000, 1_082], [3_000, 3_050]],
    [[0.5, 550.75], [42, 43], [48.5, 900], [48.5, 1_300], [2_025.5, 2_500]],
    [[500, 700], [100, 1_400], [1_900, 2_000], [1_200, 1_800]],
    [[0, 100], [NaN, 123], [100, NaN], [250, 500]],
  ];
  for (const pairs of fixtures) {
    const rows = pairs.map(([startMs, endMs]) => ({ startMs, endMs }));
    const find = createSegmentLookup(rows);
    for (const grace of [0, 250]) {
      const times = pairs.flatMap(([start, end]) =>
        [start - 0.01, start, end, end + grace, end + grace + 0.01]);
      for (const time of [0, 8_000, ...times.reverse(), NaN])
        assert.equal(find(time, grace), oracle(rows, time, grace));
    }
  }
});

test("live append extends the timing index without rescanning the original prefix", () => {
  let endReads = 0;
  const make = (startMs) => ({ startMs, get endMs() { endReads++; return startMs + 4; } });
  const rows = Array.from({ length: 1_000 }, (_, i) => make(i * 5));
  const find = createSegmentLookup(rows);
  assert.equal(find(4_999), 999);
  assert.equal(endReads, 1_000);
  rows.push(make(5_000));
  assert.equal(find(5_003), 1_000);
  assert.equal(find(0), 0);
  assert.equal(endReads, 1_001);
  rows.push(make(12));
  assert.equal(find(12), 2); // first row still wins after a nonchronological append
  const anotherSnapshot = createSegmentLookup([{ startMs: 42, endMs: 44 }]);
  assert.equal(anotherSnapshot(42), 0);
  assert.equal(anotherSnapshot(5_003), -1);
});
