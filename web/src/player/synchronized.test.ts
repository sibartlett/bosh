import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp, takeUp } from "../askedAs";
import { timingFor } from "./receiverTiming";
import type { components } from "../schema";
import { sampleOffset } from "./serverClock";
import { Receiver, type Instruction } from "./synchronized";

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  forgetTakenUp();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

test("the shortest round trip maps server time to the local midpoint, ignoring a failed sample", async () => {
  const signal = new AbortController().signal;
  const sample = vi
    .fn()
    .mockImplementationOnce(async () => {
      vi.advanceTimersByTime(60);
      return 800;
    })
    .mockImplementationOnce(async () => {
      vi.advanceTimersByTime(12);
      return 1066;
    })
    .mockRejectedValueOnce(new Error());
  expect(await sampleOffset(signal, sample)).toBe(1000);
  expect(sample).toHaveBeenCalledTimes(3);
});

const initial: Instruction = {
  session: "group",
  ticket: "private",
  work: "work",
  mode: "prepare",
  revision: 1,
  at_ms: 1000,
  position_ms: 1234,
  rate_per_mille: 1000,
  status: "waiting",
};
function player() {
  const video = document.createElement("video");
  const emit = (name: string) => video.dispatchEvent(new Event(name));
  let paused = true;
  Object.defineProperties(video, {
    paused: { get: () => paused },
    readyState: { value: 4, configurable: true },
  });
  const play = vi.spyOn(video, "play").mockImplementation(async () => {
    paused = false;
    emit("playing");
  });
  vi.spyOn(video, "pause").mockImplementation(() => {
    paused = true;
  });
  const readings: components["schemas"]["SyncReading"][] = [];
  const started = vi.fn();
  const muted = vi.fn();
  const seek = vi.fn((ms: number) => {
    video.currentTime = ms / 1000;
  });
  let wake!: (offset: number | null) => void;
  const receiver = new Receiver(
    initial,
    "device",
    (r) => readings.push(r),
    started,
    (changed) => {
      wake = changed;
      changed(1000);
      return () => {};
    },
  );
  const attach = (id: string) => receiver.attach({ video, position: () => video.currentTime * 1000, seek }, id, muted);
  attach("stream");
  const update = (patch: Partial<Instruction>) => receiver.update({ ...receiver.plan, ...patch });
  return { video, play, emit, readings, started, muted, seek, receiver, update, wake, attach };
}

test("hold, schedule once, apply live corrections, measure the playhead, then end only the named stream", () => {
  const { video, play, readings, seek, receiver, update, emit } = player();
  expect(readings[0]).toMatchObject({
    ticket: "private",
    revision: 1,
    session: "group",
    state: "ready",
    playback: "stream",
    position_ms: 1234,
    at_ms: 1000,
  });
  update({ mode: "play", revision: 2, at_ms: 1500 });
  vi.advanceTimersByTime(499);
  update({ rate_per_mille: 1040, status: "catching_up" });
  expect(play).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(play).toHaveBeenCalledOnce();
  expect(video.playbackRate).toBe(1.04);
  expect(readings.at(-1)).toMatchObject({ state: "playing", at_ms: 1500, rate_per_mille: 1040 });
  video.currentTime = 1.7869;
  vi.advanceTimersByTime(500);
  expect(readings.at(-1)).toMatchObject({ position_ms: 1787, at_ms: 2000 });
  update({ rate_per_mille: 1000, status: "in_sync" });
  expect(video.playbackRate).toBe(1);
  expect(seek).toHaveBeenCalledOnce();
  vi.advanceTimersByTime(20);
  emit("waiting");
  expect(readings.at(-1)?.state).toBe("buffering");
  vi.advanceTimersByTime(20);
  emit("playing");
  receiver.end("other");
  expect(readings.at(-1)?.state).toBe("playing");
  vi.advanceTimersByTime(20);
  receiver.end("stream");
  expect(readings.at(-1)?.state).toBe("ended");
  receiver.close();
  const count = readings.length;
  emit("playing");
  vi.advanceTimersByTime(5000);
  expect(readings).toHaveLength(count);
});

