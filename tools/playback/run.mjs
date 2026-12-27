import { execFileSync } from "node:child_process";
import { machine, type } from "node:os";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";
import { withFixture } from "./fixture.mjs";
import { trial } from "./trial.mjs";

const revision = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const events = [];
const browser = await chromium.launch();
try {
  await withFixture(browser, async (setup) => {
    for (let i = 0; i < 6; i++) await trial(setup, events);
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
        workload: "playback-v1",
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
