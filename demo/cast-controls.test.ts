// The demo's devices beside its API: what they play and their queues, as a Bosh server's
// (specs/casting.md#the-cast-session, specs/playback.md#the-queue).
import { expect, mock, test } from "bun:test";
import type { Command, PlayCommand, Target } from "../web/src/remote/socket";
import { createTransport } from "./transport";
import { assets, timed, url } from "./testing";

// The client's words load through Vite, so these stand in for its remote and its API.
let api: typeof globalThis.fetch;
const remote = { targets: [] as Target[], command: async (_target: string, _command: Command): Promise<void> => {} };
mock.module("../web/src/remote/socket", () => ({
  setLocalTargets: (targets: Target[], command: typeof remote.command) => Object.assign(remote, { targets, command }),
}));
mock.module("../web/src/api", () => ({
  api: {
    GET: (path: string, { params }: { params: { path: { id: string } } }) =>
      api(url(path.replace("/api/v1", "").replace("{id}", params.path.id))),
  },
  call: async (answer: Promise<Response>) => {
    const response = await answer;
    if (!response.ok) throw new Error((await response.json()).message);
    return response.json();
  },
}));
const { startDevices } = await import("./cast-controls");

/** The demo's devices beside its API, as the page starts them: commands go as the client's remote sends them. */
function household() {
  const devices = startDevices(assets);
  const fetch = createTransport(assets, Promise.resolve(true), devices);
  api = fetch;
  const target = (name: string) => remote.targets.find((target) => target.name === name)!;
  const command = (name: string, command: Command) => remote.command(target(name).id, command);
  const send = async (path: string, method: string, body?: object) => {
    const answer = await fetch(url(path), { method, body: body && JSON.stringify(body) });
    return answer.status === 204 ? undefined : answer.json();
  };
  return {
    send,
    target,
    command,
    play: (name: string, work: string, more: Partial<PlayCommand> = {}) =>
      command(name, { type: "play", work, ...more }),
    /** What plays on a device, and what's left in its queue: added first, then its list's. */
    queue: async (name: string) => {
      const { session, version, count } = target(name).queue!;
      const queue = await (await fetch(url(`/playback/${session}/queue`))).json();
      expect([queue.version, queue.next.length]).toEqual([version, count]);
      const works = (entries: { work: string }[] = []) => entries.map(({ work }) => work);
      return { now: queue.now.work, next: works(queue.next), list: works(queue.source?.next) };
    },
  };
}

test("a device plays a whole list, in its order or another, and keeps what's left", async () => {
  const { send, target, command, play, queue } = household();
  const den = "Den TV";
  const list = await send("/playlists", "POST", { title: "Friday", works: ["sintel", "spring", "charge", "wing-it"] });
  const from = { kind: "playlist" as const, id: list.id, at: 0 };
  await play(den, "sintel", { from, start_ms: 30_000 });
  const { session } = target(den).queue!;
  expect(await queue(den)).toEqual({ now: "sintel", next: [], list: ["spring", "charge", "wing-it"] });

  // Shuffled, starting with the title it plays: that plays on, and the shuffled titles take the list's place. One it
  // can't play is left out, and a show is its next episode.
  await play(den, "sintel", { start_ms: 0, then: ["wing-it", "gone", "short-takes", "charge"] });
  const episode = (await send("/shows/short-takes", "GET")).next.id;
  expect(await queue(den)).toEqual({ now: "sintel", next: ["wing-it", episode, "charge"], list: [] });
  expect(target(den).queue!.first!.work).toBe("wing-it");

  // Shuffled again, starting with that title, paused part way: it plays on from there, and the new order takes the
  // first one's place, after what was added by hand.
  await send(`/playback/${session}/queue`, "POST", { works: ["spring"], at: "last" });
  await command(den, { type: "pause" });
  await play(den, "sintel", { start_ms: 0, then: ["charge", "wing-it"] });
  expect(target(den)).toMatchObject({ state: { playing: "playing", position_ms: 30_000 }, queue: { session } });
  expect(await queue(den)).toEqual({ now: "sintel", next: ["spring", "charge", "wing-it"], list: [] });
  await play(den, "sintel", { start_ms: 0, then: ["wing-it", "short-takes", "charge"] });
  const [byHand] = (await send(`/playback/${session}/queue`, "GET")).next;
  await send(`/playback/${session}/queue/${byHand.id}`, "DELETE");

  // Changed from the cast menu, it says so.
  const { next } = await send(`/playback/${session}/queue`, "GET");
  await send(`/playback/${session}/queue/${next[1].id}`, "DELETE");
  expect(await queue(den)).toEqual({ now: "sintel", next: ["wing-it", "charge"], list: [] });

  // Paused, it stays; another title keeps Up next; stopped, it waits for the device's next title.
  await command(den, { type: "pause" });
  expect((await queue(den)).next).toEqual(["wing-it", "charge"]);
  await play(den, "spring");
  expect((await queue(den)).next).toEqual(["wing-it", "charge"]);
  await command(den, { type: "stop" });
  expect(target(den).queue).toBeNull();
  await play(den, "spring");
  expect((await queue(den)).next).toEqual(["wing-it", "charge"]);
  // The other device has a queue of its own.
  await play("Living Room Apple TV", "spring");
  expect((await queue("Living Room Apple TV")).next).toEqual([]);
  // As on a Bosh server, a cast title has no next or previous.
  await expect(command(den, { type: "next" })).rejects.toThrow();
  await expect(command(den, { type: "previous" })).rejects.toThrow();
});

