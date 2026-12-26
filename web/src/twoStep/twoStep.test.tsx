import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { onlineManager, type QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import {
  broken,
  describedAs,
  focused,
  held,
  locked,
  paste,
  press,
  type,
  wrongCode,
  wrongPassword,
} from "../forms/testing";
import { forgetDoorShown } from "../signin/Door";
import {
  at,
  framesAtOnce,
  nextFrame,
  noConnection,
  serve,
  settled,
  start,
  type Handler,
  type Route,
  UNREACHABLE,
} from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.account(), import("../signin/InvitePage")]);

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";

const accountOf = (more: Record<string, unknown> = {}) => ({
  id: ACCOUNT,
  name: "simon",
  password_change_needed: false,
  second_step: false,
  two_step_offer: false,
  two_step_setup_needed: false,
  passkeys: false,
  recovery_codes_due: false,
  ...more,
  // Two-step on is a second step; these tests have no passkeys.
  two_step: more.two_step ?? more.second_step ?? false,
});
const meWith = (more: Record<string, unknown> = {}, role = "owner") => ({
  account: accountOf(more),
  profile: { id: SIMON, name: "Simon", role, main: true },
});

const signedOut: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
const options = (more: Record<string, unknown> = {}) => ({
  status: 200,
  body: { password: true, owner_password: false, home: true, ...more },
});

/** Signed out, with the sign-in page's reads and `more`; signed in once `signedIn()` says so. */
function signInServer(more: Record<string, Route> = {}, who: () => unknown = () => meWith()) {
  let inNow = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (inNow ? { status: 200, body: who() } : signedOut),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/auth/sign-in-options": () => options(),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/auth/sign-in": () => ({
      status: 401,
      body: {
        code: "two_step",
        message: "Enter the code from your authenticator app.",
        details: { reason: "two_step", ways: ["totp", "recovery"], stopped: false },
      },
    }),
    ...more,
  });
  return { sent, signIn: () => (inNow = true) };
}

async function signInWithPassword() {
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Sign-in name"), "simon");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  return user;
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

test("after the password, the app's code: a wrong one is said and cleared, the right one goes in", async () => {
  let right = false;
  const server = signInServer({
    "POST /api/v1/auth/two-step": () => {
      if (!right)
        return {
          status: 422,
          body: { code: "wrong_code", message: "That code isn't right.", details: { reason: "wrong" } },
        };
      server.signIn();
      return { status: 200, body: { ...meWith({ second_step: true }), stopped: false } };
    },
  });
  start("/sign-in");
  const user = await signInWithPassword();
  expect(await screen.findByRole("heading", { name: "Two-step sign-in" })).toBeTruthy();
  const field = screen.getByLabelText("Code from your app") as HTMLInputElement;
  expect(field.getAttribute("autocomplete")).toBe("one-time-code");
  expect(field.getAttribute("inputmode")).toBe("numeric");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Type the 6 digits the app shows.")).toBeTruthy();
  expect(sentTo(server.sent, "POST /api/v1/auth/two-step")).toHaveLength(0);
  await user.type(field, "123456");
  expect(field.value).toBe("123 456");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText(/Codes change every 30 seconds/)).toBeTruthy();
  expect(field.value).toBe("");
  right = true;
  await user.type(field, "654321");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(sentTo(server.sent, "POST /api/v1/auth/two-step").at(-1)?.body).toEqual({ code: "654321" });
});

test("too many wrong codes says how long to wait", async () => {
  signInServer({
    "POST /api/v1/auth/two-step": () => ({
      status: 429,
      body: {
        code: "too_many_requests",
        message: "Too many wrong codes.",
        details: { reason: "two_step_locked", retry_after: 900 },
      },
      headers: { "Retry-After": "900" },
    }),
  });
  start("/sign-in");
  const user = await signInWithPassword();
  await user.type(await screen.findByLabelText("Code from your app"), "123456");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The alert is in the page, empty, from the start.
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Too many wrong codes."));
  expect(screen.getByRole("alert").textContent).toContain("15 minutes");
});

