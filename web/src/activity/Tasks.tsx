// Activity → Tasks (specs/web.md#activity, DESIGN.md#activity): what the
// server is doing, by kind of work, never as its queue. A card per kind,
// placed by its state; a line on the order work goes in; Coming up beside
// the last 24 hours; then History, a row per finished job from the job
// record, filtered by kind (the address keeps it) and by failures.
import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { count, date, duration } from "../format";
import { t } from "../i18n";
import { Icon, Problem, Skeleton, Stale } from "../ui";
import { jobsQuery, timeOf } from "./data";
import { cardModels, isSmall, TaskCard } from "./TaskCards";
import { TaskHistory } from "./TaskHistory";
import { backgroundQuery, hourOf, noneMade } from "./background";
import {
  busyQuery,
  daysAgo,
  hourName,
  inQuiet,
  jobsOf,
  kindsQuery,
  statsQuery,
  zonedHour,
  type Busy,
  type KindSummary,
  type WorkId,
} from "./work";

type Background = import("../schema").components["schemas"]["BackgroundAnswer"];

export function Tasks() {
  const { t } = useTranslation("activity");
  const [params, setParams] = useSearchParams();
  const kinds = useQuery(kindsQuery);
  const jobs = useQuery(jobsQuery);
  const background = useQuery({ ...backgroundQuery, refetchInterval: 5_000 });
  const stats = useQuery(statsQuery);
  // History's heading takes focus once a card's History has filtered it.
  const [toHistory, setToHistory] = useState(0);
  const historyHead = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (!toHistory) return;
    const head = historyHead.current;
    if (!head) return;
    const still = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    head.scrollIntoView?.({ block: "start", behavior: still ? "auto" : "smooth" });
    head.focus({ preventScroll: true });
  }, [toHistory]);
  const onHistory = useCallback(
    (id: WorkId, failed?: boolean) => {
      const next = new URLSearchParams(params);
      next.set("kind", id);
      if (failed) next.set("show", "failed");
      else next.delete("show");
      setParams(next, { replace: true, preventScrollReset: true });
      setToHistory((n) => n + 1);
    },
    [params, setParams],
  );

  if (kinds.isPending) {
    return (
      <div className="flex flex-col gap-3" aria-busy="true">
        <div className="wk-grid">
          <Skeleton className="h-44 rounded-lg" />
          <Skeleton className="h-44 rounded-lg" />
          <Skeleton className="h-44 rounded-lg" />
        </div>
      </div>
    );
  }
  if (kinds.error && !kinds.data) return <Problem error={kinds.error} retry={() => void kinds.refetch()} />;
  const backgroundData: Background | null | undefined =
    background.error && !background.data && noneMade(background.error) ? null : background.data;
  const cards = cardModels({
    kinds: kinds.data?.items ?? [],
    jobs: jobs.data,
    background: backgroundData,
    previewStats: stats.data?.items.find((k) => k.kind === "playback.previews"),
    now: new Date(),
  });
  const full = cards.filter((c) => !isSmall(c));
  const small = cards.filter(isSmall);
  return (
    <>
      <Stale error={kinds.error} retry={() => void kinds.refetch()} className="act-notice" />
      <h2 className="sr-only">{t("tasks.cardsHeading")}</h2>
      {full.length > 0 && (
        <div className="wk-grid">
          {full.map((card) => (
            <TaskCard key={card.id} card={card} small={false} onHistory={onHistory} />
          ))}
        </div>
      )}
      {small.length > 0 && (
        <div className="wk-grid wk-quiet">
          {small.map((card) => (
            <TaskCard key={card.id} card={card} small onHistory={onHistory} />
          ))}
        </div>
      )}
      <p className="wk-order">
        <Icon name="playlist" className="wk-icon" />
        <span>{t("tasks.order")}</span>
      </p>
      <div className="tk-pair">
        <Coming kinds={kinds.data?.items ?? []} background={backgroundData} />
        <DayStrip />
      </div>
      <TaskHistory headRef={historyHead} />
    </>
  );
}

/**
 * Coming up: only what's worth knowing. When quiet hours start and what
 * runs then, the nightly backup, the next guide update; in quiet hours,
 * when they end. Checks that repeat every few minutes never show.
 */
