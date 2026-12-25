// Moving in from Plex's data (specs/moving-in.md#the-api): the move's
// state, what was found, the sign-in, the report, and the choices made on
// the way, kept for the visit (never a PIN), so a reload or a restart
// keeps them.
import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { api, call, Failure } from "../api";
import type { components } from "../schema";

type Schemas = components["schemas"];
export type MoveState = Schemas["MoveState"];
export type RunInfo = Schemas["RunInfo"];
export type Progress = Schemas["Progress"];
export type PersonProgress = Schemas["PersonProgress"];
export type Plan = Schemas["Plan"];
export type PlanAnswer = Schemas["PlanAnswer"];
export type PlanLibrary = Schemas["PlanLibrary"];
export type PlanPerson = Schemas["PlanPerson"];
export type PlanFolder = Schemas["PlanFolder"];
export type ServerInfo = Schemas["PlexServer"];
export type SignInState = Schemas["SignInState"];
export type Becomes = Schemas["Becomes"];
export type Bring = Schemas["Bring"];
export type StartRequest = Schemas["StartRequest"];
export type CollectionBrought = Schemas["CollectionBrought"];
export type PlaylistBrought = Schemas["PlaylistBrought"];
export type Care = Schemas["Care"];
export type StepProgress = Schemas["StepProgress"];
export type TitleCounts = Schemas["TitleCounts"];

/** The report, as the server writes it (moving-in.md#progress-and-the-report). */
export type Report = {
  run: string;
  kind: string;
  server_name: string;
  started: number;
  ended: number;
  backup?: string | null;
  libraries: ReportLibrary[];
  people: PersonProgress[];
  titles: TitleCounts;
  steps: StepProgress[];
  bring: Bring;
  care: Omit<Care, "done">;
};

export type ReportLibrary = {
  section: string;
  title: string;
  library?: string | null;
  made: boolean;
  problem?: string | null;
  titles: number;
  found: number;
  not_found: number;
  titles_not_found: NotFound[];
  collections: number;
  edited: number;
  pictures: number;
  markers: number;
};

export type NotFound = {
  kind: string;
  title: string;
  year?: number | null;
  show?: string | null;
  season?: number | null;
  episode?: number | null;
  why: string;
};

/** Where Moving in lives in Settings. */
export const area = "/settings/moving-in";

/** How long the report is kept after a move ends. */
export const REPORT_KEPT_MS = 7 * 24 * 3600 * 1000;

/** How often the move is asked again while it runs, besides the events. */
export const runningEvery = 3000;
/** How often looking through Plex, and Plex's sign-in window, are asked again. */
export const lookingEvery = 1500;
export const signInEvery = 2000;

export const moveQuery = {
  queryKey: ["moving-in"],
  queryFn: () => call(api.GET("/api/v1/moving-in/plex")),
};

/** Forgets what's known of the move: who's signed in to Plex now can change what it waits for. */
export function askTheMoveAgain(client: QueryClient) {
  void client.resetQueries({ queryKey: moveQuery.queryKey, exact: true });
}

export const planQuery = {
  queryKey: ["moving-in", "plan"],
  queryFn: () => call(api.GET("/api/v1/moving-in/plex/plan")),
};

export const signInQuery = {
  queryKey: ["moving-in", "sign-in"],
  queryFn: () => call(api.GET("/api/v1/moving-in/plex/sign-in")),
};

export const serversQuery = {
  queryKey: ["moving-in", "servers"],
  queryFn: () => call(api.GET("/api/v1/moving-in/plex/servers")),
};

export const reportQuery = {
  queryKey: ["moving-in", "report"],
  queryFn: async () => (await call(api.GET("/api/v1/moving-in/plex/report"))) as unknown as Report,
};

/** The recording rules a move left waiting for Live TV: it had none. */
export function waitingForLive(care: Pick<Care, "recording_rules"> | undefined) {
  return (care?.recording_rules ?? []).filter((r) => !r.made && r.why === "live_tv_not_set_up");
}

/** Whether a move is under way: running, or waiting for Plex or a sign-in. */
export function underWay(state: MoveState["state"] | undefined): boolean {
  return state === "running" || state === "waiting_for_plex" || state === "needs_sign_in";
}

/** The server's code for a failure (`plex_signed_out`), if it gave one. */
export function codeOf(error: unknown): string | undefined {
  return error instanceof Failure ? error.code : undefined;
}

/** Whether Plex's sign-in is gone (never made, or forgotten with a restart). */
export function signedOut(error: unknown): boolean {
  return codeOf(error) === "plex_signed_out";
}

/** Which Plex person or library a refused choice is about (`details.about`). */
export function aboutOf(error: unknown): string | undefined {
  if (!(error instanceof Failure)) return undefined;
  const about = error.details.about;
  return typeof about === "string" ? about : undefined;
}

/** What a step brought by name, as a number. */
export function brought(progress: Progress, step: string, name: string): number {
  return progress.steps.find((s) => s.step === step)?.brought?.[name] ?? 0;
}

// The choices -------------------------------------------------------------

export type LibraryChoice = { bring: boolean; into?: string; asNew?: boolean };
export type PersonChoice = { becomes: Becomes; profile?: string };

