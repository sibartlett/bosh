// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, empty until downloads come, under a line saying
// the server can't be reached; nothing else of the navigation. It asks the
// server again as the shell's server bar does (shell/serverReach.ts), and
// once Bosh answers says so, with Continue to the page asked for, rather
// than moving the person off this one.
import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { retryEvery } from "../shell/serverReach";
import { EmptyState, Logo, ServerBar } from "../ui";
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

export function OfflinePage(props: { ask?: () => Promise<boolean>; onGoOn?: () => void }) {
  const { t } = useTranslation("shell");
  const server = useQuery({
    queryKey: ["offline", "reachable"],
    queryFn: props.ask ?? reachable,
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

  return (
    <div className="min-h-dvh">
      <header className="flex items-center border-b border-line bg-sunken px-gutter py-4">
        <Logo label="Bosh" className="h-auto w-[100px]" />
      </header>
      {/* Always in the page, so what fills it is heard. */}
      <div role="status">
        <ServerBar
          state={server.data ? "back" : "unreached"}
          retrying={server.isFetching}
          onRetry={() => void refetch()}
          onGoOn={props.onGoOn ?? (() => location.reload())}
        />
      </div>
      <main id="content" className="mx-auto max-w-[60rem] px-gutter py-section">
        <EmptyState icon="disk" title={t("offline.empty")} level={1} />
      </main>
    </div>
  );
}