test("a device lets its queue go after 15 minutes stopped, for a channel, and for another profile", async () => {
  await timed(async (later) => {
    const { send, target, command, play, queue } = household();
    const den = "Den TV";
    await play(den, "sintel", { then: ["spring"] });
    await command(den, { type: "stop" });
    later(16 * 60_000);
    await play(den, "sintel");
    expect((await queue(den)).next).toEqual([]);

    await play(den, "sintel", { then: ["spring"] });
    await send("/cast/channel", "POST", { device: target(den).device, channel: "llama-land" });
    expect(target(den).queue).toBeNull();
    await play(den, "charge");
    expect((await queue(den)).next).toEqual(["spring"]);

    await send("/auth/switch", "POST", { profile: "demo-riley" });
    expect(target(den).queue).toBeNull();
    expect(target(den).state.title).toBe("Charge");
  });
});

test("a title moved from the browser to a device takes its queue along", async () => {
  const { send, play, queue } = household();
  const here = await send("/play", "POST", { work: "sintel", device: "laptop" });
  await send(`/playback/${here.session}/queue`, "POST", { works: ["spring", "charge"], at: "last" });
  await play("Den TV", "sintel", { start_ms: 5000, queue_from: here.session });
  expect((await queue("Den TV")).next).toEqual(["spring", "charge"]);
  await send(`/playback/${here.session}/report`, "POST", { state: "stopped", position_ms: 5000 });
  const again = await send("/play", "POST", { work: "wing-it", device: "laptop" });
  expect((await send(`/playback/${again.session}/queue`, "GET")).next).toEqual([]);
});

test("a title the player moves to a device goes on there from its place, and one that isn't there is refused", async () => {
  const { send, target, queue } = household();
  const { id, device } = target("Living Room Apple TV");
  const here = await send("/play", "POST", { work: "sintel", device: "laptop" });
  await send(`/playback/${here.session}/queue`, "POST", { works: ["spring"], at: "last" });
  const cast = (work: string) => send("/cast", "POST", { device: id, work, start_ms: 5000, queue_from: here.session });
  expect(await cast("gone")).toMatchObject({ code: "not_found" });
  expect(target("Living Room Apple TV").state.playing).toBe("idle");
  expect(await cast("sintel")).toEqual({
    session: target("Living Room Apple TV").queue!.session,
    device,
    method: "direct",
    subtitles_left_out: false,
  });
  expect(target("Living Room Apple TV").state).toMatchObject({ work: "sintel", position_ms: 5000, playing: "playing" });
  expect((await queue("Living Room Apple TV")).next).toEqual(["spring"]);
});

test("a cast given up by its name stops, unless something else plays there since", async () => {
  const { send, target, play } = household();
  const [den, bedroom] = remote.targets.map(({ name }) => name) as [string, string];
  const cast = (id: string, to: string) =>
    send("/cast", "POST", { id, device: target(to).id, work: "sintel", start_ms: 0 });
  await cast("one", den);
  await cast("two", bedroom);
  await play(bedroom, "charge");
  await send("/cast/one", "DELETE");
  await send("/cast/two", "DELETE");
  expect(target(den).state.playing).toBe("idle");
  expect(target(bedroom).state.work).toBe("charge");
});

test("a channel moved to another device stops on the first, and nothing else there does", async () => {
  const { send, target, play } = household();
  const [den, bedroom] = remote.targets.map(({ name }) => name) as [string, string];
  const cast = (to: string, from: string[] = []) =>
    send("/cast/channel", "POST", {
      device: target(to).id,
      channel: "llama-land",
      moves_from: from.map((name) => target(name).id),
    });
  await cast(den);
  await cast(bedroom, [den]);
  expect(target(den).state.playing).toBe("idle");
  expect(target(bedroom).state.channel!.id).toBe("llama-land");
  await play(bedroom, "sintel");
  await cast(den, [bedroom]);
  expect(target(bedroom).state.work).toBe("sintel");
});