function Coming({ kinds, background }: { kinds: KindSummary[]; background: Background | null | undefined }) {
  const { t } = useTranslation("activity");
  const now = new Date();
  const rows: { at: Date | null; time: string; what: string }[] = [];
  const hours = background?.quiet_hours;
  const previews = background?.kinds.find((k) => k.kind === "previews");
  const nextOf = (id: WorkId) => {
    const jobs = jobsOf(id);
    const times = kinds
      .filter((k) => jobs.includes(k.kind))
      .map((k) => k.next)
      .filter((n): n is string => !!n)
      .sort();
    return times[0] ? new Date(times[0]) : null;
  };
  if (hours && previews && previews.state !== "off") {
    const what =
      previews.state === "paused"
        ? t("tasks.coming.previewsPaused")
        : previews.waiting === "transcoder" || background === null
          ? t("tasks.coming.previewsTranscoder")
          : previews.to_go > 0
            ? t("tasks.coming.previews", { left: count(previews.to_go) })
            : null;
    if (hours.now && previews.to_go > 0) {
      rows.push({ at: null, time: hourOf(hours.to), what: t("tasks.coming.quietEnd", { from: hourOf(hours.from) }) });
    } else if (what && !hours.now) {
      const at = nextOf("previews");
      rows.push({ at, time: hourOf(hours.from), what });
    }
  }
  const backup = nextOf("backups");
  if (backup) rows.push({ at: backup, time: "", what: t("tasks.coming.backup") });
  const guide = nextOf("guide");
  if (guide) rows.push({ at: guide, time: "", what: t("tasks.coming.guide") });
  // Quiet hours' end has no date: it's within the night, so first.
  rows.sort((a, b) => (a.at?.getTime() ?? 0) - (b.at?.getTime() ?? 0));
  return (
    <section className="tasks-sec" aria-labelledby="t-coming">
      <h2 id="t-coming">{t("tasks.coming.title")}</h2>
      {rows.length === 0 ? (
        <p className="tk-none">{t("tasks.coming.nothing")}</p>
      ) : (
        <ul className="coming">
          {rows.map((row) => (
            <li key={row.what}>
              {row.at ? (
                <time dateTime={row.at.toISOString()}>{comingTime(row.at, now)}</time>
              ) : (
                <time>{row.time}</time>
              )}
              <span>{row.what}</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** A time in Coming up: the time, for today and tonight; "Tomorrow, 6:00 AM"; "Dec 3, 3:00 AM". */
export function comingTime(at: Date, now: Date): string {
  const time = timeOf(at);
  const days = -daysAgo(at, now);
  if (days <= 0 || (days === 1 && at.getHours() < 6 && now.getHours() >= 12)) return time;
  if (days === 1) return t("activity:tasks.coming.tomorrow", { time });
  return t("activity:tasks.coming.on", { day: date(at, { month: "short", day: "numeric" }), time });
}

/** The last 24 hours, by hour: watching against background work, quiet hours behind both. */
function DayStrip() {
  const { t } = useTranslation("activity");
  const busy = useQuery(busyQuery);
  const background = useQuery(backgroundQuery);
  const hours = background.data?.quiet_hours;
  return (
    <section className="tasks-sec ds" aria-labelledby="ds-h">
      <h2 id="ds-h">{t("tasks.day.title")}</h2>
      {busy.error && !busy.data ? (
        <p className="chart-line">{t("tasks.day.unread")}</p>
      ) : busy.data ? (
        <Strip busy={busy.data} quiet={hours ? { from: hours.from, to: hours.to } : null} />
      ) : (
        <Skeleton className="h-20 rounded-md" />
      )}
    </section>
  );
}

function Strip({ busy, quiet }: { busy: Busy; quiet: { from: number; to: number } | null }) {
  const { t } = useTranslation("activity");
  const slots = busy.hours.map((h) => {
    const start = new Date(h.start);
    const hour = Math.floor(zonedHour(start, busy.time_zone));
    return {
      start,
      hour,
      quiet: quiet ? inQuiet(hour, quiet.from, quiet.to) : false,
      busy: Math.min(60, h.busy_minutes),
      playing: Math.min(60, h.playing_minutes),
    };
  });
  const n = slots.length || 1;
  const x = (i: number) => (i / n) * 100;
  const quietBusy = slots.filter((s) => s.quiet).reduce((m, s) => m + s.busy, 0);
  const gaveWay = slots.find((s) => s.quiet && s.playing > 0 && s.busy < 60);
  const nothing = slots.every((s) => s.busy === 0 && s.playing === 0);
  const line = nothing ? (
    t("tasks.day.nothing")
  ) : (
    <Trans
      t={t}
      i18nKey={quietBusy === 0 ? "tasks.day.noneQuiet" : gaveWay ? "tasks.day.gaveWay" : "tasks.day.busyQuiet"}
      values={{ busy: duration(quietBusy * 60_000), at: gaveWay ? timeOf(gaveWay.start) : "" }}
      components={{ b: <b /> }}
    />
  );
  const spoken = nothing
    ? t("tasks.day.nothing")
    : t(quietBusy === 0 ? "tasks.day.noneQuiet" : gaveWay ? "tasks.day.gaveWay" : "tasks.day.busyQuiet", {
        busy: duration(quietBusy * 60_000),
        at: gaveWay ? timeOf(gaveWay.start) : "",
      }).replace(/<\/?b>/g, "");
  const bands: [number, number][] = [];
  slots.forEach((s, i) => {
    if (!s.quiet) return;
    const last = bands[bands.length - 1];
    if (last && last[1] === i) last[1] = i + 1;
    else bands.push([i, i + 1]);
  });
  const ticks = [0, 6, 12, 18].filter((i) => i < slots.length);
  return (
    <>
      <p className="chart-line">{line}</p>
      <div className="ds-plot" role="img" aria-label={t("tasks.day.label", { line: spoken })}>
        <span className="ds-lab" aria-hidden="true">
          <span className="key k-3">{t("tasks.day.watching")}</span>
          <span className="key k-2">{t("tasks.day.work")}</span>
        </span>
        <svg viewBox="0 0 100 60" preserveAspectRatio="none" aria-hidden="true">
          {bands.map(([a, b]) => (
            <rect key={a} className="nt-quiet" x={x(a)} y={0} width={x(b) - x(a)} height={60} />
          ))}
          <line className="ds-base" x1={0} x2={100} y1={26} y2={26} />
          {slots.map((s, i) =>
            s.playing ? (
              <rect
                key={`w${i}`}
                className="ds-watch"
                x={x(i) + 0.3}
                y={26 - (s.playing / 60) * 24}
                width={100 / n - 0.6}
                height={(s.playing / 60) * 24}
              />
            ) : null,
          )}
          {slots.map((s, i) =>
            s.busy ? (
              <rect key={`b${i}`} className="ds-work" x={x(i)} y={34} width={(100 / n) * (s.busy / 60)} height={24} />
            ) : null,
          )}
          <line className="ds-base" x1={0} x2={100} y1={58} y2={58} />
        </svg>
        <span className="ds-ticks" aria-hidden="true">
          {ticks.map((i) => (
            <span key={i} style={{ left: `${x(i)}%` }}>
              {hourName(slots[i]!.start.getHours())}
            </span>
          ))}
          <span style={{ left: "100%" }}>{t("tasks.day.now")}</span>
        </span>
      </div>
      <details>
        <summary>{t("tasks.table.show")}</summary>
        <div className="tbl-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">{t("tasks.day.from")}</th>
                <th scope="col">{t("tasks.day.watchingMinutes")}</th>
                <th scope="col">{t("tasks.day.workMinutes")}</th>
              </tr>
            </thead>
            <tbody>
              {slots.map((s) => (
                <tr key={s.start.toISOString()}>
                  <th scope="row">{s.quiet ? t("tasks.day.fromQuiet", { time: timeOf(s.start) }) : timeOf(s.start)}</th>
                  <td>{s.playing ? t("tasks.day.minutes", { count: s.playing }) : "–"}</td>
                  <td>{s.busy ? t("tasks.day.minutes", { count: s.busy }) : "–"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </>
  );
}
