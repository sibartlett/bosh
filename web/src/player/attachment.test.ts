import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { attach, interrupt, localSeek, playingHere, reconnect, release, sample } from "./attachment";
import { closePlayer, openPlayer, receivingSession } from "./store";
import { Receiver, type Instruction } from "./synchronized";

const query = { type: "sample" as const, request: "probe", playback: "media", copy: "copy" };
const plan: Instruction = {
  work: "work",
  ticket: "ticket",
  session: "group",
  attached: "media",
  revision: 1,
  mode: "play",
  at_ms: 1150,
  position_ms: 90150,
  rate_per_mille: 1000,
  status: "waiting",
};
const clock = async () => 1000;
let cleanup: () => void;

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  closePlayer();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

function running() {
  openPlayer("work", null);
  const video = document.createElement("video");
  let paused = false;
  Object.defineProperties(video, { paused: { get: () => paused }, readyState: { value: 4 } });
  const pause = vi.spyOn(video, "pause").mockImplementation(() => {
    paused = true;
  });
  const play = vi.spyOn(video, "play").mockImplementation(async () => {
    paused = false;
  });
  const seek = vi.fn();
  const muted = vi.fn();
  const report = vi.fn();
  cleanup = playingHere(
    { video, position: () => 90000 + performance.now(), seek, report },
    "media",
    "copy",
    undefined,
    muted,
  );
  const send = vi.fn();
  const receiver = new Receiver(plan, "device", send, vi.fn(), (changed) => {
    changed(1000);
    return () => {};
  });
  return { video, pause, play, seek, receiver, send, muted, report };
}

async function following() {
  const source = running();
  const reading = sample(query, clock);
  vi.advanceTimersByTime(150);
  expect(await reading).toEqual({ ...query, at_ms: 1150, position_ms: 90150 });
  expect(attach(source.receiver)).toBe(true);
  expect(source.send).toHaveBeenCalledWith(expect.objectContaining({ state: "playing", playback: "media" }));
  expect(receivingSession()).toBe("group");
  return source;
}

test("a live element adopts and sheds a clock without a playback command", async () => {
  const { video, pause, play, seek, receiver } = await following();
  receiver.update({ ...plan, rate_per_mille: 990 });
  expect(video.playbackRate).toBe(0.99);
  release({ ...plan, revision: 2, release: true, ticket: "older" }, receiver);
  expect(receiver.active).toBe(true);
  release({ ...plan, revision: 2, release: true }, receiver);
  expect(receivingSession()).toBeUndefined();
  expect(video.playbackRate).toBe(1);
  expect(pause).not.toHaveBeenCalled();
  expect(play).not.toHaveBeenCalled();
  expect(seek).not.toHaveBeenCalled();
});

test("the first pause after joining does not count time spent watching as startup delay", async () => {
  const { receiver, send } = await following();
  vi.advanceTimersByTime(6000);
  receiver.update({ ...plan, revision: 2, mode: "pause", position_ms: 96150 });
  expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ state: "ready", delay_ms: 0 }));
  receiver.close();
});

test("a seek invalidates a measurement and a pending attachment", async () => {
  const { video, receiver, pause, seek, report } = running();
  expect(await sample({ ...query, copy: "other" }, clock)).toBeUndefined();
  const reading = sample(query, clock);
  video.dispatchEvent(new Event("seeking"));
  vi.advanceTimersByTime(150);
  expect(await reading).toBeUndefined();
  const next = sample(query, clock);
  vi.advanceTimersByTime(150);
  expect(await next).toBeDefined();
  video.dispatchEvent(new Event("waiting"));
  expect(attach(receiver)).toBe(false);
  receiver.close();
  release({ ...plan, release: true, revision: 2 });
  expect(report).toHaveBeenCalledOnce();
  expect(pause).not.toHaveBeenCalled();
  expect(seek).not.toHaveBeenCalled();
});

test("release during a group hold settles the latest seek and resumes", async () => {
  const { receiver, play, seek } = await following();
  receiver.update({ ...plan, revision: 2, mode: "prepare" });
  release({ ...plan, revision: 3, position_ms: 43000, release: true }, receiver);
  expect(seek).toHaveBeenLastCalledWith(43000);
  expect(play).toHaveBeenCalledOnce();
});

test.each(["pause", "seeking"])("a local %s during a socket interruption wins over a late release", async (event) => {
  const { receiver, video, play, seek } = await following();
  if (event === "seeking") receiver.update({ ...plan, revision: 2, mode: "prepare" });
  expect(interrupt(receiver)).toBe(true);
  expect(reconnect()).toEqual({ type: "reconnect", ticket: "ticket", playback: "media", work: "work" });
  seek.mockClear();
  if (event === "seeking") localSeek("media");
  else video.pause();
  video.dispatchEvent(new Event(event));
  release({ ...plan, revision: 3, position_ms: 43000, release: true });
  expect(reconnect()).toBeUndefined();
  expect(play).not.toHaveBeenCalled();
  expect(seek).not.toHaveBeenCalled();
});

