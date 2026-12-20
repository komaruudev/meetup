import assert from "node:assert/strict";
import { after, test } from "node:test";
import { webcrypto } from "node:crypto";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { compileModule } from "svelte/compiler";
import { transformWithEsbuild } from "vite";
import { createFrontendTestServer } from "./frontend-test-server.mjs";

globalThis.window = { crypto: webcrypto };
after(() => { clearMocks(); delete globalThis.window; });
const vite = await createFrontendTestServer([{
  name: "test-svelte-runes",
  enforce: "pre",
  async transform(source, id) {
    if (!id.endsWith(".svelte.ts")) return null;
    const { code } = await transformWithEsbuild(source, id, { loader: "ts", target: "esnext" });
    return compileModule(code, { filename: id, generate: "server" }).js;
  },
}]);
const { appStore } = await vite.ssrLoadModule("/src/lib/state.svelte.ts");

test("additional GGUF choices cross the actual IPC boundary in order without changing the primary model", async () => {
  const calls = [];
  let rejectRun;
  mockIPC((name, args) => {
    calls.push({ name, args });
    if (name === "cancel_transcription") return true;
    return new Promise((_, reject) => { rejectRun = reject; });
  });
  const primary = appStore.settings.activeAsrModel;
  const llm = appStore.aiSettings.modelName;
  appStore.activeProject = { summary: { id: "A" }, segments: [{}], passes: [] };
  appStore.setExtraPassCount(3);
  appStore.setPassModel(0, "Alpha.gguf");
  appStore.setPassModel(2, "Beta.gguf");
  const pending = appStore.startAdditionalPasses();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].name, "run_additional_passes");
  assert.equal(calls[0].args.projectId, "A");
  assert.deepEqual(calls[0].args.modelIds, ["Alpha.gguf", null, "Beta.gguf"]);
  assert.equal(calls[0].args.extraPasses, 3);

  appStore.activeProject = { summary: { id: "B" }, segments: [{}], passes: [] };
  assert.deepEqual(appStore.plannedPassModels, [null, null, null]);
  assert.equal(appStore.settings.activeAsrModel, primary);
  assert.equal(appStore.aiSettings.modelName, llm);
  assert.deepEqual(calls[0].args.modelIds, ["Alpha.gguf", null, "Beta.gguf"]);
  await appStore.stopTranscription();
  assert.equal(calls.length, 1, "an early Stop waits for this run to register");
  calls[0].args.channel.onmessage({event: "stage", data: {
    projectId: "A", passNumber: 2, totalPasses: 4, stage: "preparing_audio",
    label: "", deviceLabel: "", notice: null,
  }});
  await appStore.stopTranscription();
  assert.deepEqual(calls.map((call) => call.name), ["run_additional_passes", "cancel_transcription"]);
  rejectRun({ code: "cancelled", message: "aborted during setup" });
  await pending;
  assert.equal(appStore.pipeline.active, false);
  assert.equal(appStore.pipeline.error, null);
  assert.equal(appStore.toast.tone, "info");
});
