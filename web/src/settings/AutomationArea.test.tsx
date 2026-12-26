// Adding Radarr or Sonarr (specs/web.md#administration): Test keeps nothing,
// Add makes the connection and gives it the libraries, and a switch of
// profile partway adds and gives it nothing as the next one.
import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetTakenUp } from "../askedAs";
import { held } from "../forms/testing";
import {
  alex,
  DROPPED,
  kid,
  me,
  noConnection,
  serve,
  settled,
  start,
  twoTabs,
  UNREACHABLE,
  type Route,
} from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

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

const TEST = "POST /api/v1/connections/fulfiller/test";
const ADD = "POST /api/v1/connections";
const CHANGE = "PATCH /api/v1/connections/c1";
const REMOVE = "DELETE /api/v1/connections/c1";
const TARGET = "PUT /api/v1/libraries/l1/import-target";
const BROKE = { status: 500, body: { code: "internal", message: "It broke." } };

type Kept = { id: string; name: string; config: object };

/** The server both tabs share: the connections it keeps, and where Movies' requests go. */
function household(routes: Record<string, Route> = {}) {
  const kept = new Map<string, Kept>();
  let target: { connection: string } | null = null;
  const save = (name: string, settings: object) => {
    kept.set("c1", { id: "c1", name, config: { ...kept.get("c1")?.config, ...settings } });
    return { connection: view(kept.get("c1")!), facts: found };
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
    { key: "fulfiller.quality_profile", values: { name: "HD" } },
  ];
  const choices = {
    root_folders: [
      { path: "/movies", accessible: true },
      { path: "/more", accessible: true },
    ],
    quality_profiles: [
      { id: 1, name: "Any" },
      { id: 4, name: "HD" },
    ],
  };
  const saved =
    (status: number): Route =>
    (body) => {
      const { name, settings } = body as { name: string; settings: object };
      return { status, body: save(name, settings) };
    };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [...kept.values()].map(view) } }),
    [TEST]: () => ({ status: 200, body: { facts: found, choices } }),
    [ADD]: saved(201),
    [CHANGE]: saved(200),
    [REMOVE]: () => {
      kept.delete("c1");
      return { status: 204 };
    },
    "GET /api/v1/connections/c1/fulfiller": () => ({ status: 200, body: choices }),
    "GET /api/v1/libraries/l1/import-target": () => ({ status: 200, body: { import_target: target } }),
    [TARGET]: (body) => {
      target = body as { connection: string };
      return { status: 200, body: { import_target: target } };
    },
    ...routes,
  });
  return { ...twoTabs(), kept, aimed: () => target?.connection };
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

test("Test keeps nothing, and Add keeps what was tested and picked, asked for once", async () => {
  const { aimed, done, kept } = household();
  await tested();
  expect(kept.size).toBe(0);
  // What it chose for itself, from what Test found.
  expect(screen.getByLabelText<HTMLSelectElement>("Quality").value).toBe("4");
  await userEvent.selectOptions(screen.getByLabelText("Root folder"), "/more");
  await press("Add Radarr");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(done).toEqual([`Sam: ${TEST}`, `Sam: ${ADD}`, `Sam: ${TARGET}`]);
  expect(kept.get("c1")).toEqual({
    id: "c1",
    name: "Radarr",
    config: { address: "http://radarr:7878", api_key: "0123456789abcdef", root_folder: "/more" },
  });
  expect(aimed()).toBe("c1");
});

test("tested and left, nothing is there and nothing's sent", async () => {
  const { done, kept } = household();
  const client = await tested();
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  await settled(client);
  expect(done).toEqual([`Sam: ${TEST}`]);
  expect(kept.size).toBe(0);
});

test("left as Test asks, what it answers does nothing", async () => {
  const asking = held();
  const { done, kept } = household({ [TEST]: asking.route });
  const client = await typed();
  await press("Test");
  await asking.sent();
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  await asking.answer({ status: 200, body: { facts: [], choices: { root_folders: [], quality_profiles: [] } } });
  await settled(client);
  expect(done).toEqual([`Sam: ${TEST}`]);
  expect(kept.size).toBe(0);
  expect(screen.getByText("Where requests go")).toBeTruthy();
});

