// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, for the profile last used in this browser
// (DESIGN.md#downloads, "Opened offline"): the sidebar holds the logo and
// Downloads, any other address comes back to it, and a download plays in
// the player. It asks the server again as the shell's server bar does
// (shell/serverReach.ts), and once Bosh answers says so, with Go to Home,
// rather than moving the person off what they're watching.
import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, NavLink, Route, Routes, useParams } from "react-router";
import { api, call } from "../api";
import { Downloads } from "../downloads/DownloadsPage";
import { lastHere } from "../downloads/device";
import { withWords } from "../i18n";
import { retryEvery } from "../shell/serverReach";
import { Icon, Logo } from "../ui";
import { answerWithin, within } from "./keep";

// The player's words come with it, from the build the worker keeps.
const OfflinePlayer = lazy(() =>
  withWords(
    import("../downloads/OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["player"],
  ),
);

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
function useBack(ask: () => Promise<boolean>): boolean {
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

function Played({ profile }: { profile: string }) {
  const { work } = useParams();
  return (
    <Suspense fallback={<section className="player" aria-busy="true" />}>
      <OfflinePlayer profile={profile} work={work ?? ""} />
    </Suspense>
  );
}

export function OfflinePage(props: { ask?: () => Promise<boolean> }) {
  const { t } = useTranslation(["downloads", "shell"]);
  const back = useBack(props.ask ?? reachable);
  const last = lastHere();
  useEffect(() => {
    document.title = t("downloads:title");
  }, [t]);
  const page = (
    <div className="dl-offline-app">
      <aside
        data-tv="rail"
        aria-label={t("shell:sidebar.name")}
        className="rail sticky top-0 hidden h-dvh flex-col gap-6 bg-sunken px-3 py-5 wide:flex"
      >
        <div className="rail-head">
          <span className="rail-brand">
            <Logo label="Bosh" />
          </span>
        </div>
        <nav aria-label={t("shell:mainNavigation")} className="rail-nav flex flex-col gap-1">
          <NavLink
            to="/downloads"
            className="flex min-h-11 items-center gap-3 rounded-md px-3 text-base text-ink-soft no-underline hover:bg-well hover:text-ink [&[aria-current]]:bg-tint [&[aria-current]]:font-semibold [&[aria-current]]:text-primary-strong"
          >
            <Icon name="download" className="size-5" />
            <span className="rail-name">{t("downloads:title")}</span>
          </NavLink>
        </nav>
      </aside>
      <main id="content">
        <Downloads online={false} back={back} profile={last?.profile} />
      </main>
    </div>
  );
  return (
    <Routes>
      {last && <Route path="/play/:work" element={<Played profile={last.profile} />} />}
      <Route path="/downloads" element={page} />
      <Route path="*" element={<Navigate to="/downloads" replace />} />
    </Routes>
  );
}
