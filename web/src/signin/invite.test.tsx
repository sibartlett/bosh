import { act, cleanup, screen, waitFor } from "@testing-library/react";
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
const made = {
  account: { id: "a2", name: "robin", password_change_needed: false },
  profile: { id: "p-robin", name: "robin", role: "member", main: true },
};

/** A server signed out, whose invitation `CODE` answers `preview`, and accepting it `accept`. */
function invitations(
  preview: () => ReturnType<Handler>,
  accept: () => ReturnType<Handler> = () => ({ status: 200, body: made }),
  options?: Handler,
) {
  let signedIn = false;
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      signedIn
        ? { status: 200, body: made }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Simon's server" } }),
    [`GET /api/v1/auth/invitations/${CODE}`]: preview,
    "POST /api/v1/auth/invitations/prefill": () => ({ status: 200, body: "river@example.com" }),
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "GET /api/v1/auth/sign-in-options":
      options ??
      (() => ({
        status: 200,
        body: { password: true, owner_password: false, home: false },
      })),

    "POST /api/v1/auth/invitations/accept": () => {
      const answer = accept();
      if (answer.status === 200) signedIn = true;
      return answer;
    },
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
}

const waiting = () => ({
  status: 200,
  body: { expires: "2026-12-01T12:00:00Z", made_by: "Simon", server: "Simon's server" },
});

test("when sign-in options fail, the invitation offers a retry and a way back", async () => {
  let failed = true;
  invitations(waiting, undefined, () =>
    failed
      ? { status: 503, body: { code: "unavailable", message: "Unavailable" } }
      : { status: 200, body: { password: true, owner_password: false, home: false } },
  );
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { name: "You've been invited" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Back to sign in" }).getAttribute("href")).toBe("/sign-in");
  failed = false;
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("heading", { name: "You've been invited to Simon's server" })).toBeTruthy();
});

test("an invitation's link says who invited them and until when, and makes the account they choose", async () => {
  const sent = invitations(waiting);
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { level: 1, name: "You've been invited to Simon's server" })).toBeTruthy();
  expect(
    screen.getByText(
      "Simon invited you. Choose a sign-in name and password. This invitation works once, until December 1.",
    ),
  ).toBeTruthy();

  // What's missing or too short is said beside its field, and nothing is sent.
  await user.click(await screen.findByRole("button", { name: "Create account" }));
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
  expect(sent.find((s) => s.route === "POST /api/v1/auth/invitations/accept")?.body).toEqual({
    code: CODE,
    name: "robin",
    password: "short and longer",
  });
});

test("a password the server turns down is said beside its field, and crossed in the rules", async () => {
  invitations(waiting, () => ({
    status: 422,
    body: {
      code: "invalid",
      message: "That's a common password.",
      details: { fields: { password: "That's a common password, so it's easy to guess. Choose another." } },
    },
  }));
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  await user.type(await screen.findByLabelText("Sign-in name"), "robin");
  await user.type(screen.getByLabelText("Password"), "password1");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(
    await screen.findAllByText("That's a common password, so it's easy to guess. Choose another."),
  ).not.toHaveLength(0);
  expect(screen.getByLabelText("Password").getAttribute("aria-invalid")).toBe("true");
  expect(at.current).toBe(`/invite/${CODE}`);
});

test("a refused field takes focus with its reason, whenever a frame comes", async () => {
  const taken = "Someone here already has that name.";
  invitations(waiting, () => ({
    status: 422,
    body: { code: "invalid", message: taken, details: { fields: { name: taken } } },
  }));
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  const name = await screen.findByLabelText("Sign-in name");
  const password = screen.getByLabelText("Password");
  await user.type(name, "robin");
  // A frame can come before the reason is on the page: focus doesn't count on one.
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => (frame(0), 0));
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(screen.getByText("Choose a password.")).toBeTruthy();
  expect(document.activeElement).toBe(password);
  await user.type(password, "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText(taken)).toBeTruthy();
  expect(document.activeElement).toBe(name);
});

test("an incompatible invitation asks for a replacement without calling it expired", async () => {
  invitations(() => ({
    status: 409,
    body: { code: "conflict", message: "Unreadable", details: { reason: "invitation_unreadable" } },
  }));
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { name: /different version of Bosh/ })).toBeTruthy();
  expect(screen.getByText("Ask whoever sent it for a new one.")).toBeTruthy();
  expect(screen.queryByText(/expired/)).toBeNull();
});

