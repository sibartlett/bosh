import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, test, vi } from "vitest";
import { forgetTakenUp, takeUp } from "../askedAs";
import { serve } from "../testing";
import { complete, selected, sessionName, sessionQuery, type Group, type Session } from "./groups";
import { currentRemote } from "./socket";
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
    { target: "tv", status: "in_sync" },
    { target: "browser", status: "catching_up" },
  ],
};
const groupList = "GET /api/v1/playback/groups";
const first = { work: "movie", start_ms: 1234, from: { kind: "show" as const, id: "series" } };

afterEach(() => {
  vi.unstubAllGlobals();
  forgetTakenUp();
});

test("mixed receivers keep their order and provenance. The authorized session snapshot outlives the choice", async () => {
  const client = new QueryClient();
  const sent = serve({
    [groupList]: () => ({ status: 200, body: listing }),
    ["POST " + sessions]: () => ({
      status: 201,
      body: { ...playing, mode: "prepare", saved_group: { id: "group", name: "At the start" } },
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
      body: ++reads === 1 ? [{ ...playing, mode: "prepare" }] : [{ ...playing, members: playing.members.slice(1) }],
    }),
  });
  await expect(startGroup(new QueryClient(), selected(saved), first)).rejects.toThrow(/Check Now playing/);
  expect(sent.filter((s) => s.route.startsWith("POST"))).toHaveLength(1);
});
