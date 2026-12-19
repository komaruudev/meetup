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

const { estimateSpeakerCoverage } = await vite.ssrLoadModule("/src/lib/speaker-coverage.ts");

test("counts overlapping speech once per speaker without reordering input", () => {
  const segments = [
    { speakerId: 1, startMs: 3000, endMs: 7000 },
    { speakerId: 2, startMs: 2000, endMs: 6000 },
    { speakerId: 1, startMs: 0, endMs: 5000 },
    { speakerId: 1, startMs: 500, endMs: 1500 },
    { speakerId: 1, startMs: 9000, endMs: 10000 },
  ];
  const original = segments.map((segment) => ({ ...segment }));
  assert.deepEqual(estimateSpeakerCoverage(segments), [
    { speakerId: 1, speechMs: 8000 },
    { speakerId: 2, speechMs: 4000 },
  ]);
  assert.deepEqual(segments, original);
});

test("ignores invalid intervals, clamps negative starts and breaks ties by id", () => {
  assert.deepEqual(estimateSpeakerCoverage([
    { speakerId: 2, startMs: -500, endMs: 1000 },
    { speakerId: 1, startMs: 10, endMs: 1010 },
    { speakerId: 3, startMs: 80, endMs: 20 },
    { speakerId: 3, startMs: NaN, endMs: 200 },
    { speakerId: 3, startMs: 0, endMs: Infinity },
  ]), [
    { speakerId: 1, speechMs: 1000 },
    { speakerId: 2, speechMs: 1000 },
  ]);
  assert.deepEqual(estimateSpeakerCoverage([]), []);
});
