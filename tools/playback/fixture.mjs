// Only a fresh loopback server. Its data, account, media and two feeds live for one run.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { readdirSync, utimesSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

function media(folder) {
  const library = join(folder, "clips");
  mkdirSync(library);
  const ffmpeg = (...args) => execFileSync("ffmpeg", ["-v", "error", "-nostdin", ...args]);
  const picture = ["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24"];
  const sound = ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-c:a", "aac"];
  const h264 = ["-c:v", "libx264", "-preset", "ultrafast", "-g", "24"];
  const mark = (color) => "drawbox=x=0:y=0:w=64:h=64:t=fill:c=" + color;
  const mp4 = join(library, "Direct.mp4");
  ffmpeg(
    ...picture,
    ...sound,
    ...h264,
    "-t",
    "90",
    "-vf",
    [mark("red"), mark("lime") + ":enable='gte(t,40)'", mark("blue") + ":enable='gte(t,65)'"].join(","),
    "-movflags",
    "+faststart",
    mp4,
  );
  ffmpeg("-i", mp4, "-t", "89", "-c", "copy", join(library, "Continue.mkv"));
  ffmpeg("-i", mp4, "-c", "copy", join(library, "Remux.mkv"));
  ffmpeg("-i", mp4, "-c:v", "mpeg2video", "-g", "24", "-c:a", "copy", join(library, "Transcode.mkv"));
  // The scanner waits for recently written files to settle.
  for (const file of readdirSync(library)) utimesSync(join(library, file), 1700000000, 1700000000);
  const feeds = new Map();
  for (const color of ["red", "blue"]) {
    const path = join(folder, color + ".ts");
    ffmpeg(...picture, ...sound, ...h264, "-vf", mark(color), "-t", "15", "-muxrate", "1504000", path);
    feeds.set("/" + color + ".ts", readFileSync(path));
  }
  return { library, feeds };
}

async function until(read) {
  for (let i = 0; i < 150; i++) {
    const ready = await read();
    if (ready) return ready;
    await delay(200);
  }
  throw Error("Fixture did not become ready");
}

export async function withFixture(browser, run) {
  const folder = mkdtempSync(join(tmpdir(), "bosh-frames-"));
  let server, source, context;
  try {
    const { library, feeds } = media(folder);
    source = createServer((req, res) => {
      if (req.url === "/list.m3u") {
        res.end(
          "#EXTM3U\n" +
            [...feeds.keys()]
              .map(
                (path, i) =>
                  `#EXTINF:-1 tvg-chno="${i + 1}",${i ? "Blue" : "Red"}\nhttp://127.0.0.1:${source.address().port}${path}\n`,
              )
              .join(""),
        );
        return;
      }
      const feed = feeds.get(req.url);
      if (!feed) return res.writeHead(404).end();
      res.setHeader("content-type", "video/mp2t");
      // 100 transport packets per 100 ms at the fixture's fixed mux rate.
      let offset = 0;
      const send = () => {
        if (offset >= feed.length) return res.end();
        res.write(feed.subarray(offset, offset + 18800));
        offset += 18800;
      };
      send();
      const timer = setInterval(send, 100);
      res.on("close", () => clearInterval(timer));
    });
    source.listen(0, "127.0.0.1");
    await once(source, "listening");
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
    const lib = await api("libraries", { name: "Clips", kind: "movies", locations: [{ root: library }] });
    await api("live/providers", {
      integration: "m3u",
      name: "Colors",
      settings: { address: `http://127.0.0.1:${source.address().port}/list.m3u` },
      connection_limit: 1,
    });
    const works = await until(async () => {
      const { items } = await api("libraries/" + lib.id + "/works");
      if (items.length !== 4) return;
      const full = await Promise.all(items.map((item) => api("works/" + item.id)));
      if (full.every((item) => item.duration_ms)) return Object.fromEntries(full.map((item) => [item.title, item]));
    });
    const channels = await until(async () => {
      const { items } = await api("live/channels");
      if (items.length === 2) return items;
    });

    await run({ context, api, works, channels });
  } finally {
    await context?.close();
    if (server?.kill()) await once(server, "exit");
    source?.close();
    source?.closeAllConnections();
    rmSync(folder, { recursive: true, force: true });
  }
}
