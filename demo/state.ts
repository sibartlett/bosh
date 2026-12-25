import type { components } from "../web/src/schema";
import type { Choices } from "./playback";
import type { DemoPlaylist } from "./playlists";
import { showId } from "./series";
import { ownerId } from "./household";
import { clearDemoClock, day, demoStorageKey as key } from "./clock";
import { keep, stopKeeping } from "./storage";

export interface WatchState {
  position: number;
  watched: boolean;
  hidden?: boolean;
  times?: number;
  /** When it was last marked or played to its end, for Home's Because you watched. */
  at?: number;
  /** When its place was last kept: after `at`, it's of a play since. */
  played?: number;
}

/** What Account → Profile changes of a profile, beside its look and autoplay. */
export const profileFields = [
  "name",
  "language",
  "interface_language",
  "audio_language",
  "subtitle_language",
  "subtitles",
] as const;

export interface State {
  watch: Record<string, WatchState>;
  list: string[];
  /** Whether the sample films were put in My List. */
  listed?: boolean;
  read?: Record<number, boolean>;
  follows?: Record<string, boolean | null>;
  /** When each followed show's last episode arrives. Zero while the viewer has begun it first. */
  arrivals?: Record<string, number>;
  playlists?: DemoPlaylist[];
  /** The profile's own ratings, 1 to 10, by work. */
  ratings?: Record<string, number>;
  /** Its look and whether it plays on, as Settings → Appearance and the queue set them. */
  appearance?: Partial<components["schemas"]["AppearanceView"]>;
  autoplay?: boolean;
  /** Its details as Account → Profile set them. */
  details?: Partial<Pick<components["schemas"]["ProfileView"], (typeof profileFields)[number]>>;
  /** The subtitles and quality it chose for the sample episode, the one title with any to choose. */
  sampleChoices?: Choices;
  /** Live TV: its starred channels, and those it watched, most recent first. */
  favorites?: string[];
  recentChannels?: string[];
}

/** In every profile's My List to begin with: the films its sample notifications tell of (notices.ts). */
const listed = ["wing-it", "charge", "spring"];

const fresh = (): State => ({
  watch: {
    "big-buck-bunny": { position: 0, watched: true, times: 4, at: Date.now() - 7 * day },
    "wing-it": { position: 0, watched: true, times: 2, at: Date.now() - day },
    "coffee-run": { position: 47_000, watched: false },
    sintel: { position: 302_000, watched: false },
    "llama-drama": { position: 0, watched: true, times: 1, at: Date.now() - 2 * day },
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
  // The first demo kept these choices for Caminandes alone.
  const { following, episodeArrivesAt, ...state } = stored(id) as State & {
    following?: boolean | null;
    episodeArrivesAt?: number;
  };
  if (following != null) state.follows = { [showId]: following };
  if (episodeArrivesAt != null) state.arrivals = { [showId]: episodeArrivesAt };
  // Once, so a film taken off stays off, and for a visit saved before there were any too.
  if (!state.listed) {
    state.list.push(...listed.filter((work) => !state.list.includes(work)));
    state.listed = true;
  }
  return state;
}

/** The labels to begin with: the sample ones, or those an earlier version of the demo kept in Alex's state. */
export function startingLabels(): Record<string, string[]> {
  const { labels } = stored(ownerId) as State & { labels?: Record<string, string[]> };
  return labels ?? { spring: ["Family night"], caminandes: ["Family night", "Shorts"], "wing-it": ["Shorts"] };
}

export function save(state: State, id: string) {
  keep(forProfile(id), JSON.stringify(state));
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
  return keep(ageKey(id), JSON.stringify(limit));
}

export function reset() {
  stopKeeping();
  clearDemoClock();
  try {
    for (const name of Object.keys(localStorage)) {
      if (name === key || name.startsWith(`${key}:`)) localStorage.removeItem(name);
    }
  } catch {
    // Reloading also clears the in-memory state.
  }
}
