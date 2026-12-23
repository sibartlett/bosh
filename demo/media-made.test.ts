import { expect, test } from "bun:test";
import { mkdtemp, rm, utimes, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { upToDate } from "./media-made";

test("media is made again when it's missing or anything it's made from is newer", async () => {
  const folder = await mkdtemp(join(tmpdir(), "bosh-media-"));
  try {
    const at = async (name: string, seconds: number) => {
      const path = join(folder, name);
      await writeFile(path, "");
      await utimes(path, seconds, seconds);
      return path;
    };
    const video = await at("video.mp4", 2000);
    const older = await at("older.mp4", 1000);
    expect(await upToDate(join(folder, "none"), video)).toBe(false);
    expect(await upToDate(await at("made.json", 3000), video, older)).toBe(true);
    expect(await upToDate(await at("made.json", 2000), video)).toBe(true);
    expect(await upToDate(await at("made.json", 1500), older, video)).toBe(false);
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});
