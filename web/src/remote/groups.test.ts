import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, test, vi } from "vitest";
import { forgetTakenUp, takeUp, settleSaves } from "../askedAs";
import { serve } from "../testing";
import { complete, destinationSession, selected, sessionName, sessionQuery, type Group, type Session } from "./groups";
import { currentRemote, chooseGroup } from "./socket";
import { applySession } from "./applySession";
import { startGroup } from "./startGroup";

const browser = { id: "browser", name: "Desk", available: true, apple_tv: false, synchronized: true };
const tv = { ...browser, id: "tv", name: "Den", apple_tv: true };
const saved: Group = { id: "group", name: "Weekends", version: 4, hidden: 0, members: [tv, browser] };
const listing = { can_edit: true, devices: [browser, tv], groups: [saved] };
const sessions = "/api/v1/playback/synchronized-sessions";
const playing: Session = {
  id: "session",
  work: "movie",
  mode: "play",
  position_ms: 1500,
  at_ms: 10,
  queue_version: 0,
  members: [
    { target: "tv", status: "in_sync", confirmed: true },
    { target: "browser", status: "catching_up", confirmed: true },
  ],
};
// Earlier servers omit confirmation. Feed their responses through the API.
const legacy = { ...playing, members: playing.members.map(({ target, status }) => ({ target, status })) };
const preparing = { ...playing, mode: "prepare", members: playing.members.map((m) => ({ ...m, confirmed: false })) };
const groupList = "GET /api/v1/playback/groups";
const first = { work: "movie", start_ms: 1234, from: { kind: "show" as const, id: "series" } };

afterEach(() => {
  chooseGroup();
  vi.unstubAllGlobals();
  forgetTakenUp();
});

test("mixed receivers keep their order and provenance. The authorized session snapshot outlives the choice", async () => {
  const client = new QueryClient();
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({
      status: 201,
      body: { ...preparing, saved_group: { id: "group", name: "At the start" } },
    }),
    ["GET " + sessions]: () => ({ status: 200, body: [playing] }),
  });
  const session = await startGroup(client, selected(saved), first);
  expect(session?.queue_version).toBe(0);
  expect(sent.find((s) => s.route === "POST " + sessions)?.body).toEqual({
    ...first,
    group: "group",
    version: 4,
    members: ["tv", "browser"],
  });
  const [visible] = await client.fetchQuery(sessionQuery());
  expect(sessionName(visible!, currentRemote())).toBe("At the start");
  expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(false);
});

test("an explicit one-time snapshot clears a cached name even for the same members", async () => {
  const client = new QueryClient();
  const query = sessionQuery();
  client.setQueryData(query.queryKey, [{ ...playing, saved_group: { id: saved.id, name: saved.name } }]);
  serve({ ["GET " + sessions]: () => ({ status: 200, body: [{ ...playing, saved_group: null }] }) });
  const [live] = await client.fetchQuery(query);
  expect(live?.saved_group).toBeNull();
  expect(sessionName(live!, currentRemote())).toBe("2 devices");
});

test.each([
  { ...saved, hidden: 1, members: [browser] },
  { ...saved, members: [browser, { ...tv, synchronized: undefined }] },
  { ...saved, members: [browser, { ...tv, available: false }] },
])("missing, offline and untimed players block shortcuts and a previously confirmed start", async (group) => {
  expect(complete(group)).toBe(false);
  const sent = serve({ [groupList]: () => ({ status: 200, body: { ...listing, groups: [group] } }) });
  await expect(startGroup(new QueryClient(), selected(saved), first)).rejects.toThrow(/Check the selection/);
  expect(sent.map((s) => s.route)).toEqual([groupList]);
});

test("a rejected player is named only while still visible, with no individual retry", async () => {
  let visible = true;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: visible ? listing : { ...listing, devices: [browser], groups: [] } }),
    ["POST " + sessions]: () => {
      visible = false;
      return { status: 422, body: { code: "invalid", message: "Unavailable", details: { target: tv.id } } };
    },
  });
  await expect(startGroup(new QueryClient(), selected(saved), first)).rejects.toThrow(/^A device can’t join/);
  expect(sent.map((s) => s.route)).toEqual([groupList, "POST " + sessions, groupList]);
});

