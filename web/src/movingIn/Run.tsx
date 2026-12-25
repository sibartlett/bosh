// The move under way, and how it ended (specs/moving-in.md#progress-and-the-report,
// DESIGN.md#moving-in): Stop in the head; waiting for Plex, or for a fresh
// sign-in after a restart; the steps as a line of marks, the current one
// with what it's doing; stopped, with what stayed; and, once it's done,
// each person's sum, what didn't come over, moving in again, and Undo
// through Backups' restore.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call } from "../api";
import { andList, nameList, count, date, timeOfDay, when } from "../format";
import { AreaHead, useSay } from "../settings/common";
import { t as i18nT } from "../i18n";
import { serverQuery } from "../signin/session";
import { AskFirst, Button, buttonClass, cx, Icon, Notice, Spinner, type IconName } from "../ui";
import {
  area,
  moveQuery,
  type MoveState,
  type PersonProgress,
  type Progress as RunProgress,
  type RunInfo,
} from "./data";
import { SignInButton, WrongAccount } from "./MovingInArea";
import { Avatar, SumItem } from "./Plan";
import {
  careProblem,
  libraryProblem as libraryProblemLine,
  personNotKept,
  needsALook,
  notKeptLines,
  personWhy,
  pinOutcome,
  stepInSentence,
  stepName,
  stoppedWhy,
} from "./words";

/** A time as Moving in says it: "today at 3:12 PM", "Nov 23". */
function at(ms: number): string {
  return when(new Date(ms).toISOString());
}

/** "November 23, 3:12 to 3:58 PM", for a run's start and end. */
export function span(started: number, ended: number | null | undefined): string {
  const day = date(started, { month: "long", day: "numeric" });
  const from = timeOfDay(started);
  if (!ended) return `${day}, ${from}`;
  const to = timeOfDay(ended);
  return `${day}, ${from}–${to}`;
}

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

/** The steps done of all, and the index of the one it's on. */
function stepsDone(run: RunInfo, state: MoveState["state"]): number {
  if (state === "finished") return run.steps.length;
  return Math.max(0, run.steps.indexOf(run.step));
}

