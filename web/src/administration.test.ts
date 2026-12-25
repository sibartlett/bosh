// Administration reads, and the pages that use them
// (specs/accounts.md#confirming-for-administration): every read whose
// route is an administration one (`x-access` `admin` or `admin_session`)
// or is one about another's (`own_or_admin_session`; but the queue, `OWN`),
// and every file outside the administration pages that makes one or
// imports one. Such a read, made while the confirmation has lapsed, is
// refused, and away from administration it asks for the password only
// where it sends `ASKS` (the person asked for it): a page that shows it
// shows nothing in its place. Each file listed here was checked for that;
// a new one fails until it is. It looks one import deep: a component that
// uses an imported read counts its own file, not the files that use it.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const src = fileURLToPath(import.meta.url).replace(/administration\.test\.ts$/, "");
const document = JSON.parse(readFileSync(join(src, "../../crates/api/openapi.json"), "utf8")) as {
  paths: Record<string, Record<string, { "x-access"?: string }>>;
};

/** The administration pages: Settings (its users, moving in) and Activity. */
const ADMINISTRATION = ["activity/", "movingIn/", "settings/", "users/"];

/** Another's only in Activity: the rest ask it about what their own profile plays, which needs no confirming. */
const OWN = "/api/v1/playback/{session}/queue";

/** Files outside them that make or import an administration read, and why that's right. */
const CHECKED: Record<string, string> = {
  "shell/Attention.tsx": "administrators only, omitting tasks when confirmation lapses",
  // Settings → Live TV's pages, kept beside Live TV's own.
  "live/AddProvider.tsx": "Settings → Live TV",
  "live/Channels.tsx": "Settings → Live TV",
  "live/Choose.tsx": "Settings → Live TV",
  "live/Groups.tsx": "Settings → Live TV",
  "live/Guides.tsx": "Settings → Live TV",
  "live/LiveSettings.tsx": "Settings → Live TV",
  "live/Providers.tsx": "Settings → Live TV (NoProvider, which the guide shows, reads nothing)",
  "live/SchedulesDirect.tsx": "Settings → Live TV",
  "live/parts.tsx": "LiveTabs, Settings → Live TV's tabs",
  "live/data.ts": "Settings → Live TV's reads, kept beside the guide's",
  // Setting up: an administration page (`setup/progress`, shown everywhere, reads none).
  "setup/PlaybackStep.tsx": "first-run setup",
  "setup/PlexStep.tsx": "first-run setup",
  "setup/Ready.tsx": "first-run setup",
  "setup/ServerStep.tsx": "first-run setup",
  // Settings → Users → Sign-in, kept with single sign-on's other pages.
  "sso/ProviderForm.tsx": "Settings → Users → Sign-in",
  "sso/SettingsSignIn.tsx": "Settings → Users → Sign-in",
  "sso/data.ts": "Settings → Users → Sign-in's reads and an account's links, kept beside the sign-in page's",
  // Settings → Users → Sign-in's two-step and password sections, kept with two-step sign-in's other screens.
  "twoStep/SettingsSections.tsx": "Settings → Users → Sign-in",
  "twoStep/data.ts": "Settings → Users → Sign-in's read, kept beside the sign-in page's and Account's",
  // Settings → Users → Sign-in's passkeys section, kept with passkeys' other screens.
  "passkeys/Settings.tsx": "Settings → Users → Sign-in",
  // Asked for by the person (`ASKS`), so a lapsed confirmation asks.
  "collections/Editor.tsx": "See as",
  "ui/FolderPicker.tsx": "choosing a folder",
  // A profile of the person's own account, which is no administration.
  "account/AppearancePart.tsx": "Account's own profiles",
  "account/PinPart.tsx": "Account's own profiles",
  "account/ProfileArea.tsx": "Account's own profiles",
  "account/ProfilesArea.tsx": "Account's own profiles",
  "account/data.ts": "Account's own profiles",
  // A profile's limits: another account's in Settings → Users, their own account's in Account.
  "limits/LimitsEditor.tsx": "Settings → Users, and Account's own profiles",
  "limits/SeesPanel.tsx": "Settings → Users, and Account's own profiles",
  "limits/data.ts": "the limits editor's reads",
};

/** `path` relative to `src`, with `/` between its parts. */
const within = (path: string) => path.replace(/\\/g, "/");

/** An import's file, from the folder (relative to `src`) of the file importing it. */
function joined(folder: string, from: string): string {
  const parts = folder.split("/").filter(Boolean);
  for (const part of from.split("/"))
    if (part === "..") parts.pop();
    else if (part !== ".") parts.push(part);
  return parts.join("/");
}

test("administration reads are used only by administration pages, and the files checked", () => {
  const administration = new Set(
    Object.entries(document.paths)
      .filter(([, operations]) => /^(admin|own_or_admin_session$)/.test(operations.get?.["x-access"] ?? ""))
      .map(([path]) => path)
      .filter((path) => path !== OWN),
  );
  // Settings' own reads, which the server refuses until confirmed, say so.
  for (const path of ["/api/v1/accounts", "/api/v1/folders", "/api/v1/server/settings", "/api/v1/network/settings"])
    expect(administration.has(path), path).toBe(true);
  const files = readdirSync(src, { recursive: true, encoding: "utf8" })
    .map(within)
    .filter((file) => /\.tsx?$/.test(file) && !/\.test\.|\.d\.ts$/.test(file));
  const text = new Map(files.map((file) => [file, readFileSync(join(src, file), "utf8")]));
  const readsAdministration = (code: string) =>
    [...code.matchAll(/api\.GET\("([^"]+)"/g)].some(([, path]) => administration.has(path!));

  // What each file exports that reads an administration route.
  const reads = new Map<string, Set<string>>();
  for (const [file, source] of text)
    for (const block of source.split(/^(?=export )/m)) {
      const name = /^export (?:async )?(?:const|function) (\w+)/.exec(block)?.[1];
      if (name && readsAdministration(block)) reads.set(file, (reads.get(file) ?? new Set()).add(name));
    }

  // The files outside the administration pages that make one or import one.
  const using = new Set<string>();
  for (const [file, source] of text) {
    if (ADMINISTRATION.some((dir) => file.startsWith(dir))) continue;
    if (readsAdministration(source)) using.add(file);
    const folder = file.slice(0, file.lastIndexOf("/") + 1);
    for (const [, names, from] of source.matchAll(/import\s*\{([^}]*)\}\s*from\s*"(\.[^"]+)"/g)) {
      const base = joined(folder, from!);
      const target = [`${base}.ts`, `${base}.tsx`, `${base}/index.ts`].find((path) => reads.has(path));
      if (!target) continue;
      const imported = names!.split(",").map(
        (name) =>
          name
            .trim()
            .replace(/^type\s+/, "")
            .split(/\s+as\s+/)[0],
      );
      if (imported.some((name) => reads.get(target)!.has(name!))) using.add(file);
    }
  }
  expect([...using].sort()).toEqual(Object.keys(CHECKED).sort());
});
