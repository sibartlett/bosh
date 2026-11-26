import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// `bun run dev` serves the client on 5173 and passes the API to a server
// started with `cargo run -p bosh` (port 2674).
export default defineConfig({
  plugins: [react(), tailwindcss()],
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