export function Progress({ move, flash }: { move: MoveState; flash: ReactNode }) {
  const { t } = useTranslation("movingIn");
  const run = move.run!;
  const stopped = move.state === "stopped";
  const server = useQuery(serverQuery);
  const done = stepsDone(run, move.state);
  const total = run.steps.length;
  const [asking, setAsking] = useState(false);
  const client = useQueryClient();
  const say = useSay();
  const stop = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/moving-in/plex")),
    onSuccess: async () => {
      setAsking(false);
      say(t("run.stoppedSaid"));
      await client.invalidateQueries({ queryKey: moveQuery.queryKey });
    },
  });
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="moving-in"
        title={stopped ? t("run.stoppedTitle") : t("run.title")}
        action={
          !stopped && (
            <Button kind="secondary" icon="pause" onClick={() => setAsking(true)}>
              {t("run.stop")}
            </Button>
          )
        }
      />
      {flash}
      {move.state === "needs_sign_in" && move.wrong_account && <WrongAccount name={run.server_name} after="resume" />}
      {move.state === "needs_sign_in" && !move.wrong_account && (
        <Notice
          tone="trouble"
          icon="key"
          title={t("run.signInTitle")}
          className="max-w-[52rem]"
          action={
            <div className="flex flex-wrap gap-3">
              <SignInButton after="resume" />
            </div>
          }
        >
          {t("run.signInLine")}
        </Notice>
      )}
      {move.state === "waiting_for_plex" && (
        <Notice tone="trouble" icon="offline" title={t("run.waitingTitle")} className="max-w-[52rem]">
          {t("run.waitingLine")}
        </Notice>
      )}
      {stopped && (
        <Notice
          tone="trouble"
          icon="pause"
          title={stoppedWhy(run.why, run.ended ? at(run.ended) : "")}
          className="max-w-[52rem]"
          action={
            <div className="flex flex-wrap gap-3">
              <MoveAgainButton move={move} />
              {move.report && (
                <Link className={buttonClass("quiet")} to={`${area}/report`}>
                  {t("run.seeReport")}
                </Link>
              )}
            </div>
          }
        >
          {run.why === "backup_failed" ? t("run.nothingCame") : t("run.whatStays", { what: cameSoFar(run, done) })}
        </Notice>
      )}
      <div className="flex max-w-[52rem] flex-col gap-2">
        <p className="text-base">
          <strong className="font-semibold">
            {t("run.fromTo", { from: run.server_name, to: server.data?.name ?? t("run.thisServer") })}
          </strong>{" "}
          <span className="text-ink-soft">
            {t(run.kind === "catch_up" ? "run.startedCatchUp" : "run.started", { when: at(run.started) })}{" "}
            {!stopped && t("run.keepsPlaying")}
          </span>
        </p>
        <progress
          className="scan-bar"
          max={total}
          value={stopped ? done : done + 0.5}
          aria-label={t("run.barLabel", { done, all: total })}
        />
        <p className="text-sm text-ink-soft tabular-nums">{t("run.count", { done, all: total })}</p>
      </div>
      <ol className="flex max-w-[52rem] flex-col" aria-label={t("run.stepsLabel")}>
        {run.steps.map((step, n) => {
          const state =
            n < done ? "done" : n === done ? (stopped ? "stopped" : move.state === "running" ? "now" : "held") : "next";
          return (
            <StepRow key={step} step={step} state={state} run={run} move={move} last={n === run.steps.length - 1} />
          );
        })}
      </ol>
      <CareProblems care={run.progress.care} people={run.progress.people} />
      {stopped && <UndoSection move={move} />}
      {asking && (
        <AskFirst
          title={t("run.stopAsk")}
          confirm={t("run.stopConfirm")}
          kind="primary"
          busy={stop.isPending && t("run.stopping")}
          error={stop.error}
          onConfirm={() => stop.mutate()}
          onCancel={() => setAsking(false)}
        >
          <p>{t("run.stopLine")}</p>
        </AskFirst>
      )}
    </div>
  );
}

/** What came over before a stop, in words. */
function cameSoFar(run: RunInfo, done: number): string {
  const steps = run.steps.slice(0, done).filter((s) => s !== "report");
  return steps.length ? andList(steps.map(stepInSentence)) : stepInSentence("nothing");
}

type StepState = "done" | "now" | "held" | "stopped" | "next";

function StepRow({
  step,
  state,
  run,
  move,
  last,
}: {
  step: string;
  state: StepState;
  run: RunInfo;
  move: MoveState;
  last: boolean;
}) {
  const { t } = useTranslation("movingIn");
  const icons: Record<StepState, ReactNode> = {
    done: <Icon name="check" className="size-4 stroke-[2.4]" />,
    now: <Spinner className="size-4" />,
    held: <Icon name={move.state === "waiting_for_plex" ? "offline" : "key"} className="size-4" />,
    stopped: <Icon name="pause" className="size-4" />,
    next: <Icon name="clock" className="size-4" />,
  };
  const current = state === "now" || state === "held";
  return (
    <li className="relative flex gap-4 pb-5" aria-current={current ? "step" : undefined}>
      {!last && <span className="absolute top-8 bottom-0 left-[15px] w-px bg-line" aria-hidden="true" />}
      <span
        className={cx(
          "relative grid size-8 shrink-0 place-items-center rounded-full",
          state === "done" && "bg-tint text-primary-strong",
          state === "now" && "bg-primary text-on-night",
          state === "held" && "border-2 border-primary bg-raised text-primary-strong",
          state === "stopped" && "bg-well text-ink",
          state === "next" && "bg-well text-muted",
        )}
      >
        {icons[state]}
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1.5 pt-1">
        <h3 className={cx("font-sans text-base", state === "next" ? "text-ink-soft" : "font-semibold text-ink")}>
          {stepName(step)}
          <span className="sr-only">{t(`run.marks.${state}`)}</span>
        </h3>
        {state === "done" && <p className="text-sm text-ink-soft">{broughtLine(step, run.progress, run.kind)}</p>}
        {state === "now" && <NowDetail step={step} run={run} />}
        {state === "held" && (
          <p className="text-sm text-ink-soft">
            {move.state === "waiting_for_plex" ? t("run.heldPlex") : t("run.heldSignIn")}
          </p>
        )}
        {state === "stopped" && <p className="text-sm text-ink-soft">{t("run.stoppedHere")}</p>}
      </div>
    </li>
  );
}