test("reconnecting in motion sends a new reading without restarting playback", async () => {
  const { receiver, pause, seek, play } = await following();
  expect(interrupt(receiver)).toBe(true);
  const send = vi.fn();
  const restored = new Receiver({ ...plan, revision: 2 }, "device", send, vi.fn(), (changed) => {
    changed(1000);
    return () => {};
  });
  expect(attach(restored)).toBe(true);
  expect(send).toHaveBeenCalledWith(expect.objectContaining({ state: "playing", revision: 2 }));
  expect(pause).not.toHaveBeenCalled();
  expect(play).not.toHaveBeenCalled();
  expect(seek).not.toHaveBeenCalled();
  release({ ...plan, revision: 3, release: true }, restored);
});

test("a local pause is forwarded when a confirmed group reconnects", async () => {
  const { receiver, video, play } = await following();
  expect(interrupt(receiver)).toBe(true);
  video.pause();
  video.dispatchEvent(new Event("pause"));
  const restored = new Receiver({ ...plan, revision: 2 }, "device", vi.fn(), vi.fn(), (changed) => {
    changed(1000);
    return () => {};
  });
  const control = vi.spyOn(restored, "control").mockResolvedValue(undefined);
  expect(attach(restored)).toBe(true);
  expect(control).toHaveBeenCalledWith({ action: "pause" });
  expect(play).not.toHaveBeenCalled();
  restored.close();
});

test("the attached element reports an autoplay restriction on resume", async () => {
  const { receiver, play, muted, video } = await following();
  receiver.update({ ...plan, revision: 2, mode: "pause" });
  play.mockRejectedValueOnce(new DOMException("", "NotAllowedError"));
  receiver.update({ ...plan, revision: 3, mode: "play" });
  await vi.advanceTimersByTimeAsync(10);
  expect(muted).toHaveBeenCalledOnce();
  expect(video.muted).toBe(true);
  expect(play).toHaveBeenCalledTimes(2);
  receiver.close();
});

test.each([false, true])("only viewer seeks move peers after reconnect (viewer %s)", async (user) => {
  const { receiver, video } = await following();
  expect(interrupt(receiver)).toBe(true);
  if (user) localSeek("media");
  video.dispatchEvent(new Event("seeking"));
  video.dispatchEvent(new Event("seeked"));
  vi.advanceTimersByTime(8000);
  const restored = new Receiver({ ...plan, revision: 2 }, "device", vi.fn(), vi.fn(), (changed) => {
    changed(1000);
    return () => {};
  });
  const control = vi.spyOn(restored, "control").mockResolvedValue(undefined);
  expect(attach(restored)).toBe(true);
  if (user) expect(control).toHaveBeenCalledWith({ action: "seek", position_ms: 98150 });
  else expect(control).not.toHaveBeenCalled();
  restored.close();
});

test("the shared paused position wins if both sides paused during a socket loss", async () => {
  const { receiver, video, seek } = await following();
  expect(interrupt(receiver)).toBe(true);
  video.pause();
  video.dispatchEvent(new Event("pause"));
  const restored = new Receiver(
    { ...plan, mode: "pause", position_ms: 81000, revision: 2 },
    "device",
    vi.fn(),
    vi.fn(),
    (changed) => {
      changed(1000);
      return () => {};
    },
  );
  const control = vi.spyOn(restored, "control").mockResolvedValue(undefined);
  expect(attach(restored)).toBe(true);
  expect(control).not.toHaveBeenCalled();
  expect(seek).toHaveBeenLastCalledWith(81000);
  restored.close();
});

test.each(["release", "reconnect"])("play then pause during an interrupted hold wins on %s", async (end) => {
  const { receiver, video, play, seek } = await following();
  receiver.update({ ...plan, mode: "prepare", revision: 2 });
  expect(interrupt(receiver)).toBe(true);
  video.dispatchEvent(new Event("pause"));
  await video.play();
  video.dispatchEvent(new Event("play"));
  video.pause();
  video.dispatchEvent(new Event("pause"));
  play.mockClear();
  seek.mockClear();
  if (end === "release") {
    release({ ...plan, revision: 3, release: true, position_ms: 43000 });
  } else {
    const restored = new Receiver({ ...plan, revision: 3 }, "device", vi.fn(), vi.fn(), (changed) => {
      changed(1000);
      return () => {};
    });
    const control = vi.spyOn(restored, "control").mockResolvedValue(undefined);
    expect(attach(restored)).toBe(true);
    expect(control).toHaveBeenCalledWith({ action: "pause" });
    restored.close();
  }
  expect(play).not.toHaveBeenCalled();
  expect(seek).not.toHaveBeenCalled();
});

test("reconnecting before the native seek settles keeps the selected position", async () => {
  const { receiver, video, seek } = await following();
  expect(interrupt(receiver)).toBe(true);
  Object.defineProperty(video, "seeking", { value: true });
  expect(localSeek("media")).toBe(true);
  const restored = new Receiver({ ...plan, revision: 2, position_ms: 35000 }, "device", vi.fn(), vi.fn(), (changed) => {
    changed(1000);
    return () => {};
  });
  const control = vi.spyOn(restored, "control").mockResolvedValue(undefined);
  expect(attach(restored)).toBe(true);
  expect(seek).not.toHaveBeenCalled();
  expect(control).toHaveBeenCalledWith({ action: "seek", position_ms: 90150 });
  restored.close();
});
