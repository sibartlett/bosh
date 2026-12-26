// Activity → Tasks → History (DESIGN.md#activity): a row per finished
// job from the server's job record, newest first, by day. Kind and
// Everything or Failed filter it; with one kind chosen, its last week's
// numbers sit above the rows, and for seek previews the last 7 nights.
// A night's seek previews are one row; failures never fold.
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type Ref, type RefObject } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { api, call, Failure } from "../api";
import { lost } from "../focusNearby";
import { count, date, dayKey, percent, timeOfDay } from "../format";
import { t } from "../i18n";
import { useRetryPreviews } from "../retryPreviews";
import type { components } from "../schema";
import { useSay } from "../settings/common";
import { directional } from "../shell/tv";
import {
  Button,
  controlClass,
  cx,
  Field,
  Icon,
  NamesIn,
  pagesItems,
  Problem,
  Skeleton,
  Spinner,
  Segmented,
} from "../ui";
import { focusable, inSight } from "../ui/focusable";
import { jobsQuery, subjectWords } from "./data";
import { backgroundQuery } from "./background";
import {
  aboutSpan,
  daysAgo,
  endedFailed,
  failsWords,
  nightKey,
  nightState,
  notTriedWords,
  retriedWords,
  hourName,
  isWorkId,
  jobsOf,
  knownZone,
  previewFailuresQuery,
  reasonWords,
  TRYING_AGAIN_MS,
  previewRunsQuery,
  runItemsQuery,
  runKindName,
  runWords,
  statsQuery,
  WORK,
  workName,
  zonedHour,
  type KindStats,
  type Run,
  type RunItem,
  type RunsPage,
  type WorkId,
  VIDEOS_SHOWN,
} from "./work";

/** Kinds whose runs name the files they did and failed. */
const NAMES_ITEMS: ReadonlySet<string> = new Set(["playback.previews", "playback.probe"]);

type FailedFile = components["schemas"]["BackgroundFailedFile"];
type FailedFiles = components["schemas"]["BackgroundFailedList"];

/** Where each job kind's pages have got to: the next page's start, or done. */
type Cursors = Record<string, string | null>;
type MergedPage = { items: Run[]; next: Cursors };

/** All kinds, as one query with no kind. */
const ALL = "";

/**
 * Runs of some job kinds, merged newest first: a page of each at a time.
 * Only what's newer than every kind's furthest loaded run is shown, so
 * nothing from a kind not yet read can come between.
 */
function useRuns(kinds: readonly string[], failures: boolean) {
  const first: Cursors = Object.fromEntries(kinds.map((k) => [k, ""]));
  return useInfiniteQuery({
    queryKey: ["activity", "runs", [...kinds], failures],
    queryFn: async ({ pageParam }: { pageParam: Cursors }): Promise<MergedPage> => {
      const wanted = Object.entries(pageParam).filter(([, after]) => after !== null);
      const pages = await Promise.all(
        wanted.map(([kind, after]) =>
          call(
            api.GET("/api/v1/jobs/runs", {
              params: {
                query: {
                  kind: kind === ALL ? undefined : kind,
                  failures: failures || undefined,
                  after: after || undefined,
                },
              },
            }),
          ).then((page: RunsPage) => [kind, page] as const),
        ),
      );
      const next: Cursors = { ...pageParam };
      for (const [kind, page] of pages) next[kind] = page.next ?? null;
      return { items: pages.flatMap(([, page]) => page.items), next };
    },
    initialPageParam: first,
    getNextPageParam: (last: MergedPage) => (Object.values(last.next).some((v) => v !== null) ? last.next : undefined),
    placeholderData: (previous) => previous,
    refetchInterval: 60_000,
  });
}

/** History's kind and choice, as the address keeps them. */
function useFilters() {
  const [params, setParams] = useSearchParams();
  const asked = params.get("kind");
  const kind: WorkId | null = isWorkId(asked) ? asked : null;
  const failed = params.get("show") === "failed";
  const set = (changes: { kind?: WorkId | null; failed?: boolean }) => {
    const next = new URLSearchParams(params);
    const k = changes.kind === undefined ? kind : changes.kind;
    const f = changes.failed === undefined ? failed : changes.failed;
    if (k) next.set("kind", k);
    else next.delete("kind");
    if (f) next.set("show", "failed");
    else next.delete("show");
    setParams(next, { replace: true, preventScrollReset: true });
  };
  return { kind, failed, set };
}

/** A row: a run, a night of seek previews, or a file that couldn't be made. */
type Row =
  | { type: "run"; key: string; started: Date; ended: Date; run: Run }
  | { type: "night"; key: string; started: Date; ended: Date; runs: Run[] }
  | { type: "file"; key: string; started: Date; ended: Date; file: FailedFile };

/** What a night's runs did, each file once, as the last run to name it had it: made, and couldn't be. */
function nightCounts(runs: Run[]): { done: number; fails: number } {
  const sum = (of: (run: Run) => number) => runs.reduce((n, r) => n + Math.max(0, of(r)), 0);
  return { done: sum((r) => r.done - (r.done_again ?? 0)), fails: sum((r) => r.failed - (r.failed_again ?? 0)) };
}

/** Runs as rows: a backlog's runs of one night, on the server's clock, are one. */
export function rowsOf(runs: Run[], zone?: string): Row[] {
  const rows: Row[] = [];
  const nights = new Map<string, Run[]>();
  for (const run of runs) {
    const started = new Date(run.started);
    if (run.kind === "playback.previews" && !endedFailed(run)) {
      const key = `${run.job} ${nightKey(started, zone)}`;
      const night = nights.get(key);
      if (night) {
        night.push(run);
        continue;
      }
      nights.set(key, [run]);
      continue;
    }
    rows.push({ type: "run", key: run.id, started, ended: new Date(run.ended), run });
  }
  for (const [key, list] of nights) {
    const started = new Date(Math.min(...list.map((r) => new Date(r.started).getTime())));
    const ended = new Date(Math.max(...list.map((r) => new Date(r.ended).getTime())));
    rows.push({ type: "night", key, started, ended, runs: list });
  }
  return rows.sort((a, b) => b.ended.getTime() - a.ended.getTime());
}

