import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { at, serve, start, type Handler } from "../testing";
import { forgetDoorShown } from "./Door";
import { formatInvitation } from "./InvitePage";

beforeEach(() => {
  forgetDoorShown();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const CODE = "ABCD-EFGH-JKLM-NPQR";
const made = { account: { id: "a2", name: "robin", password_change_needed: false }, profile: { id: "p-robin", name: "robin", role: "member", main: true } };

/** A server signed out, whose invitation `CODE` answers `preview`, and accepting it `accept`. */
function invitations(preview: () => ReturnType<Handler>, accept: () => ReturnType<Handler> = () => ({ status: 200, body: made })) {
  let signedIn = false;
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (signedIn ? { status: 200, body: made } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Simon's server" } }),
    [`GET /api/v1/auth/invitations/${CODE}`]: preview,
    "POST /api/v1/auth/invitations/accept": () => {
      const answer = accept();
      if (answer.status === 200) signedIn = true;
      return answer;
    },
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
}

const waiting = () => ({ status: 200, body: { expires: "2026-12-01T12:00:00Z", made_by: "Simon", server: "Simon's server" } });

test("an invitation's link says who invited them and until when, and makes the account they choose", async () => {
  const sent = invitations(waiting);
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { level: 1, name: "You've been invited to Simon's server" })).toBeTruthy();
  expect(screen.getByText("Simon invited you. Choose a sign-in name and password. This invitation works once, until December 1.")).toBeTruthy();

  // What's missing or too short is said beside its field, and nothing is sent.
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText("Choose a sign-in name.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Sign-in name")));
  await user.type(screen.getByLabelText("Sign-in name"), "robin");
  await user.type(screen.getByLabelText("Password"), "short");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText("Use at least 8 characters.")).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/auth/invitations/accept")).toBe(false);

  await user.type(screen.getByLabelText("Password"), " and longer");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(sent.find((s) => s.route === "POST /api/v1/auth/invitations/accept")?.body).toEqual({ code: CODE, name: "robin", password: "short and longer" });
});

test("a password the server turns down is said beside its field, and crossed in the rules", async () => {
  invitations(waiting, () => ({
    status: 422,
    body: { code: "invalid", message: "That's a common password.", details: { fields: { password: "That's a common password, so it's easy to guess. Choose another." } } },
  }));
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  await user.type(await screen.findByLabelText("Sign-in name"), "robin");
  await user.type(screen.getByLabelText("Password"), "password1");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findAllByText("That's a common password, so it's easy to guess. Choose another.")).not.toHaveLength(0);
  expect(screen.getByLabelText("Password").getAttribute("aria-invalid")).toBe("true");
  expect(at.current).toBe(`/invite/${CODE}`);
});

test("a used, expired or withdrawn invitation says so, and offers sign-in", async () => {
  const gone = (reason?: string) => () => ({ status: 409, body: { code: "invitation_gone", message: "This invitation can't be used.", ...(reason ? { details: { reason } } : {}) } });
  for (const [reason, title] of [
    ["used", "This invitation has been used"],
    ["expired", "This invitation has expired"],
    ["withdrawn", "This invitation was withdrawn"],
    [undefined, "This invitation can't be used anymore"],
  ] as const) {
    invitations(gone(reason));
    start(`/invite/${CODE}`);
    expect(await screen.findByRole("heading", { level: 1, name: title })).toBeTruthy();
    expect(screen.getByText(/Ask whoever sent it for a new one\./)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Go to sign in" }).getAttribute("href")).toBe("/sign-in");
    expect(screen.queryByLabelText("Password")).toBeNull();
    cleanup();
  }
});

test("an invitation used up while its form was open says so on accepting", async () => {
  invitations(waiting, () => ({ status: 409, body: { code: "invitation_gone", message: "This invitation can't be used.", details: { reason: "used" } } }));
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  await user.type(await screen.findByLabelText("Sign-in name"), "robin");
  await user.type(screen.getByLabelText("Password"), "a good long password");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByRole("heading", { level: 1, name: "This invitation has been used" })).toBeTruthy();
});

test("a wrong code says so, and is asked for once only", async () => {
  const sent = invitations(() => ({ status: 404, body: { code: "not_found", message: "There's nothing here." } }));
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { level: 1, name: "That invitation code isn't right" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Join with an invitation" }).getAttribute("href")).toBe("/invite");
  // Each look counts against the address's tries.
  expect(sent.filter((s) => s.route.startsWith("GET /api/v1/auth/invitations/"))).toHaveLength(1);
});

test("too many wrong codes says how long to wait", async () => {
  invitations(() => ({ status: 429, headers: { "Retry-After": "600" }, body: { code: "too_many_requests", message: "Too many tries." } }));
  start(`/invite/${CODE}`);
  expect(await screen.findByText("Too many wrong codes.")).toBeTruthy();
  expect(screen.getByText("Try again in 10 minutes.")).toBeTruthy();
});

test("the code can be typed from sign-in: formatted as the link carries it", async () => {
  invitations(waiting);
  const user = userEvent.setup();
  start("/sign-in");
  await user.click(await screen.findByRole("link", { name: "Enter its code" }));
  expect(at.current).toBe("/invite");
  const field = await screen.findByLabelText("Invitation code");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Enter all 16 letters and digits of the code.")).toBeTruthy();
  await user.type(field, "abcd efgh-jklmnpqr");
  expect((field as HTMLInputElement).value).toBe(CODE);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 1, name: "You've been invited to Simon's server" })).toBeTruthy();
  expect(at.current).toBe(`/invite/${CODE}`);
});

test("a pasted link gives its code", () => {
  expect(formatInvitation(`https://bosh.example/invite/${CODE.toLowerCase()}`)).toBe(CODE);
  expect(formatInvitation("abcd")).toBe("ABCD");
  expect(formatInvitation("abcdefghjklmnpqrstu")).toBe(CODE);
});