function sumPeople(progress: RunProgress) {
  const people = progress.people.filter((p) => p.state !== "left_out");
  return {
    people,
    watched: people.reduce((n, p) => n + p.watched, 0),
    resume: people.reduce((n, p) => n + p.resume_points, 0),
    ratings: people.reduce((n, p) => n + p.ratings, 0),
  };
}

/** What a finished step brought, in a line. */
function broughtLine(step: string, progress: RunProgress, kind: string): string {
  const care = progress.care;
  const L = (key: string, values: Record<string, unknown> = {}) =>
    i18nT(`movingIn:brought.${key}` as "movingIn:brought.other", values);
  switch (step) {
    case "backup":
      return L(kind === "catch_up" ? "backupCatchUp" : "backup");
    case "libraries": {
      const made = progress.libraries.filter((l) => l.made).map((l) => l.title);
      return made.length ? L("librariesMade", { list: nameList(made) }) : L("librariesHere");
    }
    case "people": {
      const names = progress.people
        .filter((p) => p.state !== "left_out" && (p.profile || p.account))
        .map((p) => p.name);
      return names.length ? L("people", { list: nameList(names) }) : L("nobody");
    }
    case "reading": {
      const s = sumPeople(progress);
      return L("reading", { watched: count(s.watched), resume: count(s.resume), ratings: count(s.ratings) });
    }
    case "finding":
      return L("finding", { found: count(progress.titles.found), read: count(progress.titles.read) });
    case "plays": {
      // A completed history import records a count even when it found no plays.
      const plays = progress.steps.find((s) => s.step === step);
      if (plays?.ended != null && plays.brought?.plays == null) return i18nT("movingIn:report.notChosen");
      const n = progress.people.reduce((sum, p) => sum + p.plays, 0);
      return L("plays", { count: n, n: count(n) });
    }
    case "collections": {
      const n = care.collections.filter((c) => c.how !== "not_made" && c.how !== "removed_here").length;
      return L("collections", { count: n, n: count(n) });
    }
    case "playlists": {
      const n = care.playlists.filter((c) => c.how !== "not_made" && c.how !== "removed_here").length;
      return L("playlists", { count: n, n: count(n) });
    }
    case "edits":
      return L("edits", {
        count: care.edits.fields,
        fields: count(care.edits.fields),
        works: count(care.edits.works),
        labeled: count(care.edits.labeled),
      });
    case "artwork":
      return L("artwork", { count: care.artwork.pictures, n: count(care.artwork.pictures) });
    case "markers":
      return L("markers", { count: care.markers.copies, n: count(care.markers.copies) });
    case "recordings": {
      const made = care.recording_rules.filter((r) => r.made).length;
      return L("recordings", {
        made: count(made),
        all: count(care.recording_rules.length),
        count: care.recording_rules.length,
      });
    }
    case "report":
      return L("report");
    default:
      return L("other");
  }
}

