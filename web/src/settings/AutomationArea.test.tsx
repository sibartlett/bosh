// Adding Radarr or Sonarr as the profile is switched partway
// (specs/web.md#two-tabs-one-session): what Test kept is never added,
// removed or given libraries as the next profile.
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp } from "../askedAs";
import { broken, held } from "../forms/testing";
import { alex, DROPPED, kid, me, serve, settled, start, twoTabs, type Route } from "../testing";

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  forgetTakenUp();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const TEST = "POST /api/v1/connections";
const ADD = "PATCH /api/v1/connections/c1";
const REMOVE = "DELETE /api/v1/connections/c1";
const TARGET = "PUT /api/v1/libraries/l1/import-target";

type Kept = { id: string; name: string; config: object; updated: number };

/** The server both tabs share: the connections it keeps, and where Movies' requests go. */
function household(routes: Record<string, Route> = {}) {
  const kept = new Map<string, Kept>();
  let target: { connection: string } | null = null;
  let now = 1_000;
  const save = (id: string, name: string, settings: object) => {
    const config = { ...kept.get(id)?.config, ...settings };
    kept.set(id, { id, name, config, updated: ++now });
    return { connection: view(kept.get(id)!), facts: found };
  };
  const view = (c: Kept) => ({
    ...c,
    integration: "radarr",
    roles: ["fulfiller"],
    secret_endings: {},
    secrets_set: ["api_key"],
  });
  const found = [
    { key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } },
    { key: "fulfiller.root_folder", values: { path: "/movies" } },
  ];
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [...kept.values()].map(view) } }),
    [TEST]: (body) => {
      const { name, settings } = body as { name: string; settings: object };
      return { status: 201, body: save("c1", name, settings) };
    },
    [ADD]: (body) => {
      const { name, settings } = body as { name: string; settings: object };
      return { status: 200, body: save("c1", name, settings) };
    },
    [REMOVE]: (_, url) => {
      const updated = url.searchParams.get("updated");
      const has = kept.get("c1");
      if (!has) return { status: 404, body: { code: "not_found", message: "There's nothing here." } };
      if (updated && (Number(updated) !== has.updated || target?.connection === "c1"))
        return { status: 409, body: { code: "conflict", message: "The connection couldn't be changed." } };
      kept.delete("c1");
      return { status: 204 };
    },
    "GET /api/v1/connections/c1/fulfiller": () => ({
      status: 200,
      body: { root_folders: [{ path: "/movies", accessible: true }], quality_profiles: [{ id: 4, name: "HD" }] },
    }),
    "GET /api/v1/libraries/l1/import-target": () => ({ status: 200, body: { import_target: target } }),
    [TARGET]: (body) => {
      target = body as { connection: string };
      return { status: 200, body: { import_target: target } };
    },
    ...routes,
  });
  return {
    ...twoTabs(),
    kept,
    aim: (connection: string) => void (target = { connection }),
    save,
  };
}

/** Radarr's address and key typed on its page, ready to test. */
async function typed() {
  const { client } = start("/settings/automation/new/radarr");
  await userEvent.type(await screen.findByLabelText("Address"), "http://radarr:7878");
  await userEvent.type(screen.getByLabelText("API key"), "0123456789abcdef");
  return client;
}
const press = (name: string) => userEvent.click(screen.getByRole("button", { name }));
async function tested() {
  const client = await typed();
  await press("Test");
  await screen.findByText("Radarr 5.14 answered.");
  return client;
}
const nowOn = (who: typeof me) => screen.findByRole("button", { name: `User menu for ${who.profile.name}` });

test("switched in another tab once Test kept it, it's said and nothing's done as the next profile", async () => {
  const { done, refused, switchTo } = household();
  const client = await tested();
  await switchTo(alex, client);
  await settled(client);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([`Sam: ${TEST}`]);
  expect(refused).toEqual([]);
});

test("switched as Test asks, what it kept is said not to be saved", async () => {
  const { done, switchAfter } = household();
  const client = await typed();
  switchAfter(TEST, client);
  await press("Test");
  await nowOn(kid);
  await settled(client);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([`Sam: ${TEST}`]);
});

test("switched between adding it and giving it the libraries, says so and gives it none", async () => {
  const { done, kept, switchAfter } = household();
  const client = await tested();
  switchAfter(ADD, client);
  await press("Add Radarr");
  await nowOn(kid);
  await settled(client);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([`Sam: ${TEST}`, `Sam: ${ADD}`]);
  expect(kept.size).toBe(1);
});

test("switched as it's added, though the answer came after, leaves it to whoever has it", async () => {
  const { kept, switchAfter, switchTo } = household();
  const client = await tested();
  switchAfter(ADD, client);
  await press("Add Radarr");
  await nowOn(kid);
  await settled(client);
  await switchTo(me, client);
  start("/settings/automation");
  await waitFor(() => expect(localStorage.getItem("bosh-tested")).toBeNull());
  expect(kept.size).toBe(1);
});