test("a switch during confirmation cannot send the previous profile’s selection", async () => {
  takeUp("first");
  const sent = serve({
    [groupList]: () => {
      takeUp("next");
      return { status: 200, body: listing };
    },
  });
  await expect(startGroup(new QueryClient(), selected(saved), first)).rejects.toThrow();
  expect(sent.map((s) => s.route)).toEqual([groupList]);
});

test("a 201 followed by a lost player is not a successful handoff", async () => {
  let reads = 0;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => ({
      status: 200,
      body: ++reads === 1 ? [preparing] : [{ ...playing, members: playing.members.slice(1) }],
    }),
  });
  await expect(startGroup(new QueryClient(), selected(saved), first)).rejects.toThrow(/Check Now playing/);
  expect(sent.filter((s) => s.route.startsWith("POST"))).toHaveLength(1);
});

const control = "POST " + sessions + "/session";
const paused: Session = { ...playing, mode: "pause", members: [{ target: "tv", status: "waiting", confirmed: true }] };

test.each(["ready", "failed", "stale"] as const)(
  "a paused swap waits for confirmation and guards leave against disconnect (%s)",
  async (result) => {
    let live = paused;
    let reads = 0;
    let joined = false;
    const sent = serve({
      [groupList]: () => ({ status: 200, body: listing }),
      ["GET " + sessions]: () => {
        if (joined) {
          reads++;
          live = {
            ...paused,
            members: [...paused.members, { target: "browser", status: "waiting", confirmed: reads >= 2 }],
          };
          if (result === "failed" && reads > 1) return { status: 503, body: { message: "Failed", code: "failed" } };
        }
        return { status: 200, body: [live] };
      },
      [control]: (body) => {
        if ((body as { action: string }).action === "join") joined = true;
        else {
          expect(reads).toBeGreaterThanOrEqual(3);
          if (result === "stale") return { status: 409, body: { message: "Changed", code: "conflict" } };
          live = { ...live, members: live.members.slice(1) };
          joined = false;
        }
        return { status: 204 };
      },
    });
    const edit = applySession(new QueryClient(), paused, ["browser"], new Map());
    if (result === "ready") await edit;
    else await expect(edit).rejects.toThrow();
    const actions = sent.filter((r) => r.route === control).map((r) => r.body);
    expect(actions).toEqual([
      { action: "join", target: "browser" },
      ...(result === "failed" ? [] : [{ action: "leave", target: "tv", if_confirmed: "browser" }]),
    ]);
  },
);

test("a second edit cannot drop the last confirmed player for a pending reservation", async () => {
  const live: Session = {
    ...paused,
    members: [...paused.members, { target: "browser", status: "waiting", confirmed: false }],
  };
  const sent = serve({ ["GET " + sessions]: () => ({ status: 200, body: [live] }) });
  await expect(applySession(new QueryClient(), live, ["browser"], new Map())).rejects.toThrow(/Keep a playing device/);
  expect(sent.every((r) => r.route.startsWith("GET"))).toBe(true);
});

test("without readiness information a paused swap keeps the working player", async () => {
  const live = { ...paused, members: [{ target: "tv", status: "waiting" }] };
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["GET " + sessions]: () => ({ status: 200, body: [live] }),
  });
  await expect(applySession(new QueryClient(), paused, ["browser"], new Map())).rejects.toThrow(
    /Keep a playing device/,
  );
  expect(sent.every((r) => r.route.startsWith("GET"))).toBe(true);
});

