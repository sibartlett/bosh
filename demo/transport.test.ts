import locale from "../crates/i18n/locales/en.json";
import { expect, setSystemTime, test } from "bun:test";
import type { components } from "../web/src/schema";
import { createTransport } from "./transport";
import media from "./media.json";
import { artworkMedia } from "./series";
import { liveLineup } from "./schedule";
import { ownerId, profileAge } from "./household";
import { load, save } from "./state";
import { assets, timed, url, withStorage } from "./testing";
import type { LiveCasting } from "./cast-controls";
import { createDemoClock, demoStorageKey, hour, type DemoClock } from "./clock";

// Without a clock, tests share one that starts early in the run. Pass one where the sample downloads matter.
const transport = (clock?: DemoClock) => createTransport(assets, Promise.resolve(true), undefined, clock);
/** A stand-in for the devices, which plays only channels. */
const channelsOn = (casting: Pick<LiveCasting, "start" | "step">): LiveCasting => ({
  connect: () => {},
  queued: () => {},
  clear: () => {},
  ...casting,
  name: () => {},
  giveUp: async () => {},
});

test("the demo opens as the owner and exposes the household profiles", async () => {
  const fetch = transport();
  const me = await (await fetch(url("/me"))).json();
  const setup = await (await fetch(url("/server/setup"))).json();
  const picks = await (await fetch(url("/account/profiles"))).json();
  expect(setup.finished).toBe(true);
  expect(me.profile.role).toBe("owner");
  expect(picks.filter((pick) => pick.current).map((pick) => pick.id)).toEqual([me.profile.id]);
  expect(picks.map((pick) => pick.name)).toEqual(["Alex", "Riley", "Maya"]);
  expect(picks.map((pick) => pick.picture)).toEqual(
    ["alex", "riley", "maya"].map((name) => `/demo/avatars/${name}.webp`),
  );
  expect(me.profile.picture).toBe(picks.find((pick) => pick.current).picture);
  const guest = await (await fetch(url("/accounts/demo-guest"))).json();
  expect(guest.profiles[0].picture).toBe("/demo/avatars/sam.webp");
});

test("admin, account and casting reads describe the same sample household", async () => {
  const fetch = transport();
  for (const path of [
    "/account",
    "/account/apps",
    "/accounts/demo-account",
    "/profiles/demo-riley/limits",
    "/profiles/demo-riley/sees",
    "/server/settings",
    "/server/backups",
    "/libraries/movies",
    "/live/lineup",
    "/live/rules",
    "/activity/history",
  ]) {
    const response = await fetch(url(path));
    expect(response.status, path).toBe(200);
    expect(await response.json()).toBeTruthy();
  }
  const { devices } = await (await fetch(url("/cast/devices"))).json();
  const added = await (await fetch(url("/network/devices"))).json();
  expect(devices.map((device) => device.protocol)).toEqual(["cast", "airplay"]);
  expect(added.map((device) => device.device)).toEqual(devices.map((device) => device.id));
});

test("the demo refuses unimplemented server mutations", async () => {
  const response = await transport()(url("/server/settings"), { method: "PUT", body: "{}" });
  expect(response.status).toBe(403);
});

test("Alex can schedule and cancel a guide airing and play the completed sample", async () => {
  const clock = createDemoClock();
  const fetch = transport(clock);
  const get = async (path: string) => (await fetch(url(path))).json();
  const send = (path: string, method: string, body?: object) =>
    fetch(url(path), { method, body: body && JSON.stringify(body) });

  const before = await get("/live/schedule");
  const guide = await get(`/live/guide?from=${clock.startedAt}&to=${clock.startedAt + 7_200_000}`);
  const { channel, programs } = guide.rows[0];
  const airing = programs.find(
    ({ start }) => start > clock.startedAt && !before.items.some((recording) => recording.program_start === start),
  );
  expect(airing).toBeDefined();
  const made = await send("/live/rules", "POST", {
    kind: "program",
    channel: channel.id,
    start: airing.start,
    library: "shows",
  });
  expect(made.status).toBe(201);
  const rule = await made.json();
  const coming = (await get("/live/schedule")).items.find((item) => item.rule === rule.id);
  expect(coming).toMatchObject({ title: airing.title, program_start: airing.start, state: "scheduled" });
  expect((await send(`/live/rules/${rule.id}`, "DELETE")).status).toBe(204);
  expect(await get("/live/schedule")).toEqual(before);

  const sample = (await get("/live/recordings")).items[0];
  const playback = await send("/play", "POST", { work: sample.work, copy: sample.copy, start_ms: 0 });
  expect(playback.status).toBe(200);
  expect(await playback.json()).toMatchObject({ copy: sample.copy, url: "/demo/media/llama-drama-720p.mp4" });
});

test("a recording that has ended is deleted only when that's asked, as on a server", async () => {
  const fetch = transport(createDemoClock());
  const listed = async () => (await (await fetch(url("/live/recordings"))).json()).items;
  const [recorded] = await listed();
  const refused = await fetch(url(`/live/recordings/${recorded.id}`), { method: "DELETE" });
  expect(refused.status).toBe(422);
  expect((await refused.json()).details.reason).toBe("recording_ended");
  expect(await listed()).toContainEqual(recorded);
  expect((await fetch(url(`/live/recordings/${recorded.id}?ended=true`), { method: "DELETE" })).status).toBe(200);
  expect((await listed()).map((r: { id: string }) => r.id)).not.toContain(recorded.id);
});

test("a one-off's rule goes with its recording, as on a server, and a series' stays", async () => {
  await timed(async () => {
    const { get, change, record, scheduled } = recorderVisit();
    const rules = async () => ids((await get("/live/rules")).items);
    const [series] = await scheduled("demo-recording-rule");
    await change("/live/recordings/" + series.id, "DELETE");
    const once = await record("program", nextMarathon);
    expect(await rules()).toContain(once.id);
    const [airing] = await scheduled(once.id);
    await change("/live/recordings/" + airing.id, "DELETE");
    expect(await rules()).toEqual(["demo-recording-rule"]);
    expect(ids((await get("/live/schedule")).items)).not.toContain(airing.id);
  }, atFive);
});

test("the sample series' airing is always one still to come", async () => {
  const fetch = transport(createDemoClock());
  const schedule = async () => (await (await fetch(url("/live/schedule"))).json()).items;
  const [first] = await schedule();
  expect(first.start).toBeGreaterThan(Date.now());
  setSystemTime(new Date(first.stop + 60_000));
  try {
    const [next] = await schedule();
    expect(next.start).toBeGreaterThan(first.stop);
    expect(next.rule).toBe(first.rule);
  } finally {
    setSystemTime();
  }
});

test("the sample rule follows the guide even if the clock goes back since the first visit", async () => {
  const clock = createDemoClock(new Date(Date.now() + 86400000));
  const { get } = libraryVisit(clock);
  const first = (await get("/live/schedule")).items[0];
  expect(first.start).toBeLessThanOrEqual(Date.now() + 90 * 60000);
});

test("a skipped airing recorded again is listed once, and undoing the skip keeps that recording", async () => {
  const fetch = transport(createDemoClock());
  const send = (path: string, method: string, body?: object) =>
    fetch(url(path), { method, body: body && JSON.stringify(body) });
  const schedule = async () => (await (await fetch(url("/live/schedule"))).json()).items;
  const [airing] = await schedule();
  expect((await send(`/live/recordings/${airing.id}`, "DELETE")).status).toBe(200);
  const rule = { kind: "program", channel: airing.channel, start: airing.program_start, library: "shows" };
  const once = await (await send("/live/rules", "POST", rule)).json();
  expect(once.kind).toBe("program");
  const [again] = await schedule();
  expect(again).toMatchObject({ rule: once.id, program_start: airing.program_start });
  const restored = await send(`/live/recordings/${airing.id}/restore`, "POST");
  expect(restored.status).toBe(200);
  expect((await restored.json()).recording.id).toBe(again.id);
  const same = (await schedule()).filter((r: { program_start: number }) => r.program_start === airing.program_start);
  expect(same).toEqual([again]);
});

test("a playlist can be made and reordered, and its queue follows playback", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const send = (path: string, method: string, body?: object) =>
    fetch(url(path), { method, body: body && JSON.stringify(body) });
  const made = await send("/playlists", "POST", { title: "Demo night", works: ["coffee-run", "charge"] });
  expect(made.status).toBe(201);
  const { id } = await made.json();
  const path = `/playlists/${id}/entries`;
  const {
    items: [spring],
  } = await (await send(path, "POST", { works: ["spring"] })).json();
  const {
    items: [coffee],
  } = await get(path);
  expect((await send(`${path}/${spring.id}/position`, "PUT", { after: coffee.id })).status).toBe(204);
  expect((await get(path)).items.map(({ work }) => work.id)).toEqual(["coffee-run", "spring", "charge"]);
  expect((await get("/works/spring/playlists")).playlists).toContain(id);

  const play = async (body: object) => (await send("/play", "POST", body)).json();
  const first = await play({ work: "coffee-run", from: { kind: "playlist", id, at: 0 } });
  const queue = `/playback/${first.session}/queue`;
  expect((await get(queue)).source.next.map(({ work }) => work)).toEqual(["spring", "charge"]);
  const added = await (await send(queue, "POST", { works: ["sintel"], at: "next" })).json();
  const manual = added.next[0];
  const second = await play({ work: manual.work, replaces: first.session, entry: manual.id });
  const next = await (await send(`/playback/${second.session}/report`, "POST", { position_ms: 95_000 })).json();
  expect(next.next).toMatchObject({ entry: { work: "spring" }, from_source: true });
  const third = await play({ work: "spring", replaces: second.session, entry: next.next.entry.id });
  expect((await get(`/playback/${third.session}/queue`)).source.next.map(({ work }) => work)).toEqual(["charge"]);

  // Undo of a title removed puts it back between the entries it was between, or before the one left of them.
  const thirds = `/playback/${third.session}/queue`;
  const { next: waiting } = await (await send(thirds, "POST", { works: ["sintel", "wing-it"], at: "last" })).json();
  const [before, after] = waiting.map(({ id }) => id);
  const place = async (at: string, place: object) =>
    (await (await send(thirds, "POST", { works: ["charge"], at, place })).json()).next?.map(({ work }) => work);
  expect(await place("last", { after: before, before: after })).toEqual(["sintel", "charge", "wing-it"]);
  expect(await place("last", { after: "gone", before: after })).toEqual(["sintel", "charge", "charge", "wing-it"]);
  expect(await place("next", { after: before })).toBeUndefined();

  const seed = await play({ work: "coffee-run", from: { kind: "playlist", id: "demo-animation", at: 0 } });
  expect((await get(`/playback/${seed.session}/queue`)).source.next[0].work).toBe("wing-it");

  // Up next saved without a name is named for today, numbered when made again; an empty Up next isn't saved.
  const seeded = `/playback/${seed.session}/queue`;
  expect((await send(`${seeded}/playlist`, "POST")).status).toBe(422);
  await send(seeded, "POST", { works: ["sintel", "charge"] });
  setSystemTime(new Date(2026, 11, 11, 12));
  try {
    expect((await (await send(`${seeded}/playlist`, "POST")).json()).title).toBe("Up next, Friday");
    expect((await (await send(`${seeded}/playlist`, "POST")).json()).title).toBe("Up next, Friday 2");
  } finally {
    setSystemTime();
  }
});

test("Maya's birthday limits browsing and playback without exposing the birthday to Maya", async () => {
  setSystemTime(new Date(2026, 11, 7, 12));
  try {
    const clock = createDemoClock();
    const fetch = transport(clock);
    const get = async (path: string) => (await fetch(url(path))).json();
    const post = (path: string, body: object) => fetch(url(path), { method: "POST", body: JSON.stringify(body) });
    const maya = "demo-jamie";
    const limits = await get(`/profiles/${maya}/limits`);
    expect(limits.limits.age).toEqual({ how: "birthday", month: 12, year: 2018 });
    expect(profileAge(maya, clock.birthday, { month: 11, year: 2027 })).toBe(8);
    expect(profileAge(maya, clock.birthday, { month: 12, year: 2027 })).toBe(9);
    expect(profileAge(maya, clock.birthday, { month: 12, year: 2039 })).toBeNull();
    expect(await get(`/profiles/${maya}/sees`)).toMatchObject({ name: "Maya", works: 9, of: 17 });
    expect((await get(`/profiles/${maya}/sees/check?q=sprite`)).items[0]).toMatchObject({
      id: "sprite-fright",
      sees: false,
    });
    expect((await post("/auth/switch", { profile: maya })).status).toBe(200);
    expect((await fetch(url(`/profiles/${maya}/limits`))).status).toBe(404);
    expect((await get("/works/spring/related?limit=2")).items.map(({ id }) => id)).toEqual([
      "singularity",
      "big-buck-bunny",
    ]);
    expect((await get("/libraries/movies/works")).items.map(({ id }) => id)).toEqual([
      "big-buck-bunny",
      "coffee-run",
      "the-daily-dweebs",
      "glass-half",
      "singularity",
      "spring",
      "wing-it",
    ]);
    expect((await get("/home")).featured.map(({ work }) => work.id)).toEqual([
      "wing-it",
      "caminandes",
      "singularity",
      "short-takes",
      "spring",
      "big-buck-bunny",
    ]);
    expect((await get("/search?q=sprite")).titles).toEqual([]);
    expect((await get("/collections/demo-open-movies")).count).toBe(7);
    expect((await get("/playlists/demo-animation/entries")).items).toHaveLength(10);
    expect((await fetch(url("/works/sprite-fright"))).status).toBe(404);
    expect((await fetch(url("/people/ian-hubert"))).status).toBe(404);
    expect((await post("/play", { work: "tears-of-steel" })).status).toBe(404);
    expect((await post("/play", { work: "llamigos" })).status).toBe(200);
    expect((await fetch(url("/live/groups"))).status).toBe(403);
    expect((await post("/auth/switch", { profile: "demo-profile" })).status).toBe(200);
    expect((await get("/libraries/movies/works")).total).toBe(15);
  } finally {
    setSystemTime();
  }
});

test("a Play on the same device keeps Up next and says so once", async () => {
  const fetch = transport();
  const send = (path: string, body: object) => fetch(url(path), { method: "POST", body: JSON.stringify(body) });
  const play = async (body: object) => (await send("/play", { device: "laptop", ...body })).json();
  const first = await play({ work: "sintel" });
  await send(`/playback/${first.session}/queue`, { works: ["charge", "spring"] });
  const report = (session: string, state: string) => send(`/playback/${session}/report`, { state, position_ms: 1000 });
  const next = async ({ session }: { session: string }) =>
    (await (await fetch(url(`/playback/${session}/queue`))).json()).next.map(({ work }) => work);
  // The first hasn't ended: its queue is handed on, which isn't said.
  const second = await play({ work: "coffee-run" });
  expect(second.queue_kept).toBeUndefined();
  expect(await next(second)).toEqual(["charge", "spring"]);
  // Nor has one that plays on after it said it stopped.
  await report(second.session, "stopped");
  await report(second.session, "playing");
  const third = await play({ work: "wing-it" });
  expect(third.queue_kept).toBeUndefined();
  await report(third.session, "stopped");
  expect((await play({ work: "wing-it", device: "tv" })).queue_kept).toBeUndefined();
  const fourth = await play({ work: "sintel" });
  expect(fourth.queue_kept).toBe(2);
  expect(await next(fourth)).toEqual(["charge", "spring"]);
  // One of its own entries knows the queue.
  await report(fourth.session, "stopped");
  const entry = (await (await fetch(url(`/playback/${fourth.session}/queue`))).json()).next[0];
  const fifth = await play({ work: entry.work, entry: entry.id });
  expect(fifth.queue_kept).toBeUndefined();
  expect(await next(fifth)).toEqual(["spring"]);
  // Left while another quality of it gets ready: only the one heard says it stopped.
  await play({ work: entry.work, replaces: fifth.session, keep_previous: true });
  await report(fifth.session, "stopped");
  expect((await play({ work: "sintel" })).queue_kept).toBe(1);
});

test("a device's Up next is let go 15 minutes after its session ended", async () => {
  await timed(async (later) => {
    const { change, get } = libraryVisit();
    const leave = async () => {
      const { session } = await change("/play", "POST", { work: "sintel", device: "laptop" });
      await change(`/playback/${session}/queue`, "DELETE");
      await change(`/playback/${session}/queue`, "POST", { works: ["charge"] });
      await change(`/playback/${session}/report`, "POST", { state: "stopped", position_ms: 1000 });
    };
    await leave();
    later(14 * 60_000);
    expect((await change("/play", "POST", { work: "spring", device: "laptop" })).queue_kept).toBe(1);
    await leave();
    later(29 * 60_000);
    const { session, queue_kept } = await change("/play", "POST", { work: "spring", device: "laptop" });
    expect(queue_kept).toBeUndefined();
    expect((await get(`/playback/${session}/queue`)).next).toEqual([]);
  });
});

