import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

/** The built files sent as text, which compress (pictures and fonts are compressed already). */
const compressible = /\.(js|mjs|css|html|svg|json|webmanifest|txt|map)$/;

/**
 * Each text file of the build, compressed beside it as `.br` and `.gz`, once
 * and as small as each gets, for the server to send by the request's
 * `Accept-Encoding` (crates/api/src/web.rs, specs/ops.md#the-web-client):
 * the server spends nothing on it per request. A file too small to gain, or
 * one that wouldn't shrink by a tenth, is sent as it is.
 */
function precompress(): Plugin {
  let folder = "dist";
  return {
    name: "bosh-precompress",
    apply: "build",
    configResolved(config) {
      folder = resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      for (const name of readdirSync(folder, { recursive: true, encoding: "utf8" })) {
        const path = join(folder, name);
        if (!compressible.test(name) || !statSync(path).isFile()) continue;
        const bytes = readFileSync(path);
        if (bytes.length < 1024) continue;
        const br = brotliCompressSync(bytes, {
          params: {
            [constants.BROTLI_PARAM_MODE]: constants.BROTLI_MODE_TEXT,
            [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
            [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length,
          },
        });
        const gz = gzipSync(bytes, { level: 9 });
        if (br.length < bytes.length * 0.9) writeFileSync(`${path}.br`, br);
        if (gz.length < bytes.length * 0.9) writeFileSync(`${path}.gz`, gz);
      }
    },
  };
}

// `bun run dev` serves the client on 5173 and passes the API to a server
// started with `cargo run -p bosh` (port 2674).
export default defineConfig({
  plugins: [react(), tailwindcss(), precompress()],
  server: {
    // `ws`: the remote control socket goes through too.
    proxy: { "/api": { target: "http://127.0.0.1:2674", ws: true } },
  },
  build: {
    // No inline script for the preload polyfill: the server's
    // Content-Security-Policy allows only its own files.
    modulePreload: { polyfill: false },
    // hls.js is about 500 kB, loaded only by the player, and only in
    // browsers that don't play HLS themselves.
    chunkSizeWarningLimit: 600,
  },
  test: {
    environment: "jsdom",
    // How long a test's waits may take (src/testSetup.ts), and the test
    // itself, which may wait several times, above them.
    setupFiles: ["src/testSetup.ts"],
    testTimeout: 30_000,
  },
});
