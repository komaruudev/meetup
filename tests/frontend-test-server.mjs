import { after } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

export async function createFrontendTestServer(plugins = []) {
  // Load the app's TypeScript modules without a listener, watcher, or shared optimizer cache.
  const vite = await createServer({
    root: fileURLToPath(new URL("../", import.meta.url)),
    configFile: false,
    appType: "custom",
    plugins,
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, hmr: false, ws: false, watch: null },
  });
  after(() => vite.close());
  return vite;
}