test("a used, expired or withdrawn invitation says so, and offers sign-in", async () => {
  // One that doesn't say which.
  invitations(() => ({
    status: 409,
    body: { code: "conflict", message: "This invitation can't be used.", details: { reason: "invitation_gone" } },
  }));
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { level: 1, name: "This invitation can't be used anymore" })).toBeTruthy();
  expect(screen.getByText(/used, withdrawn or it has expired.*Ask whoever sent it for a new one\./)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to sign in" }).getAttribute("href")).toBe("/sign-in");
  expect(screen.queryByLabelText("Password")).toBeNull();
});

test.each([
  [
    "used",
    "This invitation has been used",
    "Each invitation makes one account. If that was you, sign in with the name and password you chose. Ask whoever sent it for a new one.",
  ],
  [
    "expired",
    "This invitation has expired",
    "Invitations work for a while, then stop. Ask whoever sent it for a new one.",
  ],
  ["withdrawn", "This invitation was withdrawn", "Ask whoever sent it for a new one."],
])("an invitation the server says was %s says which", async (gone, title, body) => {
  invitations(() => ({
    status: 409,
    body: { code: "conflict", message: "This invitation can't be used.", details: { reason: "invitation_gone", gone } },
  }));
  start(`/invite/${CODE}`);
  expect(await screen.findByRole("heading", { level: 1, name: title })).toBeTruthy();
  expect(screen.getByText(body)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to sign in" }).getAttribute("href")).toBe("/sign-in");
});

test("an invitation used up while its form was open says so on accepting", async () => {
  invitations(waiting, () => ({
    status: 409,
    body: { code: "conflict", message: "This invitation can't be used.", details: { reason: "invitation_gone" } },
  }));
  const user = userEvent.setup();
  start(`/invite/${CODE}`);
  await user.type(await screen.findByLabelText("Sign-in name"), "robin");
  await user.type(screen.getByLabelText("Password"), "a good long password");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByRole("heading", { level: 1, name: "This invitation can't be used anymore" })).toBeTruthy();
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
  invitations(() => ({
    status: 429,
    headers: { "Retry-After": "600" },
    body: { code: "too_many_requests", message: "Too many tries." },
  }));
  start(`/invite/${CODE}`);
  expect(await screen.findByText("Too many wrong codes.")).toBeTruthy();
  expect(screen.getByText("Try again in 10 minutes.")).toBeTruthy();
});

test("once the wait after too many wrong codes is over, the invitation is looked up again", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let tooMany = true;
  invitations(() =>
    tooMany
      ? {
          status: 429,
          headers: { "Retry-After": "600" },
          body: { code: "too_many_requests", message: "Too many tries." },
        }
      : waiting(),
  );
  start(`/invite/${CODE}`);
  expect(await screen.findByText("Too many wrong codes.")).toBeTruthy();
  tooMany = false;
  await act(() => vi.advanceTimersByTimeAsync(600_000));
  expect(await screen.findByRole("heading", { level: 1, name: "You've been invited to Simon's server" })).toBeTruthy();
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

test.each(["", "another@example.com"])(
  "the emailed invitation submits only the address left in the field (%s)",
  async (email) => {
    const sent = invitations(waiting);
    const user = userEvent.setup();
    start(`/invite/${CODE}#email=reference`);
    const field = await screen.findByDisplayValue("river@example.com");
    await user.clear(field);
    if (email) await user.type(field, email);
    await user.type(screen.getByLabelText("Sign-in name"), "robin");
    await user.type(screen.getByLabelText("Password"), "long enough password");
    await user.click(screen.getByRole("button", { name: "Create account" }));
    await waitFor(() => expect(at.current).toBe("/"));
    expect(sent.find((s) => s.route === "POST /api/v1/auth/invitations/prefill")?.body).toEqual({
      code: CODE,
      token: "reference",
    });
    expect(sent.find((s) => s.route === "POST /api/v1/auth/invitations/accept")?.body).toEqual({
      code: CODE,
      name: "robin",
      password: "long enough password",
      email: email || undefined,
    });
  },
);

test("opening the email over a copied link in the same tab supplies the reference", async () => {
  const sent = invitations(waiting);
  start(`/invite/${CODE}`);
  const field = await screen.findByLabelText("Email address (optional)");
  expect((field as HTMLInputElement).value).toBe("");
  expect(sent.some((s) => s.route === "POST /api/v1/auth/invitations/prefill")).toBe(false);
  await act(async () => at.navigate(`/invite/${CODE}#email=reference`));
  expect(await screen.findByDisplayValue("river@example.com")).toBe(field);
});
