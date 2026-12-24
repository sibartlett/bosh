// Settings, for administrators (specs/web.md#administration,
// DESIGN.md#the-shell): a side list of its areas in four groups beside the
// area open, or on phones the list as a page of its own. Loaded on demand.
// Only areas that are built are listed: Settings → Logs reads the server's
// and the transcoder's logs (settings/logs).
import { Navigate, NavLink, Outlet, Route, Routes, useLocation, useParams } from "react-router";
import { DnsNotice } from "./DnsNotice";
import { useQuery } from "@tanstack/react-query";
import { isAdmin, type Me } from "../api";
import { useTranslation } from "react-i18next";
import { cx, EmptyState, Icon, LoadBoundary, PHONE, useMediaQuery, usePageTitle } from "../ui";
import { areaLine, areaName, groupName, groups, isArea, type AreaId } from "./areas";
import { Announcer } from "./common";
import { LogsArea } from "./logs/LogsArea";
import { NeedsMatchPage, ProblemsPage } from "./attention";
import { AutomationArea, fulfillers } from "./AutomationArea";
import { BackupsArea } from "./BackupsArea";
import { NotifierArea, policies } from "./NotifierArea";
import { MailPage } from "./MailServer";
import { ConnectionsArea } from "./ConnectionsArea";
import { LibrariesArea, LibraryPage } from "./LibrariesArea";
import { NetworkArea } from "./NetworkArea";
import { AddressPage } from "./address/AddressPage";
import { OtherAppsArea } from "./OtherAppsArea";
import { PlaybackArea } from "./PlaybackArea";
import { ServerArea } from "./ServerArea";
import { UsersArea } from "./UsersArea";
import { useAreaList } from "../shell/areaList";
import { connectionsQuery } from "./tmdb";
import { LiveSettings } from "../live/LiveSettings";
import { MovingInArea } from "../movingIn/MovingInArea";

export default function SettingsPage({ me }: { me: Me }) {
  const { t } = useTranslation("settings");
  usePageTitle(t("title"));
  if (!isAdmin(me)) {
    return (
      <EmptyState level={1} icon="settings" title={t("title")}>
        {me.server?.owner ? t("notAdminNamed", { owner: me.server.owner }) : t("notAdmin")}
      </EmptyState>
    );
  }
  return (
    <>
      <DnsNotice />
      <Routes>
        <Route index element={<Index />} />
        {/* Activity was an area here once: its old addresses still find it. */}
        <Route path="activity/*" element={<ActivityMoved />} />
        <Route element={<Beside />}>
          <Route path="connections/smtp" element={<MailPage />} />
          <Route path="connections/smtp/edit" element={<MailPage edit />} />
          <Route path="libraries/new" element={<LibraryPage id={null} />} />
          <Route path="libraries/match" element={<NeedsMatchPage />} />
          <Route path="libraries/problems" element={<ProblemsPage />} />
          <Route path="libraries/:id" element={<LibraryById />} />
          <Route path="users/*" element={<UsersArea me={me} />} />
          <Route path="live-tv/*" element={<LiveSettings />} />
          <Route path="notifications/new/:service" element={<NotifierArea />} />
          <Route path="automation/*" element={<AutomationArea />} />
          <Route path="moving-in/*" element={<MovingInArea me={me} />} />
          <Route path="logs/*" element={<LogsArea />} />
          <Route path="network/address" element={<AddressPage />} />
          <Route path=":area" element={<AreaById />} />
        </Route>
        <Route path="*" element={<Navigate to="/settings" replace />} />
      </Routes>
    </>
  );
}

/** The areas, as a page of their own on phones; else the first area. */
function Index() {
  // Phones list the areas as a page of their own.
  const onPhone = useMediaQuery(PHONE);
  const { t } = useTranslation("settings");
  if (!onPhone) return <Navigate to="/settings/libraries" replace />;
  return (
    <div className="flex flex-col gap-section">
      <header className="flex flex-col gap-2">
        <h1 className="font-display text-heading">{t("title")}</h1>
        <p className="text-base text-ink-soft">{t("forAdmins")}</p>
      </header>
      <Nav current={null} />
    </div>
  );
}

