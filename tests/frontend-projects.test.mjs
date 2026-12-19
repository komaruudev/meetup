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

const { sortProjectRows } = await vite.ssrLoadModule("/src/lib/project-order.ts");
const { recordingKind, SUPPORTED_MEDIA_EXTENSIONS } = await vite.ssrLoadModule("/src/lib/format.ts");

const rows = [
  { id: "ten", title: "Встреча 10", durationMs: 2000 },
  { id: "unknown", title: "апрель", durationMs: 0 },
  { id: "two", title: "встреча 2", durationMs: 1000 },
  { id: "bad", title: "встреча 2", durationMs: NaN },
  { id: "same", title: "ВСТРЕЧА 2", durationMs: 1000 },
];
const ids = (projects) => projects.map(({ id }) => id);

test("keeps pinned projects first and orders titles naturally and stably", () => {
  const pins = new Set(["ten", "two"]);
  assert.deepEqual(ids(sortProjectRows(rows, pins, "recent")), ["ten", "two", "unknown", "bad", "same"]);
  assert.deepEqual(ids(sortProjectRows(rows, pins, "title")), ["two", "ten", "unknown", "bad", "same"]);
  assert.deepEqual(ids(rows), ["ten", "unknown", "two", "bad", "same"]);
});

test("classifies supported media by the final filename extension", () => {
  assert.equal(recordingKind("C:\\meetups\\запись.OPUS"), "audio");
  assert.equal(recordingKind("/home/user.v1/recording.WEBM"), "video");
  assert.equal(recordingKind("/home/archive.mp4/recording"), "unknown");
  assert.equal(recordingKind(""), "unknown");
  assert.equal(recordingKind(".wav"), "unknown");
  assert.equal(recordingKind("capture.bin"), "unknown");
  assert.ok(SUPPORTED_MEDIA_EXTENSIONS.every((extension) => recordingKind(`recording.${extension}`) !== "unknown"));
});

test("places unknown durations last in each group in either direction", () => {
  const pins = new Set(["unknown", "ten"]);
  assert.deepEqual(ids(sortProjectRows(rows, pins, "shortest")), ["ten", "unknown", "two", "same", "bad"]);
  assert.deepEqual(ids(sortProjectRows(rows, new Set(), "longest")), ["ten", "two", "same", "unknown", "bad"]);
  assert.deepEqual(sortProjectRows([], pins, "title"), []);
});
