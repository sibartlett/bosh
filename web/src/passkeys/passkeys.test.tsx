import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { forgetTakenUp, isDropped, takeUp } from "../askedAs";
import { broken, describedAs, focused, held, press, refused, type, wrongCode, wrongPassword } from "../forms/testing";
import { forgetDoorShown } from "../signin/Door";
import { at, framesAtOnce, serve, settled, start, twoTabs, type Handler, type Route } from "../testing";

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const HERE = { address: "http://localhost:3000", name: "localhost", here: true };
const ELSEWHERE = { address: "https://bosh.example.com", name: "bosh.example.com", here: false };

const bytes = (text: string) => new TextEncoder().encode(text).buffer;
const signedOut: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
const meWith = (more: Record<string, unknown> = {}) => ({
  account: {
    id: ACCOUNT,
    name: "simon",
    password_change_needed: false,
    second_step: false,
    two_step: false,
    passkeys: false,
    recovery_codes_due: false,
    two_step_offer: false,
    two_step_setup_needed: false,
    ...more,
  },
  profile: { id: SIMON, name: "Simon", role: "owner", main: true },
});
const options = (passkeys: unknown) => ({
  status: 200,
  body: { password: true, owner_password: false, home: true, passkeys },
});

/**
 * The browser's passkeys, stood in for: making one answers `made`'s
 * credential, using one `used`'s, or what `refuse` throws.
 */
function authenticator(refuse?: () => Error | null) {
  vi.stubGlobal("isSecureContext", true);
  vi.stubGlobal("PublicKeyCredential", function PublicKeyCredential() {});
  const credentials = {
    create: vi.fn(async () => {
      const refused = refuse?.();
      if (refused) throw refused;
      return {
        id: "k1",
        rawId: bytes("k1"),
        type: "public-key",
        response: {
          attestationObject: bytes("attested"),
          clientDataJSON: bytes("{}"),
          getTransports: () => ["internal"],
        },
        getClientExtensionResults: () => ({}),
      };
    }),
    get: vi.fn(async () => {
      const refused = refuse?.();
      if (refused) throw refused;
      return {
        id: "k1",
        rawId: bytes("k1"),
        type: "public-key",
        response: {
          authenticatorData: bytes("data"),
          clientDataJSON: bytes("{}"),
          signature: bytes("signed"),
          userHandle: bytes("simon"),
        },
        getClientExtensionResults: () => ({}),
      };
    }),
  };
  Object.defineProperty(navigator, "credentials", { value: credentials, configurable: true });
  return credentials;
}

/** What the browser answered, as the server is sent it: binary fields as base64url. */
const usedAnswer = {
  id: "k1",
  rawId: "azE",
  type: "public-key",
  response: { authenticatorData: "ZGF0YQ", clientDataJSON: "e30", signature: "c2lnbmVk", userHandle: "c2ltb24" },
};
const challenge = { publicKey: { challenge: "AAAA", rpId: "localhost", allowCredentials: [] } };

/** Signed out, at the sign-in page, with `more`; signed in once a sign-in answers. */
function signInServer(more: Record<string, Handler> = {}, passkeys: unknown = HERE) {
  let inNow = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (inNow ? { status: 200, body: meWith() } : signedOut),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/auth/sign-in-options": () => options(passkeys),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "POST /api/v1/auth/passkey/challenge": () => ({ status: 200, body: { id: "c1", options: challenge } }),
    "POST /api/v1/auth/passkey": () => {
      inNow = true;
      return { status: 200, body: meWith() };
    },
    ...more,
  });
  return sent;
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

test("a passkey signs in by itself from the sign-in page's button, as both steps", async () => {
  const browser = authenticator();
  const sent = signInServer();
  start("/sign-in");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Sign in with a passkey" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/auth/passkey")).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/auth/passkey")[0]?.body).toMatchObject({ id: "c1", credential: usedAnswer });
  // The challenge went to the browser as bytes.
  const asked = browser.get.mock.calls[0] as unknown as [{ publicKey: { challenge: Uint8Array } }];
  expect(Array.from(asked[0].publicKey.challenge)).toEqual([0, 0, 0]);
  await waitFor(() => expect(at.current).not.toMatch(/^\/sign-in/));
  // The name field offers saved passkeys too.
  expect(sentTo(sent, "POST /api/v1/auth/sign-in")).toHaveLength(0);
});

test("a passkey not used says so above the ways in, and the button is offered again", async () => {
  authenticator(() => new DOMException("closed", "NotAllowedError"));
  signInServer();
  start("/sign-in");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Sign in with a passkey" }));
  expect(await screen.findByText("No passkey was used. Try again, or sign in another way.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Sign in with a passkey" })).toBeTruthy();
});

