// While what proves it's them is with the server (DESIGN.md#signing-in-safely):
// everything else in the form waits for its answer, the way out too, in each
// form with a second step. And a form that can't reach the server says so at
// once, and sends nothing later.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { onlineManager } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { broken, describedAs, focused, held, ok, paste, press, type, wrongCode } from "../forms/testing";
import { limitsServer } from "../limits/testing";
import {
  accountServer,
  app,
  both,
  challenge,
  heldWindow,
  macBook,
  makingOptions,
  meWith,
  sentTo,
  signInServer,
} from "../passkeys/testing";
import { forgetShellShown } from "../shell/Shell";
import { forgetDoorShown } from "../signin/Door";
import { at, nextFrame, noConnection, settled, start, type Route, UNREACHABLE } from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([
  pages.account(),
  pages.settings(),
  import("../signin/InvitePage"),
  import("../passkeys/SetUpPasskey"),
]);

beforeEach(() => {
  forgetDoorShown();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
  Reflect.deleteProperty(navigator, "credentials");
});

const PROVIDER = "f0000000-0000-4000-8000-000000000001";
const LEE_A = "a0000000-0000-4000-8000-000000000002";
const LEE = "p0000000-0000-4000-8000-000000000002";
const SIGN_IN = "POST /api/v1/auth/sign-in";
const TWO_STEP = "POST /api/v1/auth/two-step";
const SIGN_OUT = "POST /api/v1/auth/sign-out";
const OWNERSHIP = `POST /api/v1/profiles/${LEE}/ownership`;
const off = (control: HTMLElement) =>
  (control as HTMLButtonElement).disabled || control.getAttribute("aria-disabled") === "true";

/** Sign-in's second step, answered by `it`. */
async function secondStep(
  it: ReturnType<typeof held>,
  ways = ["totp", "passkey", "recovery"],
  more: Record<string, Route> = {},
) {
  const browser = heldWindow();
  const session = { on: false };
  const sent = signInServer({
    "GET /api/v1/me": () =>
      session.on
        ? { status: 200, body: both }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    [SIGN_IN]: () => ({
      status: 401,
      body: { code: "two_step", message: "Confirm it's you.", details: { reason: "two_step", ways, stopped: false } },
    }),
    "POST /api/v1/auth/two-step/passkey": ok(challenge),
    [TWO_STEP]: async (body, url) => {
      const answer = await it.route(body, url);
      if (answer.status === 200) session.on = true;
      return answer;
    },
    [SIGN_OUT]: () => {
      session.on = false;
      return { status: 200, body: {} };
    },
    ...more,
  });
  const { client } = start("/sign-in");
  await type("Sign-in name", "simon");
  await type("Password", "a long password");
  await press("Sign in");
  await screen.findByRole("heading", { name: "Two-step sign-in" });
  return { sent, client, browser, session };
}
const signedIn = { status: 200, body: { ...both, recovery_codes_left: null, stopped: false, return_to: null } };

