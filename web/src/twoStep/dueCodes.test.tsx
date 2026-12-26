// The recovery codes an account whose passkeys met Require is shown once, at
// its next sign-in (SetUp.tsx, `DueCodes`), and the answer with them lost.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { focused, held, press } from "../forms/testing";
import { meWith, sentTo } from "../passkeys/testing";
import { forgetDoorShown } from "../signin/Door";
import { at, kid, noConnection, serve, settled, start, type Answer, type Route, UNREACHABLE } from "../testing";
import { forgetCodesLost } from "./data";
import { RecoveryCodes } from "./RecoveryCodes";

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
function dueServer(make: (made: () => Answer) => Answer | Promise<Answer>, more: Record<string, Route> = {}) {
  let due = true;
  const who = () => meWith({ second_step: true, two_step: true, passkeys: true, recovery_codes_due: due });
  const session = { who: null as unknown, refuse: null as Answer | null };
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
    [DUE]: (() => session.refuse ?? (session.who ? notTheirs : due ? make(made) : notDue)) as Route,
    ...more,
  });
  const dueAgain = () => {
    due = true;
    return who();
  };
  return { session, who, dueAgain, made, asked: () => sentTo(sent, DUE).length };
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
  forgetCodesLost(meWith().account.id);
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

test("their answer lost, then the page loaded again: it says so, and once that's read, doesn't again", async () => {
  dueServer(lost);
  start("/");
  await screen.findByText(UNREACHABLE);
  cleanup();
  start("/");
  expect(await screen.findByText(LOST)).toBeTruthy();
  await press("Continue");
  await inside();
  cleanup();
  start("/");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});

test("their answer lost, then refused by what's in front of the server: it stays, and says they were lost once it can", async () => {
  const server = dueServer(lost);
  const { client } = start("/");
  await screen.findByText(UNREACHABLE);
  await act(() => client.invalidateQueries());
  server.session.refuse = { status: 403, body: { code: "forbidden", message: "Not here." } };
  await press("Try again");
  expect(await screen.findByText("Not here.")).toBeTruthy();
  await settled(client);
  expect(screen.queryByRole("button", { name: /user menu/i })).toBeNull();
  server.session.refuse = null;
  await press("Try again");
  expect(await screen.findByText(LOST)).toBeTruthy();
});

test("their answer lost, then signed out: on to sign in", async () => {
  const over: Answer = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
  let signedOut = false;
  const server = dueServer(lost, {
    "GET /api/v1/me": () => (signedOut ? over : { status: 200, body: server.who() }),
    "GET /api/v1/auth/options": () => ({ status: 200, body: { password: true, home: true, passkeys: null } }),
    "GET /api/v1/server": () => ({ status: 200, body: { name: "Bosh" } }),
  });
  start("/");
  await screen.findByText(UNREACHABLE);
  signedOut = true;
  server.session.refuse = over;
  await press("Try again");
  await vi.waitFor(() => expect(at.current).toBe("/sign-in"));
});

test("another tab on a profile that has none to be shown, as they're on their way: it goes on as it", async () => {
  const it = held();
  const server = dueServer(() => it.route(undefined, new URL("http://x")) as Promise<Answer>);
  const { client } = start("/");
  await it.sent();
  server.session.who = kid;
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  expect(await inside()).toBeTruthy();
  // Made for the profile that asked, and not shown to this one.
  server.made();
  await it.answer({ status: 200, body: { recovery_codes: codes } });
  await settled(client);
  expect(screen.queryByText(codes[0]!)).toBeNull();
  cleanup();
  server.session.who = null;
  start("/");
  expect(await screen.findByText(LOST)).toBeTruthy();
});

test("the page loaded again as they're on their way: they're said to be lost", async () => {
  const it = held();
  const server = dueServer(() => it.route(undefined, new URL("http://x")) as Promise<Answer>);
  start("/");
  await it.sent();
  server.made();
  fireEvent(window, new Event("pagehide"));
  cleanup();
  start("/");
  expect(await screen.findByText(LOST)).toBeTruthy();
});

test("their answer lost where nothing can be kept in the browser: Try again says so all the same", async () => {
  const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("Full", "QuotaExceededError");
  });
  onTestFinished(() => set.mockRestore());
  dueServer(lost);
  start("/");
  await screen.findByText(UNREACHABLE);
  await press("Try again");
  expect(await screen.findByText(LOST)).toBeTruthy();
  await press("Continue");
  await inside();
});

test("their answer lost, then new ones made in Account in another tab: none are missing, and it goes in", async () => {
  dueServer(lost);
  start("/");
  await screen.findByText(UNREACHABLE);
  // As Account shows the new ones it made.
  const client = new QueryClient();
  client.setQueryData(["me"], meWith());
  render(
    <QueryClientProvider client={client}>
      <RecoveryCodes codes={codes} done={null} />
    </QueryClientProvider>,
  );
  await press("Try again");
  expect(await inside()).toBeTruthy();
  expect(screen.queryByText(LOST)).toBeNull();
});

test.each([
  ["the page left within Bosh", false],
  ["another tab signed in as someone else", true],
])("%s as they're on their way: they're said to be lost at the next sign-in", async (_, other) => {
  const it = held();
  const server = dueServer(() => it.route(undefined, new URL("http://x")) as Promise<Answer>);
  const { client } = start("/");
  await it.sent();
  server.made();
  if (other) {
    const someone = meWith();
    server.session.who = {
      account: { ...someone.account, id: "a-other", name: "ann" },
      profile: { ...someone.profile, id: "p-other", name: "Ann" },
    };
    await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  } else cleanup();
  await it.answer({ status: 200, body: { recovery_codes: codes } });
  if (other) expect(await inside()).toBeTruthy();
  cleanup();
  server.session.who = null;
  start("/");
  expect(await screen.findByText(LOST)).toBeTruthy();
});
