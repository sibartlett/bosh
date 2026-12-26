// Setup's steps and how far along it is (specs/web.md#first-run-setup):
// the first two needed, the rest skippable and found later in Settings.
// How to start chooses the path: bringing a Plex server over puts Your
// Plex server in Libraries' place.
//
// How far setup got is kept on the server, so leaving and coming back, in
// any browser, resumes where it was; "Finish setup later" leaves it alone
// for the rest of the visit (this tab).
import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router";
import { api, call, retry, type Me } from "../api";
import { i18n, t } from "../i18n";

export type StepId = "code" | "account" | "server" | "start" | "libraries" | "plex" | "playback";
/** The steps that can be visited in any order once the account exists. */
export type LaterStep = Exclude<StepId, "code" | "account">;

/**
 * Whether How to start chose to bring a Plex server over. The server keeps
 * only steps done and skipped, so the choice is kept as the step it leaves
 * out: bringing Plex over skips Libraries, starting fresh skips Your Plex
 * server (neither shows, on the other's path). How to start not yet done
 * is starting fresh.
 */
export function plexPath(progress: Progress | null): boolean {
  return (
    !!progress &&
    progress.done.includes("start") &&
    progress.skipped.includes("libraries") &&
    !progress.skipped.includes("plex")
  );
}

/** The steps in order, on the path chosen; their words are `setup:steps.<id>`. */
export function stepsFor(progress: Progress | null): { id: StepId }[] {
  return [
    { id: "code" },
    { id: "account" },
    { id: "server" },
    { id: "start" },
    { id: plexPath(progress) ? "plex" : "libraries" },
    { id: "playback" },
  ];
}

/** The later steps, in order, on the path chosen. */
export function pathOf(progress: Progress | null): LaterStep[] {
  return stepsFor(progress)
    .map((step) => step.id)
    .filter(isLaterStep);
}

/** A step's name, as a heading: "Your server". */
export function stepName(id: StepId): string {
  return t(`setup:steps.${id}.name`);
}

/** A step's name in the rail beside the steps, shorter where it can be: "Server". */
export function stepRail(id: StepId): string {
  const key = `setup:steps.${id}.rail` as const;
  return i18n.exists(key) ? t(key as `setup:steps.${"account" | "server" | "plex"}.rail`) : stepName(id);
}

/** A step's name within a sentence: "your server". */
export function stepInSentence(id: StepId): string {
  return t(`setup:steps.${id}.inSentence`);
}

/** Where a later step waits in Settings: "Settings → Server". */
export function stepLater(id: LaterStep): string {
  return t(`setup:steps.${id}.later`);
}

/** Every later step, on either path. */
export const laterSteps: LaterStep[] = ["server", "start", "libraries", "plex", "playback"];

export function isLaterStep(id: string | undefined): id is LaterStep {
  return laterSteps.includes(id as LaterStep);
}

export function stepIndex(id: StepId, progress: Progress | null = null): number {
  return stepsFor(progress).findIndex((step) => step.id === id);
}

export type Progress = {
  /** The step last open, where coming back resumes. */
  at: LaterStep;
  done: LaterStep[];
  skipped: LaterStep[];
  /** The step just skipped, said on the one after it: this page's alone, never kept. */
  lastSkipped?: LaterStep;
  /** The steps changed that the server hasn't kept yet, to go with the next change: this page's alone too. */
  unsaved?: LaterStep[];
  finished?: boolean;
};

/** Setup's progress as the server keeps it, and whether it runs in Docker. */
export type SetupView = Progress & { docker: boolean };

function laterSteps_(value: readonly string[]): LaterStep[] {
  return value.filter(isLaterStep);
}

/** How far setup got, as the server keeps it: kept as this page changes it, never fetched again behind its back. */
export const setupProgressQuery = {
  queryKey: ["setup", "progress"],
  queryFn: async (): Promise<SetupView> => {
    const kept = await call(api.GET("/api/v1/server/setup"));
    return {
      at: isLaterStep(kept.at) ? kept.at : "server",
      done: laterSteps_(kept.done),
      skipped: laterSteps_(kept.skipped),
      finished: kept.finished,
      docker: kept.docker,
    };
  },
  staleTime: Infinity,
  refetchOnWindowFocus: false,
};

/** The accounts whose setup this page started: not come back to. */
const started = new Set<string>();

/** Setup's later steps begin, as the owner's account is made (the server starts their progress). */
export function startSetup(account: string) {
  started.add(account);
}

/** Whether this page started `account`'s setup (so it's carrying on, not coming back). */
export function startedHere(account: string): boolean {
  return started.has(account);
}

/** Forgets what this page knew of setup, as a newly loaded page would: for tests. */
export function forgetProgress() {
  started.clear();
  laterInMemory = false;
}

/** Setup's steps after the account, from the start. */
export const fresh: Progress = { at: "server", done: [], skipped: [] };

const laterKey = "bosh-setup-later";

/** "Finish setup later", where the browser refuses to keep it: for this page. */
let laterInMemory = false;

/** Whether "Finish setup later" was chosen in this visit (this tab, until it's closed). */
export function finishingLater(): boolean {
  if (laterInMemory) return true;
  try {
    return sessionStorage.getItem(laterKey) === "1";
  } catch {
    return false;
  }
}

