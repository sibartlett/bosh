// The shell, offline Downloads and the downloaded player check Bosh itself.
// A change in the browser's connection is a reason to ask again.
import { useQuery } from "@tanstack/react-query";
import { createContext, useEffect } from "react";
import { api, call } from "../api";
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

export const hearOnline = (changed: () => void) => {
  window.addEventListener("online", changed);
  window.addEventListener("offline", changed);
  return () => {
    window.removeEventListener("online", changed);
    window.removeEventListener("offline", changed);
  };
};

/** Whether Bosh answers now, asked again every so often and when the browser says it's online. */
export function useAnswers(ask: () => Promise<boolean> = reachable): boolean | undefined {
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
  return server.isFetchedAfterMount ? server.data : undefined;
}

export const GoOffline = createContext<((profile: string) => void) | null>(null);

/** Only mounted in the signed-in shell. Players, setup and restore own their connection changes. */
export function CheckConnection({ profile, goOffline }: { profile: string; goOffline: (profile: string) => void }) {
  const answers = useAnswers();
  useEffect(() => {
    if (answers === false) goOffline(profile);
  }, [answers, goOffline, profile]);
  return null;
}
