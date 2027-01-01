import { onlineManager } from "@tanstack/react-query";
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { forgetDoorShown } from "../signin/Door";
import { held } from "../forms/testing";
import {
  at,
  events,
  me,
  nextFrame,
  noConnection,
  serve,
  start,
  UNREACHABLE,
  type Handler,
  type Route,
} from "../testing";
import { askEvery, longerAfter } from "./backups";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const day = (d: number, h = 3) => new Date(2026, 10, d, h, 0).toISOString();
const entry = (id: string, made: string, more: object = {}) => ({
  id,
  made,
  kept_as: "daily",
  kind: "daily",
  size: 418_000_000,
  health: "checked",
  keys: true,
  uploads_left_out: 0,
  version: "0.1.0",
  ...more,
});
const facts = {
  made: day(24),
  opens: "current",
  keys: true,
  accounts: 5,
  libraries: 3,
  uploads_left_out: 0,
  version: "0.1.0",
  server_name: "Sam's server",
};

function page(more: object = {}) {
  return {
    folder: "/data/backups",
    folder_is_default: true,
    daily_at: "03:00",
    time_zone: "UTC",
    keep_daily: 7,
    keep_weekly: 4,
    next: day(26),
    last_good: day(25),
    passphrase: { set: day(2, 14), current: true },
    running: null,
    watching: 0,
    backups: [
      entry("bosh-2026-11-25-0300.backup", day(25)),
      entry("bosh-2026-11-24-0300.backup", day(24)),
      entry("bosh-2026-11-16-0300.backup", day(16), { kept_as: "weekly", kind: "daily" }),
      entry("bosh-2026-11-10-2241.backup", day(10, 22), {
        kept_as: "until_next_upgrade",
        kind: "before_upgrade",
        version: "0.0.9",
      }),
      entry("bosh-2026-11-01-0300.backup", day(1), {
        kept_as: "weekly",
        health: "damaged",
        problem: "English fallback",
        problem_reason: "unreadable",
        problem_values: { said: "the file is cut short" },
        keys: false,
      }),
    ],
    failures: [],
    ...more,
  };
}

function signedIn(more: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false, keys_needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/backups": () => ({ status: 200, body: page() }),
    ...more,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  sessionStorage.clear();
  forgetDoorShown();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  forgetShellShown();
});

test("the list groups backups as rotation keeps them, with each one's size and health", async () => {
  signedIn();
  start("/settings/backups");
  expect(await screen.findByRole("heading", { level: 1, name: "Backups" })).toBeTruthy();
  // No second "Backups" heading on show; the list's is for screen readers.
  expect(screen.getAllByRole("heading", { name: "Backups" })).toHaveLength(1);
  expect(await screen.findByText(/Last good backup/)).toBeTruthy();
  expect(screen.getByRole("heading", { name: /^Daily/ })).toBeTruthy();
  expect(screen.getByRole("heading", { name: /^Weekly/ })).toBeTruthy();
  expect(screen.getByText("Before upgrading from 0.0.9")).toBeTruthy();
  expect(screen.getAllByText("418 MB").length).toBeGreaterThan(0);
  // A damaged one says why, and can't be restored.
  expect(screen.getByText("Damaged")).toBeTruthy();
  expect(screen.getByText("Bosh couldn't read this backup. The system reported “the file is cut short”.")).toBeTruthy();
  const restores = screen.getAllByRole("button", { name: /^Restore the backup from/ });
  expect(restores).toHaveLength(4);
  expect(screen.getByText(/never takes the place of the day's backup/)).toBeTruthy();
});

test("Back up now follows the backup to its end, from the events and the list", async () => {
  let running: string | null = null;
  let backups = page().backups;
  const stream = events();
  const sent = signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ running, backups }) }),
    "POST /api/v1/server/backups": () => {
      running = "copying";
      return { status: 202 };
    },
  });
  start("/settings/backups");
  await userEvent.click(await screen.findByRole("button", { name: "Back up now" }));
  expect(await screen.findByText("Copying the database…")).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/server/backups")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Backing up…" })).toBeTruthy();
  running = "checking";
  stream.send("backups_changed", { stage: "checking" });
  expect(await screen.findByText("Adding uploads and checking it opens…")).toBeTruthy();
  running = null;
  backups = [
    entry("bosh-2026-11-26-1012.backup", day(26, 10), { kind: "manual", kept_as: "until_next_backup" }),
    ...backups,
  ];
  stream.send("backups_changed", { file: "bosh-2026-11-26-1012.backup" });
  expect(await screen.findByText("Backed up and checked.")).toBeTruthy();
  // Said once, by the notice alone: the page's other live region speaks a frame later (#482).
  await nextFrame();
  expect(screen.getByText("Backed up and checked.")).toBeTruthy();
  expect(screen.getByText("bosh-2026-11-26-1012.backup")).toBeTruthy();
  // Kept apart, in a group of its own, until the next backup (#195).
  const manual = screen.getByRole("heading", { name: /^Made with Back up now Kept apart until the next backup/ })
    .parentElement as HTMLElement;
  expect(within(manual).getAllByRole("listitem")).toHaveLength(1);
  // Its group says how it was made; the row doesn't again.
  expect(within(within(manual).getByRole("listitem")).queryByText("Made with Back up now")).toBeNull();
  expect(screen.getByRole("button", { name: "Back up now" })).toBeTruthy();
});