test("Alex can change Maya's age limit, which immediately changes what Maya can browse and play", async () => {
  const fetch = transport(createDemoClock());
  const get = async (path: string) => (await fetch(url(path))).json();
  const send = (path: string, method: string, body: object) => fetch(url(path), { method, body: JSON.stringify(body) });
  const maya = "demo-jamie";
  const path = `/profiles/${maya}/limits`;
  const original = (await get(path)).limits;
  expect((await send(path, "PUT", { ...original, age: { how: "age", age: 30 } })).status).toBe(422);
  const changed = await send(path, "PUT", { ...original, age: null });
  expect(changed.status).toBe(200);
  expect((await changed.json()).limits.age).toBeNull();
  expect((await get(`/profiles/${maya}/sees/check?q=sprite`)).items[0].sees).toBe(true);

  await send("/auth/switch", "POST", { profile: maya });
  expect((await get("/libraries/movies/works")).total).toBe(15);
  expect((await send("/play", "POST", { work: "sprite-fright" })).status).toBe(200);
  expect((await fetch(url("/live/groups"))).status).toBe(200);
  expect((await send(path, "PUT", { age: { how: "age", age: 8 } })).status).toBe(403);

  await send("/auth/switch", "POST", { profile: "demo-profile" });
  expect((await send(path, "PUT", { age: { how: "rating", country: "US", rating: "PG" } })).status).toBe(200);
  await send("/auth/switch", "POST", { profile: maya });
  expect((await get("/libraries/movies/works")).total).toBe(7);
  expect((await send("/play", "POST", { work: "sprite-fright" })).status).toBe(404);
  expect((await fetch(url("/live/groups"))).status).toBe(403);
});

test("a saved demo clock keeps history fixed while birthday limits advance", async () => {
  setSystemTime(new Date(2026, 11, 7, 12));
  try {
    const clock = createDemoClock();
    const snapshot = async (fetch: typeof globalThis.fetch) => {
      const get = async (path: string) => (await fetch(url(path))).json();
      return {
        log: (await get("/server/logs")).lines[0].time,
        history: (await get("/activity/history")).items[0].started,
        playlist: (await get("/playlists/demo-animation")).updated,
        account: (await get("/account")).created,
        birthday: (await get("/profiles/demo-jamie/limits")).limits.age,
      };
    };
    const before = await snapshot(transport(clock));
    expect(before.log).toBe(new Date(clock.startedAt - 42 * 60_000).toISOString());
    expect(before.history).toBe(new Date(clock.startedAt - 2 * 3_600_000).toISOString());

    setSystemTime(new Date(2027, 11, 1, 12));
    const reopened = transport(clock);
    expect(await snapshot(reopened)).toEqual(before);
    const sees = await (await reopened(url("/profiles/demo-jamie/sees"))).json();
    expect(sees.lines[1].text).toBe("Works rated for age 9 and under.");

    const fresh = await snapshot(transport(createDemoClock()));
    expect(fresh.birthday).toEqual({ how: "birthday", month: 12, year: 2019 });
    expect(fresh.history).not.toBe(before.history);
  } finally {
    setSystemTime();
  }
});

test("the expanded catalog supports browsing, genres and 720p playback", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const { featured, rows } = await get("/home");
  // The latest film, the latest show, the next film…, without Wing It! and
  // Big Buck Bunny (watched) or Caminandes (on Continue Watching).
  expect(featured.map(({ work }) => work.id)).toEqual([
    "singularity",
    "short-takes",
    "charge",
    "spring",
    "sprite-fright",
    "tears-of-steel",
  ]);
  const continuing = rows.find(({ kind }) => kind === "continue_watching").items;
  expect(continuing.map(({ id }) => id)).toEqual(["coffee-run", "sintel", "gran-dillama"]);
  expect(continuing.every(({ resume }) => resume.position_ms > 0)).toBe(true);
  expect(continuing[2].episode).toMatchObject({ show: "caminandes", season: 1, number: 2 });
  const { items, total } = await get("/libraries/movies/works");
  expect(items.map((work) => work.id)).toEqual([
    "agent-327",
    "big-buck-bunny",
    "charge",
    "coffee-run",
    "cosmos-laundromat",
    "the-daily-dweebs",
    "elephants-dream",
    "glass-half",
    "hero",
    "singularity",
    "sintel",
    "spring",
    "sprite-fright",
    "tears-of-steel",
    "wing-it",
  ]);
  expect(items.every((work) => work.listable && work.poster.address.includes(`/${work.id}-poster.`))).toBe(true);
  const agent = await get("/works/agent-327");
  expect(agent.poster.address).toEndWith("/media/agent-327-poster.webp");
  expect(agent.backdrop.address).toEndWith("/media/agent-327.jpg");
  expect(liveLineup).not.toContain("agent-327");
  expect((await get("/collections/demo-open-movies/works")).total).toBe(total);
  expect((await get("/libraries/movies/genres")).items).toContainEqual({ name: "Science Fiction", works: 4 });
  expect((await get("/libraries/movies/works?genre=Science+Fiction")).items.map((work) => work.id)).toEqual([
    "charge",
    "elephants-dream",
    "singularity",
    "tears-of-steel",
  ]);
  const season = await get("/shows/caminandes/seasons/1");
  expect(season.episodes.map((episode) => [episode.number, episode.id])).toEqual([
    [1, "llama-drama"],
    [2, "gran-dillama"],
    [3, "llamigos"],
    [4, "caminandes-episode-4"],
  ]);
  expect(season.episodes[3]).toMatchObject({ state: "to_air", available: false, copies: 0 });

  const play = await fetch(url("/play"), { method: "POST", body: JSON.stringify({ work: "tears-of-steel" }) });
  expect(play.status).toBe(200);
  expect((await play.json()).url).toEndWith("/media/tears-of-steel-720p.mp4");
});

test("casting a channel takes over local playback and channel stepping wraps", async () => {
  const device = "cast:demo-den";
  const channel = { id: "animation-shorts", name: "Animation Shorts", number: "101" };
  const started = { device, channel, session: "demo-cast" };
  const steps: { direction: string; from?: string | null }[] = [];
  const fetch = createTransport(
    assets,
    Promise.resolve(true),
    channelsOn({
      start: (id, channelId) => (id === device && channelId === channel.id ? started : undefined),
      step: (id, direction, from) => {
        steps.push({ direction, from });
        return id === device ? started : undefined;
      },
    }),
  );
  const post = (path: string, body: object) => fetch(url(path), { method: "POST", body: JSON.stringify(body) });
  const watching = await (await post(`/live/channels/${channel.id}/watch`, {})).json();
  const invalid = await post("/cast/channel", { device: "missing", channel: channel.id, replaces: watching.session });
  expect(invalid.status).toBe(404);
  expect((await post(`/live/sessions/${watching.session}/report`, { state: "playing" })).status).toBe(200);
  const cast = await post("/cast/channel", { device, channel: channel.id, replaces: watching.session });
  expect(await cast.json()).toEqual(started);
  expect((await post(`/live/sessions/${watching.session}/report`, { state: "playing" })).status).toBe(410);
  expect(await (await post("/cast/channel/step", { device, direction: "next" })).json()).toEqual(started);
  await post("/cast/channel/step", { device, direction: "next", from: "open-films" });
  expect(steps).toEqual([{ direction: "next" }, { direction: "next", from: "open-films" }]);
});

test("a shuffled list in the browser takes the place of the list its first title played from", async () => {
  const { change } = libraryVisit();
  const list = await change("/playlists", "POST", { title: "Friday", works: ["sintel", "spring", "charge"] });
  const from = { kind: "playlist", id: list.id, at: 0 };
  const { session } = await change("/play", "POST", { work: "sintel", device: "laptop", from });
  const queue = await change(`/playback/${session}/queue`, "POST", { works: ["charge", "gone", "spring"], at: "then" });
  expect(queue.next.map((entry) => entry.work)).toEqual(["charge", "spring"]);
  expect(queue.source).toBeNull();

  // Shuffled again: the second order takes the first one's place, also what was put back, and what was added stays.
  const queued = (body: object) => change(`/playback/${session}/queue`, "POST", body);
  await queued({ works: ["wing-it"], at: "last" });
  await change(`/playback/${session}/queue/${queue.next[0].id}`, "DELETE");
  await queued({ works: ["charge"], at: "last", from_list: [0] });
  const again = await queued({ works: ["spring", "charge"], at: "then" });
  expect(again.next.map((entry) => entry.work)).toEqual(["wing-it", "spring", "charge"]);

  // Undone too late: another list has taken its place since. What was added by hand comes back alone.
  const late = { at: "last", version: again.version - 1 };
  await expect(queued({ ...late, works: ["charge"], from_list: [0] })).rejects.toThrow();
  const undone = await queued({ ...late, works: ["charge", "wing-it"], from_list: [0] });
  expect(undone.next.map((entry) => entry.work)).toEqual(["wing-it", "spring", "charge", "wing-it"]);

  // Play in its own order takes the shuffled titles' place too; a film played alone leaves them.
  const film = await change("/play", "POST", { work: "sprite-fright", device: "laptop" });
  const kept = await queued({ works: ["agent-327"], at: "last" });
  expect(kept.session).toBe(film.session);
  expect(kept.next.map((entry) => entry.work)).toEqual(["wing-it", "spring", "charge", "wing-it", "agent-327"]);
  await expect(queued({ works: ["charge"], at: "then" })).rejects.toThrow();
  await change("/play", "POST", { work: "sintel", device: "laptop", from });
  const played = await queued({ works: [], at: "last" });
  expect(played.next.map((entry) => entry.work)).toEqual(["wing-it", "wing-it", "agent-327"]);
});

test("every title has an age rating and credits that link back to its work", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  for (const id of [...media.map(({ id }) => id), "caminandes"]) {
    const work = await get(`/works/${id}`);
    expect(work.content_rating).toMatch(/^(All ages|7\+|13\+|16\+)$/);
    if (work.kind !== "episode") {
      expect(work.logo.width).toBeGreaterThan(0);
      expect(work.logo.height).toBeGreaterThan(0);
      expect(["light", "dark"]).toContain(work.logo_tone);
    }
    expect(work.credits.length).toBeGreaterThan(0);
    for (const { person, name, role, character } of work.credits) {
      const detail = await get(`/people/${person}`);
      expect(detail.name).toBe(name);
      expect(detail.works.find(({ work }) => work.id === id)?.roles).toContainEqual({
        role,
        ...(character ? { character } : {}),
      });
    }
  }
  const search = await get("/search?q=hjalti+hjal");
  expect(search.people).toContainEqual({
    id: "hjalti-hjalmarsson",
    name: "Hjalti Hjálmarsson",
    role: "director",
    works: 8,
  });
  const tears = await get("/works/tears-of-steel");
  expect(tears.credits[0]).toMatchObject({ name: "Derek de Lint", role: "cast", character: "Old Thom" });
  expect(tears.copies[0].audio_tracks[0].language).toBe("eng");
  expect((await get("/works/tears-of-steel/fields")).fields).toContainEqual({
    field: "date",
    value: "2012-09-26",
    source: "local",
  });
  expect((await get("/works/sprite-fright/fields")).fields).toContainEqual({
    field: "content_rating",
    value: "16+",
    source: "generated",
  });
  expect((await get("/shows/caminandes")).content_rating).toBe("7+");
  // Every show says when it first aired, in the year its card has.
  for (const id of ["caminandes", "short-takes"]) {
    const show = await get(`/shows/${id}`);
    expect(show.first_aired).toStartWith(`${show.year}-`);
  }
  expect(tears.logo).toMatchObject({ address: "/demo/media/tears-of-steel-logo.png", width: 1024, height: 173 });
  expect(tears.logo_tone).toBe("light");
  expect((await get("/works/spring")).logo_tone).toBe("dark");
  expect((await get("/shows/caminandes")).logo.address).toBe("/demo/media/caminandes-logo.png");
  const artwork = await get("/works/tears-of-steel/artwork");
  expect(artwork.kinds.map(({ kind, options }) => [kind, options[0]?.address])).toEqual([
    ["poster", tears.poster.address],
    ["backdrop", tears.backdrop.address],
    ["logo", tears.logo.address],
  ]);
});

test("admin logs show sample activity and TMDB exposes only a masked key", async () => {
  const fetch = transport();
  const server = await (await fetch(url("/server/logs?area=live&level=warn"))).json();
  expect(server.lines.map((line) => line.level)).toEqual(["warn"]);
  expect(server.counts).toEqual({ all: 3, warnings: 1, errors: 0 });

  const transcoder = await (await fetch(url("/server/logs?log=transcoder&q=Coffee+Run"))).json();
  expect(transcoder.lines).toHaveLength(2);
  const request = transcoder.lines.find((line) => line.request)?.request;
  const requestLogs = await (await fetch(url(`/server/logs/requests/${request}`))).json();
  expect(new Set(requestLogs.lines.map((line) => line.log))).toEqual(new Set(["server", "transcoder"]));

  const { items } = await (await fetch(url("/connections"))).json();
  const tmdb = items.find((item) => item.integration === "tmdb");
  expect(tmdb).toMatchObject({
    secrets_set: ["api_key"],
    secret_endings: { api_key: "d3a0" },
    config: {},
    health: { state: "online" },
  });
});

test("a viewer marks a whole show, puts it back, and rates a work", async () => {
  const fetch = transport();
  const put = async (path: string, body: unknown) =>
    (await fetch(url(path), { method: "PUT", body: JSON.stringify(body) })).json();
  const before = (await (await fetch(url("/shows/caminandes"))).json()).watched;
  const marked = await put("/shows/caminandes/watched", { watched: true });
  expect(marked.episodes.length).toBeGreaterThan(0);
  expect(marked.episodes.every((episode: { watched: boolean }) => episode.watched)).toBe(true);
  await put("/shows/caminandes/seasons/1/watched", { restore: marked.undo });
  expect((await (await fetch(url("/shows/caminandes"))).json()).watched).toBe(before);

  expect(await put("/works/sintel/rating", { rating: 8 })).toEqual({ rating: 8, was_rating: null });
  expect((await (await fetch(url("/works/sintel"))).json()).rating).toBe(8);
  expect(await put("/works/sintel/rating", { rating: null })).toEqual({ rating: null, was_rating: 8 });
});

test("Open Movies honors collection, title, release and date-added order", async () => {
  const fetch = transport();
  const ordered = async (sort = "") => {
    const answer = await fetch(url(`/collections/demo-open-movies/works${sort && `?sort=${sort}`}`));
    const { items, total } = await answer.json();
    expect(total).toBe(15);
    return items.map(({ id }) => id);
  };
  expect((await ordered()).slice(0, 3)).toEqual(["coffee-run", "wing-it", "charge"]);
  const titles = await ordered("title");
  expect(titles.slice(0, 5)).toEqual(["agent-327", "big-buck-bunny", "charge", "coffee-run", "cosmos-laundromat"]);
  expect(titles[titles.indexOf("the-daily-dweebs") + 1]).toBe("elephants-dream");
  expect((await ordered("release")).slice(0, 3)).toEqual(["elephants-dream", "big-buck-bunny", "sintel"]);
  expect((await ordered("added")).slice(0, 3)).toEqual(["wing-it", "singularity", "charge"]);
});

test("a collection's artwork answers as the editor reads it", async () => {
  const artwork = await (await transport()(url("/collections/demo-open-movies/artwork"))).json();
  expect(artwork.poster.chosen).toBe("automatic");
  expect(artwork.backdrop.works).toEqual([]);
});

test("marks keep places, stale undos and bad ratings are refused, and ratings stay with their profile", async () => {
  const fetch = transport();
  const put = async (path: string, body: unknown) => fetch(url(path), { method: "PUT", body: JSON.stringify(body) });
  expect((await put("/shows/caminandes/watched", { restore: "gone" })).status).toBe(400);
  expect((await put("/works/sintel/watched", { restore: "gone" })).status).toBe(400);
  for (const rating of [0, 11, 2.5, undefined])
    expect((await put("/works/sintel/rating", { rating })).status).toBe(400);

  await put("/works/sintel/hidden", { hidden: true });
  await put("/works/sintel/watched", { watched: true });
  await put("/works/sintel/watched", { watched: false });
  const sintel = await (await fetch(url("/works/sintel"))).json();
  expect(sintel.resume.position_ms).toBe(302_000);

  await put("/works/sintel/rating", { rating: 6 });
  await fetch(url("/auth/switch"), { method: "POST", body: JSON.stringify({ profile: "demo-riley" }) });
  expect((await (await fetch(url("/works/sintel"))).json()).rating).toBeNull();
});

