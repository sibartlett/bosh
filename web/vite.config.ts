import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { build, type Plugin } from "vite";
import { defineConfig } from "vitest/config";

/** Each file of a built folder, by its path inside it. */
function filesIn(folder: string): string[] {
  return readdirSync(folder, { recursive: true, encoding: "utf8" })
    .map((name) => name.replaceAll("\\", "/"))
    .filter((name) => statSync(join(folder, name)).isFile())
    .sort();
}

/**
 * The service worker (worker/sw.ts, specs/web.md#the-installed-app), built
 * after the client as `sw.js`, a script of its own with nothing to import,
 * and the build it keeps written in: each file's path (bar the compressed
 * copies, which the server picks between, and the worker itself) and a hash
 * of them all, so a new build is a new worker. Only for the client served
 * at `/`: the demo, under `/demo/`, has a worker of its own.
 */
function serviceWorker(): Plugin {
  let folder = "dist";
  let root = ".";
  let base = "/";
  const first = new Set<string>();
  return {
    name: "bosh-service-worker",
    apply: "build",
    configResolved(config) {
      folder = resolve(config.root, config.build.outDir);
      root = config.root;
      base = config.base;
    },
    // The first tab isn't controlled yet. If it loses the connection
    // before idle time, it can still import Downloads from the HTTP cache.
    generateBundle(_, bundle) {
      first.clear();
      function include(file: string) {
        const chunk = bundle[file];
        if (chunk?.type !== "chunk" || first.has(file)) return;
        first.add(file);
        chunk.imports.forEach(include);
      }
      for (const chunk of Object.values(bundle)) {
        if (
          chunk.type === "chunk" &&
          /\/(downloads\/DownloadsPage\.tsx|locales\/[^/]+\/downloads\.json)$/.test(chunk.facadeModuleId ?? "")
        )
          include(chunk.fileName);
      }
    },
    closeBundle: {
      sequential: true,
      async handler() {
        if (base !== "/") return;
        const files = filesIn(folder).filter((name) => !/\.(br|gz|map)$/.test(name) && name !== "sw.js");
        files.sort((a, b) => Number(first.has(b)) - Number(first.has(a)));
        const hash = createHash("sha256");
        for (const name of files) hash.update(name).update(readFileSync(join(folder, name)));
        const kept = { version: hash.digest("hex").slice(0, 16), files: files.map((name) => `/${name}`) };
        await build({
          configFile: false,
          logLevel: "warn",
          publicDir: false,
          define: { BUILD: JSON.stringify(kept) },
          build: {
            outDir: folder,
            emptyOutDir: false,
            copyPublicDir: false,
            lib: {
              entry: resolve(root, "worker/sw.ts"),
              formats: ["iife"],
              name: "boshWorker",
              fileName: () => "sw.js",
            },
          },
        });
      },
    },
  };
}

/** `src/preload.ts` in place of the helper Vite wraps each `import()` with. */
function preload(): Plugin {
  const ours = JSON.stringify(fileURLToPath(new URL("src/preload.ts", import.meta.url).href));
  let used = false;
  return {
    name: "bosh-preload",
    apply: "build",
    enforce: "pre",
    load(id) {
      if (id !== "\0vite/preload-helper.js") return;
      used = true;
      return `export { __vitePreload } from ${ours};`;
    },
    buildEnd(error) {
      if (!error && !used) this.error("Vite's preload helper has moved: src/preload.ts isn't used (vite.config.ts).");
    },
  };
}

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
    // After the worker is written (`serviceWorker`), so it's compressed too.
    closeBundle: {
      sequential: true,
      handler() {
        for (const name of filesIn(folder)) {
          const path = join(folder, name);
          if (!compressible.test(name)) continue;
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
    },
  };
}

// `bun run dev` serves the client on 5173 and passes the API to a server
// started with `cargo run -p bosh` (port 2674).
export default defineConfig({
  plugins: [react(), tailwindcss(), preload(), serviceWorker(), precompress()],
  server: {
    // `ws`: the remote control socket goes through too.
    proxy: { "/api": { target: "http://127.0.0.1:2674", ws: true } },
    // The server's words for limits (src/limits/data.ts) and its countries (src/live/region.tsx), beside this folder.
    fs: { allow: [".", "../crates/i18n/locales", "../crates/live/src"] },
  },
  build: {
    // Compress the app and its initial dependencies separately. A package
    // used only by a deferred page stays out of the initial scripts.
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: "core", test: /\/node_modules\//, tags: ["$initial"] },
            { name: "startup", test: /\/src\/mount\.tsx$/ },
            // Share one preload for the virtualizer and its poster grid.
            { name: "grids", test: /\/src\/PosterGrid\.tsx$/ },
          ],
        },
      },
    },
    // No inline script for the preload polyfill: the server's
    // Content-Security-Policy allows only its own files.
    modulePreload: { polyfill: false },
    // hls.js is about 500 kB, loaded only by the player, and only in
    // browsers that don't play HLS themselves.
    chunkSizeWarningLimit: 600,
  },
  test: {
    environment: "jsdom",
    // Bosh is mostly on another computer: one on this computer answers with no network too (src/api.ts).
    environmentOptions: { jsdom: { url: "http://bosh.test:3000/" } },
    // How long a test's waits may take (src/testSetup.ts), and the test
    // itself, which may wait several times, above them.
    setupFiles: ["src/testSetup.ts"],
    testTimeout: 30_000,
  },
});