describe("sign-in's second step, sent", () => {
  test("a code: Back, a recovery code, a passkey, typing and Enter wait for its answer, then work", async () => {
    const it = held();
    const { sent, browser, client } = await secondStep(it);
    const code = await screen.findByLabelText<HTMLInputElement>("Code from your app");
    await paste(code, "111111");
    await userEvent.keyboard("{Enter}");
    await it.sent();
    const controls = ["Back to sign in", "Use a recovery code", "Use a passkey instead"].map((name) =>
      screen.getByRole("button", { name }),
    );
    for (const control of controls) {
      expect(off(control)).toBe(true);
      await userEvent.click(control);
    }
    await userEvent.type(code, "2{Enter}");
    expect(code.value).toBe("111 111");
    expect(code.isConnected).toBe(true);
    expect(browser.windows).toHaveLength(0);
    expect(sentTo(sent, TWO_STEP)).toHaveLength(1);
    await it.answer(wrongCode);
    await settled(client);
    for (const control of controls) expect(off(control)).toBe(false);
    await press("Back to sign in");
    expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
  });

  test("a passkey, with passkeys only: Back and a recovery code wait too", async () => {
    const it = held();
    const { browser } = await secondStep(it, ["passkey", "recovery"]);
    await press("Use your passkey");
    await browser.opened();
    // Only the browser's window so far: Back still goes.
    expect(off(screen.getByRole("button", { name: "Back to sign in" }))).toBe(false);
    await browser.answer();
    await it.sent();
    for (const name of ["Back to sign in", "Use a recovery code"])
      expect(off(screen.getByRole("button", { name }))).toBe(true);
    await it.answer(signedIn);
    await waitFor(() => expect(at.current).not.toMatch(/^\/sign-in/));
  });

  /** A code sent, then left by the browser's Back before its answer. */
  async function leftWaiting(more: Record<string, Route> = {}) {
    const it = held();
    const page = await secondStep(it, undefined, more);
    await paste(await screen.findByLabelText("Code from your app"), "111111");
    await press("Continue");
    await it.sent();
    act(() => at.navigate("/invite/ABCD-EFGH-JKLM-NPQR"));
    return { it, ...page };
  }

  test("left by the browser's Back, its answer signs out again, and nobody is in", async () => {
    const { it, sent, client, session } = await leftWaiting();
    const here = at.current;
    await it.answer(signedIn);
    await waitFor(() => expect(sentTo(sent, SIGN_OUT)).toHaveLength(1));
    await settled(client);
    expect(session.on).toBe(false);
    expect(at.current).toBe(here);
    expect(client.getQueryData(["me"])).toBeFalsy();
  });

  test("left, the next sign-in waits until that one's signed out", async () => {
    const out = held();
    const { it, sent, client } = await leftWaiting({ [SIGN_OUT]: out.route });
    act(() => at.navigate("/sign-in"));
    await type("Sign-in name", "lee");
    await type("Password", "a long password");
    await press("Sign in");
    await it.answer(signedIn);
    await out.sent();
    expect(sentTo(sent, SIGN_IN)).toHaveLength(1);
    await out.answer({ status: 204, body: undefined });
    await waitFor(() => expect(sentTo(sent, SIGN_IN)).toHaveLength(2));
    await settled(client);
  });

  test.each([
    ["its answer lost, it may have been signed in: it's signed out", broken, false],
    ["the signing out failing, it's tried once more", signedIn, true],
  ])("left, %s", async (_, answer, fails) => {
    const out = held();
    const { it, sent } = await leftWaiting({ [SIGN_OUT]: out.route });
    await it.answer(answer);
    if (fails) await out.answer(broken);
    await out.answer({ status: 204, body: undefined });
    expect(sentTo(sent, SIGN_OUT)).toHaveLength(fails ? 2 : 1);
  });

  test("left by the browser's Back, and refused: there's nobody to sign out", async () => {
    const { it, sent, client } = await leftWaiting();
    await it.answer(wrongCode);
    await settled(client);
    expect(sentTo(sent, SIGN_OUT)).toHaveLength(0);
  });
});