test("undo puts back only the mark, refuses what changed since, and leaves what it didn't cover", async () => {
  const fetch = transport();
  const put = async (path: string, body: unknown) => fetch(url(path), { method: "PUT", body: JSON.stringify(body) });
  const work = async (id: string) => (await fetch(url(`/works/${id}`))).json();

  const first = await (await put("/works/sintel/watched", { watched: true })).json();
  await put("/works/sintel/hidden", { hidden: true });
  expect((await put("/works/sintel/watched", { restore: first.undo })).status).toBe(200);
  const sintel = await work("sintel");
  expect(sintel.watched).toBe(false);
  expect(sintel.resume.position_ms).toBe(302_000);
  // Used once.
  expect((await put("/works/sintel/watched", { restore: first.undo })).status).toBe(400);

  const marked = await (await put("/works/sintel/watched", { watched: true })).json();
  await put("/works/sintel/watched", { watched: false });
  expect((await put("/works/sintel/watched", { restore: marked.undo })).status).toBe(400);

  // A token for one work leaves the show's other episodes as they are.
  const episode = await (await put("/works/gran-dillama/watched", { watched: true })).json();
  await put("/works/llama-drama/watched", { watched: true });
  const show = await (await put("/shows/caminandes/watched", { restore: episode.undo })).json();
  expect(show.episodes.find((mark: { id: string }) => mark.id === "llama-drama").watched).toBe(true);
  expect(show.episodes.find((mark: { id: string }) => mark.id === "gran-dillama").watched).toBe(false);

  for (const [path, body] of [
    ["/works/sintel/watched", {}],
    ["/works/sintel/watched", { restore: "" }],
    ["/shows/caminandes/watched", {}],
    ["/works/sintel/hidden", {}],
    ["/works/sintel/my-list", {}],
  ] as const) {
    const answer = await put(path, body);
    expect(answer.status).toBe(400);
    expect((await answer.json()).code).toBe("bad_request");
  }
});

test("the guide pages through every channel, by group, search, number and favorites", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const send = (method: string, path: string, body?: unknown) =>
    fetch(url(path), { method, body: body === undefined ? undefined : JSON.stringify(body) });
  const window = `from=${Date.now()}&to=${Date.now() + 3 * 3_600_000}`;

  const groups = await get("/live/groups");
  const all = groups.items.reduce((sum: number, group: { channels: number }) => sum + group.channels, 0);
  expect(groups.items.length).toBeGreaterThan(1);
  expect(all).toBeGreaterThanOrEqual(24);

  const first = await get(`/live/guide?${window}&limit=10`);
  expect(first.total).toBe(all);
  expect(first.rows.length).toBe(10);
  expect(first.rows.every((row: { programs: unknown[] }) => row.programs.length > 0)).toBe(true);
  const second = await get(`/live/guide?${window}&limit=10&cursor=${first.next}`);
  expect(second.rows[0].channel.id).not.toBe(first.rows[0].channel.id);

  const channels = await get("/live/channels");
  expect(channels.items).toHaveLength(all);
  for (const channel of channels.items) {
    expect(channel).toMatchObject({ logo: true, logo_plate: "panel" });
    const logo = new URL(`./public/channel-logos/${channel.id}.svg`, import.meta.url);
    expect(await Bun.file(logo).exists(), channel.name).toBe(true);
  }

  const group = groups.items[1];
  const grouped = await get(`/live/guide?${window}&group=${group.id}`);
  expect(grouped.total).toBe(group.channels);
  expect(grouped.next).toBeNull();

  const found = await get(`/live/channels?q=night`);
  expect(found.items.map((channel: { name: string }) => channel.name)).toContain("Night Owl");
  const place = await get(`/live/channels/place?number=${second.rows[0].channel.number}`);
  expect(place.place).toBe(10);

  const starred = second.rows[0].channel.id;
  await send("PUT", `/live/channels/${starred}/favorite`);
  const favorites = await get(`/live/guide?${window}&favorites=true`);
  expect(
    favorites.rows.map((row: { channel: { id: string; favorite: boolean } }) => [row.channel.id, row.channel.favorite]),
  ).toEqual([[starred, true]]);
  expect((await get("/live/groups")).favorites).toBe(1);
  await send("DELETE", `/live/channels/${starred}/favorite`);
  expect((await get("/live/groups")).favorites).toBe(0);

  const watching = await (await send("POST", `/live/channels/${starred}/watch`, {})).json();
  expect(watching.stream).toEndWith(`/live/${starred}.m3u8`);
  expect(watching.state.channel.id).toBe(starred);
  expect((await get(`/live/channels?recent=true`)).items[0].id).toBe(starred);
  expect(await get("/live/start")).toMatchObject({ groups: [groups.items[0].id], pinned: false, recent: true });
});

test("the guide's filters and stars answer as the server does", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const send = (method: string, path: string) => fetch(url(path), { method });
  const names = async (path: string) => (await get(path)).items.map((channel: { number: string }) => channel.number);

  // Favorites in channel order, starring twice changes nothing, and the answers carry no body.
  expect((await send("PUT", "/live/channels/pocket-pictures/favorite")).status).toBe(204);
  await send("PUT", "/live/channels/animation-shorts/favorite");
  await send("PUT", "/live/channels/pocket-pictures/favorite");
  expect(await names("/live/channels?favorites=true")).toEqual(["101", "305"]);
  expect((await get("/live/channels?favorites=false")).total).toBe((await get("/live/channels")).total);
  expect((await send("PUT", "/live/channels/no-such/favorite")).status).toBe(404);
  expect((await send("DELETE", "/live/channels/no-such/favorite")).status).toBe(204);

  // A number matches exactly.
  expect(await names("/live/channels?q=10")).toEqual([]);
  expect(await names("/live/channels?q=101")).toEqual(["101"]);

  expect((await fetch(url("/live/guide?from=0&to=400000000"))).status).toBe(422);
  const lineup = await get("/live/lineup?group=demo-family");
  expect(lineup.total).toBe(7);
  expect(lineup.items.every((c: { group: string; guide: string }) => c.group === "demo-family" && c.guide)).toBe(true);
  expect((await get("/live/lineup?state=no_guide")).total).toBe(0);
});

test("casting a channel puts it in Recently watched, and a step must say which way", async () => {
  const device = "cast:demo-den";
  const started = { device, channel: { id: "llama-land", name: "Llama Land", number: "203" }, session: "demo-cast" };
  const fetch = createTransport(
    assets,
    Promise.resolve(true),
    channelsOn({ start: () => started, step: () => started }),
  );
  const post = (path: string, body: object) => fetch(url(path), { method: "POST", body: JSON.stringify(body) });
  await post("/cast/channel", { device, channel: "llama-land" });
  expect((await (await fetch(url("/live/channels?recent=true"))).json()).items[0].id).toBe("llama-land");
  expect((await post("/cast/channel/step", { device, direction: "up" })).status).toBe(400);
});

test("a profile changes its own look and autoplay, which show wherever its profile does", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const patch = (id: string, body: unknown) =>
    fetch(url(`/profiles/${id}`), { method: "PATCH", body: JSON.stringify(body) });
  const me = (await get("/me")).profile;
  const page = "0b6f9a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";

  const changed = await patch(me.id, { appearance: { theme: "plum", order: { page, n: 1 } } });
  expect(changed.status).toBe(200);
  expect((await changed.json()).appearance).toEqual({ theme: "plum", fonts: "bosh", size: "standard" });
  expect(me.playing.autoplay).toBe(true);
  await patch(me.id, { appearance: { size: "larger" }, playing: { autoplay: false } });
  expect((await get("/me")).profile).toMatchObject({
    appearance: { theme: "plum", fonts: "bosh", size: "larger" },
    playing: { autoplay: false },
  });
  // An older choice from the same page that lands late leaves the later one standing.
  await patch(me.id, { appearance: { theme: "slate", order: { page, n: 3 } } });
  await patch(me.id, { appearance: { theme: "tide", fonts: "plain", order: { page, n: 2 } } });
  expect((await get("/me")).profile.appearance).toEqual({ theme: "slate", fonts: "plain", size: "larger" });
  expect((await get(`/profiles/${me.id}`)).appearance.theme).toBe("slate");

  const refused = await patch(me.id, { appearance: { theme: "neon" } });
  expect(refused.status).toBe(422);
  expect((await refused.json()).details.fields).toHaveProperty(["appearance.theme"]);
  const notMine = await patch("demo-riley", { appearance: { theme: "tide" } });
  expect(notMine.status).toBe(403);
  expect((await notMine.json()).details.reason).toBe("appearance_not_yours");
  expect((await (await patch("demo-riley", { playing: { autoplay: true } })).json()).details.reason).toBe(
    "playing_not_yours",
  );
  expect((await patch("demo-riley", { appearance: {} })).status).toBe(200);
  // The owner reaches the guest's profile as an administrator: there, but not theirs to choose for.
  expect((await (await patch("demo-sam", { appearance: { theme: "tide" } })).json()).details.reason).toBe(
    "appearance_not_yours",
  );
  expect((await patch("demo-nobody", { appearance: {} })).status).toBe(404);
  for (const shapeless of [
    { appearance: { colour: "tide" } },
    { appearance: "plum" },
    null,
    { playing: { autoplay: "yes" } },
  ]) {
    const answer = await patch(me.id, shapeless);
    expect(answer.status).toBe(422);
    expect((await answer.json()).details).toBeUndefined();
  }
  expect((await patch(me.id, { appearance: { theme: "tide", order: { page: "p", n: 1 } } })).status).toBe(422);
  expect((await fetch(url(`/profiles/${me.id}`), { method: "PATCH", body: "{" })).status).toBe(400);
  expect((await patch(me.id, { name: "Someone", subtitles: "always", audio_language: "fr" })).status).toBe(200);
  expect((await get("/me")).profile).toMatchObject({ name: "Someone", subtitles: "always", audio_language: "fr" });
  // Another member of the household doesn't reach the rest of it.
  await fetch(url("/auth/switch"), { method: "POST", body: JSON.stringify({ profile: "demo-riley" }) });
  const member = await patch(me.id, { appearance: {} });
  expect(member.status).toBe(403);
  expect((await member.json()).details.reason).toBe("not_yours");
});

test("Continue Watching follows the next episode on Home and in TV Shows", async () => {
  const { change, stop, episodeCards } = libraryVisit();
  await stop("gran-dillama", 100_000);
  for (const path of ["/home", "/libraries/shows/home"]) {
    expect(await episodeCards(path)).toMatchObject([{ id: "llamigos", episode: { next: true }, resume: null }]);
  }
  expect(await episodeCards("/libraries/movies/home")).toEqual([]);
  await change("/works/llamigos/hidden", "PUT", { hidden: true });
  expect(await episodeCards()).toEqual([]);
  await change("/works/llamigos/hidden", "PUT", { hidden: false });
  expect(await episodeCards()).toHaveLength(1);
  await stop("llamigos", 20_000);
  expect(await episodeCards()).toMatchObject([
    { id: "llamigos", episode: { next: false }, resume: { position_ms: 20_000 } },
  ]);
  await stop("llamigos", 100_000);
  expect(await episodeCards()).toEqual([]);
});

test("a rewatch stopped part way stays watched, and stands for its show while it's the last play", () =>
  timed(async (later) => {
    const { get, change, stop, episodeCards } = libraryVisit();
    await stop("gran-dillama", 100_000);
    expect(await episodeCards()).toMatchObject([{ id: "llamigos", episode: { next: true } }]);
    later(1000);
    await stop("gran-dillama", 20_000);
    expect(await episodeCards()).toMatchObject([
      { id: "gran-dillama", watched: true, episode: { next: false }, resume: { position_ms: 20_000 } },
    ]);
    // Another stopped part way since, then one finished: the show goes on from each.
    later(2000);
    await stop("llamigos", 30_000);
    expect(await episodeCards()).toMatchObject([{ id: "llamigos", resume: { position_ms: 30_000 } }]);
    later(3000);
    await stop("gran-dillama", 25_000);
    expect(await episodeCards()).toMatchObject([{ id: "gran-dillama", resume: { position_ms: 25_000 } }]);
    later(4000);
    await stop("llama-drama", 100_000);
    expect(await episodeCards()).toMatchObject([{ id: "llamigos" }]);
    // Caught up, with an old rewatch's place left: no card, and Play starts over.
    await stop("llamigos", 100_000);
    later(4100);
    await stop("llama-drama", 20_000);
    expect((await get("/shows/caminandes")).next).toMatchObject({ id: "llama-drama", why: "resume" });
    later(4200);
    await stop("gran-dillama", 100_000);
    expect(await episodeCards()).toEqual([]);
    expect((await get("/shows/caminandes")).next).toMatchObject({ id: "llama-drama", why: "caught_up", resume: null });

    // A movie: a play after its mark is resumed, and marking it again holds the place until Undo.
    await change("/works/sintel/watched", "PUT", { watched: true });
    expect((await get("/works/sintel")).resume).toBeNull();
    later(5000);
    await stop("sintel", 50_000);
    expect(await get("/works/sintel")).toMatchObject({ watched: true, resume: { position_ms: 50_000 } });
    later(6000);
    const { undo } = await change("/works/sintel/watched", "PUT", { watched: true });
    expect((await get("/works/sintel")).resume).toBeNull();
    await change("/works/sintel/watched", "PUT", { restore: undo });
    expect((await get("/works/sintel")).resume).toMatchObject({ position_ms: 50_000 });
  }));

test("a queue passes by an old rewatch's place, and resumes one left the first time, as the show's Play does", () =>
  timed(async (later) => {
    const { get, change, stop, episodeCards } = libraryVisit();
    /** Where the show's queue, begun at its first episode, starts its second. */
    const inTurn = async () => {
      const from = { kind: "show", id: "caminandes" };
      const { session } = await change("/play", "POST", { work: "llama-drama", from, start_ms: 0 });
      const entry = (await get(`/playback/${session}/queue`)).source.next[0];
      expect(entry.work).toBe("gran-dillama");
      return (await change("/play", "POST", { work: entry.work, entry: entry.id, replaces: session })).start_ms;
    };
    const next = async () => (await get("/shows/caminandes")).next;

    // Left the first time, then another finished: resumed by each, the last episode missed or not.
    await stop("gran-dillama", 20_000);
    later(1000);
    await stop("llama-drama", 100_000);
    expect(await next()).toMatchObject({ id: "gran-dillama", why: "resume", resume: { position_ms: 20_000 } });
    expect(await episodeCards()).toMatchObject([{ id: "gran-dillama", episode: { next: false } }]);
    expect(await inTurn()).toBe(20_000);

    // Seen, then part way through again: this viewing's place, until another is finished.
    later(2000);
    await stop("gran-dillama", 100_000);
    later(3000);
    await stop("gran-dillama", 30_000);
    expect(await inTurn()).toBe(30_000);
    later(4000);
    await stop("llama-drama", 100_000);
    expect(await get("/works/gran-dillama")).toMatchObject({ begins_in_turn: true, resume: { position_ms: 30_000 } });
    expect(await inTurn()).toBe(0);
    // Its own row still resumes it.
    expect((await change("/play", "POST", { work: "gran-dillama" })).start_ms).toBe(30_000);
  }));

test("caught up, the show's Play resumes its first episode left the first time, and says what's coming still", () =>
  timed(async (later) => {
    const { get, change, stop } = libraryVisit();
    await change("/works/llama-drama/watched", "PUT", { watched: false });
    await stop("llama-drama", 20_000);
    const { seasons } = await get("/shows/caminandes");
    const { episodes } = await get(`/shows/caminandes/seasons/${seasons[0].number}`);
    for (const [n, { id }] of episodes.filter((e) => e.id !== "llama-drama" && e.copies).entries()) {
      later(1000 * (n + 1));
      await stop(id, 10_000_000);
    }
    const { next } = await get("/shows/caminandes");
    expect(next).toMatchObject({ id: "llama-drama", why: "caught_up", resume: { position_ms: 20_000 } });
  }));

test("three titles autoplayed in a row ask whether anyone's still watching, until something is touched", async () => {
  const fetch = transport();
  const post = (path: string, body: object) => fetch(url(path), { method: "POST", body: JSON.stringify(body) });
  const play = async (autoplayed: boolean) =>
    (await (await post("/play", { work: "llama-drama", autoplayed })).json()) as {
      session: string;
      duration_ms: number;
    };
  const nearTheEnd = async (touched = false) => {
    const { session, duration_ms } = await play(true);
    const body = { state: "playing", position_ms: duration_ms - 5_000, touched, waits: [] };
    return (await (await post(`/playback/${session}/report`, body)).json()).next;
  };

  await play(false);
  expect(await nearTheEnd()).toMatchObject({ autoplay: true, still_watching: false });
  await nearTheEnd();
  expect(await nearTheEnd()).toMatchObject({ autoplay: false, still_watching: true });
  // A press during the next one starts the run again.
  expect(await nearTheEnd(true)).toMatchObject({ autoplay: true, still_watching: false });

  // With autoplay off, nothing plays on, so nothing asks.
  await fetch(url("/profiles/demo-profile"), {
    method: "PATCH",
    body: JSON.stringify({ playing: { autoplay: false } }),
  });
  for (let n = 0; n < 3; n++) await nearTheEnd();
  expect(await nearTheEnd()).toMatchObject({ autoplay: false, still_watching: false });
});