function ActivityMoved() {
  const rest = useParams()["*"];
  const { search, hash } = useLocation();
  return <Navigate to={`${rest ? `/activity/${rest}` : "/activity"}${search}${hash}`} replace />;
}

function LibraryById() {
  const { id } = useParams();
  return <LibraryPage id={id ?? null} />;
}

function AreaById() {
  switch (useParams().area) {
    case "libraries":
      return <LibrariesArea />;
    case "playback":
      return <PlaybackArea />;
    case "server":
      return <ServerArea />;
    case "notifications":
      return <NotifierArea />;
    case "connections":
      return <ConnectionsArea />;
    case "network":
      return <NetworkArea />;
    case "backups":
      return <BackupsArea />;
    case "other-apps":
      return <OtherAppsArea />;
    default:
      // No area. Those not here have routes of their own.
      return <Navigate to="/settings" replace />;
  }
}

/**
 * The side list, kept from one page to the next, beside the page open; on
 * phones, the page alone. Each address starts its page afresh, so a failure
 * shown for one is left behind on moving to another.
 */
function Beside() {
  const { t } = useTranslation(["settings", "shell"]);
  const { pathname } = useLocation();
  // As the routes match, whatever the case.
  const area = pathname.split("/")[2]?.toLowerCase();
  const current = isArea(area) ? area : null;
  usePageTitle(current ? t("window", { area: areaName(current) }) : t("title"));
  return (
    <div className="grid gap-section wide:grid-cols-[15rem_minmax(0,1fr)]">
      <div className="max-wide:hidden">
        <Nav current={current} />
      </div>
      <div className="min-w-0" data-nav-rows="">
        <LoadBoundary key={pathname} what={t("shell:loads.settings")}>
          <Announcer>
            <Outlet />
          </Announcer>
        </LoadBoundary>
      </div>
    </div>
  );
}

function Nav({ current }: { current: AreaId | null }) {
  const { t } = useTranslation("settings");
  // Automation is listed once Radarr or Sonarr is connected (Connections offers the first), or while it's open.
  const connections = useQuery(connectionsQuery);
  const services = useQuery(policies);
  const list = useAreaList(current);
  const listed = (id: AreaId) =>
    id === "notifications"
      ? current === id || services.data?.some((v) => v.configured || v.audience !== "off")
      : id !== "automation" || current === "automation" || fulfillers(connections.data?.items).length > 0;
  return (
    <nav
      ref={list}
      aria-label={t("title")}
      data-tv={current === null ? undefined : "list"}
      className="flex flex-col gap-5"
    >
      {groups.map((group, n) => (
        <div key={group.id} className="flex flex-col gap-1">
          <p id={`settings-group-${n}`} className="px-3 text-sm text-muted">
            {groupName(group.id)}
          </p>
          <ul aria-labelledby={`settings-group-${n}`} className="flex flex-col gap-0.5">
            {group.areas.filter(listed).map((id) => (
              <li key={id}>
                <NavLink
                  to={`/settings/${id}`}
                  aria-current={id === current ? "page" : undefined}
                  className={cx(
                    "flex min-h-11 items-center gap-3 rounded-md px-3 py-2 text-md no-underline",
                    id === current ? "bg-tint font-semibold text-primary-strong" : "text-ink hover:bg-well",
                  )}
                >
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span>{areaName(id)}</span>
                    {/* The line under each name only where the list is a page of its own. */}
                    {current === null && <span className="text-sm font-normal text-muted">{areaLine(id)}</span>}
                  </span>
                  {current === null && <Icon name="right" className="size-5 text-muted" />}
                </NavLink>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </nav>
  );
}
