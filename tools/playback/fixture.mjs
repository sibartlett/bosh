// Only a fresh loopback server. Its data, account, media and two feeds live for one run.
import { addMovies, until, withServer } from "../benchmark-server.mjs";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

function media(folder, constrained) {
  const library = join(folder, "clips");
  mkdirSync(library);
  const ffmpeg = (...args) => execFileSync("ffmpeg", ["-v", "error", "-nostdin", ...args]);
  const size = constrained ? "960x540" : "320x180";
  const picture = ["-f", "lavfi", "-i", `testsrc2=size=${size}:rate=24`];
  const sound = ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-c:a", "aac"];
  const h264 = ["-c:v", "libx264", "-preset", "ultrafast", "-g", "24"];
  if (constrained) h264.push("-b:v", "2400k", "-maxrate", "2800k", "-bufsize", "4800k");
  const side = constrained ? 128 : 64;
  const mark = (color) => `drawbox=x=0:y=0:w=${side}:h=${side}:t=fill:c=${color}`;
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
  ffmpeg("-i", mp4, "-t", "88", "-c", "copy", "-movflags", "+faststart", join(library, "Return.mp4"));
  ffmpeg("-i", mp4, "-t", "89", "-c", "copy", join(library, "Continue.mkv"));
  ffmpeg("-i", mp4, "-c", "copy", join(library, "Remux.mkv"));
  ffmpeg(
    "-i",
    mp4,
    "-c:v",
    "mpeg2video",
    ...(constrained ? ["-b:v", "2400k"] : []),
    "-g",
    "24",
    "-c:a",
    "copy",
    join(library, "Transcode.mkv"),
  );
  const feeds = new Map();
  for (const color of ["red", "blue"]) {
    const path = join(folder, color + ".ts");
    ffmpeg(...picture, ...sound, ...h264, "-vf", mark(color), "-t", "15", "-muxrate", "1504000", path);
    feeds.set("/" + color + ".ts", readFileSync(path));
  }
  return { library, feeds };
}

export async function withFixture(browser, run, { constrained = false } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "bosh-frames-"));
  let source;
  try {
    const { library, feeds } = media(folder, constrained);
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
    await withServer(browser, folder, async ({ context, api }) => {
      const lib = await addMovies(api, "Clips", library);
      await api("live/providers", {
        integration: "m3u",
        name: "Colors",
        settings: { address: `http://127.0.0.1:${source.address().port}/list.m3u` },
        connection_limit: 1,
      });
      const works = await until(async () => {
        const { items } = await api("libraries/" + lib.id + "/works");
        if (items.length !== 5) return;
        const full = await Promise.all(items.map((item) => api("works/" + item.id)));
        if (full.every((item) => item.duration_ms)) return Object.fromEntries(full.map((item) => [item.title, item]));
      });
      const channels = await until(async () => {
        const { items } = await api("live/channels");
        if (items.length === 2) return items;
      });

      await run({ context, api, works, channels });
    });
  } finally {
    source?.close();
    source?.closeAllConnections();
    rmSync(folder, { recursive: true, force: true });
  }
}
