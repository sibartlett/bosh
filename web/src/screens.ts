// The last screens, kept in this browser (specs/web.md#kept-screens): what
// the browsing pages last showed (Home, a library, a title, My List and the
// like) is kept for whoever saw it, so opening Bosh again shows it at once
// while it's asked for afresh. Kept for one profile of one account at a
// time, under the limits it was seen by, and only once the server has said
// who's signed in: never before, never for another. Signing out, switching
// profile, a change to its limits, or a session that ends forgets it; so
// does a new build of the client, whose answers may differ, and a few
// days' wait. Where the browser keeps nothing (a private window, storage
// turned off), nothing is kept and pages ask as before.
import { hydrate, type DehydratedState, type Query, type QueryClient } from "@tanstack/react-query";
import { Failure, type Me } from "./api";

/** Where this browser keeps them. */
const KEY = "bosh-screens";
/** How long they're kept unseen. */
export const KEPT_FOR = 3 * 24 * 60 * 60 * 1000;
/** How long after a change they're kept, so a burst of answers is written once. */
export const KEEP_AFTER = 2000;
/** The most kept, as characters: the newest answers first, within it. */
const AT_MOST = 1_500_000;
/** Raised when what's kept changes shape. */
const FORMAT = 1;

/**
 * The client's build: its entry script's address, named by its contents
 * and everything it loads (Vite), so a new build never reads what an
 * older one kept.
 */
export function build(): string {
  const entry = globalThis.document?.querySelector<HTMLScriptElement>("script[type=module][src]")?.src ?? "";
  return `${FORMAT}:${entry}`;
}

/** What's kept: whose, from which build, when, and the answers. */
interface Kept {
  build: string;
  owner: string;
  saved: number;
  state: DehydratedState;
}

/**
 * Whether a query is a browsing screen's, which is kept: Home, the
 * libraries, a library's home and its works (filtered too, never the
 * scan's first page), a title (a show's seasons too), a person, My List,
 * collections, box sets and playlists. Never who's signed in, settings,
 * administration, Activity, Live TV or anything else.
 */
export function isKept(key: readonly unknown[]): boolean {
  const [first, second, third] = key;
  switch (first) {
    case "home":
    case "libraries":
    case "my-list":
      return key.length === 1;
    case "library-home":
    case "person":
    case "show":
      return key.length === 2;
    case "work":
      // Not its seek previews, which name their sheets by address.
      return key.length === 2;
    case "season":
      return key.length === 3;
    case "works":
      return key.length === 2 || (key.length === 4 && third === "filtered");
    case "collections":
    case "collection-works":
    case "playlists":
      return true;
    case "box-sets":
      // Not an administrator's choice of posters.
      return second !== "posters";
    default:
      return false;
  }
}

/** Reads what's kept, if anything readable is. */
function read(): Kept | null {
  try {
    const text = localStorage.getItem(KEY);
    if (!text) return null;
    const kept = JSON.parse(text) as Partial<Kept> | null;
    if (
      !kept ||
      typeof kept.build !== "string" ||
      typeof kept.owner !== "string" ||
      typeof kept.saved !== "number" ||
      !Array.isArray(kept.state?.queries)
    )
      return null;
    return kept as Kept;
  } catch {
    return null;
  }
}

function write(owner: string, saved: number, queries: string[]) {
  try {
    // Each answer is already JSON. Escape the other fields separately.
    const header = JSON.stringify({ build: build(), owner, saved });
    localStorage.setItem(KEY, `${header.slice(0, -1)},"state":{"mutations":[],"queries":[${queries.join(",")}]}}`);
  } catch {
    // Full or refused: nothing kept rather than something old.
    forgetScreens();
  }
}

/** Forgets what's kept. */
export function forgetScreens() {
  try {
    localStorage.removeItem(KEY);
  } catch {
    // Nothing could be kept either.
  }
}

/**
 * Whose screens a `me` answer makes them: its account and profile, under
 * the limits it sees by (their fingerprint), so a profile whose limits
 * change never sees what it saw before; or no one's while a password must
 * change first (or two-step sign-in be set up), or the limits couldn't be read.
 */
function ownerOf(me: Me): string | null {
  const limits = me.profile.limits;
  if (me.account.password_change_needed === true || me.account.two_step_setup_needed === true || !limits) return null;
  return `${me.account.id}/${me.profile.id}/${limits}`;
}

type Owner = string | null | undefined;

/** The same profile of the same account, whatever its limits: `account/profile/limits`. */
function sameProfile(one: string, other: string): boolean {
  const profile = (owner: string) => owner.slice(0, owner.lastIndexOf("/"));
  return profile(one) === profile(other);
}

/** What stays known when a profile's limits change: who's signed in, and the server (as session.ts's switch). */
const STAYS = new Set(["me", "setup", "server"]);

/**
 * Who the cache's `me` says is signed in: someone, no one (signed out), or
 * not known yet (undefined). `was` is who it said before: one that's gone
 * from the cache was cleared on signing out; one never asked isn't known.
 */
function signedIn(query: Query | undefined, was: Owner): Owner {
  if (!query) return typeof was === "string" ? null : undefined;
  const { status, error, data } = query.state;
  if (status === "error") return error instanceof Failure && error.status === 401 ? null : undefined;
  return data ? ownerOf(data as Me) : undefined;
}

