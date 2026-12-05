// Administration reads, and the pages that use them
// (specs/accounts.md#confirming-for-administration): every query whose
// route is an administration one (`x-access` `admin` or `admin_session`),
// and every file outside the administration pages that imports one. Such a
// read, made while the confirmation has lapsed, is refused; away from
// administration it never asks for the password, so a page that shows it
// shows nothing in its place. Each file listed here was checked for that;
// a new one fails until it is.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const src = dirname(fileURLToPath(import.meta.url));
const document = JSON.parse(readFileSync(join(src, "../../crates/api/openapi.json"), "utf8")) as {
  paths: Record<string, Record<string, { "x-access"?: string }>>;
};

/** The administration pages: Settings (its users, moving in), Activity and setting up. */
const ADMINISTRATION = ["activity/", "movingIn/", "settings/", "setup/", "users/"];

/** Files outside them that use an administration read, and why that's right. */
const CHECKED: Record<string, string> = {
  // Settings → Live TV's pages, kept beside Live TV's own.
  "live/AddProvider.tsx": "Settings → Live TV",
  "live/Channels.tsx": "Settings → Live TV",
  "live/Choose.tsx": "Settings → Live TV",
  "live/Groups.tsx": "Settings → Live TV",
  "live/Guides.tsx": "Settings → Live TV",
  "live/Providers.tsx": "Settings → Live TV (NoProvider, which the guide shows, reads nothing)",
  "live/SchedulesDirect.tsx": "Settings → Live TV",
  "live/parts.tsx": "LiveTabs, Settings → Live TV's tabs",
  // "See as", for an administrator: asked for by the person, so it asks.
  "collections/Editor.tsx": "See as",
};

function files(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return files(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\.|\.d\.ts$/.test(entry.name) ? [path] : [];
  });
}

test("administration reads are used only by administration pages, and the files checked", () => {
  const administration = new Set(
    Object.entries(document.paths)
      .filter(([, operations]) => /^admin/.test(operations.get?.["x-access"] ?? ""))
      .map(([path]) => path),
  );
  expect(administration.has("/api/v1/accounts")).toBe(true);
  const all = files(src);
  const text = new Map(all.map((file) => [file, readFileSync(file, "utf8")]));

  // What each file exports that reads an administration route.
  const reads = new Map<string, Set<string>>();
  for (const [file, source] of text)
    for (const block of source.split(/^(?=export )/m)) {
      const name = /^export (?:async )?(?:const|function) (\w+)/.exec(block)?.[1];
      if (!name) continue;
      if ([...block.matchAll(/api\.GET\("([^"]+)"/g)].some(([, path]) => administration.has(path!)))
        reads.set(file, (reads.get(file) ?? new Set()).add(name));
    }
  expect(reads.size).toBeGreaterThan(0);

  // The files that import one, outside the administration pages.
  const using = new Set<string>();
  for (const [file, source] of text) {
    const at = relative(src, file).split(sep).join("/");
    if (ADMINISTRATION.some((dir) => at.startsWith(dir))) continue;
    for (const [, names, from] of source.matchAll(/import\s*\{([^}]*)\}\s*from\s*"(\.[^"]+)"/g)) {
      const base = resolve(dirname(file), from!);
      const target = [`${base}.ts`, `${base}.tsx`, join(base, "index.ts")].find((path) => reads.has(path));
      if (!target) continue;
      const imported = names!.split(",").map((name) => name.trim().replace(/^type\s+/, "").split(/\s+as\s+/)[0]);
      if (imported.some((name) => reads.get(target)!.has(name!))) using.add(at);
    }
  }
  expect([...using].sort()).toEqual(Object.keys(CHECKED).sort());
});