/** What the step it's on is doing now. */
function NowDetail({ step, run }: { step: string; run: RunInfo }) {
  const { t } = useTranslation("movingIn");
  const p = run.progress;
  const box = (children: ReactNode) => (
    <div className="flex flex-col gap-2 rounded-md bg-sunken px-4 py-3 text-sm text-ink-soft">{children}</div>
  );
  if (step === "reading") {
    return box(
      <ul className="flex flex-col gap-2.5">
        {p.people
          .filter((person) => person.state !== "left_out")
          .map((person) => (
            <li key={person.plex_user} className="flex items-center gap-3">
              <Avatar name={person.name} small />
              <span className="flex min-w-0 flex-1 flex-col">
                <strong className="flex items-center gap-1.5 font-semibold text-ink">
                  {person.name}
                  {person.state === "read" && <Icon name="check" className="size-4 text-primary" />}
                </strong>
                <small>{personNow(person)}</small>
              </span>
            </li>
          ))}
      </ul>,
    );
  }
  if (step === "finding") {
    return box(
      <>
        <p>{t("now.finding", { found: count(p.titles.found), read: count(p.titles.read) })}</p>
        <progress
          className="scan-bar"
          max={Math.max(1, p.titles.read)}
          value={p.titles.found}
          aria-label={t("now.findingLabel")}
        />
        {p.waiting === "files" && <p>{t("now.waitingFiles")}</p>}
      </>,
    );
  }
  if (step === "libraries") {
    const making = p.libraries.filter((l) => l.made).map((l) => l.title);
    return box(<p>{making.length ? t("now.libraries", { list: nameList(making) }) : t("now.librariesHere")}</p>);
  }
  if (step === "backup") return box(<p>{t(run.kind === "catch_up" ? "now.backupCatchUp" : "now.backup")}</p>);
  const so = broughtLine(step, p, run.kind);
  return box(<p>{t("now.soFar", { what: so })}</p>);
}

function personNow(person: PersonProgress): string {
  switch (person.state) {
    case "read":
      return i18nT("movingIn:now.personRead", {
        watched: count(person.watched),
        resume: count(person.resume_points),
        ratings: count(person.ratings),
      });
    case "reading":
      return i18nT("movingIn:now.personReading", { name: person.name });
    case "incomplete":
      return personWhy(person.why ?? "", person.name);
    default:
      return i18nT("movingIn:now.personNext");
  }
}

// When it ends -----------------------------------------------------------

/** How many titles a collection, and a playlist, holds. */
const COLLECTION_HOLDS = 10_000;
const PLAYLIST_HOLDS = 5_000;

type Lists = Pick<RunProgress["care"], "collections" | "playlists">;

/** The collections and playlists Plex wouldn't give the titles of, or with no room for all of them. */
const shortLists = (care: Lists) =>
  [...care.collections, ...care.playlists].filter(
    (c) =>
      c.problem === "plex_unreadable" ||
      c.problem === "catalog.collections.tooManyWorks" ||
      c.problem === "catalog.playlists.tooManyEntries",
  );

/** Whether Plex's collection or playlist came as a list, or not at all, beside those CareProblems names. */
export const cameOtherwise = (c: Pick<RunProgress["care"]["playlists"][number], "how" | "problem">) =>
  c.how === "as_listed" || (c.how === "not_made" && c.problem !== "plex_unreadable");

/** Problems shared by progress, the finished move and its report. A playlist is named with whose it is, as
 *  several people may have one of the same name. */
export function CareProblems({
  care,
  people,
}: {
  care: Lists & Pick<RunProgress["care"], "problems">;
  people: readonly { plex_user: string; name: string }[];
}) {
  const { t } = useTranslation("movingIn");
  const short = shortLists(care);
  if (!short.length && !care.problems?.length) return null;
  const line = (c: (typeof short)[number]) => {
    const title = c.title;
    const name = "plex_user" in c ? people.find((p) => p.plex_user === c.plex_user)?.name : undefined;
    if (c.problem === "plex_unreadable")
      return name ? t("report.cols.unreadableOf", { name, title }) : t("report.cols.unreadable", { title });
    if (!("plex_user" in c)) return t("report.cols.full", { title, n: count(COLLECTION_HOLDS) });
    const n = count(PLAYLIST_HOLDS);
    return name ? t("report.cols.fullPlaylistOf", { name, title, n }) : t("report.cols.fullPlaylist", { title, n });
  };
  return (
    <ul className="flex max-w-[52rem] flex-col gap-3">
      {short.map((c) => (
        <SumItem key={"plex_user" in c ? `${c.plex_user} ${c.plex_key}` : c.plex_key} icon="stack" caution>
          {line(c)}
        </SumItem>
      ))}
      {care.problems?.map((code) => (
        <SumItem key={code} icon="alert" caution>
          {careProblem(code)}
        </SumItem>
      ))}
    </ul>
  );
}

