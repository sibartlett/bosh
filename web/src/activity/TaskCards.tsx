// Activity → Tasks' list (DESIGN.md#a-row-per-kind-of-work): a row per
// kind of work, each its state in plain words with its icon, a backlog's
// progress as a thin bar, what happened last, its failures and its
// actions. Rows are grouped by state: working, needing attention, waiting
// for a time, up to date, then paused.
import {
  useMutation,
  useMutationState,
  useQueryClient,
  type MutationKey,
  type UseMutationOptions,
} from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { andList, count, nameList, percent, when } from "../format";
import { t as i18nT } from "../i18n";
import type { MoveState } from "../movingIn/data";
import { stepName } from "../movingIn/words";
import { across, bindDirection, forward } from "../navigation/direction";
import { usable } from "../navigation/rows";
import { retryPreviews, useTriedAlone } from "../retryPreviews";
import type { components } from "../schema";
import { useSay } from "../settings/common";
import { buttonClass, Button, Icon, NamesIn, Problem, Spinner, type IconName } from "../ui";
import { focusable } from "../ui/focusable";
import { jobsQuery, subjectWords, type Jobs } from "./data";
import { backgroundQuery, hourOf } from "./background";
import {
  comingTime,
  counted,
  endedFailed,
  failedWhole,
  failsWords,
  jobsOf,
  kindsQuery,
  nextWords,
  nightState,
  notTriedReason,
  notTriedWords,
  retriedWords,
  previewFailuresQuery,
  quietShort,
  ranAt,
  runWords,
  settle,
  upToDateBut,
  wholeFailure,
  workName,
  WORK,
  type KindStats,
  type KindSummary,
  type Run,
  type NotTriedReason,
  type Retried,
  type WorkId,
} from "./work";

type Background = components["schemas"]["BackgroundAnswer"];
type Previews = components["schemas"]["BackgroundKind"];

export type Tone = "busy" | "waiting" | "paused" | "problem" | "done" | "idle";

type Action =
  | "makeNow"
  | "backToQuiet"
  | "changeQuiet"
  | "pause"
  | "resume"
  | "backupNow"
  | "updateNow"
  | "transcoder"
  | "open"
  | "history";

/** The list's groups, in the order they show. */
export const GROUPS = ["working", "attention", "scheduled", "done", "paused"] as const;
export type Group = (typeof GROUPS)[number];

/** What a row says and offers. */
export interface CardModel {
  id: WorkId;
  tone: Tone;
  icon: IconName | "spinner";
  state: string;
  /** What the state leaves out, as its tooltip: a scan's folder. */
  title?: string;
  /** What the state names: a library or a connection. */
  names?: string[];
  /** Waits for a time: quiet hours, or a failed run's next try. */
  timed?: boolean;
  /** Turned off everywhere. */
  off?: boolean;
  /** How far the one video it's on has got, after the state: "· 38 %". */
  pct?: number;
  line?: string;
  /** A thin bar: with its count under it ("941 of 7,162 videos"), or, for steps, with none. */
  progress?:
    | { done: number; total: number; unit: "videos"; left?: string }
    | { done: number; total: number; unit: "steps"; label: string };
  last?: string;
  /** What failed: items of a run, runs waiting to try again, or the last run itself. */
  fails?: { of: "items" | "runs" | "run"; count: number; words: string; names?: string[]; retry: boolean };
  /** Failures being tried again, in place of the failures' box until they end: how many, and which it's on. */
  trying?: { count: number; on: string; making: boolean; progress: number | null };
  actions: Action[];
}

/** What the rows are made from. */
export interface CardData {
  kinds: KindSummary[];
  jobs: Jobs | undefined;
  /** Seek previews as Settings counts them; null where the server makes none (no transcoder). */
  background: Background | null | undefined;
  previewStats: KindStats | undefined;
  now: Date;
  /** The server's time zone, whose clock the page's times are on. */
  zone?: string;
  /** The move from Plex, while one runs. */
  move?: MoveState;
}

/** The kinds of the server's that have a row, each as it is now. */
export function cardModels(data: CardData): CardModel[] {
  const known = new Set(data.kinds.map((k) => k.kind));
  const fresh = data.kinds.every((k) => !k.last_run && !k.last_checked);
  return WORK.filter((w) => w.card && w.jobs.some((j) => known.has(j)))
    .map((w) => (w.id === "previews" ? previewsCard(data, fresh) : kindCard(w.id, data, fresh)))
    .filter((card): card is CardModel => card !== null);
}

