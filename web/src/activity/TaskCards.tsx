// Activity → Tasks' cards (DESIGN.md#a-card-per-kind-of-work): one per
// kind of work, each its state in plain words with its icon, a backlog's
// progress, what happened last, its failures and its actions. A card's
// place follows its state: what's working, waiting, paused, can't run or
// has failures comes first, in full; what's up to date or next at a time
// after, small, and on phones folded to a line whose name opens it.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { andList, count, percent, when } from "../format";
import { t as i18nT } from "../i18n";
import type { components } from "../schema";
import { useSay } from "../settings/common";
import { buttonClass, Button, cx, Icon, Problem, Spinner, type IconName } from "../ui";
import { jobsQuery, subjectWords, type Jobs } from "./data";
import { backgroundQuery, hourOf } from "./background";
import {
  BACKLOG,
  comingTime,
  jobsOf,
  kindsQuery,
  nextWords,
  nightState,
  previewFailuresQuery,
  quietShort,
  ranAt,
  runWords,
  settle,
  workName,
  WORK,
  type KindStats,
  type KindSummary,
  type Run,
  type WorkId,
} from "./work";

type Background = components["schemas"]["BackgroundAnswer"];
type Previews = components["schemas"]["BackgroundKind"];

export type Tone = "busy" | "waiting" | "paused" | "problem" | "done" | "idle";

type Action = "makeNow" | "backToQuiet" | "pause" | "resume" | "backupNow" | "updateNow" | "transcoder" | "open";

/** What a card says and offers. */
export interface CardModel {
  id: WorkId;
  tone: Tone;
  icon: IconName | "spinner";
  state: string;
  /** How far the one video it's on has got, after the state: "· 38 %". */
  pct?: number;
  line?: string;
  /** Change quiet hours, under the state. */
  quietLink?: boolean;
  progress?: { done: number; total: number; unit: "videos"; left?: string };
  last?: string;
  /** What failed: files of a run, runs waiting to try again, or the last run itself. */
  fails?: { of: "files" | "runs" | "run"; count: number; words: string; retry: boolean };
  /** Failures being tried again, in place of the failures' box until they end: how many, and which it's on. */
  trying?: { count: number; on: string; making: boolean; progress: number | null };
  actions: Action[];
}

/** What the cards are made from. */
export interface CardData {
  kinds: KindSummary[];
  jobs: Jobs | undefined;
  /** Seek previews as Settings counts them; null where the server makes none (no transcoder). */
  background: Background | null | undefined;
  previewStats: KindStats | undefined;
  now: Date;
  /** The server's time zone, whose clock the page's times are on. */
  zone?: string;
}

/** The kinds of the server's that have a card, each as it is now. */
export function cardModels(data: CardData): CardModel[] {
  const known = new Set(data.kinds.map((k) => k.kind));
  const fresh = data.kinds.every((k) => !k.last_run && !k.last_checked);
  return WORK.filter((w) => w.card && w.jobs.some((j) => known.has(j)))
    .map((w) => (w.id === "previews" ? previewsCard(data, fresh) : kindCard(w.id, data, fresh)))
    .filter((card): card is CardModel => card !== null);
}

/** Whether a card is small: nothing going on and nothing wrong. */
export function isSmall(card: CardModel): boolean {
  return (card.tone === "done" || card.tone === "idle") && !card.fails;
}

function summariesOf(id: WorkId, data: CardData): KindSummary[] {
  const jobs = jobsOf(id);
  return data.kinds.filter((k) => jobs.includes(k.kind));
}

/** The latest of the kinds' last runs. */
function lastRun(summaries: KindSummary[]): Run | null {
  return summaries
    .map((k) => k.last_run)
    .filter((r): r is Run => !!r)
    .reduce<Run | null>((latest, r) => (!latest || r.ended > latest.ended ? r : latest), null);
}

function lastWords(run: Run | null, now: Date, zone?: string): string {
  if (!run) return tr("tasks.hasntRun");
  return tr("tasks.lastRan", { when: ranAt(new Date(run.ended), now, zone), what: runWords(run) });
}

