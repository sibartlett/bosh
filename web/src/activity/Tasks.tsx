// Tasks (specs/web.md#activity, DESIGN.md#activity): the job queue, as rows
// on hairlines. Running now, with what each holds; In line, by class in
// the order they run, each kind with how many wait and why, its next few
// jobs (Run now, Cancel) and Pause or Resume, which holds across restarts;
// then what's trying again later, and what's coming up.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { andList, orList, when } from "../format";
import { i18n } from "../i18n";
import { useSay } from "../settings/common";
import { Button, EmptyState, Icon, Problem, Skeleton, Spinner, Stale, type IconName } from "../ui";
import {
  CLASSES,
  jobsQuery,
  kindName,
  resourceWords,
  subjectWords,
  timeOf,
  type ClassName,
  type Job,
  type Jobs,
  type KindWaiting,
} from "./data";

/** Moving in from Plex's job: opened, not canceled, here. */
const MOVING_IN = "moving_in.plex";

export function Tasks() {
  const { t } = useTranslation("activity");
  // The row whose jobs are listed, one at a time: its class and kind, as a kind may wait in two classes.
  const [shown, setShown] = useState<Shown>(null);
  const jobs = useQuery(jobsQuery(shown));
  if (jobs.isPending) {
    return (
      <div className="flex flex-col gap-3" aria-busy="true">
        <Skeleton className="h-8 w-48" />
        <Skeleton className="h-14" />
        <Skeleton className="h-14" />
      </div>
    );
  }
  if (jobs.error && !jobs.data) return <Problem error={jobs.error} retry={() => void jobs.refetch()} />;
  const data = jobs.data as Jobs;
  const waitingTotal = data.waiting.reduce((sum, k) => sum + k.count, 0);
  const nothing = data.running.length === 0 && waitingTotal === 0 && data.retrying_total === 0;
  return (
    <>
      <Stale error={jobs.error} retry={() => void jobs.refetch()} className="act-notice" />
      {nothing ? (
        <EmptyState icon="check" title={t("tasks.nothingWaiting")}>
          {t("tasks.caughtUp")}
        </EmptyState>
      ) : (
        <>
          <Running data={data} />
          {waitingTotal > 0 && <InLine data={data} shown={shown} onShow={setShown} total={waitingTotal} />}
          {data.retrying_total > 0 && <Retrying data={data} />}
        </>
      )}
      {data.coming.some((c) => !c.check) && <Coming data={data} />}
    </>
  );
}

/** Asks the queue again after a change, wherever it's shown. */
function useQueueChange() {
  const client = useQueryClient();
  return () => void client.invalidateQueries({ queryKey: ["activity", "jobs"] });
}

