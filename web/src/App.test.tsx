import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryRouter, useLocation } from "react-router";
import { App } from "./App";

type Handler = (body: unknown) => { status: number; body?: unknown; headers?: Record<string, string> };

/** A server answering `routes` ("METHOD /path"), and what it was sent. */
function serve(routes: Record<string, Handler>) {
  const sent: { route: string; body: unknown; headers: Headers }[] = [];
  vi.stubGlobal("fetch", async (request: Request) => {
    const route = `${request.method} ${new URL(request.url).pathname}`;
    const text = await request.text();
    const body = text ? JSON.parse(text) : undefined;
    sent.push({ route, body, headers: request.headers });
    const answer = routes[route]?.(body) ?? { status: 404, body: { code: "not_found", message: "There's nothing here." } };
    return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), {
      status: answer.status,
      headers: { "Content-Type": "application/json", ...answer.headers },
    });
  });
  return sent;
}

/** Where the client is, as its address bar would show it. */
const at = { current: "" };

function Where() {
  const location = useLocation();
  at.current = location.pathname + location.search;
  return null;
}

function start(path = "/") {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[path]}>
        <App />
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const me = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "owner" } };

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test("a new server is set up with the code, then shows its libraries", async () => {
  let setUp = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: !setUp } }),
    "POST /api/v1/auth/setup": (body) => {
      const { code } = body as { code: string };
      if (code !== "ABCD-EFGH-JKLM") return { status: 403, body: { code: "forbidden", message: "The setup code is wrong." } };
      setUp = true;
      return { status: 200, body: me };
    },
    "GET /api/v1/me": () => (setUp ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
  });
  const user = userEvent.setup();
  start();

  await user.type(await screen.findByLabelText("Setup code"), "WRONG-CODE");
  await user.click(screen.getByRole("button", { name: "Next" }));
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "The setup code is wrong.");

  await user.clear(screen.getByLabelText("Setup code"));
  await user.type(screen.getByLabelText("Setup code"), "ABCD-EFGH-JKLM");
  await user.click(screen.getByRole("button", { name: "Next" }));
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));

  expect(await screen.findByText("No libraries yet.")).toBeTruthy();
  expect(screen.getByText(/Signed in as Sam/)).toBeTruthy();
  const post = sent.find((s) => s.route === "POST /api/v1/auth/setup" && (s.body as { code: string }).code === "ABCD-EFGH-JKLM");
  expect(post?.headers.get("X-Requested-With")).toBe("web");
});

test("signing in says what went wrong, and when to try again", async () => {
  let answer: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "The sign-in name or password is wrong." } };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "POST /api/v1/auth/sign-in": () => answer,
  });
  const user = userEvent.setup();
  start();

  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "wrong password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "The sign-in name or password is wrong.");

  answer = {
    status: 429,
    body: { code: "too_many_requests", message: "Too many attempts. Wait a while, then try again." },
    headers: { "Retry-After": "600" },
  };
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByText(/Try again in 10 minutes\./)).toBeTruthy();
});

test("a server that can't be reached says so", async () => {
  vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
  start();
  expect((await screen.findByRole("alert")).textContent).toMatch(/Can't reach the server/);
});

test("a session that ends goes back to signing in", async () => {
  let signedIn = true;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (signedIn ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "GET /api/v1/libraries": () => {
      signedIn = false;
      return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
    },
  });
  start();
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
});

test("signing in waits for setup on a new server", async () => {
  serve({ "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: true } }) });
  start("/sign-in");
  expect(await screen.findByLabelText("Setup code")).toBeTruthy();
});

test("the link in the server's log fills in the setup code", async () => {
  let sentCode = "";
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: true } }),
    "POST /api/v1/auth/setup": (body) => {
      sentCode = (body as { code: string }).code;
      return { status: 200, body: me };
    },
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
  });
  const user = userEvent.setup();
  start("/setup?code=ABCD-EFGH-JKLM");

  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  expect(at.current).toBe("/setup");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));
  expect(await screen.findByText("No libraries yet.")).toBeTruthy();
  expect(sentCode).toBe("ABCD-EFGH-JKLM");
});
