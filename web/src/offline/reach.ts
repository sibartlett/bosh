// The shell, offline Downloads and the downloaded player check Bosh itself.
// A change in the browser's connection is a reason to ask again.
import { useQuery } from "@tanstack/react-query";
import { createContext, useEffect, useRef } from "react";
import { loadAhead } from "../ahead";
import { api, call, Failure, type Me } from "../api";
import { retryEvery } from "../shell/serverReach";
import { answerWithin, within } from "./keep";

/**
 * Whether Bosh answers: its own `/api/v1/server`, within the worker's time
 * limit. A proxy's error or a portal's page isn't it (`call` and the JSON
 * they lack say so).
 */
export async function reachable(): Promise<boolean> {
  const stop = new AbortController();
  const asked = call(api.GET("/api/v1/server", { signal: stop.signal })).then(
    (server) => typeof server.version === "string",
  );
  const answer = await within(asked, answerWithin);
  if (answer === null) stop.abort();
  return answer ?? false;
}

/** Refused, rather than out of reach, failing or asked too often: asking again won't change it. */
const refused = (error: unknown) =>
  error instanceof Failure && error.status >= 400 && error.status < 500 && error.status !== 429;

/** Whether Bosh waits for a restored backup's keys, which only the whole app can give it: until then it says who no one is. */
const waitsForKeys = (signal: AbortSignal) =>
  call(api.GET("/api/v1/auth/setup", { signal })).then(
    (setup) => setup.keys_needed,
    () => false,
  );

/** Who's signed in: none when Bosh refuses to say (signed out, say), and null when it couldn't answer after all. */
export async function whoIsIn(): Promise<{ me?: Me } | null> {
  const stop = new AbortController();
  const asked = call(api.GET("/api/v1/me", { signal: stop.signal })).then(
    (me) => ({ me }),
    async (error: unknown) => (refused(error) || (await waitsForKeys(stop.signal)) ? {} : null),
  );
  const answer = await within(asked, answerWithin);
  if (answer === null) stop.abort();
  return answer;
}

export const hearOnline = (changed: () => void) => {
  window.addEventListener("online", changed);
  window.addEventListener("offline", changed);
  return () => {
    window.removeEventListener("online", changed);
    window.removeEventListener("offline", changed);
  };
};

/** Whether Bosh answers now, asked again every so often and when the browser says it's online; and when it last said. */
export function useAnswersAt(ask: () => Promise<boolean> = reachable): { answers: boolean | undefined; at: number } {
  const server = useQuery({
    queryKey: ["offline", "reachable"],
    queryFn: ask,
    staleTime: 0,
    // On after it answers too, so a link that drops again says so.
    refetchInterval: retryEvery,
    retry: false,
    // The browser may say it's offline: this is what finds out it isn't.
    networkMode: "always",
  });
  const { refetch } = server;
  useEffect(() => hearOnline(() => void refetch()), [refetch]);
  return { answers: server.isFetchedAfterMount ? server.data : undefined, at: server.dataUpdatedAt };
}

export const useAnswers = () => useAnswersAt().answers;

export const GoOffline = createContext<((profile: string) => void) | null>(null);

/**
 * How long after a failed check another counts as the second, in ms: a
 * change of network makes the browser say so twice in a moment, and both
 * checks fail before the new one works.
 */
const secondAfter = 5_000;
/** And how long after it another is a first again: nothing asked in between, as while a laptop slept. */
const inARow = 3 * retryEvery;

/**
 * Goes offline at the second failed check in a row, where the device keeps
 * downloads; the first says so (`lost`), over the page in use. Only mounted in the signed-in shell:
 * players, setup and restore own their connection changes.
 */
export function CheckConnection(props: { profile: string; goOffline?: (profile: string) => void; lost: () => void }) {
  const { profile, goOffline, lost } = props;
  const { answers, at } = useAnswersAt();
  // The first worker doesn't control the tab that installed it. Have
  // Downloads ready if this tab has to switch in place without a network.
  useEffect(() => {
    if (goOffline && navigator.serviceWorker?.controller === null) loadAhead("downloads");
  }, [goOffline]);
  // When the first of the failed checks in a row was.
  const failedAt = useRef<number | null>(null);
  useEffect(() => {
    if (answers === undefined) return;
    if (answers) {
      failedAt.current = null;
      return;
    }
    const since = failedAt.current === null ? Infinity : at - failedAt.current;
    if (since > inARow) {
      failedAt.current = at;
      lost();
    } else if (since >= secondAfter) goOffline?.(profile);
  }, [answers, at, goOffline, lost, profile]);
  return null;
}
