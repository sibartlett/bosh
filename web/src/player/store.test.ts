// What has the small player's place, once a page under it has asked.
import { afterEach, expect, test } from "vitest";
import { closeLive, closePlayer, openAddress, openLive, openPlayer } from "./store";

afterEach(() => {
  closePlayer();
  closeLive();
});

test("a remote beside a film is opened in place of a remote, never of the film", () => {
  openPlayer("w1", null);
  openLive("ch1", null, "t1");
  expect(openAddress("film")).toBe("/play/w1");
  expect(openAddress("channel")).toBe("/live/watch/ch1?on=t1");
  closePlayer();
  expect(openAddress("film")).toBeNull();
});

test("a film and a channel playing here take each other's place", () => {
  openLive("ch1", null);
  expect(openAddress("film")).toBe("/live/watch/ch1");
  openPlayer("w1", null);
  expect(openAddress("channel")).toBe("/play/w1");
});