test("a film's seek previews come with its play answer and show as made on its page", async () => {
  const fetch = transport();
  const play = (work: string) =>
    fetch(url("/play"), { method: "POST", body: JSON.stringify({ work }) }).then((response) => response.json());
  expect((await play("spring")).previews).toEqual({
    interval_ms: 2000,
    width: 320,
    height: 180,
    columns: 10,
    rows: 10,
    count: 50,
    sheets: ["/demo/media/previews-720p/spring-2000-320-v1/0.jpg"],
  });
  expect((await play("charge")).previews).toBeNull();
  const { items } = await (await fetch(url("/works/spring/previews"))).json();
  expect(items).toEqual([{ copy: "spring-copy", file: "spring-file", state: "made", sheets: 1 }]);
});

test("each movie has five distinct related films in curated order", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  for (const movie of media.filter((film) => !film.episode)) {
    const { items } = await get(`/works/${movie.id}/related`);
    const ids = items.map((item) => item.id);
    expect(new Set(ids).size).toBe(5);
    expect(ids).toHaveLength(5);
    expect(ids).not.toContain(movie.id);
  }
  expect((await get("/works/tears-of-steel/related?limit=2")).items.map(({ id }) => id)).toEqual([
    "charge",
    "elephants-dream",
  ]);
  expect((await get("/works/caminandes/related")).items).toEqual([]);
});

test("Home's Because you watched follows the latest film watched, and a local library takes requests", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const put = async (path: string, body: unknown) => fetch(url(path), { method: "PUT", body: JSON.stringify(body) });
  const because = async () =>
    ((await get("/home")).rows as components["schemas"]["HomeRow"][]).find(
      ({ kind }) => kind === "because_you_watched",
    );
  expect((await because())?.from).toBe("wing-it");
  await put("/works/sintel/watched", { watched: true });
  const row = await because();
  expect(row?.title).toBe("Because you watched Sintel");
  // Not what the carousel features, nor what's watched.
  expect(row?.items.map(({ id }) => id)).toEqual(["hero", "cosmos-laundromat", "elephants-dream"]);
  expect(await get("/requests/options")).toMatchObject({ may: true, not_here: "off", requests: true });
  expect((await get("/requests/rows")).rows).toEqual([]);
  expect((await fetch(url("/requests/rows/trending"))).status).toBe(404);
});

test("Home's Coming soon has the show's next episode while the profile follows it", async () => {
  const clock = createDemoClock(new Date(2026, 11, 19, 12));
  const fetch = transport(clock);
  const get = async (path: string) => (await fetch(url(path))).json();
  const coming = async () =>
    ((await get("/home")).rows as components["schemas"]["HomeRow"][]).find(({ kind }) => kind === "coming_soon");
  // An episode watched: the show is followed, and its next airs five days on.
  const row = await coming();
  expect(row?.episodes).toMatchObject([
    { id: "caminandes-episode-4", show: { id: "caminandes" }, season: 1, number: 4, airs: "2026-12-24" },
  ]);
  // Its season lists it, yet to air.
  const season = await get("/shows/caminandes/seasons/1");
  expect(season.episodes.at(-1)).toMatchObject({ id: "caminandes-episode-4", date: "2026-12-24", state: "to_air" });
});

test("a demo letter jump and its earlier page cover the same filtered library", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url("/libraries/movies/" + path))).json();
  expect(await get("letters?sort=duration")).toEqual([]);
  const stops = await get("letters?genre=Science+Fiction");
  expect(stops).toContainEqual({ value: "E", count: 1 });
  expect(stops).toContainEqual({ value: "A", count: 0 });
  const page = await get("works?genre=Science+Fiction&from=E&include_stops=true");
  expect(page.stops).toEqual(stops);
  expect(page.items[0].id).toBe("elephants-dream");
  const earlier = await get("works?genre=Science+Fiction&before=" + page.previous);
  expect(earlier.stops).toBeUndefined();
  expect(earlier.items[0].id).toBe("charge");
  expect(earlier.items.length + page.items.length).toBe(page.total);
});

test("notification history filters unread entries and marks one or through a cutoff", async () => {
  const fetch = transport(createDemoClock());
  const page = async (query = ""): Promise<components["schemas"]["Page"]> =>
    (await fetch(url("/notifications" + query))).json();
  const mark = async (body: components["schemas"]["ReadChange"]) =>
    (await fetch(url("/notifications/read"), { method: "POST", body: JSON.stringify(body) })).status;
  const initial = await page();
  expect(initial.unread).toBe(2);
  for (const item of initial.items) expect((await fetch(url(item.link))).status).toBe(200);
  // As the server words them: the headline, then what it's about.
  const { story: words, episodesOf_one, episode } = locale.notifications;
  expect(initial.items.map(({ title, body }) => [title, body])).toEqual([
    [words.list_available, "Wing It!"],
    [episodesOf_one.replace("{{show}}", "Caminandes"), episode.replace("{{season}}", "1").replace("{{number}}", "3")],
    [words.list_available, "Charge"],
    [words.list_available, "Spring"],
  ]);
  const listed = (await (await fetch(url("/my-list"))).json()).items.map((work: { id: string }) => work.id);
  expect(listed).toEqual(["wing-it", "charge", "spring"]);
  expect(await mark({ ids: [], read: true })).toBe(400);
  expect(await mark({ through: initial.cutoff - 1, read: true })).toBe(204);
  const newest = initial.items[0]!;
  expect((await page("?unread=true")).items).toEqual([newest]);
  expect(await mark({ ids: [newest.id], read: true })).toBe(204);
  expect((await page()).unread).toBe(0);
  await mark({ ids: [newest.id], read: false });
  expect((await page()).unread).toBe(1);
  expect(await mark({ through: initial.cutoff, read: false })).toBe(400);
  await mark({ through: initial.cutoff, read: true });
  expect((await page("?unread=true")).items).toEqual([]);
  await fetch(url("/auth/switch"), { method: "POST", body: JSON.stringify({ profile: "demo-jamie" }) });
  const child = await page();
  expect(child.items.length).toBeLessThan(initial.items.length);
  for (const item of child.items) expect((await fetch(url(item.link))).status).toBe(200);
});

test("an explicit follow overrides My List and watching until undone", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const put = async (action: string, body: object) =>
    (await fetch(url("/works/caminandes/" + action), { method: "PUT", body: JSON.stringify(body) })).json();
  const follows = async (expected: boolean) => {
    expect((await get("/works/caminandes")).following).toBe(expected);
    expect((await get("/shows/caminandes")).following).toBe(expected);
    expect((await get("/home")).rows.some((row: components["schemas"]["HomeRow"]) => row.kind === "coming_soon")).toBe(
      expected,
    );
  };
  await follows(true);
  const stop = await put("follow", { following: false });
  expect(stop.was_following).toBeNull();
  await follows(false);
  await put("follow", { following: stop.was_following });
  await follows(true);
  await fetch(url("/auth/switch"), { method: "POST", body: JSON.stringify({ profile: "demo-riley" }) });
  await follows(false);
  await put("my-list", { listed: true });
  await follows(true);
  await put("follow", { following: false });
  await follows(false);
  expect((await put("follow", { following: true })).was_following).toBe(false);
  await put("my-list", { listed: false });
  await follows(true);
  await put("follow", { following: null });
  await follows(false);
});

test("Alex can edit movie and show labels, which stay private to the main profile", async () => {
  const fetch = transport();
  const get = async (path: string) => (await fetch(url(path))).json();
  const put = (id: string, labels: string[]) =>
    fetch(url("/works/" + id + "/labels"), { method: "PUT", body: JSON.stringify({ labels }) });
  expect((await get("/works/spring")).labels).toEqual(["Family night"]);
  // Counted once spellings of the same label are one.
  const most = Array.from({ length: 50 }, (_, index) => "label " + index);
  expect((await (await put("spring", [...most, "Label 0"])).json()).items).toEqual(most);
  expect(await (await put("spring", [" Festival ", "festival"])).json()).toEqual({ items: ["Festival"] });
  expect((await put("caminandes", [])).status).toBe(200);
  expect((await get("/shows/caminandes")).labels).toEqual([]);
  expect((await get("/labels")).items).toEqual(["Festival", "Shorts"]);
  for (const refused of [[" "], ["two\nlines"], Array.from({ length: 51 }, (_, index) => "label " + index)]) {
    const answer = await put("spring", refused);
    expect(answer.status).toBe(422);
    expect((await answer.json()).details.fields.labels).toBeTruthy();
  }
  await fetch(url("/auth/switch"), { method: "POST", body: JSON.stringify({ profile: "demo-riley" }) });
  expect((await get("/works/spring")).labels).toBeUndefined();
  expect((await fetch(url("/labels"))).status).toBe(403);
  expect((await put("spring", [])).status).toBe(403);
});

test("an open visit picks up limit and label changes saved by another tab", async () => {
  await withStorage(new Map(), async () => {
    const alex = libraryVisit(),
      maya = libraryVisit();
    await maya.switchTo("demo-jamie");
    const path = "/profiles/demo-jamie/limits";
    await alex.change(path, "PUT", { ...(await alex.get(path)).limits, hidden: ["Family night"] });
    expect((await maya.send("/works/spring")).status).toBe(404);
    await alex.change("/works/spring/labels", "PUT", { labels: [] });
    expect((await maya.send("/works/spring")).status).toBe(200);
  });
});

test("a visit saved before the sample films has them put in My List once", async () => {
  const kept = new Map([[demoStorageKey, JSON.stringify({ watch: {}, list: ["sintel", "spring"] })]]);
  await withStorage(kept, async () => {
    const state = load(ownerId);
    expect(state.list).toEqual(["sintel", "spring", "wing-it", "charge"]);
    state.list = ["sintel"];
    save(state, ownerId);
    expect(load(ownerId).list).toEqual(["sintel"]);
  });
});

function libraryVisit(clock?: DemoClock) {
  const fetch = transport(clock);
  const send = (path: string, method = "GET", body?: object) =>
    fetch(url(path), { method, body: JSON.stringify(body) });
  const get = async (path: string) => (await send(path)).json();
  const change = async (path: string, method: string, body?: object) => {
    const response = await send(path, method, body);
    expect(response.ok).toBe(true);
    return response.status === 204 ? null : response.json();
  };
  const switchTo = (profile: string) => change("/auth/switch", "POST", { profile });
  /** Plays `work` and stops it at `position_ms`. */
  const stop = async (work: string, position_ms: number) => {
    const { session } = await change("/play", "POST", { work });
    await change(`/playback/${session}/report`, "POST", { state: "stopped", position_ms });
  };
  /** The shows' cards in Continue Watching. */
  const episodeCards = async (path = "/home") => {
    const { rows } = await get(path);
    return rows.find(({ kind }) => kind === "continue_watching").items.filter((item) => item.episode);
  };
  return { send, get, change, switchTo, stop, episodeCards, moving: fetch.moving };
}

test("manual collection order, membership and pinned rows stay together", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  const base = "/libraries/movies/collections";
  const { id } = await change(base, "POST", {
    title: "Weekend",
    works: ["spring", "charge"],
    on_home: true,
    on_library_home: true,
  });
  const path = "/collections/" + id;
  expect((await change(path + "/works", "POST", { works: ["spring", "sintel"] })).added).toBe(1);
  await change(path + "/works/sintel/position", "PUT", { index: 0 });
  await change(path + "/works/spring/position", "PUT", { after: "charge" });
  await change(path, "PATCH", { title: "Favorites" });
  expect((await get(path + "/works")).items.map((w: { id: string }) => w.id)).toEqual(["sintel", "charge", "spring"]);
  expect((await get("/works/spring/collections")).at(-1).title).toBe("Favorites");
  for (const place of ["/home", "/libraries/movies/home"]) {
    expect((await get(place)).rows).toContainEqual(expect.objectContaining({ title: "Favorites", collection: id }));
  }
  await change("/rows/home", "PUT", { collections: ["demo-open-movies", id] });
  expect((await get(path)).made.home_row).toBe(2);
  await change("/libraries/movies/rows", "PUT", { collections: [] });
  expect((await get(path)).made.library_row).toBeNull();
  const ordered = await change("/libraries/order", "PUT", { libraries: ["shows", "movies"] });
  expect(ordered).toEqual(await get("/libraries"));
  await switchTo("demo-jamie");
  expect((await get("/libraries")).items[0].id).toBe("shows");
  expect((await get(path)).count).toBe(1);
  expect((await get(path)).made).toBeUndefined();
  expect((await send(path, "DELETE")).status).toBe(403);
  await switchTo(ownerId);
  await change(path + "/works/spring", "DELETE");
  await switchTo("demo-jamie");
  expect((await send(path)).status).toBe(404);
  expect((await get(base)).items).toHaveLength(1);
  await switchTo(ownerId);
  await change(path, "DELETE");
  expect((await get("/rows/home")).items).toHaveLength(1);
  expect((await send(path)).status).toBe(404);
});

test("library access and hidden labels win over shown labels, across edits and profile switches", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  const maya = "demo-jamie",
    path = "/profiles/" + maya;
  const limits = (await get(path + "/limits")).limits;
  await change(path + "/limits", "PUT", {
    ...limits,
    libraries: ["movies"],
    hidden: ["shorts"],
    shown: ["Family night"],
    show: "instead",
  });
  await change("/works/charge/labels", "PUT", { labels: ["Family night"] });
  expect((await get(path + "/sees")).works).toBe(2);
  await switchTo(maya);
  expect((await get("/libraries")).items.map((l: { id: string }) => l.id)).toEqual(["movies"]);
  expect((await get("/collections/demo-open-movies")).count).toBe(2);
  expect((await get("/notifications")).items).toHaveLength(2);
  expect((await get("/search?q=wing")).titles).toEqual([]);
  expect((await send("/shows/caminandes")).status).toBe(404);
  expect((await send("/play", "POST", { work: "llama-drama" })).status).toBe(404);
  expect((await send("/play", "POST", { work: "charge" })).status).toBe(200);
  await switchTo(ownerId);
  await change("/works/charge/labels", "PUT", { labels: ["Family night", "Shorts"] });
  expect((await get(path + "/sees/check?q=charge")).items[0].sees).toBe(false);
  await switchTo(maya);
  expect((await send("/works/charge")).status).toBe(404);
  expect((await get("/collections/demo-open-movies")).count).toBe(1);
  expect((await get("/conversions")).downloads).toEqual([]);
});

test("local matches replace metadata but keep the media, field overrides and artwork can be reverted", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  const path = "/works/spring";
  const candidate = (await get("/metadata/candidates?title=charge")).items[0];
  await change(path + "/match", "POST", { provider: candidate.provider, id: candidate.id });
  expect((await get(path)).title).toBe("Charge");
  expect(
    (await get("/profiles/demo-jamie/sees/check?q=charge")).items.find((w: { id: string }) => w.id === "spring").year,
  ).toBe(candidate.year);
  expect((await get(path)).copies[0].id).toBe("spring-copy");
  await change(path + "/fields", "PATCH", { set: { title: "Evening", genres: ["Adventure"] } });
  expect((await get("/search?q=evening")).titles[0].id).toBe("spring");
  await change(path + "/fields", "PATCH", { revert: ["title"] });
  expect((await get(path)).title).toBe("Charge");
  await change(path + "/match", "POST", { provider: "local", id: "spring" });
  const options = (await get(path + "/artwork")).kinds[0].options;
  await change(path + "/artwork", "PATCH", { choose: { poster: options[1].id } });
  expect((await get(path)).poster.address).toBe(options[1].address);
  await change(path + "/artwork", "PATCH", { choose: { poster: null } });
  expect((await get(path)).poster.address).toBe(options[0].address);
  await switchTo("demo-riley");
  expect((await send(path + "/fields", "PATCH", { set: { title: "Oops" } })).status).toBe(403);
  expect((await get(path)).genres).toEqual(["Adventure"]);
});

test("hidden episode labels filter playback without renumbering the season", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  const path = "/profiles/demo-jamie/limits";
  await change(path, "PUT", { ...(await get(path)).limits, hidden: ["Skip"] });
  await change("/works/llama-drama/labels", "PUT", { labels: ["Skip"] });
  await switchTo("demo-jamie");
  expect((await send("/play", "POST", { work: "llama-drama" })).status).toBe(404);
  expect((await get("/shows/caminandes/seasons/1")).episodes.map((e: { number: number }) => e.number)).toEqual([
    2, 3, 4,
  ]);
  await switchTo(ownerId);
  await change("/works/llama-drama/labels", "PUT", { labels: [] });
  await switchTo("demo-jamie");
  expect((await send("/play", "POST", { work: "llama-drama" })).status).toBe(200);
});

type Listed = { id: string; title: string };
const ids = (items: Listed[]) => items.map(({ id }) => id);
const mayaLimits = "/profiles/demo-jamie/limits";

