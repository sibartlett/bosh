import type { ReactNode } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { useTranslation } from "react-i18next";
import { Icon } from "./ui";

/** Follow the original history entry so the filter, scroll and selected result all return. */
export function SearchBack({
  children,
  art = false,
  plainClass = "back",
}: {
  children: ReactNode;
  art?: boolean;
  plainClass?: string;
}) {
  const { t } = useTranslation("search");
  const navigate = useNavigate();
  const href = (useLocation().state as { searchFrom?: string } | null)?.searchFrom;
  if (!href?.startsWith("/search?")) return children;
  return (
    <Link
      className={`tap-room ${art ? "back on-art" : plainClass}`}
      to={href}
      onClick={(e) => {
        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        navigate(-1);
      }}
    >
      <Icon name="left" />
      {t("backToResults")}
    </Link>
  );
}