test("at capacity a player taken by another session before the leave is never swapped in", async () => {
  const members: Session["members"] = Array.from({ length: 10 }, (_, i) => ({
    target: "p" + i,
    status: "in_sync",
    confirmed: true,
  }));
  const full = { ...playing, members };
  let reads = 0;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["GET " + sessions]: () => ({ status: 200, body: ++reads === 1 ? [full] : [full, { ...playing, id: "busy" }] }),
  });
  await expect(
    applySession(new QueryClient(), full, [...members.slice(1).map((m) => m.target), "tv"], new Map()),
  ).rejects.toThrow(/playing devices changed/);
  expect(reads).toBe(2);
  expect(sent.every((r) => r.route.startsWith("GET"))).toBe(true);
});

test("a one-time destination follows its surviving session even when a second player fails", async () => {
  const choice = { members: ["browser", "tv"], once: true, session: "previous" };
  chooseGroup(choice);
  let reads = 0;
  serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => ({
      status: 200,
      body: [++reads === 1 ? preparing : { ...playing, members: playing.members.slice(1) }],
    }),
  });
  await expect(startGroup(new QueryClient(), choice, first)).rejects.toThrow(/Check Now playing/);
  expect(currentRemote().group?.session).toBe("session");
  expect(currentRemote().group?.starting).toBeUndefined();
});

test("an edited group never routes controls to a disjoint play of the same saved group", () => {
  const named = { ...playing, saved_group: { id: saved.id, name: saved.name } };
  const old = { ...named, id: "older", members: [{ target: "previous", status: "in_sync" as const, confirmed: true }] };
  const remote = { ...currentRemote(), group: selected(saved) };
  expect(destinationSession([old], remote)).toBeUndefined();
  expect(destinationSession([old, named], remote)?.id).toBe("session");
  expect(destinationSession([named, { ...named, id: "other" }], remote)).toBeUndefined();
});

test("the shuffled remainder goes to the authorized queue as soon as it appears, even after a partial start", async () => {
  let reads = 0;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => ({
      status: 200,
      body: [++reads === 1 ? { ...playing, queue_version: null } : { ...playing, members: playing.members.slice(1) }],
    }),
    "POST /api/v1/playback/session/queue": () => ({ status: 200, body: {} }),
  });
  await expect(startGroup(new QueryClient(), selected(saved), first, { follow: ["other"] })).rejects.toThrow(
    /Check Now playing/,
  );
  expect(sent.filter((r) => r.route.endsWith("/queue")).map((r) => r.body)).toEqual([{ works: ["other"], at: "then" }]);
});

test("a superseded choice never posts its preflight result", async () => {
  const choice = selected(saved);
  chooseGroup(choice);
  const sent = serve({
    [groupList]: () => {
      chooseGroup();
      return { status: 200, body: listing };
    },
  });
  await expect(startGroup(new QueryClient(), choice, first)).rejects.toThrow(/changed/);
  expect(sent.map((r) => r.route)).toEqual([groupList]);
});

test("a profile switch while a join settles prevents a subsequent removal", async () => {
  takeUp("first");
  let joined = false;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["GET " + sessions]: () => {
      if (joined) takeUp("next");
      return { status: 200, body: [paused] };
    },
    [control]: () => {
      joined = true;
      return { status: 204 };
    },
  });
  await expect(applySession(new QueryClient(), paused, ["browser"], new Map())).rejects.toThrow();
  expect(sent.filter((r) => r.route === control).map((r) => r.body)).toEqual([{ action: "join", target: "browser" }]);
});

test("a temporary status failure followed by an older paused session keeps the queue and the choice", async () => {
  const client = new QueryClient();
  const choice = { members: ["tv", "browser"], once: true };
  chooseGroup(choice);
  let reads = 0;
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => {
      reads++;
      if (reads === 1) return { status: 503, body: { code: "busy", message: "Busy" } };
      return {
        status: 200,
        body:
          reads === 2
            ? [{ ...playing, mode: "pause", members: legacy.members.map((m) => ({ ...m, status: "waiting" })) }]
            : [],
      };
    },
    "POST /api/v1/playback/session/queue": () => ({ status: 200, body: {} }),
  });
  const live = await startGroup(client, choice, first, { follow: ["other"] });
  expect(live?.mode).toBe("pause");
  expect(currentRemote().group?.session).toBe(playing.id);
  expect(sent.filter((r) => r.route.endsWith("/queue"))).toHaveLength(1);
  await client.fetchQuery(sessionQuery());
  expect(currentRemote().group).toBeUndefined();
});

