// The event stream (specs/api.md#events, specs/web.md#shape): one per
// signed-in page, held by the shell. What it says refreshes what changed:
// a library added, changed or removed; a scan's end, which brings what it
// found. While a library is scanned its pages ask again every few seconds,
// as what it finds arrives as it goes; once it ends they stop.
//
// A dropped stream comes back by itself, and gets what it missed (the
// browser sends the last event's id), or `reset`, which reloads what's
// shown. A stream the browser gives up on (an answer that wasn't the
// stream, from a proxy while the server restarts) is opened again after
// a pause, from the last event seen.
import { useQueryClient } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";

/** How long after the browser gives up on the stream it's opened again. */
export const reopenAfter = 5000;

/** The libraries being scanned now, by their ids. */
const Scanning = createContext<ReadonlySet<string>>(new Set());

/** The libraries being scanned now, by their ids, as the event stream says. */
export function useScanning(): ReadonlySet<string> {
  return useContext(Scanning);
}

/** What a scan's event carries. */
type ScanData = { library?: unknown; location?: unknown };

export function Events({ children }: { children: ReactNode }) {
  const client = useQueryClient();
  // The scans running: each location's library, by the location.
  const [scans, setScans] = useState<ReadonlyMap<string, string>>(() => new Map());
  useEffect(() => {
    if (typeof EventSource === "undefined") return;
    let last: string | null = null;
    let source: EventSource | null = null;
    let reopen: ReturnType<typeof setTimeout> | undefined;
    const open = () => {
      // A stream that starts afresh begins with the scans running.
      if (last === null) setScans(new Map());
      const address = last === null ? "/api/v1/events" : `/api/v1/events?after=${encodeURIComponent(last)}`;
      const stream = new EventSource(address);
      source = stream;
      const on = (name: string, handle: (data: Record<string, unknown>) => void) =>
        stream.addEventListener(name, (event) => {
          const message = event as MessageEvent<string>;
          if (message.lastEventId) last = message.lastEventId;
          let data: unknown;
          try {
            data = JSON.parse(message.data);
          } catch {
            return;
          }
          if (data && typeof data === "object") handle(data as Record<string, unknown>);
        });
      on("reset", () => {
        // The scans running follow it.
        setScans(new Map());
        void client.invalidateQueries();
      });
      on("library_changed", ({ library }) => {
        void client.invalidateQueries({ queryKey: ["libraries"] });
        void client.invalidateQueries({ queryKey: ["home"] });
        if (typeof library === "string") void client.invalidateQueries({ queryKey: ["works", library] });
      });
      on("scan_started", ({ library, location }: ScanData) => {
        if (typeof library !== "string" || typeof location !== "string") return;
        setScans((was) => (was.get(location) === library ? was : new Map(was).set(location, library)));
      });
      on("scan_finished", ({ library, location }: ScanData) => {
        if (typeof library !== "string" || typeof location !== "string") return;
        setScans((was) => {
          if (!was.has(location)) return was;
          const now = new Map(was);
          now.delete(location);
          return now;
        });
        // What it found is in the library now.
        void client.invalidateQueries({ queryKey: ["home"] });
        // Every page loaded, once; not the first page asked while it ran.
        void client.invalidateQueries({ queryKey: ["works", library], exact: true });
        void client.invalidateQueries({ queryKey: ["search"] });
      });
      stream.onerror = () => {
        // Closed is given up on; otherwise the browser is trying again.
        if (stream.readyState !== EventSource.CLOSED || source !== stream) return;
        clearTimeout(reopen);
        reopen = setTimeout(open, reopenAfter);
      };
    };
    open();
    return () => {
      clearTimeout(reopen);
      source?.close();
      source = null;
    };
  }, [client]);
  const libraries = useMemo(() => new Set(scans.values()), [scans]);
  return <Scanning.Provider value={libraries}>{children}</Scanning.Provider>;
}
