// Activity, for administrators (specs/web.md#activity, DESIGN.md#activity),
// loaded on demand: the head, the tabs, and the tab the address names.
// For now its Dashboard and History; Now playing and Tasks join them in
// the same frame, which then opens on Now playing.
import { useTranslation } from "react-i18next";
import { Link, Navigate, NavLink, Route, Routes } from "react-router";
import type { Me } from "../api";
import { isAdmin } from "../shell";
import { buttonClass, cx, EmptyState } from "../ui";
import { Dashboard } from "./Dashboard";
import { History } from "./History";
import "./activity.css";

export default function ActivityPage({ me }: { me: Me }) {
  const { t } = useTranslation("activity");
  if (!isAdmin(me)) {
    return (
      <EmptyState
        level={1}
        icon="history"
        title={t("title")}
        action={
          <Link to="/" className={buttonClass("secondary")}>
            {t("goHome")}
          </Link>
        }
      >
        {t("notAdmin")}
      </EmptyState>
    );
  }
  return (
    <div className="act flex flex-col gap-6">
      <header className="flex flex-col gap-4">
        <div className="flex flex-col gap-2">
          <h1 className="font-display text-heading">{t("title")}</h1>
          <p className="text-base text-ink-soft">{t("line")}</p>
        </div>
        <Tabs />
      </header>
      <Routes>
        <Route index element={<Navigate to="dashboard" replace />} />
        <Route path="dashboard" element={<Dashboard />} />
        <Route path="history" element={<History />} />
        <Route path="*" element={<Navigate to="/activity" replace />} />
      </Routes>
    </div>
  );
}

function Tabs() {
  const { t } = useTranslation("activity");
  const tabs = [
    { to: "/activity/dashboard", label: t("tabs.dashboard") },
    { to: "/activity/history", label: t("tabs.history") },
  ];
  return (
    <nav aria-label={t("tabs.label")} className="tabs flex gap-1 overflow-x-auto border-b border-line">
      {tabs.map((tab) => (
        <NavLink
          key={tab.to}
          to={tab.to}
          className={({ isActive }) =>
            cx(
              "-mb-px inline-flex min-h-11 items-center gap-2 border-b-2 px-3 text-md whitespace-nowrap no-underline",
              isActive ? "border-primary font-semibold text-primary-strong" : "border-transparent text-ink-soft hover:text-ink",
            )
          }
        >
          {tab.label}
        </NavLink>
      ))}
    </nav>
  );
}
