// Whether the server is in reach, and whether it's newer than the page
// (DESIGN.md#progress-and-status-bars, #empty-loading-error-and-offline):
// what the server bar shows. An answer that never came, or the browser
// going offline, means out of reach; the server's own page then asks
// again every few seconds, and once it answers, what failed meanwhile is
// asked again. A version other than the one the page started with means
// the server was updated.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { api, call, Failure } from "../api";
import { build } from "../screens";
import type { ServerState } from "../ui";

/** How often the server is asked while it's out of reach. */
export const retryEvery = 10_000;
/** How long "Connected again" stays. */
export const backFor = 4_000;
/** How often the server is asked whether it's been updated. */
const checkEvery = 5 * 60_000;

/** The version the page was loaded with: kept for the page's life, not the shell's. */
let pageVersion: string | null = null;

/** The version this build of the client last found: a page kept for offline starts from it, as the server may be newer by the time it answers. */
const versionKey = "bosh-server-version";

/** The page was opened offline: it's the version it was kept with. */
export function startAtKeptVersion() {
  try {
    const kept = JSON.parse(localStorage.getItem(versionKey) ?? "null") as {
      build?: unknown;
      version?: unknown;
    } | null;
    if (kept?.build === build() && typeof kept.version === "string") pageVersion = kept.version;
  } catch {
    // Not known: the version it first finds.
  }
}

function keepVersion(version: string) {
  try {
    localStorage.setItem(versionKey, JSON.stringify({ build: build(), version }));
  } catch {
    // Not kept: an update while it's offline isn't said.
  }
}

/** Forgets the page's version, and the server lost, as a new page would: for tests. */
export function forgetPageVersion() {
  pageVersion = null;
  lostNow = false;
}

/** Whether the shell last found the server out of reach: for Play, which plays a download then (downloads/playHere.ts). */
let lostNow = false;
const hearing = new Set<() => void>();
/** Notes whether the server is out of reach: the shell as it finds out, and tests. */
export function noteLost(lost: boolean) {
  if (lost === lostNow) return;
  lostNow = lost;
  hearing.forEach((changed) => changed());
}
const hear = (changed: () => void) => {
  hearing.add(changed);
  return () => void hearing.delete(changed);
};

/** Whether the server is out of reach, as the shell's server bar last found: drawn again as it changes. */
export function useServerLost(): boolean {
  return useSyncExternalStore(hear, () => lostNow);
}

// The shell mounts its version check and its connection check together.
// Share only this turn's public read. A later check needs its own deadline.
const readServer = (signal?: AbortSignal) => call(api.GET("/api/v1/server", { signal }));
let checking: ReturnType<typeof readServer> | undefined;
export function checkServer(signal: AbortSignal) {
  checking = readServer(signal);
  queueMicrotask(() => {
    checking = undefined;
  });
  return checking;
}

export function useServerReach() {
  const client = useQueryClient();
  // When it was lost, or null while it's in reach.
  // Lost already as the shell left (a player's page is outside it): still, until the server answers.
  const [lostAt, setLostAt] = useState<number | null>(() => (lostNow ? Date.now() : null));
  const [back, setBack] = useState(false);
  const [later, setLater] = useState(false);
  const server = useQuery({
    queryKey: ["server"],
    queryFn: () => checking ?? readServer(),
    refetchInterval: lostAt === null ? checkEvery : retryEvery,
    retry: false,
    // Asked even while the browser says it's offline, which pauses the
    // other queries: this is what finds out it's back.
    networkMode: "always",
  });
  const lose = useCallback(() => setLostAt((at) => at ?? Date.now()), []);
  useEffect(() => noteLost(lostAt !== null), [lostAt]);

  // Any query or change that got no answer.
  useEffect(() => {
    const failed = (error: unknown) => {
      if (error instanceof Failure && error.status === 0) lose();
    };
    const queries = client.getQueryCache().subscribe((event) => {
      if (event.type === "updated" && event.action.type === "error") failed(event.action.error);
    });
    const changes = client.getMutationCache().subscribe((event) => {
      if (event.type === "updated" && event.action.type === "error") failed(event.action.error);
    });
    return () => {
      queries();
      changes();
    };
  }, [client, lose]);
  useEffect(() => {
    const online = () => void server.refetch();
    window.addEventListener("offline", lose);
    window.addEventListener("online", online);
    return () => {
      window.removeEventListener("offline", lose);
      window.removeEventListener("online", online);
    };
  }, [lose, server.refetch]);

  // An answer after it was lost: back, and what failed is asked again, and
  // who's signed in, which says whether this device is home or away now: a
  // lost server is often a change of network (specs/web.md#offline-downloads).
  useEffect(() => {
    if (lostAt === null || server.dataUpdatedAt <= lostAt) return;
    setLostAt(null);
    setBack(true);
    void client.refetchQueries({
      type: "active",
      predicate: (query) =>
        query.state.status === "error" || (query.queryKey[0] === "me" && query.queryKey.length === 1),
    });
  }, [client, lostAt, server.dataUpdatedAt]);
  useEffect(() => {
    if (!back) return;
    const wait = setTimeout(() => setBack(false), backFor);
    return () => clearTimeout(wait);
  }, [back]);

  if (pageVersion === null && server.data) {
    pageVersion = server.data.version;
    keepVersion(pageVersion);
  }
  const newer = !!server.data && server.data.version !== pageVersion;

  const state: ServerState | null = lostAt !== null ? "offline" : back ? "back" : newer && !later ? "newer" : null;
  return {
    state,
    retrying: lostAt !== null && server.isFetching,
    retry: () => void server.refetch(),
    later: () => setLater(true),
    /** Says it's lost, found out some other way (offline/reach.ts's checks). */
    lose,
  };
}
