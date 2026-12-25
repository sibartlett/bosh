// What a form says as it goes on to another page (specs/web.md#administration):
// heard there, once, and nothing new is shown for it.
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { act } from "react";
import { pages } from "../ahead";
import { closeForms, heard, held, mail, ok, openForms, plexServer, press, sd, signedIn, smtp, type } from "./testing";
import { minutes, move, run } from "../movingIn/testing";
import { at, nextFrame, settled, start } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

beforeEach(openForms);
afterEach(closeForms);

test("the mail server replaced is said to be connected, and Back still leads where the person came from", async () => {
  const it = held();
  signedIn({ "PATCH /api/v1/connections/mail": it.route, "GET /api/v1/connections": ok({ items: [smtp] }) });
  const said = heard();
  const { client } = start("/settings/connections/smtp", { state: { notifications: true } });
  await userEvent.click(await screen.findByRole("link", { name: "Replace…" }));
  await type("Username", "user");
  await type("Password", "pass");
  await press("Test and save");
  await it.answer({ status: 200, body: { connection: smtp, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Mail server connected."]));
  await settled(client);
  await nextFrame();
  expect(at.current).toBe("/settings/connections/smtp");
  expect(at.state).toEqual({ notifications: true });
  expect(screen.getAllByText("Mail server connected.")).toHaveLength(1);
  // Not again as the page is gone back to.
  act(() => at.navigate("/settings/users"));
  await screen.findByRole("heading", { level: 1, name: "Users" });
  act(() => at.go(-1));
  await screen.findByRole("button", { name: "Test connection" });
  await settled(client);
  await nextFrame();
  expect(said).toEqual(["Mail server connected."]);
});

test("the mail server added is said to be connected, once", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const said = heard();
  const { client } = start("/settings/connections/smtp");
  await mail();
  await press("Test and save");
  await it.sent();
  items = [smtp];
  await it.answer({ status: 201, body: { connection: smtp, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Mail server connected."]));
  await settled(client);
  await nextFrame();
  expect(said).toHaveLength(1);
  expect(at.state).toBeNull();
});

test("signed in to Schedules Direct is said on its lineups' page", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const said = heard();
  const { client } = start("/settings/live-tv/guides/sd");
  await type("Schedules Direct user name", "sam.b");
  await type("Password", "secret");
  await press("Sign in");
  await it.sent();
  items = [sd];
  await it.answer({ status: 201, body: { connection: sd, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Signed in to Schedules Direct."]));
  await settled(client);
  await nextFrame();
  expect(at.current).toBe("/settings/live-tv/guides/sd/lineups");
  expect(at.state).toBeNull();
  expect(said).toHaveLength(1);
});

test("the mail server disconnected is said on Connections", async () => {
  const it = held();
  let items: unknown[] = [smtp];
  signedIn({
    "DELETE /api/v1/connections/mail": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const said = heard();
  const { client } = start("/settings/connections/smtp");
  await press("Disconnect…");
  await press("Disconnect");
  await it.sent();
  items = [];
  await it.answer({ status: 204 });
  await waitFor(() => expect(said).toEqual(["Mail server disconnected."]));
  await settled(client);
  await nextFrame();
  expect(at.current).toBe("/settings/connections");
  expect(at.state).toBeNull();
  expect(said).toHaveLength(1);
});

describe("a move from Plex is said on its own page", () => {
  const server = { ...plexServer, reachable: true };
  const ended = run({ ended: minutes(40) });
  const plan = { server, found: {}, friends: 0, libraries: [], people: [] };
  describe.each([false, true])("told of by an event before it's answered: %s", (early) => {
    test.each([
      ["started", "plan/check", "Move in now", { state: "none", run: null }, "Moving in has started."],
      ["picked up", "again", "Pick up", { state: "stopped", run: ended }, "Picked up where it stopped."],
      ["caught up", "again", "Move in again", { state: "finished", run: ended }, "Catching up has started."],
    ])("%s", async (_, page, button, before, words) => {
      const it = held();
      let now = move({ ...before, signed_in: true });
      signedIn({
        "GET /api/v1/moving-in/plex/sign-in": ok({ signed_in: true, server }),
        "GET /api/v1/moving-in/plex/plan": ok({ ready: true, checks: {}, plan }),
        "GET /api/v1/moving-in/plex": () => ({ status: 200, body: now }),
        "POST /api/v1/moving-in/plex/start": it.route,
      });
      const said = heard();
      const { client } = start(`/settings/moving-in/${page}`);
      await screen.findByRole("button", { name: button });
      await settled(client);
      await press(button);
      await it.sent();
      now = move({ state: "running", signed_in: true, run: run() });
      if (early) await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
      said.length = 0;
      await it.answer({ status: 202, body: run() });
      await waitFor(() => expect(said).toContain(words));
      await settled(client);
      await nextFrame();
      expect(at.current).toBe("/settings/moving-in");
      expect(at.state).toBeNull();
      expect(said.filter((line) => line === words)).toHaveLength(1);
    });
  });

  test("one refused with a move under way by then goes to that move, and nothing is said", async () => {
    const it = held();
    let now = move({ state: "finished", run: ended, signed_in: true });
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": ok({ signed_in: true, server }),
      "GET /api/v1/moving-in/plex/plan": ok({ ready: true, checks: {}, plan }),
      "GET /api/v1/moving-in/plex": () => ({ status: 200, body: now }),
      "POST /api/v1/moving-in/plex/start": it.route,
    });
    const said = heard();
    const { client } = start("/settings/moving-in/again");
    await press("Move in again");
    await it.sent();
    // Another's.
    now = move({ state: "running", run: run() });
    await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
    await it.answer({ status: 409, body: { code: "move_running", message: "A move is already running." } });
    await settled(client);
    await nextFrame();
    expect(at.current).toBe("/settings/moving-in");
    expect(said).not.toContain("Catching up has started.");
  });
});
