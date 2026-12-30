// What the players keep alike (Player.tsx, downloads/OfflinePlayer.tsx,
// live/player/LivePlayer.tsx):
// the volume, kept for the next play, and whether the page is full screen.
import type { Receiver } from "./synchronized";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { loadVolume, saveVolume, type Volume } from "./prefs";

let onScreen: { now: Volume; choice: Volume } | undefined;
const listeners = new Set<(volume: Volume) => void>();

/** The volume as last set here: `setVolume` keeps it for the next play too, `setVolumeNow` for this one only. */
export function useVolume(staged = false, receiver?: Receiver) {
  // A browser-forced mute follows the current play. Only the user's
  // choice follows the queue to a new title.
  const [choice] = useState(() => (staged && onScreen?.choice) || receiver?.volume || loadVolume());
  const [volume, setVolumeNow] = useState(() => (staged && onScreen?.now) || choice);
  const latest = useRef({ now: volume, choice }).current;
  // Only the play on screen supplies a replacement's initial volume.
  // Update it in the command itself, before a handoff can render.
  useLayoutEffect(() => {
    latest.now = volume;
  }, [volume, latest]);
  useLayoutEffect(() => {
    if (staged) {
      if (receiver) receiver.volume = latest.choice;
      const follow = (to: Volume) => {
        latest.choice = to;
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
  }, [staged, receiver, latest]);
  const setVolume = (to: Volume) => {
    latest.now = latest.choice = to;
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