test("opened away from where passkeys belong, there's no button, and the page says where to open Bosh", async () => {
  authenticator();
  signInServer({}, ELSEWHERE);
  start("/sign-in");
  // At a plain address, a link opens the same page at passkeys' address.
  expect(await screen.findByText(/Passkeys need Bosh’s address\./)).toBeTruthy();
  const link = screen.getByRole("link", { name: "Open this page at bosh.example.com" }) as HTMLAnchorElement;
  expect(link.href.startsWith("https://bosh.example.com/")).toBe(true);
  expect(screen.queryByRole("button", { name: "Sign in with a passkey" })).toBeNull();
  expect((screen.getByLabelText("Sign-in name") as HTMLInputElement).autocomplete).toBe("username");
});

test("with passkeys only, the second step is the passkey, and a recovery code is a link away", async () => {
  authenticator();
  const sent = signInServer({
    "POST /api/v1/auth/sign-in": () => ({
      status: 401,
      body: {
        code: "two_step",
        message: "Confirm it's you.",
        details: { reason: "two_step", ways: ["passkey", "recovery"], stopped: false },
      },
    }),
    "POST /api/v1/auth/two-step/passkey": () => ({ status: 200, body: challenge }),
    "POST /api/v1/auth/two-step": () => ({ status: 200, body: { ...meWith(), stopped: false } }),
  });
  start("/sign-in");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Sign-in name"), "simon");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByText("Confirm it's you with your passkey.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Use a recovery code" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Use your passkey" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/auth/two-step")).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/auth/two-step")[0]?.body).toMatchObject({ passkey: usedAnswer });
});

/** Signed in at Account → Sign-in, with `two` for two-step, `keys` the account's passkeys, and `more`. */
function accountServer(
  two: Record<string, unknown>,
  keys: unknown[],
  more: Record<string, Route> = {},
  who = meWith({ passkeys: keys.length > 0 }),
) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: { password: true, links: [] } }),
    "GET /api/v1/auth/sign-in-options": () => options(HERE),
    "GET /api/v1/account/two-step": () => ({
      status: 200,
      body: { on: false, required: false, stopped: false, recovery_codes_left: 0, recovery_codes_due: false, ...two },
    }),
    "GET /api/v1/account/passkeys": () => ({
      status: 200,
      body: { passkeys: keys, at_most: 10, address: HERE.address, name: HERE.name },
    }),
    ...more,
  });
}

/** What a passkey is made from. */
const makingOptions = () => ({
  status: 200,
  body: { publicKey: { challenge: "AAAA", user: { id: "c2ltb24", name: "simon" } } },
});

const macBook = {
  id: "pk1",
  name: "MacBook",
  added: "2026-10-02T09:20:00Z",
  last_used: null,
  made_at: "localhost",
  works: true,
  here: false,
};

test("Account → Sign-in: adding a passkey takes the password, then the browser makes it, then it's named", async () => {
  const browser = authenticator();
  const sent = accountServer({}, [], {
    "POST /api/v1/account/passkeys/options": () => ({
      status: 200,
      body: {
        publicKey: {
          challenge: "AAAA",
          rp: { id: "localhost", name: "Bosh" },
          user: { id: "c2ltb24", name: "simon", displayName: "Simon" },
          pubKeyCredParams: [{ type: "public-key", alg: -7 }],
          excludeCredentials: [{ type: "public-key", id: "azA" }],
        },
      },
    }),
    "POST /api/v1/account/passkeys": (body) => ({
      status: 200,
      body: { passkey: { ...macBook, name: (body as { name: string }).name } },
    }),
  });
  start("/account/sign-in");
  expect(await screen.findByText("0 of 10.")).toBeTruthy();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Add a passkey…" }));
  const asking = await screen.findByRole("dialog", { name: "Add a passkey?" });
  await user.click(within(asking).getByRole("button", { name: "Continue" }));
  expect(await within(asking).findByText("Enter your password.")).toBeTruthy();
  await user.type(within(asking).getByLabelText("Your password"), "a long password");
  await user.click(within(asking).getByRole("button", { name: "Continue" }));
  const naming = await screen.findByRole("dialog", { name: "Name your passkey" });
  expect(sentTo(sent, "POST /api/v1/account/passkeys/options")[0]?.body).toEqual({ password: "a long password" });
  // The account's own passkeys are left out, as bytes.
  const made = browser.create.mock.calls[0] as unknown as [
    { publicKey: { user: { id: Uint8Array }; excludeCredentials: { id: Uint8Array }[] } },
  ];
  expect(new TextDecoder().decode(made[0].publicKey.user.id)).toBe("simon");
  expect(new TextDecoder().decode(made[0].publicKey.excludeCredentials[0]?.id)).toBe("k0");
  const name = within(naming).getByLabelText("Name");
  await user.clear(name);
  await user.type(name, "MacBook");
  await user.click(within(naming).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/account/passkeys")).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/account/passkeys")[0]?.body).toMatchObject({
    name: "MacBook",
    credential: { id: "k1", rawId: "azE", response: { attestationObject: "YXR0ZXN0ZWQ", transports: ["internal"] } },
  });
  expect(await screen.findByText("Added MacBook. It signs you in with no password.")).toBeTruthy();
});

