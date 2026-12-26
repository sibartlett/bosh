// What the tests of passkeys share: the browser's own window, which a test
// can hold open and answer at the exact point, and servers to sign in to
// and to be signed in at.
import { act, waitFor } from "@testing-library/react";
import { expect, vi } from "vitest";
import { serve, type Handler, type Route } from "../testing";

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";
export const HERE = { address: "http://localhost:3000", name: "localhost", here: true };
export const ELSEWHERE = { address: "https://bosh.example.com", name: "bosh.example.com", here: false };

const bytes = (text: string) => new TextEncoder().encode(text).buffer;
const signedOut: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
export const meWith = (more: Record<string, unknown> = {}) => ({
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
/** Signed in with two-step on, an app and a passkey; and what two-step says then. */
export const both = meWith({ two_step: true, second_step: true, passkeys: true });
export const app = { on: true, app_added: "2026-10-02T09:20:00Z", recovery_codes_left: 10 };
const options = (passkeys: unknown) => ({
  status: 200,
  body: { password: true, owner_password: false, home: true, passkeys },
});

/**
 * The browser's passkeys, stood in for: making one answers `made`'s
 * credential, using one `used`'s, or what `refuse` throws.
 */
export function authenticator(refuse?: () => Error | null) {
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
export const usedAnswer = {
  id: "k1",
  rawId: "azE",
  type: "public-key",
  response: { authenticatorData: "ZGF0YQ", clientDataJSON: "e30", signature: "c2lnbmVk", userHandle: "c2ltb24" },
};
export const challenge = { publicKey: { challenge: "AAAA", rpId: "localhost", allowCredentials: [] } };

/** Signed out, at the sign-in page, with `more`; signed in once a sign-in answers. */
export function signInServer(more: Record<string, Route> = {}, passkeys: unknown = HERE) {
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

export const sentTo = (sent: { route: string; body: unknown }[], route: string) =>
  sent.filter((s) => s.route === route);

/** Signed in at Account → Sign-in, with `two` for two-step, `keys` the account's passkeys, and `more`. */
export function accountServer(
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
export const makingOptions = () => ({
  status: 200,
  body: { publicKey: { challenge: "AAAA", user: { id: "c2ltb24", name: "simon" } } },
});

export const macBook = {
  id: "pk1",
  // The one `heldWindow` makes.
  credential: "k1",
  name: "MacBook",
  added: "2026-10-02T09:20:00Z",
  last_used: null,
  made_at: "localhost",
  works: true,
  here: false,
};

/**
 * The browser's window held open, as `authenticator`'s: `answer` uses or
 * makes the passkey, `close` uses none. Told to stop it closes, unless it's
 * `deaf`: then what was just made or used is answered all the same.
 */
export function heldWindow({ deaf = false } = {}) {
  const browser = authenticator();
  const forgotten = vi.fn(async (_: { rpId: string; credentialId: string }) => undefined);
  Object.assign(window.PublicKeyCredential, { signalUnknownCredential: forgotten });
  const windows: { signal?: AbortSignal; settle: (by?: Error) => void }[] = [];
  for (const [ask, give] of [
    [browser.get, browser.get.getMockImplementation()!],
    [browser.create, browser.create.getMockImplementation()!],
  ] as const)
    ask.mockImplementation(
      ((asked: CredentialRequestOptions) =>
        new Promise((resolve, refuse) => {
          windows.push({ signal: asked.signal, settle: (by) => (by ? refuse(by) : resolve(give())) });
          if (!deaf) asked.signal?.addEventListener("abort", () => refuse(new DOMException("", "AbortError")));
        })) as never,
    );
  /** Waits until one is open, the `nth` this test has. */
  const opened = (nth = 1) => waitFor(() => expect(windows).toHaveLength(nth));
  return {
    windows,
    opened,
    /** Which passkeys the browser was told to forget. */
    forgotten,
    stopped: () => windows.at(-1)!.signal?.aborted === true,
    answer: () => act(async () => windows.at(-1)!.settle()),
    close: () => act(async () => windows.at(-1)!.settle(new DOMException("closed", "NotAllowedError"))),
  };
}
