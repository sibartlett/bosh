// A temporary loopback server with one signed-in browser context.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readdirSync, utimesSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

export async function until(read, attempts = 150) {
  for (let i = 0; i < attempts; i++) {
    const ready = await read();
    if (ready) return ready;
    await delay(200);
  }
  throw Error("Fixture did not become ready");
}

export function movieLibrary(name, root) {
  // The scanner waits for recently written files to settle.
  for (const file of readdirSync(root)) utimesSync(join(root, file), 1700000000, 1700000000);
  return { name, kind: "movies", locations: [{ root }] };
}

export function addMovies(api, name, root) {
  return api("libraries", movieLibrary(name, root));
}

export function watchErrors(page, errors) {
  page.on("requestfailed", (request) => {
    if (request.failure()?.errorText !== "net::ERR_ABORTED") errors.push("network");
  });
  page.on("pageerror", () => errors.push("page"));
  page.on("response", (r) => {
    if (r.status() >= 400) errors.push(r.status());
  });
}

export async function withServer(browser, folder, run) {
  let server, context;
  try {
    server = spawn(
      "target/debug/bosh",
      ["--listen", "127.0.0.1:0", "--discovery-port", "0", "--data-dir", join(folder, "data")],
      { env: { PATH: process.env.PATH, HOME: folder } },
    );
    await once(server, "spawn");
    let log = "";
    const read = (data) => {
      log = (log + data).slice(-8192);
    };
    server.stdout.on("data", read);
    server.stderr.on("data", read);
    const [, origin, code] = await until(() => {
      assert.equal(server.exitCode, null, "Server exited during setup");
      return log.match(/(http:\/\/127\.0\.0\.1:\d+)\/setup\?code=([^\s]+)/);
    });
    context = await browser.newContext({ baseURL: origin, locale: "en-US", serviceWorkers: "block" });
    const api = async (path, data, method = data ? "POST" : "GET") => {
      const result = await context.request.fetch("/api/v1/" + path, {
        method,
        data,
        headers: { "X-Requested-With": "web" },
      });
      assert.ok(result.ok(), path.split("/")[0] + " returned " + result.status());
      if (result.status() !== 204) return result.json();
    };
    await api("auth/setup", { code, name: "Viewer", password: crypto.randomUUID() });
    await api("server/setup", { at: "playback", changed: [], done: [], skipped: [], finished: true }, "PUT");
    await run({ context, api, origin, pid: server.pid, stderr: server.stderr });
  } finally {
    await context?.close();
    if (server?.kill()) await once(server, "exit");
  }
}