function Running({ data }: { data: Jobs }) {
  const { t } = useTranslation("activity");
  return (
    <section className="tasks-sec" aria-labelledby="t-run">
      <h2 id="t-run">
        {t("tasks.running")} <small>{data.running.length}</small>
      </h2>
      {data.running.length === 0 ? (
        <p className="sec-line">{t("tasks.nothingRunning")}</p>
      ) : (
        <ul className="task-list">
          {data.running.map((job) => {
            const kind = kindName(job.kind);
            const what = subjectWords(job.subject);
            const holds = job.holds.filter((h) => h !== job.kind).map(resourceWords);
            return (
              <li key={job.id} className="task">
                <span className="task-name">
                  <strong>{kind}</strong>
                  {what && <small>{what}</small>}
                </span>
                <span className="task-why">
                  <Spinner className="size-4" />
                  <span>{holds.length ? t("tasks.using", { what: andList(holds) }) : t("tasks.working")}</span>
                </span>
                <span className="task-act">
                  <CancelButton id={job.id} jobKind={job.kind} kind={kind} what={what} running />
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

type Shown = { class: ClassName; kind: string } | null;

function InLine({
  data,
  shown,
  onShow,
  total,
}: {
  data: Jobs;
  shown: Shown;
  onShow: (row: Shown) => void;
  total: number;
}) {
  const { t } = useTranslation("activity");
  const empty = CLASSES.filter((c) => !data.waiting.some((k) => k.class === c));
  return (
    <section className="tasks-sec" aria-labelledby="t-wait">
      <h2 id="t-wait">
        {t("tasks.inLine")} <small>{t("tasks.jobs", { count: total })}</small>
      </h2>
      <p className="sec-line">{t("tasks.order")}</p>
      {CLASSES.map((name) => {
        const kinds = data.waiting.filter((k) => k.class === name);
        if (!kinds.length) return null;
        const count = kinds.reduce((sum, k) => sum + k.count, 0);
        return (
          <div key={name} className="cls">
            <div className="cls-head">
              <h3>
                {t(`tasks.classes.${name}`)}
                <small>{t(`tasks.classLines.${name}`)}</small>
              </h3>
              <span className="cls-count">{t("tasks.jobs", { count })}</span>
            </div>
            <ul className="task-list">
              {kinds.map((k) => {
                const open = shown?.kind === k.kind && shown.class === k.class;
                return (
                  <KindRow
                    key={k.kind}
                    waiting={k}
                    jobs={open && data.kind?.kind === k.kind && data.kind.class === k.class ? data.kind : null}
                    open={open}
                    onToggle={() => onShow(open ? null : { class: k.class, kind: k.kind })}
                  />
                );
              })}
            </ul>
          </div>
        );
      })}
      {empty.length > 0 && <p className="cls-none">{emptyWords(empty)}</p>}
    </section>
  );
}

/** Why a kind's jobs wait, and the icon that says it. */
function useWhy(k: KindWaiting): [IconName, string] {
  const { t } = useTranslation("activity");
  if (k.paused) {
    const since = when(k.paused.since);
    return [
      "pause",
      k.paused.by ? t("tasks.pausedBy", { name: k.paused.by, when: since }) : t("tasks.pausedSince", { when: since }),
    ];
  }
  switch (k.why) {
    case "not_run":
      return ["alert", t("tasks.why.not_run")];
    case "later":
      return ["clock", k.until ? t("tasks.why.later", { time: timeOf(new Date(k.until)) }) : t("tasks.why.laterSoon")];
    case "playback":
      return ["pause", t("tasks.why.playback")];
    case "quiet":
      return ["clock", t("tasks.why.quiet")];
    case "turn":
      return [
        "clock",
        k.resource && k.resource !== k.kind
          ? t("tasks.why.turnFor", { what: resourceWords(k.resource) })
          : t("tasks.why.turn"),
      ];
    default:
      return ["clock", t("tasks.why.ready")];
  }
}

function KindRow(props: { waiting: KindWaiting; jobs: Jobs["kind"]; open: boolean; onToggle: () => void }) {
  const { waiting: k } = props;
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useQueueChange();
  const name = kindName(k.kind);
  const [icon, why] = useWhy(k);
  const listId = `jobs-${k.class}-${k.kind.replace(/[^a-z0-9]/gi, "-")}`;
  const pause = useMutation({
    mutationFn: (paused: boolean) =>
      call(
        paused
          ? api.POST("/api/v1/jobs/kinds/{kind}/resume", { params: { path: { kind: k.kind } } })
          : api.POST("/api/v1/jobs/kinds/{kind}/pause", { params: { path: { kind: k.kind } } }),
      ),
    onSuccess: (_, paused) => {
      say(paused ? t("tasks.resumedSaid", { kind: name }) : t("tasks.pausedSaid", { kind: name }));
      changed();
    },
  });
  return (
    <li className={k.paused ? "task is-paused" : "task"}>
      <span className="task-name">
        <strong>
          {name}
          {k.paused && <span className="act-pill">{t("tasks.pausedPill")}</span>}
        </strong>
        <small>{t("tasks.waitingCount", { count: k.count })}</small>
      </span>
      <span className="task-why">
        <Icon name={icon} />
        <span>{why}</span>
      </span>
      <span className="task-act">
        <button
          type="button"
          className="act-button"
          aria-expanded={props.open}
          aria-controls={listId}
          onClick={props.onToggle}
        >
          {t("tasks.jobsButton")}
        </button>
        {/* A kind no part of this server runs can't be paused; one paused can still be resumed. */}
        {(k.paused || k.why !== "not_run") && (
          <Button
            kind={k.paused ? "secondary" : "quiet"}
            className="act-small"
            busy={pause.isPending && " "}
            onClick={() => pause.mutate(!!k.paused)}
          >
            {k.paused ? t("tasks.resume") : t("tasks.pause")}
          </Button>
        )}
      </span>
      {pause.error && <Problem error={pause.error} className="task-wide" />}
      <div id={listId} className="task-wide" hidden={!props.open}>
        {props.open &&
          (props.jobs ? (
            <>
              <ul className="jobs">
                {props.jobs.items.map((job, n) => (
                  <JobRow key={job.id} job={job} first={n === 0} kind={name} paused={!!k.paused} />
                ))}
              </ul>
              {props.jobs.total > props.jobs.items.length && (
                <p className="jobs-more">{t("tasks.more", { count: props.jobs.total - props.jobs.items.length })}</p>
              )}
            </>
          ) : (
            <Spinner className="m-2 size-4" />
          ))}
      </div>
    </li>
  );
}

/** A job in line; under a paused kind, one waiting out a failure says why and when it tries next. */
function JobRow({ job, first, kind, paused }: { job: Job; first: boolean; kind: string; paused: boolean }) {
  const { t } = useTranslation("activity");
  const what = subjectWords(job.subject) || kind;
  const failed = job.attempts > 0;
  return (
    <li>
      <span className="j-sub">
        <b>{what}</b>
        <small>
          {failed
            ? [
                job.error,
                job.next ? t("tasks.retryNext", { attempt: job.attempts + 1, time: timeOf(new Date(job.next)) }) : null,
              ]
                .filter(Boolean)
                .join(" ")
            : first && !paused
              ? t("tasks.next")
              : t("tasks.queued", { when: when(job.queued) })}
        </small>
      </span>
      <span className="task-act">
        {/* Paused, nothing of the kind runs until it's resumed: Run now would say what isn't so. */}
        {!paused && <RunNowButton id={job.id} label={t("tasks.runNowLabel", { what })} />}
        <CancelButton id={job.id} jobKind={job.kind} kind={kind} what={what} />
      </span>
    </li>
  );
}

function RunNowButton({ id, label, words }: { id: string; label: string; words?: string }) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useQueueChange();
  const run = useMutation({
    mutationFn: () => call(api.POST("/api/v1/jobs/{id}/run-now", { params: { path: { id } } })),
    onSuccess: () => {
      say(t("tasks.runsNextSaid"));
      changed();
    },
    onError: (error) => say(error.message),
  });
  return (
    <button
      type="button"
      className="act-button"
      aria-label={run.isSuccess ? undefined : label}
      aria-disabled={run.isPending || run.isSuccess}
      onClick={() => !run.isPending && !run.isSuccess && run.mutate()}
    >
      {run.isSuccess ? t("tasks.runsNext") : (words ?? t("tasks.runNow"))}
    </button>
  );
}

/** Cancel, or for the move from Plex, Open: it's stopped where it's run (DESIGN.md#moving-in), whether running, waiting or retrying. */
function CancelButton(props: { id: string; jobKind: string; kind: string; what: string; running?: boolean }) {
  const { t } = useTranslation("activity");
  if (props.jobKind === MOVING_IN) {
    return (
      <Link
        className="act-button no-underline"
        to="/settings/moving-in"
        aria-label={t("tasks.openLabel", { what: props.kind })}
      >
        {t("tasks.open")}
      </Link>
    );
  }
  return <CancelJob {...props} />;
}

/** Cancel; on a job running, it asks once more (Yes, cancel), as the work done is lost. */
function CancelJob({ id, kind, what, running }: { id: string; kind: string; what: string; running?: boolean }) {
  const { t } = useTranslation("activity");
  const say = useSay();
  const changed = useQueueChange();
  const [armed, setArmed] = useState(false);
  const cancel = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/jobs/{id}", { params: { path: { id } } })),
    onSuccess: () => {
      say(t("tasks.canceledSaid"));
      changed();
    },
    onError: (error) => say(error.message),
  });
  return (
    <button
      type="button"
      className="act-button"
      aria-label={armed ? undefined : t("tasks.cancelLabel", { kind, what })}
      aria-disabled={cancel.isPending}
      onClick={() => {
        if (cancel.isPending) return;
        if (running && !armed) {
          setArmed(true);
          say(t("tasks.cancelRunning"));
          return;
        }
        cancel.mutate();
      }}
    >
      {armed ? t("tasks.yesCancel") : t("tasks.cancel")}
    </button>
  );
}

function Retrying({ data }: { data: Jobs }) {
  const { t } = useTranslation("activity");
  return (
    <section className="tasks-sec" aria-labelledby="t-retry">
      <h2 id="t-retry">
        {t("tasks.retrying")} <small>{data.retrying_total}</small>
      </h2>
      <p className="sec-line">{t("tasks.retryLine")}</p>
      <ul className="task-list">
        {data.retrying.map((job) => {
          const kind = kindName(job.kind);
          const what = subjectWords(job.subject);
          return (
            <li key={job.id} className="task">
              <span className="task-name">
                <strong>{kind}</strong>
                {what && <small>{what}</small>}
              </span>
              <span className="task-why">
                <Icon name="refresh" />
                <span>
                  {job.error && <>{job.error} </>}
                  {job.next && t("tasks.retryNext", { attempt: job.attempts + 1, time: timeOf(new Date(job.next)) })}
                </span>
              </span>
              <span className="task-act">
                <RunNowButton
                  id={job.id}
                  label={t("tasks.runNowLabel", { what: what || kind })}
                  words={t("tasks.retryNow")}
                />
                <CancelButton id={job.id} jobKind={job.kind} kind={kind} what={what || kind} />
              </span>
            </li>
          );
        })}
      </ul>
      {data.retrying_total > data.retrying.length && (
        <p className="jobs-more">{t("tasks.retryMore", { count: data.retrying_total - data.retrying.length })}</p>
      )}
    </section>
  );
}

/**
 * The classes with nothing in them, in one line: "Nothing in Waiting or
 * Live: no one is waiting on work, and nothing has a deadline." (as the
 * mockup has it, when those two are what's empty), "Nothing in Idle:
 * it's empty."
 */
export function emptyWords(empty: readonly ClassName[]): string {
  const classes = orList(empty.map((c) => i18n.t(`activity:tasks.classes.${c}`)));
  if (empty.length === 1) return i18n.t("activity:tasks.emptyClasses.one", { classes });
  const urgent = empty.length === 2 && empty.includes("waiting") && empty.includes("live");
  return i18n.t(urgent ? "activity:tasks.emptyClasses.urgent" : "activity:tasks.emptyClasses.some", { classes });
}

/** When a job comes, by the time of day; "Tomorrow, 3:00 AM" for the next day's. */
export function comingAt(at: Date, now = new Date()): string {
  const tomorrow = new Date(now);
  tomorrow.setDate(now.getDate() + 1);
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  if (sameDay(at, tomorrow)) return i18n.t("activity:tasks.tomorrowAt", { time: timeOf(at) });
  return timeOf(at);
}

function Coming({ data }: { data: Jobs }) {
  const { t } = useTranslation("activity");
  return (
    <section className="tasks-sec" aria-labelledby="t-coming">
      <h2 id="t-coming">{t("tasks.coming")}</h2>
      <ul className="coming">
        {/* Frequent checks for work aren't worth saying: each kind's next real time is. */}
        {data.coming
          .filter((c) => !c.check)
          .map((c) => {
            const what = subjectWords(c.subject);
            return (
              <li key={`${c.kind}-${c.at}-${what}`}>
                <time dateTime={c.at}>{comingAt(new Date(c.at))}</time>
                <span>{what ? `${kindName(c.kind)}: ${what}` : kindName(c.kind)}</span>
              </li>
            );
          })}
      </ul>
    </section>
  );
}
