import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { proxiesInBarQuery } from "../settings/proxies";
import { forgetShellShown } from "../shell/Shell";
import { at, me, serve, settled, start, type Handler } from "../testing";

const status = { casting: false, reachable: true, docker_bridge: false };
const refused = {
  status: 403,
  body: { code: "confirmation_required", message: "Enter your password again to use Settings." },
};

/** Settings' Network area on a server that asks to confirm until the password is `right`. */
function asking(more: Record<string, Handler> = {}) {
  let confirmed = false;
  const admin =
    (answer: () => ReturnType<Handler>): Handler =>
    () =>
      confirmed ? answer() : refused;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/network/settings": admin(() => ({ status: 200, body: status })),
    "GET /api/v1/network/devices": admin(() => ({ status: 200, body: [] })),
    "GET /api/v1/network/proxies": admin(() => ({
      status: 200,
      body: { set_by: null, changes: true, owner: "Sam", proxies: [], suggested: null, you: null },
    })),
    "GET /api/v1/network/airplay-pairings": admin(() => ({ status: 200, body: [] })),
    "GET /api/v1/network/places": admin(() => ({
      status: 200,
      body: { on: false, source: "dbip", file_from_config: false, state: "off" },
    })),
    "GET /api/v1/integrations": admin(() => ({
      status: 200,
      body: { items: [{ id: "tmdb", roles: [], built_in: ["api_key"] }] },
    })),
    "GET /api/v1/connections": admin(() => ({ status: 200, body: { items: [] } })),
    "PATCH /api/v1/network/settings": admin(() => ({ status: 200, body: { ...status, casting: true } })),
    "POST /api/v1/auth/confirm": (body) => {
      if ((body as { password: string }).password !== "right")
        return { status: 422, body: { code: "wrong_password", message: "That password isn't right." } };
      confirmed = true;
      return { status: 204 };
    },
    ...more,
  });
  return {
    sent,
    confirm: () => {
      confirmed = true;
    },
  };
}

const count = (sent: { route: string }[], route: string) => sent.filter((s) => s.route === route).length;

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("requests refused together share one prompt, and the password sends each again", async () => {
  const { sent } = asking();
  start("/settings/connections");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(within(dialog).getByText(/asks for your password again/)).toBeTruthy();
  expect(within(dialog).getByText("Sam")).toBeTruthy();
  const password = within(dialog).getByLabelText("Password");
  await waitFor(() => expect(document.activeElement).toBe(password));
  await waitFor(() => expect(count(sent, "GET /api/v1/connections")).toBe(1));
  await waitFor(() => expect(count(sent, "GET /api/v1/integrations")).toBe(1));
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  await userEvent.type(password, "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await screen.findByText("Bosh's own, built into this copy")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sent.filter((s) => s.route === "POST /api/v1/auth/confirm").map((s) => s.body)).toEqual([
    { password: "right" },
  ]);
  // Each refused once, then sent again once.
  expect(count(sent, "GET /api/v1/connections")).toBe(2);
  expect(count(sent, "GET /api/v1/integrations")).toBe(2);
  await waitFor(() => expect(screen.getByText("Confirmed. Bosh won't ask again for 4 hours.")).toBeTruthy());
});

test("a change refused for confirming goes through once confirmed", async () => {
  const server = asking();
  server.confirm();
  start("/settings/network");
  const toggle = await screen.findByRole("switch", { name: /Cast to TVs on this network/ });
  // Four hours later.
  const { sent } = asking({ "GET /api/v1/network/settings": () => ({ status: 200, body: status }) });
  await userEvent.click(toggle);
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await screen.findByText(/Casting on\. Saved\./)).toBeTruthy();
  expect(sent.filter((s) => s.route === "PATCH /api/v1/network/settings").map((s) => s.body)).toEqual([
    { casting: true },
    { casting: true },
  ]);
});

test("a wrong password says so and keeps focus in the field; an empty one isn't sent", async () => {
  const { sent } = asking();
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  const password = within(dialog).getByLabelText("Password");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  // Under the field, and said in the alert, as focus stays in the field.
  await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toBe("Enter your password."));
  expect(within(dialog).getAllByText("Enter your password.")).toHaveLength(2);
  expect(count(sent, "POST /api/v1/auth/confirm")).toBe(0);
  expect(document.activeElement).toBe(password);
  await userEvent.type(password, "wrong");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  await waitFor(() =>
    expect(within(dialog).getByRole("alert").textContent).toBe("That password doesn't match. Try again."),
  );
  await waitFor(() => expect(document.activeElement).toBe(password));
  expect((password as HTMLInputElement).value).toBe("");
  expect(password.getAttribute("aria-invalid")).toBe("true");
  expect(screen.getByRole("dialog", { name: "Confirm it's you" })).toBeTruthy();
  await userEvent.type(password, "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await screen.findByRole("switch", { name: /Cast to TVs on this network/ })).toBeTruthy();
});