test("a recovery code instead, then how many are left", async () => {
  const server = signInServer({
    "POST /api/v1/auth/two-step": () => {
      server.signIn();
      return { status: 200, body: { ...meWith({ second_step: true }), recovery_codes_left: 3, stopped: false } };
    },
  });
  start("/sign-in");
  const user = await signInWithPassword();
  await user.click(await screen.findByRole("button", { name: "Use a recovery code" }));
  const field = screen.getByLabelText("Recovery code");
  await user.type(field, "7k2m-q9xd-4hpt-3vwr");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Signed in with a recovery code" })).toBeTruthy();
  expect(screen.getByText("You have 3 left, and each works once.")).toBeTruthy();
  expect(sentTo(server.sent, "POST /api/v1/auth/two-step")[0]?.body).toEqual({ code: "7k2mq9xd4hpt3vwr" });
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(at.current).toBe("/"));
});

test("with the app stopped, only a recovery code, then that someone may know the password", async () => {
  const server = signInServer({
    "POST /api/v1/auth/sign-in": () => ({
      status: 401,
      body: {
        code: "two_step",
        message: "Enter a recovery code.",
        details: { reason: "two_step", ways: ["recovery"], stopped: true },
      },
    }),
    "POST /api/v1/auth/two-step": () => {
      server.signIn();
      return { status: 200, body: { ...meWith({ second_step: true }), recovery_codes_left: 9, stopped: true } };
    },
  });
  start("/sign-in");
  const user = await signInWithPassword();
  expect(await screen.findByText(/stopped working after too many wrong ones/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Use a code from your app" })).toBeNull();
  await user.type(screen.getByLabelText("Recovery code"), "7k2m-q9xd-4hpt-3vwr");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Someone may know your password" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Change your password" }).getAttribute("href")).toBe("/account/sign-in");
});

test("an administrator is offered two-step at sign-in, once Bosh is on the internet: Not now goes in", async () => {
  const server = signInServer({
    "POST /api/v1/auth/sign-in": () => {
      server.signIn();
      return { status: 200, body: meWith({ two_step_offer: true }) };
    },
  });
  start("/sign-in");
  const user = await signInWithPassword();
  expect(await screen.findByRole("heading", { name: "Turn on two-step sign-in?" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Set it up" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Not now" }));
  await waitFor(() => expect(at.current).toBe("/"));
});

const newApp = {
  secret: "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
  uri: "otpauth://totp/Bosh:simon?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=Bosh",
  expires: "2026-12-19T12:15:00Z",
  password_needed: false,
};
const codes = Array.from({ length: 10 }, (_, n) => `7k2m-q9xd-4hpt-3vw${n}`);

test("required, at the next sign-in: the app, its first code, then the recovery codes, and in", async () => {
  let needed = true;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({
      status: 200,
      body: meWith({ two_step_setup_needed: needed, second_step: !needed }),
    }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }),
    "PUT /api/v1/account/two-step/app": () => {
      needed = false;
      return { status: 200, body: { recovery_codes: codes } };
    },
  });
  const { client } = start("/");
  expect(await screen.findByRole("heading", { name: "Set up two-step sign-in" })).toBeTruthy();
  expect(await screen.findByRole("img", { name: "A code to scan, for the key beside it" })).toBeTruthy();
  expect(screen.getByLabelText("Or type this key into the app").textContent).toBe(
    "JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP",
  );
  expect(screen.getByRole("button", { name: "Sign out" })).toBeTruthy();
  const user = userEvent.setup();
  await user.type(screen.getByLabelText("The code your app shows"), "123456");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Keep these recovery codes" })).toBeTruthy();
  // Read again (back from a password manager), `me` no longer asks for setup: the codes stay till they're kept.
  const reads = sentTo(sent, "GET /api/v1/me").length;
  await act(() => client.invalidateQueries());
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/me").length).toBeGreaterThan(reads));
  expect(screen.getByRole("heading", { name: "Keep these recovery codes" })).toBeTruthy();
  const list = screen.getByRole("list", { name: "Recovery codes" });
  expect(within(list).getAllByRole("listitem")).toHaveLength(10);
  expect(screen.getByRole("button", { name: "Print" })).toBeTruthy();
  expect(screen.queryByRole("link", { name: /download/i })).toBeNull();
  expect(sentTo(sent, "PUT /api/v1/account/two-step/app")[0]?.body).toEqual({ code: "123456" });
  await user.click(screen.getByRole("button", { name: "I've kept them" }));
  await waitFor(() => expect(screen.queryByRole("heading", { name: "Keep these recovery codes" })).toBeNull());
});