test("a seek or pause supersedes a start, including across sleep and a delayed timer", () => {
  const { receiver, video, update, wake, play, readings } = player();
  update({ mode: "play", revision: 2, at_ms: 1500 });
  update({ mode: "pause", revision: 3, position_ms: 8000 });
  update({ mode: "play", revision: 2, position_ms: 0 });
  vi.advanceTimersByTime(1000);
  expect(play).not.toHaveBeenCalled();
  expect(readings.at(-1)).toMatchObject({ revision: 3, state: "ready", position_ms: 8000 });
  update({ mode: "play", revision: 4, at_ms: 2800 });
  wake(null);
  vi.advanceTimersByTime(1200);
  expect(play).not.toHaveBeenCalled();
  wake(2000);
  expect(video.currentTime).toBe(9.4);
  expect(play).toHaveBeenCalledOnce();
  update({ mode: "pause", revision: 5, position_ms: 3000 });
  expect(video.paused).toBe(true);
  expect(video.currentTime).toBe(3);
  receiver.close();
});

test("a late autoplay refusal cannot mute a newer plan, and a real refusal uses the local muted retry", async () => {
  const { receiver, video, update, play, muted } = player();
  const denied = new DOMException("", "NotAllowedError");
  play.mockRejectedValueOnce(denied);
  update({ mode: "play", revision: 2 });
  update({ mode: "pause", revision: 3 });
  await vi.advanceTimersByTimeAsync(10);
  expect(muted).not.toHaveBeenCalled();
  play.mockRejectedValueOnce(denied);
  update({ mode: "play", revision: 4 });
  await vi.advanceTimersByTimeAsync(10);
  expect(muted).toHaveBeenCalledOnce();
  expect(video.muted).toBe(true);
  expect(play).toHaveBeenCalledTimes(3);
  receiver.close();
});

test("a second autoplay refusal waits through new plans for a press, or fails a hidden handoff", async () => {
  for (const staged of [false, true]) {
    const { receiver, update, readings, play } = player();
    receiver.staged = staged;
    const denied = new DOMException("", "NotAllowedError");
    play.mockRejectedValueOnce(denied).mockRejectedValueOnce(denied);
    update({ mode: "play", revision: 2 });
    await vi.advanceTimersByTimeAsync(20);
    expect(readings.at(-1)?.state).toBe(staged ? "failed" : "buffering");
    if (!staged) {
      update({ mode: "prepare", revision: 3 });
      expect(readings.at(-1)?.state).toBe("buffering");
      expect(receiver.paused()).toBe(true);
      update({ mode: "play", revision: 4 });
      expect(play).toHaveBeenCalledTimes(2);
      await receiver.control({ action: "resume" });
      await vi.advanceTimersByTimeAsync(10);
      expect(receiver.paused()).toBe(false);
      expect(readings.at(-1)?.state).toBe("playing");
    }
    receiver.close();
  }
});

test("an interrupted play can restart without counting a late seek as startup delay", async () => {
  const { receiver, update, play, readings } = player();
  play.mockRejectedValueOnce(new DOMException("", "AbortError"));
  update({ mode: "play", revision: 2 });
  await vi.advanceTimersByTimeAsync(150);
  expect(play).toHaveBeenCalledTimes(2);
  expect(readings.at(-1)?.state).toBe("playing");
  update({ mode: "pause", revision: 3 });
  expect(readings.at(-1)?.delay_ms).toBe(0);
  const start = play.getMockImplementation()!;
  play.mockImplementationOnce(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
    await start();
  });
  update({ mode: "play", revision: 4, at_ms: 1050 });
  await vi.advanceTimersByTimeAsync(350);
  expect(readings.at(-1)?.state).toBe("playing");
  update({ mode: "prepare", revision: 5 });
  expect(readings.at(-1)?.delay_ms).toBe(0);
  receiver.close();
});

test("measure motion after playing and reuse only this tab's reliable release delay", () => {
  const first = player();
  first.update({ mode: "play", revision: 2, at_ms: 1500 });
  vi.advanceTimersByTime(500);
  for (const advance of [58, 158, 258]) {
    first.video.currentTime = (1234 + advance) / 1000;
    vi.advanceTimersByTime(100);
  }
  first.receiver.close();
  const next = player();
  next.update({ mode: "play", revision: 2, at_ms: 2500 });
  vi.advanceTimersByTime(657);
  expect(next.play).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(next.play).toHaveBeenCalledOnce();
  expect(next.readings.some((r) => r.state === "playing")).toBe(false);
  next.update({ mode: "pause", revision: 3 });
  vi.advanceTimersByTime(50);
  expect(next.video.paused).toBe(true);
  next.receiver.close();
});