describe("setting two-step up on the way in, sent", () => {
  const APP = "PUT /api/v1/account/two-step/app";
  const ADD = "POST /api/v1/account/passkeys";
  const newApp = ok({ secret: "JBSWY3DPEHPK3PXP", uri: "otpauth://totp/x", password_needed: false });
  const CODE = "The code your app shows";
  const codes = { recovery_codes: ["aaaa-bbbb", "cccc-dddd"] };
  const kept = "Keep these recovery codes";
  const controls = (...names: string[]) => names.map((name) => screen.getByRole("button", { name }));

  /** Required, with the app's code answered by `code` and a passkey by `passkey`. */
  function required(more: Record<string, Route>) {
    const browser = heldWindow();
    const sent = accountServer(
      {},
      [],
      {
        "POST /api/v1/account/two-step/app": newApp,
        "POST /api/v1/account/passkeys/options": makingOptions,
        ...more,
      },
      meWith({ two_step_setup_needed: true }),
    );
    return { browser, sent, ...start("/") };
  }

  test("the app's first code: a passkey instead and Sign out wait, so its recovery codes are shown", async () => {
    const it = held();
    const { sent, client } = required({ [APP]: it.route });
    await paste(await screen.findByLabelText(CODE), "111111");
    await press("Continue");
    await it.sent();
    const others = controls("Use a passkey instead", "Sign out");
    for (const other of others) {
      expect(off(other), other.textContent ?? "").toBe(true);
      await userEvent.click(other);
    }
    expect(sentTo(sent, SIGN_OUT)).toHaveLength(0);
    await it.answer(wrongCode);
    await settled(client);
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
    await paste(screen.getByLabelText(CODE), "222222");
    await press("Continue");
    await it.answer({ status: 200, body: codes });
    expect(await screen.findByRole("heading", { name: kept })).toBeTruthy();
  });

  test("a passkey: the app instead and Sign out wait once the browser has made it", async () => {
    const it = held();
    const { browser, sent, client } = required({ [ADD]: it.route });
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    const others = controls("Use an authenticator app instead", "Sign out");
    // Only the browser's window so far: another way still closes it.
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
    await browser.answer();
    await it.sent();
    for (const other of others) {
      expect(off(other), other.textContent ?? "").toBe(true);
      await userEvent.click(other);
    }
    expect(sentTo(sent, SIGN_OUT)).toHaveLength(0);
    await it.answer(broken);
    await settled(client);
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
    await press("Add the passkey");
    await browser.opened(2);
    await browser.answer();
    await it.answer({ status: 200, body: codes });
    expect(await screen.findByRole("heading", { name: kept })).toBeTruthy();
  });

  test("a passkey, tried again after a lost answer: they wait while the list is read for it too", async () => {
    const it = held();
    const list = held();
    const { browser, client } = required({ [ADD]: it.route, "GET /api/v1/account/passkeys": list.route });
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    await browser.answer();
    await it.answer(broken);
    await list.sent();
    const others = controls("Use an authenticator app instead", "Sign out");
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(true);
    await list.answer(broken);
    await settled(client);
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
    await press("Add the passkey");
    await list.sent();
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(true);
    // It isn't there: only the browser's window again.
    await list.answer({ status: 200, body: { passkeys: [], at_most: 10, address: "x", name: "x" } });
    await browser.opened(2);
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
  });

  test("signing out closes the browser's window, and sends no code or passkey after", async () => {
    const it = held();
    const { browser, sent, client } = required({ [SIGN_OUT]: it.route });
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    await press("Sign out");
    await it.sent();
    expect(browser.stopped()).toBe(true);
    expect(screen.queryByText("No passkey was made")).toBeNull();
    await press("Add the passkey");
    expect(browser.windows).toHaveLength(1);
    await press("Use an authenticator app instead");
    await paste(await screen.findByLabelText(CODE), "111111");
    await press("Continue");
    expect(sentTo(sent, APP)).toHaveLength(0);
    // Not signed out after all, it goes on.
    await it.answer(broken);
    await settled(client);
    await press("Continue");
    await waitFor(() => expect(sentTo(sent, APP)).toHaveLength(1));
    expect(sentTo(sent, ADD)).toHaveLength(0);
  });

  test("not signed out after all, the window it closed isn't said to have made no passkey", async () => {
    const { browser, client } = required({ [SIGN_OUT]: () => broken });
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    await press("Sign out");
    await settled(client);
    expect(browser.stopped()).toBe(true);
    expect(screen.queryByText("No passkey was made")).toBeNull();
    await press("Add the passkey");
    await browser.opened(2);
  });

  test("a passkey made as the connection goes is forgotten: it was never sent", async () => {
    const { browser, sent, client } = required({});
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    noConnection(client);
    await browser.answer();
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
    expect(browser.forgotten).toHaveBeenCalledTimes(1);
    expect(sentTo(sent, ADD)).toHaveLength(0);
  });

  test("only offered: Not now waits", async () => {
    const it = held();
    signInServer({
      [SIGN_IN]: ok(meWith({ two_step_offer: true })),
      "POST /api/v1/account/two-step/app": newApp,
      [APP]: it.route,
    });
    const { client } = start("/sign-in");
    await type("Sign-in name", "simon");
    await type("Password", "a long password");
    await press("Sign in");
    await press("Set it up");
    await paste(await screen.findByLabelText(CODE), "111111");
    await press("Continue");
    await it.sent();
    const [notNow] = controls("Not now");
    expect(off(notNow!)).toBe(true);
    await userEvent.click(notNow!);
    await it.answer(wrongCode);
    await settled(client);
    expect(off(notNow!)).toBe(false);
    await paste(screen.getByLabelText(CODE), "222222");
    await press("Continue");
    await it.answer({ status: 200, body: codes });
    expect(await screen.findByRole("heading", { name: kept })).toBeTruthy();
  });
});

