// Moving in again, offered where it brings something: its button, and the
// recording rules a move left waiting for Live TV once it has a guide
// (specs/moving-in.md#moving-in-again), on Moving in and on Settings →
// Live TV.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { count } from "../format";
import { guidesQuery } from "../live/data";
import { buttonClass, Icon, Notice } from "../ui";
import { area, waitingForLive, type MoveState } from "./data";
import { SignInButton } from "./MovingInArea";

/** Moving in again: straight to its page when signed in, else signing in with Plex first. */
export function MoveAgainButton({ move, kind = "primary" }: { move: MoveState; kind?: "primary" | "secondary" }) {
  const { t } = useTranslation("movingIn");
  if (move.signed_in) {
    return (
      <Link className={buttonClass(kind)} to={`${area}/again`}>
        <Icon name="move" className="size-5" />
        {t("again.button")}
      </Link>
    );
  }
  return (
    <SignInButton after="again" kind={kind}>
      {t("again.button")}
    </SignInButton>
  );
}

/** Whether a guide's programs are here: it was read, or stopped part way, which keeps those before. */
const hasPrograms = (guide: { refreshed?: number | null; refresh_error?: string | null }) =>
  guide.refreshed != null || guide.refresh_error === "live.guide_cut_off";

/**
 * The rules a finished move left waiting for Live TV, once it has channels
 * whose guide has been read, which a rule is matched against; nothing while
 * none wait.
 */
export function RulesReady({ move }: { move: MoveState | undefined }) {
  const { t } = useTranslation("movingIn");
  const waiting = move?.state === "finished" ? waitingForLive(move.run?.progress.care).length : 0;
  const guides = useQuery({
    ...guidesQuery,
    enabled: waiting > 0,
    retry: false,
    // One being read for the first time ends read or with an error.
    refetchInterval: (q) => (q.state.data?.items.some((g) => !hasPrograms(g) && !g.refresh_error) ? 5000 : false),
  });
  const guided = waiting > 0 && Boolean(guides.data?.items.some((g) => g.used_by > 0 && hasPrograms(g)));
  // A guide is matched to hidden channels too, and a rule only to one that's shown.
  const channels = useQuery({
    queryKey: ["live", "channels", "count"],
    queryFn: () => call(api.GET("/api/v1/live/channels", { params: { query: { limit: 1 } } })),
    enabled: guided,
    retry: false,
  });
  if (!move || !guided || !channels.data?.total) return null;
  return (
    <Notice
      tone="good"
      icon="record"
      title={t("done.liveReadyTitle", { count: waiting, n: count(waiting) })}
      className="max-w-[52rem]"
      action={<MoveAgainButton move={move} kind="secondary" />}
    >
      {t("done.liveReadyLine")}
    </Notice>
  );
}