test("a noisy delay retires, network variation still reserves time, and the tab forgets old profiles", () => {
  const first = timingFor("first");
  first.seek.record(55);
  first.network.record(5);
  first.network.record(175);
  expect(first.network.slowest()).toBe(175);
  expect(first.resume.estimate()).toBeUndefined();
  expect(timingFor("first").seek.estimate()).toBe(55);
  first.seek.record(98);
  expect(first.seek.estimate()).toBeUndefined();
  for (let i = 0; i < 4; i++) first.seek.record(96);
  expect(first.seek.estimate()).toBe(96);
  expect(timingFor("second").seek.estimate()).toBeUndefined();
  const next = timingFor("first");
  next.seek.record(40);
  vi.setSystemTime(Date.now() + 30 * 60_000);
  expect(next.seek.estimate()).toBeUndefined();
  next.startup.record(100);
  takeUp("elsewhere");
  expect(timingFor("first").startup.estimate()).toBeUndefined();
});

test("a stall interrupts the timing observation", () => {
  const screen = player();
  screen.update({ mode: "play", revision: 2, at_ms: 1500 });
  vi.advanceTimersByTime(500);
  screen.emit("waiting");
  for (const advance of [58, 158, 258]) {
    screen.video.currentTime = (1234 + advance) / 1000;
    vi.advanceTimersByTime(100);
  }
  expect(timingFor("device").startup.estimate()).toBeUndefined();
  screen.receiver.close();
});

test("a slow cold release confirms a staged handoff before reporting a settled speed", async () => {
  const screen = player();
  screen.receiver.staged = true;
  const play = screen.play.getMockImplementation()!;
  screen.play.mockImplementationOnce(async () => {
    await new Promise((resolve) => setTimeout(resolve, 150));
    await play();
  });
  screen.update({ mode: "play", revision: 2, at_ms: 1500 });
  await vi.advanceTimersByTimeAsync(650);
  expect(screen.started).toHaveBeenCalledOnce();
  expect(screen.readings.at(-1)).toMatchObject({ state: "playing", at_ms: 1650 });
  expect(screen.readings.at(-1)?.rate_per_mille).toBeUndefined();
  for (const advance of [50, 150, 250, 350]) {
    screen.video.currentTime = (1234 + advance) / 1000;
    vi.advanceTimersByTime(advance === 50 ? 50 : 100);
  }
  // The last observation shares a millisecond with the heartbeat.
  vi.advanceTimersByTime(150);
  expect(screen.readings.at(-1)).toMatchObject({ state: "playing", rate_per_mille: 1000 });
  expect(timingFor("device").startup.estimate()).toBe(150);
  screen.update({ rate_per_mille: 1050 });
  expect(screen.video.playbackRate).toBe(1.05);
  screen.receiver.close();
});

test("late release waits cannot train startup, and a play-to-play seek has its own estimate", () => {
  const screen = player();
  vi.advanceTimersByTime(200);
  screen.update({ mode: "play", revision: 2, at_ms: 1000 });
  vi.advanceTimersByTime(200);
  for (const advance of [60, 160, 260]) {
    screen.video.currentTime = (1434 + advance) / 1000;
    vi.advanceTimersByTime(100);
  }
  const delays = timingFor("device");
  expect(delays.startup.estimate()).toBeUndefined();
  screen.update({ mode: "play", revision: 3, at_ms: 2000, position_ms: 12000 });
  vi.advanceTimersByTime(300);
  for (const advance of [60, 160, 260]) {
    screen.video.currentTime = (12000 + advance) / 1000;
    vi.advanceTimersByTime(100);
  }
  expect(delays.seek.estimate()).toBe(40);
  expect(delays.startup.estimate()).toBeUndefined();
  screen.receiver.close();
});

test("a browser ignoring a fractional rate stops fast reporting on the normal plan", () => {
  const screen = player();
  Object.defineProperty(screen.video, "playbackRate", { get: () => 1, set: () => {} });
  screen.update({ mode: "play", revision: 2, at_ms: 1500 });
  vi.advanceTimersByTime(500);
  screen.update({ rate_per_mille: 1050 });
  vi.advanceTimersByTime(1000);
  screen.update({ rate_per_mille: 1000 });
  const count = screen.readings.length;
  vi.advanceTimersByTime(2000);
  expect(screen.readings.length - count).toBe(2);
  screen.receiver.close();
});

test("neither aligned nor drifting readings establish speed during release", () => {
  const screen = player();
  screen.update({ mode: "play", revision: 2, at_ms: 1500 });
  vi.advanceTimersByTime(500);
  for (const position of [1234, 1264, 1434]) {
    screen.video.currentTime = position / 1000;
    screen.emit("playing");
    expect(screen.readings.at(-1)?.rate_per_mille).toBeUndefined();
    vi.advanceTimersByTime(100);
  }
  screen.receiver.close();
});