/** Each form with a second step: where it is, what opens it, what's typed, what sends it, and what's off meanwhile. */
type Form = {
  form: string;
  path: string;
  open?: string;
  route: string;
  fill: Record<string, string>;
  send: string;
  more?: Record<string, Route>;
};
const provider = {
  "GET /api/v1/auth/sso": ok({
    ways: [{ provider: PROVIDER, kind: "oidc", name: "Authentik", address: window.location.origin, here: true }],
  }),
  "GET /api/v1/account/sign-in": ok({ password: true, links: [] }),
};
const email = {
  "GET /api/v1/auth/sso": ok({ ways: [] }),
  "GET /api/v1/account/email": ok({ pending: "alex@example.com" }),
};
const lee = {
  id: LEE_A,
  name: "lee",
  home: false,
  password: true,
  password_change_needed: false,
  two_step: false,
  two_step_required: false,
  created: "2026-10-02T09:12:00Z",
  last_seen: null,
  profiles: [
    {
      id: LEE,
      account: LEE_A,
      name: "Lee",
      role: "administrator",
      main: true,
      has_pin: false,
      subtitles: "foreign",
      picture: null,
      created: "2026-10-02T09:12:00Z",
    },
  ],
};
const handing = {
  ...limitsServer(LEE, {}, { role: "administrator" }).routes,
  "GET /api/v1/accounts": ok([lee]),
  [`GET /api/v1/accounts/${LEE_A}`]: ok(lee),
  [`GET /api/v1/accounts/${LEE_A}/sessions`]: ok([]),
  "GET /api/v1/invitations": ok([]),
};
const mine = { "Your password": "a long password" };
const forms: Form[] = [
  {
    form: "turning two-step off",
    path: "/account/sign-in",
    open: "Turn off…",
    route: "POST /api/v1/account/two-step/off",
    fill: mine,
    send: "Turn it off",
  },
  {
    form: "adding a passkey",
    path: "/account/sign-in",
    open: "Add a passkey…",
    route: "POST /api/v1/account/passkeys/options",
    fill: mine,
    send: "Continue",
  },
  {
    form: "linking a provider",
    path: "/account/sign-in",
    open: "Link Authentik…",
    route: "POST /api/v1/auth/confirm",
    fill: mine,
    send: "Continue",
    more: provider,
  },
  {
    form: "removing an email address",
    path: "/account/email",
    open: "Remove address…",
    route: "POST /api/v1/account/email",
    fill: { "Current password": "a long password" },
    send: "Remove email",
    more: email,
  },
  {
    form: "handing over ownership",
    path: `/settings/users/a/${LEE_A}/${LEE}`,
    open: "Hand over ownership…",
    route: OWNERSHIP,
    fill: mine,
    send: "Hand over ownership",
    more: handing,
  },
  {
    form: "changing the password",
    path: "/account/sign-in",
    route: "POST /api/v1/account/password",
    fill: { "Current password": "a long password", "New password": "another long password" },
    send: "Change password",
  },
  {
    form: "confirming for administration",
    path: "/settings/network",
    route: "POST /api/v1/auth/confirm",
    fill: { Password: "a long password" },
    send: "Confirm",
    more: {
      "GET /api/v1/network/settings": () => ({
        status: 403,
        body: { code: "confirmation_required", message: "Enter your password again to use Settings." },
      }),
    },
  },
];

