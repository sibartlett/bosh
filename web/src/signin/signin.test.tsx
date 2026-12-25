import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { at, me, serve, start, type Handler } from "../testing";
import { forgetDoorShown } from "./Door";

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const signedOutMe: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "Sign in first." } };

/** A set-up server, signed out, named `name`, answering a sign-in with `answer`. */
function signInServer(answer: () => ReturnType<Handler>, name: string | null = "Sam's server") {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => signedOutMe,
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name } }),
    "POST /api/v1/auth/sign-in": answer,
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
}

async function typeAndSend(name = "Sam", password = "wrong password") {
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Sign-in name"), name);
  await user.type(screen.getByLabelText("Password"), password);
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  return user;
}

test("the sign-in page names the server, says how long it stays signed in, and who resets a password", async () => {
  signInServer(() => ({ status: 200, body: me }));
  start("/sign-in");
  expect(await screen.findByRole("heading", { name: "Sign in to Sam's server" })).toBeTruthy();
  expect(screen.getByText(/30 days after you last use it/)).toBeTruthy();
  expect(screen.getByText(/Ask an administrator to reset it\./)).toBeTruthy();
  expect(screen.queryByText(/server's owner/)).toBeNull();
  expect(screen.getByLabelText("Sign-in name").getAttribute("autocomplete")).toBe("username");
  expect(screen.getByLabelText("Password").getAttribute("autocomplete")).toBe("current-password");
});

test("until setup names it, the heading is just Sign in", async () => {
  signInServer(() => ({ status: 200, body: me }), null);
  start("/sign-in");
  expect(await screen.findByRole("heading", { name: "Sign in" })).toBeTruthy();
});

test("signing in goes home, the button saying so while it works", async () => {
  let answer: (value: ReturnType<Handler>) => void = () => {};
  const waiting = new Promise<ReturnType<Handler>>((resolve) => (answer = resolve));
  // The server's answer waits until the test gives it.
  let signedIn = false;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (signedIn ? { status: 200, body: me } : signedOutMe),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) =>
    new URL(request.url).pathname === "/api/v1/auth/sign-in"
      ? waiting.then(
          (a) =>
            new Response(JSON.stringify(a.body), { status: a.status, headers: { "Content-Type": "application/json" } }),
        )
      : served(request),
  );
  start("/sign-in");
  await typeAndSend("Sam", "correct horse");
  expect(await screen.findByRole("button", { name: "Signing in…" })).toBeTruthy();
  expect(screen.getByLabelText("Password").hasAttribute("readonly")).toBe(true);
  signedIn = true;
  answer({ status: 200, body: me });
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(at.current).toBe("/");
});

test("an empty name or password is said beside it, and nothing is sent", async () => {
  const sent = signInServer(() => ({ status: 200, body: me }));
  const user = userEvent.setup();
  start("/sign-in");
  await user.click(await screen.findByRole("button", { name: "Sign in" }));
  expect(screen.getByText("Enter your sign-in name.")).toBeTruthy();
  expect(screen.getByText("Enter your password.")).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByLabelText("Sign-in name"));
  expect(sent.some((s) => s.route === "POST /api/v1/auth/sign-in")).toBe(false);
});

test("a wrong name or password is one message, the password cleared and the name kept", async () => {
  signInServer(() => ({
    status: 401,
    body: { code: "unauthorized", message: "The sign-in name or password is wrong." },
  }));
  start("/sign-in");
  await typeAndSend();
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain("That sign-in name and password don't match."),
  );
  const password = screen.getByLabelText("Password") as HTMLInputElement;
  const name = screen.getByLabelText("Sign-in name") as HTMLInputElement;
  expect(password.value).toBe("");
  expect(name.value).toBe("Sam");
  expect(document.activeElement).toBe(password);
  expect(name.getAttribute("aria-invalid")).toBe("true");
  expect(password.getAttribute("aria-invalid")).toBe("true");
});

test("too many tries says how long to wait, and Sign in waits with it", async () => {
  signInServer(() => ({
    status: 429,
    body: { code: "too_many_requests", message: "Too many attempts. Wait a while, then try again." },
    headers: { "Retry-After": "600" },
  }));
  start("/sign-in");
  await typeAndSend();
  await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Too many tries.Try again in 10 minutes."));
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Sign in" }).getAttribute("aria-disabled")).toBe("true"),
  );
});

test("a busy server says to try again in a moment", async () => {
  signInServer(() => ({
    status: 503,
    body: { code: "unavailable", message: "The server is busy signing people in. Try again in a moment." },
    headers: { "Retry-After": "5" },
  }));
  start("/sign-in");
  await typeAndSend();
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toBe(
      "The server is checking too many passwords right now.Try again in a moment.",
    ),
  );
});