test("a poll begun before a new choice cannot expire that choice", async () => {
  const client = new QueryClient();
  const choice = { members: ["tv", "browser"], once: true, session: playing.id };
  serve({
    ["GET " + sessions]: () => {
      chooseGroup(choice);
      return { status: 200, body: [] };
    },
  });
  await client.fetchQuery(sessionQuery());
  expect(currentRemote().group).toBe(choice);
});

test("a normal paused removal keeps another player previously seen playing on an older server", async () => {
  const client = new QueryClient();
  let live = legacy;
  const sent = serve({
    ["GET " + sessions]: () => ({ status: 200, body: [live] }),
    [control]: () => {
      live = { ...live, members: live.members.slice(1) };
      return { status: 204 };
    },
  });
  await client.fetchQuery(sessionQuery());
  live = { ...playing, mode: "pause", members: legacy.members.map((m) => ({ ...m, status: "waiting" })) };
  await applySession(client, playing, ["browser"], new Map());
  expect(sent.filter((r) => r.route === control).map((r) => r.body)).toEqual([{ action: "leave", target: "tv" }]);
});

test("a title change within the same session still completes the requested membership swap", async () => {
  let live: Session = { ...playing, members: [playing.members[0]!] };
  serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["GET " + sessions]: () => ({ status: 200, body: [live] }),
    [control]: (body) => {
      live =
        (body as { action: string }).action === "join"
          ? { ...playing, work: "next" }
          : { ...live, members: live.members.slice(1) };
      return { status: 204 };
    },
  });
  await applySession(new QueryClient(), live, ["browser"], new Map());
  expect(live.work).toBe("next");
  expect(live.members.map((m) => m.target)).toEqual(["browser"]);
});

test.each(["prepare", "play"] as const)("a fresh waiting sample in %s invalidates earlier readiness", async (mode) => {
  const client = new QueryClient();
  let live = legacy;
  const sent = serve({ ["GET " + sessions]: () => ({ status: 200, body: [live] }) });
  await client.fetchQuery(sessionQuery());
  live = { ...playing, mode, members: legacy.members.map((m) => ({ ...m, status: "waiting" })) };
  await expect(applySession(client, playing, ["browser"], new Map())).rejects.toThrow(/Check Now playing/);
  live = { ...live, mode: "pause" };
  await expect(applySession(client, playing, ["browser"], new Map())).rejects.toThrow(/Keep a playing device/);
  expect(sent.every((r) => r.route.startsWith("GET"))).toBe(true);
});

test("an older server's paused reservation is insufficient for an outbound move", async () => {
  let reads = 0;
  serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => ({
      status: 200,
      body:
        ++reads === 1
          ? [{ ...playing, mode: "pause", members: legacy.members.map((m) => ({ ...m, status: "waiting" })) }]
          : [],
    }),
  });
  await expect(startGroup(new QueryClient(), selected(saved), first, { beforeSend: async () => {} })).rejects.toThrow(
    /Check Now playing/,
  );
  expect(reads).toBe(2);
});

test("a saved shuffled queue releases the switch before the final player starts", async () => {
  let queued = false,
    ready = false;
  serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({ status: 201, body: playing }),
    ["GET " + sessions]: () => ({
      status: 200,
      body: [ready ? playing : { ...playing, members: playing.members.slice(0, 1) }],
    }),
    "POST /api/v1/playback/session/queue": () => {
      queued = true;
      return { status: 200, body: {} };
    },
  });
  const play = startGroup(new QueryClient(), selected(saved), first, { follow: ["other"] });
  await vi.waitFor(() => expect(queued).toBe(true));
  await settleSaves();
  ready = true;
  expect((await play)?.id).toBe(playing.id);
});