test("an edited rating is read as the server reads it, by name or by the number in it", async () => {
  const { get, change } = libraryVisit();
  const check = async () => (await get("/profiles/demo-jamie/sees/check?q=spring")).items[0];
  const rate = (rating: string | null) => change("/works/spring/fields", "PATCH", { set: { content_rating: rating } });
  for (const [rating, sees] of [
    ["G", true],
    ["Rated G", true],
    ["14A", false],
    ["pg", false],
    ["PG-13", false],
    ["TV-14", false],
    ["TV-7", true],
    ["Not rated", false],
    [null, false],
  ] as const) {
    await rate(rating);
    expect([rating, (await check()).sees]).toEqual([rating, sees]);
  }
  expect((await check()).reasons[0].text).toContain("isn’t rated");
  await change(mayaLimits, "PUT", {
    ...(await get(mayaLimits)).limits,
    age: { how: "rating", country: "US", rating: "PG-13" },
  });
  await rate("PG-13");
  expect((await check()).sees).toBe(true);
  // One known by name isn't unrated. One from another country with no number in it is.
  await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, unrated: true });
  await rate("R");
  expect((await check()).sees).toBe(false);
  await rate("TV-MA");
  expect((await check()).sees).toBe(true);
});

test("a show's PG is for younger viewers than a movie's, as the server's table has it", async () => {
  const { get, change } = libraryVisit();
  const sees = async (id: string) => {
    await change(`/works/${id}/fields`, "PATCH", { set: { content_rating: "PG" } });
    return (await get(`/profiles/demo-jamie/sees/check?q=${id}`)).items[0].sees;
  };
  expect([await sees("caminandes"), await sees("spring")]).toEqual([true, false]);
});

test("collections of one name share a row on Home, each title once, and keep their own in the library", async () => {
  const { get, change } = libraryVisit();
  const make = (works: string[]) =>
    change("/libraries/movies/collections", "POST", { title: "Weekend", works, on_home: true, on_library_home: true });
  await make(["spring", "charge"]);
  await make(["charge", "sintel"]);
  const rows = async (path: string) =>
    (await get(path)).rows
      .filter((row: Listed) => row.title === "Weekend")
      .map((row: { items: Listed[] }) => ids(row.items));
  expect(await rows("/home")).toEqual([["spring", "charge", "sintel"]]);
  expect(await rows("/libraries/movies/home")).toEqual([
    ["spring", "charge"],
    ["charge", "sintel"],
  ]);
  // Made by hand, they share no order, even sorted alike.
  for (const { id } of (await get("/rows/home")).items) await change(`/collections/${id}`, "PATCH", { sort: "title" });
  expect(await rows("/home")).toEqual([["charge", "spring", "sintel"]]);
});

test("search leaves accents and the words' order aside, for collections as for titles", async () => {
  const { get, change } = libraryVisit();
  const base = "/libraries/movies/collections";
  await change(base, "POST", { title: "Autumn Évenings", works: ["spring"] });
  const found = async (q: string) =>
    (await get(`${base}?q=${encodeURIComponent(q)}`)).items.map(({ title }: Listed) => title);
  expect(await found("evenings autumn")).toEqual(["Autumn Évenings"]);
  expect(await found("winter")).toEqual([]);
  expect((await get("/search?q=evening")).titles).toEqual((await get("/search?q=ÉVENING")).titles);
});

test("a collection asked for by itself, and every playlist, say how long they run", async () => {
  const { get } = libraryVisit();
  const { items } = await get("/libraries/movies/collections");
  expect(items[0].runtime_minutes).toBeUndefined();
  for (const list of ["/collections/demo-open-movies", "/playlists/demo-animation"])
    expect((await get(list)).runtime_minutes, list).toBeGreaterThan(0);
  const { items: playlists } = await get("/playlists");
  for (const list of playlists)
    expect(list.runtime_minutes, list.id).toBe((await get(`/playlists/${list.id}`)).runtime_minutes);
  expect(playlists[0].runtime_minutes).toBeGreaterThan(0);
});

test("collections sort by when they were made and last changed", async () => {
  const { get, change } = libraryVisit();
  const base = "/libraries/movies/collections";
  const names = async (sort: string) => (await get(`${base}?sort=${sort}`)).items.map(({ title }: Listed) => title);
  try {
    setSystemTime(new Date(2027, 0, 1));
    const { id } = await change(base, "POST", { title: "Weekend", works: [] });
    setSystemTime(new Date(2027, 0, 2));
    await change(base, "POST", { title: "Zebra", works: [] });
    expect(await names("added")).toEqual(["Zebra", "Weekend", "Open Movies"]);
    setSystemTime(new Date(2027, 0, 3));
    await change(`/collections/${id}/works`, "POST", { works: ["spring"] });
    expect(await names("updated")).toEqual(["Weekend", "Zebra", "Open Movies"]);
    expect(await names("title")).toEqual(["Open Movies", "Weekend", "Zebra"]);
    // What changes nothing doesn't count.
    setSystemTime(new Date(2027, 0, 4));
    const zebra = (await get(base + "?q=zebra")).items[0].id;
    await change(`/collections/${zebra}`, "PATCH", { title: "Zebra" });
    await change(`/collections/${zebra}/works`, "POST", { works: [] });
    expect(await names("updated")).toEqual(["Weekend", "Zebra", "Open Movies"]);
  } finally {
    setSystemTime();
  }
});

test("what Maya sees says each limit in the server's words and kinds", async () => {
  const { get, change } = libraryVisit();
  const lines = async (limits: object) => {
    await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, ...limits });
    return (await get("/profiles/demo-jamie/sees")).lines;
  };
  const streams = { kind: "playing", text: "3 streams at once." };
  expect(await lines({ libraries: ["movies"], hidden: [" Skip ", "skip"], shown: ["Shorts"] })).toEqual([
    { kind: "libraries", text: "Only Movies." },
    { kind: "age", text: "Works rated for age 8 and under." },
    { kind: "unrated", text: "No unrated works, unless a label shows them." },
    { kind: "hidden", text: "Never anything labeled Skip." },
    { kind: "shown", text: "Also works labeled Shorts, whatever their rating." },
    streams,
  ]);
  const rated = async (rating: string) => (await lines({ age: { how: "rating", country: "US", rating } }))[1].text;
  expect(await rated("G")).toBe("Works rated up to G in the US, for all ages.");
  expect(await rated("PG-13")).toBe("Works rated up to PG-13 in the US.");
  expect(await rated("R")).toBe("Works rated up to R in the US, about age 17.");
  // Without an age limit there's nothing for a shown label to get past.
  expect(await lines({ libraries: [], hidden: [], age: null })).toEqual([
    { kind: "libraries", text: "No library." },
    { kind: "age", text: "Every age rating." },
    { kind: "shown", text: "Labels set to show works past an age limit change nothing until one is set." },
    streams,
  ]);
  expect((await get("/profiles/demo-riley/sees")).lines).toEqual([
    { kind: "libraries", text: "Every library, and new ones as they're added." },
    { kind: "age", text: "Every age rating." },
    streams,
  ]);
});

test("a show's chosen artwork is the same for a profile that can't see its first episode", async () => {
  const { get, change, switchTo } = libraryVisit();
  const [poster] = (await get("/works/caminandes/artwork")).kinds;
  const frame = poster.options.find((option: { source: string }) => option.source === "generated");
  await change("/works/caminandes/artwork", "PATCH", { choose: { poster: frame.id } });
  await change("/works/llama-drama/labels", "PUT", { labels: ["Skip"] });
  await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, hidden: ["Skip"] });
  await switchTo("demo-jamie");
  expect((await get("/shows/caminandes")).poster.address).toBe(frame.address);
});

test("a renamed or rematched title is the same in Downloads, Activity, matching and recommendations", async () => {
  const { get, change } = libraryVisit(createDemoClock());
  const set = (id: string, title: string) => change(`/works/${id}/fields`, "PATCH", { set: { title } });
  await set("tears-of-steel", "Evening");
  await set("caminandes", "Koro");
  const named = (items: { work: string; title: string }[]) =>
    items.find(({ work }) => work === "tears-of-steel")?.title;
  expect(named((await get("/conversions")).downloads)).toBe("Evening");
  expect(named((await get("/activity/downloads")).items)).toBe("Evening");
  // No sample title holds the new name: they're all offered, for the original to be found again.
  expect(ids((await get("/metadata/candidates?title=Evening")).items)).toContain("tears-of-steel");
  expect(ids((await get("/metadata/candidates?title=spring")).items)).toEqual(["spring"]);
  expect((await get("/metadata/candidates?title=zzzz")).items).toEqual([]);
  await change("/works/spring/match", "POST", { provider: "local", id: "charge" });
  const related = async (id: string) => ids((await get(`/works/${id}/related?limit=5`)).items);
  expect(await related("spring")).toEqual(await related("charge"));
  // Sintel recommends Spring, which no file is any more.
  expect(await related("sintel")).not.toContain("spring");
  await change("/works/spring/match", "POST", { provider: "local", id: "sintel" });
  expect(await related("spring")).not.toContain("spring");
});

test("the sample episode switches mixes and sizes at the playhead with timed descriptions", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  const work = "llama-drama";
  const copy = (await get("/works/" + work)).copies[0];
  expect(copy.audio_tracks.map((t: { channels: number }) => t.channels)).toEqual([2, 1]);
  const play = (options: object) => change("/play", "POST", { work, device: "player", ...options });
  const original = await play({});
  expect(original.url).toEndWith("llama-drama-720p.mp4");
  expect(original.quality.offered).toEqual([{ id: "2m", kbps: 2000, lines: 480 }]);
  expect(original.markers[0]).toEqual({ kind: "intro", start_ms: 0, end_ms: original.chapters[1].start_ms });
  const start_ms = original.chapters[2].start_ms;
  const small = await play({ quality: "2m", start_ms, replaces: original.session });
  expect(small.url).toEndWith("llama-drama-480p.mp4");
  const mono = await play({
    replaces: small.session,
    quality: null,
    audio: copy.audio_tracks[1].id,
    subtitles: copy.subtitle_tracks[0].id,
    start_ms,
  });
  expect(mono).toMatchObject({
    audio: 2,
    quality: { playing: "2m" },
    start_ms: 27000,
    subtitles: { delivery: "beside", track: 3 },
  });
  expect(mono.url).toEndWith("llama-drama-480p-mono.mp4");
  const cues = await send(mono.subtitles.url.slice("/api/v1".length));
  expect(cues.headers.get("Content-Type")).toContain("text/vtt");
  expect(await cues.text()).toContain("00:00:27.000 --> 00:00:32.000");
  const back = await play({ replaces: mono.session, quality: "original", audio: 2, subtitles: null, start_ms: 31000 });
  expect(back.url).toEndWith("llama-drama-720p-mono.mp4");
  expect(back.subtitles).toBeNull();
  expect(back.start_ms).toBe(31000);
  const next = await play({ work: "gran-dillama", replaces: small.session, audio: 2, subtitles: 3 });
  expect(next).toMatchObject({
    audio: 1,
    original_only: true,
    subtitles: null,
    markers: [],
    chapters: [],
    quality: { offered: [], playing: "original" },
  });
  const path = "/profiles/demo-jamie/limits";
  await change(path, "PUT", { ...(await get(path)).limits, libraries: ["movies"] });
  await switchTo("demo-jamie");
  expect((await send("/demo/llama-drama.vtt")).status).toBe(404);
});

test("a profile's subtitles and quality for the sample episode stay chosen until it names others", async () => {
  await withStorage(new Map(), async () => {
    const { get, change, switchTo } = libraryVisit();
    const work = "llama-drama";
    const play = (options: object = {}) => change("/play", "POST", { work, device: "player", ...options });
    const page = async () => {
      const { audio, subtitles } = (await get("/works/" + work)).copies[0];
      return { audio, subtitles };
    };
    expect(await page()).toEqual({ audio: 1, subtitles: null });
    expect((await play()).reasons).toEqual([]);
    await play({ audio: 2, subtitles: 3, quality: "2m" });
    expect(await page()).toEqual({ audio: 1, subtitles: 3 });
    await play({ work: "gran-dillama" });
    // Opened anew, the player names none of them. The audio isn't kept.
    const again = await play({ audio: null, quality: null });
    expect(again).toMatchObject({
      audio: 1,
      subtitles: { track: 3 },
      quality: { chosen: "2m", playing: "2m" },
      reasons: ["quality"],
    });
    expect(again.url).toEndWith("llama-drama-480p.mp4");
    await play({ subtitles: null });
    expect(await play()).toMatchObject({ subtitles: null, quality: { chosen: "2m" } });
    await switchTo("demo-jamie");
    expect(await play({ subtitles: 3 })).toMatchObject({ quality: { chosen: "original" } });
    await switchTo("demo-profile");
    expect(await play()).toMatchObject({ subtitles: null, quality: { chosen: "2m" } });
  });
});

test("a requested movie arrives for everyone and only the requester gets its story", async () => {
  await withStorage(new Map(), async () => {
    const start = Date.now();
    try {
      setSystemTime(new Date(start));
      const { get, send, change, switchTo } = libraryVisit();
      const work = "the-daily-dweebs";
      await switchTo("demo-riley");
      expect((await send("/play", "POST", { work })).status).toBe(404);
      const request = await change("/requests", "POST", { work });
      expect(request.state).toBe("downloading");
      setSystemTime(new Date(start + 18000));
      expect((await get("/requests")).requests[0].state).toBe("importing");
      setSystemTime(new Date(start + 21000));
      expect((await get("/requests")).requests[0].state).toBe("available");
      expect((await get("/notifications")).items[0].kind).toBe("requests");
      await switchTo(ownerId);
      expect((await get("/notifications")).items.some((n: { kind: string }) => n.kind === "requests")).toBe(false);
      const play = await change("/play", "POST", { work, device: "browser" });
      expect((await get("/activity/sessions")).items[0].id).toBe(play.session);
      await change("/playback/" + play.session + "/report", "POST", { state: "stopped", position_ms: 12000 });
      expect((await get("/activity/history")).items[0]).toMatchObject({ id: play.session, position_ms: 12000 });
      expect((await get("/activity/sessions")).items).toHaveLength(1);
    } finally {
      setSystemTime();
    }
  });
});

test("a sample device collects a download while a cancelled one leaves Activity", async () => {
  const start = Date.now();
  try {
    setSystemTime(new Date(start));
    const { get, change } = libraryVisit();
    const device = (await get("/conversions")).downloads[0].device;
    const [first, second] = (
      await change("/conversions", "POST", { device, size: "720p", works: ["spring", "charge"] })
    ).downloads;
    const item = async (id: string) =>
      (await get("/activity/downloads")).items.find((row: { id: string }) => row.id === id);
    expect((await item(first.id)).state).toBe("queued");
    await change("/conversions/" + second.id, "DELETE");
    expect(await item(second.id)).toBeUndefined();
    for (const [ms, state] of [
      [7000, "converting"],
      [15000, "ready"],
      [20000, "collecting"],
    ] as const) {
      setSystemTime(new Date(start + ms));
      const shown = await item(first.id);
      expect(shown.state).toBe(state);
      // How long its conversion has left, only while it converts.
      expect(shown.left_ms).toBe(state === "converting" ? 7000 : null);
    }
    setSystemTime(new Date(start + 27000));
    expect(await item(first.id)).toBeUndefined();
    expect((await get("/conversions")).downloads.at(-1).state).toBe("on_device");
    expect((await get("/notifications")).items).toContainEqual(
      expect.objectContaining({ kind: "download_ready", body: "Spring" }),
    );
  } finally {
    setSystemTime();
  }
});

test("a failed download asked for again is queued in its place, at its size and for its device", async () => {
  const { get, change, send, switchTo } = libraryVisit();
  type Row = { id: string; work: string; state: string; device: string; size: string };
  const charge = async () => (await get("/conversions")).downloads.filter((d: Row) => d.work === "charge") as Row[];
  const [failed] = await charge();
  expect(failed!.state).toBe("failed");
  const again = `/conversions/${failed!.id}/again`;
  await switchTo("demo-riley");
  expect((await send(again, "POST", { from: failed!.device })).status).toBe(404);
  await switchTo(ownerId);
  const [made] = (await change(again, "POST", { from: failed!.device })).downloads;
  expect(await charge()).toEqual([made]);
  expect(made).toMatchObject({ state: "queued", device: failed!.device, size: failed!.size });
  expect((await send(`/conversions/${made.id}/again`, "POST", {})).status).toBe(409);
});

test("a copy removed from another device is to be removed until that device opens Bosh", async () => {
  const { get, change } = libraryVisit();
  type Row = { id: string; work: string; removing: boolean };
  const there = async () => (await get("/conversions")).downloads.find((d: Row) => d.work === "coffee-run") as Row;
  const start = Date.now();
  setSystemTime(new Date(start));
  try {
    const { id, removing } = await there();
    expect(removing).toBe(false);
    await change("/conversions/" + id, "DELETE");
    expect(await there()).toMatchObject({ id, state: "on_device", removing: true });
    setSystemTime(new Date(start + 21_000));
    expect(await there()).toBeUndefined();
  } finally {
    setSystemTime();
  }
});