/** A day's heading: Today, Yesterday, or the date, on the server's calendar. */
function dayName(at: Date, now: Date, zone?: string): string {
  const days = daysAgo(at, now, zone);
  if (days === 0) return t("activity:tasks.history.today");
  if (days === 1) return t("activity:tasks.history.yesterday");
  return date(at, { weekday: "long", month: "long", day: "numeric", timeZone: zone });
}

export function TaskHistory({ headRef }: { headRef: Ref<HTMLHeadingElement> }) {
  const { t } = useTranslation("activity");
  const { kind, failed, set } = useFilters();
  const kinds = kind ? jobsOf(kind) : [ALL];
  const runs = useRuns(kinds, failed);
  const stats = useQuery(statsQuery);
  const withFiles = kind === null || kind === "previews";
  // Asked again sooner while one is being tried again, to say how it's going.
  const files = useQuery({
    ...previewFailuresQuery,
    enabled: withFiles,
    refetchInterval: (query) =>
      query.state.data?.items.some((f) => f.retry?.state === "waiting" || f.retry?.state === "making")
        ? TRYING_AGAIN_MS
        : 60_000,
  });
  const jobs = useQuery(jobsQuery);
  // A run asked to try again stays shown, saying so, after it leaves the list it came from.
  // (A file's row says so itself: the server keeps it marked till it ends.)
  const [triedJobs, setTriedJobs] = useState<ReadonlyMap<string, TriedState>>(new Map());
  const left = useRef<string | null>(null);
  const tried: Tried = {
    run: (run) => triedJobs.get(run) === "tried",
    onRun: (run, state) =>
      setTriedJobs((was) => {
        const runs = new Map(was);
        if (state) runs.set(run, state);
        else runs.delete(run);
        return runs;
      }),
    left,
  };
  const pages = runs.data?.pages ?? [];
  const loaded = pages.flatMap((p) => p.items);
  // Shown down to the furthest any kind with more has reached.
  const lastPage = pages[pages.length - 1];
  const open = lastPage ? Object.entries(lastPage.next).filter(([, v]) => v !== null) : [];
  const frontier = open.length
    ? Math.max(
        ...open.map(([k]) =>
          Math.min(
            ...loaded.filter((r) => k === ALL || r.kind === k).map((r) => new Date(r.ended).getTime()),
            Number.MAX_SAFE_INTEGER,
          ),
        ),
      )
    : 0;
  const shownRuns = loaded.filter((r) => new Date(r.ended).getTime() >= frontier);
  const fileRows: Row[] = withFiles
    ? (files.data?.items ?? [])
        // Failed only: not those made when tried again.
        .filter((f) => !failed || f.retry?.state !== "made")
        .filter((f) => new Date(f.failed).getTime() >= frontier)
        .map((file) => ({
          type: "file" as const,
          key: `file-${file.file}`,
          started: new Date(file.failed),
          ended: new Date(file.failed),
          file,
        }))
    : [];
  const zone = knownZone(stats.data?.time_zone);
  const rows = [...rowsOf(shownRuns, zone), ...fileRows].sort((a, b) => b.ended.getTime() - a.ended.getTime());
  const chosenStats = kind ? statsOf(stats.data?.items ?? [], kind) : null;
  const failedCount = kind
    ? (chosenStats?.failed_runs ?? 0)
    : (stats.data?.items ?? []).reduce((n, k) => n + k.failed_runs, 0);
  const retrying = new Set((jobs.data?.retrying ?? []).map((j) => j.id));
  const now = new Date();
  // Checks that found nothing, by day: a line at each day's foot, not with failures only.
  const checks = new Map<string, { at: Date; found: number }>();
  if (!failed) {
    for (const k of stats.data?.items ?? []) {
      if (kind && !jobsOf(kind).includes(k.kind)) continue;
      for (const d of k.days) {
        if (!d.checks) continue;
        const at = new Date(d.start);
        const key = dayKey(at, zone);
        checks.set(key, { at, found: (checks.get(key)?.found ?? 0) + d.checks });
      }
    }
  }
  const days = new Map<string, { day: string; at: Date; rows: Row[] }>();
  for (const row of rows) {
    const day = dayKey(row.ended, zone);
    const there = days.get(day);
    if (there) there.rows.push(row);
    else days.set(day, { day, at: row.ended, rows: [row] });
  }
  // A day with nothing but checks shows too, once every run of it would have been read.
  for (const [day, { at }] of checks) {
    if (!days.has(day) && at.getTime() >= frontier) days.set(day, { day, at, rows: [] });
  }
  const shownDays = [...days.values()].sort((a, b) => b.day.localeCompare(a.day));
  // A page can bring no row (more of a night shown already; only failures made since, which the server passes
  // over so many at a time): on to the next by itself, till there's one or no more. `had` is what Show earlier
  // was pressed with, until it has brought something.
  const [had, setHad] = useState<{ list: string; rows: number } | null>(null);
  const list = `${kind ?? ""} ${failed}`;
  const empty = shownDays.length === 0;
  const wanting = empty || (had?.list === list && rows.length <= had.rows);
  const goesOn = wanting && runs.hasNextPage && !runs.isPlaceholderData && !runs.error;
  const { fetchNextPage, isFetching } = runs;
  useEffect(() => {
    if (isFetching) return;
    if (goesOn) void fetchNextPage();
    else setHad(null);
    // Each page that came: one can come with no word that it was being read.
  }, [goesOn, isFetching, fetchNextPage, pages.length]);
  // What Show earlier brought takes its place: focus goes to the first row that came, or, with none and the
  // button gone, back to the row above it, or the heading with no row at all. It stays on the button when they
  // couldn't be read.
  const loadingEarlier = goesOn || runs.isFetchingNextPage;
  const more = useRef<HTMLButtonElement>(null);
  const shown = useRef<HTMLDivElement>(null);
  const reached = useRef<{ list: string; rows: ReadonlySet<string> } | null>(null);
  const earlier = () => {
    if (loadingEarlier) return;
    setHad({ list, rows: rows.length });
    // Safari's click gives a button no focus: there's none to hand on then.
    const pressed = document.activeElement instanceof HTMLButtonElement;
    reached.current = pressed ? { list, rows: new Set(rows.map((row) => row.key)) } : null;
    // From the notice's Try again, which goes as it's pressed.
    if (reached.current) more.current?.focus({ preventScroll: true });
    void fetchNextPage();
  };
  const unread = runs.isFetchNextPageError;
  useLayoutEffect(() => {
    const from = reached.current;
    if (!from || goesOn || isFetching) return;
    reached.current = null;
    const onMore = !!more.current && document.activeElement === more.current;
    // Moved on meanwhile, it stays there.
    if (from.list !== list || (!onMore && !lost())) return;
    if (unread) return more.current?.focus({ preventScroll: true });
    const { came, last } = cameAfter(shown.current, "row", from.rows);
    focusCame(came ?? (onMore ? null : (last ?? document.getElementById("tk-hist-h"))), last);
  }, [goesOn, isFetching, list, unread, pages.length]);
  // A row that goes with focus in it (a file made when tried again, with Failed chosen) hands it to the next, or
  // the one above, or the heading. One that stays, its button gone (tried by itself, or refused), keeps it.
  const order = useRef<string[]>([]);
  useLayoutEffect(() => {
    const was = order.current;
    order.current = rows.map((row) => row.key);
    const from = left.current;
    left.current = null;
    if (from === null || !lost()) return;
    const at = was.indexOf(from);
    const near = [...was.slice(at), ...was.slice(0, at).reverse()];
    const all = [...(shown.current?.querySelectorAll<HTMLElement>("[data-row]") ?? [])];
    const next = near.map((key) => all.find((row) => row.dataset.row === key)).find((row) => !!row);
    const to = next ?? document.getElementById("tk-hist-h");
    if (to) focusRow(to, true);
  });
  return (
    <section className="tasks-sec tk-hist" aria-labelledby="tk-hist-h" id="tk-history">
      <h2 id="tk-hist-h" ref={headRef} tabIndex={-1}>
        {t("tasks.history.title")}
      </h2>
      <form
        className="tk-filters"
        role="search"
        aria-label={t("tasks.history.filters")}
        onSubmit={(event) => event.preventDefault()}
      >
        <Field label={t("tasks.history.kind")} required={false} className="tk-kind">
          {(control) => (
            <select
              {...control}
              className={controlClass}
              value={kind ?? ""}
              onChange={(event) => set({ kind: isWorkId(event.target.value) ? event.target.value : null })}
            >
              <option value="">{t("tasks.history.allKinds")}</option>
              {WORK.map((w) => (
                <option key={w.id} value={w.id}>
                  {workName(w.id)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Segmented
          legend={t("tasks.history.show")}
          quietLegend
          value={failed ? "failed" : "all"}
          choices={[
            { value: "all", label: t("tasks.history.everything") },
            {
              value: "failed",
              label: failedCount
                ? t("tasks.history.failedCount", { n: count(failedCount) })
                : t("tasks.history.failed"),
            },
          ]}
          onChange={(value) => set({ failed: value === "failed" })}
        />
      </form>
      {kind && chosenStats && <StatStrip kind={kind} stats={chosenStats} />}
      {kind === "previews" && <Nights />}
      <p className="sr-only" role="status">
        {runs.isPlaceholderData || (empty && runs.hasNextPage) ? "" : t("tasks.history.count", { count: rows.length })}
      </p>
      {runs.error && !runs.isFetchNextPageError && <Problem error={runs.error} retry={() => void runs.refetch()} />}
      {runs.isPending || (empty && (goesOn || runs.isPlaceholderData)) ? (
        <Skeleton className="h-48 rounded-lg" />
      ) : empty ? (
        // Not while earlier ones couldn't be read: they may say otherwise.
        !runs.hasNextPage && (
          <p className="tk-none">
            {failed ? t("tasks.history.noneFailed") : kind ? t("tasks.history.noneKind") : t("tasks.history.none")}
          </p>
        )
      ) : (
        <div ref={shown} aria-busy={runs.isPlaceholderData || undefined}>
          {shownDays.map((day) => {
            const found = checks.get(day.day)?.found ?? 0;
            return (
              <section key={day.day} className="tk-day" aria-label={dayName(day.at, now, zone)}>
                <h3>{dayName(day.at, now, zone)}</h3>
                {day.rows.length > 0 && (
                  <ul className="tk-list">
                    {day.rows.map((row) => (
                      <HistoryRow
                        key={row.key}
                        row={row}
                        zone={zone}
                        tried={tried}
                        retryable={row.type === "run" && (retrying.has(row.run.job) || triedJobs.has(row.run.id))}
                      />
                    ))}
                  </ul>
                )}
                {found > 0 && (
                  <p className="tk-folded">{t("tasks.history.checks", { count: found, shown: count(found) })}</p>
                )}
              </section>
            );
          })}
        </div>
      )}
      {runs.hasNextPage && !(empty && goesOn) && (
        <Button
          ref={more}
          kind="secondary"
          className="hist-more"
          busy={loadingEarlier && t("tasks.history.loading")}
          onClick={earlier}
        >
          {t("tasks.history.earlier")}
        </Button>
      )}
      {runs.isFetchNextPageError && <Problem error={runs.error} retry={earlier} />}
    </section>
  );
}

/** Gives a row focus: with a remote, its first control, which it doesn't reach from the row. */
function focusRow(row: HTMLElement, scroll: boolean) {
  const to = (directional() && row.querySelector<HTMLElement>(focusable)) || row;
  to.focus({ preventScroll: true });
  if (scroll) to.scrollIntoView?.({ block: "nearest" });
}

/** In a list keyed by `data-<key>`, the first that came after those there before (`had`), and the last of those. */
function cameAfter(list: HTMLElement | null, key: "row" | "item", had: ReadonlySet<string>) {
  const all = [...(list?.querySelectorAll<HTMLElement>(`[data-${key}]`) ?? [])];
  const last = all.map((el) => had.has(el.dataset[key]!)).lastIndexOf(true);
  return { came: all[last + 1] ?? null, last: all[last] ?? null };
}

/** Gives focus to what came. Scrolled away from the `last` before it meanwhile, the page stays where it is. */
function focusCame(to: HTMLElement | null, last: HTMLElement | null) {
  if (to) focusRow(to, !last || inSight(last));
}

/** Notes that focus was in this row as the row, or what calls this in it, goes: the list hands it on. */
function useLeaves(row: string, left: RefObject<string | null>) {
  useLayoutEffect(
    () => () => {
      if (document.activeElement?.closest<HTMLElement>("[data-row]")?.dataset.row === row) left.current = row;
    },
    [row, left],
  );
}

/** A run's time: a span for one that took a minute or more. */
function timeWords(row: Row, zone?: string): string {
  if (row.ended.getTime() - row.started.getTime() < 60_000) return timeOfDay(row.ended, zone);
  return t("activity:tasks.history.span", { from: timeOfDay(row.started, zone), to: timeOfDay(row.ended, zone) });
}

/** A row's outcome: with no action beside it, it runs on through the action's column. */
const outClass = (acts: boolean) => (acts ? "tk-out" : "tk-out is-wide");

/** Asking to try again, and accepted. */
type TriedState = "asking" | "tried";

/** Who keeps what was asked to try again. */
type Tried = {
  /** This run's job, not a later run of it. */
  run: (run: string) => boolean;
  /** From when it's asked, as its job can start, and leave its list, before the answer; `null` when refused. */
  onRun: (run: string, state: TriedState | null) => void;
  /** The row focus was in as it, or its Try again, went. */
  left: RefObject<string | null>;
};

function HistoryRow({ row, retryable, tried, zone }: { row: Row; retryable: boolean; tried: Tried; zone?: string }) {
  const { t } = useTranslation("activity");
  const [open, setOpen] = useState(false);
  // Why its job wasn't tried again, as it was asked to be.
  const [refused, setRefused] = useState<Error | null>(null);
  const whichButton = useRef<HTMLButtonElement>(null);
  useLeaves(row.key, tried.left);
  if (row.type === "file") return <FileRow row={row} zone={zone} />;
  if (row.type === "night") {
    const { done, fails } = nightCounts(row.runs);
    const gave = row.runs.filter((r) => r.stopped_for === "playback").sort((a, b) => a.ended.localeCompare(b.ended));
    const made = t(done ? "tasks.history.nightMade" : "tasks.history.nightNone");
    const ran =
      gave.length === 0
        ? made
        : gave.length === 1
          ? t("tasks.history.nightGaveOnce", { made, time: timeOfDay(new Date(gave[0]!.ended), zone) })
          : t("tasks.history.nightGave", { made, count: gave.length });
    // One that made none says only what failed.
    const outcome = !fails
      ? ran
      : done
        ? t("tasks.history.nightFails", { made: ran, count: fails, shown: count(fails) })
        : failsWords("previews", fails);
    const listId = `tk-${row.key.replace(/\W/g, "-")}`;
    return (
      <li className="tk-row" data-row={row.key} tabIndex={-1}>
        <time dateTime={row.started.toISOString()}>{timeWords(row, zone)}</time>
        <span className="tk-what">
          <strong>{workName("previews")}</strong>
          {done > 0 && <span>{t("tasks.history.videos", { count: done, shown: count(done) })}</span>}
        </span>
        <span className={outClass(done > 0)}>
          <Icon
            name={fails ? "alert" : done ? "check" : "minus"}
            className={fails ? "tk-caution" : done ? undefined : "tk-nothing"}
          />
          <span>{outcome}</span>
        </span>
        {done > 0 && (
          <span className="tk-act">
            <Button
              kind="quiet"
              className="act-small"
              aria-expanded={open}
              aria-controls={listId}
              onClick={() => setOpen(!open)}
            >
              {t("tasks.history.which")}
              <Icon name="down" className="chev" />
            </Button>
          </span>
        )}
        {done > 0 && (
          <div className="tk-which" id={listId} hidden={!open}>
            {open && <ItemsList row={row.key} runs={row.runs} of={done} failures={false} />}
          </div>
        )}
      </li>
    );
  }
  const run = row.run;
  const failed = endedFailed(run);
  const subject = subjectWords(run.subject);
  // Not its folder, which is said whole.
  const names = [run.subject?.library, run.subject?.connection].filter((name): name is string => !!name);
  // A run whose files failed opens to them, and can try them again.
  const which = !failed && run.failed > 0 && NAMES_ITEMS.has(run.kind);
  const acts = which || (failed && retryable);
  // Not that the server couldn't be reached, once the job has gone on without it.
  const stale = !retryable && refused instanceof Failure && refused.status === 0;
  const why = failed && !stale && !tried.run(run.id) ? refused : null;
  const listId = `tk-${run.id}-items`;
  return (
    <li className={failed ? "tk-row is-failed" : "tk-row"} data-row={row.key} tabIndex={-1}>
      <time dateTime={row.started.toISOString()}>{timeWords(row, zone)}</time>
      <span className="tk-what">
        <strong>{runKindName(run.kind)}</strong>
        {failed && run.subject?.path ? (
          <>
            {run.subject.library && (
              <span>
                <NamesIn text={run.subject.library} names={names} />
              </span>
            )}
            <small className="path">{run.subject.path}</small>
          </>
        ) : (
          subject && (
            <span>
              <NamesIn text={subject} names={names} />
            </span>
          )
        )}
      </span>
      <span className={outClass(acts)}>
        <Icon
          name={failed || run.failed ? "alert" : run.outcome === "waiting" ? "clock" : "check"}
          className={failed || run.failed ? "tk-caution" : undefined}
        />
        <span>
          {failed ? (run.error ?? t("tasks.history.failedPlain")) : runWords(run)}
          {why && <small>{why.message}</small>}
        </span>
      </span>
      {acts && (
        <span className="tk-act">
          {failed && (
            <RetryJob job={run.job} run={run.id} what={runKindName(run.kind)} tried={tried} onRefused={setRefused} />
          )}
          {which && (
            <Button
              ref={whichButton}
              kind="quiet"
              className="act-small"
              aria-expanded={open}
              aria-controls={listId}
              onClick={() => setOpen(!open)}
            >
              {t("tasks.history.which")}
              <Icon name="down" className="chev" />
            </Button>
          )}
        </span>
      )}
      {which && (
        <div className="tk-which" id={listId} hidden={!open}>
          {open && (
            <ItemsList
              row={row.key}
              runs={[run]}
              of={run.failed}
              failures
              onTried={() => whichButton.current?.focus()}
            />
          )}
        </div>
      )}
    </li>
  );
}

/** How many Show more brings, and the failures shown at first: with a remote, no more than a screen has. */
const pageSize = () => (directional() ? VIDEOS_SHOWN : 50);

/** What an item is, in a few words: its title, else its path. */
function itemName(item: RunItem): string {
  return item.title ?? item.path ?? t("activity:tasks.previews.aVideo");
}

/**
 * The files a row's runs named, a page at a time: the videos a night made,
 * or the files a run couldn't do, with why and Try them again, which goes
 * once they're asked for (`onTried` gives focus its next place). `of` is
 * how many there are, of which only so many are kept.
 */
function ItemsList({
  row,
  runs,
  of,
  failures,
  onTried,
}: {
  row: string;
  runs: Run[];
  of: number;
  failures: boolean;
  onTried?: () => void;
}) {
  const { t } = useTranslation("activity");
  const { t: ui } = useTranslation("ui");
  const say = useSay();
  const client = useQueryClient();
  const query = runItemsQuery(row, runs, failures, pageSize());
  const list = useInfiniteQuery(query);
  // What's shown stays while it's read again: a run came, or a later one named some of them again.
  const counts = runs.map((r) => `${r.id} ${r.done_again ?? 0} ${r.failed_again ?? 0}`).join(" ");
  const read = useRef(counts);
  const { refetch, fetchNextPage, isFetching, isPending, hasNextPage } = list;
  useEffect(() => {
    // The first reading isn't started over: they're read again once it's in.
    if (isPending || read.current === counts) return;
    read.current = counts;
    void refetch();
  }, [counts, isPending, refetch]);
  // How many pages Show more wants. A page waits for the list being read again, and is asked for again when that
  // dropped it on its way.
  const [want, setWant] = useState<number | null>(null);
  const pages = list.data?.pages.length ?? 0;
  const unread = list.isFetchNextPageError;
  useEffect(() => {
    if (want === null || isFetching) return;
    if (pages < want && hasNextPage && !list.isError) void fetchNextPage();
    else setWant(null);
  }, [want, isFetching, pages, hasNextPage, list.isError, fetchNextPage]);
  const retry = useMutation({
    mutationFn: () => call(api.POST("/api/v1/jobs/runs/{id}/retry", { params: { path: { id: runs[0]!.id } } })),
    onSuccess: (came) => {
      const { retried } = came;
      say(retriedWords(came, t("tasks.history.tryingItemsSaid", { count: retried, shown: count(retried) })));
      // Busy until the files say so, so it isn't offered once more meanwhile.
      void client.invalidateQueries({
        queryKey: ["activity"],
        predicate: (q) => q.queryKey[1] !== query.queryKey[1],
      });
      return client.invalidateQueries({ queryKey: query.queryKey.slice(0, 2) });
    },
    onError: (error) => {
      say(error.message);
      // Tried from elsewhere, or gone: the files say so.
      void client.invalidateQueries({ queryKey: query.queryKey.slice(0, 2) });
    },
  });
  // One a later run named again shows once, while one page is newer than another.
  const items = pagesItems(list.data, (item) => item.item);
  // Show more keeps focus while it reads, then gives it to the first file that came.
  const more = useRef<HTMLButtonElement>(null);
  const shown = useRef<HTMLUListElement>(null);
  const reached = useRef<ReadonlySet<string> | null>(null);
  const showMore = () => {
    if (want !== null) return;
    // Safari's click gives a button no focus: there's none to hand on then.
    reached.current = document.activeElement === more.current ? new Set(items.map((i) => i.item)) : null;
    setWant(pages + 1);
    void fetchNextPage({ cancelRefetch: false });
  };
  useLayoutEffect(() => {
    const from = reached.current;
    if (!from || want !== null) return;
    reached.current = null;
    // Moved on meanwhile, it stays there; as it does on the button when they couldn't be read.
    if (unread || (document.activeElement !== more.current && !lost())) return;
    const { came, last } = cameAfter(shown.current, "item", from);
    focusCame(came ?? (more.current ? null : last), last);
  }, [want, unread, pages]);
  // Try them again goes once none is left to try, whoever tried them: focus it had is handed on.
  const toTry = failures && !!list.data?.pages[0]?.canTry;
  const had = useRef(false);
  const again = useCallback((button: HTMLButtonElement) => {
    return () => {
      had.current = document.activeElement === button;
    };
  }, []);
  useLayoutEffect(() => {
    if (!toTry && had.current && lost()) onTried?.();
    had.current = false;
  }, [toTry, onTried]);
  if (isPending) return <Skeleton className="h-16 rounded-md" />;
  if (!list.data) return <p className="tk-folded">{t("tasks.history.whichUnread")}</p>;
  const left = Math.max(0, of - items.length);
  const wrong = unread ? list.error : (retry.error ?? list.error);
  const not = retry.data ? notTriedWords(retry.data.not_tried) : "";
  return (
    <>
      <ul className="tk-items" ref={shown}>
        {items.length === 0 && <li className="tk-items-more">{t("tasks.history.whichNone")}</li>}
        {items.map((item) => (
          <li key={item.item} data-item={item.item} tabIndex={-1}>
            {item.error
              ? item.retried
                ? t("tasks.history.itemTried", { what: itemName(item) })
                : t("tasks.history.itemFailed", { what: itemName(item), why: reasonWords(item.error) })
              : itemName(item)}
          </li>
        ))}
        {left > 0 && items.length > 0 && (
          <li className="tk-items-more">{t("tasks.history.whichMore", { n: count(left) })}</li>
        )}
      </ul>
      {wrong && <Problem error={wrong} />}
      {not && <p className="tk-why">{not}</p>}
      {(list.hasNextPage || toTry) && (
        <div className="tk-items-acts">
          {list.hasNextPage && (
            <Button
              ref={more}
              kind="quiet"
              className="act-small"
              busy={want !== null && ui("list.loadingMore")}
              onClick={showMore}
            >
              {ui("list.showMore")}
            </Button>
          )}
          {toTry && (
            <Button
              ref={again}
              kind="quiet"
              className="act-small"
              aria-label={t("tasks.history.tryThemAgainLabel", { what: runKindName(runs[0]!.kind) })}
              busy={retry.isPending && t("tasks.history.trying")}
              onClick={() => retry.mutate()}
            >
              {t("tasks.history.tryThemAgain")}
            </Button>
          )}
        </div>
      )}
    </>
  );
}

/**
 * For a Try again that gives way to how it's going: once it's `gone`, by
 * its answer or the list read again, focus it had goes to the words in its
 * place, read out as focus comes to them. `here` says whether focus is on
 * either, for what else would be said.
 */
function useGivesWay(gone: boolean) {
  const button = useRef<HTMLButtonElement>(null);
  const words = useRef<HTMLSpanElement>(null);
  /** Whether the button had focus as it went. */
  const had = useRef(false);
  useLayoutEffect(() => {
    if (gone && had.current && lost()) words.current?.focus();
    had.current = false;
  }, [gone]);
  const here = () => {
    const at = document.activeElement;
    return !!at && (at === button.current || at === words.current);
  };
  return { button, words, had, here };
}

/** A row's Try again. */
function TryAgain({
  place: { button, had },
  what,
  busy,
  onTry,
}: {
  place: ReturnType<typeof useGivesWay>;
  what: string;
  busy: boolean;
  onTry: () => void;
}) {
  const { t } = useTranslation("activity");
  useLayoutEffect(() => {
    const it = button.current;
    return () => {
      had.current = !!it && document.activeElement === it;
    };
  }, [button, had]);
  return (
    <Button
      ref={button}
      kind="quiet"
      className="act-small"
      aria-label={t("tasks.history.tryAgainLabel", { what })}
      busy={busy && t("tasks.history.trying")}
      onClick={onTry}
    >
      {t("tasks.history.tryAgain")}
    </Button>
  );
}

/** Try again on a run whose job waits to try again: it runs next. */
function RetryJob({
  job,
  run,
  what,
  tried,
  onRefused,
}: {
  job: string;
  run: string;
  what: string;
  tried: Tried;
  /** Why it wasn't, to be shown in its row; `null` as it's asked again. */
  onRefused: (why: Error | null) => void;
}) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const client = useQueryClient();
  const trying = tried.run(run);
  useLeaves(run, tried.left);
  const place = useGivesWay(trying);
  const retry = useMutation({
    mutationFn: () => call(api.POST("/api/v1/jobs/{id}/run-now", { params: { path: { id: job } } })),
    onMutate: () => {
      onRefused(null);
      tried.onRun(run, "asking");
    },
    onSuccess: () => {
      if (!place.here()) say(t("tasks.history.tryingSaid"));
      tried.onRun(run, "tried");
      void client.invalidateQueries({ queryKey: ["activity"] });
    },
    onError: (error) => {
      tried.onRun(run, null);
      onRefused(error);
      say(error.message);
    },
  });
  if (trying)
    return (
      <span className="tk-tried" ref={place.words} tabIndex={-1}>
        {t("tasks.history.trying")}
      </span>
    );
  return <TryAgain place={place} what={what} busy={retry.isPending} onTry={() => retry.mutate()} />;
}

/**
 * A file seek previews couldn't be made for. Try again gives way in the row
 * to how it's going, and then what came of it, in place: the server keeps
 * it marked till it ends. Focus the button had goes to the row's outcome.
 */
function FileRow({ row, zone }: { row: Extract<Row, { type: "file" }>; zone?: string }) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const client = useQueryClient();
  const file = row.file;
  const state = file.retry?.state;
  const trying = state === "waiting" || state === "making";
  const made = state === "made";
  const place = useGivesWay(trying || made);
  const retry = useRetryPreviews(file.file, `${state ?? ""} ${file.retry?.ended ?? ""}`, {
    onSuccess: () => {
      if (!place.here()) say(t("tasks.history.retryWaiting"));
      client.setQueryData<FailedFiles>(previewFailuresQuery.queryKey, (list: FailedFiles | undefined) =>
        list
          ? {
              ...list,
              items: list.items.map((f) =>
                // Not over a list read meanwhile, which says more.
                f.file === file.file && (!f.retry || f.retry.state === "failed")
                  ? { ...f, retry: { state: "waiting" as const, same_way: false } }
                  : f,
              ),
            }
          : list,
      );
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
    },
    onError: (error) => {
      say(error.message);
      // Gone, or made since: its row goes too.
      void client.invalidateQueries({ queryKey: previewFailuresQuery.queryKey });
    },
  });
  const ended = file.retry?.ended ? timeOfDay(new Date(file.retry.ended), zone) : "";
  return (
    <li className={cx("tk-row", trying ? "is-retrying" : !made && "is-failed")} data-row={row.key} tabIndex={-1}>
      <time dateTime={row.ended.toISOString()}>{timeOfDay(row.ended, zone)}</time>
      <span className="tk-what">
        <strong>{workName("previews")}</strong>
        <span>{file.library.name}</span>
        {!made && <small className="path">{file.path}</small>}
      </span>
      <span className={outClass(!trying && !made)} ref={place.words} tabIndex={-1}>
        {trying ? <Spinner /> : made ? <Icon name="check" /> : <Icon name="alert" className="tk-caution" />}
        <span>
          {trying ? (
            state === "making" && file.retry?.progress != null ? (
              <Trans
                t={t}
                i18nKey="tasks.history.retryAt"
                values={{ pct: percent(file.retry.progress) }}
                components={{ num: <span className="num" /> }}
              />
            ) : state === "making" ? (
              t("tasks.history.retryMaking")
            ) : (
              t("tasks.history.retryWaiting")
            )
          ) : made ? (
            t("tasks.history.madeAgain", { time: ended })
          ) : state === "failed" ? (
            t(file.retry?.same_way ? "tasks.history.failedAgainSame" : "tasks.history.failedAgain", {
              time: ended,
              why: reasonWords(file.reason),
            })
          ) : (
            reasonWords(file.reason)
          )}
          {!trying && !made && retry.error && <small>{retry.error.message}</small>}
        </span>
      </span>
      {!trying && !made && (
        <span className="tk-act">
          <TryAgain place={place} what={file.path} busy={retry.isPending} onTry={retry.retry} />
        </span>
      )}
    </li>
  );
}

/** A kind's numbers, its job kinds' added up. */
function statsOf(items: KindStats[], kind: WorkId): KindStats | null {
  const mine = items.filter((k) => jobsOf(kind).includes(k.kind));
  if (!mine.length) return null;
  const days = mine[0]!.days.map((d, i) => ({
    ...d,
    runs: mine.reduce((n, k) => n + (k.days[i]?.runs ?? 0), 0),
    done: mine.reduce((n, k) => n + (k.days[i]?.done ?? 0), 0),
    failed: mine.reduce((n, k) => n + (k.days[i]?.failed ?? 0), 0),
    skipped: mine.reduce((n, k) => n + (k.days[i]?.skipped ?? 0), 0),
    busy_ms: mine.reduce((n, k) => n + (k.days[i]?.busy_ms ?? 0), 0),
    checks: mine.reduce((n, k) => n + (k.days[i]?.checks ?? 0), 0),
  }));
  return {
    kind: mine[0]!.kind,
    runs: mine.reduce((n, k) => n + k.runs, 0),
    failed_runs: mine.reduce((n, k) => n + k.failed_runs, 0),
    done: mine.reduce((n, k) => n + k.done, 0),
    failed: mine.reduce((n, k) => n + k.failed, 0),
    skipped: mine.reduce((n, k) => n + k.skipped, 0),
    busy_ms: mine.reduce((n, k) => n + k.busy_ms, 0),
    checks: mine.reduce((n, k) => n + k.checks, 0),
    per_item_ms: null,
    days,
    nights: mine.find((k) => k.nights)?.nights ?? null,
  };
}

/** The stat strip of a kind's last week: what a day or night does, how long each takes, and failures. */
function StatStrip({ kind, stats }: { kind: WorkId; stats: KindStats }) {
  const { t } = useTranslation("activity");
  const week = stats.days.slice(-7);
  const done = week.reduce((n, d) => n + d.done, 0);
  const runs = week.reduce((n, d) => n + d.runs, 0);
  const busy = week.reduce((n, d) => n + d.busy_ms, 0);
  const fails = stats.failed_runs;
  const cells: [string, string][] = [];
  if (kind === "previews") {
    const nights = (stats.nights ?? []).filter((n) => n.done > 0);
    const avg = nights.length ? Math.round(nights.reduce((n, d) => n + d.done, 0) / nights.length) : 0;
    cells.push([t("tasks.stats.night"), avg ? t("tasks.stats.about", { n: count(avg) }) : t("tasks.stats.none")]);
    cells.push([t("tasks.stats.eachVideo"), done ? aboutSpan(busy / done) : "–"]);
  } else if (kind === "backups" || kind === "guide" || kind === "ordering") {
    cells.push([t("tasks.stats.runs"), count(runs)]);
    cells.push([t("tasks.stats.eachRun"), runs ? aboutSpan(busy / runs) : "–"]);
  } else {
    const perDay = Math.round(done / 7);
    cells.push([
      t("tasks.stats.day"),
      done ? t("tasks.stats.about", { n: count(Math.max(1, perDay)) }) : t("tasks.stats.none"),
    ]);
    cells.push([t("tasks.stats.each"), done ? aboutSpan(busy / done) : "–"]);
  }
  cells.push([t("tasks.stats.failed"), fails ? count(fails) : t("tasks.stats.none")]);
  return (
    <dl className="stat-strip tk-stats" aria-label={t("tasks.stats.label", { kind: workName(kind) })}>
      {cells.map(([term, value]) => (
        <div key={term}>
          <dt>{term}</dt>
          <dd>
            <span className="num">{value}</span>
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** Seek previews over the last 7 nights: a row a night, quiet hours behind, when they were made, playback over them, and how many. */
function Nights() {
  const { t } = useTranslation("activity");
  const stats = useQuery(statsQuery);
  const runs = useQuery(previewRunsQuery);
  const background = useQuery(backgroundQuery);
  const hours = background.data?.quiet_hours;
  const nights = stats.data?.items.find((k) => k.kind === "playback.previews")?.nights ?? [];
  if (!hours || !stats.data || nights.length === 0) return null;
  const zone = knownZone(stats.data.time_zone);
  const from = hours.from;
  const len = (hours.to - from + 24) % 24 || 24;
  const rel = (at: Date) => {
    const r = (((zonedHour(at, zone) - from) % 24) + 24) % 24;
    return r > 12 + len / 2 ? r - 24 : r;
  };
  const now = new Date();
  const list = runs.data?.items ?? [];
  const raw = nights.map((n) => {
    const start = new Date(n.start).getTime();
    const mine = list
      .filter((r) => {
        const s = new Date(r.started).getTime();
        return s >= start && s < start + 86_400_000;
      })
      .sort((p, q) => p.started.localeCompare(q.started));
    const work = mine.map((r) => [rel(new Date(r.started)), rel(new Date(r.ended))] as [number, number]);
    const play: [number, number][] = [];
    mine.forEach((r, j) => {
      if (r.stopped_for !== "playback") return;
      const after = mine[j + 1];
      play.push([rel(new Date(r.ended)), after ? rel(new Date(after.started)) : len]);
    });
    const state = nightState(new Date(start), from, hours.to, now);
    return {
      key: n.start,
      state,
      long: date(new Date(start), { weekday: "long", timeZone: zone }),
      made: n.done,
      work,
      play,
      start,
    };
  });
  // The axis is quiet hours, widened only to show work that ran outside them.
  const spans = raw.flatMap((d) => d.work);
  const a = Math.floor(Math.min(0, ...spans.map(([p]) => p)));
  const b = Math.ceil(Math.max(len, ...spans.map(([, q]) => q)));
  const x = (h: number) => ((h - a) / (b - a)) * 100;
  // Tonight is the first night whose quiet hours haven't ended; last night, the latest that have.
  const lastDoneAt = raw.filter((d) => d.state === "done").at(-1)?.key;
  const tonightAt = raw.find((d) => d.state !== "done")?.key;
  const data = raw.map((d) => ({
    ...d,
    label:
      d.key === tonightAt
        ? t("tasks.nights.tonight")
        : d.key === lastDoneAt
          ? t("tasks.nights.lastNight")
          : date(new Date(d.start), { weekday: "short", timeZone: zone }),
  }));
  const max = Math.max(1, ...data.map((d) => d.made));
  const made = data.filter((d) => d.made > 0);
  const avg = made.length ? Math.round(made.reduce((n, d) => n + d.made, 0) / made.length) : 0;
  const low = made.reduce<(typeof data)[number] | null>((m, d) => (!m || d.made < m.made ? d : m), null);
  const lowPlay = low?.play.find(([p]) => p >= 0);
  const transcoder = background.data?.kinds.some((k) => k.waiting === "transcoder");
  const lastDone = data.filter((d) => d.state === "done").at(-1);
  const line =
    lastDone && lastDone.made === 0 && transcoder ? (
      <Trans t={t} i18nKey="tasks.nights.noneTranscoder" components={{ b: <b /> }} />
    ) : low && lowPlay ? (
      <Trans
        t={t}
        i18nKey="tasks.nights.fewest"
        values={{ day: low.long, time: hourAt(from + lowPlay[0]) }}
        components={{ b: <b /> }}
      />
    ) : avg ? (
      <Trans t={t} i18nKey="tasks.nights.about" values={{ n: count(avg) }} components={{ b: <b /> }} />
    ) : (
      t("tasks.nights.nothing")
    );
  const clip = ([p, q]: [number, number]): [number, number] => [Math.max(a, p), Math.min(b, q)];
  return (
    <div className="chart nt-chart">
      <h3 id="nt-h">{t("tasks.nights.title")}</h3>
      <p className="chart-line">{line}</p>
      <ul className="legend" aria-hidden="true">
        <li className="key k-quiet">{t("tasks.nights.quiet")}</li>
        <li className="key k-2">{t("tasks.nights.making")}</li>
        <li className="key k-3">{t("tasks.nights.playing")}</li>
      </ul>
      <ol
        className="nt"
        role="img"
        aria-label={t("tasks.nights.label", {
          nights: data.map((d) => t("tasks.nights.labelNight", { night: d.label, count: d.made })).join(", "),
        })}
      >
        {data.map((d) => (
          <li key={d.key} className="nt-row">
            <span className="nt-day">{d.label}</span>
            <svg className="nt-strip" viewBox="0 0 100 14" preserveAspectRatio="none" aria-hidden="true">
              <rect className="nt-quiet" x={x(0)} y={0} width={x(len) - x(0)} height={14} />
              {d.play
                .map(clip)
                .filter(([p, q]) => q > p)
                .map(([p, q]) => (
                  <rect key={`p${p}`} className="nt-play" x={x(p)} y={1} width={x(q) - x(p)} height={3} />
                ))}
              {d.work
                .map(clip)
                .filter(([p, q]) => q > p)
                .map(([p, q]) => (
                  <rect
                    key={`w${p}`}
                    className="nt-work"
                    x={x(p)}
                    y={6}
                    width={Math.max(0.4, x(q) - x(p))}
                    height={7}
                  />
                ))}
            </svg>
            <span className="nt-made">
              <span className="nt-bar" style={{ "--r": (d.made / max).toFixed(3) } as React.CSSProperties} />
              <b>{count(d.made)}</b>
            </span>
          </li>
        ))}
      </ol>
      <div className="nt-ticks" aria-hidden="true">
        <span className="nt-day" />
        <span className="nt-axis">
          {[...(a < 0 ? [a] : []), 0, len, ...(b > len ? [b] : [])].map((h) => (
            <span key={h} style={{ left: `${x(h)}%` }}>
              {hourName(from + h)}
            </span>
          ))}
        </span>
        <span className="nt-made-h">{t("tasks.nights.made")}</span>
      </div>
      <details>
        <summary className="tap-room">{t("tasks.table.show")}</summary>
        <div className="tbl-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">{t("tasks.nights.night")}</th>
                <th scope="col">{t("tasks.nights.made")}</th>
                <th scope="col">{t("tasks.nights.played")}</th>
              </tr>
            </thead>
            <tbody>
              {data.map((d) => (
                <tr key={d.key}>
                  <th scope="row">{d.label}</th>
                  <td>{count(d.made)}</td>
                  <td>
                    {d.play.length
                      ? d.play
                          .map(([p, q]) => t("tasks.history.span", { from: hourAt(from + p), to: hourAt(from + q) }))
                          .join(", ")
                      : "–"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </div>
  );
}

/** A time on the server's clock from its hour, fractions as minutes: 3.83 is "3:50 AM". */
function hourAt(h: number): string {
  const hour = ((h % 24) + 24) % 24;
  const whole = Math.floor(hour);
  return timeOfDay(new Date(2000, 0, 1, whole, Math.round((hour - whole) * 60)));
}