test("failures since the last good backup are listed with why", async () => {
  signedIn({
    "GET /api/v1/server/backups": () => ({
      status: 200,
      body: page({
        last_good: day(20),
        failures: [{ at: day(25), kind: "daily", error: "The disk holding the backup folder is full." }],
      }),
    }),
  });
  start("/settings/backups");
  expect(await screen.findByText("A backup failed since the last good one.")).toBeTruthy();
  expect(screen.getByText(/The disk holding the backup folder is full\./)).toBeTruthy();
});

test("a failure's reason is worded here, with the folder and what the system said as they are", async () => {
  const failures = [
    {
      at: day(26),
      kind: "daily",
      error: "can't use the backups folder /mnt/b: No space",
      reason: "folder_unusable",
      reason_values: { folder: "/mnt/b", said: "No space left on device (os error 28)" },
    },
    {
      at: day(25),
      kind: "manual",
      error: "the backups folder /mnt/b isn't there",
      reason: "no_folder",
      reason_values: { folder: "/mnt/b" },
    },
    { at: day(24), kind: "daily", error: "a reason from a newer server", reason: "something_new", reason_values: {} },
    {
      at: day(23),
      kind: "daily",
      error: "can't read the upload",
      reason: "upload_unreadable",
      reason_values: { path: "/data/blobs/ab/abc", said: "Is a directory (os error 21)" },
    },
    {
      at: day(22),
      kind: "manual",
      error: "this file isn't a Bosh backup",
      reason: "check_failed",
      reason_values: { problem: "not_bosh" },
    },
  ];
  signedIn({ "GET /api/v1/server/backups": () => ({ status: 200, body: page({ last_good: day(20), failures }) }) });
  start("/settings/backups");
  expect(
    await screen.findByText(/Bosh can't use the backups folder \/mnt\/b: No space left on device \(os error 28\)/),
  ).toBeTruthy();
  expect(screen.getByText(/The backups folder \/mnt\/b isn't there\. Mount it, or choose another\./)).toBeTruthy();
  expect(screen.getByText(/A reason from a newer server/), "one not known here, by the server's words").toBeTruthy();
  expect(
    screen.getByText(/An upload couldn't be read at \/data\/blobs\/ab\/abc: Is a directory \(os error 21\)/),
  ).toBeTruthy();
  expect(screen.getByText(/This file isn't a Bosh backup\./)).toBeTruthy();
});

test("the passphrase is set twice over, 12 characters at least; without one, backups say they leave the keys out", async () => {
  let passphrase: object | null = null;
  const sent = signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ passphrase }) }),
    "PUT /api/v1/server/backups/passphrase": () => {
      passphrase = { set: day(26, 10), current: true };
      return { status: 200, body: passphrase };
    },
  });
  start("/settings/backups");
  expect(await screen.findByText("Backups leave out the server's keys.")).toBeTruthy();
  expect(screen.getByText("If the passphrase is lost")).toBeTruthy();
  await userEvent.click(screen.getAllByRole("button", { name: "Set a passphrase…" })[0]!);
  const dialog = await screen.findByRole("dialog", { name: "A passphrase for the keys" });
  const set = within(dialog).getByRole("button", { name: "Set the passphrase" });
  expect(set.getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("Passphrase"), "too short");
  await userEvent.click(within(dialog).getByRole("button", { name: "Set the passphrase" }));
  expect(within(dialog).getByText("Use at least 12 characters.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByLabelText("Passphrase")));
  await userEvent.clear(within(dialog).getByLabelText("Passphrase"));
  await userEvent.type(within(dialog).getByLabelText("Passphrase"), "correct horse battery");
  await userEvent.type(within(dialog).getByLabelText("The same again"), "correct horse batter");
  await userEvent.click(within(dialog).getByRole("button", { name: "Set the passphrase" }));
  expect(within(dialog).getByText("The two don't match.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("The same again"), "y");
  await userEvent.click(within(dialog).getByRole("button", { name: "Set the passphrase" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/server/backups/passphrase").map((s) => s.body)).toEqual([
      { passphrase: "correct horse battery" },
    ]),
  );
  expect(await screen.findByText("Passphrase set. The next backup carries the keys.")).toBeTruthy();
  // Said once, by the notice alone.
  await nextFrame();
  expect(screen.getByText("Passphrase set. The next backup carries the keys.")).toBeTruthy();
  await waitFor(() => expect(screen.queryByText("Backups leave out the server's keys.")).toBeNull());

  // Changed again, it's put in anew, to be heard again.
  const before = screen.getByText("Passphrase set. The next backup carries the keys.");
  await userEvent.click(screen.getByRole("button", { name: "Change the passphrase…" }));
  const again = await screen.findByRole("dialog");
  await userEvent.type(within(again).getByLabelText("Passphrase"), "another horse battery");
  await userEvent.type(within(again).getByLabelText("The same again"), "another horse battery");
  await userEvent.click(
    within(again)
      .getAllByRole("button")
      .find((b) => /passphrase$/.test(b.textContent))!,
  );
  await waitFor(() => expect(before.isConnected).toBe(false));
  expect(screen.getByText("Passphrase set. The next backup carries the keys.")).toBeTruthy();
});

test("the time and the folder save; a folder that isn't a full path isn't sent", async () => {
  const sent = signedIn({
    "PATCH /api/v1/server/backups/settings": (body) => ({ status: 200, body: page(body as object) }),
  });
  start("/settings/backups");
  await userEvent.selectOptions(await screen.findByLabelText("Each day at"), "05:00");
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/server/backups/settings").map((s) => s.body)).toEqual([
      { daily_at: "05:00" },
    ]),
  );
  const folder = screen.getByLabelText("Folder on the server");
  await userEvent.clear(folder);
  await userEvent.type(folder, "backups");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(screen.getByText(/Enter a full path on the server/)).toBeTruthy();
  await userEvent.clear(folder);
  await userEvent.type(folder, "/volume1/backups");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/server/backups/settings").at(-1)?.body).toEqual({
      folder: "/volume1/backups",
    }),
  );
});