test("switched in another tab once tested, or as Test asks, nothing was lost and nothing's said", async () => {
  for (const asking of [false, true]) {
    const { kept, switchAfter, switchTo } = household();
    let client;
    if (asking) {
      client = await typed();
      switchAfter(TEST, client);
      await press("Test");
    } else {
      client = await tested();
      await switchTo(alex, client);
    }
    await nowOn(asking ? kid : alex);
    await settled(client);
    expect(screen.queryByText(DROPPED)).toBeNull();
    expect(kept.size).toBe(0);
    cleanup();
    forgetTakenUp();
  }
});

test("switched between adding it and giving it the libraries, says so and gives it none", async () => {
  const { aimed, done, kept, switchAfter } = household();
  const client = await tested();
  switchAfter(ADD, client);
  await press("Add Radarr");
  await nowOn(kid);
  await settled(client);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([`Sam: ${TEST}`, `Sam: ${ADD}`]);
  expect(kept.size).toBe(1);
  expect(aimed()).toBeUndefined();
});

test("Cancel once it's added, but couldn't be given the libraries, removes it", async () => {
  const { kept } = household({ [TARGET]: () => BROKE });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  expect(kept.size).toBe(1);
  await press("Cancel");
  await waitFor(() => expect(kept.size).toBe(0));
  expect(await screen.findByText("Where requests go")).toBeTruthy();
});

