// Activity → Tasks (specs/web.md#activity, DESIGN.md#activity): what the
// server is doing, by kind of work, never as its queue. One list, a row per
// kind, grouped by its state; a line on the order work goes in; Coming up beside
// the last 24 hours; then History, a row per finished job from the job
// record, filtered by kind (the address keeps it) and by failures.
import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FocusEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { count, duration, timeOfDay } from "../format";
import { moveQuery } from "../movingIn/data";
import { prefersStill, Problem, Skeleton, Stale } from "../ui";
import { jobsQuery } from "./data";
import { cardModels, groupOf, GROUPS, TaskRow, useRetriesSaid } from "./TaskCards";
import { TaskHistory } from "./TaskHistory";
import { backgroundQuery, hourOf, noneMade } from "./background";
import {
  busyQuery,
  comingTime,
  hourName,
  inQuiet,
  jobsOf,
  knownZone,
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
  // The move from Plex's step, asked only while one is under way.
  const moving = (kinds.data?.items ?? []).some((k) => jobsOf("moving").includes(k.kind) && k.state !== "idle");
  const move = useQuery({ ...moveQuery, enabled: moving, refetchInterval: moving ? 5_000 : false });
  // When the page was shown: an answer from before is an earlier visit's.
  const [shownAt] = useState(() => Date.now());
  // History's heading takes focus once a row's Past runs has filtered it.
  const [toHistory, setToHistory] = useState(0);
  const historyHead = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (!toHistory) return;
    const head = historyHead.current;
    if (!head) return;
    const still = prefersStill();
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
  useRetriesSaid(background.data);
  const keptFocus = useKeptFocus();

  if (kinds.isPending) {
    return (
      <div aria-busy="true">
        <Skeleton className="h-72 rounded-lg" />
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
    zone: knownZone(stats.data?.time_zone),
    // Not a move an earlier visit left in the cache.
    move: moving && move.dataUpdatedAt >= shownAt ? move.data : undefined,
  });
  return (
    <>
      <Stale error={kinds.error} retry={() => void kinds.refetch()} className="act-notice" />
      {background.error && !background.data && !noneMade(background.error) && (
        <Problem error={background.error} retry={() => void background.refetch()} />
      )}
      <h2 className="sr-only">{t("tasks.cardsHeading")}</h2>
      <div className="wl-wrap">
        <div className="wl-list" {...keptFocus}>
          {GROUPS.map((group) => {
            const rows = cards.filter((card) => groupOf(card) === group);
            if (!rows.length) return null;
            return (
              <section key={group} className="wl-group" aria-labelledby={`wl-g-${group}`}>
                <h3 id={`wl-g-${group}`}>{t(`tasks.groups.${group}`)}</h3>
                {/* A list styled without bullets is still a list: Safari drops it otherwise. */}
                <ul className="wl-rows" role="list">
                  {rows.map((card) => (
                    <TaskRow key={card.id} card={card} visit={shownAt} onHistory={onHistory} />
                  ))}
                </ul>
              </section>
            );
          })}
        </div>
      </div>
      <p className="wl-order">{t("tasks.order")}</p>
      <div className="tk-pair">
        <Coming kinds={kinds.data?.items ?? []} background={backgroundData} zone={knownZone(stats.data?.time_zone)} />
        <DayStrip />
      </div>
      <TaskHistory headRef={historyHead} />
    </>
  );
}

/**
 * Keeps focus in a row that moves to another group (a new list, so a new
 * row): the button that had it, found again by the row's name and its
 * action, else (gone, or still busy) the row's name. Focus moved elsewhere on purpose is left be.
 */
function useKeptFocus() {
  const had = useRef<{ el: HTMLElement; name: string; action?: string } | null>(null);
  useLayoutEffect(() => {
    const was = had.current;
    if (!was) return;
    if (was.el.isConnected) {
      // A busy button, disabled, lets focus fall to the page: it's kept for when the row moves.
      const dropped = (was.el as HTMLButtonElement).disabled && document.activeElement === document.body;
      if (document.activeElement !== was.el && !dropped) had.current = null;
      return;
    }
    if (document.activeElement && document.activeElement !== document.body) {
      had.current = null;
      return;
    }
    const name = document.getElementById(was.name);
    const target =
      (was.action && name?.closest("li")?.querySelector<HTMLElement>(`[data-action="${was.action}"]:not(:disabled)`)) ||
      name;
    target?.focus({ preventScroll: true });
    had.current = target ? { el: target, name: was.name, action: target.dataset.action } : null;
  });
  return {
    onFocus: (event: FocusEvent<HTMLElement>) => {
      const name = event.target.closest("li.wl-row")?.getAttribute("aria-labelledby");
      had.current = name ? { el: event.target, name, action: event.target.dataset.action } : null;
    },
    // Left for nothing in particular (a click on the page) while it's still there: let it go.
    // Not for another window, nor a row taken away (looked at once the removal is done).
    onBlur: (event: FocusEvent<HTMLElement>) => {
      const el = event.target as HTMLButtonElement;
      if (event.relatedTarget) return;
      setTimeout(() => {
        const away = document.hasFocus() && el.isConnected && !el.disabled && document.activeElement !== el;
        if (away && had.current?.el === el) had.current = null;
      }, 0);
    },
  };
}