function problemsOf(progress: RunProgress) {
  const care = progress.care;
  const people = progress.people.some(
    (p) =>
      p.state !== "left_out" &&
      (p.state === "incomplete" || p.why || (p.not_kept ?? []).some(needsALook) || p.pin === "not_typed"),
  );
  const libraries = progress.libraries.filter((l) => l.problem);
  const asListedCount = [...care.collections, ...care.playlists].filter(cameOtherwise).length;
  const rules = care.recording_rules.filter((r) => !r.made && r.why !== "removed_here");
  // Said by the report whatever was chosen, so Done doesn't say everything came.
  const labelsLost = care.edits.not_kept?.labels ?? 0;
  // A move that ended before matches came over says nothing of them.
  const matchesLost = (care.matches?.not_kept ?? []).reduce((sum, lost) => sum + lost.count, 0);
  const picturesUnread = care.artwork.unreadable;
  const waitingLive = rules.filter((r) => r.why === "live_tv_not_set_up");
  return {
    people,
    libraries,
    notFound: progress.titles.not_found,
    asListedCount,
    rules,
    waitingLive,
    labelsLost,
    matchesLost,
    picturesUnread,
    care: shortLists(care).length > 0 || Boolean(care.problems?.length),
    other:
      libraries.length + asListedCount + rules.length + labelsLost + matchesLost + picturesUnread > 0 ||
      progress.titles.not_found > 0,
  };
}

