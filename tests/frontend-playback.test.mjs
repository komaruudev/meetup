import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createFrontendTestServer } from "./frontend-test-server.mjs";

const bridgeKey = Symbol.for("meetup.frontendTest.playback");
const writes = [];
const reads = [];
const persisted = new Map();
const bridge = {
  save(id, position) {
    return new Promise((resolve, reject) => {
      writes.push({
        id,
        position,
        resolve() {
          persisted.set(id, position || null);
          resolve();
        },
        reject,
      });
    });
  },
  read(id) {
    reads.push(id);
    return Promise.resolve(persisted.get(id) ?? null);
  },
};

globalThis[bridgeKey] = bridge;
after(() => Reflect.deleteProperty(globalThis, bridgeKey));

const virtualId = "\0meetup-playback-test-api";
const vite = await createFrontendTestServer([{
  name: "meetup-playback-test-api",
  enforce: "pre",
  resolveId(source, importer) {
    return source === "./api" && importer?.replaceAll("\\", "/").endsWith("/src/lib/playback-progress.ts")
      ? virtualId
      : null;
  },
  load(id) {
    if (id !== virtualId) return null;
    return [
      'const bridge = globalThis[Symbol.for("meetup.frontendTest.playback")];',
      'export const savePlaybackPosition = (id, position) => bridge.save(id, position);',
      'export const getPlaybackPosition = (id) => bridge.read(id);',
    ].join("\n");
  },
}]);

const { forgetPlaybackProgress, readPlaybackProgress, recordPlaybackProgress } =
  await vite.ssrLoadModule("/src/lib/playback-progress.ts");

const nextTurn = () => new Promise((resolve) => setImmediate(resolve));
const positions = (id) => writes.filter((item) => item.id === id).map((item) => item.position);
function respond(id, position) {
  const write = writes.find((item) => item.id === id && item.position === position);
  assert.ok(write, `missing write for ${id} at ${position}`);
  return write;
}

test("explicit reset runs after the active write, before later samples, without blocking another project", async () => {
  recordPlaybackProgress("A", 6000);
  recordPlaybackProgress("A", 7000);
  const reset = forgetPlaybackProgress("A");
  recordPlaybackProgress("A", 9000);
  recordPlaybackProgress("B", 8000);
  const readA = readPlaybackProgress("A");
  assert.deepEqual(positions("A"), [6000]);
  assert.deepEqual(positions("B"), [8000]);
  assert.ok(!reads.includes("A"));

  respond("B", 8000).resolve();
  assert.equal(await readPlaybackProgress("B"), 8000);
  respond("A", 6000).resolve();
  await nextTurn();
  assert.deepEqual(positions("A"), [6000, 0]);
  assert.ok(!reads.includes("A"));

  respond("A", 0).resolve();
  await reset;
  await nextTurn();
  assert.deepEqual(positions("A"), [6000, 0, 9000]);
  assert.ok(!reads.includes("A"));
  respond("A", 9000).resolve();
  assert.equal(await readA, 9000);
});

test("a failed explicit clear reports the failure and the queue still saves later progress", async () => {
  persisted.set("C", 9500);
  const reset = forgetPlaybackProgress("C");
  const failed = assert.rejects(reset, /sqlite/);
  recordPlaybackProgress("C", 11000);
  await nextTurn();
  assert.deepEqual(positions("C"), [0]);
  respond("C", 0).reject(new Error("sqlite unavailable"));
  await failed;
  await nextTurn();
  assert.equal(persisted.get("C"), 9500);
  assert.deepEqual(positions("C"), [0, 11000]);
  respond("C", 11000).resolve();
  assert.equal(await readPlaybackProgress("C"), 11000);
});