test("Account → Sign-in: a passkey not named yet as another tab switches profile is said not to be saved", async () => {
  authenticator();
  accountServer({}, [], {
    "POST /api/v1/account/passkeys/options": makingOptions,
  });
  start("/account/sign-in");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add a passkey…" }));
  await user.click(await screen.findByRole("button", { name: "Continue" }));
  await user.type(await screen.findByLabelText("Your password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await screen.findByRole("dialog", { name: "Name your passkey" });
  takeUp("kid", true);
  cleanup();
  expect(isDropped()).toBe(true);
  forgetTakenUp();
});

test("Account → Sign-in: no passkey made says so, and Try again asks the browser again without the password", async () => {
  let refused = true;
  const browser = authenticator(() => (refused ? new DOMException("closed", "NotAllowedError") : null));
  const sent = accountServer({}, [], {
    "POST /api/v1/account/passkeys/options": makingOptions,
  });
  start("/account/sign-in");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add a passkey…" }));
  const asking = await screen.findByRole("dialog", { name: "Add a passkey?" });
  await user.type(within(asking).getByLabelText("Your password"), "a long password");
  await user.click(within(asking).getByRole("button", { name: "Continue" }));
  const none = await screen.findByRole("dialog", { name: "No passkey was made" });
  refused = false;
  await user.click(within(none).getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("dialog", { name: "Name your passkey" })).toBeTruthy();
  expect(browser.create).toHaveBeenCalledTimes(2);
  expect(sentTo(sent, "POST /api/v1/account/passkeys/options")).toHaveLength(1);
});

test("Account → Sign-in: the only second step stays while two-step is required; one made elsewhere only goes", async () => {
  authenticator();
  const sent = accountServer({ on: true, required: true, recovery_codes_left: 10, app_added: null }, [
    macBook,
    { ...macBook, id: "pk2", name: "Old phone", made_at: "bosh.old.example", works: false },
  ]);
  start("/account/sign-in");
  expect(await screen.findByText("Made at bosh.old.example, so it no longer works")).toBeTruthy();
  expect(screen.getByText("Your passkey works in place of a code")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Add an authenticator app…" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Rename Old phone" })).toBeNull();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Remove MacBook" }));
  const only = await screen.findByRole("dialog", { name: "MacBook is your only second step" });
  await user.click(within(only).getByRole("button", { name: "OK" }));
  expect(sentTo(sent, "DELETE /api/v1/account/passkeys/pk1")).toHaveLength(0);
});

test("Account → Sign-in: turning two-step on with passkeys, the password and then one of them", async () => {
  authenticator();
  const sent = accountServer({}, [macBook], {
    "POST /api/v1/account/passkeys/challenge": () => ({ status: 200, body: challenge }),
    "POST /api/v1/account/two-step/passkeys": () => ({
      status: 200,
      body: { recovery_codes: Array.from({ length: 10 }, (_, n) => `code-${n}`) },
    }),
  });
  start("/account/sign-in");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Turn on…" }));
  const choosing = await screen.findByRole("dialog", { name: "Turn on two-step sign-in" });
  await user.click(within(choosing).getByRole("radio", { name: /Your passkeys/ }));
  expect(within(choosing).getByText("MacBook, here or on any device that has one.")).toBeTruthy();
  await user.click(within(choosing).getByRole("button", { name: "Continue" }));
  const asking = await screen.findByRole("dialog", { name: "Use your passkeys?" });
  await user.type(within(asking).getByLabelText("Your password"), "a long password");
  await user.click(within(asking).getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("dialog", { name: "Two-step sign-in is on" })).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/two-step/passkeys")[0]?.body).toMatchObject({
    password: "a long password",
    passkey: usedAnswer,
  });
});