test.each([
  ["set up", { two_step_setup_needed: true }],
  ["due since passkeys met Require", { second_step: true, recovery_codes_due: true }],
])(
  "recovery codes %s, kept with no connection: they stay, it says why, and pressed again it goes in",
  async (why, asked) => {
    let account: Record<string, unknown> = asked;
    const made = () => {
      account = { second_step: true };
      return { status: 200, body: { recovery_codes: codes } };
    };
    serve({
      "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
      "GET /api/v1/me": () => ({ status: 200, body: meWith(account) }),
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
      "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
      "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }),
      "PUT /api/v1/account/two-step/app": made,
      "POST /api/v1/account/two-step/recovery-codes/due": made,
    });
    const { client } = start("/");
    if (why === "set up") {
      await paste(await screen.findByLabelText("The code your app shows"), "123456");
      await press("Continue");
    }
    const list = await screen.findByRole("list", { name: "Recovery codes" });
    await settled(client);
    const { back } = noConnection(client);
    await press("I've kept them");
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
    await back();
    expect(list.isConnected).toBe(true);
    await press("I've kept them");
    await waitFor(() => expect(screen.queryByRole("list", { name: "Recovery codes" })).toBeNull());
    expect(await screen.findByRole("button", { name: /user menu/i })).toBeTruthy();
  },
);

test("required, at the next sign-in: on sign-in's card, and the app's secret isn't asked for again as everything is read again", async () => {
  let made = 0;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: meWith({ two_step_setup_needed: true }) }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/account/two-step/app": () => {
      made += 1;
      return { status: 200, body: { ...newApp, secret: made === 1 ? newApp.secret : "KRSXG5CTMVRXEZLU" } };
    },
  });
  // StrictMode runs the effect that asks twice on mount.
  const { client } = start("/", { strict: true });
  expect(await screen.findByRole("heading", { name: "Set up two-step sign-in" })).toBeTruthy();
  const key = await screen.findByLabelText("Or type this key into the app");
  expect(document.querySelector(".door-art")).toBeTruthy();
  // The event stream's reset, a page shown again, a language change: every answer is asked for again.
  await act(() => client.invalidateQueries());
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/me").length).toBeGreaterThan(1));
  expect(sentTo(sent, "POST /api/v1/account/two-step/app")).toHaveLength(1);
  expect(screen.getByLabelText("Or type this key into the app")).toBe(key);
  expect(key.textContent).toBe("JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP");
});

test.each([
  ["takes focus once its field shows", false],
  ["shows its field, and leaves focus with someone who has moved on", true],
])("a code that comes to be needed mid-change %s", async (_, movedOn) => {
  let on = false;
  let asked = 0;
  let answer = () => {};
  const waits = new Promise<void>((done) => (answer = done));
  accountServer(
    {},
    {
      // Read again after the refusal, and answered once that's drawn, as a real server's answer comes.
      "GET /api/v1/me": async () => {
        if (on) {
          asked += 1;
          await waits;
        }
        return { status: 200, body: meWith({ second_step: on }) };
      },
      // Two-step came on in another tab.
      "POST /api/v1/account/password": () => {
        on = true;
        return {
          status: 422,
          body: { code: "wrong_code", message: "Enter the code.", details: { reason: "needed", ways: ["totp"] } },
        };
      },
    },
  );
  const { client } = start("/account/sign-in");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Current password"), "a long password");
  await user.type(screen.getByLabelText("New password"), "another long password");
  expect(screen.queryByLabelText("Code from your app")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Change password" }));
  await waitFor(() => expect(asked).toBeGreaterThan(0));
  await act(() => new Promise((drawn) => requestAnimationFrame(drawn)));
  expect(screen.queryByLabelText("Code from your app")).toBeNull();
  const next = screen.getByLabelText("New password");
  if (movedOn) act(() => next.focus());
  answer();
  const code = await screen.findByLabelText("Code from your app");
  if (!movedOn) return waitFor(() => expect(focused()).toBe(code));
  await settled(client);
  expect(focused()).toBe(next);
});

test("an invitation with password sign-in off: the provider alone, on sign-in's card", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => signedOut,
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/auth/sign-in-options": () => options({ password: false }),
    "GET /api/v1/auth/sso": () => ({
      status: 200,
      body: {
        ways: [{ kind: "oidc", provider: "oidc", name: "Authentik", here: true, address: "https://bosh.example" }],
      },
    }),
    "GET /api/v1/auth/invitations/ABCD-EFGH-JKLM-NPQR": () => ({
      status: 200,
      body: { expires: "2026-12-01T12:00:00Z", made_by: "Simon", server: null },
    }),
  });
  start("/invite/ABCD-EFGH-JKLM-NPQR");
  expect(await screen.findByRole("button", { name: "Continue with Authentik" })).toBeTruthy();
  expect(document.querySelector(".door-art")).toBeTruthy();
  expect(screen.queryByLabelText("Sign-in name")).toBeNull();
});

