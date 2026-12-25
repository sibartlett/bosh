// First-run setup (specs/web.md#first-run-setup; mockups/web/signin.html):
// the setup code and the owner's account while the server has none, or a
// backup restored in its place (or a hand-copied one's keys); then,
// signed in as the owner, Your server, How to start, Libraries (or Your
// Plex server, bringing one over) and Playback, each skippable but the
// last, in any order from the step list; then a moment to arrive. Loaded
// on demand: it's seen once.
import { useTranslation } from "react-i18next";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState, type ReactNode } from "react";
import { Navigate, Route, Routes, useLocation, useNavigate, useParams } from "react-router";
import { isAdmin, type Me } from "../api";
import { andList } from "../format";
import { t } from "../i18n";
import { Announcer, useSay } from "../settings/common";
import { Door } from "../signin/Door";
import { useDropped } from "../shell/Dropped";
import { endedState, meQuery, setupQuery, signedOut } from "../signin/session";
import { Button, Notice, Problem, Spinner, WindowTitle } from "../ui";
import { FirstAccount } from "./FirstAccount";
import { LibrariesStep } from "./LibrariesStep";
import { PlaybackStep } from "./PlaybackStep";
import { PlexStep } from "./PlexStep";
import { RestoreAtStart } from "./RestoreAtStart";
import { Ready } from "./Ready";
import { ServerStep } from "./ServerStep";
import { StartStep } from "./StartStep";
import { Steps } from "./Steps";
import { UnlockKeys } from "./UnlockKeys";
import {
  finishLater,
  fresh,
  isLaterStep,
  pathOf,
  startedHere,
  stepIndex,
  stepInSentence,
  stepLater,
  stepName,
  setupProgressQuery,
  useProgress,
  type ChangeProgress,
  type LaterStep,
  type Progress,
} from "./progress";

export default function SetupPage() {
  return (
    <Announcer>
      <Setup />
    </Announcer>
  );
}

function Setup() {
  const setup = useQuery(setupQuery);
  const me = useQuery({ ...meQuery, enabled: setup.data?.needed === false });
  if (setup.error && !setup.data) return <Trouble error={setup.error} retry={() => void setup.refetch()} />;
  if (!setup.data) return <Waiting />;
  // Started from a backup copied into place: its keys come before anything else.
  if (setup.data.keys_needed) return <UnlockKeys />;
  if (setup.data.needed)
    return (
      <Routes>
        <Route index element={<FirstAccount />} />
        <Route path="restore" element={<RestoreAtStart />} />
        <Route path="*" element={<Navigate to="/setup" replace />} />
      </Routes>
    );
  if (signedOut(me.error)) return <Navigate to="/sign-in" replace state={endedState(me)} />;
  if (me.error && !me.data) return <Trouble error={me.error} retry={() => void me.refetch()} />;
  if (!me.data) return <Waiting />;
  // Setup's later steps are the server's settings: for administrators.
  if (!isAdmin(me.data)) return <Navigate to="/" replace />;
  // By profile: another tab may switch, to another administrator.
  return <AfterAccount key={me.data.profile.id} me={me.data} />;
}

function AfterAccount({ me }: { me: Me }) {
  const [progress, change] = useProgress();
  const loading = useQuery(setupProgressQuery);
  if (loading.error && !loading.data) return <Trouble error={loading.error} retry={() => void loading.refetch()} />;
  if (!progress) return <Waiting />;
  return (
    <Routes>
      <Route index element={<Resume progress={progress} account={me.account.id} />} />
      <Route path="ready" element={<Ready />} />
      <Route path=":step" element={<LaterStepPage me={me} progress={progress} change={change} />} />
    </Routes>
  );
}

