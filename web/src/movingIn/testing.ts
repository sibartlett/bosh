// A move from Plex as the server tells of it, for tests: Moving in's own, and the forms' (../forms).
import type { components } from "../schema";

export const minutes = (n: number) => Date.UTC(2026, 10, 23, 15, n);

export const progress = (more: object = {}) => ({
  libraries: [{ section: "1", title: "Movies", library: "lib-movies", made: false }],
  people: [
    {
      plex_user: "u-sam",
      name: "Sam",
      state: "read",
      becomes: "profile",
      profile: "p",
      watched: 400,
      resume_points: 12,
      ratings: 30,
      playlists: 2,
      plays: 950,
      plays_not_found: 4,
    },
    {
      plex_user: "u-robin",
      name: "Robin",
      state: "read",
      becomes: "account",
      account: "a2",
      profile: "p2",
      watched: 120,
      resume_points: 4,
      ratings: 9,
      playlists: 0,
      plays: 1,
      plays_not_found: 0,
    },
  ],
  titles: { read: 900, found: 890, not_found: 10 },
  care: {
    collections: [],
    playlists: [],
    recording_rules: [],
    matches: {
      matched: 0,
      changed: 0,
      kept_here: 0,
      // The server leaves out an empty `not_kept`.
    } as components["schemas"]["MatchCounts"],
    edits: { fields: 0, labeled: 0, works: 0, kept_here: 0, not_kept: {} },
    artwork: { pictures: 0, kept_here: 0, overlays_left: 0, unreadable: 0 },
    markers: { copies: 0, had_own: 0, parts: 0 },
    done: [],
    problems: [],
  },
  steps: [],
  ...more,
});

const STEPS = [
  "backup",
  "libraries",
  "people",
  "reading",
  "finding",
  "plays",
  "collections",
  "playlists",
  "edits",
  "artwork",
  "markers",
  "recordings",
  "report",
];

export function run(more: object = {}) {
  return {
    id: "r1",
    kind: "first",
    server_id: "m1",
    server_name: "DS920",
    started: minutes(0),
    step: "reading",
    steps: STEPS,
    progress: progress(),
    ...more,
  };
}

export function move(more: object = {}) {
  return { state: "none", signed_in: false, report: false, run: null, undo: null, ...more };
}
