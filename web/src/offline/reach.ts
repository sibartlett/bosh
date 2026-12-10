// Whether Bosh answers, for what plays without it: the app opened offline
// (OfflinePage.tsx) and a download played in the online app
// (downloads/playHere.ts). It asks as the shell's server bar does
// (shell/serverReach.ts): every so often, and when the browser says it's
// online.
import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, call } from "../api";
import { retryEvery } from "../shell/serverReach";
import { answerWithin, within } from "./keep";

/**
 * Whether Bosh answers: its own `/api/v1/server`, within the worker's time
 * limit. A proxy's error or a portal's page isn't it (`call` and the JSON
 * they lack say so).
 */
export async function reachable(): Promise<boolean> {
  const asked = call(api.GET("/api/v1/server")).then((server) => typeof server.version === "string");
  return (await within(asked, answerWithin)) ?? false;
}

/** Whether Bosh answers now, asked again every so often and when the browser says it's online. */
export function useAnswers(ask: () => Promise<boolean> = reachable): boolean {
  const server = useQuery({
    queryKey: ["offline", "reachable"],
    queryFn: ask,
    // On after it answers too, so a link that drops again says so.
    refetchInterval: retryEvery,
    retry: false,
    // The browser may say it's offline: this is what finds out it isn't.
    networkMode: "always",
  });
  const { refetch } = server;
  useEffect(() => {
    const online = () => void refetch();
    window.addEventListener("online", online);
    return () => window.removeEventListener("online", online);
  }, [refetch]);
  return server.data === true;
}