/** `/setup` once the account exists: where setup was left, or Home when it's done. */
function Resume({ progress, account }: { progress: Progress | null; account: string }) {
  if (!progress || progress.finished) return <Navigate to="/" replace />;
  // Coming back means carrying on: no longer finishing later.
  finishLater(false);
  // The account just made here passes this way to its first step: that's
  // carrying on, not coming back.
  const resumed = !startedHere(account);
  return <Navigate to={`/setup/${progress.at}`} replace state={resumed ? { resumed: true } : null} />;
}

export type StepProps = {
  me: Me;
  progress: Progress;
  /** What the step says first: a change another tab's switch dropped, welcome back, or the step skipped before it. */
  notice: ReactNode;
  /** Submitted: on to the next step, or the end. */
  next: () => void;
  /** Skipped: on to the next step. */
  skip: () => void;
  /** Left skipped without saying so, where the person chose another button (Finish setup, with nothing to confirm). */
  leave: () => void;
  /** How to start, chosen: bringing a Plex server over, or starting fresh. */
  choose: (plex: boolean) => void;
};

function LaterStepPage(props: { me: Me; progress: Progress | null; change: ChangeProgress }) {
  const { t } = useTranslation(["common", "setup"]);
  const { step } = useParams();
  const { change } = props;
  const navigate = useNavigate();
  const location = useLocation();
  const say = useSay();
  const dropped = useDropped("mt-6");
  const id = isLaterStep(step) ? step : null;
  const progress = props.progress ?? fresh;
  // Opened when setup was already finished: the steps live in Settings.
  // Not when it finishes here, on the way to its end.
  const [opened] = useState(() => props.progress !== null && !props.progress.finished);
  // Coming back: welcomed on the step it resumed at, once; the history
  // entry forgets it, so a reload doesn't say it again.
  const resumed = (location.state as { resumed?: boolean } | null)?.resumed === true;
  const [welcome, setWelcome] = useState<LaterStep | null>(() => (resumed ? id : null));
  useEffect(() => {
    if (resumed) navigate(location.pathname, { replace: true, state: null });
  }, [resumed, navigate, location.pathname]);
  useEffect(() => {
    if (welcome && id !== welcome) setWelcome(null);
  }, [id, welcome]);
  // Where coming back resumes: kept as a step opens. Not as the progress
  // changes: Continue names the next step a moment before that one opens,
  // and the step just done isn't where to come back to.
  useEffect(() => {
    if (opened && id) change((was) => (was.finished || was.at === id ? was : { ...was, at: id }));
  }, [opened, id, change]);
  if (!id) return <Navigate to="/setup" replace />;
  if (!opened) return <Navigate to="/" replace />;
  const path = pathOf(progress);
  // Libraries and Your Plex server take each other's place: the other path's is this one's.
  if (!path.includes(id)) return <Navigate to={`/setup/${id === "plex" ? "libraries" : "plex"}`} replace />;

  const following = path[path.indexOf(id) + 1];
  // The last step's own change finishes setup: saved apart, a page closed in between would bring setup back.
  const further = following ? { at: following } : { at: id, finished: true };
  const onward = () => {
    if (following) navigate(`/setup/${following}`);
    else navigate("/setup/ready", { replace: true });
  };
  const next = () => {
    change(
      (was) => ({
        ...was,
        done: was.done.includes(id) ? was.done : [...was.done, id],
        skipped: was.skipped.filter((s) => s !== id),
        lastSkipped: was.lastSkipped === id ? undefined : was.lastSkipped,
        ...further,
      }),
      [id],
    );
    onward();
  };
  const skipped = (said: boolean) => {
    change(
      (was) => ({
        ...was,
        skipped: was.skipped.includes(id) ? was.skipped : [...was.skipped, id],
        done: was.done.filter((s) => s !== id),
        lastSkipped: id,
        ...further,
      }),
      [id],
    );
    if (said) say(t("setup:skippedStep", { step: stepInSentence(id) }));
    onward();
  };
  const skip = () => skipped(true);
  const leave = () => skipped(false);
  const choose = (plex: boolean) => {
    const to = plex ? "plex" : "libraries";
    const left = plex ? "libraries" : "plex";
    change(
      (was) => ({
        ...was,
        // The step left out is skipped, never done: the server keeps one or the other.
        done: [...was.done.filter((s) => s !== left && s !== "start"), "start"],
        skipped: [...was.skipped.filter((s) => s !== "start" && s !== to && s !== left), left],
        lastSkipped: undefined,
        at: to,
      }),
      ["start", "libraries", "plex"],
    );
    navigate(`/setup/${to}`);
  };
  const notice = (
    <>
      {dropped}
      {stepNotice(id, progress, welcome === id)}
    </>
  );
  const stepProps: StepProps = { me: props.me, progress, notice, next, skip, leave, choose };
  return (
    <Door side={<Steps at={id} progress={progress} />} appearance steps>
      <WindowTitle title={t("setup:pageTitle", { step: stepName(id) })} />
      {id === "server" ? (
        <ServerStep {...stepProps} />
      ) : id === "start" ? (
        <StartStep {...stepProps} />
      ) : id === "libraries" ? (
        <LibrariesStep {...stepProps} />
      ) : id === "plex" ? (
        <PlexStep {...stepProps} />
      ) : (
        <PlaybackStep {...stepProps} />
      )}
    </Door>
  );
}