/**
 * A row's group: what's working; what needs attention (it can't run, or has failures to look
 * at); what waits for a time (quiet hours, or a failed run's next try); what's up to date;
 * what's paused or turned off.
 */
export function groupOf(card: CardModel): Group {
  if (card.tone === "busy") return "working";
  // Turned off is set aside by hand, as a pause is.
  if (card.tone === "paused" || card.off) return "paused";
  // Failures to look at, or being tried again; a run that tries again by itself waits for its time.
  if (card.tone === "problem" || card.trying || (card.fails && card.fails.of !== "runs")) return "attention";
  if (card.tone === "waiting") return card.timed ? "scheduled" : "working";
  // Up to date and next at a time: a kind that runs on a schedule waits for it.
  return card.icon === "clock" ? "scheduled" : "done";
}

/** What a job is on, in short: its library, or else its folder; and the folder, when the library is said, for its tooltip. */
function onWords(subject: Jobs["running"][number]["subject"]): { what: string; title?: string } {
  if (subject?.library) return { what: subject.library, title: subject.path ?? undefined };
  return { what: subjectWords(subject) };
}

/** Of `runs`, the names people gave what they were of, as `NamesIn` sets them apart. */
const namesOf = (runs: { subject?: Run["subject"] }[]) =>
  runs.flatMap(({ subject }) => subject?.library ?? subject?.connection ?? []);

