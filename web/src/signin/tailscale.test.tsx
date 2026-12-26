import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { at, me, serve, start, type Handler } from "../testing";
import { forgetDoorShown } from "./Door";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await import("./InvitePage");

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PROFILE = "p0000000-0000-4000-8000-000000000001";
const signedOutMe: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
const off: ReturnType<Handler> = {
  status: 404,
  body: {
    code: "not_found",
    message: "Signing in with Tailscale is turned off here.",
    details: { reason: "tailscale_off" },
  },
};

/** A set-up server, signed out, where Tailscale says `device` of this browser's, and answers a sign-in with `answer`. */
function tailnetServer(
  device: ReturnType<Handler>,
  answer: () => ReturnType<Handler> = () => ({ status: 200, body: me }),
  more: Record<string, Handler> = {},
) {
  let signedIn = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (signedIn ? { status: 200, body: me } : signedOutMe),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
    "POST /api/v1/auth/tailscale/device": () => device,
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "GET /api/v1/auth/sign-in-options": () => ({
      status: 200,
      body: { password: true, owner_password: false, home: false },
    }),

    "POST /api/v1/auth/tailscale/sign-in": () => {
      const a = answer();
      signedIn = a.status === 200;
      return a;
    },
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    ...more,
  });
  return sent;
}

const refusal = (reason: string, message: string, details: Record<string, unknown> = {}): ReturnType<Handler> => ({
  status: 409,
  body: { code: "conflict", message, details: { reason, ...details } },
});

test("a device whose Tailscale user is linked starts on Continue as, and signs in with one click", async () => {
  const sent = tailnetServer({
    status: 200,
    body: { state: "linked", login: "sam@example.com", account: { profile: PROFILE, name: "Sam" } },
  });
  start("/sign-in");
  const button = await screen.findByRole("button", { name: /Continue as Sam/ });
  expect(button.textContent).toContain("Tailscale: sam@example.com");
  await waitFor(() => expect(document.activeElement).toBe(button));
  // The name and password are still there, under "or".
  expect(screen.getByText("or")).toBeTruthy();
  expect(screen.getByLabelText("Sign-in name")).toBeTruthy();
  await userEvent.click(button);
  await waitFor(() => expect(at.current).toBe("/"));
  expect(sent.filter((s) => s.route === "POST /api/v1/auth/tailscale/sign-in")).toHaveLength(1);
});

test("another device on the tailnet is offered Tailscale, and told why once it says no", async () => {
  tailnetServer({ status: 200, body: { state: "unlinked", login: "sam@example.com" } }, () =>
    refusal(
      "tailscale_not_linked",
      "This device is signed in to Tailscale as sam@example.com, which isn't linked to an account here.",
      { login: "sam@example.com" },
    ),
  );
  start("/sign-in");
  expect(screen.queryByRole("button", { name: /Continue as/ })).toBeNull();
  await userEvent.click(await screen.findByRole("button", { name: "Sign in with Tailscale" }));
  const alert = await screen.findByText(/which isn't linked to an account here/);
  expect(alert.closest("[role=alert]")?.textContent).toContain("Sign in below, then link it in Account → Sign-in.");
  // Once it has said no, it isn't offered again on this page.
  expect(screen.queryByRole("button", { name: "Sign in with Tailscale" })).toBeNull();
  expect(screen.getByLabelText("Sign-in name")).toBeTruthy();
});

test("a tagged device is told to sign in another way", async () => {
  tailnetServer({ status: 200, body: { state: "tagged" } }, () =>
    refusal("tailscale_tagged", "This device is tagged in Tailscale, so it isn't anyone's to sign in as."),
  );
  start("/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Sign in with Tailscale" }));
  expect((await screen.findByText(/tagged in Tailscale/)).closest("[role=alert]")?.textContent).toContain(
    "Sign in another way.",
  );
});

test("off the tailnet, or with Tailscale off, the page is as it was", async () => {
  tailnetServer({ status: 200, body: { state: "away" } });
  start("/sign-in");
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Tailscale/ })).toBeNull();
  expect(screen.queryByText("or")).toBeNull();
  cleanup();
  forgetDoorShown();
  tailnetServer(off);
  start("/sign-in");
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Tailscale/ })).toBeNull();
});

const CODE = "ABCD-EFGH-JKLM-NPQR";

const invitation = (more: Record<string, unknown> = {}): Record<string, Handler> => ({
  [`GET /api/v1/auth/invitations/${CODE}`]: () => ({
    status: 200,
    body: { made_by: "Simon", expires: "2026-12-01T00:00:00Z", server: "Sam's server", ...more },
  }),
  "POST /api/v1/auth/invitations/prefill": () => ({ status: 200, body: "river@example.com" }),
  "POST /api/v1/auth/invitations/accept": () => ({ status: 200, body: me }),
});

test("joining with Tailscale says who the device is, still chooses a password, and links it", async () => {
  const sent = tailnetServer(
    { status: 200, body: { state: "unlinked", login: "sam@example.com" } },
    undefined,
    invitation(),
  );
  start(`/invite/${CODE}#email=reference`);
  await screen.findByRole("heading", { name: "You've been invited to Sam's server" });
  // Who the device is, offered first; the lede doesn't ask for a password then.
  expect(await screen.findByText(/Simon invited you\. This invitation works once/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Join as sam@example.com with Tailscale" }));
  expect(await screen.findByText(/Tailscale says this device is/)).toBeTruthy();
  expect(await screen.findByDisplayValue("river@example.com")).toBeTruthy();
  expect(screen.getByText("sam@example.com").tagName).toBe("STRONG");
  await userEvent.type(screen.getByLabelText("Sign-in name"), "sam");
  await userEvent.type(screen.getByLabelText("Password"), "a long enough one");
  await userEvent.click(screen.getByRole("button", { name: "Create account" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(sent.find((s) => s.route === "POST /api/v1/auth/invitations/accept")?.body).toEqual({
    code: CODE,
    name: "sam",
    password: "a long enough one",
    tailscale: true,
    email: "river@example.com",
  });
});

test("Back from joining with Tailscale is the plain invitation, which doesn't link", async () => {
  tailnetServer({ status: 200, body: { state: "unlinked", login: "sam@example.com" } }, undefined, invitation());
  start(`/invite/${CODE}`);
  await userEvent.click(await screen.findByRole("button", { name: "Join as sam@example.com with Tailscale" }));
  await userEvent.click(await screen.findByRole("button", { name: "Back" }));
  expect(await screen.findByRole("button", { name: "Join as sam@example.com with Tailscale" })).toBeTruthy();
  expect(screen.queryByText(/Tailscale says this device is/)).toBeNull();
});