test("the time keeps the focus as it saves, and sends one chosen meanwhile after it", async () => {
  let saved = "03:00";
  const save = held();
  const sent = signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ daily_at: saved }) }),
    "PATCH /api/v1/server/backups/settings": async (body, url) => {
      await save.route(body, url);
      saved = (body as { daily_at: string }).daily_at;
      return { status: 200, body: page({ daily_at: saved }) };
    },
  });
  const patches = () => sent.filter((s) => s.route === "PATCH /api/v1/server/backups/settings").map((s) => s.body);
  start("/settings/backups");
  const time = await screen.findByLabelText<HTMLSelectElement>("Each day at");
  await userEvent.selectOptions(time, "05:00");
  await waitFor(() => expect(patches()).toEqual([{ daily_at: "05:00" }]));
  expect(time.disabled).toBe(false);
  expect(document.activeElement).toBe(time);
  await userEvent.selectOptions(time, "06:00");
  expect(time.value).toBe("06:00");
  expect(patches()).toHaveLength(1);
  await save.answer({ status: 200 });
  await waitFor(() => expect(patches()).toEqual([{ daily_at: "05:00" }, { daily_at: "06:00" }]));
  expect(time.value).toBe("06:00");
  await save.answer({ status: 200 });
  await waitFor(() => expect(screen.getAllByText("Saved").length).toBeGreaterThan(0));
  expect(time.value).toBe("06:00");
  expect(document.activeElement).toBe(time);
});