/** A key of the page's words, outside a component. */
function tr(key: string, values?: Record<string, unknown>): string {
  return (i18nT as unknown as (key: string, values?: Record<string, unknown>) => string)(`activity:${key}`, values);
}

function soonest(summaries: KindSummary[]): Date | null {
  const times = summaries.map((k) => k.next).filter((n): n is string => !!n);
  if (!times.length) return null;
  return new Date(times.sort()[0]!);
}

function kindCard(id: WorkId, data: CardData, fresh: boolean): CardModel | null {
  const summaries = summariesOf(id, data);
  const jobKinds = jobsOf(id);
  const run = lastRun(summaries);
  const last = lastWords(run, data.now, data.zone);
  const state = (s: KindSummary["state"]) => summaries.some((k) => k.state === s);
  const scheduled = !BACKLOG.has(id);
  const next = soonest(summaries);
  const extra: Action[] = id === "backups" ? ["backupNow"] : id === "guide" ? ["updateNow"] : [];
  if (id === "moving") {
    if (!state("running") && !state("waiting") && !state("retrying") && !state("paused")) return null;
    const running = data.jobs?.running.find((j) => jobKinds.includes(j.kind));
    return {
      id,
      tone: "busy",
      icon: "spinner",
      state: running
        ? tr("tasks.state.movingOn", { what: subjectWords(running.subject) || workName(id) })
        : tr("tasks.state.moving"),
      actions: ["open"],
    };
  }
  // A kind the server runs but has nothing to show for: no guide yet, say.
  if (id === "guide" && !run && !next && state("idle") && summaries.every((k) => k.state === "idle")) return null;
  const retrying = data.jobs?.retrying.filter((j) => jobKinds.includes(j.kind)) ?? [];
  const failedLast = run && run.outcome !== "failed" && run.outcome !== "gave_up" ? run.failed : 0;
  const fails =
    retrying.length > 0
      ? {
          of: "runs" as const,
          count: retrying.length,
          words: tr("tasks.fails.runs", { count: retrying.length, shown: count(retrying.length) }),
          retry: true,
        }
      : failedLast > 0
        ? {
            of: "files" as const,
            count: failedLast,
            // A scan's failures are folders that just became unreadable.
            words: tr(id === "scans" ? "tasks.fails.folders" : "tasks.fails.files", {
              count: failedLast,
              shown: count(failedLast),
            }),
            retry: false,
          }
        : run && (run.outcome === "gave_up" || run.outcome === "failed")
          ? {
              of: "run" as const,
              count: 1,
              // The card's state already says the run failed; the box says why.
              words: run.error ?? tr("tasks.fails.noReason"),
              retry: false,
            }
          : undefined;
  if (state("paused")) {
    const paused = data.jobs?.waiting.find((k) => jobKinds.includes(k.kind) && k.paused)?.paused;
    return {
      id,
      tone: "paused",
      icon: "pause",
      state: tr("tasks.state.paused"),
      line: pausedLine(paused),
      last,
      fails,
      actions: ["resume"],
    };
  }
  if (state("running")) {
    const running = data.jobs?.running.find((j) => jobKinds.includes(j.kind));
    const what = running ? subjectWords(running.subject) : "";
    return {
      id,
      tone: "busy",
      icon: "spinner",
      state: what ? tr("tasks.state.workingOn", { what }) : tr("tasks.state.working"),
      last,
      fails,
      actions: ["pause"],
    };
  }
  if (state("retrying")) {
    const at = retrying
      .map((j) => j.next)
      .filter((n): n is string => !!n)
      .sort()[0];
    return {
      id,
      tone: "waiting",
      icon: "refresh",
      state: at
        ? tr("tasks.state.retryingAt", { time: comingTime(new Date(at), data.now, data.zone) })
        : tr("tasks.state.retrying"),
      last,
      fails,
      // Asking now would join the job that waits to try again.
      actions: ["pause"],
    };
  }
  if (state("waiting")) {
    // One is on its way: asking again would add nothing.
    return {
      id,
      tone: "waiting",
      icon: "clock",
      state: tr("tasks.state.waiting"),
      last,
      fails,
      actions: ["pause"],
    };
  }
  if (scheduled && next) {
    const failedRun = fails && fails.of !== "files";
    return {
      id,
      tone: failedRun ? "problem" : "done",
      icon: failedRun ? "alert" : "clock",
      state: nextWords(next, data.now, data.zone),
      last,
      fails,
      actions: extra,
    };
  }
  if (fresh || (!run && !summaries.some((k) => k.last_checked))) {
    return {
      id,
      tone: "idle",
      icon: "minus",
      state: tr("tasks.state.nothingYet"),
      last: tr("tasks.hasntRun"),
      actions: extra,
    };
  }
  // Files that failed leave the kind up to date; a run that failed doesn't.
  const upToDate = !fails || fails.of === "files";
  return {
    id,
    tone: upToDate ? "done" : "problem",
    icon: upToDate ? "check" : "alert",
    state: !fails
      ? tr("tasks.state.upToDate")
      : fails.of === "files"
        ? tr(id === "scans" ? "tasks.state.upToDateButFolders" : "tasks.state.upToDateBut", {
            count: fails.count,
            shown: count(fails.count),
          })
        : tr("tasks.state.lastFailed"),
    last,
    fails,
    actions: extra,
  };
}

