import { act, cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { askEvery } from "../settings/backups";
import { forgetDoorShown } from "../signin/Door";
import { at, noConnection, serve, start, UNREACHABLE, type Handler } from "../testing";
import { forgetProgress } from "./progress";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await import("./SetupPage");

const code = "K7QM-3XRP-9TWD";
const made = new Date(2026, 10, 24, 3, 0).toISOString();
const facts = {
  made,
  opens: "current",
  keys: true,
  accounts: 5,
  libraries: 3,
  uploads_left_out: 0,
  version: "0.1.0",
  server_name: "Sam's server",
};
const wrongCode = { status: 403, body: { code: "forbidden", message: "The setup code is wrong." } };

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  forgetProgress();
  forgetDoorShown();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

/** A new server that takes a backup with the setup code, then restarts on it. */
function newServer(upload: () => ReturnType<Handler>, restarts = true) {
  let restarted = false;
  let reachable = true;
  const sent = serve({
    "GET /api/v1/auth/setup": () =>
      !reachable ? { status: 502, raw: "" } : { status: 200, body: { needed: !restarted, keys_needed: false } },
    "GET /api/v1/server": () => ({
      status: 200,
      body: { version: "1", api_versions: ["v1"], name: restarted ? "Sam's server" : null },
    }),
    "GET /api/v1/me": () => ({ status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "POST /api/v1/auth/setup/backups": (_body, url) =>
      upload() ?? { status: 500, body: { code: "internal", message: url.pathname } },
    "POST /api/v1/auth/setup/restore": (body) => {
      const b = body as { code: string; passphrase?: string; without_keys?: boolean };
      if (b.code !== code) return wrongCode;
      if (!b.without_keys && b.passphrase !== "right one here")
        return {
          status: 422,
          body: { code: "wrong_passphrase", message: "That passphrase doesn't open this backup's keys." },
        };
      reachable = false;
      return { status: 202, body: { restarts } };
    },
  });
  return {
    sent,
    restart() {
      reachable = true;
      restarted = true;
    },
  };
}

async function chooseAndCheck(file = new File(["SQLite format 3"], "bosh-2026-11-24-0300.backup")) {
  await userEvent.click(await screen.findByRole("button", { name: "Check the backup" }));
  await userEvent.upload(document.querySelector<HTMLInputElement>("input[type=file]")!, file);
  await userEvent.click(screen.getByRole("button", { name: "Check the backup" }));
}

test("setup offers restoring instead; a wrong code, a damaged file and a newer one each say so", async () => {
  let answer: ReturnType<Handler> = wrongCode;
  const server = newServer(() => answer);
  start("/setup");
  await userEvent.click(await screen.findByRole("link", { name: "Restore it from a backup" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Restore from a backup" })).toBeTruthy();
  // Nothing sent without the code and a file.
  await userEvent.click(screen.getByRole("button", { name: "Check the backup" }));
  expect(screen.getByText(/12 characters/)).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Setup code"), code);
  await chooseAndCheck();
  expect(await screen.findByText(/That code doesn't match/)).toBeTruthy();
  const upload = server.sent.find((s) => s.route === "POST /api/v1/auth/setup/backups")!;
  expect(upload.headers.get("X-Setup-Code")).toBe(code);
  expect(upload.headers.get("Content-Type")).toBe("application/octet-stream");
  answer = { status: 422, body: { code: "backup_damaged", message: "It doesn't open." } };
  await userEvent.click(screen.getByRole("button", { name: "Check the backup" }));
  expect(await screen.findByText("This file isn't a Bosh backup, or it's damaged.")).toBeTruthy();
  answer = {
    status: 422,
    body: { code: "backup_newer", message: "It's from Bosh 0.3.0.", details: { version: "0.3.0" } },
  };
  await userEvent.click(screen.getByRole("button", { name: "Check the backup" }));
  expect(await screen.findByText("This backup is from a newer Bosh (0.3.0).")).toBeTruthy();
  expect(screen.getByText("Update this server first, then restore it.")).toBeTruthy();
});

test("a checked backup asks for its passphrase, says when it's wrong, and restores; sign-in says it was restored", async () => {
  const server = newServer(() => ({ status: 200, body: { upload: "u1", backup: facts } }));
  start("/setup/restore");
  await userEvent.type(await screen.findByLabelText("Setup code"), code);
  await chooseAndCheck();
  expect(await screen.findByRole("heading", { level: 1, name: "Restore this backup?" })).toBeTruthy();
  expect(screen.getByText("Sam's server")).toBeTruthy();
  expect(screen.getByText(/5 accounts, 3 libraries and the server.s keys/)).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Backup passphrase"), "the wrong one");
  await userEvent.click(screen.getByRole("button", { name: "Restore Sam's server" }));
  expect(await screen.findByText("That passphrase doesn't open this backup's keys.")).toBeTruthy();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await userEvent.clear(screen.getByLabelText("Backup passphrase"));
  await userEvent.type(screen.getByLabelText("Backup passphrase"), "right one here");
  await userEvent.click(screen.getByRole("button", { name: "Restore Sam's server" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Restoring Sam's server" })).toBeTruthy();
  expect(await screen.findByText(/This page waits for it/)).toBeTruthy();
  expect(server.sent.filter((s) => s.route === "POST /api/v1/auth/setup/restore").at(-1)?.body).toEqual({
    code,
    upload: "u1",
    passphrase: "right one here",
  });
  // Out of reach while it restarts, then up on the backup.
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  server.restart();
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  await waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(await screen.findByText(/restored from its backup of November 24/)).toBeTruthy();
});

test("without the passphrase, it says what's lost and restores without the keys", async () => {
  const server = newServer(() => ({ status: 200, body: { upload: "u1", backup: facts } }));
  start("/setup/restore");
  await userEvent.type(await screen.findByLabelText("Setup code"), code);
  await chooseAndCheck();
  await userEvent.click(await screen.findByRole("button", { name: "I don't have the passphrase" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Restore without the keys?" })).toBeTruthy();
  expect(screen.getByText(/must be paired again/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Restore without them" }));
  await waitFor(() =>
    expect(server.sent.filter((s) => s.route === "POST /api/v1/auth/setup/restore").at(-1)?.body).toEqual({
      code,
      upload: "u1",
      without_keys: true,
    }),
  );
  expect(await screen.findByText("Making new keys")).toBeTruthy();
});

test("a server that can't restart itself says to restart it to finish", async () => {
  newServer(() => ({ status: 200, body: { upload: "u1", backup: facts } }), false);
  start("/setup/restore");
  await userEvent.type(await screen.findByLabelText("Setup code"), code);
  await chooseAndCheck();
  await userEvent.click(await screen.findByRole("button", { name: "I don't have the passphrase" }));
  await userEvent.click(await screen.findByRole("button", { name: "Restore without them" }));
  expect(await screen.findByText(/Bosh can't restart itself here\. Restart it to finish the restore/)).toBeTruthy();
  expect(screen.getByText(/If it doesn't come back, its log says why/)).toBeTruthy();
  expect(screen.queryByText(/can't be reached while it restarts/)).toBeNull();
});

test("a backup copied in by hand waits for its keys: the code and passphrase unlock them, and it starts", async () => {
  let waiting = true;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false, keys_needed: waiting } }),
    "GET /api/v1/auth/setup/keys": () => ({ status: 200, body: { needed: waiting, backup: facts } }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
    "GET /api/v1/me": () => ({ status: 503, body: { code: "unavailable", message: "Waiting for the backup's keys." } }),
    "POST /api/v1/auth/setup/keys": (body) => {
      const b = body as { code: string; passphrase?: string };
      if (b.code !== code) return wrongCode;
      if (b.passphrase !== "right one here")
        return { status: 422, body: { code: "wrong_passphrase", message: "Wrong." } };
      return { status: 202 };
    },
  });
  // Anywhere it's opened, it goes to the wait.
  start("/");
  expect(await screen.findByRole("heading", { level: 1, name: "Unlock the backup's keys" })).toBeTruthy();
  expect(screen.getByText(/Sam's server, as it was on November 24/)).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Setup code"), "AAAA-BBBB-CCCC");
  await userEvent.type(screen.getByLabelText("Backup passphrase"), "the wrong one");
  await userEvent.click(screen.getByRole("button", { name: "Unlock and start" }));
  expect(await screen.findByText(/That code doesn't match/)).toBeTruthy();
  await userEvent.clear(screen.getByLabelText("Setup code"));
  await userEvent.type(screen.getByLabelText("Setup code"), code);
  await userEvent.click(screen.getByRole("button", { name: "Unlock and start" }));
  expect(await screen.findByText("That passphrase doesn't open this backup's keys.")).toBeTruthy();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await userEvent.clear(screen.getByLabelText("Backup passphrase"));
  await userEvent.type(screen.getByLabelText("Backup passphrase"), "right one here");
  await userEvent.click(screen.getByRole("button", { name: "Unlock and start" }));
  expect(await screen.findByText("Starting the restored server")).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/auth/setup/keys").at(-1)?.body).toEqual({
    code,
    passphrase: "right one here",
  });
  waiting = false;
  await act(() => vi.advanceTimersByTimeAsync(askEvery * 2));
  await waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(await screen.findByText(/restored from its backup of November 24/)).toBeTruthy();
});

test("with no connection, a restore isn't waited for: the backup is there with why, and nothing's sent later", async () => {
  const server = newServer(() => ({ status: 200, body: { upload: "u1", backup: { ...facts, keys: false } } }));
  const { client } = start("/setup/restore");
  await userEvent.type(await screen.findByLabelText("Setup code"), code);
  await chooseAndCheck();
  const restore = await screen.findByRole("button", { name: "Restore Sam's server" });
  const { back } = noConnection(client);
  await userEvent.click(restore);
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  expect(screen.getByRole("heading", { level: 1, name: "Restore this backup?" })).toBeTruthy();
  await back();
  expect(server.sent.some((s) => s.route === "POST /api/v1/auth/setup/restore")).toBe(false);
});