test("a folder the environment sets is shown with what sets it and why it can't be used, not changed", async () => {
  signedIn({
    "GET /api/v1/server/backups": () => ({
      status: 200,
      body: page({
        folder: "/backups",
        folder_is_default: false,
        folder_set_by: "environment",
        folder_problem: { error: "English", reason: "no_folder", reason_values: { folder: "/backups" } },
      }),
    }),
  });
  start("/settings/backups");
  const where = (await screen.findByRole("heading", { name: "Where" })).closest("section")!;
  expect(within(where).getByText("/backups")).toBeTruthy();
  const line = within(where).getByText(/^Set by/);
  expect(line.textContent).toBe("Set by BOSH_BACKUP_DIR in the server’s environment.");
  expect(within(where).getByText("Bosh can’t back up to this folder.")).toBeTruthy();
  expect(within(where).getByText(/The backups folder \/backups isn't there\./)).toBeTruthy();
  expect(within(where).queryByRole("textbox")).toBeNull();
  expect(within(where).queryByRole("button")).toBeNull();
});

test("restoring checks the backup, asks for its passphrase, says what's replaced, then waits for the restart and signs in again", async () => {
  // A date in another year is written with it.
  vi.setSystemTime("2026-12-01T12:00:00Z");
  let restored = false;
  let reachable = true;
  const sent = signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ watching: 2 }) }),
    "GET /api/v1/server/backups/bosh-2026-11-24-0300.backup/check": () => ({ status: 200, body: facts }),
    "POST /api/v1/server/backups/restore": (body) => {
      if ((body as { passphrase?: string }).passphrase !== "right one here")
        return {
          status: 422,
          body: { code: "wrong_passphrase", message: "That passphrase doesn't open this backup's keys." },
        };
      restored = true;
      return { status: 202, body: { backed_up_first: "bosh-2026-11-26-1014.backup" } };
    },
    "GET /api/v1/me": () =>
      !reachable
        ? { status: 502, raw: "" }
        : restored
          ? { status: 401, body: { code: "unauthorized", message: "Sign in first." } }
          : { status: 200, body: me },
  });
  start("/settings/backups");
  const rows = await screen.findAllByRole("button", { name: /^Restore the backup from/ });
  await userEvent.click(rows[1]!);
  const dialog = await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ });
  expect(await within(dialog).findByText("Sam's server")).toBeTruthy();
  expect(within(dialog).getByText(/5 accounts, 3 libraries and the server.s keys/)).toBeTruthy();
  expect(within(dialog).getByText(/Everything since November 24/)).toBeTruthy();
  expect(within(dialog).getByText("2 people are watching now: their playback stops.")).toBeTruthy();
  expect(within(dialog).getByText(/First, Bosh backs up the server as it is now/)).toBeTruthy();
  const confirm = within(dialog).getByRole("button", { name: "Replace everything with November 24's backup" });
  // Asked for first: no passphrase, nothing sent.
  await userEvent.click(confirm);
  expect(within(dialog).getByText("Enter the backup passphrase.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("Backup passphrase"), "the wrong one");
  await userEvent.click(confirm);
  const again = await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ });
  expect(await within(again).findByText(/doesn't open this backup's keys/)).toBeTruthy();
  expect(within(again).getByRole("button", { name: "Restore without the keys instead…" })).toBeTruthy();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await userEvent.type(within(again).getByLabelText("Backup passphrase"), "right one here");
  await userEvent.click(within(again).getByRole("button", { name: "Replace everything with November 24's backup" }));
  const screenDialog = await screen.findByRole("dialog", { name: "Restoring Sam's server" });
  expect(await within(screenDialog).findByText("Saved as bosh-2026-11-26-1014.backup")).toBeTruthy();
  expect(within(screenDialog).getByText(/This page waits for it/)).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/server/backups/restore").at(-1)?.body).toEqual({
    backup: "bosh-2026-11-24-0300.backup",
    passphrase: "right one here",
  });
  // The server goes away while it restarts, then comes back with no sessions.
  reachable = false;
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  reachable = true;
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  await waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(await screen.findByText(/restored from its backup of November 24/)).toBeTruthy();
});

