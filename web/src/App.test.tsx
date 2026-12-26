import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { me, serve, start } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await import("./setup/SetupPage");

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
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
    "GET /api/v1/me": () =>
      signedIn ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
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

test("an administrator adds a library from a folder on the server", async () => {
  const libraries: { id: string; name: string; kind: string }[] = [];
  const folders: Record<string, unknown> = {
    "": { path: null, parent: null, more: false, items: [{ name: "volume1", path: "/volume1" }] },
    "/volume1": { path: "/volume1", parent: "/", more: false, items: [{ name: "Movies", path: "/volume1/Movies" }] },
    "/volume1/Movies": { path: "/volume1/Movies", parent: "/volume1", more: false, items: [] },
  };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/folders": (_, url) => ({ status: 200, body: folders[url.searchParams.get("path") ?? ""] }),
    "POST /api/v1/libraries": (body) => {
      const { name, kind } = body as { name: string; kind: string };
      if (name.trim() === "") {
        return {
          status: 422,
          body: { code: "invalid", message: "Check the name.", details: { fields: { name: "It's empty." } } },
        };
      }
      libraries.push({ id: "l1", name, kind });
      return { status: 201, body: { id: "l1", name, kind, language: "en", country: "US", locations: [] } };
    },
  });
  const user = userEvent.setup();
  start();

  await user.click(await screen.findByRole("button", { name: "Add a library" }));
  await user.click(await screen.findByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "volume1" }));
  await user.click(await screen.findByRole("button", { name: "Movies" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  expect(screen.getByText("/volume1/Movies")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Change…" }).getAttribute("aria-expanded")).toBe("false");
  await user.selectOptions(screen.getByLabelText("Kind"), "movies");
  // A blank name can't be sent by the form, so the server's check is shown
  // by sending spaces.
  await user.type(screen.getByLabelText("Name"), " ");
  await user.click(screen.getByRole("button", { name: "Add" }));
  expect(await screen.findByText("It's empty.")).toBeTruthy();

  await user.clear(screen.getByLabelText("Name"));
  await user.type(screen.getByLabelText("Name"), "Movies");
  await user.click(screen.getByRole("button", { name: "Add" }));
  // It joins the sidebar, and Home waits for its works.
  expect(await screen.findByRole("link", { name: "Movies" })).toBeTruthy();
  expect(await screen.findByRole("heading", { name: "Nothing here yet" })).toBeTruthy();
  const post = sent.filter((s) => s.route === "POST /api/v1/libraries").at(-1);
  expect(post?.body).toEqual({ name: "Movies", kind: "movies", locations: [{ root: "/volume1/Movies" }] });
});

test("members don't see Add a library", async () => {
  const member = { ...me, profile: { ...me.profile, role: "member" } };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: member }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start();
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(screen.getByText(/Ask them to add one/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Add a library" })).toBeNull();
});

test("a member is told who runs the server by name, where the server says", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({
      status: 200,
      body: { ...me, profile: { ...me.profile, role: "member" }, server: { owner: "Simon" } },
    }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start();
  expect(await screen.findByText("Libraries come from Simon, who runs this server. Ask them to add one.")).toBeTruthy();
});
