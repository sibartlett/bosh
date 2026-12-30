// What the players keep alike (Player.tsx, downloads/OfflinePlayer.tsx,
// live/player/LivePlayer.tsx):
// the volume, kept for the next play, and whether the page is full screen.
import type { Receiver } from "./synchronized";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { loadVolume, saveVolume, type Volume } from "./prefs";

let onScreen: { current: Volume } | undefined;
const listeners = new Set<(volume: Volume) => void>();

/** The volume as last set here: `setVolume` keeps it for the next play too, `setVolumeNow` for this one only. */
export function useVolume(staged = false, receiver?: Receiver) {
  const [volume, setVolumeNow] = useState<Volume>(
    () => (staged && onScreen?.current) || receiver?.volume || loadVolume(),
  );
  const latest = useRef(volume);
  // Only the play on screen supplies a replacement's initial volume.
  // Update the ref in the command itself, before a handoff can render.
  useLayoutEffect(() => {
    latest.current = volume;
  }, [volume]);
  useLayoutEffect(() => {
    if (staged) {
      const follow = (to: Volume) => {
        if (receiver) receiver.volume = to;
        setVolumeNow(to);
      };
      listeners.add(follow);
      return () => void listeners.delete(follow);
    }
    onScreen = latest;
    return () => {
      if (onScreen === latest) onScreen = undefined;
    };
  }, [staged, receiver]);
  const setVolume = (to: Volume) => {
    latest.current = to;
    if (receiver) receiver.volume = to;
    setVolumeNow(to);
    saveVolume(to);
    for (const listener of listeners) listener(to);
  };
  return { volume, setVolume, setVolumeNow };
}

/** Whether something on the page is full screen, as the browser says. */
export function useFullScreen(): boolean {
  const [fullScreen, setFullScreen] = useState(false);
  useEffect(() => {
    const changed = () => setFullScreen(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", changed);
    return () => document.removeEventListener("fullscreenchange", changed);
  }, []);
  return fullScreen;
}