test("a file is uploaded and checked before it's restored; a damaged or newer one says so and changes nothing", async () => {
  let answer: ReturnType<Handler> = {
    status: 422,
    body: {
      code: "backup_damaged",
      message: "It doesn't open.",
      details: { reason: "inconsistent", reason_values: { said: "missing row" } },
    },
  };
  const sent = signedIn({ "POST /api/v1/server/backups/uploads": () => answer });
  start("/settings/backups");
  await userEvent.click(await screen.findByRole("button", { name: "Restore from a file…" }));
  const dialog = await screen.findByRole("dialog", { name: "Restore from a file" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  expect(within(dialog).getByText("Choose a .backup file.")).toBeTruthy();
  const file = new File(["SQLite format 3"], "bosh-2026-11-18-0300.backup");
  await userEvent.upload(dialog.querySelector<HTMLInputElement>("input[type=file]")!, file);
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  expect(await within(dialog).findByText("This file isn't a Bosh backup, or it's damaged.")).toBeTruthy();
  expect(within(dialog).getByText(/integrity check.*missing row/)).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/server/backups/uploads")?.headers.get("Content-Type")).toBe(
    "application/octet-stream",
  );
  answer = { status: 422, body: { code: "backup_newer", message: "It's from Bosh 0.3.0; this server is 0.1.0." } };
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  expect(await within(dialog).findByText("This backup is from a newer Bosh.")).toBeTruthy();
  expect(within(dialog).getByText(/Update this server first/)).toBeTruthy();
  answer = { status: 200, body: { upload: "u1", backup: { ...facts, made: day(18), keys: false } } };
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  const ask = await screen.findByRole("dialog", { name: /^Restore the backup from November 18/ });
  expect(within(ask).getByText("This backup's keys aren't in it.")).toBeTruthy();
  expect(within(ask).queryByLabelText("Backup passphrase")).toBeNull();
});

test("an uploaded file the server no longer has is chosen again", async () => {
  signedIn({
    "POST /api/v1/server/backups/uploads": () => ({
      status: 200,
      body: { upload: "u1", backup: { ...facts, keys: false } },
    }),
    "POST /api/v1/server/backups/restore": () => ({
      status: 404,
      body: { code: "not_found", message: "No such backup or upload." },
    }),
  });
  start("/settings/backups");
  await userEvent.click(await screen.findByRole("button", { name: "Restore from a file…" }));
  const dialog = await screen.findByRole("dialog", { name: "Restore from a file" });
  await userEvent.upload(dialog.querySelector<HTMLInputElement>("input[type=file]")!, new File(["x"], "old.backup"));
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  const ask = await screen.findByRole("dialog", { name: /^Restore the backup from/ });
  await userEvent.click(within(ask).getByRole("button", { name: /^Replace everything with/ }));
  const again = await screen.findByRole("dialog", { name: "Restore from a file" });
  expect(within(again).getByText(/The uploaded file is gone/)).toBeTruthy();
});

test("the next backup says tomorrow, with its time", async () => {
  const tomorrow = new Date();
  tomorrow.setDate(tomorrow.getDate() + 1);
  tomorrow.setHours(3, 0, 0, 0);
  signedIn({ "GET /api/v1/server/backups": () => ({ status: 200, body: page({ next: tomorrow.toISOString() }) }) });
  start("/settings/backups");
  expect(await screen.findByText(/Next: tomorrow at 3:00\sAM\./)).toBeTruthy();
});

test("an upload the server wants confirmed asks for the password, then sends the file again", async () => {
  let confirmed = false;
  const sent = signedIn({
    "POST /api/v1/server/backups/uploads": () =>
      confirmed
        ? { status: 200, body: { upload: "u1", backup: facts } }
        : { status: 403, body: { code: "confirmation_required", message: "Confirm it's you first." } },
    "POST /api/v1/auth/confirm": () => {
      confirmed = true;
      return { status: 204 };
    },
  });
  start("/settings/backups");
  await userEvent.click(await screen.findByRole("button", { name: "Restore from a file…" }));
  const dialog = await screen.findByRole("dialog", { name: "Restore from a file" });
  await userEvent.upload(
    dialog.querySelector<HTMLInputElement>("input[type=file]")!,
    new File(["SQLite format 3"], "b.backup"),
  );
  await userEvent.click(within(dialog).getByRole("button", { name: "Check it" }));
  const prompt = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(prompt).getByLabelText("Password"), "right");
  await userEvent.click(within(prompt).getByRole("button", { name: "Confirm" }));
  expect(await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ })).toBeTruthy();
  const uploads = sent.filter((s) => s.route === "POST /api/v1/server/backups/uploads");
  expect(uploads).toHaveLength(2);
  expect(uploads.map((s) => s.body)).toEqual(["SQLite format 3", "SQLite format 3"]);
});

