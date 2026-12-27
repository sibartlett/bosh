import { execFileSync } from "node:child_process";
import { machine, type } from "node:os";
import { chromium, firefox, webkit } from "../../site/node_modules/playwright-core/index.mjs";
import { withFixture } from "./fixture.mjs";
import { trial } from "./trial.mjs";

const revision = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const events = [];
const engine = process.argv[2];
const directOnly = !!engine;
const engines = { chromium, firefox, webkit };
if (directOnly && !Object.hasOwn(engines, engine)) throw Error("Expected chromium, firefox or webkit");
const browser = await engines[engine ?? "chromium"].launch();
try {
  await withFixture(browser, async (setup) => {
    for (let i = 0; i < (directOnly ? 30 : 6); i++) await trial(setup, events, directOnly);
  });
  const cases = {};
  for (const event of events) {
    const metrics = (cases[event.name] ??= {});
    for (const key of ["frame_ms", "request_ms", "answer_ms", "playing_ms"]) {
      if (key in event) (metrics[key] ??= []).push(event[key]);
    }
  }
  console.log(
    JSON.stringify(
      {
        revision,
        system: type(),
        arch: machine(),
        workload: directOnly ? "direct-v1-" + engine : "playback-v2",
        browser: browser.version(),
        ffmpeg: execFileSync("ffmpeg", ["-version"], { encoding: "utf8" }).split(" ")[2],
        cases,
        events,
      },
      null,
      2,
    ),
  );
} finally {
  await browser.close();
}