test("Account → Email accepts a passkey without sending an empty password", async () => {
  authenticator();
  const sent = accountServer({}, [macBook], {
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com" } }),
    "POST /api/v1/account/passkeys/challenge": () => ({ status: 200, body: challenge }),
    "POST /api/v1/account/email": () => ({ status: 200, body: { pending: null } }),
  });
  start("/account/email");
  await userEvent.click(await screen.findByRole("button", { name: "Remove address…" }));
  await userEvent.click(await screen.findByRole("button", { name: "Use a passkey" }));
  expect(await screen.findByText("Email removed.")).toBeTruthy();
  const body = sentTo(sent, "POST /api/v1/account/email")[0]?.body;
  expect(body).toMatchObject({ action: "remove", passkey: usedAnswer });
  expect(body).not.toHaveProperty("password");
});

test("the browser's passkey window closes with the question it was for, and the next one opens its own", async () => {
  const { get } = authenticator();
  // Open until it's stopped, as the browser's is.
  const windows: AbortSignal[] = [];
  get.mockImplementation(((asked: CredentialRequestOptions) => {
    windows.push(asked.signal!);
    return new Promise((_, refuse) =>
      asked.signal!.addEventListener("abort", () => refuse(new DOMException("", "AbortError"))),
    );
  }) as never);
  const confirm = {
    status: 403,
    body: { code: "confirmation_required", message: "Enter your password again to use Settings." },
  };
  const who = meWith({ passkeys: true });
  const sent = accountServer(
    {},
    [macBook],
    {
      "GET /api/v1/network/settings": () => confirm,
      "POST /api/v1/account/passkeys/challenge": () => ({ status: 200, body: challenge }),
    },
    who,
  );
  const { switchTo } = twoTabs({ who });
  const { client } = start("/settings/network");
  let dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.click(await within(dialog).findByRole("button", { name: "Use a passkey" }));
  await waitFor(() => expect(windows).toHaveLength(1));
  const alex = { ...who, profile: { ...who.profile, id: "alex", name: "Alex", main: false } };
  await switchTo(alex, client);
  await waitFor(() => expect(windows[0]!.aborted).toBe(true));
  dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(within(dialog).getByRole("alert").textContent).toBe("");
  await userEvent.click(await within(dialog).findByRole("button", { name: "Use a passkey" }));
  await waitFor(() => expect(windows).toHaveLength(2));
  expect(windows[1]!.aborted).toBe(false);
  expect(sentTo(sent, "POST /api/v1/auth/confirm")).toHaveLength(0);
});

