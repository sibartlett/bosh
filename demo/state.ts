import type { components } from "../web/src/schema";
import type { DemoPlaylist } from "./playlists";
import { ownerId } from "./household";
import { clearDemoClock, demoStorageKey as key } from "./clock";

let resetting = false;

export interface WatchState {
  position: number;
  watched: boolean;
  hidden?: boolean;
}

export interface State {
  watch: Record<string, WatchState>;
  list: string[];
  playlists?: DemoPlaylist[];
  ageLimit?: components["schemas"]["AgeLimit"] | null;
  /** The profile's own ratings, 1 to 10, by work. */
  ratings?: Record<string, number>;
  /** Its look and whether it plays on, as Settings → Appearance and the queue set them. */
  appearance?: Partial<components["schemas"]["AppearanceView"]>;
  autoplay?: boolean;
  /** Live TV: its starred channels, and those it watched, most recent first. */
  favorites?: string[];
  recentChannels?: string[];
}

const fresh = (): State => ({
  watch: {
    "coffee-run": { position: 47_000, watched: false },
    sintel: { position: 302_000, watched: false },
    "llama-drama": { position: 0, watched: true },
    "gran-dillama": { position: 62_000, watched: false },
  },
  list: [],
});

const forProfile = (id: string) => (id === ownerId ? key : `${key}:${id}`);
const profileKey = `${key}:profile`;

export function selectedProfile() {
  try {
    return localStorage.getItem(profileKey) ?? ownerId;
  } catch {
    return ownerId;
  }
}

export function selectProfile(id: string) {
  try {
    localStorage.setItem(profileKey, id);
  } catch {
    // The profile remains selected for this page visit.
  }
}

export function load(id: string): State {
  try {
    const saved = localStorage.getItem(forProfile(id));
    if (saved) return JSON.parse(saved) as State;
  } catch {
    // The demo works for this visit even when storage is unavailable.
  }
  return id === ownerId ? fresh() : { watch: {}, list: [] };
}

export function save(state: State, id: string) {
  if (resetting) return;
  try {
    localStorage.setItem(forProfile(id), JSON.stringify(state));
  } catch {
    // Keep using the current in-memory state.
  }
}

export function reset() {
  resetting = true;
  clearDemoClock();
  try {
    for (const name of Object.keys(localStorage)) {
      if (name === key || name.startsWith(`${key}:`)) localStorage.removeItem(name);
    }
  } catch {
    // Reloading also clears the in-memory state.
  }
}