async function opened(row: Form, it: { route: Route }) {
  const browser = heldWindow();
  const sent = accountServer(
    app,
    [macBook],
    { "POST /api/v1/account/passkeys/challenge": ok(challenge), ...row.more, [row.route]: it.route },
    both,
  );
  const { client } = start(row.path);
  if (row.open) await press(row.open);
  const inDialog = row.form !== "changing the password";
  if (inDialog) await screen.findByRole("dialog");
  const scope = () => (inDialog ? within(screen.getByRole("dialog")) : screen);
  const fields: HTMLInputElement[] = [];
  for (const [label, text] of Object.entries(row.fill)) {
    const field = await scope().findByLabelText<HTMLInputElement>(label);
    await paste(field, text);
    fields.push(field);
  }
  const code = await scope().findByLabelText<HTMLInputElement>("Code from your app");
  await paste(code, "111111");
  return { browser, sent, client, scope, fields: [...fields, code], tries: () => sentTo(sent, row.route).length };
}

describe.each(forms)("$form", (row) => {
  test("sent, its fields, the other ways and the way out wait for the answer, then work", async () => {
    const it = held();
    const { browser, scope, fields, tries } = await opened(row, it);
    const typed = fields.map((f) => f.value);
    await userEvent.click(scope().getByRole("button", { name: row.send }));
    await it.sent();
    const others = scope()
      .getAllByRole("button")
      .filter((b) => /passkey|^Cancel$/.test(b.textContent ?? "") && !/…$/.test(b.textContent ?? ""));
    expect(others.length).toBeGreaterThan(0);
    for (const other of others) expect(off(other), other.textContent ?? "").toBe(true);
    for (const field of fields) await userEvent.type(field, "9{Enter}");
    expect(fields.map((f) => f.value)).toEqual(typed);
    expect(browser.windows).toHaveLength(0);
    expect(tries()).toBe(1);
    await it.answer(wrongCode);
    await waitFor(() => {
      for (const other of others) expect(off(other), other.textContent ?? "").toBe(false);
    });
    for (const field of fields) expect(field.readOnly).toBe(false);
  });

  test("offline, it fails at once, keeps what was typed, and sends nothing once it's back", async () => {
    const { client, scope, fields, tries } = await opened(row, held());
    noConnection(client);
    await userEvent.click(scope().getByRole("button", { name: row.send }));
    // Beside the form, not only over the page.
    await waitFor(() =>
      expect(within(fields[0]!.closest("dialog") ?? fields[0]!.form!).getByText(/Can't reach the server/)).toBeTruthy(),
    );
    // The code goes once it's been used; the password is there to be sent again.
    expect(fields[0]!.value).toBe("a long password");
    // None waits for the network, to go by itself.
    expect(
      client
        .getMutationCache()
        .getAll()
        .filter((m) => m.state.isPaused),
    ).toEqual([]);
    act(() => onlineManager.setOnline(true));
    await nextFrame();
    expect(tries()).toBe(0);
  });
});

test("Account → Email says which is missing at its field, the password first", async () => {
  const removing = forms.find((f) => f.form === "removing an email address")!;
  const it = held();
  const { fields, scope, tries } = await opened(removing, it);
  const [password, code] = fields as [HTMLInputElement, HTMLInputElement];
  await userEvent.clear(password);
  await userEvent.clear(code);
  await userEvent.click(scope().getByRole("button", { name: "Remove email" }));
  await waitFor(() => expect(focused()).toBe(password));
  expect(describedAs()).toMatch(/Enter your current password\./);
  expect(code.getAttribute("aria-invalid")).toBe("true");
  expect(tries()).toBe(0);
  await userEvent.paste("a long password");
  expect(password.getAttribute("aria-invalid")).not.toBe("true");
});