describe("a passkey's name that's missing or refused takes focus, read with what's wrong", () => {
  const refusal = refused({ name: "That can't be used." });
  /** Empty, then refused as often as it's sent; focus goes to `Name` each time. */
  async function named(save: string, it: ReturnType<typeof held>, client: QueryClient) {
    const field = () => screen.getByLabelText("Name");
    await userEvent.clear(field());
    await press(save);
    await waitFor(() => expect(focused()).toBe(field()));
    expect(describedAs()).toMatch(/name/i);
    await type("Name", "Laptop");
    for (let time = 0; time < 2; time++) {
      await press(save);
      await it.answer(refusal);
      await settled(client);
      expect(focused()).toBe(field());
      expect(describedAs()).toMatch(/That can't be used\./);
    }
    // Failed for something else, the name isn't blamed again.
    await press(save);
    await it.answer(broken);
    await settled(client);
    expect(field().getAttribute("aria-invalid")).toBeNull();
    expect(screen.queryByText("That can't be used.")).toBeNull();
    // Nor is one typed since it was sent, and focus stays with it.
    await press(save);
    await it.sent();
    await type("Name", " at work");
    const typed = screen.getByLabelText<HTMLInputElement>("Name").value;
    await it.answer(refusal);
    await settled(client);
    expect(field().getAttribute("aria-invalid")).toBeNull();
    expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe(typed);
    // Why it wasn't saved is still said, until it's changed again.
    expect(screen.getByText("That can't be used.")).toBeTruthy();
    await type("Name", "!");
    expect(screen.queryByText("That can't be used.")).toBeNull();
    // Sent as it is now, it's the one refused.
    await press(save);
    await it.answer(refusal);
    await settled(client);
    expect(describedAs()).toMatch(/That can't be used\./);
  }

  test("adding one", async () => {
    authenticator();
    const it = held();
    accountServer({}, [], {
      "POST /api/v1/account/passkeys/options": makingOptions,
      "POST /api/v1/account/passkeys": it.route,
    });
    const { client } = start("/account/sign-in");
    await press("Add a passkey…");
    await type("Your password", "a long password");
    await press("Continue");
    await screen.findByRole("dialog", { name: "Name your passkey" });
    await named("Save", it, client);
  });

  test("renaming one", async () => {
    const it = held();
    accountServer({}, [macBook], { "PATCH /api/v1/account/passkeys/pk1": it.route });
    const { client } = start("/account/sign-in");
    await press("Rename MacBook");
    await named("Save", it, client);
  });

  test("setting one up on the way in", async () => {
    authenticator();
    const it = held();
    accountServer(
      {},
      [],
      { "POST /api/v1/account/passkeys/options": makingOptions, "POST /api/v1/account/passkeys": it.route },
      meWith({ two_step_setup_needed: true }),
    );
    const { client } = start("/");
    await press("Use a passkey instead");
    await screen.findByLabelText("Name");
    await named("Add the passkey", it, client);
  });
});

describe("the password before a passkey takes focus when it's missing or refused, whenever a frame comes", () => {
  /** Asked for, then refused; and left alone once the person has moved to Cancel. */
  async function asked(send: string, it: ReturnType<typeof held>, client: QueryClient) {
    const field = await screen.findByLabelText("Your password");
    framesAtOnce();
    await press(send);
    expect(focused()).toBe(field);
    expect(describedAs()).toMatch(/Enter your password\./);
    await type("Your password", "not this one");
    await press(send);
    await it.answer(wrongPassword);
    await settled(client);
    expect(focused()).toBe(field);
    expect(describedAs()).toMatch(/That isn't your password\./);
    await press(send);
    await it.sent();
    const cancel = within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" });
    act(() => cancel.focus());
    await it.answer(wrongPassword);
    await settled(client);
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(focused()).toBe(cancel);
  }

  test("adding one", async () => {
    authenticator();
    const it = held();
    accountServer({}, [], { "POST /api/v1/account/passkeys/options": it.route });
    const { client } = start("/account/sign-in");
    await press("Add a passkey…");
    await asked("Continue", it, client);
  });

  test("turning two-step on with one", async () => {
    authenticator();
    const it = held();
    accountServer({}, [macBook], {
      "POST /api/v1/account/passkeys/challenge": () => ({ status: 200, body: challenge }),
      "POST /api/v1/account/two-step/passkeys": it.route,
    });
    const { client } = start("/account/sign-in");
    await press("Turn on…");
    await userEvent.click(await screen.findByRole("radio", { name: /^Your passkeys/ }));
    await press("Continue");
    await screen.findByRole("dialog", { name: "Use your passkeys?" });
    await asked("Continue", it, client);
  });
});

test("a passkey asked for again doesn't say what was refused the time before", async () => {
  authenticator();
  const challenges = held();
  accountServer({}, [macBook], {
    "POST /api/v1/account/passkeys/challenge": challenges.route,
    "POST /api/v1/account/two-step/passkeys": () => wrongPassword,
  });
  const { client } = start("/account/sign-in");
  await press("Turn on…");
  await userEvent.click(await screen.findByRole("radio", { name: /^Your passkeys/ }));
  await press("Continue");
  const dialog = await screen.findByRole("dialog", { name: "Use your passkeys?" });
  await type("Your password", "not this one");
  await press("Continue", dialog);
  await challenges.answer({ status: 200, body: challenge });
  await settled(client);
  expect(await within(dialog).findByText("That isn't your password.")).toBeTruthy();
  await press("Continue", dialog);
  await challenges.sent();
  expect(within(dialog).queryByText("That isn't your password.")).toBeNull();
  await challenges.answer({ status: 200, body: challenge });
});

test("a passkey used after a wrong code says why it failed, and the code isn't blamed again", async () => {
  authenticator();
  const it = held();
  accountServer(
    { on: true, app_added: "2026-10-02T09:20:00Z", recovery_codes_left: 10 },
    [macBook],
    {
      "POST /api/v1/account/passkeys/challenge": () => ({ status: 200, body: challenge }),
      "POST /api/v1/account/passkeys/options": it.route,
    },
    meWith({ two_step: true, second_step: true, passkeys: true }),
  );
  const { client } = start("/account/sign-in");
  await press("Add a passkey…");
  const dialog = await screen.findByRole("dialog", { name: "Add a passkey?" });
  await type("Your password", "a long password");
  const code = within(dialog).getByLabelText("Code from your app");
  await userEvent.click(code);
  await userEvent.paste("111111");
  await press("Continue", dialog);
  await it.answer(wrongCode);
  await settled(client);
  expect(focused()).toBe(code);
  expect(code.getAttribute("aria-invalid")).toBe("true");
  await press("Use a passkey instead", dialog);
  await it.answer(broken);
  await settled(client);
  expect(within(dialog).getByText("Something went wrong.")).toBeTruthy();
  expect(code.getAttribute("aria-invalid")).toBeNull();
});