/** An infinite query's first page alone: a library's grid is kept to its top. */
function firstPage(data: unknown, library: boolean): unknown {
  if (data && typeof data === "object" && "pages" in data && "pageParams" in data) {
    const { pages, pageParams } = data as { pages: unknown[]; pageParams: unknown[] };
    if (Array.isArray(pages) && Array.isArray(pageParams) && pages.length) {
      // As when the bar was asked for separately, keep only the grid.
      const first = pages[0];
      if (library && first && typeof first === "object" && "stops" in first)
        return { pages: [{ ...first, stops: undefined }], pageParams: pageParams.slice(0, 1) };
      if (pages.length > 1) return { pages: pages.slice(0, 1), pageParams: pageParams.slice(0, 1) };
    }
  }
  return data;
}

/**
 * Keeps `client`'s browsing screens for whoever is signed in, and brings
 * them back once the server says it's them again. Returns what stops it.
 */
export function keepScreens(client: QueryClient): () => void {
  const cache = client.getQueryCache();
  // Who the cache's answers are for: not known until `me` answers.
  let owner: Owner = undefined;
  // Moves on with each change of owner: only answers asked for since are kept.
  let round = 0;
  const askedIn = new WeakMap<Query, number>();
  // Shown by a page (a query with an observer), or brought back: one only
  // fetched ahead (ahead.ts) isn't a screen seen, and isn't kept.
  const shown = new WeakSet<Query>();
  let timer: ReturnType<typeof setTimeout> | undefined;

  // TanStack replaces the state on each update. Reuse only the last
  // save's text, and just the sizes of answers left out.
  const sizes = new WeakMap<Query["state"], number>();
  let previous = new WeakMap<Query["state"], string>();

  const eligible = (query: Query) =>
    query.state.status === "success" && shown.has(query) && askedIn.get(query) === round && isKept(query.queryKey);

  const save = () => {
    clearTimeout(timer);
    timer = undefined;
    if (typeof owner !== "string") return;
    const now = Date.now();
    const screens = cache
      .getAll()
      .filter(
        (query) => eligible(query) && query.state.data !== undefined && now - query.state.dataUpdatedAt < KEPT_FOR,
      );
    screens.sort((a, b) => b.state.dataUpdatedAt - a.state.dataUpdatedAt);
    // A smaller, older answer can still fit after a large one didn't.
    const queries: string[] = [];
    const next = new WeakMap<Query["state"], string>();
    let left = AT_MOST;
    for (const { queryKey, queryHash, state } of screens) {
      if ((sizes.get(state) ?? 0) > left) continue;
      const text =
        previous.get(state) ??
        JSON.stringify({
          queryKey,
          queryHash,
          dehydratedAt: now,
          state: { ...state, data: firstPage(state.data, queryKey[0] === "works"), fetchStatus: "idle" },
        } satisfies DehydratedState["queries"][number]);
      if (text.length > left) {
        sizes.set(state, text.length);
        continue;
      }
      left -= text.length;
      queries.push(text);
      next.set(state, text);
    }
    previous = next;
    write(owner, now, queries);
  };

  const later = () => {
    if (timer === undefined && typeof owner === "string") timer = setTimeout(save, KEEP_AFTER);
  };

  const restore = (who: string) => {
    const kept = read();
    if (!kept) return;
    if (kept.owner !== who || kept.build !== build() || Date.now() - kept.saved > KEPT_FOR) {
      forgetScreens();
      return;
    }
    const queries = kept.state.queries.filter((query) => isKept(query.queryKey));
    hydrate(client, { mutations: [], queries });
    const hashes = new Set(queries.map((query) => query.queryHash));
    for (const query of cache.getAll())
      if (hashes.has(query.queryHash)) {
        askedIn.set(query, round);
        shown.add(query);
      }
    // Shown at once, and asked for afresh as each is shown.
    void client.invalidateQueries({ predicate: (query) => hashes.has(query.queryHash), refetchType: "none" });
  };

  const follow = () => {
    const now = signedIn(cache.find({ queryKey: ["me"], exact: true }), owner);
    if (now === undefined || now === owner) return;
    const before = owner;
    owner = now;
    round += 1;
    previous = new WeakMap();
    clearTimeout(timer);
    timer = undefined;
    // No one, or someone else: what was kept was the one before's.
    if (now === null || before !== undefined) forgetScreens();
    else restore(now);
    // The same profile under other limits: what it was shown before goes
    // from memory too, so nothing they now hide shows, even for a moment.
    // (A switch of profile drops it in session.ts.)
    if (typeof before === "string" && typeof now === "string" && sameProfile(before, now)) {
      const stale = (query: Query) => !STAYS.has(String(query.queryKey[0]));
      void client.cancelQueries({ predicate: stale });
      void client.resetQueries({ predicate: stale });
    }
  };

  const unsubscribe = cache.subscribe((event) => {
    const { query } = event;
    if (query.queryKey.length === 1 && query.queryKey[0] === "me") follow();
    if (event.type === "updated" && event.action.type === "fetch") askedIn.set(query, round);
    if (event.type === "observerAdded") shown.add(query);
    else if (event.type !== "updated" || event.action.type !== "success") return;
    // An answer fetched ahead first needs saving when its page opens.
    if (eligible(query)) later();
  });
  // Left or hidden: written now, as the page may not come back.
  const leaving = () => {
    if (timer !== undefined) save();
  };
  const hidden = () => {
    if (document.visibilityState === "hidden") leaving();
  };
  globalThis.addEventListener?.("pagehide", leaving);
  globalThis.document?.addEventListener("visibilitychange", hidden);
  follow();
  return () => {
    unsubscribe();
    clearTimeout(timer);
    globalThis.removeEventListener?.("pagehide", leaving);
    globalThis.document?.removeEventListener("visibilitychange", hidden);
  };
}
