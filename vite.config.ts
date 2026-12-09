import { defineConfig } from "vite";
import { readFileSync } from "node:fs";

const host = process.env.TAURI_DEV_HOST;

// Stack v0.5.17 (a-8): the app version, read from src-tauri/tauri.conf.json
// (the same source the Android build uses for versionName/versionCode),
// injected as __STACK_VERSION__ so the Me footer always shows the real
// build version instead of a hardcoded string.
const tauriConf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf-8")) as {
  version?: string;
};

export default defineConfig({
  clearScreen: false,
  define: {
    __STACK_VERSION__: JSON.stringify(tauriConf.version ?? "0.0.0"),
  },
  build: {
    // Production bundle: minified, no sourcemaps shipped.
    minify: "esbuild",
    sourcemap: false,
    chunkSizeWarningLimit: 1200,
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
