// Now playing (specs/web.md#activity, DESIGN.md#activity): the stat strip,
// then a card for each session the viewer may see, newest first. The
// route leaves out what an administrator who isn't the owner doesn't see,
// and nothing here hints at it. Positions move on each second between
// answers; the event stream says when a session starts, changes or ends.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { Me } from "../api";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Problem, Skeleton, Notice, EmptyState } from "../ui";
import { useSay } from "../settings/common";
import { mbpsOf, sessionsQuery, type Session, type Sessions } from "./data";
import { SessionCard } from "./SessionCard";
import { StopDialog, type Stopped } from "./StopDialog";
import { PlacesCredit } from "../places";

/** The time now, a second at a time, for the positions as they move on. */
function useSecond(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(tick);
  }, []);
  return now;
}

export function NowPlaying() {
  const { t } = useTranslation("activity");
  const sessions = useQuery(sessionsQuery);
  const me = useQueryClient().getQueryData<Me>(["me"]);
  const admin = !!me && me.profile.role !== "member";
  const now = useSecond();
  const say = useSay();
  const [stopping, setStopping] = useState<Session | null>(null);
  const [done, setDone] = useState<string | null>(null);
  // Leaving after a stop: faded as it goes, then gone from the list until the next answer drops it.
  const [leaving, setLeaving] = useState<ReadonlySet<string>>(() => new Set());

  if (sessions.isPending) {
    return (
      <div className="flex flex-col gap-4" aria-busy="true">
        <Skeleton className="h-12 w-80 max-w-full" />
        <div className="sess-grid">
          <Skeleton className="h-72" />
          <Skeleton className="h-72" />
        </div>
      </div>
    );
  }
  if (sessions.error && !sessions.data) return <Problem error={sessions.error} retry={() => void sessions.refetch()} />;
  const data = sessions.data as Sessions;
  // Moved on since the answer while playing, up to its length.
  const since = Math.max(0, now - sessions.dataUpdatedAt);
  const list = data.items.map((s) => {
    if (s.state !== "playing") return s;
    const at = s.position_ms + since;
    return { ...s, position_ms: s.duration_ms ? Math.min(at, s.duration_ms) : at };
  });

  const stopped = (result: Stopped) => {
    const { session } = result;
    setStopping(null);
    setDone(result.words);
    say(result.words);
    const reduced = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? true;
    const drop = () => {
      setLeaving((was) => new Set(was).add(session.id));
      void sessions.refetch();
      // Focus goes to the page's heading, the card it was on having gone.
      document.querySelector<HTMLElement>(".act-head h1")?.focus();
    };
    if (reduced) drop();
    else {
      document.getElementById(`sess-${session.id}`)?.classList.add("is-leaving");
      setTimeout(drop, 350);
    }
  };

  const shown = list.filter((s) => !leaving.has(s.id));
  return (
    <>
      <StatStrip totals={data.totals} />
      {done && <Notice tone="good" live={false} className="act-notice" title={done} />}
      {shown.length ? (
        <ul className="sess-grid" aria-label={t("card.sessions")}>
          {shown.map((s) => (
            <SessionCard key={s.id} session={s} admin={admin} onStop={() => setStopping(s)} />
          ))}
        </ul>
      ) : (
        <EmptyState icon="movie" title={t("empty.title")}>
          {t("empty.line")}
        </EmptyState>
      )}
      <PlacesCredit places={shown.map((s) => s.place)} className="mt-5" />
      {stopping && <StopDialog session={stopping} onClose={() => setStopping(null)} onStopped={stopped} />}
    </>
  );
}

/** Playing, Sending and Transcoder in one quiet row (DESIGN.md#the-stat-strip). */
function StatStrip({ totals }: { totals: Sessions["totals"] }) {
  const { t } = useTranslation("activity");
  return (
    <dl className="stat-strip" aria-label={t("stats.label")}>
      <div>
        <dt>{t("stats.playing")}</dt>
        <dd>
          <span className="num">{totals.playing}</span>
          {totals.paused > 0 && <small>{t("stats.paused", { count: totals.paused })}</small>}
        </dd>
      </div>
      <div>
        <dt>{t("stats.sending")}</dt>
        <dd>
          {t("stats.mbps", { mbps: mbpsOf(totals.kbps) })}
          {totals.away_kbps > 0 && <small>{t("stats.away", { mbps: mbpsOf(totals.away_kbps) })}</small>}
        </dd>
      </div>
      <div>
        <dt>{t("stats.transcoder")}</dt>
        <dd>
          {t("stats.sessions", { count: totals.transcoder })}
          {totals.transcoder > 0 && (
            <small>
              {totals.converting_video > 0 ? t("stats.video", { count: totals.converting_video }) : t("stats.noVideo")}
            </small>
          )}
        </dd>
      </div>
    </dl>
  );
}