function pausedLine(paused: { by?: string | null; since: string } | null | undefined): string {
  if (!paused) return tr("tasks.state.pausedLine");
  return paused.by
    ? tr("tasks.state.pausedBy", { name: paused.by, when: when(paused.since) })
    : tr("tasks.state.pausedSince", { when: when(paused.since) });
}

/** What tonight has made so far: the night whose quiet hours are on now, its running run's too. */
function tonight(stats: KindStats | undefined, hours: { from: number; to: number } | undefined, now: Date): number {
  if (!hours) return 0;
  const on = (stats?.nights ?? []).find((n) => nightState(new Date(n.start), hours.from, hours.to, now) === "now");
  return on?.done ?? 0;
}

/** What last night made: the latest night of the record whose quiet hours have ended. */
function lastNight(stats: KindStats | undefined, hours: { from: number; to: number } | undefined, now: Date): number {
  if (!hours) return 0;
  const done = (stats?.nights ?? []).filter((n) => nightState(new Date(n.start), hours.from, hours.to, now) === "done");
  return done[done.length - 1]?.done ?? 0;
}

function previewsCard(data: CardData, fresh: boolean): CardModel | null {
  const id: WorkId = "previews";
  const summaries = summariesOf(id, data);
  const run = lastRun(summaries);
  const b: Previews | undefined = data.background?.kinds.find((k) => k.kind === "previews");
  const hours = data.background?.quiet_hours;
  const quiet = hours ? quietShort(hours.from, hours.to) : "";
  const last = lastWords(run, data.now, data.zone);
  const night = lastNight(data.previewStats, hours, data.now);
  // A backlog's last line is what last night made, not its last run's part of it.
  const madeLastNight = night ? tr("tasks.previews.lastNight", { quiet, count: night, shown: count(night) }) : last;
  const ranLastNight = night ? tr("tasks.previews.ranLastNight", { quiet, count: night, shown: count(night) }) : last;
  const unit = "videos" as const;
  const progress = b && b.files > 0 ? { done: b.done, total: b.files, unit } : undefined;
  const withNights =
    progress && b && b.to_go > 0
      ? {
          ...progress,
          left: b.nights_left
            ? tr("tasks.progress.leftNights", { left: count(b.to_go), count: b.nights_left })
            : tr("tasks.progress.left", { left: count(b.to_go) }),
        }
      : progress;
  const without =
    progress && b && b.to_go > 0
      ? { ...progress, left: tr("tasks.progress.left", { left: count(b.to_go) }) }
      : progress;
  const failed = b?.failed ?? 0;
  const fails = failed
    ? {
        of: "files" as const,
        count: failed,
        words: tr("tasks.fails.previews", { count: failed, shown: count(failed) }),
        retry: true,
      }
    : undefined;
  // Tried again, one at a time: which it's on (the one being made, else the next).
  const retrying = b?.retrying ?? [];
  const on = retrying.find((r) => r.making) ?? retrying[0];
  const trying = on
    ? {
        count: retrying.length,
        on: on.title ?? tr("tasks.previews.aVideo"),
        making: on.making,
        progress: on.making ? (on.progress ?? null) : null,
      }
    : undefined;
  // How far the video it's on has got: only while it's on one.
  const pct = b?.making.length === 1 ? (b.making[0]!.progress ?? undefined) : undefined;
  // The server makes none: it has no transcoder to make them with.
  if (data.background === null || b?.waiting === "transcoder") {
    return {
      id,
      tone: "problem",
      icon: "alert",
      state: tr("tasks.state.noTranscoder"),
      line: data.background === null ? tr("tasks.previews.noFfmpeg") : tr("tasks.previews.transcoderDown"),
      progress: without,
      last: ranLastNight,
      actions: ["transcoder"],
    };
  }
  if (!b) return null;
  if (b.state === "off") {
    return {
      id,
      tone: "idle",
      icon: "minus",
      state: tr("tasks.previews.off"),
      line: tr("tasks.previews.offLine"),
      last,
      actions: [],
    };
  }
  if (b.files === 0 || (fresh && !run && b.done === 0)) {
    return {
      id,
      tone: "idle",
      icon: "minus",
      state: tr("tasks.state.nothingYet"),
      last: tr("tasks.hasntRun"),
      actions: [],
    };
  }
  const titles = andList(b.making.map((m) => m.title ?? tr("tasks.previews.aVideo")));
  if (b.state === "paused" || summaries.some((k) => k.state === "paused")) {
    return {
      id,
      tone: "paused",
      icon: "pause",
      state: tr("tasks.state.paused"),
      line: b.paused ? pausedLine(b.paused) : pausedLine(null),
      progress: without,
      last: ranLastNight,
      fails,
      trying,
      actions: ["resume"],
    };
  }
  if (b.asked_now && b.to_go > 0) {
    return {
      id,
      tone: "busy",
      icon: "spinner",
      state: tr("tasks.previews.asked"),
      line: b.making.length
        ? pct === undefined
          ? tr("tasks.previews.askedOn", { titles })
          : tr("tasks.previews.askedOnAt", { titles, pct: percent(pct) })
        : tr("tasks.previews.askedLine"),
      progress: without,
      last: madeLastNight,
      fails,
      trying,
      actions: ["backToQuiet", "pause"],
    };
  }
  if (b.state === "making") {
    const opened = b.making.some((m) => m.why === "opened");
    const madeTonight = tonight(data.previewStats, hours, data.now);
    return {
      id,
      tone: "busy",
      icon: "spinner",
      state: tr("tasks.state.workingOn", { what: titles }),
      pct,
      line: opened
        ? tr("tasks.previews.opened")
        : hours
          ? madeTonight
            ? tr("tasks.previews.inQuietMade", {
                to: hourOf(hours.to),
                count: madeTonight,
                shown: count(madeTonight),
              })
            : tr("tasks.previews.inQuiet", { to: hourOf(hours.to) })
          : undefined,
      progress: withNights,
      last: opened ? last : madeLastNight,
      fails,
      trying,
      actions: ["pause"],
    };
  }
  if (b.state === "done" || b.to_go === 0) {
    return {
      id,
      tone: "done",
      icon: "check",
      // Those being tried again are still failures until they're made.
      state:
        failed + retrying.length
          ? tr("tasks.state.upToDateBut", {
              count: failed + retrying.length,
              shown: count(failed + retrying.length),
            })
          : tr("tasks.state.upToDate"),
      line: tr("tasks.previews.all", { count: b.files, shown: count(b.files) }),
      last,
      fails,
      trying,
      actions: [],
    };
  }
  if (b.waiting === "playback" || b.waiting === "busy") {
    return {
      id,
      tone: "waiting",
      icon: "clock",
      state: b.waiting === "playback" ? tr("tasks.state.givingWay") : tr("tasks.state.givingWayBusy"),
      line: b.waiting === "playback" ? tr("tasks.state.givingWayLine") : undefined,
      progress: withNights,
      last: ranLastNight,
      fails,
      trying,
      actions: ["pause"],
    };
  }
  if (b.waiting === "queued" || (hours?.now && b.waiting !== "quiet_hours")) {
    return {
      id,
      tone: "waiting",
      icon: "clock",
      state: tr("tasks.state.starting"),
      progress: withNights,
      last: ranLastNight,
      fails,
      trying,
      actions: ["pause"],
    };
  }
  return {
    id,
    tone: "waiting",
    icon: "clock",
    state: tr("tasks.previews.waits", { quiet }),
    quietLink: true,
    progress: withNights,
    last: ranLastNight,
    fails,
    trying,
    actions: [...(b.can_make_now ? (["makeNow"] as const) : []), "pause"],
  };
}

