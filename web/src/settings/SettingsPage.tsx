// Settings, for administrators (specs/web.md#administration,
// DESIGN.md#the-shell): a side list of its areas in four groups beside the
// area open, or on phones the list as a page of its own. Loaded on demand.
// Phase 1a has Libraries (with Needs a match and Files with problems) and
// Playback whole, and of Server and Connections
// what setup lets you skip; phase 1b adds Backups; Quick Connect brings
// Other apps; every other area's entry is here, saying it
// comes later.
import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore, type ReactNode } from "react";
import { Navigate, NavLink, Route, Routes, useParams } from "react-router";
import type { Me } from "../api";
import { useTranslation } from "react-i18next";
import { isAdmin } from "../shell";
import { cx, EmptyState, Icon } from "../ui";
import { areaLine, areaName, groupName, groups, isArea, type AreaId } from "./areas";
import { Announcer, AreaHead, LaterNote } from "./common";
import { NeedsMatchPage, ProblemsPage } from "./attention";
import { BackupsArea } from "./BackupsArea";
import { ConnectionsArea } from "./ConnectionsArea";
import { LibrariesArea, LibraryPage } from "./LibrariesArea";
import { NetworkArea } from "./NetworkArea";
import { OtherAppsArea } from "./OtherAppsArea";
import { PlaybackArea } from "./PlaybackArea";
import { ServerArea } from "./ServerArea";
import { UsersArea } from "./UsersArea";
import { LiveSettings } from "../live/LiveSettings";
import { MovingInArea } from "../movingIn/MovingInArea";

/** Phones list the areas as a page of their own (DESIGN.md#breakpoints). */
const phone = "(max-width: 680px)";

function usePhone(): boolean {
  return useSyncExternalStore(
    (changed) => {
      const query = globalThis.matchMedia?.(phone);
      query?.addEventListener("change", changed);
      return () => query?.removeEventListener("change", changed);
    },
    () => globalThis.matchMedia?.(phone).matches ?? false,
  );
}

export default function SettingsPage({ me }: { me: Me }) {
  const { t } = useTranslation("settings");
  if (!isAdmin(me)) {
    return (
      <EmptyState level={1} icon="settings" title={t("title")}>
        {me.server?.owner ? t("notAdminNamed", { owner: me.server.owner }) : t("notAdmin")}
      </EmptyState>
    );
  }
  return (
    <Announcer>
      <Routes>
        <Route index element={<Index />} />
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
          path="moving-in/*"
          element={
            <Beside area="moving-in">
              <MovingInArea me={me} />
            </Beside>
          }
        />
        <Route path=":area" element={<AreaById />} />
        <Route path="*" element={<Navigate to="/settings" replace />} />
      </Routes>
    </Announcer>
  );
}

/** The areas, as a page of their own on phones; else the first area. */
function Index() {
  const onPhone = usePhone();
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

function AreaById() {
  const { area } = useParams();
  if (!isArea(area)) return <Navigate to="/settings" replace />;
  if (area === "activity") return <Navigate to="/activity" replace />;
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
    case "connections":
      return <ConnectionsArea />;
    case "network":
      return <NetworkArea />;
    case "backups":
      return <BackupsArea />;
    case "other-apps":
      return <OtherAppsArea />;
    default:
      return <Later area={area} />;
  }
}

/** The side list beside an area; on phones, the area alone. */
function Beside({ area, children }: { area: AreaId; children: ReactNode }) {
  return (
    <div className="grid gap-section wide:grid-cols-[15rem_minmax(0,1fr)]">
      <div className="max-wide:hidden">
        <Nav current={area} />
      </div>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

function Nav({ current }: { current: AreaId | null }) {
  const { t } = useTranslation(["settings", "shell"]);
  const playing = useQuery(playingQuery);
  return (
    <nav aria-label={t("title")} className="flex flex-col gap-5">
      {groups.map((group, n) => (
        <div key={group.id} className="flex flex-col gap-1">
          <p id={`settings-group-${n}`} className="px-3 text-sm text-muted">
            {groupName(group.id)}
          </p>
          <ul aria-labelledby={`settings-group-${n}`} className="flex flex-col gap-0.5">
            {group.areas.map((id) => (
              <li key={id}>
                <NavLink
                  to={id === "activity" ? "/activity" : `/settings/${id}`}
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
                  {id === "activity" && !!playing.data && (
                    <span className="shrink-0 text-xs text-muted">
                      {t("shell:activityPlaying", { count: playing.data })}
                    </span>
                  )}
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

/** An area that comes in a later phase: its entry shows Settings' shape. */
function Later({ area }: { area: AreaId }) {
  const { t } = useTranslation("settings");
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area={area} />
      <LaterNote>{t("laterArea")}</LaterNote>
    </div>
  );
}

/**
 * How many sessions Activity shows, for its row: asked without Confirm
 * it's you (straight through `fetch`, not `api`), so opening Settings
 * never asks for the password; unconfirmed, there's no count.
 */
const playingQuery = {
  queryKey: ["activity", "sessions", "count"],
  queryFn: async (): Promise<number> => {
    const request = new Request(new URL("/api/v1/activity/sessions", globalThis.location.origin), {
      headers: { "X-Requested-With": "web" },
      credentials: "same-origin",
    });
    const response = await globalThis.fetch(request);
    if (!response.ok) return 0;
    const body = (await response.json()) as { items?: unknown[] };
    return Array.isArray(body.items) ? body.items.length : 0;
  },
} as const;
