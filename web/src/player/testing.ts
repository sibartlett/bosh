// What the player's tests share: its videos, each waited for until the
// player listens to it. A video is drawn a moment before that, longer on a
// busy computer, and what it says meanwhile is heard by no one. A browser's
// own says nothing then: it has no file yet.
import { screen } from "@testing-library/react";
import { expect, vi } from "vitest";

/** What the player listens to each video for. React listens to it too, but from before it's on the page. */
const heard = new WeakMap<EventTarget, Set<string>>();
const hears = (video: EventTarget, event: string) => !!heard.get(video)?.has(event);

/** Before each test: notes what videos are listened to for, until its mocks are restored. */
export function noteListening() {
  const listen = EventTarget.prototype.addEventListener;
  vi.spyOn(HTMLMediaElement.prototype, "addEventListener").mockImplementation(function (
    this: HTMLMediaElement,
    ...listener: Parameters<typeof listen>
  ) {
    if (this.isConnected) heard.set(this, (heard.get(this) ?? new Set()).add(listener[0]));
    listen.apply(this, listener);
  });
}

/** The video of the stream playing. */
export const video = () => screen.getByLabelText("Video") as HTMLVideoElement;

/**
 * The video of the stream given its file, and the controls driving it: they
 * take it a render or two after the file is set, and listen last for its
 * picture in picture. After a stream failed, not `failed`, its video: that
 * stays on the page for a moment once the next stream is asked for, and what
 * happens to it then is heard by no one.
 */
export const streaming = (failed: HTMLVideoElement | null = null) =>
  vi.waitFor(() => {
    const now = video();
    expect(now).not.toBe(failed);
    expect(now.src).not.toBe("");
    expect(hears(now, "enterpictureinpicture")).toBe(true);
    return now;
  });

/** The video of the stream made ready beside the one playing, once the player listens to it: a moment after it's drawn. */
export const beside = () =>
  vi.waitFor(() => {
    const next = document.querySelector('video[aria-hidden="true"]')!;
    expect(next && hears(next, "canplay")).toBe(true);
    return next;
  });

/** The stream made ready beside the one playing says it can play, and takes over. */
export async function takeOver() {
  (await beside()).dispatchEvent(new Event("canplay"));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
}
