// Linking and unlinking a sign-in provider with two-step on
// (DESIGN.md#signing-in-safely): the password with the second step, as
// every other question that it's them.
import { act, cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { onlineManager } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import {
  broken,
  describedAs,
  focused,
  held,
  locked,
  ok,
  paste,
  press,
  type Answer,
  wrongCode,
  wrongPassword,
} from "../forms/testing";
import {
  app,
  both,
  accountServer,
  challenge,
  heldWindow,
  macBook,
  meWith,
  sentTo,
  usedAnswer,
} from "../passkeys/testing";
import { forgetDoorShown } from "../signin/Door";
import { settled, start, type Route } from "../testing";
import { browser as page, forgetArrival } from "./data";

const PROVIDER = "f0000000-0000-4000-8000-000000000001";
const CONFIRM = "POST /api/v1/auth/confirm";
const START = "POST /api/v1/auth/sso/start";
const UNLINK = `DELETE /api/v1/account/sign-in/links/${PROVIDER}`;
const way = { provider: PROVIDER, kind: "oidc", name: "Authentik", address: window.location.origin, here: true };
const link = {
  provider: PROVIDER,
  kind: "oidc",
  provider_name: "Authentik",
  name: "simon",
  created: "2026-11-02T20:10:00Z",
  last_used: "2026-11-20T20:10:00Z",
  sessions: 3,
  can_unlink: true,
};
const confirmed: Answer = { status: 204, body: undefined };

let went: string[] = [];

beforeEach(() => {
  forgetDoorShown();
  forgetArrival();
  sessionStorage.clear();
  went = [];
  vi.spyOn(page, "go").mockImplementation((address: string) => void went.push(address));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

/** The question open, with its password typed. */
async function asked(which: "link" | "unlink", more: Record<string, Route>, two: object = app, who: unknown = both) {
  const sent = accountServer(
    { ...two },
    [macBook],
    {
      "GET /api/v1/auth/sso": ok({ ways: [way] }),
      "GET /api/v1/account/sign-in": ok({ password: true, links: which === "unlink" ? [link] : [] }),
      "POST /api/v1/account/passkeys/challenge": ok(challenge),
      [START]: ok({ address: "https://auth.example.com/authorize" }),
      [UNLINK]: ok({ signed_out: 0 }),
      ...more,
    },
    who as ReturnType<typeof meWith>,
  );
  const { client } = start("/account/sign-in");
  await press(which === "link" ? "Link Authentik…" : "Unlink…");
  const dialog = await screen.findByRole("dialog");
  const password = within(dialog).getByLabelText<HTMLInputElement>("Your password");
  await paste(password, "a long password");
  const answer = async (it: ReturnType<typeof held>, given: Answer) => {
    await it.answer(given);
    await settled(client);
  };
  return { sent, client, dialog, password, answer };
}
const codeIn = (dialog: HTMLElement) => within(dialog).findByLabelText<HTMLInputElement>("Code from your app");

test.each([
  ["link", "Continue"],
  ["unlink", "Unlink"],
] as const)("to %s, the password goes with the app's code", async (which, send) => {
  const it = held();
  const { sent, dialog, answer } = await asked(which, { [CONFIRM]: it.route });
  const code = await codeIn(dialog);
  await press(send, dialog);
  expect(focused()).toBe(code);
  expect(describedAs()).toMatch(/Type the 6 digits the app shows\./);
  await userEvent.paste("111111");
  await press(send, dialog);
  await answer(it, wrongCode);
  // The code was wrong, not the password.
  expect(within(dialog).queryByText(/password doesn't match/)).toBeNull();
  expect(code.value).toBe("");
  expect(focused()).toBe(code);
  await userEvent.paste("222222");
  await press(send, dialog);
  await answer(it, confirmed);
  expect(sentTo(sent, CONFIRM).map((s) => s.body)).toEqual([
    { password: "a long password", code: "111111" },
    { password: "a long password", code: "222222" },
  ]);
  if (which === "link") expect(went).toEqual(["https://auth.example.com/authorize"]);
  else expect(sentTo(sent, UNLINK)).toHaveLength(1);
});

test("a passkey takes the code's place, with the password", async () => {
  const browser = heldWindow();
  const { sent, client, dialog } = await asked("unlink", { [CONFIRM]: () => confirmed });
  await press("Use a passkey instead", dialog);
  await browser.opened();
  await browser.answer();
  await settled(client);
  expect(sentTo(sent, CONFIRM).map((s) => s.body)).toEqual([
    { password: "a long password", passkey: { ...usedAnswer, extensions: {} } },
  ]);
  expect(sentTo(sent, UNLINK)).toHaveLength(1);
});

test("canceled while the browser's window is open, nothing is confirmed", async () => {
  const browser = heldWindow({ deaf: true });
  const { sent, client, dialog } = await asked("unlink", { [CONFIRM]: () => confirmed });
  await press("Use a passkey instead", dialog);
  await browser.opened();
  await press("Cancel", dialog);
  expect(screen.queryByRole("dialog")).toBeNull();
  await browser.answer();
  await settled(client);
  expect(sentTo(sent, CONFIRM)).toEqual([]);
});

test("with the app stopped, a recovery code is what's asked for", async () => {
  const { dialog } = await asked("unlink", {}, { ...app, stopped: true });
  expect(await within(dialog).findByLabelText("Recovery code")).toBeTruthy();
});

test("too many wrong codes: none is sent during the wait", async () => {
  const it = held();
  const { sent, dialog, answer } = await asked("unlink", { [CONFIRM]: it.route });
  const code = await codeIn(dialog);
  await paste(code, "111111");
  await press("Unlink", dialog);
  await answer(it, locked);
  expect(within(dialog).getByText("Too many wrong codes. Try again in 15 minutes.")).toBeTruthy();
  expect(code.readOnly).toBe(true);
  await press("Unlink", dialog);
  expect(sentTo(sent, CONFIRM)).toHaveLength(1);
});

test("two-step turned on elsewhere since: its field shows, and has focus", async () => {
  let on = false;
  const { dialog, client } = await asked(
    "unlink",
    {
      "GET /api/v1/me": () => ({ status: 200, body: on ? both : meWith() }),
      [CONFIRM]: () => {
        on = true;
        return { status: 422, body: { code: "wrong_code", message: "Enter a code.", details: { reason: "needed" } } };
      },
    },
    app,
    meWith(),
  );
  expect(within(dialog).queryByLabelText("Code from your app")).toBeNull();
  await press("Unlink", dialog);
  await settled(client);
  expect(focused()).toBe(await codeIn(dialog));
});

test("confirmed, and the unlink then failing, it isn't asked again: the code works once", async () => {
  const unlink = held();
  const { sent, dialog, answer } = await asked("unlink", { [CONFIRM]: () => confirmed, [UNLINK]: unlink.route });
  await paste(await codeIn(dialog), "111111");
  await press("Unlink", dialog);
  await answer(unlink, broken);
  expect(within(dialog).getByText("Something went wrong.")).toBeTruthy();
  expect(within(dialog).queryByLabelText("Your password")).toBeNull();
  const again = within(dialog).getByRole("button", { name: "Unlink" });
  expect(focused()).toBe(again);
  await userEvent.click(again);
  await answer(unlink, { status: 200, body: { signed_out: 0 } });
  expect(sentTo(sent, CONFIRM)).toHaveLength(1);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("back with the browser's Back, shown as it was left, it isn't asked again", async () => {
  const it = held();
  const { sent, client, dialog, answer } = await asked("link", { [CONFIRM]: it.route });
  await paste(await codeIn(dialog), "111111");
  await press("Continue", dialog);
  await answer(it, confirmed);
  expect(went).toHaveLength(1);
  act(() => void window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true })));
  expect(within(dialog).queryByLabelText("Your password")).toBeNull();
  await press("Continue", dialog);
  await settled(client);
  expect(went).toHaveLength(2);
  expect(sentTo(sent, CONFIRM)).toHaveLength(1);
});

test("confirmed too long ago by the time it's tried again, and not confirmed in the prompt, it's asked again", async () => {
  const unlink = held();
  const { client, dialog, answer } = await asked("unlink", { [CONFIRM]: () => confirmed, [UNLINK]: unlink.route });
  await paste(await codeIn(dialog), "111111");
  await press("Unlink", dialog);
  await answer(unlink, broken);
  await press("Unlink", dialog);
  await unlink.answer({ status: 403, body: { code: "confirmation_required", message: "Confirm it's you first." } });
  await press("Cancel", await screen.findByRole("dialog", { name: "Confirm it's you" }));
  await settled(client);
  expect(await within(dialog).findByLabelText("Your password")).toBeTruthy();
  expect((await codeIn(dialog)).value).toBe("");
});

test("the password refused is said at its field, and the code stays to be sent again", async () => {
  const it = held();
  const { dialog, password, answer } = await asked("unlink", { [CONFIRM]: it.route });
  await paste(await codeIn(dialog), "111111");
  await press("Unlink", dialog);
  await answer(it, wrongPassword);
  expect(focused()).toBe(password);
  expect(describedAs()).toMatch(/That password doesn't match\./);
});

test("offline, it fails at once and keeps what was typed, and nothing is sent once it's back", async () => {
  onTestFinished(() => onlineManager.setOnline(true));
  const { sent, client, dialog, password } = await asked("unlink", {
    [CONFIRM]: () => Promise.reject(new TypeError("Failed to fetch")),
  });
  const code = await codeIn(dialog);
  await paste(code, "111111");
  act(() => onlineManager.setOnline(false));
  await press("Unlink", dialog);
  expect(await within(dialog).findByText(/Can't reach the server/)).toBeTruthy();
  expect(password.value).toBe("a long password");
  const tries = sentTo(sent, CONFIRM).length;
  act(() => onlineManager.setOnline(true));
  await settled(client);
  expect(sentTo(sent, CONFIRM)).toHaveLength(tries);
});
