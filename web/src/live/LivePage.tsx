// `/live` until the guide comes (a later wave, specs/web.md#live-tv): with
// no provider, administrators get "Set up Live TV" and Add a provider, and
// others are told it isn't set up yet; with one, administrators go on to
// Settings → Live TV. A profile Live TV is off for is told so.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link, Navigate } from "react-router";
import { Failure, type Me } from "../api";
import { isAdmin } from "../shell";
import { buttonClass, EmptyState, Problem, Skeleton } from "../ui";
import { myGroupsQuery } from "./data";
import { NoProvider } from "./Providers";

export default function LivePage({ me }: { me: Me }) {
  const { t } = useTranslation("live");
  const admin = isAdmin(me);
  const groups = useQuery({ ...myGroupsQuery, retry: false });
  const status = groups.error instanceof Failure ? groups.error.status : null;
  if (groups.isPending) return <Skeleton className="h-64 w-full max-w-[44rem]" />;
  if (status === 403) {
    return (
      <EmptyState
        level={1}
        icon="antenna"
        title={t("page.offTitle", { name: me.profile.name })}
        action={
          <Link className={buttonClass("secondary")} to="/">
            {t("page.home")}
          </Link>
        }
      >
        {t("page.offLine")}
      </EmptyState>
    );
  }
  if (groups.error && status !== 503) return <Problem error={groups.error} retry={() => void groups.refetch()} />;
  const none = status === 503 || (groups.data?.items.length ?? 0) === 0;
  // An administrator goes to Settings, which knows what's missing: no
  // provider, or one whose groups are yet to be chosen.
  if (admin && status !== 503) return <Navigate to="/settings/live-tv" replace />;
  if (admin) return <NoProvider level={1} />;
  if (!none) return <Navigate to="/" replace />;
  return (
    <EmptyState level={1} icon="antenna" title={t("page.notYetTitle")}>
      {t("page.notYetLine")}
    </EmptyState>
  );
}
