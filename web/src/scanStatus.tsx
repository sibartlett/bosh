// A library's scan as it runs (specs/scanning.md#progress,
// DESIGN.md#progress-and-status-bars): asked for again every few seconds
// while the event stream says it runs. Home says its first scans in its
// status strip (homeStatus.tsx); the works they find arrive in their rows
// as they go.
import { useQueries, useQuery } from "@tanstack/react-query";
import { useCallback, useState } from "react";
import { api, call, type Library } from "./api";
import { count } from "./format";
import { t } from "./i18n";
import { librariesQuery, useScanning, useScans } from "./shell";

/** How often a scan running is asked for again. */
export const scanEvery = 2000;

export function scanQuery(library: string) {
  return {
    queryKey: ["scan", library],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/scan", { params: { path: { id: library } } })),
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
export function useFirstScans(): {
  scans: FirstScan[];
  /** Whether every scan's status has come, so which has the most left is known. */
  settled: boolean;
  dismiss: (libraries: string[]) => void;
} {
  const scanning = useScanning();
  const libraries = useQuery(librariesQuery);
  // The libraries whose first scan this page has shown, so its end is said.
  const [shown, setShown] = useState<ReadonlySet<string>>(() => new Set());
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());
  const dismiss = useCallback((ids: string[]) => setDismissed((was) => new Set([...was, ...ids])), []);
  const candidates = [...new Set([...scanning, ...shown])].filter((id) => !dismissed.has(id));
  const statuses = useQueries({
    queries: candidates.map((id) => ({
      ...scanQuery(id),
      // Once a scan has listed its files and says it isn't a first, Home
      // has nothing to say of it: it isn't asked again until the next
      // starts. (A first says so once its listing has found the folder.)
      refetchInterval: (query: { state: { data?: { first: boolean; scanning: boolean; listed: boolean } } }) => {
        const data = query.state.data;
        return scanning.has(id) && !(data?.scanning && data.listed && !data.first) ? scanEvery : false;
      },
    })),
  });
  const scans = candidates.flatMap((id, n): FirstScan[] => {
    const status = statuses[n]?.data;
    const library = libraries.data?.items.find((l) => l.id === id);
    if (!status || !library) return [];
    const running = scanning.has(id) && status.scanning;
    if (running && !status.first) return [];
    if (!running && !shown.has(id)) return [];
    return [{ library, status, running }];
  });
  const fresh = scans.filter((f) => f.running && !shown.has(f.library.id));
  if (fresh.length > 0) setShown((was) => new Set([...was, ...fresh.map((f) => f.library.id)]));
  scans.sort((a, b) => {
    if (a.running !== b.running) return a.running ? -1 : 1;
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
    dismiss,
  };
}

type Status = NonNullable<ReturnType<typeof useScanStatus>["data"]>;
