import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

const vite = await createServer({
  root: fileURLToPath(new URL("../", import.meta.url)),
  configFile: false,
  appType: "custom",
  server: { middlewareMode: true, hmr: false, ws: false, watch: null },
});
after(() => vite.close());

const { getTranscriptWindow } = await vite.ssrLoadModule("/src/lib/transcript-window.ts");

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
