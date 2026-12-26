// Picture-in-picture: whether the video plays in the browser's small window,
// and the subtitles' size there.
import { useEffect, useState } from "react";
import { redrawCues } from "./cueLift";
import type { Handle } from "./media";
import { pipCueSize, type SubtitleStyle } from "./prefs";

/** Whether `handle`'s video plays in picture-in-picture; its window's height and `style`'s size of subtitles there, null out of one. */
export function usePip(handle: Handle | null, style: SubtitleStyle) {
  const [pip, setPip] = useState(false);
  // The picture-in-picture window's height: subtitles are sized from it
  // there, not from this window, which would fill a small one with them.
  const [pipHeight, setPipHeight] = useState<number | null>(null);
  const pipOffered = typeof document !== "undefined" && document.pictureInPictureEnabled === true;
  useEffect(() => {
    const video = handle?.video;
    if (!video) return;
    let window: PictureInPictureWindow | null = null;
    const resized = () => setPipHeight(window?.height || null);
    const enter = (event: Event) => {
      setPip(true);
      window?.removeEventListener("resize", resized);
      window = (event as PictureInPictureEvent).pictureInPictureWindow ?? null;
      window?.addEventListener("resize", resized);
      resized();
    };
    const leave = () => {
      setPip(false);
      window?.removeEventListener("resize", resized);
      window = null;
      setPipHeight(null);
    };
    video.addEventListener("enterpictureinpicture", enter);
    video.addEventListener("leavepictureinpicture", leave);
    return () => {
      video.removeEventListener("enterpictureinpicture", enter);
      video.removeEventListener("leavepictureinpicture", leave);
      // A new stream takes over in a new video, and the old one's window
      // closes with it, unheard: the player's sizes come back.
      if (window) leave();
    };
  }, [handle]);
  const pipSize = pipHeight === null ? null : pipCueSize(style.size, pipHeight);
  // The subtitle already showing takes its size there, and a style chosen meanwhile, at once.
  useEffect(() => {
    if (pipSize !== null && handle) redrawCues(handle.video);
  }, [handle, pipSize, style]);
  const togglePip = () => {
    if (document.pictureInPictureElement) void document.exitPictureInPicture().catch(() => undefined);
    else void handle?.video.requestPictureInPicture?.().catch(() => undefined);
  };
  return { pip, pipHeight, pipSize, pipOffered, togglePip };
}
