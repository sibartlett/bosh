import type { components } from "../web/src/schema";
import type { DemoPlaylist } from "./playlists";
import { ownerId } from "./household";
import { clearDemoClock, demoStorageKey as key } from "./clock";

let resetting = false;

export interface WatchState {
  position: number;
  watched: boolean;
  hidden?: boolean;
  /** When it was last marked or played to its end, for Home's Because you watched. */
  at?: number;
}

export interface State {
  watch: Record<string, WatchState>;
  list: string[];
  /** Whether the sample films were put in My List. */
  listed?: boolean;
  read?: Record<number, boolean>;
  /** Explicit choice for Caminandes, the only show. */
  following?: boolean | null;
  /** Only Alex, the household's sole main profile, sees and edits labels. */
  labels?: Record<string, string[]>;
  playlists?: DemoPlaylist[];
  /** The profile's own ratings, 1 to 10, by work. */
  ratings?: Record<string, number>;
  /** Its look and whether it plays on, as Settings → Appearance and the queue set them. */
  appearance?: Partial<components["schemas"]["AppearanceView"]>;
  autoplay?: boolean;
  /** Live TV: its starred channels, and those it watched, most recent first. */
  favorites?: string[];
  recentChannels?: string[];
}

/** In every profile's My List to begin with: the films its sample notifications tell of (notices.ts). */
const listed = ["wing-it", "charge", "spring"];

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

function stored(id: string): State {
  try {
    const saved = localStorage.getItem(forProfile(id));
    if (saved) return JSON.parse(saved) as State;
  } catch {
    // The demo works for this visit even when storage is unavailable.
  }
  return id === ownerId ? fresh() : { watch: {}, list: [] };
}

export function load(id: string): State {
  const state = stored(id);
  // Once, so a film taken off stays off, and for a visit saved before there were any too.
  if (!state.listed) {
    state.list.push(...listed.filter((work) => !state.list.includes(work)));
    state.listed = true;
  }
  if (id === ownerId)
    state.labels ??= { spring: ["Family night"], caminandes: ["Family night", "Shorts"], "wing-it": ["Shorts"] };
  return state;
}

export function save(state: State, id: string) {
  if (resetting) return;
  try {
    localStorage.setItem(forProfile(id), JSON.stringify(state));
  } catch {
    // Keep using the current in-memory state.
  }
}

type AgeLimit = components["schemas"]["AgeLimit"];
const ageKey = (id: string) => `${key}:age-limit:${id}`;

/**
 * A profile's age limit as its main profile last set it, or `undefined` for none set: under its own key, apart from
 * the profile's state, so a tab open on the profile doesn't write an older one back.
 */
export function loadAgeLimit(id: string): AgeLimit | null | undefined {
  try {
    const saved = localStorage.getItem(ageKey(id));
    if (saved) return JSON.parse(saved) as AgeLimit | null;
  } catch {
    // None kept: the household keeps it for this visit.
  }
  return undefined;
}

/** Moves a limit earlier versions of the demo kept in the profile's state to its own key, once. */
export function moveAgeLimit(id: string) {
  const { ageLimit, ...rest } = load(id) as State & { ageLimit?: AgeLimit | null };
  if (ageLimit === undefined) return;
  if (loadAgeLimit(id) === undefined) saveAgeLimit(id, ageLimit);
  save(rest, id);
}

/** Whether it was kept. */
export function saveAgeLimit(id: string, limit: AgeLimit | null): boolean {
  if (resetting) return false;
  try {
    localStorage.setItem(ageKey(id), JSON.stringify(limit));
    return true;
  } catch {
    return false;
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