/** What's chosen on the way to moving in, for one Plex server. */
export type Choices = {
  /** The Plex server they're for: another server's are forgotten. */
  server: string | null;
  libraries: Record<string, LibraryChoice>;
  people: Record<string, PersonChoice>;
  bring: Bring;
  /** What looking through Plex found, kept so a restart's lost sign-in doesn't lose the page. */
  plan?: Plan;
};

export const bringAll: Bring = {
  watch_history: true,
  collections_and_playlists: true,
  matches_and_edits: true,
  recording_rules: true,
};

const fresh: Choices = { server: null, libraries: {}, people: {}, bring: bringAll };
const storageKey = "bosh-moving-in";

function readKept(): Choices {
  try {
    const kept = JSON.parse(sessionStorage.getItem(storageKey) ?? "null") as Partial<Choices> | null;
    if (kept && typeof kept === "object") return { ...fresh, ...kept, bring: { ...bringAll, ...kept.bring } };
  } catch {
    // The browser keeps nothing: this page's memory does.
  }
  return fresh;
}

let choices: Choices = readKept();
/** PINs typed and checked with Plex, by Plex person; the admin's own under "". Never kept past the page. */
let pins: Record<string, string> = {};
const listeners = new Set<() => void>();

function changed() {
  try {
    sessionStorage.setItem(storageKey, JSON.stringify(choices));
  } catch {
    // Kept in memory only.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The choices, redrawn as they change. */
export function useChoices(): Choices {
  return useSyncExternalStore(subscribe, () => choices);
}

/** The PINs checked so far, redrawn as they change. */
export function usePins(): Record<string, string> {
  return useSyncExternalStore(subscribe, () => pins);
}

/** Starts the choices over for `server`, unless they're already its. */
export function choicesFor(server: string) {
  if (choices.server === server) return;
  choices = { ...fresh, server };
  pins = {};
  changed();
}

export function chooseLibrary(section: string, change: Partial<LibraryChoice>, was: LibraryChoice) {
  choices = {
    ...choices,
    libraries: { ...choices.libraries, [section]: { ...was, ...choices.libraries[section], ...change } },
  };
  changed();
}

export function choosePerson(plexUser: string, change: PersonChoice) {
  choices = { ...choices, people: { ...choices.people, [plexUser]: change } };
  changed();
}

export function chooseBring(change: Partial<Bring>) {
  choices = { ...choices, bring: { ...choices.bring, ...change } };
  changed();
}

/** Keeps what looking through Plex found, for the server it's of. */
export function keepPlan(plan: Plan) {
  if (choices.plan === plan) return;
  // Choices are by Plex's section and user ids, which another server may use
  // too: the plan is the server's own word on which is chosen, and theirs
  // alone are applied to it.
  choicesFor(plan.server.id);
  choices = { ...choices, plan };
  changed();
}

/** Whether there are choices to go on with, signed in again: made for `server`, or, with none said, for any. */
export function choicesKeptFor(server: string | undefined): boolean {
  return choices.plan !== undefined && (server === undefined || server === choices.server);
}

export function setPin(plexUser: string, pin: string | null) {
  const next = { ...pins };
  if (pin === null) delete next[plexUser];
  else next[plexUser] = pin;
  pins = next;
  changed();
}

/** Forgets what was chosen: the move started, or a test's start. */
export function forgetChoices() {
  choices = fresh;
  pins = {};
  changed();
}

/** What a Plex library becomes, as chosen or as the plan says. */
export function libraryChoice(library: PlanLibrary, chosen: Choices): LibraryChoice {
  const was = chosen.libraries[library.section];
  return {
    bring: was?.bring ?? library.status !== "stays_behind",
    into: was?.into ?? library.into ?? undefined,
    asNew: was?.asNew ?? false,
  };
}

/** Whether a library comes over: chosen, and its folders found. */
export function comes(library: PlanLibrary, chosen: Choices): boolean {
  return library.status !== "stays_behind" && library.status !== "where_is_it" && libraryChoice(library, chosen).bring;
}

/** What a Plex person becomes, as chosen or as the plan says. */
export function personChoice(person: PlanPerson, chosen: Choices): PersonChoice {
  const was = chosen.people[person.plex_user];
  if (was) return was;
  return { becomes: person.becomes, profile: person.becomes === "join" ? (person.profile ?? undefined) : undefined };
}

/** Whether Plex asks for a person's PIN that hasn't been typed and checked. */
export function needsPin(person: PlanPerson, chosen: Choices, checked: Record<string, string>): boolean {
  return (
    person.kind !== "you" &&
    person.protected &&
    personChoice(person, chosen).becomes !== "leave_out" &&
    !checked[person.plex_user]
  );
}

/** The request that starts the move, from the plan and the choices. */
export function startRequest(plan: Plan, chosen: Choices, checked: Record<string, string>): StartRequest {
  return {
    again: false,
    libraries: plan.libraries
      .filter((l) => l.status !== "stays_behind")
      .map((l) => {
        const c = libraryChoice(l, chosen);
        return {
          section: l.section,
          bring: comes(l, chosen),
          into: c.asNew ? null : (c.into ?? null),
          new: Boolean(c.asNew),
        };
      }),
    people: plan.people.map((p) => {
      const c = personChoice(p, chosen);
      return {
        plex_user: p.plex_user,
        becomes: c.becomes,
        profile: c.becomes === "join" ? (c.profile ?? null) : null,
        pin: checked[p.plex_user] ?? null,
      };
    }),
    bring: chosen.bring,
    pin: checked[""] ?? null,
  };
}
