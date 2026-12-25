// A library's scan as it runs (specs/scanning.md#progress,
// DESIGN.md#progress-and-status-bars): asked for again every few seconds
// while the event stream says it runs. Home says its first scans in its
// status strip (homeStatus.tsx); the works they find arrive in their rows
// as they go.
import { useQueries, useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";
import { api, call, type Library } from "./api";
import { count } from "./format";
import { t } from "./i18n";
import { librariesQuery, useScanning, useScans } from "./shell";

/** How often a scan running is asked for again. */
export const scanEvery = 2000;

export function scanQuery(library: string) {
  return {
    queryKey: ["scan", library],
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      call(api.GET("/api/v1/libraries/{id}/scan", { params: { path: { id: library } }, signal })),
  };
}

/** `library`'s scan, asked for again while one of its scans runs. */
export function useScanStatus(library: string) {
  const { running } = useScans(library);
  return useQuery({ ...scanQuery(library), refetchInterval: running > 0 ? scanEvery : false });
}

/** "4,810 of 6,152 files ready", or so far while it's still finding them. */
export function filesReady(status: { listed: boolean; found: number; grouped: number }): string {
  return status.listed
    ? t("shell:scan.filesReadyOf", { count: status.found, ready: count(status.grouped), total: count(status.found) })
    : t("shell:scan.filesReadySoFar", { count: status.grouped, ready: count(status.grouped) });
}

/**
 * Whether a work a page shows has arrived since it first loaded, while a
 * library it shows is being filled: the works there at first aren't.
 */
export function useArrivals(ids: readonly string[] | undefined, filling: boolean): (id: string) => boolean {
  const [first, setFirst] = useState<ReadonlySet<string> | null>(null);
  if (first === null && ids) setFirst(new Set(ids));
  return (id) => filling && first !== null && !first.has(id);
}

/**
 * Whether a library's scans have more to do: one runs, or is due. When the
 * server can't read its queue it doesn't know, so it's asked again.
 */
export function unfinished({ scanning, queued }: Pick<Status, "scanning" | "queued">): boolean {
  return scanning || queued === null || queued === true;
}

/**
 * A library's first scan as `status` has it, or null when it isn't one.
 * `begun`: seen running before, and not ended. It can yield to another job
 * and go back in the queue. Between runs, and until its folder is found
 * again, only the files already in the library are known. The first flag
 * comes with the folder.
 */
export function firstScan(status: Status, begun: boolean): Status | null {
  if (status.scanning && status.first) return status;
  if (!begun || !unfinished(status) || (status.scanning && status.listed)) return null;
  return { ...status, listed: false, grouped: status.files };
}

/** A library's first scan, as Home's strip says it. */
export type FirstScan = { library: Library; status: Status; running: boolean };

/** The files a scan has still to make ready: all of them while it's still finding them. */
function filesLeft({ status }: FirstScan): number {
  return status.listed ? status.found - status.grouped : Number.POSITIVE_INFINITY;
}

/**
 * Home's first scans: each one's while it runs, then that it's finished,
 * until it's dismissed. Those running come first, the one with the most
 * left leading.
 */
export function useFirstScans(
  profile: string,
  /** Whether a move from Plex holds the strip: it says what ends meanwhile, so nothing is kept to say later. */
  moving: boolean,
): {
  scans: FirstScan[];
  /** Whether every scan's status has come, so which has the most left is known. */
  settled: boolean;
  /** Whether a status is on its way that may bring a first scan. */
  pending: boolean;
  dismiss: (libraries: string[]) => void;
} {
  const scanning = useScanning();
  const libraries = useQuery(librariesQuery);
  // Keep only IDs in this tab, those ended apart: a later scan of theirs
  // isn't their first. On return, ask for current counts only for
  // libraries this profile can still see.
  const key = `bosh-first-scans-${profile}`;
  const [shown, setShown] = useState<ReadonlyMap<string, Seen>>(() => remembered(key));
  useEffect(() => {
    try {
      if (shown.size && !moving) sessionStorage.setItem(key, JSON.stringify([...shown]));
      else sessionStorage.removeItem(key);
    } catch {
      // The current page still remembers.
    }
  }, [key, shown, moving]);
  const dismiss = useCallback(
    (ids: string[]) => setShown((was) => new Map([...was].filter(([id]) => !ids.includes(id)))),
    [],
  );
  const candidates = libraries.data?.items.filter(({ id }) => scanning.has(id) || shown.has(id)) ?? [];
  const statuses = useQueries({
    queries: candidates.map(({ id }) => ({
      ...scanQuery(id),
      // Once a scan has listed its files and says it isn't a first, Home
      // has nothing to say of it: it isn't asked again until the next
      // starts. (A first says so once its listing has found the folder.)
      refetchInterval: (query: { state: { data?: Status } }) => {
        const data = query.state.data;
        const more = scanning.has(id) || (data && unfinished(data));
        return more && !(data?.scanning && data.listed && !data.first) ? scanEvery : false;
      },
    })),
  });
  const scans = candidates.flatMap((library, n): FirstScan[] => {
    const status = statuses[n]?.data;
    if (!status) return [];
    const seen = shown.get(library.id);
    const first = firstScan(status, seen === "running");
    if (first) return [{ library, status: first, running: true }];
    return seen ? [{ library, status, running: false }] : [];
  });
  const changed = scans.filter((scan) => shown.get(scan.library.id) !== seenAs(scan));
  if (changed.length > 0)
    setShown((was) => new Map([...was, ...changed.map((s) => [s.library.id, seenAs(s)] as const)]));
  scans.sort((a, b) => {
    if (a.running !== b.running) return a.running ? -1 : 1;
    if (!a.running) return 0;
    const [left, right] = [filesLeft(a), filesLeft(b)];
    return left === right ? 0 : left > right ? -1 : 1;
  });
  return {
    scans,
    // Settled once each status has come (or failed), and every scan running has
    // listed its files: until then, which has the most left isn't known.
    settled:
      statuses.every((status) => status.data !== undefined || status.isError) &&
      scans.every((scan) => !scan.running || scan.status.listed),
    // One that failed and is asked for again is no reason to wait.
    pending: statuses.some((status) => status.isPending && status.failureCount === 0),
    dismiss,
  };
}

/** A first scan Home has shown: running, or ended and not yet dismissed. */
type Seen = "running" | "ended";
const seenAs = ({ running }: FirstScan): Seen => (running ? "running" : "ended");

/** The first scans this tab showed, by library. */
function remembered(key: string): ReadonlyMap<string, Seen> {
  try {
    return new Map(JSON.parse(sessionStorage.getItem(key) ?? "[]") as [string, Seen][]);
  } catch {
    return new Map();
  }
}

type Status = NonNullable<ReturnType<typeof useScanStatus>["data"]>;