test("a server that can't be reached while signing in says so", async () => {
  signInServer(() => ({ status: 200, body: me }));
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    new URL(request.url).pathname === "/api/v1/auth/sign-in"
      ? Promise.reject(new TypeError("Failed to fetch"))
      : served(request),
  );
  start("/sign-in");
  await typeAndSend();
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toBe("Can't reach the server.Check your connection, then try again."),
  );
});

/** Signed in at Home until the libraries are asked for again, when the session has ended for `reason`. */
function endsSession(reason?: string) {
  let signedIn = true;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      signedIn
        ? { status: 200, body: me }
        : {
            status: 401,
            body: { code: "unauthorized", message: "Sign in first.", details: reason ? { reason } : null },
          },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
    "GET /api/v1/libraries": () => {
      if (signedIn) {
        signedIn = false;
        return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
      }
      return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
    },
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/");
}

test("signed out because the password changed, the sign-in page says so", async () => {
  endsSession("password_changed");
  expect(await screen.findByText("You were signed out because your password was changed.")).toBeTruthy();
  expect(screen.getByText("Sign in again with the new one.")).toBeTruthy();
});

test("signed out by an administrator, the sign-in page says so", async () => {
  endsSession("signed_out_by_admin");
  expect(await screen.findByText("An administrator signed you out of this browser.")).toBeTruthy();
});

test("signed out by a restore while in use, the sign-in page says the server was restored", async () => {
  endsSession("server_restored");
  expect(await screen.findByText("The server was restored from a backup, and everyone was signed out.")).toBeTruthy();
  expect(screen.getByText("Sign in again, with the password you had then.")).toBeTruthy();
});

test("opening the page after a restore ended this browser's session says the server was restored", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({
      status: 401,
      body: { code: "unauthorized", message: "Sign in first.", details: { reason: "server_restored" } },
    }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
  });
  start("/");
  expect(await screen.findByText("The server was restored from a backup, and everyone was signed out.")).toBeTruthy();
});

test("opening the page after two-step sign-in came to be required says why it signed out", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({
      status: 401,
      body: { code: "unauthorized", message: "Sign in first.", details: { reason: "two_step_required" } },
    }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
  });
  start("/");
  expect(await screen.findByText("This server now requires two-step sign-in, so you were signed out.")).toBeTruthy();
});

test("a session that ended for no reason given says it ended", async () => {
  endsSession();
  expect(await screen.findByText("You were signed out of this browser.")).toBeTruthy();
});

test("arriving signed out says nothing about being signed out", async () => {
  signInServer(() => ({ status: 200, body: me }));
  start("/");
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
  expect(screen.queryByText(/You were signed out/)).toBeNull();
});

test("once the wait after too many tries is over, what said to wait goes", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  signInServer(() => ({
    status: 429,
    body: { code: "too_many_requests", message: "Too many attempts." },
    headers: { "Retry-After": "60" },
  }));
  start("/sign-in");
  await typeAndSend();
  expect(await screen.findByText("Too many tries.")).toBeTruthy();
  await vi.advanceTimersByTimeAsync(61_000);
  await waitFor(() => expect(screen.queryByText("Too many tries.")).toBeNull());
  expect(screen.getByRole("button", { name: "Sign in" }).hasAttribute("aria-disabled")).toBe(false);
});

test("why the session ended isn't said again once signing in has been tried", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let signedIn = true;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      signedIn
        ? { status: 200, body: me }
        : {
            status: 401,
            body: { code: "unauthorized", message: "Sign in first.", details: { reason: "signed_out_by_admin" } },
          },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/libraries": () => {
      signedIn = false;
      return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
    },
    "POST /api/v1/auth/sign-in": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many attempts." },
      headers: { "Retry-After": "60" },
    }),
  });
  start("/");
  expect(await screen.findByText("An administrator signed you out of this browser.")).toBeTruthy();
  await typeAndSend();
  expect(await screen.findByText("Too many tries.")).toBeTruthy();
  await vi.advanceTimersByTimeAsync(61_000);
  await waitFor(() => expect(screen.queryByText("Too many tries.")).toBeNull());
  expect(screen.queryByText("An administrator signed you out of this browser.")).toBeNull();
});

test("why the session ended stays said when an empty form is sent", async () => {
  endsSession("signed_out_by_admin");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Sign in" }));
  expect(screen.getByText("Enter your sign-in name.")).toBeTruthy();
  expect(screen.getByText("An administrator signed you out of this browser.")).toBeTruthy();
});

test("a remote can move to the form while Tailscale has yet to answer, but isn't started there", async () => {
  let answer: () => void = () => {};
  signInServer(() => ({ status: 200, body: me }));
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (new URL(request.url).pathname.endsWith("/tailscale/device")) await new Promise<void>((done) => (answer = done));
    return served(request);
  });
  start("/sign-in");
  await screen.findByLabelText("Sign-in name");
  expect(document.querySelector("[data-start-wait]")).toBeTruthy();
  expect(document.querySelector("[data-nav-wait]")).toBeNull();
  answer();
  await waitFor(() => expect(document.querySelector("[data-start-wait]")).toBeNull());
});