/** Signed in as `who`, on Account's pages. */
function accountServer(two: Record<string, unknown>, more: Record<string, Route> = {}, who = meWith()) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/account": () => ({
      status: 200,
      body: {
        id: ACCOUNT,
        name: "simon",
        home: true,
        password: true,
        two_step: false,
        two_step_required: false,
        profiles: [],
      },
    }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: { password: true, links: [] } }),
    "GET /api/v1/auth/sign-in-options": () => options(),
    "GET /api/v1/account/two-step": () => ({
      status: 200,
      body: {
        on: false,
        required: false,
        stopped: false,
        recovery_codes_left: 0,
        recovery_codes_due: false,
        app_added: "2026-10-02T09:20:00Z",
        ...two,
      },
    }),
    "GET /api/v1/account/passkeys": () => ({ status: 200, body: { passkeys: [], at_most: 10 } }),
    ...more,
  });
}

test("Account → Sign-in: turning two-step on, the app and then the recovery codes", async () => {
  let on = false;
  const sent = accountServer(
    {},
    {
      "GET /api/v1/account/two-step": () => ({
        status: 200,
        body: {
          on,
          required: false,
          stopped: false,
          recovery_codes_left: on ? 10 : 0,
          app_added: on ? new Date().toISOString() : null,
        },
      }),
      "POST /api/v1/account/two-step/app": () => ({ status: 200, body: { ...newApp, password_needed: true } }),
      "PUT /api/v1/account/two-step/app": () => {
        on = true;
        return { status: 200, body: { recovery_codes: codes } };
      },
    },
  );
  start("/account/sign-in");
  const section = (await screen.findByRole("heading", { name: "Two-step sign-in" })).closest("section")!;
  expect(await within(section).findByText("Off")).toBeTruthy();
  const user = userEvent.setup();
  await user.click(within(section).getByRole("button", { name: "Turn on…" }));
  const dialog = await screen.findByRole("dialog", { name: "Turn on two-step sign-in" });
  expect(within(dialog).getByRole("list", { name: "Steps" })).toBeTruthy();
  await within(dialog).findByLabelText("The code your app shows");
  await user.click(within(dialog).getByRole("button", { name: "Check the code" }));
  expect(within(dialog).getByText("Enter your password.")).toBeTruthy();
  await user.type(within(dialog).getByLabelText("Password"), "a long password");
  await user.type(within(dialog).getByLabelText("The code your app shows"), "123456");
  await user.click(within(dialog).getByRole("button", { name: "Check the code" }));
  expect(await screen.findByRole("dialog", { name: "Two-step sign-in is on" })).toBeTruthy();
  expect(sentTo(sent, "PUT /api/v1/account/two-step/app")[0]?.body).toEqual({
    code: "123456",
    password: "a long password",
  });
  await user.click(screen.getByRole("button", { name: "I've kept them" }));
  expect(await screen.findByText("Two-step sign-in is on.")).toBeTruthy();
  expect(await within(section).findByText("On")).toBeTruthy();
  expect(within(section).getByText("10 of 10 left. Each works once, in place of a code.")).toBeTruthy();
});

