// Whose this browser is, as someone signs in on it (specs/web.md#offline-downloads):
// what another account left here goes, and the same account's stays.
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp, takeUp } from "../askedAs";
import { forgetCollecting, seeHere } from "../downloads/collector";
import { lastHere, noteLastHere } from "../downloads/device";
import { pushAnswer } from "../downloads/push";
import { forgetStored, keptDownload, stored, storeKept, storePlayed } from "../downloads/testing";
import { forgetArrival } from "../sso/data";
import { at, me, serve, start, type Handler } from "../testing";
import { t } from "../i18n";
import { forgetDoorShown } from "./Door";

vi.mock("../downloads/kept", async (actual) =>
  (await import("../downloads/testing")).keptInMemory(await actual<typeof import("../downloads/kept")>()),
);

/** Jo, of another account than Sam's (`me`). */
const jo = { account: { id: "jos", name: "Jo" }, profile: { id: "jo", name: "Jo", role: "member" } };
const refusedMe: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
const twoStep: ReturnType<Handler> = {
  status: 401,
  body: { code: "two_step", message: "One more step.", details: { ways: ["totp"] } },
};
const played = { profile: "jo", work: "w1", copy: "c1", positionMs: 5_000, playedMs: 4_000, at: 10 };

beforeEach(() => {
  localStorage.clear();
  forgetDoorShown();
  forgetStored();
  forgetCollecting();
  forgetTakenUp();
  forgetArrival();
  vi.stubGlobal("isSecureContext", true);
  // Jo was signed in here: a download kept, one coming, and notifications on.
  storeKept(
    keptDownload({ id: "jos", account: "jos", profile: "jo" }),
    keptDownload({ id: "coming", account: "jos", profile: "jo", work: "w2", state: "collecting", have: 0 }),
  );
  storePlayed(played);
  noteLastHere({ account: "jos", profile: "jo", owner: null, signedIn: true });
  localStorage.setItem("bosh.downloads.push", "on");
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** A server where signing in by any way makes `who` signed in; `session.who` is who is. */
function server(who: typeof me, more: Record<string, Handler> = {}) {
  const session: { who: typeof me | null } = { who: null };
  const signsIn = () => {
    session.who = who;
    return { status: 200, body: who };
  };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (session.who ? { status: 200, body: session.who } : refusedMe),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/auth/sign-in": signsIn,
    "POST /api/v1/auth/two-step": signsIn,
    ...more,
  });
  return { sent, session };
}

async function byPassword() {
  const user = userEvent.setup();
  start("/sign-in");
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  return user;
}

const josLeft = () => ({ kept: [...stored.kept.keys()], push: pushAnswer(), offline: lastHere()?.account ?? null });
const everything = { kept: ["jos", "coming"], push: "on", offline: "jos" };
const nothing = { kept: [], push: "unasked", offline: "a" };

test("someone else's password: the last account's downloads go, and notifications are asked about afresh", async () => {
  server(me);
  await byPassword();
  await waitFor(() => expect(at.current).toBe("/"));
  await waitFor(() => expect(josLeft()).toEqual(nothing));
  // What Jo played offline is Jo's to send, should they sign in here again.
  expect([...stored.played.values()]).toEqual([played]);
});

test("a sign-in waiting for its second step, or refused, leaves all of it; finished, it goes", async () => {
  let step: ReturnType<Handler> = {
    status: 422,
    body: { code: "wrong_code", message: "Wrong.", details: { reason: "used" } },
  };
  const { session } = server(me, {
    "POST /api/v1/auth/sign-in": () => twoStep,
    "POST /api/v1/auth/two-step": () => {
      if (step.status === 200) session.who = me;
      return step;
    },
  });
  const user = await byPassword();
  const code = await screen.findByRole("textbox");
  expect(josLeft()).toEqual(everything);
  await user.type(code, "123456{Enter}");
  await screen.findByText(t("signin:twoStep.used"));
  expect(josLeft()).toEqual(everything);
  step = { status: 200, body: me };
  await user.clear(screen.getByRole("textbox"));
  await user.type(screen.getByRole("textbox"), "654321{Enter}");
  await waitFor(() => expect(josLeft()).toEqual(nothing));
});

test("someone else back from the provider that signed them in", async () => {
  const { session } = server(me);
  session.who = me;
  start("/sign-in?sso=in");
  await waitFor(() => expect(josLeft()).toEqual(nothing));
});

test.each([
  ["the same account", jo],
  ["another profile of it", { ...jo, profile: { id: "kid", name: "Kid", role: "member" } }],
])("%s signing in again keeps all of it", async (_, who) => {
  const { sent } = server(who);
  await byPassword();
  await screen.findByRole("heading", { name: "Nothing to watch yet" });
  expect(josLeft()).toEqual(everything);
  // Nothing here is anyone else's, so nothing more is asked.
  expect(sent.filter((s) => s.route === "DELETE /api/v1/notifications/push")).toEqual([]);
});

test("the tab open as someone else signed in in another", async () => {
  const { session } = server(me);
  session.who = jo;
  const { client } = start("/");
  await screen.findByRole("button", { name: "User menu for Jo" });
  expect(josLeft()).toEqual(everything);
  session.who = me;
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await screen.findByRole("button", { name: "User menu for Sam" });
  await waitFor(() => expect(josLeft()).toEqual(nothing));
});

test("an answer that was on its way since before someone else signed in in another tab undoes nothing", async () => {
  const answers = [me, jo];
  server(jo, { "GET /api/v1/me": () => ({ status: 200, body: answers.shift() ?? jo }) });
  start("/");
  await screen.findByRole("button", { name: "User menu for Jo" });
  expect(answers).toEqual([]);
  expect(josLeft()).toEqual(everything);
});

test("an older build's note of who collected here says nothing of notifications", async () => {
  noteLastHere({ account: "jos", profile: "jo", owner: null });
  server(me);
  await byPassword();
  await waitFor(() => expect(josLeft()).toEqual({ ...nothing, push: "on" }));
});

test("until the server says again who's signed in the downloads stay, unseen; then they go", async () => {
  let asked: ReturnType<Handler> = { status: 500, body: { code: "internal", message: "It broke." } };
  server(me, { "GET /api/v1/me": () => asked });
  seeHere([...stored.kept.values()]);
  const { signedInHere, keptBy } = await import("../downloads/collector");
  takeUp("p");
  signedInHere(me as never);
  await vi.waitFor(() => expect(josLeft()).toEqual({ ...nothing, kept: ["jos", "coming"] }));
  expect(await keptBy(me as never)).toEqual([]);
  // Another tab's sign-in meanwhile: it's Jo's session, and Jo's downloads.
  asked = { status: 200, body: jo };
  signedInHere(me as never);
  await new Promise((later) => setTimeout(later));
  expect([...stored.kept.keys()]).toEqual(["jos", "coming"]);
  asked = { status: 200, body: me };
  signedInHere(me as never);
  await vi.waitFor(() => expect(josLeft()).toEqual(nothing));
});