test("Add again once it's added, but couldn't be given the libraries, gives it them and adds no other", async () => {
  let broken = true;
  const { done } = household({
    [TARGET]: () => (broken ? BROKE : { status: 200, body: { import_target: { connection: "c1" } } }),
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  broken = false;
  await press("Add Radarr");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(done.filter((d) => d.endsWith(ADD))).toHaveLength(1);
});

/** A server that adds it and loses the answer, the first time; `before`: one there already, of the same name and address. */
function unheard(before = false) {
  const adds: string[] = [];
  const house = household({
    [ADD]: (body) => {
      const { name, settings } = body as { name: string; settings: object };
      adds.push(name);
      const id = `c${adds.length}`;
      house.kept.set(id, { id, name, config: settings });
      return BROKE;
    },
  });
  if (before) house.kept.set("c0", { id: "c0", name: "Radarr", config: { address: "http://radarr:7878" } });
  return { ...house, adds };
}

test("added though the answer was lost, Add again goes on with it and adds no other", async () => {
  const { adds, aimed, kept } = unheard();
  const client = await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await settled(client);
  await press("Add Radarr");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(adds).toEqual(["Radarr"]);
  expect([...kept.keys()]).toEqual(["c1"]);
  expect(aimed()).toBe("c1");
});

test("added though the answer was lost, Cancel removes it, and none that was there before", async () => {
  const { kept } = unheard(true);
  const client = await tested();
  await settled(client);
  await userEvent.clear(screen.getByLabelText("Name"));
  await userEvent.type(screen.getByLabelText("Name"), "Radarr");
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  expect([...kept.keys()]).toEqual(["c0", "c1"]);
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect([...kept.keys()]).toEqual(["c0"]);
});

const NONE = { status: 404, body: { code: "not_found", message: "There's nothing here." } };

test("Cancel leaves where what was added is gone already", async () => {
  let answered = false;
  const { kept } = household({
    [TARGET]: () => BROKE,
    [REMOVE]: () => {
      // The first is done, and its answer lost.
      if (!kept.delete("c1")) return NONE;
      answered = true;
      return { status: 500, body: { code: "internal", message: "Lost." } };
    },
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await press("Cancel");
  expect(await screen.findByText("Lost.")).toBeTruthy();
  expect(answered).toBe(true);
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
});

test("added, then removed elsewhere, Add adds it afresh", async () => {
  let broken = true;
  const { done, kept } = household({
    [TARGET]: () => (broken ? BROKE : { status: 200, body: { import_target: { connection: "c1" } } }),
    [CHANGE]: () => NONE,
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  kept.clear();
  broken = false;
  await press("Add Radarr");
  expect(await screen.findByText("There's nothing here.")).toBeTruthy();
  await press("Add Radarr");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(done.filter((d) => d.endsWith(ADD))).toHaveLength(2);
  expect(kept.size).toBe(1);
});

test("answers lost twice over, under another name the second time, there's still only the one", async () => {
  const names: string[] = [];
  const { kept } = household({
    [ADD]: (body) => {
      const { name, settings } = body as { name: string; settings: object };
      kept.set("c1", { id: "c1", name, config: settings });
      return BROKE;
    },
    [CHANGE]: (body) => {
      const { name } = body as { name: string };
      names.push(name);
      kept.set("c1", { ...kept.get("c1")!, name });
      return BROKE;
    },
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Name"), " 4K");
  await press("Add Radarr");
  await waitFor(() => expect(names).toEqual(["Radarr 4K"]));
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(kept.size).toBe(0);
});

test("one of the same name added elsewhere before the Add whose answer was lost isn't taken for it", async () => {
  let adds = 0;
  const { kept } = household({
    [ADD]: () => {
      adds += 1;
      return adds === 1 ? { status: 422, body: { code: "invalid", message: "Not yet." } } : BROKE;
    },
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("Not yet.")).toBeTruthy();
  kept.set("c5", { id: "c5", name: "Radarr", config: { address: "http://radarr:7878" } });
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect([...kept.keys()]).toEqual(["c5"]);
});

test("Cancel that can't remove what was added stays, and says why", async () => {
  let broken = true;
  const { kept } = household({
    [TARGET]: () => BROKE,
    [REMOVE]: () => {
      if (broken) return { status: 500, body: { code: "internal", message: "It's still there." } };
      kept.delete("c1");
      return { status: 204 };
    },
  });
  await tested();
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  await press("Cancel");
  expect(await screen.findByText("It's still there.")).toBeTruthy();
  broken = false;
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(kept.size).toBe(0);
});

test("another one tested in its place once it's added, what was picked of the first isn't kept", async () => {
  let other = false;
  let settings: unknown;
  household({
    [TARGET]: () => BROKE,
    [TEST]: () => ({
      status: 200,
      body: {
        facts: [{ key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } }],
        choices: { root_folders: [], quality_profiles: [other ? { id: 7, name: "4K" } : { id: 1, name: "Any" }] },
      },
    }),
    [CHANGE]: (body) => {
      settings = (body as { settings: unknown }).settings;
      return BROKE;
    },
  });
  await tested();
  await userEvent.selectOptions(screen.getByLabelText("Quality"), "1");
  await press("Add Radarr");
  expect(await screen.findByText("It broke.")).toBeTruthy();
  other = true;
  await userEvent.type(screen.getByLabelText("Address"), "9");
  await press("Test");
  await screen.findByText("Radarr 5.14 answered.");
  await press("Add Radarr");
  await waitFor(() => expect(settings).toMatchObject({ quality_profile: null, root_folder: null }));
});

test("another one tested in its place, what was picked of the first is let go", async () => {
  let other = false;
  const { kept } = household({
    [TEST]: () => ({
      status: 200,
      body: {
        facts: [
          { key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } },
          { key: "fulfiller.root_folder", values: { path: other ? "/films" : "/movies" } },
          { key: "fulfiller.quality_profile", values: { name: other ? "4K" : "HD" } },
        ],
        choices: other
          ? { root_folders: [{ path: "/films", accessible: true }], quality_profiles: [{ id: 7, name: "4K" }] }
          : {
              root_folders: ["/movies", "/more"].map((path) => ({ path, accessible: true })),
              quality_profiles: [
                { id: 1, name: "Any" },
                { id: 4, name: "HD" },
              ],
            },
      },
    }),
  });
  await tested();
  await userEvent.selectOptions(screen.getByLabelText("Root folder"), "/more");
  await userEvent.selectOptions(screen.getByLabelText("Quality"), "1");
  other = true;
  await userEvent.type(screen.getByLabelText("Address"), "9");
  await press("Test");
  expect((await screen.findByLabelText<HTMLSelectElement>("Root folder")).value).toBe("/films");
  expect(screen.getByLabelText<HTMLSelectElement>("Quality").value).toBe("7");
  await press("Add Radarr");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  expect(kept.get("c1")?.config).toMatchObject({ root_folder: "/films" });
  expect(kept.get("c1")?.config).not.toHaveProperty("quality_profile");
});

test("with no connection as it's added, it says so, Cancel goes back, and nothing's added later", async () => {
  const { done, kept } = household();
  const client = await tested();
  const { back } = noConnection(client);
  await press("Add Radarr");
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  await press("Cancel");
  expect(await screen.findByText("Where requests go")).toBeTruthy();
  await back();
  expect(done).toEqual([`Sam: ${TEST}`]);
  expect(kept.size).toBe(0);
});