export function Done({ move, flash }: { move: MoveState; flash: ReactNode }) {
  const { t } = useTranslation("movingIn");
  const run = move.run!;
  const problems = problemsOf(run.progress);
  const any = problems.care || problems.other || problems.people;
  const catchUp = run.kind === "catch_up";
  const people = run.progress.people.filter((p) => p.state !== "left_out");
  const liveChannels = useQuery({
    queryKey: ["live", "channels", "count"],
    queryFn: () => call(api.GET("/api/v1/live/channels")),
    enabled: problems.waitingLive.length > 0,
    retry: false,
  });
  const liveReady = problems.waitingLive.length > 0 && (liveChannels.data?.total ?? 0) > 0;
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" />
      {flash}
      <section
        aria-labelledby="mv-done"
        className={cx("flex max-w-[52rem] items-start gap-4 rounded-lg p-5", any ? "bg-sunken" : "bg-tint-soft")}
      >
        <span
          className={cx(
            "grid size-10 shrink-0 place-items-center rounded-full",
            any ? "bg-caution-soft text-caution" : "bg-primary text-on-night",
          )}
        >
          <Icon name={any ? "alert" : "check"} className="size-5" />
        </span>
        <div className="flex min-w-0 flex-1 flex-col items-start gap-2">
          <h2 id="mv-done" className="font-display text-subheading">
            {catchUp ? t("done.caughtUp") : any ? t("done.butFew") : t("done.title")}
          </h2>
          <p className="text-base text-ink-soft">
            {t("done.when", { name: run.server_name, span: span(run.started, run.ended) })}{" "}
            {any ? t("done.mostCame") : t("done.allCame")}
          </p>
          {move.report && (
            <Link className={buttonClass("secondary")} to={`${area}/report`}>
              {t("done.seeAll")}
            </Link>
          )}
        </div>
      </section>
      {liveReady && (
        <Notice
          tone="good"
          icon="record"
          title={t("done.liveReadyTitle", {
            count: problems.waitingLive.length,
            n: count(problems.waitingLive.length),
          })}
          className="max-w-[52rem]"
          action={<MoveAgainButton move={move} kind="secondary" />}
        >
          {t("done.liveReadyLine")}
        </Notice>
      )}
      {people.length > 0 && (
        <section aria-labelledby="mv-people" className="flex max-w-[52rem] flex-col gap-4 border-t border-line pt-6">
          <h2 id="mv-people" className="font-display text-subheading">
            {t("done.eachPerson")}
          </h2>
          <ul className="grid gap-3 wide:grid-cols-2">
            {people.map((person) => (
              <PersonSum key={person.plex_user} person={person} />
            ))}
          </ul>
        </section>
      )}
      <CareProblems care={run.progress.care} people={run.progress.people} />
      {problems.other && (
        <section aria-labelledby="mv-left" className="flex max-w-[52rem] flex-col gap-4 border-t border-line pt-6">
          <h2 id="mv-left" className="font-display text-subheading">
            {t("done.didntCome")}
          </h2>
          <ul className="flex flex-col gap-3">
            {problems.notFound > 0 && (
              <SumItem icon="movie" caution>
                <Trans
                  t={t}
                  i18nKey="done.notFound"
                  count={problems.notFound}
                  values={{ n: count(problems.notFound) }}
                  components={{ strong: <strong className="font-semibold" /> }}
                />{" "}
                <Link to={`${area}/report#mv-r-libs`} className="font-semibold">
                  {t("done.seeWhich")}
                </Link>
              </SumItem>
            )}
            {problems.libraries.map((l) => (
              <SumItem key={l.section} icon="folder" caution>
                {libraryProblemLine(l.problem!, l.title)}
              </SumItem>
            ))}
            {problems.asListedCount > 0 && (
              <SumItem icon="stack" caution>
                {t("done.asListed", {
                  count: problems.asListedCount,
                  n: count(problems.asListedCount),
                })}{" "}
                <Link to={`${area}/report#mv-r-cols`} className="font-semibold">
                  {t("done.seeThem")}
                </Link>
              </SumItem>
            )}
            {problems.labelsLost > 0 && (
              <SumItem icon="tag" caution>
                {t("done.labelsLost", { count: problems.labelsLost, n: count(problems.labelsLost) })}{" "}
                <Link to={`${area}/report#mv-r-edits`} className="font-semibold">
                  {t("done.seeThem")}
                </Link>
              </SumItem>
            )}
            {problems.matchesLost > 0 && (
              <SumItem icon="match" caution>
                {t("done.matchesLost", { count: problems.matchesLost, n: count(problems.matchesLost) })}{" "}
                <Link to={`${area}/report#mv-r-edits`} className="font-semibold">
                  {t("done.seeThem")}
                </Link>
              </SumItem>
            )}
            {problems.picturesUnread > 0 && (
              <SumItem icon="image" caution>
                {t("done.picturesUnread", { count: problems.picturesUnread, n: count(problems.picturesUnread) })}{" "}
                <Link to={`${area}/report#mv-r-edits`} className="font-semibold">
                  {t("done.seeThem")}
                </Link>
              </SumItem>
            )}
            {problems.rules.length > 0 && (
              <SumItem icon="record" caution>
                {problems.waitingLive.length === problems.rules.length
                  ? t("done.rulesWaitLive", { count: problems.rules.length, n: count(problems.rules.length) })
                  : t("done.rulesWait", { count: problems.rules.length, n: count(problems.rules.length) })}{" "}
                <Link to={`${area}/report#mv-r-rules`} className="font-semibold">
                  {t("done.seeThem")}
                </Link>
              </SumItem>
            )}
          </ul>
        </section>
      )}
      <section
        aria-labelledby="mv-again"
        className="flex max-w-[52rem] flex-col items-start gap-3 border-t border-line pt-6"
      >
        <h2 id="mv-again" className="font-display text-subheading">
          {t("done.stillUsing")}
        </h2>
        <p className="text-base text-ink-soft">{any ? t("done.againLineProblems") : t("done.againLine")}</p>
        <MoveAgainButton move={move} />
      </section>
      <UndoSection move={move} />
    </div>
  );
}