test("a switch cancels the downloads the profile before removed, and nobody else's", async () => {
  const { get, change } = libraryVisit();
  const device = (await get("/conversions")).downloads[0].device;
  const [mine, kept] = (await change("/conversions", "POST", { device, size: "720p", works: ["spring", "charge"] }))
    .downloads;
  const held = async () => (await get("/conversions")).downloads.map((download: { id: string }) => download.id);
  // Riley manages nobody's downloads: what isn't Riley's stays.
  await change("/auth/switch", "POST", { profile: "demo-riley", removed: [mine.id] });
  await change("/auth/switch", "POST", { profile: ownerId, removed: [kept.id] });
  expect(await held()).toContain(kept.id);
  expect(await held()).not.toContain(mine.id);
  // Canceled on its way: one that's reached its device since stays.
  const there = (await get("/conversions")).downloads.find((d: { state: string }) => d.state === "on_device");
  await change("/auth/switch", "POST", { profile: ownerId, canceled: [kept.id, there.id] });
  expect(await held()).not.toContain(kept.id);
  expect((await get("/conversions")).downloads).toContainEqual(
    expect.objectContaining({ id: there.id, removing: false }),
  );
});

test("a second profile sees a pending request without the requester's identity", async () => {
  const { get, change, switchTo } = libraryVisit();
  const work = "the-daily-dweebs";
  const request = await change("/requests", "POST", { work });
  await switchTo("demo-riley");
  expect((await get("/requests")).requests).toHaveLength(0);
  expect((await get("/wanted?work=" + work)).wants[0]).toMatchObject({ state: "downloading", by: [] });
  await switchTo(ownerId);
  await change("/requests/" + request.id, "DELETE");
  expect((await get("/wanted?work=" + work)).wants).toHaveLength(0);
});

test("following through My List sends the episode story unless a limit hides the episode", async () => {
  await withStorage(new Map(), async () => {
    const start = Date.now();
    try {
      setSystemTime(new Date(start));
      const { get, change, switchTo } = libraryVisit();
      await switchTo("demo-jamie");
      await change("/works/caminandes/my-list", "PUT", { listed: true });
      setSystemTime(new Date(start + 13000));
      const episodes = async () =>
        (await get("/notifications")).items.filter((item: { kind: string }) => item.kind === "new_episodes");
      expect(await episodes()).toHaveLength(1);
      await switchTo(ownerId);
      await change("/works/llamigos/labels", "PUT", { labels: ["Hidden"] });
      const path = "/profiles/demo-jamie/limits";
      await change(path, "PUT", { ...(await get(path)).limits, hidden: ["Hidden"] });
      await switchTo("demo-jamie");
      expect(await episodes()).toHaveLength(0);
    } finally {
      setSystemTime();
    }
  });
});

test("marking an episode watched follows the show and brings its next episode once", async () => {
  await withStorage(new Map(), async () => {
    const start = Date.now();
    try {
      setSystemTime(new Date(start));
      const { get, change, switchTo } = libraryVisit();
      const episodes = async () =>
        (await get("/notifications")).items.filter((item: { kind: string }) => item.kind === "new_episodes");
      await switchTo("demo-riley");
      await change("/works/llama-drama/watched", "PUT", { watched: true });
      expect(await episodes()).toHaveLength(0);
      setSystemTime(new Date(start + 13000));
      expect(await episodes()).toMatchObject([
        { title: "1 new episode of Caminandes", body: "Season 1, episode 3", read: false },
      ]);
      await change("/works/gran-dillama/watched", "PUT", { watched: true });
      setSystemTime(new Date(start + 30000));
      expect(await episodes()).toHaveLength(1);
    } finally {
      setSystemTime();
    }
  });
});

test("a profile's subtitle default changes after a play but never overrides an explicit choice", async () => {
  await withStorage(new Map(), async () => {
    const { get, change, switchTo } = libraryVisit();
    const play = () => change("/play", "POST", { work: "llama-drama", device: "screen" });
    await play();
    await change("/profiles/" + ownerId, "PATCH", { name: "Jamie", subtitles: "always", subtitle_language: "en" });
    expect((await play()).subtitles.track).toBe(3);
    await switchTo("demo-riley");
    expect((await get("/me")).profile.name).toBe("Riley");
    expect((await play()).subtitles).toBeNull();
    await switchTo(ownerId);
    expect((await get("/me")).profile.name).toBe("Jamie");
    await change("/play", "POST", { work: "llama-drama", device: "screen", subtitles: null });
    expect((await play()).subtitles).toBeNull();
  });
});

const requestable = "the-daily-dweebs";

test("a movie that isn't here stays off Home until it arrives, then leads Recently Added", async () => {
  await timed(async (later) => {
    const { get, change } = libraryVisit();
    const rows = async () => {
      const { rows, featured } = await get("/home");
      const of = (kind: string) => ids(rows.find((row: { kind: string }) => row.kind === kind)?.items ?? []);
      return { recent: of("recently_added"), because: of("because_you_watched"), featured: featured[0].work.id };
    };
    await change("/works/big-buck-bunny/watched", "PUT", { watched: true });
    const before = await rows();
    expect(before.because.length).toBeGreaterThan(0);
    expect([...before.because, ...before.recent]).not.toContain(requestable);
    await change("/requests", "POST", { work: requestable });
    later(21_000);
    expect(await rows()).toMatchObject({ featured: requestable });
    expect((await rows()).recent[0]).toBe(requestable);
  });
});

test("requests are listed by state, with who watched what they asked for", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit();
    await switchTo("demo-riley");
    await change("/requests", "POST", { work: requestable });
    await switchTo(ownerId);
    expect((await get("/requests?all=true&state=failed")).requests).toEqual([]);
    expect((await get("/requests?all=true&state=downloading")).requests).toHaveLength(1);
    later(21_000);
    const asked = async () =>
      (await get("/requests?all=true")).requests.find((r: { work: string }) => r.work === requestable);
    await change(`/works/${requestable}/watched`, "PUT", { watched: true });
    expect(await asked()).toMatchObject({ profile: "demo-riley", watched: false, watched_by: [] });
    await switchTo("demo-riley");
    await change(`/works/${requestable}/watched`, "PUT", { watched: true });
    await switchTo(ownerId);
    expect(await asked()).toMatchObject({ watched: true, watched_by: ["demo-riley"] });
  });
});

test("Maya requests once her limits let her", async () => {
  await withStorage(new Map(), async () => {
    const { get, send, change, switchTo } = libraryVisit();
    const path = "/profiles/demo-jamie/limits";
    const { limits } = await get(path);
    expect(limits.wanting).toBe(false);
    const { limits: older } = await change(path, "PUT", { ...limits, age: null });
    await switchTo("demo-jamie");
    expect((await get("/requests/options")).may).toBe(false);
    expect((await send("/requests", "POST", { work: requestable })).status).toBe(403);
    await switchTo(ownerId);
    expect((await change(path, "PUT", { ...older, wanting: true })).limits.wanting).toBe(true);
    await switchTo("demo-jamie");
    expect((await get("/requests/options")).may).toBe(true);
    expect((await send("/requests", "POST", { work: requestable })).status).toBe(201);
  });
});

test("a reload keeps download notices read", async () => {
  await timed(async (later) => {
    const ready = async ({ get }: ReturnType<typeof libraryVisit>) =>
      (await get("/notifications")).items
        .filter((item: { kind: string }) => item.kind === "download_ready")
        .map(({ id, read }: { id: number; read: boolean }) => ({ id, read }));
    const clock = createDemoClock();
    const first = libraryVisit(clock);
    later(15_000);
    const { cutoff } = await first.get("/notifications");
    await first.change("/notifications/read", "POST", { through: cutoff, read: true });
    const read = await ready(first);
    expect(read).toHaveLength(2);
    later(40_000);
    expect(await ready(libraryVisit(clock))).toEqual(read);
    expect(read.every((notice: { read: boolean }) => notice.read)).toBe(true);
  });
});

test("a play is one row in History through a change of quality, a rewind and a stop that wasn't one", async () => {
  await timed(async (later) => {
    const { get, change } = libraryVisit();
    const play = (options: object) => change("/play", "POST", { work: "llama-drama", device: "browser", ...options });
    const report = (session: string, state: string, position_ms: number) =>
      change(`/playback/${session}/report`, "POST", { state, position_ms });
    const history = async () => (await get("/activity/history")).items;
    const before = (await history()).length;
    const first = await play({ start_ms: 0 });
    // Strict Mode's probe of a mounted player.
    await report(first.session, "stopped", 0);
    later(10_000);
    await report(first.session, "playing", 10_000);
    expect((await get("/activity/sessions")).items[0].id).toBe(first.session);
    const small = await play({ replaces: first.session, quality: "2m", start_ms: 10_000 });
    later(20_000);
    await report(small.session, "playing", 20_000);
    // The replaced player's last word changes nothing.
    await report(first.session, "playing", 11_000);
    expect(await history()).toHaveLength(before + 1);
    expect((await history())[0]).toMatchObject({ id: first.session, played_ms: 20_000 });
    await report(small.session, "playing", small.duration_ms);
    await report(small.session, "stopped", 1000);
    expect((await history())[0]).toMatchObject({ finished: true, position_ms: 1000 });
    expect((await get("/activity/sessions")).items).toHaveLength(1);
    expect(await get("/activity/sessions/count")).toEqual({ count: 1 });
  });
});

test("a new profile name shows wherever the demo says it", async () => {
  await withStorage(new Map(), async () => {
    const { get, change, switchTo } = libraryVisit();
    await change("/play", "POST", { work: "spring", device: "browser" });
    await change("/profiles/" + ownerId, "PATCH", { name: "Sasha" });
    for (const path of [
      "/activity/history",
      "/activity/sessions",
      "/invitations",
      "/network/proxies",
      "/live/recordings",
      "/live/rules",
    ]) {
      const said = JSON.stringify(await get(path));
      expect(said).toContain("Sasha");
      expect(said).not.toContain('"Alex"');
    }
    await switchTo("demo-jamie");
    await change("/profiles/demo-jamie", "PATCH", { name: "Noor" });
    await switchTo(ownerId);
    const { items } = await get("/profiles/demo-jamie/sees/check?q=e");
    const reasons = JSON.stringify(items.filter((item: { sees: boolean }) => !item.sees));
    expect(reasons).toContain("Noor");
    expect(reasons).not.toContain("Maya");
  });
});

test("Always shows English descriptions only to a profile that reads English", async () => {
  await withStorage(new Map(), async () => {
    const { get, change } = libraryVisit();
    const shown = async () => (await get("/works/llama-drama")).copies[0].subtitles;
    const set = (details: object) => change("/profiles/" + ownerId, "PATCH", details);
    await set({ subtitles: "always" });
    expect(await shown()).toBe(3);
    await set({ language: "fr" });
    expect(await shown()).toBeNull();
    await set({ subtitle_language: "en" });
    expect(await shown()).toBe(3);
  });
});

test("an episode being watched isn't announced as new, and the bell lists the latest first", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit();
    await switchTo("demo-riley");
    const { session } = await change("/play", "POST", { work: "llamigos", device: "browser" });
    await change(`/playback/${session}/report`, "POST", { state: "playing", position_ms: 5000 });
    later(15_000);
    const kinds = async () => (await get("/notifications")).items.map((item: { kind: string }) => item.kind);
    expect(await kinds()).not.toContain("new_episodes");
    await switchTo(ownerId);
    await change("/requests", "POST", { work: requestable });
    later(2 * 86_400_000);
    const tomorrow = libraryVisit(createDemoClock());
    const times = (await tomorrow.get("/notifications")).items.map((item: { created_at: string }) =>
      Date.parse(item.created_at),
    );
    expect(times).toEqual([...times].sort((a, b) => b - a));
  });
});

test("a quality that never gets ready leaves the play to the one still heard", async () => {
  await timed(async (later) => {
    const { get, change } = libraryVisit();
    const play = (options: object) =>
      change("/play", "POST", { work: "llama-drama", device: "browser", quality: "2m", ...options });
    const report = (session: string, state: string, position_ms: number) =>
      change(`/playback/${session}/report`, "POST", { state, position_ms });
    const history = async () => (await get("/activity/history")).items;
    const playing = async () => (await get("/activity/sessions")).items.map((item: { id: string }) => item.id);
    const before = (await history()).length;
    const first = await play({ quality: "original", start_ms: 0 });
    const beside = { replaces: first.session, keep_previous: true, start_ms: 10_000 };
    await play(beside);
    later(10_000);
    await report(first.session, "playing", 10_000);
    expect(await playing()).toContain(first.session);
    // Asked again, it's ready this time.
    const second = await play(beside);
    expect(await history()).toHaveLength(before + 1);
    later(12_000);
    await report(second.session, "playing", 12_000);
    expect(await playing()).toContain(second.session);
    expect(await playing()).not.toContain(first.session);
    expect((await history())[0]).toMatchObject({ id: first.session, played_ms: 12_000 });
    // A pause, then a change: what the old one played meanwhile counts once.
    later(60_000);
    const third = await play({ replaces: second.session, keep_previous: true, start_ms: 12_000 });
    later(64_000);
    await report(second.session, "playing", 16_000);
    await report(third.session, "playing", 16_000);
    expect((await history())[0]).toMatchObject({ id: first.session, played_ms: 16_000 });
    // Left while another gets ready.
    await play({ replaces: third.session, keep_previous: true });
    await report(third.session, "stopped", 16_000);
    expect(await playing()).toHaveLength(1);
    expect(await history()).toHaveLength(before + 1);
    expect((await history())[0].ended).toBeString();
    // The same title again, from the queue, is a play of its own.
    await play({ replaces: third.session });
    expect(await history()).toHaveLength(before + 2);
  });
});

test("the next episode is announced unless it was begun first, and an undone mark doesn't count", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit();
    await switchTo("demo-riley");
    const follow = (following: boolean) => change("/works/caminandes/follow", "PUT", { following });
    const kinds = async () => (await get("/notifications")).items.map((item: { kind: string }) => item.kind);
    await change("/works/llamigos/watched", "PUT", { watched: true });
    await change("/works/llamigos/watched", "PUT", { watched: false });
    await follow(true);
    const { session } = await change("/play", "POST", { work: "llamigos", device: "browser" });
    await change(`/playback/${session}/report`, "POST", { state: "playing", position_ms: 5000 });
    later(15_000);
    expect(await kinds()).not.toContain("new_episodes");
    await change(`/playback/${session}/report`, "POST", { state: "stopped", position_ms: 0 });
    await follow(false);
    await follow(true);
    later(30_000);
    expect(await kinds()).toContain("new_episodes");
  });
});

test("an episode begun or marked by mistake puts its announcement off", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit();
    await switchTo("demo-riley");
    const kinds = async () => (await get("/notifications")).items.map((item: { kind: string }) => item.kind);
    await change("/works/caminandes/follow", "PUT", { following: true });
    const { undo } = await change("/works/llamigos/watched", "PUT", { watched: true });
    await change("/works/llamigos/watched", "PUT", { restore: undo });
    // The player's first report comes before there's a place to resume from.
    later(5000);
    const { session } = await change("/play", "POST", { work: "llamigos", device: "browser" });
    const report = (state: string) => change(`/playback/${session}/report`, "POST", { state, position_ms: 0 });
    await report("playing");
    later(20_000);
    expect(await kinds()).not.toContain("new_episodes");
    await report("stopped");
    later(33_000);
    expect(await kinds()).toContain("new_episodes");
  });
});

test("the page is told once a requested title arrives, whenever it asks", async () => {
  await timed(async (later) => {
    const demo = transport(createDemoClock());
    const body = JSON.stringify({ work: requestable });
    expect(demo.moving().arrived).toBe(0);
    await demo(url("/requests"), { method: "POST", body });
    expect(demo.moving()).toEqual({ any: true, arrived: 0, recorded: 0 });
    later(60_000);
    expect(demo.moving().arrived).toBeGreaterThan(0);
  });
});

test("a library saved before limits had requests keeps Maya's off", async () => {
  await withStorage(new Map(), async () => {
    const { get, change, switchTo } = libraryVisit();
    await change("/works/spring/labels", "PUT", { labels: ["Family"] });
    const key = demoStorageKey + ":library";
    const kept = JSON.parse(localStorage.getItem(key)!);
    delete kept.child.wanting;
    localStorage.setItem(key, JSON.stringify({ ...kept, child: { ...kept.child, hidden: ["Scary"] } }));
    expect((await get("/profiles/demo-jamie/limits")).limits).toMatchObject({ wanting: false, hidden: ["Scary"] });
    await switchTo("demo-jamie");
    expect((await get("/requests/options")).may).toBe(false);
  });
});

