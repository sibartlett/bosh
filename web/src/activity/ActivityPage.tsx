// Activity, for administrators (specs/web.md#activity, DESIGN.md#activity):
// opened from Settings, watched rather than changed. The head
// says it's live while the event stream is open; under it the tabs, in
// the mockup's order: Now playing, Tasks, the Dashboard and History.
// Loaded on demand, as Settings are.
import { Link, Navigate, NavLink, Route, Routes, useLocation } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { isAdmin, type Me } from "../api";
import { useActiveTab } from "../ui/useActiveTab";
import { useLive } from "../shell";
import { Announcer } from "../settings/common";
import { buttonClass, Button, EmptyState, Icon, Notice, usePageTitle } from "../ui";
import { Dashboard } from "./Dashboard";
import { DownloadQueue, downloadCountQuery } from "./DownloadQueue";
import { sessionsQuery } from "./data";
import { History } from "./History";
import { NowPlaying } from "./NowPlaying";
import { Tasks } from "./Tasks";
import { timeOfDay } from "../format";
import "../work.css";
import "./activity.css";

/** The tabs past Now playing, by their address: `/activity/tasks`. */
const TABS = {
  tasks: "tabs.tasks",
  dashboard: "tabs.dashboard",
  history: "tabs.history",
  downloads: "tabs.downloads",
} as const;

export default function ActivityPage({ me }: { me: Me }) {
  const { t } = useTranslation("activity");
  const segment = useLocation().pathname.split("/")[2] ?? "";
  const tab = Object.hasOwn(TABS, segment) ? TABS[segment as keyof typeof TABS] : undefined;
  usePageTitle(isAdmin(me) && tab ? t("window", { tab: t(tab) }) : t("title"));
  if (!isAdmin(me)) {
    return (
      <EmptyState
        level={1}
        icon="users"
        title={t("title")}
        action={
          <Link to="/" className={buttonClass("primary")}>
            {t("notAdmin.home")}
          </Link>
        }
      >
        {me.server?.owner ? t("notAdmin.lineNamed", { owner: me.server.owner }) : t("notAdmin.line")}
      </EmptyState>
    );
  }
  return (
    <Announcer>
      <div className="act">
        <Head />
        <Routes>
          <Route index element={<NowPlaying />} />
          <Route path="tasks" element={<Tasks />} />
          <Route path="dashboard" element={<Dashboard />} />
          <Route path="history" element={<History />} />
          <Route path="downloads" element={<DownloadQueue />} />
          <Route path="*" element={<Navigate to="/activity" replace />} />
        </Routes>
      </div>
    </Announcer>
  );
}

/** "Activity", what it holds, Live, and the tabs; a trouble notice while live updates are lost. */
function Head() {
  const tabs = useActiveTab();
  const { t } = useTranslation(["activity", "shell"]);
  const live = useLive();
  // The count beside Now playing: what the page shows, from the same query.
  const sessions = useQuery(sessionsQuery);
  const playing = sessions.data?.items.length;
  // The count beside Downloads: what waits on the server.
  const queued = useQuery(downloadCountQuery).data?.count;
  const lostAt = live.open ? null : (live.lostAt ?? Date.now());
  return (
    <>
      <Link
        to="/settings"
        className="mb-3 inline-flex min-h-11 items-center gap-2 text-sm text-ink-soft hover:text-ink"
      >
        <Icon name="left" className="size-4" />
        {t("shell:settings")}
      </Link>
      <div className="act-head">
        <div>
          <h1 tabIndex={-1}>{t("title")}</h1>
        </div>
        {lostAt === null ? (
          <span className="live">{t("live")}</span>
        ) : (
          <span className="live is-stale">{t("updatedAt", { time: timeOfDay(lostAt) })}</span>
        )}
      </div>
      <nav ref={tabs} className="section-links act-tabs" aria-label={t("tabs.label")}>
        <NavLink to="/activity" end>
          {t("tabs.now")}
          {playing !== undefined && <span className="count"> {playing}</span>}
        </NavLink>
        <NavLink to="/activity/tasks">{t("tabs.tasks")}</NavLink>
        <NavLink to="/activity/dashboard">{t("tabs.dashboard")}</NavLink>
        <NavLink to="/activity/history">{t("tabs.history")}</NavLink>
        <NavLink to="/activity/downloads">
          {t("tabs.downloads")}
          {queued !== undefined && queued > 0 && <span className="count"> {queued}</span>}
        </NavLink>
      </nav>
      {lostAt !== null && (
        <Notice
          tone="trouble"
          icon="offline"
          className="act-notice"
          title={t("lost.title")}
          action={
            <Button kind="secondary" onClick={live.retry}>
              {t("lost.tryNow")}
            </Button>
          }
        >
          {t("lost.line", { time: timeOfDay(lostAt) })}
        </Notice>
      )}
    </>
  );
}
