// Settings, for administrators (specs/web.md#administration,
// DESIGN.md#the-shell): a side list of its areas in four groups beside the
// area open, or on phones the list as a page of its own. Loaded on demand.
// Only areas that are built are listed: Settings → Logs reads the server's
// and the transcoder's logs (settings/logs).
import type { ReactNode } from "react";
import { Navigate, NavLink, Route, Routes, useLocation, useParams } from "react-router";
import { DnsNotice } from "./DnsNotice";
import { useQuery } from "@tanstack/react-query";
import { isAdmin, type Me } from "../api";
import { useTranslation } from "react-i18next";
import { cx, EmptyState, Icon, PHONE, useMediaQuery, usePageTitle } from "../ui";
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
    <Announcer>
      <DnsNotice />
      <Routes>
        <Route index element={<Index />} />
        <Route
          path="connections/smtp"
          element={
            <Beside area="connections">
              <MailPage />
            </Beside>
          }
        />
        <Route
          path="connections/smtp/edit"
          element={
            <Beside area="connections">
              <MailPage edit />
            </Beside>
          }
        />
        <Route
          path="libraries/new"
          element={
            <Beside area="libraries">
              <LibraryPage id={null} />
            </Beside>
          }
        />
        <Route
          path="libraries/match"
          element={
            <Beside area="libraries">
              <NeedsMatchPage />
            </Beside>
          }
        />
        <Route
          path="libraries/problems"
          element={
            <Beside area="libraries">
              <ProblemsPage />
            </Beside>
          }
        />
        <Route path="libraries/:id" element={<LibraryById />} />
        <Route
          path="users/*"
          element={
            <Beside area="users">
              <UsersArea me={me} />
            </Beside>
          }
        />
        <Route
          path="live-tv/*"
          element={
            <Beside area="live-tv">
              <LiveSettings />
            </Beside>
          }
        />
        <Route
          path="notifications/new/:service"
          element={
            <Beside area="notifications">
              <NotifierArea />
            </Beside>
          }
        />
        <Route
          path="automation/*"
          element={
            <Beside area="automation">
              <AutomationArea />
            </Beside>
          }
        />
        <Route
          path="moving-in/*"
          element={
            <Beside area="moving-in">
              <MovingInArea me={me} />
            </Beside>
          }
        />
        <Route
          path="logs/*"
          element={
            <Beside area="logs">
              <LogsArea />
            </Beside>
          }
        />
        <Route
          path="network/address"
          element={
            <Beside area="network">
              <AddressPage />
            </Beside>
          }
        />
        {/* Activity was an area here once: its old addresses still find it. */}
        <Route path="activity/*" element={<ActivityMoved />} />
        <Route path=":area" element={<AreaById />} />
        <Route path="*" element={<Navigate to="/settings" replace />} />
      </Routes>
    </Announcer>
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

function AreaById() {
  const { area } = useParams();
  if (!isArea(area)) return <Navigate to="/settings" replace />;
  return <Beside area={area}>{body(area)}</Beside>;
}

function LibraryById() {
  const { id } = useParams();
  return (
    <Beside area="libraries">
      <LibraryPage id={id ?? null} />
    </Beside>
  );
}

function body(area: AreaId): ReactNode {
  switch (area) {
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
      // Areas with routes of their own.
      return <Navigate to="/settings" replace />;
  }
}

/** The side list beside an area; on phones, the area alone. */
function Beside({ area, children }: { area: AreaId; children: ReactNode }) {
  const { t } = useTranslation("settings");
  usePageTitle(t("window", { area: areaName(area) }));
  return (
    <div className="grid gap-section wide:grid-cols-[15rem_minmax(0,1fr)]">
      <div className="max-wide:hidden">
        <Nav current={area} />
      </div>
      <div className="min-w-0" data-nav-rows="">
        {children}
      </div>
    </div>
  );
}

function Nav({ current }: { current: AreaId | null }) {
  const { t } = useTranslation("settings");
  // Automation is listed once Radarr or Sonarr is connected (Connections offers the first), or while it's open.
  const connections = useQuery(connectionsQuery);
  const services = useQuery(policies);
  const list = useAreaList();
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
