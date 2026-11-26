// Setup's steps and how far along it is (specs/web.md#first-run-setup):
// the first two needed, the rest skippable and found later in Settings.
// "How to start" joins them in phase 1c, when there's a Plex server to
// bring over; until then it's left out.
//
// How far setup got is kept on the server, so leaving and coming back, in
// any browser, resumes where it was; "Finish setup later" leaves it alone
// for the rest of the visit (this tab).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router";
import { api, call, type Me } from "../api";
import { i18n, t } from "../i18n";

export type StepId = "code" | "account" | "server" | "libraries" | "playback";
/** The steps that can be visited in any order once the account exists. */
export type LaterStep = Exclude<StepId, "code" | "account">;

/** The steps in order; their words are `setup:steps.<id>`. */
export const steps: { id: StepId }[] = [{ id: "code" }, { id: "account" }, { id: "server" }, { id: "libraries" }, { id: "playback" }];

/** A step's name, as a heading: "Your server". */
export function stepName(id: StepId): string {
  return t(`setup:steps.${id}.name`);
}

/** A step's name in the rail beside the steps, shorter where it can be: "Server". */
export function stepRail(id: StepId): string {
  const key = `setup:steps.${id}.rail` as const;
  return i18n.exists(key) ? t(key as `setup:steps.${"account" | "server"}.rail`) : stepName(id);
}

/** A step's name within a sentence: "your server". */
export function stepInSentence(id: StepId): string {
  return t(`setup:steps.${id}.inSentence`);
}

/** Where a later step waits in Settings: "Settings → Server". */
export function stepLater(id: LaterStep): string {
  return t(`setup:steps.${id}.later`);
}

export const laterSteps: LaterStep[] = ["server", "libraries", "playback"];

export function isLaterStep(id: string | undefined): id is LaterStep {
  return laterSteps.includes(id as LaterStep);
}

export function stepIndex(id: StepId): number {
  return steps.findIndex((step) => step.id === id);
}

export type Progress = {
  /** The step last open, where coming back resumes. */
  at: LaterStep;
  done: LaterStep[];
  skipped: LaterStep[];
  /** The step just skipped, said on the one after it: this page's alone, never kept. */
  lastSkipped?: LaterStep;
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

/**
 * Setup's progress, as the server keeps it (none while it's loading), and
 * a change to it: shown at once, and sent to the server one change at a
 * time, in order. A change the server doesn't keep stays on this page;
 * the next one sends it all again.
 */
export function useProgress(): [Progress | null, (change: (was: Progress) => Progress) => void] {
  const client = useQueryClient();
  const progress = useQuery(setupProgressQuery);
  const keep = useMutation({
    scope: { id: "setup-progress" },
    mutationFn: (kept: Progress) =>
      call(
        api.PUT("/api/v1/server/setup", {
          body: { at: kept.at, done: kept.done, skipped: kept.skipped, finished: kept.finished === true },
        }),
      ),
  });
  const { mutate } = keep;
  const change = useCallback(
    (update: (was: Progress) => Progress) => {
      const was = client.getQueryData<SetupView>(setupProgressQuery.queryKey) ?? { ...fresh, docker: false };
      const next = { ...was, ...update(was) };
      client.setQueryData(setupProgressQuery.queryKey, next);
      mutate(next);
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
export function ResumeSetup({ me, children }: { me: Me; children: ReactNode }) {
  const { pathname } = useLocation();
  // The owner's setup: another administrator isn't sent into it.
  const owner = me.profile.role === "owner";
  const inSetup = pathname.startsWith("/setup");
  // Asked again each time a page outside setup opens: it may have finished
  // in another browser since.
  const progress = useQuery({ ...setupProgressQuery, enabled: owner, staleTime: 0 });
  const { refetch } = progress;
  useEffect(() => {
    if (owner && !inSetup) void refetch({ cancelRefetch: false });
  }, [owner, inSetup, refetch]);
  const kept = progress.isFetching ? undefined : progress.data;
  const resume = owner && kept !== undefined && !kept.finished && !finishingLater() && !inSetup;
  // Not known yet, the first time: nothing rather than a page setup may
  // replace. Only the first time: what's shown is never taken down later.
  const known = useRef(false);
  if (progress.data !== undefined || progress.isError || !owner) known.current = true;
  if (resume) return <Navigate to="/setup" replace />;
  if (!known.current && !inSetup && progress.fetchStatus !== "idle") return null;
  return children;
}