/** Where the move from Plex is: its step, "step 5 of 13", and a bar; or what it waits for. */
function movingState(move: MoveState | undefined): Pick<CardModel, "state" | "progress"> | null {
  if (move?.state === "waiting_for_plex") return { state: tr("tasks.state.movingPlex") };
  if (move?.state === "needs_sign_in") return { state: tr("tasks.state.movingSignIn") };
  const run = move?.state === "running" ? move.run : null;
  if (!run || !run.steps.length) return null;
  const all = run.steps.length;
  const at = run.steps.indexOf(run.step) + 1;
  // A step it doesn't list: said by name, with no place among the rest.
  if (!at) return { state: stepName(run.step) };
  return {
    state: tr("tasks.state.movingStep", { step: stepName(run.step), at, all }),
    progress: { done: at - 0.5, total: all, unit: "steps", label: tr("tasks.state.movingBar", { at, all }) },
  };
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

/**
 * Of kinds that read each of their sources with runs of its own, the last run of each source that couldn't be read, but
 * for `retrying` jobs' own.
 */
const unreadRuns = (summaries: KindSummary[], retrying: Jobs["retrying"] = []): Run[] =>
  summaries.flatMap((k) => k.failing ?? []).filter((r) => !retrying.some((j) => j.id === r.job));

/** The same, a connection with both a guide and a lineup being one source: the later of the two says why. */
function failingSources(summaries: KindSummary[], retrying?: Jobs["retrying"]): Run[] {
  // The first of two in the same second stays first, as it's the last run.
  const latest = unreadRuns(summaries, retrying).sort((a, b) => b.ended.localeCompare(a.ended));
  return latest.filter((r, i) => !r.connection || latest.findIndex((l) => l.connection === r.connection) === i);
}

/** How many `failed` come to: the folders in a source that can't be read now, or the run's one thing. */
const failedCount = (failed: Run[]) => failed.reduce((n, run) => n + (run.failed_now ?? 1), 0);

/**
 * What the failures' box says of `failed`: which one it was of, and why, or how many. More than one of the kinds that do
 * one thing at a time are named too.
 */
function failedWords(id: WorkId, failed: Run[]): string {
  const names = failed.map(({ subject }) => onWords(subject).what);
  const many = failsWords(id, failedCount(failed));
  if (failed.length > 1) {
    const named = !counted(id) && names.every(Boolean);
    return named ? tr("tasks.fails.manyNamed", { many, names: nameList(names) }) : many;
  }
  const what = failed[0]!.failed_now ? many : (wholeFailure(failed[0]!) ?? tr("tasks.fails.noReason"));
  return names[0] ? tr("tasks.fails.named", { name: names[0], what }) : what;
}

/**
 * What came of the last run, `whySaid` when the failures' box says what failed and why; nothing for a kind that checked
 * and found nothing to do: that isn't "Hasn't run yet". One that updated a guide says how many `others` failed.
 */
function lastWords(
  run: Run | null,
  summaries: KindSummary[],
  { now, zone }: CardData,
  whySaid = false,
  others = 0,
): string | undefined {
  if (run) {
    const why = endedFailed(run) ? run.error : undefined;
    const what = whySaid ? tr("tasks.did.failed") : (why ?? runWords(run, others));
    return tr("tasks.lastRan", { when: ranAt(new Date(run.ended), now, zone), what });
  }
  return summaries.some((k) => k.last_checked) ? undefined : tr("tasks.hasntRun");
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
  const state = (s: KindSummary["state"]) => summaries.some((k) => k.state === s);
  const scheduled = !counted(id);
  const next = soonest(summaries);
  const extra: Action[] = id === "backups" ? ["backupNow"] : id === "guide" ? ["updateNow"] : [];
  if (id === "moving") {
    if (!state("running") && !state("waiting") && !state("retrying") && !state("paused")) return null;
    if (state("paused"))
      return { id, tone: "paused", icon: "pause", state: tr("tasks.state.paused"), actions: ["open"] };
    // Signing in again is the owner's to do; Plex not answering, Bosh asks again by itself.
    const signIn = data.move?.state === "needs_sign_in";
    const waiting = signIn || data.move?.state === "waiting_for_plex" || !state("running");
    return {
      id,
      tone: signIn ? "problem" : waiting ? "waiting" : "busy",
      icon: signIn ? "alert" : waiting ? "clock" : "spinner",
      state: tr("tasks.state.moving"),
      ...movingState(data.move),
      actions: ["open"],
    };
  }
  // A kind the server runs but has nothing to show for: no guide yet, say.
  if (id === "guide" && !run && !next && state("idle") && summaries.every((k) => k.state === "idle")) return null;
  const retrying = data.jobs?.retrying.filter((j) => jobKinds.includes(j.kind)) ?? [];
  // A kind that reads sources is judged by them alone: its last run may be of one read since, or removed.
  const readsSources = summaries.some((k) => k.kind === run?.kind && k.failing);
  const sources = failingSources(summaries);
  // What failed as a whole and still says how the work stands: the last run, or each source that couldn't be read.
  const failed = run && !readsSources && failedWhole(run) ? [run, ...sources] : sources;
  const others = counted(id) ? 0 : failed.filter((r) => r.id !== run?.id).length;
  // Sources that couldn't be read, and don't wait to try again: the box says them first.
  const unread = failingSources(summaries, retrying);
  // The last run failed as a whole, and its box says why. One of folders it could read but for some says that itself.
  const inBox = retrying.length ? unread : failed;
  const boxed = inBox.some((r) => r.id === run?.id && !r.failed_now);
  const waiting = tr("tasks.fails.runs", { count: retrying.length, shown: count(retrying.length) });
  const fails =
    retrying.length > 0
      ? {
          of: "runs" as const,
          count: retrying.length + unread.length,
          words: unread.length
            ? tr("tasks.did.because", { what: failedWords(id, unread).replace(/\.$/, ""), why: waiting })
            : waiting,
          names: namesOf(unread),
          retry: true,
        }
      : failed.length > 0
        ? {
            // Folders of a kind that's otherwise up to date, or the last run itself.
            of: counted(id) && !boxed ? ("items" as const) : ("run" as const),
            count: failedCount(failed),
            // The row already says the run failed; the box says why, or how many did.
            words: failedWords(id, failed),
            names: namesOf(failed),
            retry: false,
          }
        : run && run.failed > 0 && !readsSources
          ? {
              of: "items" as const,
              count: run.failed,
              words: failsWords(id, run.failed),
              retry: false,
            }
          : undefined;
  // Several folders are only counted, so the last run says why its own failed.
  const whySaid = boxed && !(counted(id) && inBox.length > 1);
  const last = lastWords(run, summaries, data, whySaid, others);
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
    const { what, title } = onWords(running?.subject);
    return {
      id,
      tone: "busy",
      icon: "spinner",
      state: what ? tr("tasks.state.workingOn", { what }) : tr("tasks.state.working"),
      names: running && namesOf([running]),
      title,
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
      tone: unread.length ? "problem" : "waiting",
      icon: unread.length ? "alert" : "refresh",
      timed: true,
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
    const failedRun = fails && fails.of !== "items";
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
  // Items that failed leave the kind up to date; a run that failed doesn't.
  const upToDate = !fails || fails.of === "items";
  return {
    id,
    tone: upToDate ? "done" : "problem",
    icon: upToDate ? "check" : "alert",
    state: !fails
      ? tr("tasks.state.upToDate")
      : fails.of === "items" && counted(id)
        ? upToDateBut(id, fails.count)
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
  const id = "previews";
  const summaries = summariesOf(id, data);
  const run = lastRun(summaries);
  const b: Previews | undefined = data.background?.kinds.find((k) => k.kind === "previews");
  const hours = data.background?.quiet_hours;
  const quiet = hours ? quietShort(hours.from, hours.to) : "";
  const last = lastWords(run, summaries, data);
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
        of: "items" as const,
        count: failed,
        words: failsWords(id, failed),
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
      off: true,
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
      state: failed + retrying.length ? upToDateBut(id, failed + retrying.length) : tr("tasks.state.upToDate"),
      // Not with some that couldn't be made: the state says how many.
      line: b.done >= b.files ? tr("tasks.previews.all", { count: b.files, shown: count(b.files) }) : undefined,
      // Made longer ago than runs are kept, say.
      last: run ? last : undefined,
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
    timed: true,
    progress: withNights,
    last: ranLastNight,
    fails,
    trying,
    actions: [...(b.can_make_now ? (["makeNow"] as const) : []), "changeQuiet", "pause"],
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

/**
 * A row: the kind with its state's icon | what it's doing now, with a thin bar when there's a
 * count | its last run | its actions, or under the rest with more than two. Its failures sit
 * under it, across the last three.
 */
export function TaskRow(props: {
  card: CardModel;
  /** The visit to the page the row is on: what was pressed on an earlier one is over. */
  visit: number;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { card, visit, onHistory } = props;
  const { t } = useTranslation("activity");
  const name = workName(card.id);
  const nameId = `wl-${card.id}`;
  const progress = card.progress;
  // With a remote, the name can have focus: the button that had it went. The row's others are along from it.
  const nameRef = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const el = nameRef.current;
    if (!el) return;
    return bindDirection(el, ({ key }) =>
      across(key) && forward(el, key)
        ? [...(el.closest("li")?.querySelectorAll<HTMLElement>(focusable) ?? [])].find(usable)
        : undefined,
    );
  }, []);
  // The failures it was about are being tried again, or gone.
  useForgotten(visit, card.id, "retry", "error", !!card.trying || !card.fails);
  // Which couldn't be tried is still so of those left.
  useForgotten(visit, card.id, "retry", "success", !card.trying && !card.fails);
  return (
    <li className={`wl-row is-${card.tone}`} aria-labelledby={nameId}>
      <p className="wl-who">
        {card.icon === "spinner" ? <Spinner className="wl-icon" /> : <Icon name={card.icon} className="wl-icon" />}
        <span id={nameId} ref={nameRef} tabIndex={-1}>
          {name}
        </span>
      </p>
      <div className="wl-now">
        <p className="wl-state" title={card.title}>
          <NamesIn text={card.state} names={card.names ?? []} />
          {card.pct !== undefined && <span className="wl-pct"> · {percent(card.pct)}</span>}
        </p>
        {card.line && <p className="wl-line">{card.line}</p>}
        {progress && (
          <progress
            className="scan-bar"
            max={Math.max(1, progress.total)}
            value={progress.done}
            aria-label={
              progress.unit === "steps"
                ? progress.label
                : t("tasks.progress.label", { done: count(progress.done), total: count(progress.total) })
            }
          />
        )}
        {progress?.unit === "videos" && (
          <p className="wl-count">
            <span>
              <b>{count(progress.done)}</b> {t("tasks.progress.of", { total: count(progress.total) })}
            </span>
            {progress.left && <span>{progress.left}</span>}
          </p>
        )}
      </div>
      <p className="wl-last">{card.last}</p>
      <Actions card={card} name={name} visit={visit} onHistory={onHistory} />
      {card.trying ? (
        <Trying card={card} name={name} visit={visit} onHistory={onHistory} />
      ) : (
        card.fails && <Fails card={card} name={name} visit={visit} onHistory={onHistory} />
      )}
    </li>
  );
}

/**
 * Moves focus to the button that took the pressed one's place. The row can move between the
 * groups as its state changes, so it's found again in the page; when the button isn't there,
 * focus goes to the row's name rather than getting lost.
 */
function focusAfter(id: WorkId, action: Action | "which") {
  setTimeout(() => {
    const name = document.getElementById(`wl-${id}`);
    // The button, if it shows and takes focus (a busy one doesn't); else the name.
    name?.closest("li")?.querySelector<HTMLElement>(`[data-action="${action}"]`)?.focus();
    if (!name?.closest("li")?.contains(document.activeElement)) name?.focus();
  }, 0);
}

/**
 * What a row's button asked for, how it's going kept beside the row rather than in it: a row that
 * moves to another group is a new one, and stays busy, or says what went wrong, all the same.
 */
function useAsked<T, V = void>(visit: number, id: WorkId, what: string, options: UseMutationOptions<T, Error, V>) {
  const mutationKey = ["tasks", visit, id, what];
  const { mutate } = useMutation({ ...options, mutationKey });
  const last = useLast(mutationKey);
  return { mutate, isPending: last?.status === "pending", error: last?.error ?? null };
}

/** How the last thing asked with a key is going, or what came of it. */
function useLast(mutationKey: MutationKey) {
  return useMutationState({ filters: { mutationKey, exact: true }, select: (m) => m.state }).at(-1);
}

/** What Try them again came to: how many are being tried, and which aren't. */
type TriedAgain = { retried: number; not: { file: string; reason: NotTriedReason }[] };

/** How many weren't tried, by why. */
function byReason(not: TriedAgain["not"]): Retried["not_tried"] {
  const files = new Map<NotTriedReason, number>();
  for (const { reason } of not) files.set(reason, (files.get(reason) ?? 0) + 1);
  return [...files].map(([reason, files]) => ({ reason, files }));
}

/** Which failures Try them again couldn't try, and why, under them while any stay or are being tried. */
function NotTried({ visit, id }: { visit: number; id: WorkId }) {
  const last = useLast(["tasks", visit, id, "retry"]);
  const alone = useTriedAlone();
  if (last?.status !== "success") return null;
  const not = (last.data as TriedAgain).not.filter(
    ({ file }) => !alone.some((tried) => tried.file === file && tried.at > last.submittedAt),
  );
  const words = notTriedWords(byReason(not));
  return words && <p className="wl-wide wl-why">{words}</p>;
}

/** Lets go of what came of a row's button, once what it was about has passed. */
function useForgotten(visit: number, id: WorkId, what: string, status: "error" | "success", passed: boolean) {
  const cache = useQueryClient().getMutationCache();
  const filters = { mutationKey: ["tasks", visit, id, what], exact: true, status };
  const ended = useMutationState({ filters, select: (m) => m.mutationId }).length;
  useEffect(() => {
    if (passed && ended > 0) for (const m of cache.findAll(filters)) cache.remove(m);
  });
}

/** Asks the rows' sources again after a change. */
function useChanged() {
  const client = useQueryClient();
  return () => {
    void client.invalidateQueries({ queryKey: ["activity"] });
    void client.invalidateQueries({ queryKey: ["settings", "background"] });
  };
}

/** Failures being tried again: how many, which it's on and how far, and See which. */
function Trying({
  card,
  name,
  visit,
  onHistory,
}: {
  card: CardModel;
  name: string;
  visit: number;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const trying = card.trying!;
  return (
    <div className="wl-fail is-trying">
      <Spinner className="wl-icon" />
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
        data-action="which"
        aria-label={t("tasks.fails.whichLabel", { kind: name })}
        onClick={() => onHistory(card.id, true)}
      >
        {t("tasks.fails.which")}
      </Button>
      <NotTried visit={visit} id={card.id} />
    </div>
  );
}

/** The failures' box: how many, Try them again, See which. */
function Fails({
  card,
  name,
  visit,
  onHistory,
}: {
  card: CardModel;
  name: string;
  visit: number;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useChanged();
  const fails = card.fails!;
  // The box becomes the one trying them, See which kept in both: focus goes there from the button, unless it was
  // moved on meanwhile.
  const moveOn = () => {
    const at = document.activeElement;
    // The row's name has it when the button went first.
    const name = document.getElementById(`wl-${card.id}`);
    const button = name?.closest("li")?.querySelector('[data-action="retryFails"]');
    if (at === document.body || at === button || at === name) focusAfter(card.id, "which");
  };
  // Whether any was accepted, when one wasn't.
  const some = useRef(false);
  const retry = useAsked(visit, card.id, "retry", {
    // Kept while it's shown, however long the others take.
    gcTime: Infinity,
    mutationFn: async (): Promise<TriedAgain> => {
      some.current = false;
      // Each answers why it wasn't tried, or nothing when it is.
      type Ask = { file: string; ask: () => Promise<NotTriedReason | null> };
      const read = async (): Promise<Ask[]> => {
        if (card.id === "previews") {
          const list = await previewFailuresQuery.queryFn();
          // Those failed, not those being tried or made when tried again.
          const failed = list.items.filter((f) => !f.retry || f.retry.state === "failed");
          return failed.map(({ file }) => ({
            file,
            ask: () =>
              retryPreviews(file).then(
                () => null,
                (error) => notTriedReason(error) ?? Promise.reject(error),
              ),
          }));
        }
        const [jobs, kinds] = await Promise.all([jobsQuery.queryFn(), kindsQuery.queryFn()]);
        const mine = jobs.retrying.filter((j) => jobsOf(card.id).includes(j.kind));
        // What the box names first: the sources that couldn't be read, and don't wait to try again.
        const unread = unreadRuns(
          kinds.items.filter((k) => jobsOf(card.id).includes(k.kind)),
          mine,
        );
        return [
          ...mine.map(({ id }) => ({
            file: id,
            ask: () => call(api.POST("/api/v1/jobs/{id}/run-now", { params: { path: { id } } })).then(() => null),
          })),
          ...unread.map(({ id, connection }) => ({
            // A connection's guide and lineup are one failure in the box, so they're counted as one here.
            file: connection ?? id,
            ask: () =>
              call(api.POST("/api/v1/jobs/runs/{id}/retry", { params: { path: { id } } })).then(
                ({ not_tried }) => not_tried[0]?.reason ?? null,
              ),
          })),
        ];
      };
      const asked = async ({ file, ask }: Ask) => {
        const reason = await ask();
        if (!reason) some.current = true;
        return { file, reason };
      };
      // No answer: a job that ended, or went, meanwhile.
      const answers = await inTurn([read, (asks) => settle(asks.map(asked))]);
      const said = answers.map((answer, i) => answer ?? { file: `gone ${i}`, reason: "settled" as const });
      const tried = new Set(said.filter(({ reason }) => !reason).map(({ file }) => file));
      // By file: a connection's two are one, tried if either is.
      const not = new Map(
        said.flatMap(({ file, reason }) => (reason && !tried.has(file) ? [[file, { file, reason }] as const] : [])),
      );
      return { retried: tried.size, not: [...not.values()] };
    },
    onError: () => {
      // Some may have gone through when one didn't: as when all did. With none, the button stays, focus on it.
      if (some.current) moveOn();
      changed();
    },
    onSuccess: ({ retried, not }) => {
      const trying = t("tasks.fails.tryingSaid", { count: retried, shown: count(retried) });
      say(retriedWords({ retried, not_tried: byReason(not) }, trying));
      // With none tried the button stays, focus on it.
      if (retried) moveOn();
      changed();
    },
  });
  return (
    <div className="wl-fail">
      <Icon name="alert" className="wl-icon" />
      <p>
        <NamesIn text={fails.words} names={fails.names ?? []} />
      </p>
      {fails.retry && (
        <Button
          kind="quiet"
          className="act-small"
          data-action="retryFails"
          busy={retry.isPending && t("tasks.fails.trying")}
          aria-label={
            retry.isPending
              ? t("tasks.actLabel", { kind: name, action: t("tasks.fails.trying") })
              : t("tasks.fails.retryLabel", { kind: name })
          }
          onClick={() => retry.mutate()}
        >
          {fails.count === 1 ? t("tasks.fails.retryOne") : t("tasks.fails.retry")}
        </Button>
      )}
      <Button
        kind="quiet"
        className="act-small"
        data-action="which"
        aria-label={t("tasks.fails.whichLabel", { kind: name })}
        onClick={() => onHistory(card.id, true)}
      >
        {t("tasks.fails.which")}
      </Button>
      {retry.error && <Problem error={retry.error} className="wl-wide" />}
      <NotTried visit={visit} id={card.id} />
    </div>
  );
}

function Actions({
  card,
  name,
  visit,
  onHistory,
}: {
  card: CardModel;
  name: string;
  visit: number;
  onHistory: (id: WorkId, failed?: boolean) => void;
}) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useChanged();
  const client = useQueryClient();
  const jobs = jobsOf(card.id);
  const pause = useAsked(visit, card.id, "pause", {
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
  const now = useAsked(visit, card.id, "now", {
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
  const backup = useAsked(visit, card.id, "backup", {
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
  const guide = useAsked(visit, card.id, "guide", {
    mutationFn: async () => {
      // The lineups it reads with the guides, as the row had them when it was pressed.
      const kinds = client.getQueryData<{ items: KindSummary[] }>(kindsQuery.queryKey);
      const lineups = kinds?.items.find((k) => k.kind === "live.refresh")?.failing?.length ?? 0;
      await call(api.POST("/api/v1/live/guides/refresh"));
      await client.refetchQueries({ queryKey: kindsQuery.queryKey, exact: true });
      return lineups;
    },
    onError: () => changed(),
    onSuccess: (lineups) => {
      say(lineups ? t("tasks.guideAndLineupsSaid", { count: lineups, shown: count(lineups) }) : t("tasks.guideSaid"));
      changed();
    },
  });
  const error = pause.error ?? now.error ?? backup.error ?? guide.error;
  // Every action is a quiet text button named with its kind: "Pause Scans", "Backups: back up now".
  const named = (words: string) => t("tasks.actLabel", { kind: name, action: words });
  const button = (action: Action, words: string, onClick: () => void, busy: boolean, label = named(words)) => (
    <Button
      key={action}
      data-action={action}
      kind="quiet"
      className="act-small"
      // Busy, its words are its kind's and "Asking…".
      aria-label={busy ? named(t("tasks.asking")) : label}
      busy={busy && t("tasks.asking")}
      onClick={onClick}
    >
      {words}
    </Button>
  );
  const link = (action: Action, to: string, words: string) => (
    <Link
      key={action}
      to={to}
      data-action={action}
      className={buttonClass("quiet", "act-small")}
      aria-label={named(words)}
    >
      {words}
    </Link>
  );
  const nights = card.id === "previews" && card.tone !== "idle";
  return (
    <>
      <div className="wl-acts">
        {card.actions.map((action) => {
          switch (action) {
            case "makeNow":
              return button(action, t("tasks.previews.makeNow"), () => now.mutate(true), now.isPending);
            case "backToQuiet":
              return button(action, t("tasks.previews.backToQuiet"), () => now.mutate(false), now.isPending);
            case "changeQuiet":
              return link(action, "/settings/server#quiet-hours", t("tasks.changeQuiet"));
            case "pause":
            case "resume":
              return button(
                action,
                action === "resume" ? t("tasks.resume") : t("tasks.pause"),
                () => pause.mutate(action === "resume"),
                pause.isPending,
                t(action === "resume" ? "tasks.resumeLabel" : "tasks.pauseLabel", { kind: name }),
              );
            case "backupNow":
              return button(action, t("tasks.backupNow"), () => backup.mutate(), backup.isPending);
            case "updateNow":
              return button(action, t("tasks.updateNow"), () => guide.mutate(), guide.isPending);
            case "transcoder":
              return link(action, "/settings/playback", t("tasks.transcoderSettings"));
            case "open":
              return link(action, "/settings/moving-in", t("tasks.open"));
          }
          return null;
        })}
        {card.id !== "moving" &&
          button(
            "history",
            nights ? t("tasks.nightsLink") : t("tasks.historyButton"),
            () => onHistory(card.id),
            false,
            nights ? named(t("tasks.nightsLink")) : t("tasks.historyLabel", { kind: name }),
          )}
      </div>
      {error && <Problem error={error} className="wl-wide" />}
    </>
  );
}
