// First-run setup (specs/web.md#first-run-setup; mockups/web/signin.html):
// the setup code and the owner's account while the server has none; then,
// signed in as the owner, Your server, Libraries and Playback, each
// skippable but the last, in any order from the step list; then a moment
// to arrive. Loaded on demand: it's seen once.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState, type ReactNode } from "react";
import { Navigate, Route, Routes, useLocation, useNavigate, useParams } from "react-router";
import type { Me } from "../api";
import { isAdmin } from "../shell";
import { Announcer, useSay } from "../settings/common";
import { Door } from "../signin/Door";
import { endedState, meQuery, setupQuery, signedOut } from "../signin/session";
import { Button, Notice, Problem, Spinner } from "../ui";
import { FirstAccount } from "./FirstAccount";
import { LibrariesStep } from "./LibrariesStep";
import { PlaybackStep } from "./PlaybackStep";
import { Ready } from "./Ready";
import { ServerStep } from "./ServerStep";
import { Steps } from "./Steps";
import {
  finishLater,
  fresh,
  isLaterStep,
  laterSteps,
  startedHere,
  stepIndex,
  stepOf,
  useProgress,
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
  if (setup.data.needed)
    return (
      <Routes>
        <Route index element={<FirstAccount />} />
        <Route path="*" element={<Navigate to="/setup" replace />} />
      </Routes>
    );
  if (signedOut(me.error)) return <Navigate to="/sign-in" replace state={endedState(me)} />;
  if (me.error && !me.data) return <Trouble error={me.error} retry={() => void me.refetch()} />;
  if (!me.data) return <Waiting />;
  // Setup's later steps are the server's settings: for administrators.
  if (!isAdmin(me.data)) return <Navigate to="/" replace />;
  return <AfterAccount me={me.data} />;
}

function AfterAccount({ me }: { me: Me }) {
  const [progress, change] = useProgress(me.account.id);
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
  /** What the step says first: welcome back, or the step skipped before it. */
  notice: ReactNode;
  /** Submitted: on to the next step, or the end. */
  next: () => void;
  /** Skipped: on to the next step. */
  skip: () => void;
  /** Left skipped without saying so, where the person chose another button (Finish setup, with nothing to confirm). */
  leave: () => void;
};

function LaterStepPage(props: { me: Me; progress: Progress | null; change: (update: (was: Progress) => Progress) => void }) {
  const { step } = useParams();
  const { change } = props;
  const navigate = useNavigate();
  const location = useLocation();
  const say = useSay();
  const id = isLaterStep(step) ? step : null;
  const progress = props.progress ?? fresh;
  // Opened with no record of setup in this browser (finished in another,
  // or never this account's), or when it was already finished: the steps
  // live in Settings. Not when it finishes here, on the way to its end.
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
  // Where coming back resumes.
  useEffect(() => {
    if (opened && id && props.progress && !props.progress.finished && props.progress.at !== id) change((was) => ({ ...was, at: id }));
  }, [opened, id, props.progress, change]);
  if (!id) return <Navigate to="/setup" replace />;
  if (!opened) return <Navigate to="/" replace />;

  const following = laterSteps[laterSteps.indexOf(id) + 1];
  const onward = () => {
    if (following) navigate(`/setup/${following}`);
    else {
      change((was) => ({ ...was, finished: true }));
      navigate("/setup/ready", { replace: true });
    }
  };
  const next = () => {
    change((was) => ({
      ...was,
      done: was.done.includes(id) ? was.done : [...was.done, id],
      skipped: was.skipped.filter((s) => s !== id),
      lastSkipped: was.lastSkipped === id ? undefined : was.lastSkipped,
      at: following ?? id,
    }));
    onward();
  };
  const skipped = (said: boolean) => {
    change((was) => ({
      ...was,
      skipped: was.skipped.includes(id) ? was.skipped : [...was.skipped, id],
      done: was.done.filter((s) => s !== id),
      lastSkipped: id,
      at: following ?? id,
    }));
    if (said) say(`Skipped ${stepOf(id).name.toLowerCase()}.`);
    onward();
  };
  const skip = () => skipped(true);
  const leave = () => skipped(false);
  const notice = stepNotice(id, progress, welcome === id);
  const stepProps: StepProps = { me: props.me, progress, notice, next, skip, leave };
  return (
    <Door side={<Steps at={id} progress={progress} />} appearance steps>
      <title>{`${stepOf(id).name} · Setup · Bosh`}</title>
      {id === "server" ? <ServerStep {...stepProps} /> : id === "libraries" ? <LibrariesStep {...stepProps} /> : <PlaybackStep {...stepProps} />}
    </Door>
  );
}

/** "a, b and c" */
export function listed(words: string[]): string {
  if (words.length <= 1) return words.join("");
  return `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`;
}

/** Shown when setup resumes, and on the step after one that was skipped. */
function stepNotice(id: LaterStep, progress: Progress, resumed: boolean): ReactNode {
  if (resumed) {
    // This step, and those after it not yet done.
    const left = laterSteps
      .filter((s) => s === id || (stepIndex(s) > stepIndex(id) && !progress.done.includes(s)))
      .map((s) => stepOf(s).name.toLowerCase());
    return (
      <Notice tone="good" title="Welcome back." className="mt-6">
        Setup picks up where you left off, with {listed(left)} still to go.
      </Notice>
    );
  }
  const last = progress.lastSkipped;
  if (last && stepIndex(last) === stepIndex(id) - 1) {
    const step = stepOf(last);
    return (
      <Notice tone="trouble" title={`Skipped ${step.name.toLowerCase()}.`} className="mt-6">
        It's in {step.later} whenever you want it.
      </Notice>
    );
  }
  return null;
}

/** A step's buttons: the main one, and Skip for now on all but the last. */
export function StepActions(props: { main: string; busy?: string | false; skip?: () => void; children?: ReactNode }) {
  return (
    <div className="mt-8 flex flex-wrap items-center gap-4 max-wide:gap-2">
      <Button type="submit" kind="primary" busy={props.busy} className="min-h-12 px-6 text-base max-wide:w-full">
        {props.main}
      </Button>
      {props.children}
      {props.skip && (
        <button
          type="button"
          className="cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent max-wide:w-full max-wide:text-center"
          onClick={props.skip}
        >
          Skip for now
        </button>
      )}
    </div>
  );
}

/** A step that can't load what it shows: Skip for now still goes on. */
export function SkipOnly({ skip }: { skip: () => void }) {
  return (
    <div className="mt-8 flex flex-wrap items-center gap-4">
      <Button kind="secondary" className="min-h-12 rounded-full px-6 text-base max-wide:w-full" onClick={skip}>
        Skip for now
      </Button>
    </div>
  );
}

function Waiting() {
  return (
    <p className="flex min-h-dvh items-center justify-center gap-3 text-muted" aria-busy="true">
      <Spinner />
      Loading…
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

