// What the players keep alike (Player.tsx, downloads/OfflinePlayer.tsx,
// live/player/LivePlayer.tsx):
// the volume, kept for the next play, and whether the page is full screen.
import { useEffect, useState } from "react";
import { loadVolume, saveVolume, type Volume } from "./prefs";

let current: Volume | undefined;
const listeners = new Set<(volume: Volume) => void>();

/** The volume as last set here: `setVolume` keeps it for the next play too, `setVolumeNow` for this one only. */
export function useVolume(staged = false) {
  const [volume, setVolumeNow] = useState<Volume>(() => (staged && current) || loadVolume());
  // Storage may be unavailable, and a browser-forced mute belongs to this play.
  useEffect(() => {
    if (staged) return;
    current = volume;
    return () => {
      if (current === volume) current = undefined;
    };
  }, [volume, staged]);
  // A remote may change the volume while a replacement loads.
  useEffect(() => {
    if (!staged) return;
    listeners.add(setVolumeNow);
    return () => void listeners.delete(setVolumeNow);
  }, [staged]);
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
