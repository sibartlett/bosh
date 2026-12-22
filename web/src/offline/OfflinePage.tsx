// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, for the profile last used in this browser
// (DESIGN.md#downloads, "Opened offline"): the sidebar holds the logo and
// Downloads, any other address comes back to it, and a download plays in
// the player.
import { onlineManager, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, NavLink, Route, Routes, useParams, useMatch } from "react-router";
import { Downloads } from "../downloads/DownloadsPage";
import { lastHere } from "../downloads/device";
import { withWords } from "../i18n";
import { newQueryClient } from "../queries";
import { noteLost } from "../shell/serverReach";
import { navItem } from "../shell/Shell";
import { Icon, Logo, usePageTitle } from "../ui";
import { GoOffline, useAnswers } from "./reach";

// The player's words come with it, from the build the worker keeps.
const OfflinePlayer = lazy(() =>
  withWords(
    import("../downloads/OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["player"],
  ),
);

function Played({ profile, online }: { profile: string; online: boolean }) {
  const { work } = useParams();
  return (
    <Suspense fallback={<section className="player" aria-busy="true" />}>
      <OfflinePlayer profile={profile} work={work ?? ""} online={online} />
    </Suspense>
  );
}

/** Keep the router, but isolate offline data from the signed-in query cache. */
export function OfflineSwitch({ initial, children }: { initial: boolean; children: ReactNode }) {
  const [profile, setProfile] = useState<string | null | undefined>(() =>
    initial ? (lastHere()?.profile ?? null) : undefined,
  );
  const client = useQueryClient();
  const [offline] = useState(newQueryClient);
  if (profile === undefined) return <GoOffline.Provider value={setProfile}>{children}</GoOffline.Provider>;
  return (
    <QueryClientProvider client={offline}>
      <OfflinePage
        profile={profile ?? undefined}
        reconnect={() => {
          // The session or profile may have changed while we were away.
          client.clear();
          // Bosh can answer locally while the browser still says offline.
          onlineManager.setOnline(true);
          noteLost(false);
          setProfile(undefined);
        }}
      />
    </QueryClientProvider>
  );
}

export function OfflinePage(props: { profile?: string; reconnect: () => void; ask?: () => Promise<boolean> }) {
  const { t } = useTranslation(["downloads", "shell"]);
  const back = useAnswers(props.ask);
  // Every other address returns here. Never replace a playing download.
  const downloads = useMatch("/downloads");
  const { profile, reconnect } = props;
  useEffect(() => {
    if (back && downloads) reconnect();
  }, [back, downloads, reconnect]);
  usePageTitle(t("downloads:title"));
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
          <NavLink to="/downloads" className={navItem}>
            <Icon name="download" className="size-5" />
            <span className="rail-name">{t("downloads:title")}</span>
          </NavLink>
        </nav>
      </aside>
      <main id="content">
        <Downloads online={false} profile={profile} />
      </main>
    </div>
  );
  return (
    <Routes>
      {profile && <Route path="/play/:work" element={<Played profile={profile} online={!!back} />} />}
      {/* The online app's address for a download, opened again offline. */}
      {profile && <Route path="/play/:work/downloaded" element={<Played profile={profile} online={!!back} />} />}
      <Route path="/downloads" element={page} />
      <Route path="*" element={<Navigate to="/downloads" replace />} />
    </Routes>
  );
}