/**
 * Coming up: only what's worth knowing. When quiet hours start and what
 * runs then, the nightly backup, the next guide update; in quiet hours,
 * when they end. Checks that repeat every few minutes never show.
 */
function Coming({
  kinds,
  background,
  zone,
}: {
  kinds: KindSummary[];
  background: Background | null | undefined;
  zone: string | undefined;
}) {
  const { t } = useTranslation("activity");
  const now = new Date();
  // `when` orders them: for quiet hours' end, the next time the server's clock reaches it.
  const rows: { at: Date | null; when: number; time: string; what: string }[] = [];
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
      const after = (((hours.to - zonedHour(now, zone)) % 24) + 24) % 24 || 24;
      rows.push({
        at: null,
        when: now.getTime() + after * 3_600_000,
        time: hourOf(hours.to),
        what: t("tasks.coming.quietEnd", { from: hourOf(hours.from) }),
      });
    } else if (what && !hours.now) {
      const at = nextOf("previews");
      rows.push({ at, when: at?.getTime() ?? 0, time: hourOf(hours.from), what });
    }
  }
  const backup = nextOf("backups");
  if (backup) rows.push({ at: backup, when: backup.getTime(), time: "", what: t("tasks.coming.backup") });
  const guide = nextOf("guide");
  if (guide) rows.push({ at: guide, when: guide.getTime(), time: "", what: t("tasks.coming.guide") });
  rows.sort((a, b) => a.when - b.when);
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
                <time dateTime={row.at.toISOString()}>{comingTime(row.at, now, zone)}</time>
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

/** The last 24 hours, by half hour: watching against background work, quiet hours behind both. */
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

/** A slot's minutes: half an hour. */
const SLOT = 30;

function Strip({ busy, quiet }: { busy: Busy; quiet: { from: number; to: number } | null }) {
  const { t } = useTranslation("activity");
  const zone = knownZone(busy.time_zone);
  const slots = busy.half_hours.map((h) => {
    const start = new Date(h.start);
    const hour = Math.floor(zonedHour(start, zone));
    return {
      start,
      hour,
      quiet: quiet ? inQuiet(hour, quiet.from, quiet.to) : false,
      busy: Math.min(SLOT, h.busy_minutes),
      playing: Math.min(SLOT, h.playing_minutes),
    };
  });
  const n = slots.length || 1;
  const x = (i: number) => (i / n) * 100;
  const quietBusy = slots.filter((s) => s.quiet).reduce((m, s) => m + s.busy, 0);
  const gaveWay = slots.find((s) => s.quiet && s.playing > 0 && s.busy < SLOT);
  const nothing = slots.every((s) => s.busy === 0 && s.playing === 0);
  const line = nothing ? (
    t("tasks.day.nothing")
  ) : (
    <Trans
      t={t}
      i18nKey={quietBusy === 0 ? "tasks.day.noneQuiet" : gaveWay ? "tasks.day.gaveWay" : "tasks.day.busyQuiet"}
      values={{ busy: duration(quietBusy * 60_000), at: gaveWay ? timeOfDay(gaveWay.start, zone) : "" }}
      components={{ b: <b /> }}
    />
  );
  const spoken = nothing
    ? t("tasks.day.nothing")
    : t(quietBusy === 0 ? "tasks.day.noneQuiet" : gaveWay ? "tasks.day.gaveWay" : "tasks.day.busyQuiet", {
        busy: duration(quietBusy * 60_000),
        at: gaveWay ? timeOfDay(gaveWay.start, zone) : "",
      }).replace(/<\/?b>/g, "");
  const bands: [number, number][] = [];
  slots.forEach((s, i) => {
    if (!s.quiet) return;
    const last = bands[bands.length - 1];
    if (last && last[1] === i) last[1] = i + 1;
    else bands.push([i, i + 1]);
  });
  // Every six hours.
  const ticks = [0, 12, 24, 36].filter((i) => i < slots.length);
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
                x={x(i) + 0.15}
                y={26 - (s.playing / SLOT) * 24}
                width={100 / n - 0.3}
                height={(s.playing / SLOT) * 24}
              />
            ) : null,
          )}
          {slots.map((s, i) =>
            s.busy ? (
              <rect key={`b${i}`} className="ds-work" x={x(i)} y={34} width={(100 / n) * (s.busy / SLOT)} height={24} />
            ) : null,
          )}
          <line className="ds-base" x1={0} x2={100} y1={58} y2={58} />
        </svg>
        <span className="ds-ticks" aria-hidden="true">
          {ticks.map((i) => (
            <span key={i} style={{ left: `${x(i)}%` }}>
              {hourName(slots[i]!.hour)}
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
                  <th scope="row">
                    {s.quiet ? t("tasks.day.fromQuiet", { time: timeOfDay(s.start, zone) }) : timeOfDay(s.start, zone)}
                  </th>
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