test("a restore's steps follow the stages the server reaches, not the answer alone (#195)", async () => {
  // A date in another year is written with it.
  vi.setSystemTime("2026-12-01T12:00:00Z");
  let restoring: string | null = null;
  let answer: () => void = () => {};
  const stream = events();
  signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ restoring }) }),
    "GET /api/v1/server/backups/bosh-2026-11-24-0300.backup/check": () => ({ status: 200, body: facts }),
  });
  // The restore's answer comes only once it's ready.
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (new URL(request.url).pathname === "/api/v1/server/backups/restore") {
      await new Promise<void>((done) => (answer = done));
      return new Response(JSON.stringify({ backed_up_first: "bosh-2026-11-26-1014.backup" }), {
        status: 202,
        headers: { "Content-Type": "application/json" },
      });
    }
    return served(request);
  });
  start("/settings/backups");
  const rows = await screen.findAllByRole("button", { name: /^Restore the backup from/ });
  await userEvent.click(rows[1]!);
  const dialog = await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ });
  await userEvent.type(await within(dialog).findByLabelText("Backup passphrase"), "right one here");
  await userEvent.click(within(dialog).getByRole("button", { name: "Replace everything with November 24's backup" }));
  const restoreScreen = await screen.findByRole("dialog", { name: "Restoring Sam's server" });
  const step = (name: RegExp) => within(restoreScreen).getByText(name, { selector: "strong" }).textContent;
  expect(step(/^Checking the backup/)).toBe("Checking the backup, in progress");
  for (const [stage, now] of [
    ["unlocking", /^Unlocking the keys/],
    ["copying", /^Putting the backup in place/],
    ["backing_up", /^Backing up the server as it is now/],
  ] as const) {
    restoring = stage;
    stream.send("backups_changed", { restore: stage });
    await waitFor(() => expect(step(now)).toMatch(/in progress$/));
  }
  expect(step(/^Checking the backup/)).toBe("Checking the backup, done");
  expect(step(/^Restarting on the backup/)).toBe("Restarting on the backup");
  answer();
  await waitFor(() => expect(step(/^Restarting on the backup/)).toBe("Restarting on the backup, in progress"));
  expect(within(restoreScreen).getByText("Saved as bosh-2026-11-26-1014.backup")).toBeTruthy();
});

test("a restore under way when the page opens is followed on its screen, and one that stops says so (#195)", async () => {
  let restoring: string | null = "copying";
  const stream = events();
  signedIn({ "GET /api/v1/server/backups": () => ({ status: 200, body: page({ restoring }) }) });
  start("/settings/backups");
  const restoreScreen = await screen.findByRole("dialog", { name: "Restoring Sam's server" });
  expect(within(restoreScreen).getByText("It carries on if you close this page.")).toBeTruthy();
  // The screen opens at the first step, and moves on to the server's.
  await puttingInPlace();
  // Whether it unlocked keys wasn't seen here: it doesn't say which.
  expect(within(restoreScreen).getByText(/^Unlocking the keys, if it holds them/, { selector: "strong" })).toBeTruthy();
  stream.send("backups_changed", { restore: "backing_up", keys: false });
  expect(await within(restoreScreen).findByText(/^Keeping this server's keys/, { selector: "strong" })).toBeTruthy();
  restoring = null;
  stream.send("backups_changed", { restore: "failed" });
  expect(await screen.findByText("The restore stopped part-way. Nothing was changed.")).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Restoring Sam's server" })).toBeNull();
});

test.each([true, false])("following a restore after copying began knows whether it unlocks keys (%s)", async (keys) => {
  signedIn({
    "GET /api/v1/server/backups": () => ({ status: 200, body: page({ restoring: "copying", restoring_keys: keys }) }),
  });
  start("/settings/backups");
  const dialog = await screen.findByRole("dialog", { name: "Restoring Sam's server" });
  expect(
    within(dialog).getByText(keys ? /^Unlocking the keys$/ : /^Keeping this server's keys$/, {
      selector: "strong",
    }),
  ).toBeTruthy();
});

/** A restore of November 24's backup whose answer never comes: a proxy gave up waiting. */
async function restoreUnanswered(state: {
  restoring: string | null;
  back?: boolean;
  byHand?: boolean;
  sent?: () => void;
}) {
  const signedOut = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
  signedIn({
    "GET /api/v1/me": () => (state.back ? signedOut : { status: 200, body: me }),
    "GET /api/v1/server/backups": () =>
      state.back
        ? signedOut
        : { status: 200, body: page({ restoring: state.restoring, restart_by_hand: state.byHand ?? false }) },
    "GET /api/v1/server/backups/bosh-2026-11-24-0300.backup/check": () => ({
      status: 200,
      body: { ...facts, keys: false },
    }),
    "POST /api/v1/server/backups/restore": () => {
      state.sent?.();
      return { status: 504, raw: "" };
    },
  });
  start("/settings/backups");
  const rows = await screen.findAllByRole("button", { name: /^Restore the backup from/ });
  await userEvent.click(rows[1]!);
  const dialog = await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await userEvent.click(await within(dialog).findByRole("button", { name: /^Replace everything with/ }));
}

const puttingInPlace = () =>
  waitFor(() =>
    expect(screen.getByText(/^Putting the backup in place/, { selector: "strong" }).textContent).toMatch(
      /in progress$/,
    ),
  );

test("a restore whose answer is lost is followed by its stages, and says so if it then stops", async () => {
  const state: { restoring: string | null } = { restoring: "copying" };
  await restoreUnanswered(state);
  await puttingInPlace();
  state.restoring = null;
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  expect(await screen.findByText("The restore stopped part-way. Nothing was changed.")).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Restoring Sam's server" })).toBeNull();
});

test("a restore whose answer is lost still ends at sign-in once the server is back on the backup", async () => {
  const state = { restoring: "copying", back: false };
  await restoreUnanswered(state);
  await puttingInPlace();
  state.back = true;
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 4));
  await waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(await screen.findByText(/restored from its backup of November 24/)).toBeTruthy();
});