/**
 * What came of failures tried again, said politely once the last of them
 * ends: which were made, and how many failed again (the same way, or not).
 */
export function useRetriesSaid(background: Background | null | undefined) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const client = useQueryClient();
  const watched = useRef(new Map<string, string>());
  const retrying = background?.kinds.find((k) => k.kind === "previews")?.retrying;
  const ids = (retrying ?? []).map((r) => r.file).join(" ");
  useEffect(() => {
    if (!retrying) return;
    for (const r of retrying) watched.current.set(r.file, r.title ?? t("tasks.previews.aVideo"));
    if (retrying.length || !watched.current.size) return;
    const ended = [...watched.current];
    watched.current.clear();
    void client.fetchQuery({ ...previewFailuresQuery, staleTime: 0 }).then(
      (list) => {
        const outcome = (file: string) => list.items.find((f) => f.file === file)?.retry;
        const made = ended.filter(([file]) => outcome(file)?.state === "made").map(([, what]) => what);
        const again = ended.filter(([file]) => outcome(file)?.state === "failed");
        const same = again.every(([file]) => outcome(file)?.same_way);
        if (!made.length && !again.length) return;
        if (made.length + again.length === 1) {
          say(
            made.length
              ? t("tasks.fails.madeSaid", { what: made[0]! })
              : t(same ? "tasks.fails.againSaid" : "tasks.fails.againOtherSaid", { what: again[0]![1] }),
          );
        } else if (made.length) {
          const n = again.length;
          say(
            [
              t("tasks.fails.workedSaid", { what: andList(made) }),
              n ? t(same ? "tasks.fails.othersAgain" : "tasks.fails.othersFailed", { count: n, shown: count(n) }) : "",
            ]
              .filter(Boolean)
              .join(" "),
          );
        } else say(t(same ? "tasks.fails.allAgain" : "tasks.fails.allFailed"));
      },
      () => {
        // Not asked: what came of them shows in Past runs all the same.
      },
    );
    // The list's files say when it changed; the rest is read through it.
  }, [ids, retrying === undefined]);
}

