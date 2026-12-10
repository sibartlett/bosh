// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, for the profile last used in this browser
// (DESIGN.md#downloads, "Opened offline"): the sidebar holds the logo and
// Downloads, any other address comes back to it, and a download plays in
// the player. It asks the server again as the shell's server bar does
// (shell/serverReach.ts), and once Bosh answers says so, with Go to Home,
// rather than moving the person off what they're watching.
import { lazy, Suspense } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, NavLink, Route, Routes, useLocation, useParams } from "react-router";
import { Downloads } from "../downloads/DownloadsPage";
import { lastHere } from "../downloads/device";
import { withWords } from "../i18n";
import type { DownloadedChoice } from "../play";
import { navItem } from "../shell/Shell";
import { Icon, Logo, usePageTitle } from "../ui";
import { useAnswers } from "./reach";

// The player's words come with it, from the build the worker keeps.
const OfflinePlayer = lazy(() =>
  withWords(
    import("../downloads/OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["player"],
  ),
);

function Played({ profile, online }: { profile: string; online: boolean }) {
  const { work } = useParams();
  const location = useLocation();
  const fromStart = (location.state as DownloadedChoice | null)?.fromStart === true;
  return (
    <Suspense fallback={<section className="player" aria-busy="true" />}>
      <OfflinePlayer profile={profile} work={work ?? ""} fromStart={fromStart} online={online} />
    </Suspense>
  );
}

export function OfflinePage(props: { ask?: () => Promise<boolean> }) {
  const { t } = useTranslation(["downloads", "shell"]);
  const back = useAnswers(props.ask);
  const last = lastHere();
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
        <Downloads online={false} back={back} profile={last?.profile} />
      </main>
    </div>
  );
  return (
    <Routes>
      {last && <Route path="/play/:work" element={<Played profile={last.profile} online={back} />} />}
      {/* The online app's address for a download, opened again offline. */}
      {last && <Route path="/play/:work/downloaded" element={<Played profile={last.profile} online={back} />} />}
      <Route path="/downloads" element={page} />
      <Route path="*" element={<Navigate to="/downloads" replace />} />
    </Routes>
  );
}
