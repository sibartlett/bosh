import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { at, serve, start } from "../testing";
import { forgetDoorShown } from "./Door";

beforeEach(() => {
  forgetDoorShown();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const who = (needed?: boolean) => ({
  account: { id: "a", name: "robin", ...(needed === undefined ? {} : { password_change_needed: needed }) },
  profile: { id: "p", name: "Robin", role: "member", main: true },
});

function server(needed: boolean | undefined) {
  let changed = false;
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who(changed ? false : needed) }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Simon's server" } }),
    "POST /api/v1/account/password": (sentBody) => {
      const body = sentBody as { current: string };
      if (body.current !== "given one")
        return { status: 422, body: { code: "wrong_password", message: "That isn't your current password." } };
      changed = true;
      return { status: 204 };
    },
    "GET /api/v1/account/profiles": () =>
      changed
        ? {
            status: 200,
            body: [
              { id: "p", name: "Robin", role: "member", main: true, current: true, pin_needed: false, picture: null },
            ],
          }
        : { status: 403, body: { code: "password_change_needed", message: "Choose your own password first." } },
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
}

test("a password an administrator set asks for the person's own before anything else", async () => {
  const sent = server(true);
  const user = userEvent.setup();
  start("/");
  expect(await screen.findByRole("heading", { level: 1, name: "Choose your own password" })).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/home")).toBe(false);

  await user.type(screen.getByLabelText("The password you were given"), "wrong one");
  await user.type(screen.getByLabelText("New password"), "given one");
  await user.click(screen.getByRole("button", { name: "Save and continue" }));
  expect(await screen.findByText("That isn't your current password.")).toBeTruthy();

  await user.clear(screen.getByLabelText("The password you were given"));
  await user.type(screen.getByLabelText("The password you were given"), "given one");
  await user.click(screen.getByRole("button", { name: "Save and continue" }));
  expect(await screen.findByText("Choose a different password from the one you were given.")).toBeTruthy();

  await user.clear(screen.getByLabelText("New password"));
  await user.type(screen.getByLabelText("New password"), "only mine now");
  await user.click(screen.getByRole("button", { name: "Save and continue" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(await screen.findByRole("button", { name: /user menu/i })).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/account/password").at(-1)?.body).toEqual({
    current: "given one",
    new: "only mine now",
    sign_out_elsewhere: true,
  });
});

test("a refused field takes focus with its reason, whenever a frame comes", async () => {
  server(true);
  const user = userEvent.setup();
  start("/");
  const given = await screen.findByLabelText("The password you were given");
  const next = screen.getByLabelText("New password");
  await user.type(given, "wrong one");
  // A frame can come before the reason is on the page: focus doesn't count on one.
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => (frame(0), 0));
  await user.click(screen.getByRole("button", { name: "Save and continue" }));
  expect(screen.getByText("Choose a password.")).toBeTruthy();
  expect(document.activeElement).toBe(next);
  await user.type(next, "only mine now");
  await user.click(screen.getByRole("button", { name: "Save and continue" }));
  expect(await screen.findByText("That isn't your current password.")).toBeTruthy();
  expect(document.activeElement).toBe(given);
});

test("a server that doesn't say leaves sign-in as it was", async () => {
  server(undefined);
  start("/");
  expect(await screen.findByRole("button", { name: /user menu/i })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Choose your own password" })).toBeNull();
});