test("Requests goes once a member who may no longer ask has watched what came", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit();
    const path = "/profiles/demo-jamie/limits";
    const { limits: older } = await change(path, "PUT", { ...(await get(path)).limits, age: null });
    await change(path, "PUT", { ...older, wanting: true });
    await switchTo("demo-jamie");
    await change("/requests", "POST", { work: requestable });
    later(21_000);
    await switchTo(ownerId);
    await change(path, "PUT", { ...older, wanting: false });
    await switchTo("demo-jamie");
    expect(await get("/requests/options")).toMatchObject({ may: false, requests: true });
    await change(`/works/${requestable}/watched`, "PUT", { watched: true });
    expect(await get("/requests/options")).toMatchObject({ may: false, requests: false });
  });
});

test("Short Takes shares its illustrated poster across seasons and lets Alex restore it", async () => {
  const { get, change } = libraryVisit();
  const poster = { address: "/demo/short-takes.webp", width: 600, height: 900 };
  const show = "/shows/short-takes";
  const artwork = "/works/short-takes/artwork";
  const detail = await get(show);
  expect(detail.poster).toMatchObject(poster);
  expect(detail.seasons).toMatchObject([{ poster }, { poster }]);
  const [choices] = (await get(artwork)).kinds;
  expect(choices.options[0]).toMatchObject({ ...poster, language: "en" });
  const frame = choices.options.find((option) => option.source === "generated");
  await change(artwork, "PATCH", { choose: { poster: frame.id } });
  expect((await get(show + "/seasons/2")).poster.address).toBe(frame.address);
  await change(artwork, "PATCH", { choose: { poster: null } });
  expect((await get(show + "/seasons/2")).poster).toMatchObject(poster);
});

test("the anthology plays across seasons without changing the movie or the other show", async () => {
  const { get, change, send } = libraryVisit();
  expect(ids((await get("/libraries/shows/works")).items)).toEqual(["caminandes", "short-takes"]);
  const show = "/shows/short-takes";
  expect((await get(show)).seasons).toMatchObject([
    { number: 1, aired: 2 },
    { number: 2, aired: 2 },
  ]);
  const end = (await get(show + "/seasons/1")).episodes.at(-1);
  const next = (await get(show + "/seasons/2")).episodes[0];
  const play = await change("/play", "POST", { work: end.id });
  expect(play.url).toEndWith("/big-buck-bunny-720p.mp4");
  const source = (await get("/playback/" + play.session + "/queue")).source;
  expect(source.id).toBe("short-takes");
  expect(artworkMedia(source.id)).toBe("glass-half");
  expect(artworkMedia(next.id)).toBe("coffee-run");
  await change("/playback/" + play.session + "/report", "POST", { state: "stopped", position_ms: 20000 });
  expect(ids((await get("/libraries/shows/works?watch=started")).items)).toContain("short-takes");
  expect(ids((await get("/libraries/shows/works?watch=not_started")).items)).not.toContain("short-takes");
  expect(source.next.map((e) => e.work)).toEqual([next.id, "short-takes-wing-it"]);
  await change(show + "/seasons/1/watched", "PUT", { watched: true });
  expect((await get(show)).next).toMatchObject({ id: next.id, season: 2, number: 1 });
  expect((await get("/shows/caminandes")).next.id).toBe("gran-dillama");
  expect((await get("/works/coffee-run")).resume.position_ms).toBe(47000);
  await change("/works/glass-half/labels", "PUT", { labels: ["Hidden"] });
  await change("/works/short-takes-coffee-run/labels", "PUT", { labels: ["Hidden"] });
  await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, hidden: ["Hidden"] });
  await change("/auth/switch", "POST", { profile: "demo-jamie" });
  expect((await send("/play", "POST", { work: next.id })).status).toBe(404);
  expect((await get(show + "/seasons/2")).episodes[0].number).toBe(2);
  expect((await send("/play", "POST", { work: "short-takes-glass-half" })).status).toBe(404);
});

test("following each show independently updates My List, Coming soon and episode alerts", async () => {
  await timed(async (later) => {
    const { get, change, switchTo } = libraryVisit(createDemoClock());
    const coming = async () =>
      ((await get("/home")).rows.find((row) => row.kind === "coming_soon")?.episodes ?? []).map((e) => e.show.id);
    await change("/works/short-takes/my-list", "PUT", { listed: true });
    expect(await coming()).toEqual(["caminandes", "short-takes"]);
    await change("/works/caminandes/follow", "PUT", { following: false });
    expect(await coming()).toEqual(["short-takes"]);
    later(13000);
    expect((await get("/notifications")).items[0]).toMatchObject({
      title: "1 new episode of Short Takes",
      body: "Season 2, episode 2",
      link: "/works/short-takes",
    });
    await change("/works/short-takes/follow", "PUT", { following: false });
    expect(await coming()).toEqual([]);
    expect(ids((await get("/my-list")).items)).toContain("short-takes");
    await switchTo("demo-riley");
    expect(await coming()).toEqual([]);
    expect(ids((await get("/my-list")).items)).not.toContain("short-takes");
  });
});

test("a sample box set links the library, search, movie pages and queue with each profile's limits", async () => {
  const { get, send, change, switchTo } = libraryVisit();
  const path = "/box-sets/open-worlds";
  const list = "/libraries/movies/box-sets";
  const { items } = await get(list);
  const poster = { address: "/demo/open-worlds.webp", width: 600, height: 900 };
  expect(items).toMatchObject([{ id: "open-worlds", have: 4, poster }]);
  expect((await get("/search?q=open+worlds")).box_sets).toEqual(items);
  expect((await get("/works/sintel/box-set")).parts[1]).toMatchObject({ work: { id: "sintel" }, current: true });
  const play = await change("/play", "POST", { work: "sintel", from: { kind: "box_set", id: "open-worlds", at: 1 } });
  expect((await get("/playback/" + play.session + "/queue")).source.next.map((e) => e.work)).toEqual([
    "spring",
    "wing-it",
  ]);
  await change(path, "PATCH", { poster: { kind: "work", work: "sintel" } });
  expect((await get(path)).poster.address).toContain("sintel");
  const choices = (await get(path + "/artwork")).poster;
  expect(choices).toMatchObject({ chosen: "work", own: poster });
  await switchTo("demo-jamie");
  const limited = await get(path);
  expect(limited.have).toBe(3);
  expect(limited.poster).toMatchObject(poster);
  expect(limited.of).toBeUndefined();
  expect(JSON.stringify(limited)).not.toContain("sintel");
  expect((await send(path, "PATCH", { hidden: true })).status).toBe(403);
  await switchTo("demo-profile");
  const auto = await change(path, "PATCH", { poster: { kind: "automatic" } });
  expect(auto.poster).toEqual(choices.automatic);
  expect(auto.poster.address).toContain("big-buck-bunny");
  expect((await send(path, "PATCH", { poster: { kind: "picture", picture: "other" } })).status).toBe(422);
  const reset = await change(path, "PATCH", { poster: { kind: "picture", picture: choices.own.hash } });
  expect(reset.poster).toMatchObject(poster);
  await change(path, "PATCH", { hidden: true });
  expect((await get("/search?q=open")).box_sets).toEqual([]);
  await switchTo("demo-riley");
  expect((await send(path)).status).toBe(404);
  expect((await get(list)).total).toBe(0);
});

test("shows sort by their latest episode, with its year to jump to", async () => {
  const { get } = libraryVisit();
  const base = "/libraries/shows/";
  const oldest = await get(base + "works?sort=latest_episode");
  const newest = await get(base + "works?sort=latest_episode&descending=true");
  const dates = await Promise.all(
    ids(newest.items).map(async (id) => {
      const show = await get("/shows/" + id);
      const seasons = await Promise.all(
        show.seasons.map((season: { number: number }) => get("/shows/" + id + "/seasons/" + season.number)),
      );
      return seasons
        .flatMap((season) =>
          season.episodes.map((episode: { state: string; date?: string }) =>
            episode.state === "here" ? (episode.date ?? "") : "",
          ),
        )
        .sort()
        .at(-1);
    }),
  );
  expect(new Set(dates).size).toBeGreaterThan(1);
  expect(dates).toEqual([...dates].sort().reverse());
  expect(ids(oldest.items)).toEqual(ids(newest.items).reverse());
  const stops = await get(base + "letters?sort=latest_episode&descending=true");
  expect(stops[0].value).toBe(dates[0].slice(0, 4));
});

test("ratings follow matches and repeat watches count once per play, including after undo", async () => {
  const { get, change } = libraryVisit();
  const sorted = async (sort: string) => ids((await get("/libraries/movies/works?descending=true&sort=" + sort)).items);
  expect((await sorted("audience_rating"))[0]).toBe("big-buck-bunny");
  expect((await sorted("critic_rating"))[0]).toBe("sintel");
  expect((await sorted("times_watched")).slice(0, 2)).toEqual(["big-buck-bunny", "wing-it"]);
  const path = "/works/big-buck-bunny/watched";
  const unmark = await change(path, "PUT", { watched: false });
  expect((await sorted("times_watched"))[0]).toBe("wing-it");
  await change(path, "PUT", { restore: unmark.undo });
  for (let i = 0; i < 3; i++) {
    const { session } = await change("/play", "POST", { work: "wing-it" });
    for (const state of ["playing", "stopped"])
      await change("/playback/" + session + "/report", "POST", { position_ms: 100000, state });
    expect((await sorted("times_watched"))[0]).toBe(i === 2 ? "wing-it" : "big-buck-bunny");
  }
  const work = await get("/works/spring");
  expect(work.ids).toEqual([{ provider: "local", value: "spring" }]);
  await change("/works/spring/match", "POST", { provider: "local", id: "charge" });
  expect(await get("/works/spring")).toMatchObject({
    ids: [{ provider: "local", value: "charge" }],
    audience_rating: (await get("/works/charge")).audience_rating,
  });
});

// Five past, with every channel's next airing still ahead.
const atFive = Date.parse("2026-12-22T12:05:00Z");

test("a recurring series can lose the sample connection, take priority, or skip just one airing", async () => {
  await timed(async () => {
    const { get, change, send, switchTo } = libraryVisit();
    const schedule = async () => (await get("/live/schedule")).items;
    const first = (await schedule())[0];
    const rows = (await get(`/live/guide?from=${first.start}&to=${first.stop}`)).rows;
    const row = rows.find(
      (row) => row.channel.id !== first.channel && row.programs.some((p) => p.start >= first.start),
    );
    const program = row.programs.find((p) => p.start >= first.start);
    const rule = await change("/live/rules", "POST", {
      kind: "series",
      channel: row.channel.id,
      start: program.start,
      library: "shows",
      only_this_channel: true,
    });
    const mine = async () => (await schedule()).filter((item) => item.rule === rule.id);
    expect(await mine()).toHaveLength(3);
    const clash = (await mine())[0];
    expect(clash).toMatchObject({ state: "conflict", conflicts: [{ recording: first.id }] });
    const path = "/live/recordings/" + clash.id;
    expect((await get(path)).priority_preview).toMatchObject({ records: true, priority: "high" });
    await change("/live/rules/" + rule.id, "PATCH", { priority: "high" });
    expect((await mine())[0].state).toBe("scheduled");
    expect((await get("/live/recordings/" + first.id)).state).toBe("conflict");
    await change(path, "DELETE");
    expect(await mine()).toHaveLength(2);
    expect((await get("/live/recordings/" + first.id)).state).toBe("scheduled");
    await change(path + "/restore", "POST");
    expect(await mine()).toHaveLength(3);
    await change("/live/rules/" + rule.id, "DELETE");
    expect(await mine()).toEqual([]);
    const recorded = await get("/live/recordings");
    expect(recorded.total).toBe(3);
    for (const { work, copy } of recorded.items)
      expect((await change("/play", "POST", { work, copy })).copy).toBe(copy);
    await switchTo("demo-riley");
    expect((await schedule()).length).toBe(0);
    expect((await send("/live/rules/demo-recording-rule", "PATCH", { priority: "low" })).status).toBe(403);
  }, atFive);
});

test("changing a series' channels replans its airings and clears skips on excluded channels", async () => {
  await timed(async (later) => {
    const { get, change, send } = libraryVisit();
    const body = {
      kind: "series",
      channel: "blender-classics",
      start: Date.parse("2026-12-22T12:30:00Z"),
      library: "shows",
      only_this_channel: true,
    };
    const rule = await change("/live/rules", "POST", body);
    const path = "/live/rules/" + rule.id;
    const mine = async () => (await get("/live/schedule")).items.filter((item) => item.rule === rule.id);
    expect((await send("/live/rules", "POST", body)).status).toBe(422);
    expect((await mine())[0].state).toBe("scheduled");
    await change(path, "PATCH", { only_this_channel: false });
    const other = (await mine()).find((item) => item.channel !== body.channel);
    const airing = "/live/recordings/" + other.id;
    await change(airing, "DELETE");
    await change(path, "PATCH", { only_this_channel: true });
    expect((await mine()).map((r) => r.channel)).toEqual(Array(3).fill(body.channel));
    expect((await send(airing + "/restore", "POST")).status).toBe(404);

    later(35 * 60_000);
    await change("/live/rules/demo-recording-rule", "PATCH", { priority: "highest" });
    expect((await mine())[0].state).toBe("recording");
  }, atFive);
});

/** Caminandes Marathon's next airing on one channel. */
const nextMarathon = { channel: "blender-classics", start: Date.parse("2026-12-22T12:30:00Z") };
function recorderVisit(clock?: DemoClock) {
  const visit = libraryVisit(clock);
  const { get, change } = visit;
  const record = (kind: string, at: { channel: string; start: number }, only_this_channel = false) =>
    change("/live/rules", "POST", { kind, channel: at.channel, start: at.start, library: "shows", only_this_channel });
  const scheduled = async (rule: string) =>
    (await get("/live/schedule")).items.filter((item: { rule: string }) => item.rule === rule);
  return { ...visit, record, scheduled };
}

test("a recording that ends joins the recordings and plays, and one without the connection is missed", async () => {
  await timed(async (later) => {
    const { send, get, change, switchTo, record, scheduled, moving } = recorderVisit(createDemoClock());
    const sample = "demo-recording-rule";
    const before = await get("/live/recordings");
    const [first] = (await get("/live/schedule")).items;
    expect(first).toMatchObject({ rule: sample, title: "Caminandes Marathon" });
    // It runs on over a program on another channel, with the one connection taken.
    const { rows } = await get(`/live/guide?from=${first.stop}&to=${first.stop + 1}`);
    const within = (p) => p.start === first.stop && p.stop <= first.stop + 3_600_000;
    const { channel, programs } = rows.find((row) => row.channel.id !== first.channel && row.programs.some(within));
    const { start } = programs.find(within);
    await change("/live/rules/" + sample, "PATCH", { padding_after: 3600 });
    const { id } = await record("program", { channel: channel.id, start });
    const [clash] = await scheduled(id);
    expect(clash).toMatchObject({ state: "conflict" });
    expect(moving().recorded).toBe(0);

    // Nobody asked for anything as it recorded.
    later(first.stop + 3_600_000 - atFive);
    // Told of it whether or not another request comes first.
    const { recorded: count } = moving();
    expect(count).toBeGreaterThan(0);
    const after = await get("/live/recordings");
    expect(moving().recorded).toBeGreaterThanOrEqual(count);
    expect(ids((await get("/live/schedule")).items)).not.toContain(first.id);
    const recorded = after.items.find((r) => r.id === first.id);
    expect(recorded).toMatchObject({
      state: "recorded",
      title: "Caminandes Marathon",
      rule: sample,
      work: "llama-drama",
      copy: "llama-drama-copy",
      incomplete: false,
    });
    const starts = after.items.map((r) => r.start);
    expect(starts).toEqual(starts.toSorted((a, b) => b - a));
    expect(after.total).toBe(after.items.length);
    expect(after.items.find((r) => r.id === clash.id)).toMatchObject({
      state: "missed",
      reason: "conflict",
      conflicts: [{ recording: first.id }],
    });
    expect(after.total).toBe(before.total + 2);
    expect(await (await send("/play", "POST", { work: recorded.work, copy: recorded.copy })).json()).toMatchObject({
      copy: recorded.copy,
      url: "/demo/media/llama-drama-720p.mp4",
    });

    await change("/live/recordings/" + first.id + "?ended=true", "DELETE");
    expect(ids((await get("/live/recordings")).items)).not.toContain(first.id);
    await switchTo("demo-riley");
    expect(await get("/live/recordings")).toEqual({ items: [], total: 0 });
  }, atFive);
});