function PersonSum({ person }: { person: PersonProgress }) {
  const { t } = useTranslation("movingIn");
  const look = person.state === "incomplete" || Boolean(person.why) || person.pin === "not_typed";
  return (
    <li
      className={cx(
        "flex items-start gap-3 rounded-lg border bg-raised p-4",
        look ? "border-[color-mix(in_srgb,var(--color-caution)_45%,var(--color-line))]" : "border-line",
      )}
    >
      <Avatar name={person.name} />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <h3 className="font-sans text-md font-semibold">
          {person.name}
          {person.becomes === "account" && (
            <small className="ml-2 text-sm font-normal text-muted">{t("done.anAccount")}</small>
          )}
        </h3>
        <p className="text-sm text-ink-soft">
          {t("done.facts", {
            watched: count(person.watched),
            resume: count(person.resume_points),
            ratings: count(person.ratings),
            playlists: count(person.playlists),
            count: person.playlists,
          })}
        </p>
        {person.why && (
          <p className="flex items-start gap-1.5 text-sm">
            <Icon name="alert" className="mt-px size-4 shrink-0 text-caution" />
            <span>{personWhy(person.why, person.name)}</span>
          </p>
        )}
        {person.pin === "not_typed" && !person.why && (
          <p className="flex items-start gap-1.5 text-sm">
            <Icon name="alert" className="mt-px size-4 shrink-0 text-caution" />
            <span>{pinOutcome("not_typed", person.name)}</span>
          </p>
        )}
        {person.password_needed && (
          <p className="flex items-start gap-1.5 text-sm">
            <Icon name="key" className="mt-px size-4 shrink-0 text-muted" />
            <span>
              <Trans
                t={t}
                i18nKey="done.passwordNeeded"
                values={{ name: person.name }}
                components={{ users: <Link to="/settings/users" className="tap-line font-semibold" /> }}
              />
            </span>
          </p>
        )}
        {notKeptLines(person.not_kept).map((code) => (
          <p key={code} className="flex items-start gap-1.5 text-sm">
            <Icon
              name={code.includes("librar") ? "folder" : "alert"}
              className={cx("mt-px size-4 shrink-0", needsALook(code) ? "text-caution" : "text-muted")}
            />
            <span>{personNotKept(code, person.name)}</span>
          </p>
        ))}
      </div>
    </li>
  );
}

/** Undo the move (or the catch-up): Backups' restore of the backup made first. */
function UndoSection({ move }: { move: MoveState }) {
  const { t } = useTranslation("movingIn");
  const navigate = useNavigate();
  const undo = move.undo;
  if (!undo) return null;
  const catchUp = undo.run_kind === "catch_up";
  const icon: IconName = "undo";
  return (
    <section
      aria-labelledby="mv-undo"
      className="flex max-w-[52rem] flex-col items-start gap-3 border-t border-line pt-6"
    >
      <h2 id="mv-undo" className="font-display text-subheading">
        {catchUp ? t("undo.catchUpTitle") : t("undo.title")}
      </h2>
      <p className="text-base text-ink-soft">
        {catchUp ? t("undo.catchUpLine", { when: at(undo.started) }) : t("undo.line", { when: at(undo.started) })}
      </p>
      <Button
        kind="danger"
        icon={icon}
        onClick={() => navigate("/settings/backups", { state: { restore: undo.backup } })}
      >
        {catchUp ? t("undo.catchUpButton") : t("undo.button")}
      </Button>
    </section>
  );
}