export function finishLater(later: boolean) {
  laterInMemory = later;
  try {
    if (later) sessionStorage.setItem(laterKey, "1");
    else sessionStorage.removeItem(laterKey);
  } catch {
    // Storage refused: setup may come back on the next page.
  }
}

/** The changes to setup's progress, sent one at a time, in order. */
const progressKey = ["setup", "progress", "change"];

/** Navigation changes only the resume point. A choice also changes the steps it names. */
export type ChangeProgress = (update: (was: Progress) => Progress, changed?: LaterStep[]) => void;

/**
 * Setup's progress, as the server keeps it (none while it's loading), and
 * a change to it: shown at once, and sent to the server one change at a
 * time, in order, tried again a few times. One the server never keeps
 * stays on this page; the next change sends it all again. What the server
 * kept (setup finished elsewhere stays finished) is shown once the last
 * change is in.
 */
export function useProgress(): [Progress | null, ChangeProgress] {
  const client = useQueryClient();
  const progress = useQuery(setupProgressQuery);
  const keep = useMutation({
    mutationKey: progressKey,
    scope: { id: "setup-progress" },
    // Shown at once and never said to have failed, so with no connection it's kept, and sent once there's one.
    networkMode: "online",
    retry: (failures: number, error: Error) => failures < 2 && retry(failures, error),
    mutationFn: async ({ kept, changed }: { kept: Progress; changed: LaterStep[] }) => {
      // A failed change travels with the next write, still in this tab's
      // order. Kept beside the progress it changed, so leaving setup and
      // coming back doesn't lose it, and reading the server's again does.
      const view = client.getQueryData<SetupView>(setupProgressQuery.queryKey);
      const unsaved = [...new Set([...(view?.unsaved ?? []), ...changed])];
      const keepUnsaved = (steps: LaterStep[]) =>
        client.setQueryData<SetupView>(setupProgressQuery.queryKey, (was) => was && { ...was, unsaved: steps });
      keepUnsaved(unsaved);
      const answer = await call(
        api.PUT("/api/v1/server/setup", {
          body: {
            at: kept.at,
            done: kept.done,
            skipped: kept.skipped,
            finished: kept.finished === true,
            changed: unsaved,
          },
        }),
      );
      keepUnsaved([]);
      return answer;
    },
    onSuccess: (answer) => {
      // The last change in: what the server kept, with what only this page says.
      if (client.isMutating({ mutationKey: progressKey }) > 1) return;
      client.setQueryData<SetupView>(setupProgressQuery.queryKey, (was) => ({
        at: isLaterStep(answer.at) ? answer.at : "server",
        done: laterSteps_(answer.done),
        skipped: laterSteps_(answer.skipped),
        finished: answer.finished,
        docker: answer.docker,
        lastSkipped: was?.lastSkipped,
      }));
    },
  });
  const { mutate } = keep;
  const change = useCallback(
    (update: (was: Progress) => Progress, changed: LaterStep[] = []) => {
      const was = client.getQueryData<SetupView>(setupProgressQuery.queryKey) ?? { ...fresh, docker: false };
      const updated = update(was);
      // Nothing to save.
      if (updated === was && !changed.length) return;
      const next = { ...was, ...updated };
      client.setQueryData(setupProgressQuery.queryKey, next);
      mutate({ kept: next, changed });
    },
    [client, mutate],
  );
  return [progress.data ?? null, change];
}

/**
 * The pages behind sign-in, or setup where the owner left it: coming back
 * to Bosh with setup unfinished resumes it, unless "Finish setup later"
 * was chosen in this visit.
 */
export function ResumeSetup({ me, starting, children }: { me: Me; starting: ReactNode; children: ReactNode }) {
  const { pathname } = useLocation();
  // The owner's setup: another administrator isn't sent into it.
  const owner = me.profile.role === "owner";
  const inSetup = pathname.startsWith("/setup");
  // Changes on their way: what the server says until they're in is older.
  const changing = useIsMutating({ mutationKey: progressKey }) > 0;
  // Asked again whenever setup is left for another page: it may have
  // finished in another browser since.
  // Not retried at once where it fails: the pages show, rather than wait.
  // It's asked again at the next page instead, until it answers, so one
  // failure doesn't keep setup from resuming for the rest of the visit
  // (#223).
  const progress = useQuery({ ...setupProgressQuery, enabled: owner && !changing, staleTime: 0, retry: false });
  const { refetch } = progress;
  useEffect(() => {
    if (owner && !inSetup && !changing) void refetch({ cancelRefetch: false });
  }, [owner, inSetup, changing, refetch]);
  const failed = useRef(false);
  useEffect(() => {
    failed.current = progress.isError;
  });
  useEffect(() => {
    if (failed.current && owner && !inSetup && !changing) void refetch({ cancelRefetch: false });
  }, [pathname, owner, inSetup, changing, refetch]);
  const kept = progress.isFetching || changing ? undefined : progress.data;
  const resume = owner && kept !== undefined && !kept.finished && !finishingLater() && !inSetup;
  // Not known yet, the first time: starting, rather than a page setup may
  // replace. Only the first time: what's shown is never taken down later.
  const known = useRef(false);
  if (progress.data !== undefined || progress.isError || !owner) known.current = true;
  if (resume) return <Navigate to="/setup" replace />;
  if (!known.current && !inSetup && progress.fetchStatus !== "idle") return starting;
  return children;
}
