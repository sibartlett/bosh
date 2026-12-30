// What the players keep alike (Player.tsx, downloads/OfflinePlayer.tsx,
// live/player/LivePlayer.tsx):
// the volume, kept for the next play, and whether the page is full screen.
import { useEffect, useState } from "react";
import { loadVolume, saveVolume, type Volume } from "./prefs";

const listeners = new Set<(volume: Volume) => void>();

export function watchVolume(listener: (volume: Volume) => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** The volume as last set here: `setVolume` keeps it for the next play too, `setVolumeNow` for this one only. */
export function useVolume() {
  const [volume, setVolumeNow] = useState<Volume>(loadVolume);
  const setVolume = (to: Volume) => {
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