/** A card: in full, or small; on phones a small one folds to a line its name opens. */
export function TaskCard(props: {
  card: CardModel;
  small: boolean;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { card, small } = props;
  const { t } = useTranslation("activity");
  const [open, setOpen] = useState(false);
  const name = workName(card.id);
  const headId = `wk-${card.id}`;
  const moreId = `wk-${card.id}-more`;
  const body = <CardBody card={card} name={name} onHistory={props.onHistory} />;
  if (!small) {
    return (
      <article className={`wk is-${card.tone}`} aria-labelledby={headId}>
        <h3 id={headId} tabIndex={-1}>
          {name}
        </h3>
        {body}
      </article>
    );
  }
  return (
    <article className={cx(`wk is-${card.tone} is-compact`, open && "is-open")} aria-labelledby={headId}>
      <h3 id={headId} tabIndex={-1}>
        <span className="wk-name">{name}</span>
        <button
          type="button"
          className="wk-unfold"
          aria-expanded={open}
          aria-controls={moreId}
          onClick={() => setOpen(!open)}
        >
          <span className="sr-only">{t("tasks.unfold")} </span>
          {name}
          <Icon name="down" className="chev" />
        </button>
      </h3>
      <div className="wk-more" id={moreId}>
        {body}
      </div>
    </article>
  );
}

/**
 * Moves focus to the button that took the pressed one's place. The card can move between the
 * grids as its state changes, so it's found again in the page; when the button isn't there,
 * focus goes to the card's name rather than getting lost.
 */
function focusAfter(id: WorkId, action: Action) {
  setTimeout(() => {
    const card = document.getElementById(`wk-${id}`)?.closest("article");
    // The button, if it shows; else a folded card's unfold button, if it shows; else the name.
    for (const selector of [`[data-action="${action}"]`, ".wk-unfold", "h3"]) {
      const target = card?.querySelector<HTMLElement>(selector);
      target?.focus();
      if (target && document.activeElement === target) return;
    }
  }, 0);
}

/** Asks the cards' sources again after a change. */
function useChanged() {
  const client = useQueryClient();
  return () => {
    void client.invalidateQueries({ queryKey: ["activity"] });
    void client.invalidateQueries({ queryKey: ["settings", "background"] });
  };
}

function CardBody({
  card,
  name,
  onHistory,
}: {
  card: CardModel;
  name: string;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  return (
    <>
      <div className={`wk-state is-${card.tone}`}>
        {card.icon === "spinner" ? <Spinner className="wk-icon" /> : <Icon name={card.icon} className="wk-icon" />}
        <p>
          <strong>
            {card.state}
            {card.pct !== undefined && <span className="wk-pct"> · {percent(card.pct)}</span>}
          </strong>
          {card.line && <span>{card.line}</span>}
          {card.quietLink && (
            <span>
              <Link to="/settings/server#quiet-hours">{t("tasks.changeQuiet")}</Link>
            </span>
          )}
        </p>
      </div>
      {card.progress && (
        <div className="wk-progress">
          <progress
            className="scan-bar"
            max={Math.max(1, card.progress.total)}
            value={card.progress.done}
            aria-label={t("tasks.progress.label", {
              done: count(card.progress.done),
              total: count(card.progress.total),
            })}
          />
          <p className="wk-count">
            <span>
              <b>{count(card.progress.done)}</b> {t("tasks.progress.of", { total: count(card.progress.total) })}
            </span>
            {card.progress.left && <span>{card.progress.left}</span>}
          </p>
        </div>
      )}
      {card.last && <p className="wk-last">{card.last}</p>}
      {card.trying ? (
        <Trying card={card} name={name} onHistory={onHistory} />
      ) : (
        card.fails && <Fails card={card} name={name} onHistory={onHistory} />
      )}
      <Actions card={card} name={name} onHistory={onHistory} />
    </>
  );
}

/** Failures being tried again: how many, which it's on and how far, and See which. */
function Trying({
  card,
  name,
  onHistory,
}: {
  card: CardModel;
  name: string;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const trying = card.trying!;
  return (
    <div className="wk-fail is-trying">
      <Spinner className="wk-icon" />
      <p>
        {trying.count === 1
          ? t("tasks.fails.tryingIt")
          : t("tasks.fails.tryingSome", { count: trying.count, shown: count(trying.count) })}
        <span>
          {trying.progress !== null
            ? t("tasks.fails.tryingAt", { what: trying.on, pct: percent(trying.progress) })
            : trying.making
              ? t("tasks.fails.tryingMaking", { what: trying.on })
              : t("tasks.fails.tryingNext", { what: trying.on })}
        </span>
      </p>
      <Button
        kind="quiet"
        className="act-small"
        aria-label={t("tasks.fails.whichLabel", { kind: name })}
        onClick={() => onHistory(card.id, true)}
      >
        {t("tasks.fails.which")}
      </Button>
    </div>
  );
}

/** The failures' box: how many, Try them again, See which. */
function Fails({
  card,
  name,
  onHistory,
}: {
  card: CardModel;
  name: string;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useChanged();
  const client = useQueryClient();
  const fails = card.fails!;
  const retry = useMutation({
    mutationFn: async () => {
      if (card.id === "previews") {
        const list = await client.fetchQuery({ ...previewFailuresQuery, staleTime: 0 });
        // Those failed, not those being tried or made when tried again.
        const failed = list.items.filter((f) => !f.retry || f.retry.state === "failed");
        return settle(
          failed.map((f) =>
            call(
              api.POST("/api/v1/libraries/background/{kind}/failed/{file}/retry", {
                params: { path: { kind: "previews", file: f.file } },
              }),
            ),
          ),
        );
      }
      const jobs = await client.fetchQuery(jobsQuery);
      const mine = jobs.retrying.filter((j) => jobsOf(card.id).includes(j.kind));
      return settle(mine.map((j) => call(api.POST("/api/v1/jobs/{id}/run-now", { params: { path: { id: j.id } } }))));
    },
    // Some may have gone through when one didn't.
    onError: () => changed(),
    onSuccess: (n) => {
      say(t("tasks.fails.tryingSaid", { count: n, shown: count(n) }));
      changed();
    },
  });
  return (
    <div className="wk-fail">
      <Icon name="alert" className="wk-icon" />
      <p>{fails.words}</p>
      {fails.retry && (
        <Button
          kind="quiet"
          className="act-small"
          busy={retry.isPending && t("tasks.fails.trying")}
          aria-label={t("tasks.fails.retryLabel", { kind: name })}
          onClick={() => retry.mutate()}
        >
          {fails.count === 1 ? t("tasks.fails.retryOne") : t("tasks.fails.retry")}
        </Button>
      )}
      <Button
        kind="quiet"
        className="act-small"
        aria-label={t("tasks.fails.whichLabel", { kind: name })}
        onClick={() => onHistory(card.id, true)}
      >
        {t("tasks.fails.which")}
      </Button>
      {retry.error && <Problem error={retry.error} className="wk-wide" />}
    </div>
  );
}

function Actions({
  card,
  name,
  onHistory,
}: {
  card: CardModel;
  name: string;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useChanged();
  const client = useQueryClient();
  const jobs = jobsOf(card.id);
  const pause = useMutation({
    mutationFn: async (paused: boolean) => {
      await settle(
        jobs.map((kind) =>
          call(
            paused
              ? api.POST("/api/v1/jobs/kinds/{kind}/resume", { params: { path: { kind } } })
              : api.POST("/api/v1/jobs/kinds/{kind}/pause", { params: { path: { kind } } }),
          ),
        ),
      );
      // The button that takes this one's place comes with the new state, which seek previews keep apart too.
      await Promise.all([
        client.refetchQueries({ queryKey: kindsQuery.queryKey, exact: true }),
        card.id === "previews" && client.refetchQueries({ queryKey: backgroundQuery.queryKey, exact: true }),
      ]);
    },
    onError: (_, paused) => {
      focusAfter(card.id, paused ? "resume" : "pause");
      changed();
    },
    onSuccess: (_, paused) => {
      say(paused ? t("tasks.resumedSaid", { kind: name }) : t("tasks.pausedSaid", { kind: name }));
      focusAfter(card.id, paused ? "pause" : "resume");
      changed();
    },
  });
  const now = useMutation({
    mutationFn: (asked: boolean) =>
      call(
        asked
          ? api.POST("/api/v1/libraries/background/{kind}/now", { params: { path: { kind: "previews" } } })
          : api.DELETE("/api/v1/libraries/background/{kind}/now", { params: { path: { kind: "previews" } } }),
      ),
    onError: () => changed(),
    onSuccess: async (_, asked) => {
      await client.refetchQueries({ queryKey: ["settings", "background"], exact: true });
      say(asked ? t("tasks.previews.askedSaid") : t("tasks.previews.quietSaid"));
      focusAfter(card.id, asked ? "backToQuiet" : "makeNow");
      changed();
    },
  });
  // Each stays busy until the card shows the work it asked for, so it isn't asked twice.
  const backup = useMutation({
    mutationFn: async () => {
      await call(api.POST("/api/v1/server/backups"));
      await client.refetchQueries({ queryKey: kindsQuery.queryKey, exact: true });
    },
    onError: () => changed(),
    onSuccess: () => {
      say(t("tasks.backupSaid"));
      changed();
    },
  });
  const guide = useMutation({
    mutationFn: async () => {
      await call(api.POST("/api/v1/live/guides/refresh"));
      await client.refetchQueries({ queryKey: kindsQuery.queryKey, exact: true });
    },
    onError: () => changed(),
    onSuccess: () => {
      say(t("tasks.guideSaid"));
      changed();
    },
  });
  const error = pause.error ?? now.error ?? backup.error ?? guide.error;
  return (
    <>
      {error && <Problem error={error} />}
      <div className="wk-act">
        {card.actions.map((action) => {
          switch (action) {
            case "makeNow":
              return (
                <Button
                  key={action}
                  data-action={action}
                  kind="secondary"
                  className="act-small"
                  busy={now.isPending && t("tasks.asking")}
                  onClick={() => now.mutate(true)}
                >
                  {t("tasks.previews.makeNow")}
                </Button>
              );
            case "backToQuiet":
              return (
                <Button
                  key={action}
                  data-action={action}
                  kind="quiet"
                  className="act-small"
                  busy={now.isPending && t("tasks.asking")}
                  onClick={() => now.mutate(false)}
                >
                  {t("tasks.previews.backToQuiet")}
                </Button>
              );
            case "pause":
            case "resume":
              return (
                <Button
                  key={action}
                  data-action={action}
                  kind={action === "resume" ? "secondary" : "quiet"}
                  className="act-small"
                  icon={action === "resume" ? "play" : "pause"}
                  aria-label={t(action === "resume" ? "tasks.resumeLabel" : "tasks.pauseLabel", { kind: name })}
                  busy={pause.isPending && t("tasks.asking")}
                  onClick={() => pause.mutate(action === "resume")}
                >
                  {action === "resume" ? t("tasks.resume") : t("tasks.pause")}
                </Button>
              );
            case "backupNow":
              return (
                <Button
                  key={action}
                  kind="quiet"
                  className="act-small"
                  busy={backup.isPending && t("tasks.asking")}
                  onClick={() => backup.mutate()}
                >
                  {t("tasks.backupNow")}
                </Button>
              );
            case "updateNow":
              return (
                <Button
                  key={action}
                  kind="quiet"
                  className="act-small"
                  busy={guide.isPending && t("tasks.asking")}
                  onClick={() => guide.mutate()}
                >
                  {t("tasks.updateNow")}
                </Button>
              );
            case "transcoder":
              return (
                <Link key={action} to="/settings/playback" className={buttonClass("secondary", "act-small")}>
                  {t("tasks.transcoderSettings")}
                </Link>
              );
            case "open":
              return (
                <Link key={action} to="/settings/moving-in" className={buttonClass("secondary", "act-small")}>
                  {t("tasks.open")}
                </Link>
              );
          }
          return null;
        })}
        {card.id !== "moving" && (
          <Button
            kind="quiet"
            className="act-small wk-history"
            aria-label={
              card.id === "previews" && card.tone !== "idle" ? undefined : t("tasks.historyLabel", { kind: name })
            }
            onClick={() => onHistory(card.id)}
          >
            {card.id === "previews" && card.tone !== "idle" ? t("tasks.nightsLink") : t("tasks.historyButton")}
          </Button>
        )}
      </div>
    </>
  );
}