/** Shown when setup resumes, and on the step after one that was skipped. */
function stepNotice(id: LaterStep, progress: Progress, resumed: boolean): ReactNode {
  if (resumed) {
    // This step, and those after it not yet done.
    const left = pathOf(progress)
      .filter((s) => s === id || (stepIndex(s, progress) > stepIndex(id, progress) && !progress.done.includes(s)))
      .map(stepInSentence);
    return (
      <Notice tone="good" title={t("setup:welcomeBack")} className="mt-6">
        {t("setup:picksUp", { steps: andList(left) })}
      </Notice>
    );
  }
  const last = progress.lastSkipped;
  if (last && stepIndex(last, progress) === stepIndex(id, progress) - 1) {
    return (
      <Notice tone="trouble" title={t("setup:skippedStep", { step: stepInSentence(last) })} className="mt-6">
        {t("setup:itsIn", { where: stepLater(last) })}
      </Notice>
    );
  }
  return null;
}

/** A step's buttons: the main one, and Skip for now on all but the last. */
export function StepActions(props: { main: string; busy?: string | false; skip?: () => void; children?: ReactNode }) {
  const { t } = useTranslation(["common", "setup"]);
  return (
    <div className="mt-8 flex flex-wrap items-center gap-4 max-wide:gap-2">
      <Button type="submit" kind="primary" busy={props.busy} className="min-h-12 px-6 text-base max-wide:w-full">
        {props.main}
      </Button>
      {props.children}
      {props.skip && (
        <button
          type="button"
          className="cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent max-wide:w-full max-wide:text-center pointer-coarse:min-h-[44px]"
          onClick={props.skip}
        >
          {t("setup:skipForNow")}
        </button>
      )}
    </div>
  );
}

/** A step that can't load what it shows: Skip for now still goes on. */
export function SkipOnly({ skip }: { skip: () => void }) {
  const { t } = useTranslation(["common", "setup"]);
  return (
    <div className="mt-8 flex flex-wrap items-center gap-4">
      <Button kind="secondary" className="min-h-12 rounded-full px-6 text-base max-wide:w-full" onClick={skip}>
        {t("setup:skipForNow")}
      </Button>
    </div>
  );
}

function Waiting() {
  const { t } = useTranslation(["common", "setup"]);
  return (
    <p className="flex min-h-window items-center justify-center gap-3 text-muted" aria-busy="true">
      <Spinner />
      {t("setup:loading")}
    </p>
  );
}

function Trouble({ error, retry }: { error: Error; retry: () => void }) {
  return (
    <Door>
      <div className="w-full max-w-[28rem]">
        <Problem error={error} retry={retry} />
      </div>
    </Door>
  );
}