test("a recording that starts late is missing its beginning", async () => {
  await timed(async (later) => {
    const { get, change, record, scheduled } = recorderVisit();
    const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 1}`);
    // Two already on, while the connection is free.
    const on = rows.filter(({ programs }) => Date.now() - programs[0].start > 60_000).slice(1);
    const [first, second] = await Promise.all(
      on.slice(0, 2).map(({ channel, programs: [{ start }] }) => record("program", { channel: channel.id, start })),
    );
    const [stopped] = await scheduled(first.id);
    expect(stopped).toMatchObject({ state: "recording", incomplete: true });
    expect((await scheduled(second.id))[0]).toMatchObject({ state: "conflict", incomplete: false });
    // Stopping the first gives the second what's left of its program.
    later(60_000);
    await change("/live/recordings/" + stopped.id, "DELETE");
    expect((await scheduled(second.id))[0]).toMatchObject({ state: "recording", incomplete: true });
  }, atFive);
});

test("a recording that waits for the connection gets the rest, whether or not a page asked meanwhile", async () => {
  await timed(async (later) => {
    const { get, change, record, scheduled } = recorderVisit(createDemoClock());
    await change("/live/rules/demo-recording-rule", "DELETE");
    const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 4 * hour}`);
    const airings = rows.flatMap(({ channel, programs }) =>
      programs.filter((p) => p.start > Date.now()).map((p) => ({ ...p, channel: channel.id })),
    );
    const [early, late] = airings
      .flatMap((a) => airings.map((b) => [a, b]))
      .find(([a, b]) => a.channel !== b.channel && a.start < b.start && b.start + 60_000 < a.stop && a.stop < b.stop);
    await record("program", early);
    const [waiting] = await scheduled((await record("program", late)).id);
    expect(waiting.state).toBe("conflict");
    later(late.stop - atFive);
    const { items } = await get("/live/recordings");
    expect(items.find((r: { id: string }) => r.id === waiting.id)).toMatchObject({
      state: "recorded",
      incomplete: true,
    });
  }, atFive);
});

test("a recording that never had the connection is missed, even with nothing in its way at the end", async () => {
  await timed(async (later) => {
    const { get, change, record, scheduled } = recorderVisit(createDemoClock());
    await change("/live/rules/demo-recording-rule", "DELETE");
    const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 4 * hour}`);
    const airings = rows.flatMap(({ channel, programs }) =>
      programs.filter((p) => p.start > Date.now()).map((p) => ({ ...p, channel: channel.id })),
    );
    // One runs on into another that comes first.
    const [waits, wins] = airings
      .flatMap((a) => airings.map((b) => [a, b]))
      .find(([a, b]) => a.channel !== b.channel && a.stop < b.start && b.start < a.stop + 1_800_000);
    const rule = await record("program", waits);
    await change("/live/rules/" + rule.id, "PATCH", { padding_after: 3600, priority: "low" });
    await record("program", wins);
    const [waiting] = await scheduled(rule.id);
    expect(waiting.state).toBe("conflict");
    later((waits.stop + wins.start) / 2 - atFive);
    await change("/live/rules/" + rule.id, "PATCH", { padding_after: 0 });
    const { items } = await get("/live/recordings");
    expect(items.find((r: { id: string }) => r.id === waiting.id)).toMatchObject({
      state: "missed",
      reason: "not_started",
    });
  }, atFive);
});

test("nothing records before the page opened, though its tab started the demo long ago", async () => {
  await timed(async () => {
    const { get } = libraryVisit({ ...createDemoClock(), startedAt: atFive - 7 * 24 * hour });
    expect((await get("/live/recordings")).total).toBe(3);
  }, atFive);
});

test("a rule keeps only its latest recordings where it says so", async () => {
  await timed(async (later) => {
    const { get, change } = libraryVisit(createDemoClock());
    const id = "demo-recording-rule";
    const own = async () => (await get("/live/recordings")).items.filter((r: { rule: string }) => r.rule === id);
    const [first, second] = (await get("/live/schedule")).items;
    later(second.stop - atFive);
    expect(ids(await own())).toEqual([second.id, first.id, "demo-recording"]);
    await change("/live/rules/" + id, "PATCH", { keep: "latest", keep_latest: 2 });
    expect(ids(await own())).toEqual([second.id, first.id]);
  }, atFive);
});

test("a series on any channel never needs two connections of its own", async () => {
  await timed(async () => {
    const { change, get, record, scheduled } = recorderVisit();
    await change("/live/rules/demo-recording-rule", "DELETE");
    const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 4 * hour}`);
    const tried = new Set<string>();
    for (const { channel, programs } of rows)
      for (const program of programs) {
        if (program.start < Date.now() || tried.has(program.title)) continue;
        tried.add(program.title);
        const rule = await record("series", { channel: channel.id, start: program.start });
        const mine = await scheduled(rule.id);
        expect(mine).toHaveLength(3);
        expect(mine.map((item: { state: string }) => item.state)).toEqual(Array(3).fill("scheduled"));
        // The airing it was made from, whichever other channels show it then too.
        expect(mine[0]).toMatchObject({ channel: channel.id, program_start: program.start });
        // Longer recordings can run into each other: then it moves on to a later airing.
        await change("/live/rules/" + rule.id, "PATCH", { padding_after: 1800 });
        expect((await scheduled(rule.id)).map((item: { state: string }) => item.state)).not.toContain("conflict");
        await change("/live/rules/" + rule.id, "DELETE");
      }
    expect(tried.size).toBeGreaterThan(5);
  }, atFive);
});

test("a series takes back its airing when the rule that had it goes", async () => {
  await timed(async () => {
    const { change, record, scheduled } = recorderVisit();
    const once = await record("program", nextMarathon);
    const series = await record("series", nextMarathon, true);
    const starts = async () =>
      (await scheduled(series.id)).map((item: { program_start: number }) => item.program_start);
    const without = await starts();
    expect(without).not.toContain(nextMarathon.start);
    await change("/live/rules/" + once.id, "DELETE");
    expect(await starts()).toEqual([nextMarathon.start, ...without.slice(0, 2)]);
  }, atFive);
});

test("a recording under way outlives its rule until it's stopped", async () => {
  await timed(async () => {
    const { get, send, change, record } = recorderVisit();
    const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 1}`);
    const { channel, programs } = rows[1];
    const rule = await record("program", { channel: channel.id, start: programs[0].start });
    const running = async () =>
      (await get("/live/schedule")).items.filter((item: { state: string }) => item.state === "recording");
    const [item] = await running();
    expect(item).toMatchObject({ rule: rule.id, channel: channel.id });
    await change("/live/rules/" + rule.id, "DELETE");
    expect(await running()).toMatchObject([{ id: item.id, rule: null }]);
    // Recorded again, it's the new rule's.
    const at = { channel: channel.id, start: programs[0].start, library: "movies", padding_after: 1800 };
    if (!programs[0].new) {
      // But a rule for new episodes doesn't take a repeat.
      const news = await change("/live/rules", "POST", { ...at, kind: "new" });
      expect(await running()).toMatchObject([{ id: item.id, rule: null }]);
      await change("/live/rules/" + news.id, "DELETE");
    }
    const again = await change("/live/rules", "POST", { ...at, kind: "program" });
    expect(await running()).toMatchObject([
      { id: item.id, rule: again.id, library: "movies", stop: programs[0].stop + 1_800_000 },
    ]);
    await change("/live/rules/" + again.id, "DELETE");
    await change("/live/recordings/" + item.id, "DELETE");
    expect(await running()).toEqual([]);
    expect((await send("/live/recordings/" + item.id + "/restore", "POST")).status).toBe(404);
  }, atFive);
});

test("a skip taken back is on the schedule, whatever its rule would choose now", async () => {
  await timed(async () => {
    const { change, record, scheduled } = recorderVisit();
    await change("/live/rules/demo-recording-rule", "DELETE");
    const rule = await record("series", nextMarathon, true);
    const { id } = (await scheduled(rule.id))[2];
    await change("/live/recordings/" + id, "DELETE");
    await change("/live/rules/" + rule.id, "PATCH", { only_this_channel: false });
    expect((await change(`/live/recordings/${id}/restore`, "POST")).recording).toMatchObject({
      id,
      state: "scheduled",
    });
    const mine = await scheduled(rule.id);
    expect(mine).toHaveLength(3);
    expect(ids(mine)).toContain(id);
    // Back on one channel, another's airing goes even so.
    const other = mine.find((item: { channel: string }) => item.channel !== nextMarathon.channel);
    await change("/live/recordings/" + other.id, "DELETE");
    await change(`/live/recordings/${other.id}/restore`, "POST");
    await change("/live/rules/" + rule.id, "PATCH", { only_this_channel: true });
    expect(ids(await scheduled(rule.id))).not.toContain(other.id);
  }, atFive);
});

test("an earlier start that overlaps the series' own recording moves it to a later airing", async () => {
  await timed(async () => {
    const { change, scheduled } = recorderVisit();
    const path = "/live/rules/demo-recording-rule";
    await change(path, "PATCH", { only_this_channel: false });
    await change(path, "PATCH", { padding_before: 3600 });
    const states = (await scheduled("demo-recording-rule")).map((item: { state: string }) => item.state);
    expect(states).toEqual(["recording", "scheduled", "scheduled"]);
  }, atFive);
});

test("skips, taken back or not, don't make a series conflict with itself or lose its next airing", async () => {
  await timed(async () => {
    const id = "demo-recording-rule";
    for (const undone of [true, false]) {
      const { change, scheduled } = recorderVisit();
      await change("/live/rules/" + id, "PATCH", { only_this_channel: false });
      const [next, later] = await scheduled(id);
      for (const item of undone ? [next, later] : [later]) {
        await change("/live/recordings/" + item.id, "DELETE");
        // Nothing of the series takes its time.
        for (const other of await scheduled(id))
          expect(other.start >= item.stop || other.stop <= item.start).toBe(true);
        if (undone) await change(`/live/recordings/${item.id}/restore`, "POST");
      }
      await change("/live/rules/" + id, "PATCH", { padding_before: 3600 });
      const mine = await scheduled(id);
      expect(mine[0]).toMatchObject({ id: next.id, state: "recording" });
      expect(mine.map((item: { state: string }) => item.state)).not.toContain("conflict");
      expect(mine).toHaveLength(undone ? 3 : 2);
    }
  }, atFive);
});

test("a stopped recording isn't put back over another of its series that has started since", async () => {
  await timed(async (later) => {
    const { change, scheduled } = recorderVisit();
    const id = "demo-recording-rule";
    await change("/live/rules/" + id, "PATCH", { only_this_channel: false });
    const [first, second] = await scheduled(id);
    later(first.start - atFive + 60_000);
    expect((await scheduled(id))[0]).toMatchObject({ id: first.id, state: "recording" });
    await change("/live/recordings/" + first.id, "DELETE");
    // Its next one starts early, while the stopped one is still on.
    await change("/live/rules/" + id, "PATCH", { padding_before: (second.start - first.start) / 1000 });
    const running = (await scheduled(id)).find((item: { state: string }) => item.state === "recording");
    expect(running).toMatchObject({ id: second.id });
    expect(await change(`/live/recordings/${first.id}/restore`, "POST")).toEqual({ recording: null });
    expect((await scheduled(id)).map((item: { state: string }) => item.state)).not.toContain("conflict");
  }, atFive);
});

test("whatever is recorded, changed, skipped or put back, a series keeps to one connection and three airings", async () => {
  let seed = 7;
  // The Park–Miller generator: the same choices each run.
  const pick = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
  for (let visit = 0; visit < 25; visit++)
    await timed(async (later) => {
      const { get, send } = recorderVisit();
      await send("/live/rules/demo-recording-rule", "PATCH", { only_this_channel: false });
      const skips: string[] = [];
      let passed = 0;
      for (let step = 0; step < 30; step++) {
        const { items } = await get("/live/schedule");
        const { items: rules } = await get("/live/rules");
        const [item, rule] = [items[pick(items.length || 1)], rules[pick(rules.length || 1)]];
        const padding = { padding_before: pick(5) * 900, padding_after: pick(5) * 900 };
        const only_this_channel = pick(2) === 1;
        const action = pick(12);
        if (action === 0) {
          const { rows } = await get(`/live/guide?from=${Date.now()}&to=${Date.now() + 6 * hour}`);
          const { channel, programs } = rows[pick(rows.length)];
          const { start } = programs[pick(programs.length)];
          const kind = ["program", "series", "new"][pick(3)];
          await send("/live/rules", "POST", {
            ...{ kind, channel: channel.id, start, library: "shows", only_this_channel },
            ...padding,
          });
        } else if (action < 4 && rule) {
          const priority = ["low", "normal", "high"][pick(3)];
          await send("/live/rules/" + rule.id, "PATCH", {
            priority,
            ...padding,
            ...(pick(4) ? {} : { only_this_channel }),
          });
        } else if (action < 7 && item) {
          skips.push(item.id);
          await send("/live/recordings/" + item.id, "DELETE");
        } else if (action < 10 && skips.length)
          await send(`/live/recordings/${skips.splice(pick(skips.length), 1)[0]}/restore`, "POST");
        else if (action === 10 && rule && pick(3) === 0) await send("/live/rules/" + rule.id, "DELETE");
        else if (action === 11) later((passed += pick(120) * 60_000));

        const { items: after } = await get("/live/schedule");
        const airings = after.map((r: { channel: string; program_start: number }) => `${r.channel} ${r.program_start}`);
        expect(new Set(airings).size).toBe(airings.length);
        for (const { id } of (await get("/live/rules")).items) {
          const mine = after.filter((r: { rule: string }) => r.rule === id);
          expect(mine.length).toBeLessThanOrEqual(3);
          const blockers = mine.flatMap((r: { conflicts: { recording: string }[] }) => r.conflicts);
          for (const { recording } of blockers) expect(ids(mine)).not.toContain(recording);
        }
      }
    }, atFive);
});

test("every episode and new episodes only are separate rules, each once", async () => {
  await timed(async () => {
    const { send, record } = recorderVisit();
    await record("series", nextMarathon, true);
    await record("new", nextMarathon, true);
    const again = { kind: "new", ...nextMarathon, library: "shows", only_this_channel: true };
    expect((await send("/live/rules", "POST", again)).status).toBe(422);
  }, atFive);
});

test("a movie past Maya's age limit doesn't play as an episode either", async () => {
  const { get, send, change, switchTo } = libraryVisit();
  const rate = (work: string, content_rating: string) =>
    change(`/works/${work}/fields`, "PATCH", { set: { content_rating } });
  await rate("big-buck-bunny", "18+");
  await switchTo("demo-jamie");
  for (const work of ["big-buck-bunny", "short-takes-big-buck-bunny"]) {
    expect((await send("/works/" + work)).status).toBe(404);
    expect((await send("/play", "POST", { work })).status).toBe(404);
  }
  expect((await get("/shows/short-takes")).episodes).toBe(3);
  // A label that lets the show past the limit lets its episodes past too.
  await switchTo("demo-profile");
  await change("/works/short-takes/labels", "PUT", { labels: ["Kids"] });
  await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, shown: ["Kids"] });
  await switchTo("demo-jamie");
  expect((await get("/shows/short-takes")).episodes).toBe(4);
  // With every episode's movie past it and no label, the show has nothing to play.
  await switchTo("demo-profile");
  await change("/works/short-takes/labels", "PUT", { labels: [] });
  for (const work of ["glass-half", "coffee-run", "wing-it"]) await rate(work, "18+");
  await switchTo("demo-jamie");
  expect((await send("/shows/short-takes")).status).toBe(404);
  expect(ids((await get("/libraries/shows/works")).items)).toEqual(["caminandes"]);
});

test("a play's last word counts after the next one has started", async () => {
  const { get, change } = libraryVisit();
  const { session, duration_ms } = await change("/play", "POST", { work: "sintel", device: "tab" });
  await change("/play", "POST", { work: "spring", device: "tab" });
  const stop = { state: "stopped", position_ms: duration_ms };
  await change(`/playback/${session}/report`, "POST", stop);
  await change(`/playback/${session}/report`, "POST", stop);
  expect(await get("/works/sintel")).toMatchObject({ watched: true, resume: null });
  const { items } = await get("/libraries/movies/works?descending=true&sort=times_watched");
  expect(ids(items).slice(0, 3)).toEqual(["big-buck-bunny", "wing-it", "sintel"]);
});

test("a box set keeps a title's own file when another is matched to it", async () => {
  const { get, change } = libraryVisit();
  await change("/works/coffee-run/match", "POST", { provider: "local", id: "sintel" });
  const parts = async () =>
    (await get("/box-sets/open-worlds")).parts.map(({ work }: { work: { id: string } }) => work.id);
  expect(await parts()).toEqual(["big-buck-bunny", "sintel", "spring", "wing-it"]);
  await change("/works/sintel/match", "POST", { provider: "local", id: "charge" });
  expect(await parts()).toEqual(["big-buck-bunny", "coffee-run", "spring", "wing-it"]);
});

test("Home features a show by its latest season", async () => {
  const { get, change, switchTo } = libraryVisit();
  await change(mayaLimits, "PUT", { ...(await get(mayaLimits)).limits, libraries: ["shows"] });
  await switchTo("demo-jamie");
  const featured = (await get("/home")).featured.map((f: { work: { id: string }; season: number }) => [
    f.work.id,
    f.season,
  ]);
  expect(featured).toContainEqual(["short-takes", 2]);
  expect(featured).toContainEqual(["caminandes", 1]);
});