test("Account → Sign-in: turning it off asks for the password and a code; not while it's required", async () => {
  const sent = accountServer(
    { on: true, recovery_codes_left: 2, app_added: "2026-10-02T09:20:00Z" },
    {
      "POST /api/v1/account/two-step/off": (body) =>
        (body as { code: string }).code === "123456"
          ? { status: 204 }
          : { status: 422, body: { code: "wrong_code", message: "Wrong.", details: { reason: "wrong" } } },
    },
    meWith({ second_step: true }),
  );
  start("/account/sign-in");
  const section = (await screen.findByRole("heading", { name: "Two-step sign-in" })).closest("section")!;
  expect(
    await within(section).findByText("Only 2 recovery codes left. Make new ones before they run out."),
  ).toBeTruthy();
  // The password's change asks for the code too.
  expect(screen.getAllByLabelText("Code from your app").length).toBeGreaterThan(0);
  const user = userEvent.setup();
  await user.click(within(section).getByRole("button", { name: "Turn off…" }));
  const dialog = await screen.findByRole("dialog", { name: "Turn off two-step sign-in?" });
  await user.type(within(dialog).getByLabelText("Your password"), "a long password");
  await user.type(within(dialog).getByLabelText("Code from your app"), "111111");
  await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
  expect(await within(dialog).findByText(/Codes change every 30 seconds/)).toBeTruthy();
  await user.type(within(dialog).getByLabelText("Code from your app"), "123456");
  await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
  expect(await screen.findByText("Two-step sign-in is off.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/two-step/off").at(-1)?.body).toEqual({
    password: "a long password",
    code: "123456",
  });
  cleanup();

  accountServer({ on: true, required: true, recovery_codes_left: 10 }, {}, meWith({ second_step: true }));
  start("/account/sign-in");
  expect(await screen.findByText("This server requires it, so it stays on.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Turn off…" })).toBeNull();
});

test("Account → Sign-in: with the app stopped, someone may know the password, and a recovery code sets it up again", async () => {
  accountServer(
    { on: true, stopped: true, recovery_codes_left: 9 },
    { "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }) },
    meWith({ second_step: true }),
  );
  start("/account/sign-in");
  expect(await screen.findByText("Someone may know your password.")).toBeTruthy();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Set up your app again…" }));
  const dialog = await screen.findByRole("dialog", { name: "Set up your app again" });
  expect(within(dialog).getByLabelText("Recovery code")).toBeTruthy();
  await user.type(within(dialog).getByLabelText("Your password"), "a long password");
  await user.type(within(dialog).getByLabelText("Recovery code"), "7k2m-q9xd-4hpt-3vwr");
  await user.click(within(dialog).getByRole("button", { name: "Continue" }));
  expect(await within(dialog).findByLabelText("The code your app shows")).toBeTruthy();
});

test("Account → Sign-in: the offer, for an administrator once Bosh is on the internet", async () => {
  accountServer({}, {}, meWith({ two_step_offer: true }));
  start("/account/sign-in");
  expect(await screen.findByText(/a stranger with your password could change the whole server/)).toBeTruthy();
});

test("Account → Sign-in: with password sign-in off, the password is kept for when it's on again", async () => {
  accountServer({}, { "GET /api/v1/auth/sign-in-options": () => options({ password: false, owner_password: true }) });
  start("/account/sign-in");
  expect(await screen.findByText(/except yours on the home network/)).toBeTruthy();
});

test("the sign-in page with password sign-in off: the provider, and the owner's quiet way at home", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => signedOut,
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/auth/sign-in-options": () => options({ password: false, owner_password: true }),
    "GET /api/v1/auth/sso": () => ({
      status: 200,
      body: {
        ways: [{ kind: "oidc", provider: "oidc", name: "Authentik", here: true, address: "https://bosh.example" }],
      },
    }),
  });
  start("/sign-in");
  expect(await screen.findByRole("button", { name: "Sign in with the owner's password" })).toBeTruthy();
  expect(screen.queryByLabelText("Password")).toBeNull();
  expect(screen.queryByText(/Forgot/)).toBeNull();
});

