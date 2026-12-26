// The recovery codes an account whose passkeys met Require is shown once, at
// its next sign-in (SetUp.tsx, `DueCodes`), and the answer with them lost.
import { act, cleanup, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { focused, held, press } from "../forms/testing";
import { forgetDoorShown } from "../signin/Door";
import { at, kid, noConnection, serve, settled, start, type Answer, type Route, UNREACHABLE } from "../testing";
import { noteCodesShown } from "./data";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.account();

beforeEach(() => {
  forgetDoorShown();
  localStorage.clear();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const DUE = "POST /api/v1/account/two-step/recovery-codes/due";
const codes = ["4F7K-Q2MD", "9XHC-T6LB"];
const notDue: Answer = {
  status: 409,
  body: {
    code: "conflict",
    message: "There are no recovery codes to show.",
    details: { reason: "recovery_codes_not_due" },
  },
};
const notTheirs: Answer = { status: 403, body: { code: "forbidden", message: "Only the main profile can do that." } };
const LOST = "Bosh couldn't show your recovery codes, so make new ones in Account → Sign-in.";

/** Someone signed in with codes due, which `make` makes; `made` says they're due no more, whoever made them. */
function dueServer(make: (made: () => Answer) => Answer | Promise<Answer>) {
  let due = true;
  const who = () => ({
    account: {
      id: "a1",
      name: "simon",
      password_change_needed: false,
      second_step: true,
      two_step: true,
      two_step_offer: false,
      two_step_setup_needed: false,
      passkeys: true,
      recovery_codes_due: due,
    },
    profile: { id: "p1", name: "Simon", role: "owner", main: true },
  });
  const session = { who: null as unknown };
  const made = (): Answer => {
    due = false;
    return { status: 200, body: { recovery_codes: codes } };
  };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: session.who ?? who() }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    [DUE]: (() => (session.who ? notTheirs : due ? make(made) : notDue)) as Route,
  });
  const dueAgain = () => {
    due = true;
    return who();
  };
  return { session, dueAgain, made, asked: () => sent.filter((s) => s.route === DUE).length };
}
/** They're made, and the answer with them never comes. */
const lost = (made: () => Answer): Answer => {
  made();
  throw new TypeError("Failed to fetch");
};
const inside = () => screen.findByRole("button", { name: /user menu/i });

test("made, and the answer with them lost: Try again says they couldn't be shown, and Continue goes in", async () => {
  const server = dueServer(lost);
  const { client } = start("/", { strict: true });
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  // Who's signed in, read again, says none are due: it's still not said that they were lost, so the page stays.
  await act(() => client.invalidateQueries());
  await settled(client);
  await press("Try again");
  expect(await screen.findByRole("heading", { name: "You need new recovery codes" })).toBeTruthy();
  expect(screen.getByText(LOST)).toBeTruthy();
  expect(screen.queryByText("Your passkey was added")).toBeNull();
  expect(focused()).toBe(screen.getByRole("button", { name: "Continue" }));
  await act(() => client.invalidateQueries());
  await settled(client);
  expect(screen.getByText(LOST)).toBeTruthy();
  const { back } = noConnection(client);
  await press("Continue");
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  await back();
  await press("Continue");
  expect(await inside()).toBeTruthy();
  expect(at.current).toBe("/");
  expect(server.asked()).toBe(2);
});

test("made by the server, though what's in front of it answered in its place: they were lost too", async () => {
  dueServer((made) => {
    made();
    return { status: 502, raw: "Bad gateway" };
  });
  start("/");
  await screen.findByText(UNREACHABLE);
  await press("Try again");
  expect(await screen.findByText(LOST)).toBeTruthy();
});

test("asked for and never made: Try again shows them", async () => {
  let lose = true;
  dueServer((made) => {
    if (!lose) return made();
    lose = false;
    throw new TypeError("Failed to fetch");
  });
  start("/");
  await screen.findByText(UNREACHABLE);
  await press("Try again");
  expect(await screen.findByText(codes[0]!)).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});

test("shown in another tab before they were asked for here, it goes in", async () => {
  const server = dueServer((made) => {
    made();
    return notDue;
  });
  start("/");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
  expect(server.asked()).toBe(1);
});

test("asked for with no connection, then shown in another tab: none were lost, and it goes in", async () => {
  const server = dueServer((made) => made());
  server.made();
  const { client } = start("/");
  await inside();
  await settled(client);
  const { back } = noConnection(client);
  // Required just before it went, and heard of since.
  await act(async () => void client.setQueryData(["me"], server.dueAgain()));
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  server.made();
  await press("Try again");
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  await back();
  if (screen.queryByRole("button", { name: "Try again" })) await press("Try again");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});

test("the answer lost before they were made, then shown in another tab: none were lost, and it goes in", async () => {
  const server = dueServer(() => {
    throw new TypeError("Failed to fetch");
  });
  start("/");
  await screen.findByText(UNREACHABLE);
  server.made();
  noteCodesShown();
  await press("Try again");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});

test("who's signed in, read again as they're on their way, says none are due: they're still shown", async () => {
  const it = held();
  const server = dueServer((made) => {
    made();
    return it.route(undefined, new URL("http://x")) as Promise<Answer>;
  });
  const { client } = start("/");
  await it.sent();
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await it.answer({ status: 200, body: { recovery_codes: codes } });
  expect(await screen.findByText(codes[0]!)).toBeTruthy();
  expect(server.asked()).toBe(1);
});

test("their answer lost, then another tab on a profile that has none to be shown: Try again goes on as it", async () => {
  const server = dueServer(lost);
  const { client } = start("/");
  await screen.findByText(UNREACHABLE);
  server.session.who = kid;
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await press("Try again");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});