test("a restore whose answer is lost says to restart a server that can't restart itself", async () => {
  const state = { restoring: "copying", byHand: false };
  await restoreUnanswered(state);
  await puttingInPlace();
  Object.assign(state, { restoring: "ready", byHand: true });
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  expect(await screen.findByText(/^Bosh can't restart itself here/)).toBeTruthy();
});

test("a restore whose answer is lost isn't said to have stopped until the server says so", async () => {
  const state = { restoring: null, sent: () => onlineManager.setOnline(false) };
  try {
    await restoreUnanswered(state);
    const restoring = await screen.findByRole("dialog", { name: "Restoring Sam's server" });
    await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
    expect(restoring.isConnected).toBe(true);
    // Said to be taking a while, rather than nothing.
    await act(() => vi.advanceTimersByTimeAsync(longerAfter));
    expect(await screen.findByText("It's taking longer than usual.")).toBeTruthy();
    act(() => onlineManager.setOnline(true));
    expect(await screen.findByText("The restore stopped part-way. Nothing was changed.")).toBeTruthy();
  } finally {
    onlineManager.setOnline(true);
  }
});

test("a restore ready on a server that can't restart itself says to restart it, from the events", async () => {
  let restoring = "backing_up";
  const stream = events();
  signedIn({
    "GET /api/v1/server/backups": () => ({
      status: 200,
      body: page({ restoring, restoring_keys: false, restart_by_hand: restoring === "ready" }),
    }),
  });
  start("/settings/backups");
  await screen.findByRole("dialog", { name: "Restoring Sam's server" });
  restoring = "ready";
  stream.send("backups_changed", { restore: "ready", keys: false });
  expect(await screen.findByText(/^Bosh can't restart itself here/)).toBeTruthy();
});

test("with no connection, a restore isn't followed as under way: its question says why, and nothing's sent later", async () => {
  const sent = signedIn({
    "GET /api/v1/server/backups/bosh-2026-11-24-0300.backup/check": () => ({
      status: 200,
      body: { ...facts, keys: false },
    }),
  });
  const { client } = start("/settings/backups");
  const rows = await screen.findAllByRole("button", { name: /^Restore the backup from/ });
  await userEvent.click(rows[1]!);
  const replace = await screen.findByRole("button", { name: /^Replace everything with/ });
  const { back } = noConnection(client);
  await userEvent.click(replace);
  const dialog = await screen.findByRole("dialog", { name: /^Restore the backup from November 24/ });
  expect(await within(dialog).findByText(UNREACHABLE)).toBeTruthy();
  await back();
  expect(sent.some((s) => s.route === "POST /api/v1/server/backups/restore")).toBe(false);
});
