// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, for the profile last used in this browser
// (DESIGN.md#downloads, "Opened offline"): the sidebar holds the logo and
// Downloads, any other address comes back to it, and a download plays in
// the player.
import { onlineManager, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import {
  startTransition,
  Suspense,
  useCallback,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import {
  matchPath,
  Navigate,
  NavLink,
  Route,
  Routes,
  useLocation,
  useMatch,
  useNavigate,
  useParams,
} from "react-router";
import "../downloads/downloads.css";
import { PendingShelf } from "../browse";
import { pages } from "../ahead";
import { onDemand } from "../onDemand";
import { showNoOthers } from "../downloads/collector";
import { lastHere } from "../downloads/device";
import { DownloadedPlayer } from "../downloads/DownloadedPlayer";
import type { Me } from "../api";
import { useTheirs } from "../player/whose";
import { newQueryClient } from "../queries";
import { comeBackTo } from "../shell/scrollPlace";
import { noteLost, startAtKeptVersion } from "../shell/serverReach";
import { navItem } from "../shell/Shell";
import { meQuery } from "../signin/session";
import { announce, Icon, LoadBoundary, Logo, usePageTitle } from "../ui";
import { GoOffline, useAnswersAt, whoIsIn } from "./reach";

const Downloads = onDemand(pages.downloads, (m) => m.Downloads);

function Played({ profile, online }: { profile: string; online: boolean }) {
  const { work } = useParams();
  const theirs = useTheirs(profile);
  // A synchronized opening requires a fresh plan, even for a kept title.
  const { state } = useLocation();
  if (state?.synchronized) return <Navigate to="/downloads" replace />;
  return theirs && <DownloadedPlayer profile={profile} work={work ?? ""} online={online} />;
}

/** Keep the router, but isolate offline data from the signed-in query cache. */
export function OfflineSwitch({ initial, children }: { initial: boolean; children: ReactNode }) {
  const [profile, setProfile] = useState<string | null | undefined>(() =>
    initial ? (lastHere()?.profile ?? null) : undefined,
  );
  const client = useQueryClient();
  const [offline] = useState(newQueryClient);
  // The page kept for offline may be older than the server it comes back to.
  useState(() => initial && startAtKeptVersion());
  const downloads = !!useMatch("/downloads");
  // The page left as Bosh was lost, to come back to; none when it opened offline.
  const location = useLocation();
  const here = useRef(location);
  here.current = location;
  const left = useRef<typeof location | null>(null);
  const navigate = useNavigate();
  const [switched, setSwitched] = useState(false);
  const { t } = useTranslation("downloads");
  const goOffline = useCallback(
    (whose: string) => {
      left.current = here.current;
      setSwitched(true);
      // Another tab may have switched profile, or signed someone else in, and this one not have heard.
      const last = lastHere();
      // No note: signed out there, or none can be kept. Then what's still stored is read again.
      showNoOthers(last?.profile ?? null);
      setProfile(last ? last.profile : whose);
      const owner = last?.owner;
      announce(owner ? t("offline.unreachedOwner", { owner }) : t("offline.unreached"));
    },
    [t],
  );
  const asking = useRef(false);
  const reconnect = useCallback(async () => {
    if (asking.current) return;
    asking.current = true;
    // Bosh may have gone again since it last answered: then it stays offline
    // until the next answer. A download may have been started meanwhile.
    const who = await whoIsIn();
    asking.current = false;
    if (!who || !matchPath("/downloads", here.current.pathname)) return;
    const was = client.getQueryData<Me>(meQuery.queryKey);
    // Signed out, it's whoever was offline here: another than was, had another tab switched.
    const same = who.me
      ? who.me.account.id === was?.account.id && who.me.profile.id === was.profile.id
      : profile === was?.profile.id;
    // The same person still sees what they had while it's asked for again
    // (and is told why, if their session ended meanwhile). Another sees none of it, nor the page they were on.
    const kept = was && same;
    if (kept) {
      // First, so what their limits hide since is dropped before it's shown (screens.ts).
      if (who.me) client.setQueryData<Me>(meQuery.queryKey, who.me);
      void client.invalidateQueries();
    } else client.clear();
    // Bosh can answer locally while the browser still says offline.
    onlineManager.setOnline(true);
    noteLost(false);
    // Together, as the router moves in a transition too: Downloads isn't drawn on the way.
    startTransition(() => {
      setSwitched(true);
      setProfile(undefined);
    });
    const back = kept ? left.current : null;
    left.current = null;
    if (back) {
      comeBackTo(back);
      void navigate(back, { replace: true, state: back.state as unknown });
    }
  }, [client, navigate, profile]);
  // Either way the page in use is replaced: focus goes to the new one's content, unless it has a place of its own.
  useEffect(() => {
    if (!switched) return;
    const nowhere = () => !document.activeElement || document.activeElement === document.body;
    const land = () => {
      const content = nowhere() ? document.getElementById("content") : null;
      content?.focus({ preventScroll: true });
      return !!content || !nowhere();
    };
    if (land()) return;
    // The whole app starts from its loading screen when nothing is kept for it.
    const coming = new MutationObserver(() => land() && coming.disconnect());
    coming.observe(document.body, { childList: true, subtree: true });
    return () => coming.disconnect();
  }, [switched, profile, downloads]);
  if (profile === undefined) return <GoOffline.Provider value={goOffline}>{children}</GoOffline.Provider>;
  return (
    <QueryClientProvider client={offline}>
      <OfflinePage profile={profile ?? undefined} reconnect={() => void reconnect()} />
    </QueryClientProvider>
  );
}

export function OfflinePage(props: { profile?: string; reconnect: () => void; ask?: () => Promise<boolean> }) {
  const { t } = useTranslation(["downloads", "shell"]);
  const { answers: back, at } = useAnswersAt(props.ask);
  // Every other address returns here. Never replace a playing download.
  const downloads = useMatch("/downloads");
  const { profile } = props;
  const reconnect = useEffectEvent(props.reconnect);
  // On each answer: one before may have found Bosh gone again.
  useEffect(() => {
    if (back && downloads) reconnect();
  }, [back, at, downloads]);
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
      <main id="content" tabIndex={-1} className="focus:outline-none">
        <LoadBoundary what={t("downloads:title")}>
          <Suspense fallback={<PendingShelf />}>
            <Downloads online={false} profile={profile} />
          </Suspense>
        </LoadBoundary>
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