test("Cancel sends nothing again and leaves the page where it was", async () => {
  const { sent } = asking();
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect((await screen.findAllByText("Enter your password again to use Settings.")).length).toBeGreaterThan(0);
  expect(count(sent, "POST /api/v1/auth/confirm")).toBe(0);
  expect(count(sent, "GET /api/v1/network/settings")).toBe(1);
  expect(at.current).toBe("/settings/network");
});

test("too many tries says when to try again, and Confirm waits till then", async () => {
  const { sent } = asking({
    "POST /api/v1/auth/confirm": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many attempts." },
      headers: { "Retry-After": "840" },
    }),
  });
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await within(dialog).findByText("Too many tries. Try again in 14 minutes.")).toBeTruthy();
  const button = within(dialog).getByRole("button", { name: "Confirm" });
  expect(button.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(within(dialog).getByRole("heading", { name: "Confirm it's you" }));
  await userEvent.click(button);
  expect(count(sent, "POST /api/v1/auth/confirm")).toBe(1);
});

test("a server that's gone says so, and the password stays for trying again", async () => {
  const { sent } = asking();
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  const password = within(dialog).getByLabelText("Password");
  await userEvent.type(password, "right");
  const answering = globalThis.fetch;
  vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await within(dialog).findByText(/Can't reach the server/)).toBeTruthy();
  expect((password as HTMLInputElement).value).toBe("right");
  vi.stubGlobal("fetch", answering);
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await screen.findByRole("switch", { name: /Cast to TVs on this network/ })).toBeTruthy();
  expect(count(sent, "POST /api/v1/auth/confirm")).toBe(1);
});

test("opened again while too many tries still wait, it says so", async () => {
  asking({
    "POST /api/v1/auth/confirm": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many attempts." },
      headers: { "Retry-After": "840" },
    }),
  });
  start("/settings/network");
  let dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  expect(await within(dialog).findByText("Too many tries. Try again in 14 minutes.")).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  // Both the proxies and the rest of Network wait on it: either asks again.
  const [again] = await screen.findAllByRole("button", { name: "Try again" });
  await userEvent.click(again as HTMLElement);
  dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(within(dialog).getByText("Too many tries. Try again in 14 minutes.")).toBeTruthy();
  expect(within(dialog).getByRole("button", { name: "Confirm" }).getAttribute("aria-disabled")).toBe("true");
  await waitFor(() =>
    expect(document.activeElement).toBe(within(dialog).getByRole("heading", { name: "Confirm it's you" })),
  );
});

test("a library's Scan, outside Settings, asks too", async () => {
  const library = { id: "l1", name: "Movies", kind: "movies", locations: [] };
  let confirmedNow = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [library] } }),
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { items: [], total: 0 } }),
    "POST /api/v1/libraries/l1/scan": () => (confirmedNow ? { status: 202, body: {} } : refused),
    "POST /api/v1/auth/confirm": () => {
      confirmedNow = true;
      return { status: 204 };
    },
  });
  start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: /Scan/ }));
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  await waitFor(() => expect(count(sent, "POST /api/v1/libraries/l1/scan")).toBe(2));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(confirmedNow).toBe(true);
});

test("the top bar's own check of the proxies never opens the prompt", async () => {
  const { sent } = asking({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/moving-in/plex": () => ({ status: 200, body: { state: "none" } }),
  });
  const { client } = start("/settings/connections");
  // Refused, rather than waiting for the prompt's answer.
  await waitFor(() => expect(client.getQueryState(proxiesInBarQuery.queryKey)?.status).toBe("error"));
  await settled(client);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(count(sent, "GET /api/v1/network/proxies")).toBe(1);
  // Only the client's own word for it: the server isn't sent it.
  const read = sent.find((s) => s.route === "GET /api/v1/network/proxies");
  expect(read?.headers.has("X-Bosh-Background")).toBe(false);
});

test("cancelled, Try again asks again", async () => {
  asking();
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await userEvent.click((await screen.findAllByRole("button", { name: "Try again" }))[0]!);
  expect(await screen.findByRole("dialog", { name: "Confirm it's you" })).toBeTruthy();
});

test("confirming reads again what was refused before anything asked", async () => {
  let confirmed = false;
  const server = asking({
    "GET /api/v1/libraries/problems": () =>
      confirmed ? { status: 200, body: { items: [], next: null, total: 2 } } : refused,
    "POST /api/v1/auth/confirm": () => {
      server.confirm();
      confirmed = true;
      return { status: 204 };
    },
  });
  start("/account/sessions");
  await waitFor(() => expect(count(server.sent, "GET /api/v1/libraries/problems")).toBe(1));
  expect(screen.queryByRole("dialog")).toBeNull();
  at.navigate("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Notifications, .*1/ })).toBeTruthy());
});