/** Radarr tested, never added, as another tab switched to Kid: then Automation opened as whoever `who` is. */
async function leftBehind(who: typeof me, meanwhile: (server: ReturnType<typeof household>) => void = () => {}) {
  const server = household();
  const client = await tested();
  await server.switchTo(kid, client);
  await settled(client);
  cleanup();
  meanwhile(server);
  // Opened again later.
  forgetTakenUp();
  server.session.who = who;
  const opened = start("/settings/automation");
  await screen.findByText("Where requests go");
  await settled(opened.client);
  return server;
}

test("what Test kept goes when the profile that tested it opens Automation again", async () => {
  const { done, kept } = await leftBehind(me);
  await waitFor(() => expect(kept.size).toBe(0));
  expect(done).toEqual([`Sam: ${TEST}`, `Sam: ${REMOVE}`]);
  expect(localStorage.getItem("bosh-tested")).toBeNull();
  await waitFor(() => expect(screen.queryByRole("link", { name: "Edit Radarr" })).toBeNull());
});

test("not when another administrator does", async () => {
  const { done, kept } = await leftBehind(alex);
  expect(done).toEqual([`Sam: ${TEST}`]);
  expect(kept.size).toBe(1);
  expect(localStorage.getItem("bosh-tested")).toContain("c1");
});

test("nor once someone saved it as it was, or sends a library's requests to it", async () => {
  for (const use of [
    (server: ReturnType<typeof household>) => void server.save("c1", "Radarr", {}),
    (server: ReturnType<typeof household>) => server.aim("c1"),
  ]) {
    const { kept } = await leftBehind(me, use);
    await waitFor(() => expect(localStorage.getItem("bosh-tested")).toBeNull());
    expect(kept.size).toBe(1);
    cleanup();
    forgetTakenUp();
  }
});

test("left as this tab hasn't heard of the switch, what Test kept goes later, and nothing's said of it", async () => {
  const { done, kept, refused, session, switchBefore } = household();
  const client = await tested();
  switchBefore(REMOVE);
  await press("Cancel");
  await nowOn(kid);
  await settled(client);
  expect(refused).toEqual([REMOVE]);
  expect(screen.queryByText(DROPPED)).toBeNull();
  expect(kept.size).toBe(1);
  cleanup();
  forgetTakenUp();
  session.who = me;
  start("/settings/automation");
  await waitFor(() => expect(kept.size).toBe(0));
  expect(done).toEqual([`Sam: ${TEST}`, `Sam: ${REMOVE}`]);
});

test("closed with a Test kept, it's remembered until the server says it's gone", async () => {
  const { kept } = household();
  await tested();
  fireEvent(window, new PageTransitionEvent("pagehide"));
  // The page may go before the answer.
  expect(localStorage.getItem("bosh-tested")).toContain("c1");
  await waitFor(() => expect(localStorage.getItem("bosh-tested")).toBeNull());
  expect(kept.size).toBe(0);
});

test("one that can't be removed doesn't hold back the rest", async () => {
  localStorage.setItem(
    "bosh-tested",
    JSON.stringify(["c0", "c1"].map((id) => ({ by: me.profile.id, id, updated: 1_001 }))),
  );
  const { kept, save } = household({
    "DELETE /api/v1/connections/c0": () => ({ status: 500, body: { code: "internal", message: "It broke." } }),
  });
  save("c1", "Radarr", {});
  start("/settings/automation");
  await waitFor(() => expect(kept.size).toBe(0));
  await waitFor(() => expect(localStorage.getItem("bosh-tested")).not.toContain("c1"));
  expect(localStorage.getItem("bosh-tested")).toContain("c0");
});

test("Cancel once it's added, but couldn't be given the libraries, removes it", async () => {
  const { kept } = household({
    [TARGET]: () => ({ status: 500, body: { code: "internal", message: "It broke." } }),
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  expect(kept.size).toBe(1);
  await press("Cancel");
  await waitFor(() => expect(kept.size).toBe(0));
  expect(await screen.findByText("Where requests go")).toBeTruthy();
});

test("left as a second Test asks, it goes once that answers, whether or not it opens", async () => {
  for (const opens of [true, false]) {
    const second = held();
    const server = household({ [ADD]: second.route });
    await tested();
    await userEvent.type(screen.getByLabelText("Address"), "/radarr");
    await press("Test");
    await second.sent();
    // Saved to be tried, and put back as it was if it doesn't open.
    const was = server.kept.get("c1")!;
    const changed = server.save("c1", "Radarr", {});
    await press("Cancel");
    expect(await screen.findByText("Where requests go")).toBeTruthy();
    expect(server.kept.size).toBe(1);
    if (!opens) server.kept.set("c1", was);
    await second.answer(opens ? { status: 200, body: changed } : broken);
    await waitFor(() => expect(server.kept.size).toBe(0));
    expect(localStorage.getItem("bosh-tested")).toBeNull();
    cleanup();
    forgetTakenUp();
  }
});

test("closed as a second Test asks, it's remembered as the first left it", async () => {
  const second = held();
  household({ [ADD]: second.route });
  await tested();
  await userEvent.type(screen.getByLabelText("Address"), "/radarr");
  await press("Test");
  await second.sent();
  fireEvent(window, new PageTransitionEvent("pagehide"));
  expect(JSON.parse(localStorage.getItem("bosh-tested")!)).toEqual([{ by: me.profile.id, id: "c1", updated: 1_001 }]);
});