describe("a refused field takes focus with its reason, whenever a frame comes, unless the person moved on", () => {
  /** What takes focus, with what's wrong said of it. */
  const expectFocus = (field: HTMLElement, words: RegExp) => {
    expect(focused()).toBe(field);
    expect(describedAs()).toMatch(words);
  };
  /** Sent and answered, or answered only once the person has gone on to `elsewhere`. */
  async function send(
    it: ReturnType<typeof held>,
    client: QueryClient,
    [button, answer]: [string, Parameters<typeof it.answer>[0]],
    elsewhere?: HTMLElement,
  ) {
    await press(button);
    await it.sent();
    if (elsewhere) act(() => elsewhere.focus());
    await it.answer(answer);
    await settled(client);
  }
  /** The password and then the code, each missing and then refused. */
  async function both(it: ReturnType<typeof held>, client: QueryClient, button: string, code: HTMLElement) {
    const dialog = screen.getByRole("dialog");
    const password = within(dialog).getByLabelText(/^(Your p|P)assword$/);
    framesAtOnce();
    await press(button);
    expectFocus(password, /Enter your password\./);
    await paste(password, "a long password");
    await press(button);
    expectFocus(code, /digits/);
    await paste(code, "111111");
    await send(it, client, [button, wrongPassword]);
    expectFocus(password, /That isn't your password\./);
    // Once it's being put right, it's said nowhere.
    await userEvent.paste("!");
    expect(within(dialog).queryByText("That isn't your password.")).toBeNull();
    await send(it, client, [button, wrongCode]);
    expectFocus(code, /Codes change every 30 seconds/);
    await paste(code, "111111");
    const show = within(dialog).getByRole("button", { name: /show/i });
    await send(it, client, [button, wrongCode], show);
    expect(code.getAttribute("aria-invalid")).toBe("true");
    expect(focused()).toBe(show);
  }

  test("turning it off", async () => {
    const it = held();
    accountServer({ on: true }, { "POST /api/v1/account/two-step/off": it.route }, meWith({ second_step: true }));
    const { client } = start("/account/sign-in");
    await press("Turn off…");
    const dialog = await screen.findByRole("dialog", { name: "Turn off two-step sign-in?" });
    await both(it, client, "Turn it off", within(dialog).getByLabelText("Code from your app"));
  });

  test("turning it off, too many wrong codes: the wait outlasts what the form finds missing", async () => {
    const it = held();
    accountServer({ on: true }, { "POST /api/v1/account/two-step/off": it.route }, meWith({ second_step: true }));
    const { client } = start("/account/sign-in");
    await press("Turn off…");
    const dialog = await screen.findByRole("dialog", { name: "Turn off two-step sign-in?" });
    const password = within(dialog).getByLabelText("Your password");
    await paste(password, "a long password");
    await paste(within(dialog).getByLabelText("Code from your app"), "111111");
    await send(it, client, ["Turn it off", locked]);
    await userEvent.clear(password);
    await press("Turn it off");
    expectFocus(password, /Enter your password\./);
    expect(within(dialog).getByRole("alert").textContent).toContain("15 minutes");
  });

  test("turning it on with an app", async () => {
    const it = held();
    accountServer(
      { app_added: null },
      {
        "POST /api/v1/account/two-step/app": () => ({ status: 200, body: { ...newApp, password_needed: true } }),
        "PUT /api/v1/account/two-step/app": it.route,
      },
    );
    const { client } = start("/account/sign-in");
    await press("Turn on…");
    await both(it, client, "Check the code", await screen.findByLabelText("The code your app shows"));
  });

  test("turning it on with an app, sent already: Cancel waits, and the recovery codes are shown", async () => {
    const it = held();
    accountServer(
      { app_added: null },
      {
        "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }),
        "PUT /api/v1/account/two-step/app": it.route,
      },
    );
    const { client } = start("/account/sign-in");
    await press("Turn on…");
    await paste(await screen.findByLabelText("The code your app shows"), "111111");
    await press("Check the code");
    await it.sent();
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(true);
    act(() => void dialog.dispatchEvent(new Event("cancel")));
    await it.answer({ status: 200, body: { recovery_codes: ["code-1"] } });
    await settled(client);
    expect(within(screen.getByRole("dialog", { name: "Two-step sign-in is on" })).getByText("code-1")).toBeTruthy();
  });

  test("new recovery codes, their dialog shut by the browser as they're made: shown again as it was, with why not", async () => {
    const it = held();
    accountServer(
      { on: true },
      { "POST /api/v1/account/two-step/recovery-codes": it.route },
      meWith({ second_step: true }),
    );
    const { client } = start("/account/sign-in");
    await press("New recovery codes…");
    const dialog = await screen.findByRole("dialog");
    // Offline, as far as the browser can tell, it's still asked at once, never kept to be sent later.
    act(() => onlineManager.setOnline(false));
    onTestFinished(() => onlineManager.setOnline(true));
    const password = within(dialog).getByLabelText<HTMLInputElement>("Your password");
    await paste(password, "a long password");
    await paste(within(dialog).getByLabelText("Code from your app"), "111111");
    const send = within(dialog).getByRole("button", { name: "Make new codes" });
    await press("Make new codes", dialog);
    await it.sent();
    expect(focused()).toBe(send);
    // As a browser does: shown again, its first control has focus.
    (dialog as HTMLDialogElement).showModal = () => {
      dialog.setAttribute("open", "");
      password.focus();
    };
    act(() => {
      dialog.removeAttribute("open");
      send.blur();
      dialog.dispatchEvent(new Event("close"));
    });
    await nextFrame();
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(password.value).toBe("a long password");
    expect(focused()).toBe(send);
    await it.answer(wrongPassword);
    await settled(client);
    expect(within(dialog).getByText("That isn't your password.")).toBeTruthy();
  });

  test("turning it on with an app whose setup has gone: Start again stays, whatever's typed", async () => {
    const it = held();
    accountServer(
      { app_added: null },
      {
        "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }),
        "PUT /api/v1/account/two-step/app": it.route,
      },
    );
    const { client } = start("/account/sign-in");
    await press("Turn on…");
    const code = await screen.findByLabelText("The code your app shows");
    await paste(code, "111111");
    await send(it, client, [
      "Check the code",
      { status: 409, body: { code: "conflict", message: "Start again.", details: { reason: "setup_gone" } } },
    ]);
    await userEvent.clear(code);
    await press("Check the code");
    expectFocus(code, /digits/);
    expect(screen.getByRole("button", { name: "Start again" })).toBeTruthy();
  });

  test("turning it on with an app, too many wrong codes: none is sent during the wait", async () => {
    const it = held();
    const sent = accountServer(
      { app_added: null },
      {
        "POST /api/v1/account/two-step/app": () => ({ status: 200, body: newApp }),
        "PUT /api/v1/account/two-step/app": it.route,
      },
    );
    const { client } = start("/account/sign-in");
    await press("Turn on…");
    const code = (await screen.findByLabelText("The code your app shows")) as HTMLInputElement;
    await paste(code, "111111");
    await send(it, client, ["Check the code", locked]);
    expect(code.readOnly).toBe(true);
    await userEvent.type(code, "{Enter}");
    await press("Check the code");
    expect(sentTo(sent, "PUT /api/v1/account/two-step/app")).toHaveLength(1);
  });

  test("signing in", async () => {
    const it = held();
    signInServer({ "POST /api/v1/auth/two-step": it.route });
    const { client } = start("/sign-in");
    await signInWithPassword();
    const code = await screen.findByLabelText("Code from your app");
    framesAtOnce();
    await press("Continue");
    expectFocus(code, /Type the 6 digits the app shows\./);
    await type("Code from your app", "111111");
    await send(it, client, ["Continue", wrongCode]);
    expectFocus(code, /Codes change every 30 seconds/);
    // Failed for something else, the code is gone all the same, and is typed again.
    await type("Code from your app", "111111");
    await send(it, client, ["Continue", broken]);
    expect(screen.getByText("Something went wrong.")).toBeTruthy();
    expect(focused()).toBe(code);
    expect(code.getAttribute("aria-invalid")).toBeNull();
  });
});
